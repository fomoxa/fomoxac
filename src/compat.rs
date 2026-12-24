use crate::fingerprint;
use crate::ir::{Field, Message, Schema};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    Current,
    Compatible,
    Breaking,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Verdict::Current => "CURRENT",
            Verdict::Compatible => "COMPATIBLE",
            Verdict::Breaking => "BREAKING",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Added {
        index: usize,
        name: String,
        ty: String,
    },
    Removed {
        index: usize,
        name: String,
        ty: String,
    },
    Changed {
        index: usize,
        old: (String, String),
        new: (String, String),
    },
    NestedChanged {
        index: usize,
        name: String,
        ty: String,
    },
    MessageAdded,
    MessageRemoved,
}

#[derive(Debug, Clone)]
pub struct MessageDiff {
    pub name: String,
    pub verdict: Verdict,
    pub reason: String,
    pub changes: Vec<Change>,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub messages: Vec<MessageDiff>,
    pub fingerprint_matched: bool,
}

impl Report {
    pub fn verdict(&self) -> Verdict {
        self.messages
            .iter()
            .map(|message| message.verdict)
            .max()
            .unwrap_or(Verdict::Current)
    }

    pub fn is_current(&self) -> bool {
        self.verdict() == Verdict::Current
    }

    pub fn render(&self, unchanged: bool) -> String {
        let mut out = String::new();

        for message in &self.messages {
            if message.verdict == Verdict::Current {
                if unchanged {
                    out.push_str(&format!("✓ {} unchanged\n", message.name));
                }
                continue;
            }

            out.push_str(&format!("⚠ {}:\n", message.name));
            for change in &message.changes {
                match change {
                    Change::Added { index, name, ty } => {
                        out.push_str(&format!("  + {name}:{ty} at index {index}\n"));
                    }
                    Change::Removed { index, name, ty } => {
                        out.push_str(&format!("  - {name}:{ty} at index {index}\n"));
                    }
                    Change::Changed { index, old, new } => {
                        out.push_str(&format!("  field[{index}]:\n"));
                        out.push_str(&format!("    old: {}:{}\n", old.0, old.1));
                        out.push_str(&format!("    new: {}:{}\n", new.0, new.1));
                    }
                    Change::NestedChanged { index, name, ty } => {
                        out.push_str(&format!(
                            "  field[{index}] {name}:{ty} holds a model that changed\n"
                        ));
                    }
                    Change::MessageAdded => out.push_str("  + new message\n"),
                    Change::MessageRemoved => out.push_str("  - message removed\n"),
                }
            }
            out.push_str(&format!(
                "  {}: {}\n",
                message.verdict.label(),
                message.reason
            ));
        }

        out
    }
}

pub fn compare(base: &Schema, head: &Schema) -> Report {
    let mut messages = Vec::new();

    for head_message in head.messages() {
        match base.message(&head_message.name) {
            Some(base_message) => messages.push(diff(
                &head_message.name,
                &base_message.fields,
                &head_message.fields,
                nested_change(base, base_message, head, head_message),
            )),
            None => messages.push(MessageDiff {
                name: head_message.name.clone(),
                verdict: Verdict::Compatible,
                reason: "new message; no peer can be running it yet".to_owned(),
                changes: vec![Change::MessageAdded],
            }),
        }
    }

    for base_message in base.messages() {
        if head.message(&base_message.name).is_none() {
            messages.push(MessageDiff {
                name: base_message.name.clone(),
                verdict: Verdict::Breaking,
                reason: "message removed; a peer may still send it".to_owned(),
                changes: vec![Change::MessageRemoved],
            });
        }
    }

    messages.sort_by(|left, right| left.name.cmp(&right.name));

    Report {
        fingerprint_matched: base.fingerprint == head.fingerprint,
        messages,
    }
}

fn nested_change(
    base: &Schema,
    base_message: &Message,
    head: &Schema,
    head_message: &Message,
) -> Option<Change> {
    prefixes(base, base_message)
        .iter()
        .zip(&prefixes(head, head_message))
        .position(|(old, new)| old != new)
        .map(|index| {
            let field = &head_message.fields[index];
            Change::NestedChanged {
                index,
                name: field.name.clone(),
                ty: field.ty.spelling(),
            }
        })
}

