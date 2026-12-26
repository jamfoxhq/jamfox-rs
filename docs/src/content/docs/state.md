---
title: State and the store
description: What the SDK keeps of an actor's state - Snapshot, the whole state saved at every change, or Manual, rows the actor writes itself - the store's API (get, list, set, delete, delete_prefix) with its errors and limits, migrating stored values, and what survives a new instance.
---

An actor's state lives in its store, not in memory ([State](https://docs.jamfox.com/concepts/state/)).
Each actor type chooses, with `type Persistence`, whether the SDK keeps its state for it:

- **`Snapshot`**: the SDK saves the whole state, and every later instance restores it. The actor
  type's own fields are its state. For small state.
- **`Manual`**: the SDK saves nothing. The actor writes what must last as rows of the store, a row
  at a time. For state that grows.

Both are uninhabited enums, named only as the persistence: `type Persistence = Snapshot;`. The
`Persistence` trait is sealed, so these two are the only ones.

## Snapshot

The SDK saves the state as one row, in the collection `sdk:state` under the key `""`, at the end of
every quantum that changed it, in the same commit as everything else the quantum did. So:

- the actor type must implement `Serialize` and `Deserialize`, or the build fails;
- `start` runs once in the actor's life, and every later instance restores the state instead;
- `resume` runs on every instance, to rebuild what is not saved, such as a `#[serde(skip)]` field.

To tell whether a quantum changed the state, the SDK encodes the whole state at the end of every
quantum and compares it with the row it last saved. That costs fuel in proportion to the state's
size, in every quantum.

