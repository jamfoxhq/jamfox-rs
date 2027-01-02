---
title: The Rust SDK
description: What the jamfox crate is, the dependency line that pins it, the shape of an actor crate, the smallest complete actor, the words these pages use, and which page covers what.
---

The `jamfox` crate is the Rust SDK: you write each of a game's actor types with it. This reference
covers its API, version 0.5.0, the tag `v0.5.0`. The platform's own behaviour, what happens at a
limit, on a crash or to a page, is in the [guide](https://docs.jamfox.com/), and these pages link to
it rather than repeat it.

## The dependency

Name the SDK in the workspace's `Cargo.toml` by its git address and a tag, with serde beside it:

```toml
[workspace.dependencies]
jamfox = { git = "https://github.com/jamfoxhq/jamfox-rs", tag = "v0.5.0" }
serde = { version = "1", features = ["derive"] }
```

A commit can stand in for the tag, as `rev = "<commit>"`. Either way the pin holds the game to one
release, which changes under it only when the pin is moved.

Each actor type's crate then takes both from the workspace:

```toml
[dependencies]
jamfox.workspace = true
serde.workspace = true
```

The SDK is edition 2024 and needs Rust 1.98 or later. You install no Rust: `jamfox build`, `jamfox
test` and `jamfox serve` build with a toolchain of their own. Build and test with the newest
release of the `jamfox` command: a release of the SDK may need something an older command lacks.
The older command then refuses the game's actor, or the test's call, naming what it lacks, or the
actor says on stderr that it cannot read what the runtime handed over
([Upgrading from 0.4](#upgrading-from-04)). While the SDK's version is 0.x, a tag that could break a game's actors or its tests raises
the minor version.

### Upgrading from 0.4

- A player arrives with who they are: `on_connect` takes `player: &Player`, whose `id` is the
  `PlayerId` it took before and whose `profile.handle` is the player's handle
  ([Players and views: Player](/players/#player)). Write `player.id` where the id was used.
- `ctx.players()` returns `Vec<Player>`, each with its profile, in `start` and `resume` too: map it
  to `.id` where ids are wanted. `ctx.player(&id)` is the one player with that id, if they are here
  ([Players and views: Who is here](/players/#who-is-here)).
- `ctx.ask_profile`, `on_profile` and `ProfileError` are gone, since every profile comes with its
  player. Delete them, and any state that held a name until a lookup answered.
- In tests, the world makes each player, and the player connects to actors:
  `world.player("alice").connect(&actor)` where a test wrote `actor.connect("alice")`, and
  `world.player_as(player, &profile(handle))` for a player with a handle of their own
  ([Testing: Player](/testing/#player)). What `connect` returns is a `Connection`, with the
  `send`, `received` and `disconnect` the old `Player` had. `requests`, `reply`, `Request` and
  `Reply` are gone, and so are `connect_as`, `try_connect_as`, and `connect` and `try_connect` on
  `WorldActor`. Make a player once in a world: making them again fails the test.
- It needs the jamfox command's release that tells an actor who its players are; with an older one,
  an actor cannot read any player's connect, and says so on stderr.

### Upgrading from 0.3

- `Pending::check` hands back the `Ok`'s value rather than the `Pending`, so
  `let state = state.check(..)?;` becomes `state.check(..)?;`, or `let value = state.check(..)?;`
  for a check that returns what it found. A rebinding left in place fails to compile with
  ``no method named `accept` found for unit type `()` ``.
- A handler that returns `Err` after `accept()` now crashes the quantum rather than refusing, and no
  compiler error announces it: refuse before `accept()`, and return `Ok(())` after it
  ([Commands and refusals: Refusing after accepting](/commands/#refusing-after-accepting)).

## The shape of an actor crate

An actor type is a binary crate, named in `jamfox.toml`
([Project layout](https://docs.jamfox.com/guides/project-layout/)):

```toml
[actors.counter]
rust = "counter"
```

Its `src/main.rs` holds:

- a declaration of the actor type with [`actor_types!`](/actor-types/), whose name is the one
  `jamfox.toml` gives it;
- a type that implements [`Actor`](/actor/): the actor's state and its handlers;
- a `main` that hands that type to `jamfox::run` and does nothing else.

## The smallest complete actor

A counter that every player shares. A player sends `Increment`, and everyone is told the new value.

```rust no_run
use jamfox::{Actor, Ctx, Error, Main, Pending, Player, PlayerId, Refusal, Setup, Snapshot};
use serde::{Deserialize, Serialize};

// The actor type "counter", with one actor, counter.main. Other actors send it nothing.
jamfox::actor_types! { Counter = "counter": jamfox::Nothing, key Main; }

/// What a page may send: `counter.send("Increment", {})`.
#[derive(Deserialize)]
enum Command {
    Increment,
}

/// What every page is sent.
#[derive(Serialize)]
struct Value {
    value: u64,
}

/// The state, which the SDK saves after every change, since its persistence is Snapshot.
#[derive(Default, Serialize, Deserialize)]
struct Count {
    value: u64,
}

impl Actor for Count {
    type Command = Command;
    type Type = Counter;
    type Persistence = Snapshot;

    fn start(_setup: &mut Setup, _key: Main) -> Result<Self, Error> {
        Ok(Count::default())
    }

    fn on_connect(&mut self, ctx: &mut Ctx, player: &Player) {
        ctx.send(&player.id, Value { value: self.value })
            .expect("a number is never too big to send");
    }

    fn on_command(
        state: Pending<'_, Self>,
        _player: PlayerId,
        command: Command,
    ) -> Result<(), Refusal> {
        match command {
            Command::Increment => {
                let (count, ctx) = state.accept();
                count.value += 1;
                ctx.send_all(Value { value: count.value })
                    .expect("a number is never too big to send");
            }
        }
        Ok(())
    }
}

fn main() {
    jamfox::run::<Count>()
}
```

For a whole game built this way, clone the [starter](https://github.com/jamfoxhq/starter): rock,
paper, scissors for two, with its tests. The SDK's repository has an
[example](https://github.com/jamfoxhq/jamfox-rs/tree/v0.5.0/example) of two actor types that
message each other: a lobby and the tables it opens.

## Words these pages use

The guide defines the platform's words: game, world, actor type, actor, key, player, page, command,
message, timer, quantum and commit ([How Jamfox works](https://docs.jamfox.com/concepts/how-jamfox-works/),
[State](https://docs.jamfox.com/concepts/state/)). These pages add a few of the SDK's:

- **Handler**: a method of [`Actor`](/actor/) that the SDK calls for an event, such as
  `on_command`.
- **Instance**: one run of an actor's code, from a start until Jamfox stops it. Jamfox makes a new
  instance after a crash, when the actor moves to another server, and when an idle actor is needed
  again. Everything in memory goes with the old instance.
- **Stub**: in this SDK, [`Stub`](/messages/#stub), the address of another actor, which a message
  is sent to. The browser client uses the same word for a page's connection to an actor.
- **Misuse**: the error a call returns when the game asked for something it cannot have, such as
  a row past the store's limit ([Errors](/errors/)).

## The samples

Every Rust sample on these pages compiles against this release. A block marked `rust` also runs
as it is; `rust no_run` is compiled but needs the runtime to run; `rust no_run test_harness` holds
tests, which `jamfox test` runs; and `rust ignore` is a signature, shown for reference and not a
sample. A sample stands alone, so it declares what it uses; in a game, those declarations are the
game's own.

## The pages

- [The Actor trait](/actor/): every associated type, constant and handler, when each runs, and the
  defaults.
- [Ctx and Setup](/ctx/): everything a handler can do, and what `start` and `resume` can.
- [Commands and refusals](/commands/): the `Command` enum, how commands and messages are encoded,
  `Pending`, refusing and checking.
- [Players and views](/players/): `PlayerId`, `Player` and the `Profile` a player connects with,
  showing handles, sending to one player or to everyone, and a view for each player.
- [State and the store](/state/): `Snapshot` and `Manual`, the store's API, and what survives a new
  instance.
- [Actor types and keys](/actor-types/): `actor_types!`, key types, and a game of several actor
  types.
- [Messages between actors](/messages/): stubs, sending, receiving, and what comes back when a
  message does not run.
- [Ending an actor](/ending/): `ctx.end()`, declining a key, and ending actors nobody should have
  made.
- [Timers](/timers/): setting, cancelling and repeating timers, and long work in parts.
- [The clock and randomness](/clock-and-randomness/): what the clock reads, and random numbers.
- [Testing](/testing/): the whole of `jamfox::test`, with a worked test for each common case.
- [Errors](/errors/): `Error`, `Decline`, `Refusal`, `Misuse`, and the SDK's own crashes.
- [Recipes](/recipes/): patterns games have needed.
- [API index](/api/): every public item, with a line each and where it is explained.