fn prefixes(schema: &Schema, message: &Message) -> Vec<fingerprint::Fingerprint> {
    schema
        .model(&message.model)
        .map(|model| fingerprint::message_prefixes(model, &message.codec, &schema.models))
        .unwrap_or_default()
}

fn diff(name: &str, base: &[Field], head: &[Field], nested: Option<Change>) -> MessageDiff {
    let mut changes = Vec::new();

    for index in 0..base.len().max(head.len()) {
        match (base.get(index), head.get(index)) {
            (Some(old), Some(new)) => {
                let unchanged = fingerprint::canonical_field_name(&old.name)
                    == fingerprint::canonical_field_name(&new.name)
                    && old.ty == new.ty;
                let old = (old.name.clone(), old.ty.spelling());
                let new = (new.name.clone(), new.ty.spelling());
                if !unchanged {
                    changes.push(Change::Changed { index, old, new });
                }
            }
            (None, Some(new)) => changes.push(Change::Added {
                index,
                name: new.name.clone(),
                ty: new.ty.spelling(),
            }),
            (Some(old), None) => changes.push(Change::Removed {
                index,
                name: old.name.clone(),
                ty: old.ty.spelling(),
            }),
            (None, None) => unreachable!("index is below one of the two lengths"),
        }
    }

    let (mut verdict, mut reason) = classify(&changes, base.len(), head.len());
    if let Some(nested) = nested.filter(|_| verdict != Verdict::Breaking) {
        changes.insert(0, nested);
        verdict = Verdict::Breaking;
        reason = "a nested model changed; only the outermost model of a message may gain or \
                  lose trailing fields, so peers either side of it will refuse each other \
                  (RFC-0002 §5.2)"
            .to_owned();
    }

    MessageDiff {
        name: name.to_owned(),
        verdict,
        reason,
        changes,
    }
}

fn classify(changes: &[Change], base_len: usize, head_len: usize) -> (Verdict, String) {
    if changes.is_empty() {
        return (Verdict::Current, "no change".to_owned());
    }

    let removed = changes
        .iter()
        .any(|change| matches!(change, Change::Removed { .. }));
    let retyped = changes
        .iter()
        .any(|change| matches!(change, Change::Changed { old, new, .. } if old.1 != new.1));
    let renamed = changes.iter().any(|change| {
        matches!(change, Change::Changed { old, new, .. } if old.1 == new.1 && old.0 != new.0)
    });
    let changed_in_place = retyped || renamed;

    if !changed_in_place {
        if !removed {
            let count = changes.len();
            let plural = if count == 1 { "field" } else { "fields" };
            return (
                Verdict::Compatible,
                format!("append-only {plural} ({count} appended at the end)"),
            );
        }
        if head_len < base_len && changes.len() == base_len - head_len {
            let count = changes.len();
            let plural = if count == 1 { "field" } else { "fields" };
            return (
                Verdict::Compatible,
                format!(
                    "{count} trailing {plural} removed; the shorter field list is still an \
                     exact prefix of the longer one, so peers keep interoperating \
                     (RFC-0002 §9.1)"
                ),
            );
        }
    }

    let reason = if removed && !changed_in_place {
        "field removed".to_owned()
    } else if head_len > base_len {
        "field inserted; every field after it moved".to_owned()
    } else if head_len < base_len {
        "field removed from the middle; every field after it moved".to_owned()
    } else if retyped && renamed {
        "fields replaced".to_owned()
    } else if retyped {
        "field wire type changed".to_owned()
    } else if reordered(changes) {
        "field order changed".to_owned()
    } else {
        "field renamed; the bytes are unchanged, but the fingerprint is not, \
         so peers either side of it will refuse each other"
            .to_owned()
    };

    (Verdict::Breaking, reason)
}

