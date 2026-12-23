---
title: Ending an actor
description: How an actor ends itself with ctx.end(), how start declines a key with Decline, what happens to a key its type does not write, and two ways to end actors nobody should have made - a guard timer and signed keys.
---

Nothing ends an actor but the actor itself. What the platform does once it has ended, closing every
page's stub for good and deleting it with its store, is in
[Actors and worlds: How an actor ends](https://docs.jamfox.com/concepts/actors-and-worlds/#how-an-actor-ends).

## ctx.end()

```rust ignore
pub fn end(&mut self);
```

Ends the actor when the quantum commits; a quantum that crashes ends nothing. The actor still
handles what was already queued for it. Nothing else lets other actors know, so an actor that
another keeps track of, a table a lobby lists say, tells it before it ends. This is the SDK
example's table:

```rust no_run
use jamfox::{Actor, Error, Main, Pending, PlayerId, Refusal, Setup, Snapshot};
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
enum Command {
    Close,
}

#[derive(Serialize, Deserialize)]
struct TableGame {
    key: u32,
}

impl Actor for TableGame {
    type Command = Command;
    type Type = Table;
    type Persistence = Snapshot;

    fn start(_: &mut Setup, key: u32) -> Result<Self, Error> {
        Ok(TableGame { key })
    }

    fn on_command(state: Pending<'_, Self>, _: PlayerId, command: Command) -> Result<(), Refusal> {
        match command {
            Command::Close => {
                let (_, ctx) = state.accept();
                let lobby = Lobby::new(Main).expect("main is a key");
                ctx.send_to(&lobby, ToLobby::Closed).expect("a unit variant is never too big");
                ctx.end();
            }
        }
        Ok(())
    }
}

fn main() {
    jamfox::run::<TableGame>()
}
```

What it sent before ending is still delivered. A page's stub to it closes for good, saying
`this actor has ended`; in a test, the player's next `send` returns `Err(Undelivered::Ended)`. It
is deleted once everything it sent has been answered, and after that anything that reaches its key
makes a fresh actor, whose `start` finds an empty store. A page whose stub ended with it may open
the key again, and so may any other page: the open is taken at once, and the fresh actor hears the
player arrive once the ended one has been deleted
([Actors and worlds](https://docs.jamfox.com/concepts/actors-and-worlds/#how-an-actor-ends)). The
page's commands that were still waiting on the ended stub failed with it, with its sentence, and
are never sent to the fresh actor. In a test, the fresh actor can take a moment of the test's clock
to appear ([Testing: Undelivered](/testing/#undelivered)).

`end` is on `Setup` too: a `start` or `resume` that calls it ends the actor in its start's commit.

A timer's handler that has called `end` and returns `Next::Again` is not called again, and the SDK
writes a line to stderr saying so.

A page is never told the game's own reason for an end, and nothing hands its player on to another
actor: the page opens whatever comes next itself. So a game that plays again can reset the same
actor and send the new view to the players it has, open a new actor under a new key, or have each
page open the same key again once its stub has ended.

## Declining a key

```rust ignore
pub struct Decline { /* private */ }
impl Decline {
    pub fn new(reason: impl Into<String>) -> Decline;
    pub fn reason(&self) -> &str;
}
```

A key the actor type reads but that names no actor the game has, a region off the map say, is
declined by `start`: return `Err(Decline::new(reason).into())`. The actor ends at once, in its
first quantum, and whatever command or message was queued for it does not run: a page's `send`
fails, and a sending actor's `on_unhandled` hears `Unhandled::NotRun`, with the sentence
`this actor has ended: ` and the reason. A timer `start` set
before it declined never stands. A row it wrote commits with the end, and goes with the actor's
store.

```rust no_run
use jamfox::{Actor, Decline, Error, Manual, Pending, PlayerId, Refusal, Setup};
use serde::Deserialize;

jamfox::actor_types! { pub Region = "region": jamfox::Nothing, key json (i32, i32); }

#[derive(Deserialize)]
enum Command {}

/// One region of a 64 by 64 map.
struct Land {
    x: i32,
    y: i32,
}

impl Actor for Land {
    type Command = Command;
    type Type = Region;
    type Persistence = Manual;

    fn start(_: &mut Setup, (x, y): (i32, i32)) -> Result<Self, Error> {
        if !(0..64).contains(&x) || !(0..64).contains(&y) {
            return Err(Decline::new(format!("region ({x}, {y}) is off the map")).into());
        }
        Ok(Land { x, y })
    }

    fn on_command(_: Pending<'_, Self>, _: PlayerId, command: Command) -> Result<(), Refusal> {
        match command {}
    }
}

fn main() {
    jamfox::run::<Land>()
}
```

- Only `start`'s `Err` declines. A `Decline` returned from `resume` fails the start, as any other
  `Err` does.
- A `Decline` is found anywhere in the error's `source()` chain, so a `start` that wraps its errors
  in an enum of its own, or in `anyhow`'s context, still declines, as long as each wrapper gives the
  error it wraps as its source.
- A `Manual` actor's `start` runs on every instance, so one that declines on a later instance ends
  there, with its state.
- `Decline` is `#[non_exhaustive]`, so a pattern on it needs `..`.

## Keys the type does not write

An actor whose key its type does not read, or reads as a value that writes a different key, ends at
once, as a declined one does, before any of the game's code runs: `lobby.x` for a `Main` key,
`table.007` for a `u32` key that writes `7`, or a key your own `Key` type refuses
([Actor types and keys](/actor-types/#keys)). Whatever was queued for it does not run, as for a
declined key, with a sentence of the SDK's saying why.

## Actors nobody should have made

Any player can make an actor by opening a stub to a key nobody has used: a page with a bug, a stale
link to a table that ended, or a player who types addresses by hand. Such an actor holds a place in
the world until something ends it
([Limits: Worlds and actors](https://docs.jamfox.com/concepts/limits/#worlds-and-actors)). A key the
type rules out, or that `start` declines, ends at once. But a table nobody opened has a well-formed
key, and only the game knows nobody opened it. Either of two patterns ends such an actor.

**A guard timer.** An actor that waits to be set up, as a table waits for the lobby's message that
opens it, sets a timer while it is not set up, cancels it in the handler that sets it up, and ends
itself when it fires. A few minutes is plenty, since the maker's message normally arrives in
milliseconds. A `Snapshot` actor sets it in `start`, which runs once. A `Manual` actor's `start`
runs on every instance, so it sets the timer only while its store has no mark of being set up.
[Recipes](/recipes/#a-lobby-that-opens-rooms) has the whole of a lobby and its rooms with this
guard.

**Signed keys.** The maker puts a check in the keys it hands out, and the key type refuses a key
whose check is wrong, so an actor nobody made ends before it runs any code. For example, the lobby
makes a table's key from a random id and the first bytes of an HMAC of it under a secret, and the
table's `Key` type recomputes the HMAC. Keep the secret in a file of the actors' assets, which are
never served to pages, and never in a public repository.
