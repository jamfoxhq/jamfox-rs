---
title: Testing
description: The whole of jamfox::test - World, WorldActor, Player, Connection, Message, Replies, Undelivered, advance, allow_crashes and Crash, profile, store, assets and encoded_size - with the rule that messages between actors need the clock to move, and worked tests of a command, a player's latest view, a refusal, a command the game cannot read, a restart, a timer, two actor types, a crash and a handle.
---

`jamfox test` runs a game's tests in the sandbox its actors run in. What it builds and runs, the
sandbox's rules, fuel and filters are in [Testing a game](https://docs.jamfox.com/guides/testing/).
This page is the test API, `jamfox::test`: a test makes a world of the game's actors, played as
Jamfox plays them, makes its players, saying who each is as the platform would, and connects them
to its actors as their pages would.

Everything in `jamfox::test` but `encoded_size` works only under `jamfox test`, and panics in a
test run any other way, saying so. `jamfox build` refuses an actor that calls it.

## Where tests go

Put an actor type's tests in its own crate, in `src/tests.rs`, with `#[cfg(test)] mod tests;` at
the end of `src/main.rs`, as the [starter](https://github.com/jamfoxhq/starter) does. Then:

- derive `Serialize` on the `Command` as well as `Deserialize`, so that a test can send it;
- derive `Deserialize` on the messages the actor sends, so that a test can read them as their own
  types; or read them as `serde_json::Value`, with `serde_json` as a dependency;
- to send to an actor type of another crate, use that type's `Command` from the crate both can
  name, beside `actor_types!` ([Actor types and keys](/actor-types/#a-game-of-several-actor-types)).

The samples below each stand alone, so each declares the commands it sends. In the actor's own
crate, `use super::*;` gives the test the actor's own types instead.

## The API at a glance

| Item                                                 | What it does                                                          |
| ---------------------------------------------------- | --------------------------------------------------------------------- |
| `World::new() -> World`                              | a fresh world of the game's actors, with nothing in it                |
| `world.actor(type, key) -> WorldActor`               | names one actor of the world; makes nothing                           |
| `world.player(id) -> Player`                         | makes a player whose handle is their id                               |
| `world.player_as(id, &profile) -> Player`            | makes a player with that profile                                      |
| `player.connect(&actor) -> Connection`               | connects the player, as a page opens a stub; the actor hears them arrive |
| `player.try_connect(&actor) -> Result<Connection, Undelivered>` | the same, answering why the world turned them away         |
| `actor.evict()`                                      | stops the actor's instance; the next event starts a new one           |
| `connection.send(&command) -> Result<Replies, Undelivered>` | sends a command as the player's page would                     |
| `connection.received() -> Vec<Message>`              | the messages the actor sent the player since the last read            |
| `connection.disconnect()`                            | closes the connection; the actor hears the player leave               |
| `message.kind()`, `payload()`, `read::<T>()`         | a message's kind, its raw payload, and its payload read as a `T`      |
| `replies.refusal::<T>()`                             | the game's refusal of the command, if it refused it                   |
| `advance(duration)`                                  | moves the test's clock forward, running what comes due on the way     |
| `allow_crashes(\|\| …) -> (R, Vec<Crash>)`           | runs calls in which a crash fails nothing, and lists the crashes      |
| `profile(handle) -> Profile`                         | a player's profile, for `player_as`                                   |
| `store() -> Store`                                   | a store of the test's own, for code that takes a `Store`              |
| `assets(type)`                                       | mounts an actor type's assets at the test's `/`                       |
| `encoded_size(&value) -> usize`                      | how many bytes a value takes in the store                             |

Every call runs whatever its act leads to at the clock's present instant before it returns. Time
passes only when the test advances it, and a message from one actor to another always waits for
the clock to move ([Letting messages arrive](#letting-messages-arrive)).

## World

```rust ignore
pub fn new() -> World;
pub fn actor(&self, actor_type: &str, key: &str) -> WorldActor;
pub fn player(&self, id: &str) -> Player;
pub fn player_as(&self, id: &str, profile: &Profile) -> Player;
```

`World::new()` makes a fresh world, holding no actors, with any number of actors of each of the
game's types to come. A test may make several worlds; they share the test's clock.

`world.actor(type, key)` names the actor with that type and key, compiling the type from the game's
build the first time a test names it. It panics for a type the game lacks, naming those it has.
Naming an actor makes nothing: a player's connect, or another actor's message, makes it, as in
production. `key` is the key as the wire writes it: `"main"`, `"7"`, or for a `json` key the text
its stub gives, `Region::new((4, 7))?.key_text()`.

A test may hold several actors of several types in one world: name each, and connect players to
each.

`world.player(id)` makes the player whose id is `id`, and whose profile's handle is their id.
`world.player_as(id, &profile)` makes one with that profile ([Who a player is](#who-a-player-is)).
Making a player makes nothing in the world: they arrive at an actor when they connect to it. A
player has one profile for the whole of a test, so a world makes each player once: making a player
of the same id again in the same world fails the test, saying
`jamfox::test: the world already has a player alice, and a player has one profile for the whole of a test; use the Player it made`.
Each world has players of its own.

## WorldActor

```rust ignore
pub fn evict(&self);
```

`evict` stops the actor's instance, as a crash or an idle release does: its store, its timers and
its players stay, and the next event starts a new instance from them. Its players should not be
able to tell. It panics for an actor not made yet, which a first connect makes. It is the test that
catches state kept only in memory ([A restart](#a-restart)): a thorough test evicts after every
step, and checks that the players are told exactly what they would have been told without
evictions.

`WorldActor` is `Clone`.

## Player

```rust ignore
pub fn connect(&self, actor: &WorldActor) -> Connection;
pub fn try_connect(&self, actor: &WorldActor) -> Result<Connection, Undelivered>;
```

`connect` connects the player to the actor as a page connects: the actor hears them arrive with
their profile, and what it sends them reaches the `Connection`'s `received()`. One player may
connect to several actors at once, each `Connection` a stub of its own, and every actor is given
the same profile. Connecting a player to an actor they are connected to already panics, saying so;
`disconnect` first. So does connecting them to an actor of another world.

A player's id is held to the rule every player's is. Every id an actor is given outside a test, on
Jamfox or under `jamfox serve`, is 1 to 64 of `A-Z`, `a-z`, `0-9`, `-` and `_`, and a test's
players are held to the same rule, so a test meets only players production could. A test that
makes a player with any other id fails at the player's first connect, saying
`jamfox::test: "bob smith" is not an id a player could have: a player is 1 to 64 of A-Z, a-z, 0-9, '-' and '_'`
([Players and views](/players/#playerid)).

`connect` panics if the world turns the player away; `try_connect` returns why instead. A test
world turns no connect away, so `try_connect` returns `Ok` there; it is for code that
handles a refusal as a page's client hears one. A connect to an actor whose start fails returns a
`Connection`, and its `send` returns `Err(Undelivered::Broken)` (inside `allow_crashes`: outside
it, the failed start fails the test at the connect). A connect that would make a new actor in a
world holding as many actors as it may also returns a `Connection`, whose `send` then panics as not
handled.

## Connection

```rust ignore
pub fn send(&self, command: &impl Serialize) -> Result<Replies, Undelivered>;
pub fn received(&self) -> Vec<Message>;
pub fn disconnect(self);
```

`send` sends a command as the player's page would, and answers once the actor has answered it and
committed, as a page's `send` settles. `command` is a value of the actor's `Command`, written as the
SDK writes a message: the variant's name is the kind and its content the payload. It answers `Ok`
with `Replies` when the actor ran the command, which hold the game's refusal if it refused; or
`Err` with why it did not run, `Undelivered::NotRun` with the SDK's sentence when the actor could
not read it or had ended, or with why it never got through. The answer is the one the actor
recorded, which a page sending the same command again, after a reconnection say, is given too. It panics if nothing
handles the command at the present instant, since whatever holds it up passes only as time does,
and if `command` is no struct or enum variant. The panic says `<kind> from <player> was not handled
at this instant`. The usual causes:

- the actor has a message from another actor still to be handed over, and the command waits
  behind it until the clock moves ([Letting messages arrive](#letting-messages-arrive));
- the actor's key belonged to an actor that ended and has not been deleted yet
  ([Undelivered](#undelivered));
- the actor's world was full when the connect would have made it (above).

`received` is every message the actor sent the player since the last call, in order. Reading
takes them, so a second call with no event between returns nothing
([A player's latest view](#a-players-latest-view)). A refusal is not among them: it is the
command's answer. What `on_connect` sent is there as soon as `connect` returns.

`disconnect` closes the connection, as the player's page closes its stub, and the actor hears them
leave at once. It takes the `Connection` by value, so it cannot be used after it; connect the
`Player` again for a player who comes back. They come back with the same profile.

## Message and Replies

```rust ignore
impl Message {
    pub fn kind(&self) -> &str;
    pub fn payload(&self) -> &[u8];
    pub fn read<T: DeserializeOwned>(&self) -> T;
}

impl Replies {
    pub fn refusal<T: DeserializeOwned>(&self) -> Option<T>;
}
```

`kind()` is the message's kind, the name of the struct or variant the actor sent. `read::<T>()`
reads the payload as a `T`, the game's own type or a `serde_json::Value` to look at it as a page
would, and panics if it is no `T`. `payload()` is the raw MessagePack. Bytes, a field marked
`jamfox::bytes`, have no JSON form, so a message holding them does not read as a
`serde_json::Value`: read it as the game's type, or as a type of the test's own whose field is
marked too ([Bytes](/commands/#bytes)).

`refusal::<T>()` is the reason the game refused the command, read as a `T`: a `String` for a
sentence, the SDK's own sentence for a reason past 4 KiB among them, or the type the game refused
with. It is `None` when the actor took the command. It panics if the reason is no `T`. A command
the SDK could not read is no refusal: `send` answers `Err(Undelivered::NotRun(..))` for it.

## Undelivered

Why a command did not run or never got through, or a player was turned away, as a page's client
hears it:

| Variant         | When                                                                                  |
| --------------- | ------------------------------------------------------------------------------------- |
| `Ended`         | the actor has ended, which closed the player's stub to it for good                    |
| `NotRun(String)` | the actor did not run it, and its SDK said why in this sentence: the game could not read it, or the actor had ended before it was handled. In production the runtime also answers so for an actor with saved state that has failed to start many times in a row, which a test world answers `Broken` |
| `Failed`        | the command's quantum crashed with it alone, so it was dropped; only inside `allow_crashes` |
| `Broken`        | the actor cannot run: its start failed                                                |
| `Busy`          | the actor's queue is full                                                             |
| `Crowded`       | too many connects and commands were already waiting for whatever drives the world     |
| `Full`          | the actor was never made: its world holds as many actors as it may                   |
| `NoSuchActor`   | the game has no actor of the type the player's stub names                             |
| `Replaced`      | the world ended this stub for a later one of the same player's                         |
| `BadId`         | the player's id is one the runtime does not take                                      |
| `Stopped`       | whatever drove the world has stopped                                                  |
| `Other(String)` | a reason a newer runtime gives that this build does not know                          |

`Undelivered` is `#[non_exhaustive]`, so a `match` needs an arm for the rest. It implements
`std::error::Error`, so `?` passes it on from a test that returns a `Result`.

A test meets `Ended`, `NotRun`, `Failed` and `Broken`. The others are what a page's client is told
in production; a test world does not give them. A test world never answers `BadId`, since a test
naming an id no real player has fails at the call instead.

An ended actor is deleted once every message it sent has been answered, and only then does its
key make a fresh actor. One that sent nothing is deleted at once: a player who connects to its key
straight after the end reaches the fresh actor, whose `on_connect` runs within the `connect`. One
that sent a message before ending, as a table that tells its lobby it closed does, is deleted
later: in this release, the key's next actor is made 200 ms after the end on the test's clock.
Until then a player connected to the key hears nothing, and their `send` panics as not handled. So
a test that reconnects to an ended actor's key advances the clock a second first, as the SDK's
[example](https://github.com/jamfoxhq/jamfox-rs/tree/v0.5.0/example) does.

## Players' ids in a test

A test names a player by text: `world.player("alice")`. To compare with an id the actor sends, or
to call a game function that takes one, make a `PlayerId` from the same text:

```rust
use jamfox::PlayerId;

fn main() {
    let alice: PlayerId = "alice".parse().expect("alice is a player id");
    assert_eq!(alice, "alice");
}
```

[Players and views](/players/#playerid) lists every way to make one.

## The clock

```rust ignore
pub fn advance(by: Duration);
```

A test's clock starts at midnight UTC on 1 January 2000 and reads one instant until the test moves
it: `SystemTime::now()` reads the same in the test and in every actor, until `advance`. Moving it
runs everything that comes due on the way, in order: timers, and messages between actors. It
panics if a quantum on the way crashes outside `allow_crashes`. Sleeping is a crash in a test as it
is in an actor; move the clock instead.

The clock counts in nanoseconds, and "the next instant" below is one nanosecond later.

What needs the clock to move:

- **A timer**, which fires once the clock reaches its instant. One set for now, or for the past,
  fires at the next instant. Each further part of a timer's handler that returns `Next::Again`
  runs at the instant after the last.
- **A message from one actor to another**, and the notice that comes back to its sender's
  `on_unhandled` when it does not run (below).

What does not: a player's `send`, which answers once the actor has handled it; `connect` and what
`on_connect` sends; `disconnect`; `evict`.

## Letting messages arrive

In a test world, a message from one actor to another is handed to its receiver at the instant
after the one its sender committed at, never at the same instant. So after a command whose handler
sends a message, the receiver has not heard it until the test advances the clock. Each hop of an
exchange takes an instant of its own:

| What the test waits for                                              | Instants the clock must move |
| -------------------------------------------------------------------- | ---------------------------- |
| one message, to an actor that exists                                 | 1                            |
| one message that makes its receiver                                  | 1                            |
| a message and the message its receiver sends back                    | 2                            |
| a chain of three hops, A to B to C to A                              | 3                            |
| a message its receiver refuses, and its sender's `on_unhandled`      | 2                            |

`advance` runs every instant on the way, in order, including the hops that what ran then sets
off. So one call delivers as many hops as it has nanoseconds: `advance(Duration::from_nanos(1))`
delivers one hop and not its answer, `from_nanos(2)` a round trip, and one millisecond any exchange
a game makes. Two things one advance does not cover:

- **What is sent at the instant an advance ends.** It is handed over a nanosecond later, so only
  the next advance delivers it. A timer that fires at the end of `advance(Duration::from_secs(60))`
  and messages another actor needs another advance before the receiver has heard it.
- **A command to the receiver meanwhile.** A command sent to an actor that has a message still to
  be handed over waits behind that message, and `send` panics as not handled at this instant. Send
  it after the advance.

So a test that sends a command whose handler messages another actor, then talks to that actor,
advances the clock first. Without it, a table the lobby has just opened is found as it was before
the lobby's message: connecting to it runs its `on_connect` before the message, and a command to it
panics.

```rust ignore
/// Hands over the messages between actors that the last call set off, their answers, and any
/// chain they start, and fires every timer due within the next millisecond.
fn settle() {
    jamfox::test::advance(std::time::Duration::from_millis(1));
}
```

`settle()` moves the clock a millisecond, so a test that checks times or timers counts it.
[Two actor types exchanging a message](#two-actor-types-exchanging-a-message) uses it.

## Expecting a crash

```rust ignore
pub fn allow_crashes<R>(calls: impl FnOnce() -> R) -> (R, Vec<Crash>);

#[non_exhaustive]
pub struct Crash {
    pub actor: String,
    pub reason: String,
}
```

A crash in an actor fails the test at the call that ran it, saying why and what the actors wrote,
unless the call is made inside `allow_crashes`. Inside it, the worlds do what they do in
production: a command whose quantum crashed alone is dropped, and `send` returns
`Err(Undelivered::Failed)`; a timer's firing is tried again later. It returns what `calls` returned
and every crash that happened. A `Crash`'s `actor` names the world and the actor, as
`<world>/<type>.<key>`, and its `reason` is the runtime's.

A crash after `allow_crashes` returns, a firing's next try say, fails the test as any other, so a
test of how a game recovers from a crash advances the clock inside it.

`#[should_panic]` tests never run under `jamfox test`: check a `Result`, a refusal or a crash
instead ([Testing a game](https://docs.jamfox.com/guides/testing/#running-the-tests)).

## Who a player is

```rust ignore
pub fn profile(handle: &str) -> Profile;
```

A player connects with a profile, as on Jamfox, and the actor's `on_connect` and `ctx.players()`
give it ([Players and views: Player](/players/#player)). `world.player_as("alice", &profile("ada-l"))`
makes `alice` with the handle `ada-l`, and `world.player("alice")` makes her with the handle
`alice`. `jamfox::test::profile(handle)` makes the `jamfox::Profile` to make a player with, the one
way a test makes one. Its fields are Rust's, so a misspelt one fails to
compile. A field `Profile` gains later takes its default there, and gets a method of its own to set
it. The platform guarantees a handle's shape ([Players and views: Profile](/players/#profile)); a
test may give any.

The profile belongs to the player, not to a connection: it is the one they arrive with at every
actor they connect to, and again at each connect after a disconnect. It does not change for the
whole of the test.

## store, assets and encoded_size

```rust ignore
pub fn store() -> Store;
pub fn assets(actor_type: &str);
pub fn encoded_size(value: &impl Serialize) -> usize;
```

`store()` is a `Store` over the test's own store, for testing code that takes a `&Store` or a
`&mut Store`. It is empty when the test begins, and every `Store` a test makes is the same one.

`assets(type)` mounts the assets of that actor type at the test's `/`, as every actor of the type
has them, so `std::fs::read_to_string("/intro.txt")` reads what an actor would. A test sees no
assets until it names a type, and naming another replaces the first. It panics for a type the game
lacks.

`encoded_size(&value)` is how many bytes `value` takes as the store writes it, which is what the
store's 4 KiB limit for a row bounds. Test the largest state a `Snapshot` actor can reach, and the
largest row, against it. It works in any test, even a plain `cargo test`, and panics for a value
that cannot be written.

```rust no_run test_harness
use jamfox::PlayerId;
use serde::Serialize;

#[derive(Serialize)]
struct Seat {
    player: PlayerId,
    score: u32,
}

#[derive(Serialize)]
struct Table {
    seats: Vec<Seat>,
}

#[test]
fn a_full_table_fits_in_one_row() {
    let seats = (0..8)
        .map(|n| Seat { player: "x".repeat(64).parse().unwrap(), score: u32::MAX - n })
        .collect();
    assert!(jamfox::test::encoded_size(&Table { seats }) < 4096);
}

#[test]
fn the_test_store_reads_back_what_it_wrote() {
    let mut store = jamfox::test::store();
    store.set("scores", "ada", &3u32).unwrap();
    assert_eq!(store.get::<u32>("scores", "ada"), Ok(Some(3)));
}
```

## The actor the worked tests drive

The tests below drive this actor type, `counter`, one actor that every player shares:

```rust no_run
use std::time::Duration;

use jamfox::{
    Actor, Ctx, Error, Main, Next, Pending, Player, PlayerId, Refusal, Setup, Snapshot, Timer,
    within,
};
use serde::{Deserialize, Serialize};

jamfox::actor_types! { Counter = "counter": jamfox::Nothing, key Main; }

// Serialize too, so that its tests can send it.
#[derive(Serialize, Deserialize)]
enum Command {
    /// Adds `by`, from 1 to 10, and tells everyone.
    Increment { by: i64 },
    /// Tells everyone the value again, `after_secs` from now.
    Remind { after_secs: u64 },
    /// Keeps a note. The state is one row of at most 4 KiB, so a note too long crashes the save.
    Note { text: String },
}

// Deserialize too, so that its tests can read it.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Value {
    value: i64,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Reminder {
    value: i64,
}

#[derive(Default, Serialize, Deserialize)]
struct Count {
    value: i64,
    notes: Vec<String>,
}

impl Actor for Count {
    type Command = Command;
    type Type = Counter;
    type Persistence = Snapshot;

    fn start(_: &mut Setup, _: Main) -> Result<Self, Error> {
        Ok(Count::default())
    }

    fn on_connect(&mut self, ctx: &mut Ctx, player: &Player) {
        ctx.send(&player.id, Value { value: self.value }).expect("a number is never too big");
    }

    fn on_command(state: Pending<'_, Self>, _: PlayerId, command: Command) -> Result<(), Refusal> {
        match command {
            Command::Increment { by } => {
                state.check(within("Increment.by", by, 1..=10))?;
                let (count, ctx) = state.accept();
                count.value += by;
                ctx.send_all(Value { value: count.value }).expect("a number is never too big");
            }
            Command::Remind { after_secs } => {
                let (_, ctx) = state.accept();
                let at = ctx.now() + Duration::from_secs(after_secs);
                ctx.set_timer("remind", at);
            }
            Command::Note { text } => state.accept().0.notes.push(text),
        }
        Ok(())
    }

    fn on_timer(&mut self, ctx: &mut Ctx, _timer: Timer) -> Next {
        if let Err(misuse) = ctx.send_all(Reminder { value: self.value }) {
            eprintln!("{misuse}");
        }
        Next::Done
    }
}

fn main() {
    jamfox::run::<Count>()
}
```

In the counter's own crate, `src/main.rs` would end with `#[cfg(test)] mod tests;`, and each test
below would be in `src/tests.rs`, with `use super::*;` in place of its own declarations.

## A command and what players receive

```rust no_run test_harness
use jamfox::test::World;
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
enum Command {
    Increment { by: i64 },
}

#[derive(Deserialize, Debug, PartialEq)]
struct Value {
    value: i64,
}

#[test]
fn an_increment_reaches_every_player() {
    let world = World::new();
    let counter = world.actor("counter", "main");
    let alice = world.player("alice").connect(&counter);
    let bob = world.player("bob").connect(&counter);
    // What on_connect sent each of them.
    assert_eq!(alice.received()[0].read::<Value>(), Value { value: 0 });
    bob.received();

    let replies = alice.send(&Command::Increment { by: 3 }).expect("the command got through");
    assert_eq!(replies.refusal::<String>(), None);

    for player in [&alice, &bob] {
        let messages = player.received();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].kind(), "Value");
        // As a page reads it.
        assert_eq!(messages[0].read::<serde_json::Value>(), serde_json::json!({ "value": 3 }));
    }
}
```

## A player's latest view

A game that sends each player their whole view on every change, as
[One kind for every view](/recipes/#one-kind-for-every-view-with-serdetag) does, leaves a test
asking what the page shows now. `received()` cannot answer twice, since its second read with no
event between is empty, so a test keeps the newest view itself:

```rust no_run test_harness
use jamfox::test::{Connection, World};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
enum Command {
    Increment { by: i64 },
}

#[derive(Deserialize, Debug, PartialEq)]
struct Value {
    value: i64,
}

/// A player's connection, and the newest view of one kind they have been sent on it.
struct Viewer<V> {
    player: Connection,
    kind: &'static str,
    view: Option<V>,
}

impl<V: DeserializeOwned> Viewer<V> {
    fn new(player: Connection, kind: &'static str) -> Self {
        Viewer { player, kind, view: None }
    }

    /// What the player's page shows now: the newest view sent since the last look, or else the
    /// one kept from it.
    fn view(&mut self) -> &V {
        let received = self.player.received();
        if let Some(newest) = received.iter().rev().find(|m| m.kind() == self.kind) {
            self.view = Some(newest.read());
        }
        self.view.as_ref().expect("the player has been sent a view")
    }
}

#[test]
fn the_view_stays_until_a_command_changes_it() {
    let world = World::new();
    let counter = world.actor("counter", "main");
    let mut alice = Viewer::<Value>::new(world.player("alice").connect(&counter), "Value");
    assert_eq!(alice.view(), &Value { value: 0 });
    // Nothing happened between, so nothing new reached alice, and her view is the one kept.
    assert_eq!(alice.view(), &Value { value: 0 });

    alice.player.send(&Command::Increment { by: 4 }).expect("the command got through");
    assert_eq!(alice.view(), &Value { value: 4 });
}
```

A test of exactly which messages an act sent reads `received()` itself, as
[A command and what players receive](#a-command-and-what-players-receive) does: `view()` keeps the
newest of one kind and drops the rest.

## A refusal

```rust no_run test_harness
use jamfox::test::World;
use serde::Serialize;

#[derive(Serialize)]
enum Command {
    Increment { by: i64 },
}

#[test]
fn an_increment_out_of_range_is_refused_and_changes_nothing() {
    let world = World::new();
    let alice = world.player("alice").connect(&world.actor("counter", "main"));
    alice.received();

    let replies = alice.send(&Command::Increment { by: 11 }).expect("the command got through");
    assert_eq!(
        replies.refusal::<String>().as_deref(),
        Some("Increment.by is 11, above its maximum of 10")
    );
    // A refusal is the command's answer, not a message: nothing else reached alice.
    assert!(alice.received().is_empty());
}
```

## A command the game cannot read

A command of a kind the actor's `Command` has no variant for, as a page of another version might
send, does not run, and the actor goes on:

```rust no_run test_harness
use jamfox::test::{Undelivered, World};
use serde::Serialize;

#[derive(Serialize)]
enum Command {
    Increment { by: i64 },
}

#[derive(Serialize)]
enum Stale {
    Reset,
}

#[test]
fn a_command_the_counter_cannot_read_does_not_run() {
    let world = World::new();
    let alice = world.player("alice").connect(&world.actor("counter", "main"));

    let sent = alice.send(&Stale::Reset);
    assert!(
        matches!(&sent, Err(Undelivered::NotRun(sentence))
            if sentence.starts_with("the game could not read this command")),
        "{sent:?}"
    );
    // Nothing crashed: the counter takes the next command.
    let replies = alice.send(&Command::Increment { by: 1 }).expect("the command got through");
    assert_eq!(replies.refusal::<String>(), None);
}
```

## A restart

```rust no_run test_harness
use jamfox::test::World;
use serde::Serialize;

#[derive(Serialize)]
enum Command {
    Increment { by: i64 },
}

#[test]
fn the_value_survives_a_new_instance() {
    let world = World::new();
    let counter = world.actor("counter", "main");
    let alice = world.player("alice").connect(&counter);
    alice.send(&Command::Increment { by: 2 }).unwrap();

    // The next event starts a new instance from what was saved, so state kept only in memory
    // would be lost here.
    counter.evict();
    alice.send(&Command::Increment { by: 5 }).unwrap();

    let last = alice.received().pop().expect("a value was sent");
    assert_eq!(last.read::<serde_json::Value>()["value"], 7);
}
```

A thorough test evicts after every step, and checks that each player is told exactly what they
would have been told without it.

## A timer firing

```rust no_run test_harness
use std::time::Duration;

use jamfox::test::{World, advance};
use serde::Serialize;

#[derive(Serialize)]
enum Command {
    Remind { after_secs: u64 },
}

#[test]
fn a_reminder_comes_when_its_time_has_passed() {
    let world = World::new();
    let alice = world.player("alice").connect(&world.actor("counter", "main"));
    alice.received();
    alice.send(&Command::Remind { after_secs: 60 }).unwrap();

    advance(Duration::from_secs(59));
    assert!(alice.received().is_empty(), "too early");
    advance(Duration::from_secs(1));
    let kinds: Vec<String> = alice.received().iter().map(|m| m.kind().to_owned()).collect();
    assert_eq!(kinds, ["Reminder"]);
}
```

## Two actor types exchanging a message

This drives the SDK's [example](https://github.com/jamfoxhq/jamfox-rs/tree/v0.5.0/example): a
player's `Open` to the lobby makes the lobby send the table `Opened`, and the table then welcomes
whoever connects with who opened it. The table's command is declared beside `actor_types!`, so
that the lobby's tests can send it.

```rust no_run test_harness
use std::time::Duration;

use jamfox::test::{Undelivered, World};
use serde::Serialize;
use serde_json::json;

/// The lobby's command, as the lobby's own crate declares it.
#[derive(Serialize)]
enum Command {
    Open { table: u32 },
}

/// The table's command, from the crate both name.
#[derive(Serialize)]
enum TableCommand {
    Close,
}

/// Lets the messages between actors that the last call sent arrive, and their answers.
fn settle() {
    jamfox::test::advance(Duration::from_millis(1));
}

#[test]
fn a_table_opened_from_the_lobby_knows_who_opened_it() {
    let world = World::new();
    let lobby = world.actor("lobby", "main");
    let alice = world.player("alice").connect(&lobby);
    alice.send(&Command::Open { table: 7 }).expect("the lobby takes it");
    // The lobby's Opened reaches table.7 only once the clock has moved on.
    settle();

    let bob = world.player("bob").connect(&world.actor("table", "7"));
    let welcome = bob.received().into_iter().find(|m| m.kind() == "Welcome").expect("welcomed");
    assert_eq!(welcome.read::<serde_json::Value>(), json!({ "key": 7, "opened_by": "alice" }));

    // Closing the table tells the lobby, which lists it no longer, and ends the table.
    bob.send(&TableCommand::Close).expect("the table takes it");
    settle();
    let lists: Vec<serde_json::Value> = alice
        .received()
        .iter()
        .filter(|m| m.kind() == "Tables")
        .map(|m| m.read())
        .collect();
    assert_eq!(lists.last(), Some(&json!({ "tables": [] })));
    assert!(matches!(bob.send(&TableCommand::Close), Err(Undelivered::Ended)));
}
```

Without the first `settle()`, bob's connect makes table.7 before the lobby's message has been
handed over, so the welcome its `on_connect` sends says `"opened_by": null`, and the assertion
fails. Without the second, the lobby has not heard `Closed`, and its last list still holds table 7.

## A crash expected

```rust no_run test_harness
use jamfox::test::{Undelivered, World, allow_crashes};
use serde::Serialize;

#[derive(Serialize)]
enum Command {
    Increment { by: i64 },
    Note { text: String },
}

#[test]
fn a_note_too_long_to_save_is_dropped_and_the_counter_carries_on() {
    let world = World::new();
    let alice = world.player("alice").connect(&world.actor("counter", "main"));

    // The state is one row of at most 4 KiB, so its save panics, which crashes the quantum.
    let note = Command::Note { text: "x".repeat(5000) };
    let (sent, crashes) = allow_crashes(|| alice.send(&note));
    assert!(matches!(sent, Err(Undelivered::Failed)), "{sent:?}");
    assert_eq!(crashes.len(), 1);
    assert!(crashes[0].actor.ends_with("counter.main"), "{}", crashes[0].actor);

    // The crash dropped the note alone: the actor carries on from its last commit.
    let replies = alice.send(&Command::Increment { by: 1 }).unwrap();
    assert_eq!(replies.refusal::<String>(), None);
}
```

## A handle

This drives the room on [Players and views: Showing handles](/players/#showing-handles), which
sends everyone the handles of who is here as each player arrives and leaves.

```rust no_run test_harness
use jamfox::test::{World, profile};
use serde_json::json;

#[test]
fn everyone_is_shown_by_their_handle() {
    let world = World::new();
    let room = world.actor("room", "main");
    let alice = world.player_as("alice", &profile("ada-l")).connect(&room);
    assert_eq!(alice.received()[0].read::<serde_json::Value>(), json!({ "names": { "alice": "ada-l" } }));

    // Made by id alone, bob's handle is his id.
    let bob = world.player("bob").connect(&room);
    let names = json!({ "names": { "alice": "ada-l", "bob": "bob" } });
    assert_eq!(alice.received()[0].read::<serde_json::Value>(), names);
    assert_eq!(bob.received()[0].read::<serde_json::Value>(), names);

    // A new instance knows them both, with their handles, with nothing kept.
    room.evict();
    bob.disconnect();
    assert_eq!(alice.received()[0].read::<serde_json::Value>(), json!({ "names": { "alice": "ada-l" } }));
}
```

## What a test cannot do

- **Send an actor a message as another actor.** A test acts as players only: it reaches an actor
  by commands, connects and disconnects, and the clock. To
  test what an actor does with a message, drive the actor that sends it.
- **Read an actor's store or state.** A test sees what the actor sends its players. `store()` is the
  test's own store, not an actor's.
- **Run `#[should_panic]` tests**, which `jamfox test` reports as ignored and never runs.
- **Sleep, start threads or reach the network**, as an actor cannot
  ([Testing a game: The sandbox](https://docs.jamfox.com/guides/testing/#the-sandbox)).
- **Move the clock back.** It only goes forward, with `advance`.
- **Give a player a new profile.** A player has one profile for the whole of a test, so a test
  cannot make `on_connect` run with a changed profile for a player the actor already knows.
