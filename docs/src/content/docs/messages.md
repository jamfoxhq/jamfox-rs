---
title: Messages between actors
description: Stub, the address of another actor, and its methods; sending with send_to and send_to_with; receiving in on_message and telling who sent it; on_unhandled and every Unhandled reason, with Reason; Nothing; and what a test must do for a message to arrive.
---

An actor sends another actor of its world a message by the receiver's type and key. Whatever
reaches a key first makes its actor. [Actors and worlds: Messages between actors](https://docs.jamfox.com/concepts/actors-and-worlds/#messages-between-actors)
says how the platform delivers them: at the sender's commit, once each, in the order sent, and
retried while the receiver cannot take them. This page is the SDK's API.

## Stub

```rust ignore
pub struct Stub<T = AnyType> { /* private */ }
```

The address of another actor: its type's name and its key. A `Stub<Table>` is typed, made by
`Table::new(key)` ([Actor types and keys](/actor-types/#making-a-stub-to-a-key)), and sends only
`Table`'s messages. A `Stub`, with no parameter, is of no type the compiler knows: `on_message`
says who sent a message with one, and `on_unhandled` whom a message went to. `AnyType` is that
default parameter, an uninhabited enum.

| Method                           | On            | What it gives                                                       |
| -------------------------------- | ------------- | ------------------------------------------------------------------- |
| `actor_type() -> &str`           | any stub      | its type's name, `table`                                            |
| `key_text() -> &str`             | any stub      | its key as the wire writes it, `7`                                  |
| `name() -> String`               | any stub      | its type and key, `table.7`                                         |
| `untyped() -> Stub`              | any stub      | the same actor, untyped; `Stub::from(typed)` does the same          |
| `key() -> T::Key`                | `Stub<T>`     | its key, as its type's key type                                     |
| `is::<T>() -> bool`              | `Stub`        | whether it is an actor of type `T`                                  |
| `cast::<T>() -> Option<Stub<T>>` | `Stub`        | it as a `Stub<T>`, if it is one                                     |

A stub's `Display` is its address, `actor/table.7`. It is `Clone`, `Eq`, `Ord` and `Hash`, so it can
key a `BTreeMap`. It serializes as its address and deserializes from one, refusing an address that
names no actor, or, for a `Stub<T>`, no actor of type `T`. So an actor can keep stubs in its state,
and nothing is kept of a stub but its name, so a stub kept in state is still good after a restart.

## Sending

```rust ignore
pub fn send_to<T: ActorType>(&mut self, to: &Stub<T>, message: T::Message) -> Result<(), Misuse>;
pub fn send_to_with<T: ActorType>(&mut self, to: &Stub<T>, message: T::Message, meta: &[u8])
    -> Result<(), Misuse>;
```

`send_to` sends `to` a message of its type's `Message`, encoded as a message to a player is: its
kind is the variant's name, and its payload the variant's content. It makes the receiver if nothing
has. It is on the handlers' `Ctx` alone, not on `Setup`.

`send_to_with` adds `meta`, up to `META_LIMIT`, 256 bytes, of the sender's own. The meta comes back
with the message to `on_unhandled` if the message does not run, so that the sender can tell which
it was.

Both return `Err(Misuse)` and send nothing for a message a send to a player would refuse, a kind
past 256 bytes or a payload past 64 KiB among them ([Players and views](/players/#sending-to-players)),
and `send_to_with` for a meta past 256 bytes, `Misuse::MetaTooBig`.

```rust no_run
use jamfox::{Ctx, PlayerId};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub enum ToTable {
    Seat { players: Vec<PlayerId> },
}

jamfox::actor_types! { pub Table = "table": ToTable, key u32; }

fn seat(ctx: &mut Ctx, table: u32, players: Vec<PlayerId>) {
    let to = Table::new(table).expect("a number is always a key");
    // The table's number as the meta, to know which table it was if it does not run.
    ctx.send_to_with(&to, ToTable::Seat { players }, &table.to_le_bytes())
        .expect("a table seats a handful of players");
}
```

## Receiving

```rust ignore
fn on_message(state: Pending<'_, Self>, from: Stub, message: <Self::Type as ActorType>::Message)
    -> Result<(), Refusal>;
```

A message reaches the receiver's `on_message`, decoded as its type's `Message`. It is taken as a
command is: read-only until `state.accept()`, or refused with `Err(state.refuse(reason))`, which the
sender hears of in its `on_unhandled`, with the reason ([Commands and refusals](/commands/#pending)).
After `accept()` it cannot refuse: an `Err` then crashes, and the sender hears `Unhandled::Failed`
([Commands and refusals: Refusing after accepting](/commands/#refusing-after-accepting)).
A message whose kind names no variant, or whose payload does not decode, never reaches
`on_message`: it does not run, and its sender hears `Unhandled::NotRun` with the SDK's sentence
saying why, which begins `the game could not read this message: `, and the rest of the receiver's
batch goes on. By default, `on_message` refuses every message, saying `this actor takes no
messages`.

Any actor of the world may send to any other, so check who sent it with `from.is::<T>()` or
`from.cast::<T>()`, which also gives the sender's key:

```rust no_run
use std::collections::BTreeSet;

use jamfox::{Actor, Error, Main, Pending, PlayerId, Refusal, Setup, Snapshot, Stub};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub enum ToLobby {
    Closed,
}

jamfox::actor_types! {
    pub Lobby = "lobby": ToLobby, key Main;
    pub Table = "table": jamfox::Nothing, key u32;
}

#[derive(Deserialize)]
enum Command {}

#[derive(Default, Serialize, Deserialize)]
struct LobbyGame {
    tables: BTreeSet<u32>,
}

impl Actor for LobbyGame {
    type Command = Command;
    type Type = Lobby;
    type Persistence = Snapshot;

    fn start(_: &mut Setup, _: Main) -> Result<Self, Error> {
        Ok(LobbyGame::default())
    }

    fn on_command(_: Pending<'_, Self>, _: PlayerId, command: Command) -> Result<(), Refusal> {
        match command {}
    }

    fn on_message(state: Pending<'_, Self>, from: Stub, message: ToLobby) -> Result<(), Refusal> {
        let Some(table) = from.cast::<Table>() else {
            return Err(state.refuse("only a table tells the lobby anything"));
        };
        match message {
            ToLobby::Closed => {
                let (lobby, _ctx) = state.accept();
                lobby.tables.remove(&table.key());
            }
        }
        Ok(())
    }
}

fn main() {
    jamfox::run::<LobbyGame>()
}
```

The `Message` type is its own so that a page can never send it: a page's kind is read as a
`Command`, and a variant only the `Message` has is no command a page can send. It must be a plain
enum, as `Command` must, or every start fails with advice.

`jamfox::Nothing` is the `Message` of a type that takes no messages: an enum with no variants, so
no message runs, each one's sender hearing `NotRun` with a sentence naming none it takes.

## When a message does not run

```rust ignore
fn on_unhandled(&mut self, ctx: &mut Ctx, to: Stub, kind: &str, meta: &[u8], why: Unhandled);
```

A message that did not run, or will never run, comes back to its sender's `on_unhandled`, once, with whom it went
to, its kind, its meta (empty unless it was sent with `send_to_with`) and why. By default it writes
`jamfox: a <kind> sent to <to> did not run: <why>` to stderr. The sender is not told when a message
has run.

`why` is an `Unhandled`:

| Variant               | When                                                                                          |
| --------------------- | --------------------------------------------------------------------------------------------- |
| `Refused(Reason)`     | the receiver's `on_message` refused it, with this reason                                     |
| `NotRun(String)`      | the receiver did not run it, saying why: its SDK could not read it, or the receiver had ended before it was handled; or the runtime says `the game cannot run just now, so this command did not run`, for a receiver with saved state that has failed to start many times in a row |
| `NoSuchActor`         | the game has no actor type of that name                                                        |
| `TooManyActors`       | the receiver did not exist, and the world already holds as many actors as it may              |
| `TooBig`              | it was over a message's limits; `send_to` refuses those first, so this comes only from a platform whose limits are lower |
| `Failed`              | the receiver crashed on it alone, or, holding no saved state, failed to start ten times in a row, and was deleted |
| `Undelivered(String)` | a reason a newer runtime gives that this build does not know, in the runtime's word for it    |

A receiver that cannot start is tried again with growing waits, so `Failed` or `NotRun` for that
reason comes some four minutes after the message was sent: in a test, its sender hears of it only once the
clock has moved that far, inside `allow_crashes`, since each failed start is a crash.

`Unhandled` is `#[non_exhaustive]`, so a `match` on it needs an arm for the rest. The guide's table
says the same from the platform's side
([Actors and worlds](https://docs.jamfox.com/concepts/actors-and-worlds/#messages-between-actors)).

`Reason` is the receiver's reason, as its SDK wrote it. `reason.read::<T>()` reads it as the type
the receiver refused with, `String` for a sentence, and returns `Err(String)` saying why when it is
no `T`. `reason.as_bytes()` is the raw MessagePack, and its `Display` writes it as JSON.

```rust no_run
use jamfox::{Ctx, Stub, Unhandled};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub enum ToTable {
    Opened,
}

jamfox::actor_types! { pub Table = "table": ToTable, key u32; }

/// What a lobby's on_unhandled might do with a table it could not open.
fn not_opened(ctx: &mut Ctx, to: Stub, kind: &str, why: Unhandled) {
    let Some(table) = to.cast::<Table>() else {
        return eprintln!("a {kind} sent to {to} did not run: {why}");
    };
    let said = match &why {
        Unhandled::Refused(reason) => reason.read::<String>().unwrap_or_else(|e| e),
        Unhandled::NotRun(sentence) => sentence.clone(),
        Unhandled::TooManyActors => "the world holds as many tables as it may".to_owned(),
        Unhandled::Failed => "the table could not run".to_owned(),
        other => other.to_string(),
    };
    #[derive(Serialize)]
    struct NotOpened {
        table: u32,
        why: String,
    }
    if let Err(misuse) = ctx.send_all(NotOpened { table: table.key(), why: said }) {
        eprintln!("{misuse}");
    }
}
```

## In tests

In a test world, a message from one actor to another is handed to its receiver one nanosecond of
the test's clock after its sender committed, never at the same instant, and each further hop, an
answer or a message passed on, takes a nanosecond more. So after the command that sends it, the
receiver has not heard it until the test advances the clock, and a command sent to the receiver
meanwhile waits behind the message and makes `send` panic. Advancing a millisecond delivers the
message and every hop it sets off ([Testing](/testing/#letting-messages-arrive)).
