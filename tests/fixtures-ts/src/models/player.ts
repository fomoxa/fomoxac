// The annotated source the TypeScript integration tests exercise - the
// TypeScript counterpart of tests/fixtures/src/models/player.rs: one model
// annotated in place, the generated codecs compiled against that same
// class, and the model RFC-0002 §9.1's version-skew tests decode.

// A field whose network type is another model.
// FOMOXA_MODEL
// FOMOXA_CODEC("edge")
export class PlayerInfo {
    // FOMOXA_FIELD(u32)
    // FOMOXA_CODEC("edge")
    Level: number = 0;
}

// The model RFC-0002 §9.1 is tested against: three fields, and a version
// that appends a fourth.
// FOMOXA_MODEL
// FOMOXA_CODEC("edge", "unity")
export class Player {
    // FOMOXA_FIELD(u32)
    // FOMOXA_CODEC("edge", "unity")
    Id: number = 0;

    // FOMOXA_FIELD(f32)
    // FOMOXA_CODEC("edge")
    X: number = 0;

    // FOMOXA_FIELD(f32)
    // FOMOXA_CODEC("edge")
    Y: number = 0;

    // A network field in no codec: it is written by none of them.
    // FOMOXA_FIELD(u32)
    Unrouted: number = 0;

    // Not a network field at all. Logic and caches stay off the wire.
    Cache: string = "";
}

// Composites: an array of primitives, an array of models, and a nested
// model.
// FOMOXA_MODEL
// FOMOXA_CODEC("edge")
export class Team {
    // FOMOXA_FIELD(PlayerInfo)
    // FOMOXA_CODEC("edge")
    Captain: PlayerInfo = new PlayerInfo();

    // FOMOXA_FIELD(Array<string>)
    // FOMOXA_CODEC("edge")
    Tags: string[] = [];

    // FOMOXA_FIELD(Array<u32>)
    // FOMOXA_CODEC("edge")
    Scores: number[] = [];

    // FOMOXA_FIELD(Array<PlayerInfo>)
    // FOMOXA_CODEC("edge")
    Roster: PlayerInfo[] = [];
}

// A model that is also a message of its own, nested in a field and in an
// array, with fields after both.
// FOMOXA_MODEL
// FOMOXA_CODEC("edge")
export class Squad {
    // FOMOXA_FIELD(Player)
    // FOMOXA_CODEC("edge")
    Leader: Player = new Player();

    // FOMOXA_FIELD(Array<Player>)
    // FOMOXA_CODEC("edge")
    Members: Player[] = [];

    // FOMOXA_FIELD(u32)
    // FOMOXA_CODEC("edge")
    Score: number = 0;
}

// A model that contains itself through an array.
// FOMOXA_MODEL
// FOMOXA_CODEC("edge")
export class Node {
    // FOMOXA_FIELD(Array<Node>)
    // FOMOXA_CODEC("edge")
    Children: Node[] = [];
}
