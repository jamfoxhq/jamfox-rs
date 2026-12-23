---
title: Actor types and keys
description: Declaring a game's actor types with actor_types!, what it makes, the key types (String, PlayerId, integers, Main, your own Key, and json keys) and how each is written, unique_key, the ActorType trait, and laying out a game of several actor types with a shared types crate.
---

A world holds any number of actors of each actor type, each named by its type and a key, such as
`table.7` ([Actors and worlds](https://docs.jamfox.com/concepts/actors-and-worlds/)). A game declares
its actor types once, with `actor_types!`, and each actor type's crate names its own with
`type Type`.

## actor_types!

```rust
use jamfox::Main;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub enum ToTable {
    Seat { players: u32 },
}

#[derive(Serialize, Deserialize)]
pub enum ToRegion {
    Arrive,
}

jamfox::actor_types! {
    // Rust name = name in jamfox.toml: what other actors may send it, key its key type;
    pub Lobby = "lobby": jamfox::Nothing, key Main;
    pub Table = "table": ToTable, key u32;
    pub Region = "region": ToRegion, key json (i32, i32);
}

fn main() -> Result<(), jamfox::Misuse> {
    assert_eq!(Lobby::new(Main)?.to_string(), "actor/lobby.main");
    assert_eq!(Table::new(7u32)?.to_string(), "actor/table.7");
    assert_eq!(Region::new((4, 7))?.to_string(), "actor/region.WzQsN10");
    Ok(())
}
```

Each line is `[visibility] RustName = "name": Message, key KeyType;`, or `key json KeyType;` for a
key written as JSON. Doc comments and other attributes before a line go on the type it makes.

- **`"name"`** is the actor type's name in `jamfox.toml`, `[actors.<name>]`: 1 to 40 of `a-z`, `0-9`
  and `-`, starting with a letter or digit. An actor whose crate declares another name than the one
  Jamfox started it as fails every start, saying to make them the same.
- **`Message`** is what other actors may send it: an enum deriving `Serialize` and `Deserialize`,
  or `jamfox::Nothing` for an actor type that takes none ([Messages between actors](/messages/)).
- **`KeyType`** is what its keys are (below).

For each line it makes an uninhabited enum, `RustName`, that implements `jamfox::ActorType`, and
`RustName::new(key)`, the [`Stub`](/messages/#stub) to the actor with that key. An actor type's own
crate says which it is with `type Type = RustName;`.

## Keys

A key on the wire is 1 to 64 of `A-Z`, `a-z`, `0-9`, `-` and `_`. `jamfox::key::is_key(text)` says
whether `text` is one. Each actor type writes its keys one of two ways.

**As text**, for a key type that implements `jamfox::key::Key`:

| Key type                                     | Written as                                   |
| -------------------------------------------- | -------------------------------------------- |
| `String`                                     | itself                                       |
| `PlayerId`                                   | the id                                       |
| `i8` to `i128`, `isize`, `u8` to `u128`, `usize` | its decimal digits, `7` or `-3`          |
| `Main` (`jamfox::Main`)                      | `main`, and it reads no other text           |
| your own type implementing `Key`             | whatever its `to_key` writes                 |

**As JSON**, with `key json T`, for any `T` that implements `Serialize` and `Deserialize`: the
unpadded base64url of its JSON, so `(4, 7)`, whose JSON is `[4,7]`, is `WzQsN10`. About 48 bytes of
JSON fit in a key. A map's JSON has no fixed order, and JavaScript writes a float differently, so
neither belongs in a key.

`Main` is for a type with one actor, `lobby.main`: a page that names any other key of the type
reaches an actor that ends at once, so the type has no actor but `main`.

The `Key` trait is yours to implement, for a key type that refuses some values:

```rust
use jamfox::key::Key;

/// A seat at a table of four: 0 to 3, and nothing else.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Seat(u8);

impl Key for Seat {
    fn to_key(&self) -> String {
        self.0.to_string()
    }

    fn from_key(text: &str) -> Option<Seat> {
        let seat: u8 = text.parse().ok()?;
        (seat < 4).then_some(Seat(seat))
    }
}

jamfox::actor_types! { pub Chair = "chair": jamfox::Nothing, key Seat; }

fn main() {
    assert_eq!(Chair::new(Seat(2)).unwrap().key(), Seat(2));
    // A seat the type refuses makes no stub.
    assert!(Chair::new(Seat(9)).is_err());
}
```

A key that is not one its type writes, such as `chair.9` here, `table.007` for a `u32` key that
writes `7`, or `lobby.x` for `Main`, ends its actor at once, before any of the game's code runs
([Ending an actor](/ending/#keys-the-type-does-not-write)). A `key json` type can refuse values the
same way, with `#[serde(try_from = "…")]`.

`jamfox::key::Encoding`, `jamfox::key::Text` and `jamfox::key::Json` are how `actor_types!` writes
keys. `Encoding` is sealed: a game names none of them.

## Making a stub to a key

`RustName::new(key)` is `Stub::new`, which returns `Err(Misuse)` and makes no stub for:

- `Misuse::NotAKey`: the key's text is not 1 to 64 of the allowed characters, such as a `String`
  with a space in it, or a `json` key whose JSON is too long;
- `Misuse::Unwritable`: a `json` key serde_json cannot write, such as a map whose keys are not
  strings;
- `Misuse::KeyUnread`: a key its own type does not read back, from a `Key` whose `from_key` does not
  read what its `to_key` writes.

A key that is one by construction, an integer, a `PlayerId`, `Main` or a fixed word, may `expect`
it. `new` takes anything that converts into the key type, so `Table::new(7u32)`, `Lobby::new(Main)`
and, for a `String` key, `Room::new("7")` all work.

## unique_key

```rust ignore
pub fn unique_key() -> String;
```

A key of 128 random bits, written as 22 characters of `A-Z`, `a-z`, `0-9`, `-` and `_`: so unlikely
to be one any actor has had that a game may take it to be new, for an actor made once and named by
nothing else, such as a room a lobby opens. Nothing checks that it is unused. It is
`jamfox::unique_key` and `jamfox::key::unique_key`. Use it with a `String` key type:

```rust
jamfox::actor_types! { pub Room = "room": jamfox::Nothing, key String; }

fn main() {
    let key = jamfox::unique_key();
    assert_eq!(key.len(), 22);
    assert!(jamfox::key::is_key(&key));
    let room = Room::new(key).expect("a unique key is a key");
    assert_eq!(room.key_text().len(), 22);
}
```

[Recipes](/recipes/#a-lobby-that-opens-rooms) has a lobby that opens rooms this way.

## The ActorType trait

```rust ignore
pub trait ActorType: /* sealed */ 'static {
    const NAME: &'static str;
    type Message: Serialize + DeserializeOwned;
    type Key;
    fn encode(key: &Self::Key) -> Result<String, String>;
    fn decode(text: &str) -> Option<Self::Key>;
}
```

Only `actor_types!` implements it. `NAME`, `Message` and `Key` are as declared, `encode` writes a
key's text, or says why it cannot, and `decode` reads one back. A game reads `Table::NAME` at most;
the rest is the SDK's.

## A game of several actor types

Declare every actor type of the game in one crate that every actor crate depends on, with the
messages they send each other, so that a sender and its receiver agree on both by construction.
The SDK's [example](https://github.com/jamfoxhq/jamfox-rs/tree/v0.3.0/example) is laid out so:

```text
jamfox.toml          [actors.lobby] rust = "lobby", [actors.table] rust = "table"
Cargo.toml           the workspace: members lobby, table and types
types/src/lib.rs     actor_types!, the messages, and the table's commands
lobby/src/main.rs    the lobby: type Type = Lobby; fn main() { jamfox::run::<LobbyGame>() }
table/src/main.rs    the table: type Type = Table; fn main() { jamfox::run::<TableGame>() }
```

Its types crate:

```rust
use jamfox::{Main, PlayerId};
use serde::{Deserialize, Serialize};

jamfox::actor_types! {
    // One lobby, `lobby.main`: a page that names another key reaches an actor that ends at once.
    pub Lobby = "lobby": ToLobby, key Main;
    // A table is numbered, which its key writes as the number's text: `table.7`.
    pub Table = "table": ToTable, key u32;
}

/// What a table tells the lobby.
#[derive(Serialize, Deserialize)]
pub enum ToLobby {
    /// The table is ending, so the lobby lists it no longer.
    Closed,
}

/// What a player tells a table.
#[derive(Serialize, Deserialize)]
pub enum TableCommand {
    /// Tells the lobby, and ends the table.
    Close,
}

/// What the lobby tells a table.
#[derive(Serialize, Deserialize)]
pub enum ToTable {
    /// A player opened the table from the lobby.
    Opened { by: PlayerId },
}
```

The table's `Command` lives here, not in the table's crate, so that the lobby's tests can send it
to a table ([Testing](/testing/#two-actor-types-exchanging-a-message)). Each actor crate depends on
it as a workspace dependency, `tables-types = { path = "types" }`.