fn reordered(changes: &[Change]) -> bool {
    let mut before: Vec<&(String, String)> = Vec::new();
    let mut after: Vec<&(String, String)> = Vec::new();
    for change in changes {
        if let Change::Changed { old, new, .. } = change {
            before.push(old);
            after.push(new);
        }
    }
    before.sort();
    after.sort();
    before == after
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{compare, MessageDiff, Verdict};
    use crate::ir::Schema;
    use crate::model::{Field, Model};

    fn schema(fields: &[(&str, &str)]) -> Schema {
        models(&[("Player", fields)])
    }

    fn models(declared: &[(&str, &[(&str, &str)])]) -> Schema {
        let parsed: Vec<Model> = declared
            .iter()
            .map(|(name, fields)| Model {
                name: (*name).to_owned(),
                source: PathBuf::from("src/models.rs"),
                line: 1,
                codecs: vec!["edge".to_owned()],
                fields: fields
                    .iter()
                    .map(|(name, ty)| Field {
                        name: (*name).to_owned(),
                        network_type: (*ty).to_owned(),
                        codecs: vec!["edge".to_owned()],
                        line: 1,
                    })
                    .collect(),
            })
            .collect();
        Schema::build(&parsed).expect("build")
    }

    const V1: &[(&str, &str)] = &[("id", "u32"), ("x", "f32"), ("y", "f32")];

    fn verdict(base: &[(&str, &str)], head: &[(&str, &str)]) -> Verdict {
        compare(&schema(base), &schema(head)).verdict()
    }

    fn reason(base: &[(&str, &str)], head: &[(&str, &str)]) -> String {
        compare(&schema(base), &schema(head)).messages[0]
            .reason
            .clone()
    }

    #[test]
    fn recasing_a_field_is_not_a_change_at_all() {
        let recased: &[(&str, &str)] = &[("ID", "u32"), ("X", "f32"), ("Y", "f32")];
        assert_eq!(verdict(V1, recased), Verdict::Current);
        assert_eq!(
            schema(V1).message("Player.edge").expect("base").fingerprint,
            schema(recased)
                .message("Player.edge")
                .expect("head")
                .fingerprint,
        );
    }

    #[test]
    fn a_real_rename_is_still_breaking() {
        let renamed: &[(&str, &str)] = &[("id", "u32"), ("position_x", "f32"), ("y", "f32")];
        assert_eq!(verdict(V1, renamed), Verdict::Breaking);
        assert!(reason(V1, renamed).contains("renamed"));
    }

    #[test]
    fn no_change_is_current() {
        assert_eq!(verdict(V1, V1), Verdict::Current);
    }

    #[test]
    fn appending_at_the_end_is_compatible() {
        let head = &[("id", "u32"), ("x", "f32"), ("y", "f32"), ("level", "u32")];
        assert_eq!(verdict(V1, head), Verdict::Compatible);
        assert!(
            reason(V1, head).contains("append-only"),
            "{}",
            reason(V1, head)
        );
    }

    #[test]
    fn removing_a_trailing_field_is_compatible() {
        let head = &[("id", "u32"), ("x", "f32")];
        assert_eq!(verdict(V1, head), Verdict::Compatible);
        assert!(
            reason(V1, head).contains("exact prefix"),
            "{}",
            reason(V1, head)
        );
    }

    #[test]
    fn removing_every_field_is_still_a_prefix() {
        assert_eq!(verdict(V1, &[]), Verdict::Compatible);
    }

    #[test]
    fn removing_a_middle_field_is_breaking() {
        let head = &[("id", "u32"), ("y", "f32")];
        assert_eq!(verdict(V1, head), Verdict::Breaking);
    }

    #[test]
    fn inserting_a_middle_field_is_breaking() {
        let head = &[("id", "u32"), ("level", "u32"), ("x", "f32"), ("y", "f32")];
        assert_eq!(verdict(V1, head), Verdict::Breaking);
        assert!(reason(V1, head).contains("inserted"));
    }

    #[test]
    fn reordering_two_same_typed_fields_is_breaking() {
        let head = &[("id", "u32"), ("y", "f32"), ("x", "f32")];
        assert_eq!(verdict(V1, head), Verdict::Breaking);
        assert_eq!(reason(V1, head), "field order changed");
    }

    #[test]
    fn renaming_a_field_is_breaking_and_says_why() {
        let head = &[("id", "u32"), ("x", "f32"), ("position_y", "f32")];
        assert_eq!(verdict(V1, head), Verdict::Breaking);
        assert!(
            reason(V1, head).starts_with("field renamed"),
            "{}",
            reason(V1, head)
        );
    }

    #[test]
    fn changing_a_wire_type_is_breaking() {
        let head = &[("id", "u64"), ("x", "f32"), ("y", "f32")];
        assert_eq!(verdict(V1, head), Verdict::Breaking);
        assert_eq!(reason(V1, head), "field wire type changed");
    }

    const ROSTER_V1: &[(&str, &str)] = &[("id", "u32")];
    const ROSTER_V2: &[(&str, &str)] = &[("id", "u32"), ("hp", "u32")];

    fn team(owner: &[(&str, &str)], player: &[(&str, &str)]) -> Schema {
        models(&[("Player", player), ("Team", owner)])
    }

    fn team_diff(base: &Schema, head: &Schema) -> MessageDiff {
        compare(base, head)
            .messages
            .into_iter()
            .find(|message| message.name == "Team.edge")
            .expect("Team.edge")
    }

    #[test]
    fn appending_to_a_model_inside_an_array_breaks_the_message_that_holds_it() {
        let owner = &[("round", "u32"), ("players", "Array<Player>")];
        let report = compare(&team(owner, ROSTER_V1), &team(owner, ROSTER_V2));
        let text = report.render(false);

        assert_eq!(report.verdict(), Verdict::Breaking);
        assert!(
            text.contains("Player.edge:\n  + hp:u32 at index 1\n  COMPATIBLE"),
            "{text}"
        );
        assert!(
            text.contains("field[1] players:Array<Player> holds a model that changed"),
            "{text}"
        );
        assert!(text.contains("BREAKING: a nested model changed"), "{text}");
    }

    #[test]
    fn removing_the_last_field_of_a_nested_model_is_breaking() {
        let owner = &[("leader", "Player")];
        let diff = team_diff(&team(owner, ROSTER_V2), &team(owner, ROSTER_V1));
        assert_eq!(diff.verdict, Verdict::Breaking);
    }

    #[test]
    fn a_change_two_models_deep_reaches_the_outermost_message() {
        let build = |player| {
            models(&[
                ("Player", player),
                ("Squad", &[("players", "Array<Player>")]),
                ("Team", &[("squad", "Squad")]),
            ])
        };
        let diff = team_diff(&build(ROSTER_V1), &build(ROSTER_V2));
        assert_eq!(diff.verdict, Verdict::Breaking);
    }

    #[test]
    fn an_append_next_to_a_nested_change_is_breaking() {
        let base = team(&[("leader", "Player")], ROSTER_V1);
        let head = team(&[("leader", "Player"), ("score", "u32")], ROSTER_V2);
        assert_eq!(team_diff(&base, &head).verdict, Verdict::Breaking);
    }

    #[test]
    fn appending_a_field_that_holds_a_new_model_is_compatible() {
        let base = team(&[("round", "u32")], ROSTER_V1);
        let head = team(&[("round", "u32"), ("leader", "Player")], ROSTER_V2);
        assert_eq!(team_diff(&base, &head).verdict, Verdict::Compatible);
    }

    #[test]
    fn the_report_explains_the_cause() {
        let report = compare(
            &schema(V1),
            &schema(&[("id", "u32"), ("y", "f32"), ("x", "f32")]),
        );
        let text = report.render(false);

        assert!(text.contains("Player.edge:"), "{text}");
        assert!(text.contains("field[1]:"), "{text}");
        assert!(text.contains("old: x:f32"), "{text}");
        assert!(text.contains("new: y:f32"), "{text}");
        assert!(text.contains("BREAKING: field order changed"), "{text}");
    }

    #[test]
    fn an_append_reads_the_way_the_brief_spells_it() {
        let report = compare(
            &schema(V1),
            &schema(&[("id", "u32"), ("x", "f32"), ("y", "f32"), ("level", "u32")]),
        );
        let text = report.render(false);

        assert!(text.contains("+ level:u32 at index 3"), "{text}");
        assert!(text.contains("COMPATIBLE: append-only"), "{text}");
    }

    #[test]
    fn an_unchanged_message_can_be_reported_or_kept_quiet() {
        let report = compare(&schema(V1), &schema(V1));
        assert_eq!(report.render(true), "✓ Player.edge unchanged\n");
        assert_eq!(report.render(false), "");
    }

    #[test]
    fn a_new_message_is_compatible_and_a_removed_one_is_not() {
        let empty = Schema::build(&[]).expect("build");
        assert_eq!(compare(&empty, &schema(V1)).verdict(), Verdict::Compatible);
        assert_eq!(compare(&schema(V1), &empty).verdict(), Verdict::Breaking);
    }
}