The state is one row, and a row's value is at most 4 KiB
([Limits: Store and state](https://docs.jamfox.com/concepts/limits/#store-and-state)). A save past
it panics with advice, which crashes the quantum, and the state stays what it last was. A state
over the limit straight out of `start` fails every start. Test the largest state your game allows
with [`encoded_size`](/testing/#store-assets-and-encoded_size); binary data is smaller marked
`jamfox::bytes` ([Bytes](/commands/#bytes)). State that grows, such as players, moves or a map,
goes in rows of its own, and a single value bigger than a row in rows of a fixed size
([Recipes: A large value in chunked rows](/recipes/#a-large-value-in-chunked-rows)).

A saved state must read back as the same value:

- **A saved state that no longer reads as the type**, after a version that changed it, fails the
  start, with advice: give a field added since `#[serde(default)]`.
- **A state that would not read back** crashes the quantum rather than being saved: a field skipped
  when saving, as `#[serde(skip_serializing_if)]` skips one, needs `#[serde(default)]`.
- **A value that reads back as another** changes at every new instance, and the SDK cannot see it:
  `Option<Option<T>>` writes `Some(None)` as nil, which reads back as `None`, and a field serde
  skips comes back as its default. Floats, NaN and the infinities read back exactly.
- **A `HashMap` or `HashSet`** has a different order in each instance, so it is written again,
  unchanged, at each instance's first commit. Use `BTreeMap` and `BTreeSet`.
- **A `SystemTime`** saves and reads back, so keep a deadline or a time a player joined as a
  `SystemTime`, never an `Instant` ([The clock](/clock-and-randomness/#the-clock)).

```rust no_run
use std::time::SystemTime;

use jamfox::{Actor, Error, Main, Pending, PlayerId, Refusal, Setup, Snapshot};
use serde::{Deserialize, Serialize};

jamfox::actor_types! { Lobby = "lobby": jamfox::Nothing, key Main; }

#[derive(Deserialize)]
enum Command {
    Join,
}

#[derive(Default, Serialize, Deserialize)]
struct Settings {
    seats: Vec<PlayerId>,
    opened: Option<SystemTime>,
    /// Added in a later version: a state saved before reads it as 4.
    #[serde(default = "four")]
    max_seats: usize,
    /// Rebuilt by resume on every instance; never saved.
    #[serde(skip)]
    full: bool,
}

fn four() -> usize {
    4
}

impl Actor for Settings {
    type Command = Command;
    type Type = Lobby;
    type Persistence = Snapshot;

    fn start(setup: &mut Setup, _key: Main) -> Result<Self, Error> {
        Ok(Settings { opened: Some(setup.now()), max_seats: 4, ..Settings::default() })
    }

    fn resume(&mut self, _setup: &mut Setup) -> Result<(), Error> {
        self.full = self.seats.len() >= self.max_seats;
        Ok(())
    }

    fn on_command(state: Pending<'_, Self>, player: PlayerId, command: Command) -> Result<(), Refusal> {
        let Command::Join = command;
        if state.full {
            return Err(state.refuse("the lobby is full"));
        }
        let (lobby, _ctx) = state.accept();
        if !lobby.seats.contains(&player) {
            lobby.seats.push(player);
        }
        lobby.full = lobby.seats.len() >= lobby.max_seats;
        Ok(())
    }
}

fn main() {
    jamfox::run::<Settings>()
}
```

## Manual

The SDK keeps nothing of a `Manual` actor's state, so `start` runs on every instance and makes the
state from what the store holds, and the actor type need not serialize. Each handler writes the
rows it changed through `ctx.store_mut()`.

```rust no_run
use jamfox::{Actor, Error, Main, Manual, Pending, PlayerId, Refusal, Setup};
use serde::{Deserialize, Serialize};

jamfox::actor_types! { Farm = "farm": jamfox::Nothing, key Main; }

#[derive(Deserialize)]
enum Command {
    Plant { plot: u32 },
}

#[derive(Serialize)]
struct Planted {
    plot: u32,
    by: PlayerId,
}

/// The state is its rows, one to a plot: the actor type itself holds nothing.
struct Plots;

impl Actor for Plots {
    type Command = Command;
    type Type = Farm;
    type Persistence = Manual;

    // On every instance, with nothing to make: the state is in the store.
    fn start(_setup: &mut Setup, _key: Main) -> Result<Self, Error> {
        Ok(Plots)
    }

    fn on_command(
        state: Pending<'_, Self>,
        player: PlayerId,
        command: Command,
    ) -> Result<(), Refusal> {
        let Command::Plant { plot } = command;
        let key = plot.to_string();
        // Any row there, even one an earlier build wrote that reads as no player, holds it.
        if state.ctx().store().get::<PlayerId>("plots", &key) != Ok(None) {
            return Err(state.refuse("that plot is taken"));
        }
        let (_, ctx) = state.accept();
        // A plot's number and a player's id, each within the store's limits.
        ctx.store_mut()
            .set("plots", &key, &player)
            .expect("a plot's row is within the store's limits");
        ctx.send_all(Planted { plot, by: player })
            .expect("a plot's number and a player's id are never too big");
        Ok(())
    }
}

fn main() {
    jamfox::run::<Plots>()
}
```

A `Manual` actor may also keep a copy of its rows in its fields, which `start` rebuilds from the
store on every instance.

Give each item that can multiply a row of its own, a player, a move or a stretch of the map, and
write only the rows a handler changed. There are two ways to keep them:

- **Write each row in the handler that changed it.** A chess game keeps a row per move, and a move
  writes its own row and the few small rows it changed. This is the simpler, and the one to start
  with.
- **Compare against a copy of what the rows hold, and write what differs.** A strategy game keeps
  its map in rows of 64 tiles, and its tick compares the match with what it last saved. This suits
  a tick that changes much of a big state, where tracking each change by hand is easy to get wrong.

**From Snapshot to Manual.** An actor type whose earlier version was a `Snapshot` finds that
version's last saved state still in `sdk:state` while `start` and `resume` run, to read and write
out as rows of its own. The SDK deletes it in the same commit as the start; a start that fails
leaves it.

## The store

`ctx.store()` reads and `ctx.store_mut()` writes the actor's store, in every handler and, through
`Setup`, in `start` and `resume`. A test gets one with [`jamfox::test::store()`](/testing/#store-assets-and-encoded_size).
There is no other way to a `Store`.

A row is a value under a collection's name and a key. Rows are kept in bytewise key order, so a
walk of a collection, or of the keys under a prefix, comes back sorted. Every write lands at the
quantum's commit.

| Method                                                   | Returns                                         |
| -------------------------------------------------------- | ----------------------------------------------- |
| `get::<T>(collection, key)`                              | `Result<Option<T>, Misuse>`                     |
| `list::<T>(collection, prefix)`                          | an iterator of `Result<(String, T), Misuse>`    |
| `set(collection, key, &value)`                           | `Result<(), Misuse>`                            |
| `delete(collection, key)`                                | `Result<bool, Misuse>`: whether a row was there |
| `delete_prefix(collection, prefix)`                      | `Result<u64, Misuse>`: how many rows went       |

- **`get`** returns `Ok(None)` when there is no row, as there never is under a name longer than the
  store takes.
- **`list`** walks the rows whose keys start with `prefix`, in key order; an empty prefix walks the
  whole collection. It reads a page of rows at a time as the walk reaches them, and borrows nothing,
  so a handler may write while it walks, and may delete a row the walk has handed out. A row written
  or deleted ahead of the walk may or may not be seen.
- **`set`** writes the value as MessagePack ([The encoding](/commands/#the-encoding)), replacing
  any value there. `#[must_use]` warns when its result is dropped.
- **`delete_prefix`** with an empty prefix empties the collection.

### When the store refuses

`set` writes nothing, and keeps any value already there, when it returns:

- `Misuse::ValueTooBig`, for a value past the store's limit for one row, 4 KiB of MessagePack;
- `Misuse::NameTooLong`, for a collection's name or a key past the store's limit, 256 bytes each;
- `Misuse::Unwritable`, for a value whose `Serialize` fails;
- `Misuse::ReservedCollection`, for a collection that is not the actor's (below);
- `Misuse::Refused`, for a reason this build of the SDK does not know, with the runtime's code.

The limits are the runtime's, not copies in the SDK
([Limits: Store and state](https://docs.jamfox.com/concepts/limits/#store-and-state)). A row
bounded by construction, such as a move or a player's score keyed by their id, may `expect` its
write. A player's id is at most 64 bytes, so a key that joins one to a short prefix of your own,
such as `season.<id>`, always fits.

### Reserved collections

Collections whose names begin `jamfox:` are the runtime's, and those whose names begin `sdk:` the
SDK's. An actor may read them, and `set`, `delete` and `delete_prefix` on one return
`Misuse::ReservedCollection`, writing nothing. `jamfox:timers` holds the timers, whose values are
not MessagePack: read them with `ctx.timers()` ([Timers](/timers/#reading-timers)). `sdk:state`
holds a `Snapshot` actor's state, `sdk:held` a timer handler's change to its own timer while it
works in parts, and `sdk:repeating` the period of each [repeating timer](/timers/#repeating), as 8
bytes rather than MessagePack.

### A value an earlier version wrote

A value that does not read as the type asked for is `Misuse::ValueDoesNotFit`, naming the
collection, the key and the type. It is usually one an earlier version of the game wrote. Read it
as `rmpv::Value`, from the `rmpv` crate with its `with-serde` feature, to migrate it. A walk with
`list` goes on past such a row, so a migration can read the rest; collecting into a `Result` stops
at the first. In `start` and `resume`, `?` passes it on and fails the start.

```rust no_run
use std::collections::BTreeMap;

use jamfox::{Ctx, Error, PlayerId, Setup};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Score {
    points: u64,
}

/// One row a player: a few bytes and an id, which can never pass the store's limits.
fn scored(ctx: &mut Ctx, player: &PlayerId, points: u64) {
    ctx.store_mut()
        .set("scores", player, &Score { points })
        .expect("a score and a player's id are within the store's limits");
}

/// Every score, read back in start; a row that does not read fails the start.
fn scores(setup: &mut Setup) -> Result<BTreeMap<String, Score>, Error> {
    let rows = setup.store().list::<Score>("scores", "");
    Ok(rows.collect::<Result<BTreeMap<_, _>, _>>()?)
}

/// Removes the invitations that have been used, keeping on past a row that does not read.
fn sweep(ctx: &mut Ctx) {
    for row in ctx.store().list::<bool>("invitations", "") {
        match row {
            Ok((key, true)) => {
                ctx.store_mut()
                    .delete("invitations", &key)
                    .expect("invitations is the actor's own collection");
            }
            Ok(_) => {}
            Err(misuse) => eprintln!("{misuse}"),
        }
    }
}
```

## What survives a new instance

What the platform keeps, the store, the timers and who is here, is in
[State: What survives](https://docs.jamfox.com/concepts/state/#what-survives). In the SDK's terms:

- a `Snapshot` actor's fields survive, but for those serde skips, which come back as their
  defaults until `resume` rebuilds them;
- a `Manual` actor's fields are gone, and `start` makes them again from its rows;
- anything in a static, a cache or a field kept only in memory is gone.

So a handler that changes what must last writes it before it returns: into the state of a
`Snapshot` actor, or into rows. [Testing](/testing/#a-restart) shows the test that catches what a
game forgot.
