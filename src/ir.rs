use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::fingerprint::{self, Fingerprint};
use crate::model;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireType {
    Bool,
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
    Str,
    Bytes,
    Array(Box<WireType>),
    Model(String),
}

impl WireType {
    pub fn parse(text: &str) -> Result<WireType, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("empty network type".to_owned());
        }

        if let Some(rest) = text.strip_prefix("Array<") {
            let inner = rest
                .strip_suffix('>')
                .ok_or_else(|| format!("`{text}` is missing its closing `>`"))?;
            if inner.is_empty() {
                return Err("`Array<>` has no element type".to_owned());
            }
            return Ok(WireType::Array(Box::new(WireType::parse(inner)?)));
        }

        if text.contains('<') || text.contains('>') {
            return Err(format!("`{text}` is not a Fomoxa type"));
        }

        Ok(match text {
            "bool" => WireType::Bool,
            "i8" => WireType::I8,
            "u8" => WireType::U8,
            "i16" => WireType::I16,
            "u16" => WireType::U16,
            "i32" => WireType::I32,
            "u32" => WireType::U32,
            "i64" => WireType::I64,
            "u64" => WireType::U64,
            "f32" => WireType::F32,
            "f64" => WireType::F64,
            "string" => WireType::Str,
            "bytes" => WireType::Bytes,
            other => WireType::Model(other.to_owned()),
        })
    }

    pub fn spelling(&self) -> String {
        match self {
            WireType::Bool => "bool".to_owned(),
            WireType::I8 => "i8".to_owned(),
            WireType::U8 => "u8".to_owned(),
            WireType::I16 => "i16".to_owned(),
            WireType::U16 => "u16".to_owned(),
            WireType::I32 => "i32".to_owned(),
            WireType::U32 => "u32".to_owned(),
            WireType::I64 => "i64".to_owned(),
            WireType::U64 => "u64".to_owned(),
            WireType::F32 => "f32".to_owned(),
            WireType::F64 => "f64".to_owned(),
            WireType::Str => "string".to_owned(),
            WireType::Bytes => "bytes".to_owned(),
            WireType::Array(element) => format!("Array<{}>", element.spelling()),
            WireType::Model(name) => name.clone(),
        }
    }

    fn fixed_minimum(&self) -> u32 {
        match self {
            WireType::Bool | WireType::I8 | WireType::U8 => 1,
            WireType::I16 | WireType::U16 => 2,
            WireType::I32 | WireType::U32 | WireType::F32 => 4,
            WireType::I64 | WireType::U64 | WireType::F64 => 8,
            WireType::Str | WireType::Bytes | WireType::Array(_) => 4,
            WireType::Model(_) => 0,
        }
    }

    pub fn model_name(&self) -> Option<&str> {
        match self {
            WireType::Model(name) => Some(name),
            WireType::Array(element) => element.model_name(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub ty: WireType,
    pub codecs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub model: String,
    pub codec: String,
    pub name: String,
    pub id: u32,
    pub fingerprint: Fingerprint,
    pub prefixes: Vec<Fingerprint>,
    pub fields: Vec<Field>,
    pub nesting: Nesting,
}

pub const MAX_NESTED_DEPTH: u32 = 64;

pub const PREALLOCATED_ELEMENTS: u32 = 4096;
const PREALLOCATED_RECURSIVE_ELEMENTS: u32 = 64;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Nesting {
    pub minimums: BTreeMap<String, u32>,
    pub depth_checked: bool,
    pub depth_counted: BTreeSet<String>,
    pub recursive: BTreeSet<String>,
}

impl Message {
    pub fn counts_depth(&self, ty: &WireType) -> bool {
        ty.model_name()
            .is_some_and(|name| self.nesting.depth_counted.contains(name))
    }

    pub fn preallocated_elements(&self, element: &WireType) -> u32 {
        let recursive = element
            .model_name()
            .is_some_and(|name| self.nesting.recursive.contains(name));
        if recursive {
            PREALLOCATED_RECURSIVE_ELEMENTS
        } else {
            PREALLOCATED_ELEMENTS
        }
    }

    pub fn minimum_size(&self, ty: &WireType) -> u32 {
        match ty {
            WireType::Model(name) => self.nesting.minimums.get(name).copied().unwrap_or(0),
            other => other.fixed_minimum(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Model {
    pub name: String,
    pub source: String,
    pub codecs: Vec<String>,
    pub fields: Vec<Field>,
    pub fingerprint: Fingerprint,
    pub messages: Vec<Message>,
}

impl Model {
    pub fn fields_in<'a>(&'a self, codec: &'a str) -> impl Iterator<Item = &'a Field> {
        self.fields
            .iter()
            .filter(move |field| field.codecs.iter().any(|name| name == codec))
    }
}

#[derive(Debug, Clone)]
pub struct Schema {
    pub schema_version: u32,
    pub generator: String,
    pub fingerprint: Fingerprint,
    pub models: Vec<Model>,
}

pub const SCHEMA_VERSION: u32 = 1;

impl Schema {
    pub fn model(&self, name: &str) -> Option<&Model> {
        self.models.iter().find(|model| model.name == name)
    }

    pub fn messages(&self) -> impl Iterator<Item = &Message> {
        self.models.iter().flat_map(|model| model.messages.iter())
    }

    pub fn message(&self, name: &str) -> Option<&Message> {
        self.messages().find(|message| message.name == name)
    }

    pub fn build(parsed: &[model::Model]) -> Result<Schema, String> {
        let mut models: Vec<Model> = Vec::with_capacity(parsed.len());

        for source_model in parsed {
            if let Some(previous) = models.iter().find(|kept| kept.name == source_model.name) {
                return Err(format!(
                    "model '{}' is declared twice: {} and {}",
                    source_model.name,
                    previous.source,
                    slashed(&source_model.source),
                ));
            }

            let mut fields = Vec::with_capacity(source_model.fields.len());
            for field in &source_model.fields {
                let ty = WireType::parse(&field.network_type).map_err(|problem| {
                    format!(
                        "{}:{}: model '{}' field '{}': {problem}",
                        slashed(&source_model.source),
                        field.line,
                        source_model.name,
                        field.name,
                    )
                })?;
                fields.push(Field {
                    name: field.name.clone(),
                    ty,
                    codecs: field.codecs.clone(),
                });
            }

            models.push(Model {
                name: source_model.name.clone(),
                source: slashed(&source_model.source),
                codecs: source_model.codecs.clone(),
                fields,
                fingerprint: Fingerprint::ZERO,
                messages: Vec::new(),
            });
        }

        models.sort_by(|left, right| left.name.cmp(&right.name));

        check_nested_codecs(&models)?;
        check_duplicate_fields(&models)?;
        check_canonical_field_names(&models)?;
        check_finite(&models)?;
        check_array_elements(&models)?;

        let resolved = models.clone();
        for model in &mut models {
            model.fingerprint = fingerprint::model(model, &resolved);
            model.messages = model
                .codecs
                .iter()
                .map(|codec| {
                    let name = format!("{}.{}", model.name, codec);
                    Message {
                        model: model.name.clone(),
                        codec: codec.clone(),
                        id: fingerprint::message_id(&name),
                        fingerprint: fingerprint::message(model, codec, &resolved),
                        prefixes: fingerprint::message_prefixes(model, codec, &resolved),
                        fields: model
                            .fields_in(codec)
                            .map(|field| Field {
                                name: field.name.clone(),
                                ty: field.ty.clone(),
                                codecs: Vec::new(),
                            })
                            .collect(),
                        nesting: nesting(model, codec, &resolved),
                        name,
                    }
                })
                .collect();
        }

        check_message_ids(&models)?;

        let fingerprint = fingerprint::project(&models);

        Ok(Schema {
            schema_version: SCHEMA_VERSION,
            generator: generator_name(),
            fingerprint,
            models,
        })
    }
}

pub fn generator_name() -> String {
    format!("fomoxac {}", env!("CARGO_PKG_VERSION"))
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

struct ModelSize {
    minimum: u32,
    known: bool,
}

fn model_size(name: &str, codec: &str, models: &[Model], stack: &mut Vec<String>) -> ModelSize {
    let Some(model) = models.iter().find(|model| model.name == name) else {
        return ModelSize {
            minimum: 0,
            known: false,
        };
    };
    if stack.iter().any(|open| open == name) {
        return ModelSize {
            minimum: 0,
            known: true,
        };
    }

    stack.push(name.to_owned());
    let mut size = ModelSize {
        minimum: 0,
        known: true,
    };
    for field in model.fields_in(codec) {
        let field_size = match &field.ty {
            WireType::Model(nested) => model_size(nested, codec, models, stack),
            other => ModelSize {
                minimum: other.fixed_minimum(),
                known: true,
            },
        };
        size.minimum = size.minimum.saturating_add(field_size.minimum);
        size.known &= field_size.known;
    }
    stack.pop();
    size
}

pub(crate) fn nesting(model: &Model, codec: &str, models: &[Model]) -> Nesting {
    let depths = deepest_occurrences(codec, models);
    let too_deep = |name: &str| {
        depths
            .get(name)
            .is_some_and(|depth| *depth > MAX_NESTED_DEPTH)
    };

    Nesting {
        minimums: nested_minimums(model, codec, models),
        depth_checked: too_deep(&model.name),
        depth_counted: model
            .fields_in(codec)
            .filter_map(|field| field.ty.model_name())
            .filter(|name| {
                reachable(name, codec, models)
                    .iter()
                    .any(|held| too_deep(held))
            })
            .map(str::to_owned)
            .collect(),
        recursive: model
            .fields_in(codec)
            .filter_map(|field| field.ty.model_name())
            .filter(|name| reachable(name, codec, models).contains(model.name.as_str()))
            .map(str::to_owned)
            .collect(),
    }
}

fn deepest_occurrences<'a>(codec: &str, models: &'a [Model]) -> BTreeMap<&'a str, u32> {
    let mut depths: BTreeMap<&str, u32> = models
        .iter()
        .map(|model| (model.name.as_str(), 0))
        .collect();
    let mut settled = false;
    while !settled {
        settled = true;
        for model in models {
            let nested = (depths[model.name.as_str()] + 1).min(MAX_NESTED_DEPTH + 1);
            for name in model
                .fields_in(codec)
                .filter_map(|field| field.ty.model_name())
            {
                if let Some(depth) = depths.get_mut(name).filter(|depth| **depth < nested) {
                    *depth = nested;
                    settled = false;
                }
            }
        }
    }
    depths
}

fn reachable<'a>(start: &'a str, codec: &'a str, models: &'a [Model]) -> BTreeSet<&'a str> {
    let mut found = BTreeSet::new();
    let mut pending = vec![start];
    while let Some(name) = pending.pop() {
        if !found.insert(name) {
            continue;
        }
        if let Some(model) = models.iter().find(|model| model.name == name) {
            pending.extend(
                model
                    .fields_in(codec)
                    .filter_map(|field| field.ty.model_name()),
            );
        }
    }
    found
}

fn check_finite(models: &[Model]) -> Result<(), String> {
    for model in models {
        for codec in &model.codecs {
            let mut found = BTreeSet::new();
            let mut pending = vec![model];
            while let Some(holder) = pending.pop() {
                for field in holder.fields_in(codec) {
                    let WireType::Model(name) = &field.ty else {
                        continue;
                    };
                    if name == &model.name {
                        return Err(format!(
                            "model '{}' field '{}' holds '{name}' inside itself without an array in \
                             between, so codec '{codec}' could never finish encoding it (RFC-0002 §5.3)",
                            holder.name, field.name,
                        ));
                    }
                    if found.insert(name) {
                        pending.extend(models.iter().find(|candidate| &candidate.name == name));
                    }
                }
            }
        }
    }

    Ok(())
}

fn nested_minimums(model: &Model, codec: &str, models: &[Model]) -> BTreeMap<String, u32> {
    model
        .fields_in(codec)
        .filter_map(|field| field.ty.model_name())
        .map(|name| {
            let size = model_size(name, codec, models, &mut Vec::new());
            (name.to_owned(), size.minimum)
        })
        .collect()
}

fn check_array_elements(models: &[Model]) -> Result<(), String> {
    for model in models {
        for codec in &model.codecs {
            for field in model.fields_in(codec) {
                let (WireType::Array(_), Some(element)) = (&field.ty, field.ty.model_name()) else {
                    continue;
                };
                let size = model_size(element, codec, models, &mut Vec::new());
                if size.known && size.minimum == 0 {
                    return Err(format!(
                        "model '{}' field '{}' is an array of '{element}', which encodes to 0 bytes \
                         through codec '{codec}' - every array element must occupy at least 1 byte \
                         (RFC-0002 §6.1); send the count as a u32 instead",
                        model.name, field.name,
                    ));
                }
            }
        }
    }

    Ok(())
}

fn check_nested_codecs(models: &[Model]) -> Result<(), String> {
    for model in models {
        for codec in &model.codecs {
            for field in model.fields_in(codec) {
                let Some(element) = field.ty.model_name() else {
                    continue;
                };
                let Some(referenced) = models.iter().find(|candidate| candidate.name == element)
                else {
                    continue;
                };
                if referenced.codecs.iter().any(|declared| declared == codec) {
                    continue;
                }

                let declares = if referenced.codecs.is_empty() {
                    "no codecs".to_owned()
                } else {
                    format!("only: {}", referenced.codecs.join(", "))
                };
                return Err(format!(
                    "model '{}' field '{}' routes into codec '{codec}', but the model it \
                     references, '{}', declares {declares} - '{}{}Codec' would never be generated",
                    model.name,
                    field.name,
                    referenced.name,
                    referenced.name,
                    model::pascal_case(codec),
                ));
            }
        }
    }

    Ok(())
}

fn check_duplicate_fields(models: &[Model]) -> Result<(), String> {
    for model in models {
        for (index, field) in model.fields.iter().enumerate() {
            if model.fields[..index]
                .iter()
                .any(|kept| kept.name == field.name)
            {
                return Err(format!(
                    "model '{}' declares field '{}' twice",
                    model.name, field.name
                ));
            }
        }
    }
    Ok(())
}

fn check_canonical_field_names(models: &[Model]) -> Result<(), String> {
    for model in models {
        for codec in &model.codecs {
            let mut seen: BTreeMap<(String, String), &str> = BTreeMap::new();
            for field in model.fields_in(codec) {
                let canonical = fingerprint::canonical_field_name(&field.name);
                let key = (canonical.clone(), field.ty.spelling());
                if let Some(previous) = seen.insert(key, &field.name) {
                    return Err(format!(
                        "message '{}.{codec}': fields '{}' and '{}' are both '{canonical}' of \
                         type {} - a fingerprint could not tell them apart, so rename one",
                        model.name,
                        previous,
                        field.name,
                        field.ty.spelling()
                    ));
                }
            }
        }
    }
    Ok(())
}

fn check_message_ids(models: &[Model]) -> Result<(), String> {
    let mut seen: BTreeMap<u32, &str> = BTreeMap::new();

    for message in models.iter().flat_map(|model| model.messages.iter()) {
        if let Some(previous) = seen.insert(message.id, &message.name) {
            return Err(format!(
                "message id collision: '{}' and '{}' both hash to 0x{:08X} - rename one of them",
                previous, message.name, message.id,
            ));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{Schema, WireType};
    use crate::model::{Field, Model};

    fn field(name: &str, ty: &str, codecs: &[&str]) -> Field {
        Field {
            name: name.to_owned(),
            network_type: ty.to_owned(),
            codecs: codecs.iter().map(|codec| (*codec).to_owned()).collect(),
            line: 1,
        }
    }

    fn model(name: &str, codecs: &[&str], fields: Vec<Field>) -> Model {
        Model {
            name: name.to_owned(),
            source: PathBuf::from("src/models.rs"),
            line: 1,
            codecs: codecs.iter().map(|codec| (*codec).to_owned()).collect(),
            fields,
        }
    }

    #[test]
    fn resolves_every_primitive_and_the_composites() {
        assert_eq!(WireType::parse("u32"), Ok(WireType::U32));
        assert_eq!(WireType::parse("string"), Ok(WireType::Str));
        assert_eq!(
            WireType::parse("Array<f64>"),
            Ok(WireType::Array(Box::new(WireType::F64)))
        );
        assert_eq!(
            WireType::parse("Array<Array<u8>>"),
            Ok(WireType::Array(Box::new(WireType::Array(Box::new(
                WireType::U8
            )))))
        );
        assert_eq!(
            WireType::parse("PlayerInfo"),
            Ok(WireType::Model("PlayerInfo".to_owned()))
        );
    }

    #[test]
    fn rejects_a_malformed_composite() {
        assert!(WireType::parse("Array<").is_err());
        assert!(WireType::parse("Array<>").is_err());
        assert!(WireType::parse("Vec<u32>").is_err());
        assert!(WireType::parse("").is_err());
    }

    #[test]
    fn a_spelling_round_trips() {
        for text in ["bool", "u64", "string", "bytes", "Array<Player>", "Player"] {
            assert_eq!(WireType::parse(text).expect("parse").spelling(), text);
        }
    }

    #[test]
    fn a_model_becomes_one_message_per_codec() {
        let schema = Schema::build(&[model(
            "Player",
            &["edge", "unity"],
            vec![
                field("id", "u32", &["edge", "unity"]),
                field("x", "f32", &["edge"]),
            ],
        )])
        .expect("build");

        let names: Vec<&str> = schema.messages().map(|message| &*message.name).collect();
        assert_eq!(names, ["Player.edge", "Player.unity"]);

        let edge = schema.message("Player.edge").expect("edge");
        assert_eq!(edge.fields.len(), 2);
        let unity = schema.message("Player.unity").expect("unity");
        assert_eq!(unity.fields.len(), 1);
        assert_ne!(edge.fingerprint, unity.fingerprint);
    }

    #[test]
    fn models_are_sorted_so_discovery_order_cannot_matter() {
        let one = Schema::build(&[
            model("Zebra", &["edge"], vec![field("id", "u32", &["edge"])]),
            model("Alpha", &["edge"], vec![field("id", "u32", &["edge"])]),
        ])
        .expect("build");
        let other = Schema::build(&[
            model("Alpha", &["edge"], vec![field("id", "u32", &["edge"])]),
            model("Zebra", &["edge"], vec![field("id", "u32", &["edge"])]),
        ])
        .expect("build");

        assert_eq!(one.fingerprint, other.fingerprint);
        assert_eq!(one.models[0].name, "Alpha");
    }

    #[test]
    fn a_nested_field_must_route_into_a_codec_the_referenced_model_declares() {
        let error = Schema::build(&[
            model(
                "Player",
                &["edge"],
                vec![field("info", "PlayerInfo", &["edge"])],
            ),
            model(
                "PlayerInfo",
                &["unity"],
                vec![field("level", "u32", &["unity"])],
            ),
        ])
        .expect_err("dangling nested codec");

        assert!(error.contains("PlayerInfoEdgeCodec"), "{error}");
    }

    #[test]
    fn a_duplicate_model_name_is_an_error() {
        let error = Schema::build(&[
            model("Player", &["edge"], vec![]),
            model("Player", &["edge"], vec![]),
        ])
        .expect_err("duplicate");
        assert!(error.contains("declared twice"), "{error}");
    }

    #[test]
    fn a_duplicate_field_name_is_an_error() {
        let error = Schema::build(&[model(
            "Player",
            &["edge"],
            vec![field("id", "u32", &["edge"]), field("id", "f32", &["edge"])],
        )])
        .expect_err("duplicate field");
        assert!(error.contains("twice"), "{error}");
    }

    #[test]
    fn two_fields_a_fingerprint_could_not_tell_apart_are_an_error() {
        let error = Schema::build(&[model(
            "Player",
            &["edge"],
            vec![field("ID", "u32", &["edge"]), field("Id", "u32", &["edge"])],
        )])
        .expect_err("collision");
        assert!(error.contains("Player.edge"), "{error}");
        assert!(error.contains("both 'id' of type u32"), "{error}");

        let also = Schema::build(&[model(
            "Player",
            &["edge"],
            vec![
                field("player_id", "u32", &["edge"]),
                field("playerId", "u32", &["edge"]),
            ],
        )])
        .expect_err("collision");
        assert!(also.contains("both 'playerid' of type u32"), "{also}");
    }

    #[test]
    fn a_shared_canonical_name_with_different_types_is_allowed() {
        let schema = Schema::build(&[model(
            "Player",
            &["edge"],
            vec![field("ID", "u32", &["edge"]), field("Id", "f32", &["edge"])],
        )])
        .expect("build");

        let swapped = Schema::build(&[model(
            "Player",
            &["edge"],
            vec![field("Id", "f32", &["edge"]), field("ID", "u32", &["edge"])],
        )])
        .expect("build");

        assert_ne!(
            schema.message("Player.edge").expect("one").fingerprint,
            swapped.message("Player.edge").expect("other").fingerprint,
            "the reorder must still be visible"
        );
    }

    #[test]
    fn a_collision_across_codecs_is_not_a_collision() {
        Schema::build(&[model(
            "Player",
            &["edge", "unity"],
            vec![
                field("ID", "u32", &["edge"]),
                field("Id", "u32", &["unity"]),
            ],
        )])
        .expect("two codecs, one field each");

        Schema::build(&[model(
            "Player",
            &["edge"],
            vec![field("id", "u32", &["edge"]), field("Id", "u32", &[])],
        )])
        .expect("the second field is on no wire");
    }

    fn nesting_of(schema: &Schema, message: &str) -> super::Nesting {
        schema.message(message).expect(message).nesting.clone()
    }

    #[test]
    fn a_minimum_size_adds_up_the_nested_fields() {
        let schema = Schema::build(&[
            model(
                "Item",
                &["edge", "unity"],
                vec![
                    field("id", "u32", &["edge", "unity"]),
                    field("name", "string", &["edge"]),
                    field("kind", "u8", &["edge"]),
                ],
            ),
            model(
                "Bag",
                &["edge", "unity"],
                vec![
                    field("items", "Array<Item>", &["edge", "unity"]),
                    field("tags", "Array<u64>", &["edge"]),
                    field("place", "Vector3", &["edge"]),
                ],
            ),
        ])
        .expect("build");

        let edge = schema.message("Bag.edge").expect("Bag.edge");
        let unity = schema.message("Bag.unity").expect("Bag.unity");
        assert_eq!(edge.minimum_size(&WireType::Model("Item".to_owned())), 9);
        assert_eq!(unity.minimum_size(&WireType::Model("Item".to_owned())), 4);
        assert_eq!(edge.minimum_size(&WireType::Model("Vector3".to_owned())), 0);
        assert_eq!(edge.minimum_size(&WireType::U64), 8);
        assert_eq!(
            edge.minimum_size(&WireType::Array(Box::new(WireType::U8))),
            4
        );
    }

    #[test]
    fn an_array_of_a_model_that_encodes_to_nothing_is_refused() {
        for element in ["Array<Empty>", "Array<Array<Empty>>", "Array<Shell>"] {
            let problem = Schema::build(&[
                model("Empty", &["edge"], vec![field("local", "u32", &[])]),
                model("Shell", &["edge"], vec![field("inner", "Empty", &["edge"])]),
                model("Bag", &["edge"], vec![field("items", element, &["edge"])]),
            ])
            .expect_err(element);
            assert!(problem.contains("encodes to 0 bytes"), "{problem}");
            assert!(problem.contains("'Bag' field 'items'"), "{problem}");
        }

        Schema::build(&[
            model(
                "Shell",
                &["edge"],
                vec![field("inner", "Vector3", &["edge"])],
            ),
            model(
                "Bag",
                &["edge"],
                vec![field("items", "Array<Shell>", &["edge"])],
            ),
        ])
        .expect("the size of Vector3 is unknown here, so the decoder checks it");
    }

    #[test]
    fn a_model_that_holds_itself_without_an_array_is_refused() {
        let direct = Schema::build(&[model(
            "Node",
            &["edge"],
            vec![field("next", "Node", &["edge"])],
        )])
        .expect_err("direct");
        assert!(direct.contains("'Node' field 'next'"), "{direct}");

        let mutual = Schema::build(&[
            model("Left", &["edge"], vec![field("right", "Right", &["edge"])]),
            model("Right", &["edge"], vec![field("left", "Left", &["edge"])]),
        ])
        .expect_err("mutual");
        assert!(mutual.contains("could never finish encoding"), "{mutual}");

        Schema::build(&[
            model("Left", &["edge"], vec![field("right", "Right", &["edge"])]),
            model(
                "Right",
                &["edge"],
                vec![field("left", "Array<Left>", &["edge"])],
            ),
        ])
        .expect("an array in between can be empty");
    }

    #[test]
    fn only_models_that_can_pass_the_depth_limit_check_it() {
        let schema = Schema::build(&[
            model(
                "Tree",
                &["edge"],
                vec![
                    field("root", "Node", &["edge"]),
                    field("info", "Info", &["edge"]),
                ],
            ),
            model(
                "Node",
                &["edge"],
                vec![
                    field("children", "Array<Node>", &["edge"]),
                    field("leaf", "Leaf", &["edge"]),
                ],
            ),
            model("Leaf", &["edge"], vec![field("id", "u32", &["edge"])]),
            model("Info", &["edge"], vec![field("id", "u32", &["edge"])]),
        ])
        .expect("build");

        let tree = nesting_of(&schema, "Tree.edge");
        assert!(!tree.depth_checked);
        assert_eq!(Vec::from_iter(&tree.depth_counted), ["Node"]);
        assert!(nesting_of(&schema, "Node.edge").depth_checked);
        assert!(nesting_of(&schema, "Leaf.edge").depth_checked);
        assert!(!nesting_of(&schema, "Info.edge").depth_checked);
    }

    #[test]
    fn only_arrays_on_a_recursive_path_preallocate_less() {
        let schema = Schema::build(&[
            model(
                "Tree",
                &["edge"],
                vec![field("roots", "Array<Branch>", &["edge"])],
            ),
            model(
                "Branch",
                &["edge"],
                vec![
                    field("twigs", "Array<Twig>", &["edge"]),
                    field("leaves", "Array<Leaf>", &["edge"]),
                    field("ids", "Array<u32>", &["edge"]),
                ],
            ),
            model(
                "Twig",
                &["edge"],
                vec![field("branches", "Array<Branch>", &["edge"])],
            ),
            model("Leaf", &["edge"], vec![field("id", "u32", &["edge"])]),
        ])
        .expect("build");
        let elements = |message: &str, element: &str| {
            schema
                .message(message)
                .expect(message)
                .preallocated_elements(&WireType::parse(element).expect(element))
        };

        assert_eq!(elements("Branch.edge", "Twig"), 64);
        assert_eq!(elements("Twig.edge", "Branch"), 64);
        assert_eq!(elements("Branch.edge", "Leaf"), 4096);
        assert_eq!(elements("Branch.edge", "u32"), 4096);
        assert_eq!(elements("Tree.edge", "Branch"), 4096);
    }

    #[test]
    fn a_long_chain_without_recursion_checks_only_past_the_limit() {
        let chain: Vec<Model> = (0..=65)
            .map(|index| {
                let next = format!("M{}", index + 1);
                let fields = if index == 65 {
                    vec![field("id", "u32", &["edge"])]
                } else {
                    vec![field("next", &next, &["edge"])]
                };
                model(&format!("M{index}"), &["edge"], fields)
            })
            .collect();
        let schema = Schema::build(&chain).expect("build");

        assert!(nesting_of(&schema, "M65.edge").depth_checked);
        assert!(!nesting_of(&schema, "M64.edge").depth_checked);
    }
}
