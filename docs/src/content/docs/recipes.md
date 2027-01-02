---
title: Recipes
description: Patterns games have needed, each compiled - a lobby that opens rooms under unique keys with a guard for rooms nobody opened, a deadline shown on a page, seating only those who ask, ending an actor nobody uses, a large value in chunked rows, one message kind for every view with serde(tag), a game that ticks, and habits before a deploy.
---

Each recipe is one way to do something with the SDK as it is. None is the only way.

## A lobby that opens rooms

A lobby, `lobby.main`, opens a room for a player who asks: it makes the room's key with
`unique_key`, sends the room its first message, which makes it, and tells the player which room to
open. The page then opens a stub to `room.<key>`.

A page can reach the room before the lobby's message does, and anyone can open a room under a key
nobody made. So the room refuses commands until it is opened, and ends itself if nothing opens it
within five minutes: the guard of [Ending an actor](/ending/#actors-nobody-should-have-made). The
lobby's message and its answer to the player go at the same commit, so the room is nearly always
opened by the time the page's first command reaches it; a page whose command is refused as too
early sends it again.

The three files are shown here as three modules, so that the sample stands alone. In a game they
are three crates, the first a library both others depend on
([Actor types and keys](/actor-types/#a-game-of-several-actor-types)).

```rust no_run
// types/src/lib.rs
mod types {
    use jamfox::{Main, PlayerId};
    use serde::{Deserialize, Serialize};

    jamfox::actor_types! {
        pub Lobby = "lobby": jamfox::Nothing, key Main;
        pub Room = "room": ToRoom, key String;
    }

    /// What the lobby tells a room.
    #[derive(Serialize, Deserialize)]
    pub enum ToRoom {
        Opened { host: PlayerId },
    }
}

// lobby/src/main.rs
mod lobby {
    use jamfox::{Actor, Ctx, Error, Main, Pending, PlayerId, Refusal, Setup, Snapshot, Stub, Unhandled};
    use serde::{Deserialize, Serialize};

    use super::types::{Lobby, Room, ToRoom};

    #[derive(Serialize, Deserialize)]
    pub enum Command {
        NewRoom,
    }

    /// Tells the player which room to open: `world.open("room", key, …)`.
    #[derive(Serialize)]
    struct RoomReady {
        key: String,
    }

    #[derive(Serialize)]
    struct RoomFailed {
        why: String,
    }

    #[derive(Default, Serialize, Deserialize)]
    pub struct LobbyGame;

    impl Actor for LobbyGame {
        type Command = Command;
        type Type = Lobby;
        type Persistence = Snapshot;

        fn start(_: &mut Setup, _: Main) -> Result<Self, Error> {
            Ok(LobbyGame)
        }

        fn on_command(state: Pending<'_, Self>, player: PlayerId, command: Command) -> Result<(), Refusal> {
            let Command::NewRoom = command;
            let (_, ctx) = state.accept();
            let key = jamfox::unique_key();
            let room = Room::new(key.clone()).expect("a unique key is a key");
            // The host's id as the meta, to tell them if the room could not be opened.
            let opened = ToRoom::Opened { host: player.clone() };
            ctx.send_to_with(&room, opened, player.as_bytes())
                .expect("an id is never too big, and is at most 64 bytes of meta");
            ctx.send(&player, RoomReady { key }).expect("a key is never too big");
            Ok(())
        }

        fn on_unhandled(&mut self, ctx: &mut Ctx, to: Stub, _: &str, meta: &[u8], why: Unhandled) {
            let host = std::str::from_utf8(meta).ok().and_then(|id| id.parse::<PlayerId>().ok());
            let Some(host) = host else {
                return eprintln!("{to} was not opened: {why}");
            };
            if let Err(misuse) = ctx.send(&host, RoomFailed { why: why.to_string() }) {
                eprintln!("{misuse}");
            }
        }
    }

    pub fn main() {
        jamfox::run::<LobbyGame>()
    }
}

// room/src/main.rs
mod room {
    use std::time::Duration;

    use jamfox::{Actor, Ctx, Error, Next, Pending, PlayerId, Refusal, Setup, Snapshot, Stub, Timer};
    use serde::{Deserialize, Serialize};

    use super::types::{Lobby, Room, ToRoom};

    const UNOPENED: &str = "unopened";

    #[derive(Serialize, Deserialize)]
    pub enum Command {
        Say { text: String },
    }

    #[derive(Serialize)]
    struct Said<'a> {
        by: &'a PlayerId,
        text: &'a str,
    }

    #[derive(Serialize, Deserialize)]
    pub struct RoomGame {
        host: Option<PlayerId>,
    }

    impl Actor for RoomGame {
        type Command = Command;
        type Type = Room;
        type Persistence = Snapshot;

        // Once in the room's life, since it is a Snapshot: the guard is set once.
        fn start(setup: &mut Setup, _key: String) -> Result<Self, Error> {
            setup.set_timer(UNOPENED, setup.now() + Duration::from_secs(5 * 60));
            Ok(RoomGame { host: None })
        }

        fn on_message(state: Pending<'_, Self>, from: Stub, message: ToRoom) -> Result<(), Refusal> {
            if !from.is::<Lobby>() {
                return Err(state.refuse("only the lobby opens a room"));
            }
            let ToRoom::Opened { host } = message;
            let (room, ctx) = state.accept();
            room.host = Some(host);
            ctx.cancel_timer(UNOPENED);
            Ok(())
        }

        fn on_command(state: Pending<'_, Self>, player: PlayerId, command: Command) -> Result<(), Refusal> {
            if state.host.is_none() {
                return Err(state.refuse("this room has not been opened yet"));
            }
            let Command::Say { text } = command;
            state.check(jamfox::within("Say.text's length", text.len(), 1..=500))?;
            let (_, ctx) = state.accept();
            ctx.send_all(Said { by: &player, text: &text }).expect("500 bytes and an id fit");
            Ok(())
        }

        fn on_timer(&mut self, ctx: &mut Ctx, timer: Timer) -> Next {
            if timer.name == UNOPENED && self.host.is_none() {
                ctx.end();
            }
            Next::Done
        }
    }

    pub fn main() {
        jamfox::run::<RoomGame>()
    }
}

// Each crate's main is its module's; this one is only so that the three compile as one file.
fn main() {}
```

A room's `Manual` version would set the guard only while its store holds no mark of being opened,
since a `Manual` actor's `start` runs on every instance. In a test, advance the clock after `NewRoom`
before sending the room anything: until the lobby's message has been handed over, a command to the
room waits behind it, and `send` panics as not handled
([Testing](/testing/#letting-messages-arrive)). A room nobody opened is tested by connecting to a key
the lobby never made, which refuses commands until its guard ends it five minutes later.

## A deadline shown on a page

A question open for thirty seconds: the actor keeps the deadline in its state as a `SystemTime`,
sets a timer for it, and refuses an answer once the clock has passed it. A timer can fire late
([Time: How late a timer fires](https://docs.jamfox.com/concepts/time/#how-late-a-timer-fires)), so
the refusal reads the clock, through `state.ctx().now()`, rather than trusting that the timer has
closed the question.

What to send the page is a choice:

- **Time remaining, as of the send**, such as `ends_in_ms`. The page needs no clock of the server's,
  but the number is stale by however long the message took, and is sent afresh in `on_connect`.
- **An absolute instant**, such as `ends_at_ms` since the Unix epoch. One message serves for the
  whole question, but the countdown is only as right as the player's own clock.

This sends both. A `SystemTime` itself is sent as serde writes it, an object of seconds and
nanoseconds, so send a number of milliseconds instead.

```rust no_run
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jamfox::{
    Actor, Ctx, Error, Main, Next, Pending, Player, PlayerId, Refusal, Setup, Snapshot, Timer,
};
use serde::{Deserialize, Serialize};

const ANSWERING: Duration = Duration::from_secs(30);

jamfox::actor_types! { Quiz = "quiz": jamfox::Nothing, key Main; }

#[derive(Serialize, Deserialize)]
enum Command {
    Ask,
    Answer { choice: u8 },
}

#[derive(Serialize)]
struct Question {
    ends_in_ms: u64,
    ends_at_ms: u64,
}

#[derive(Serialize)]
struct Closed {
    answers: usize,
}

#[derive(Default, Serialize, Deserialize)]
struct QuizGame {
    deadline: Option<SystemTime>,
    answers: Vec<(PlayerId, u8)>,
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

impl QuizGame {
    fn question(&self, now: SystemTime) -> Option<Question> {
        let deadline = self.deadline?;
        let left = deadline.duration_since(now).unwrap_or_default();
        let at = deadline.duration_since(UNIX_EPOCH).unwrap_or_default();
        Some(Question { ends_in_ms: millis(left), ends_at_ms: millis(at) })
    }
}

impl Actor for QuizGame {
    type Command = Command;
    type Type = Quiz;
    type Persistence = Snapshot;

    fn start(_: &mut Setup, _: Main) -> Result<Self, Error> {
        Ok(QuizGame::default())
    }

    fn on_connect(&mut self, ctx: &mut Ctx, player: &Player) {
        if let Some(question) = self.question(ctx.now()) {
            ctx.send(&player.id, question).expect("two numbers are never too big");
        }
    }

    fn on_command(state: Pending<'_, Self>, player: PlayerId, command: Command) -> Result<(), Refusal> {
        let now = state.ctx().now();
        match command {
            Command::Ask => {
                if state.deadline.is_some() {
                    return Err(state.refuse("a question is open already"));
                }
                let (quiz, ctx) = state.accept();
                let deadline = now + ANSWERING;
                quiz.deadline = Some(deadline);
                quiz.answers.clear();
                ctx.set_timer("deadline", deadline);
                let question = quiz.question(now).expect("the deadline was just set");
                ctx.send_all(question).expect("two numbers are never too big");
            }
            Command::Answer { choice } => {
                // The timer may not have fired yet, so the clock decides.
                match state.deadline {
                    Some(deadline) if now < deadline => {}
                    _ => return Err(state.refuse("the time for answers has run out")),
                }
                if state.answers.iter().any(|(by, _)| by == &player) {
                    return Err(state.refuse("you have answered already"));
                }
                state.accept().0.answers.push((player, choice));
            }
        }
        Ok(())
    }

    fn on_timer(&mut self, ctx: &mut Ctx, timer: Timer) -> Next {
        if timer.name == "deadline" && self.deadline.is_some() {
            self.deadline = None;
            if let Err(misuse) = ctx.send_all(Closed { answers: self.answers.len() }) {
                eprintln!("{misuse}");
            }
        }
        Next::Done
    }
}

fn main() {
    jamfox::run::<QuizGame>()
}
```

## Seat only those who ask

Anyone holding a world's link who opens a stub to an actor is in `ctx.players()`. A game that should
not seat everyone seats only those who ask, with a command of its own, and lets one of them, the
first to join, start the game. A player connected but not seated is a spectator.

```rust no_run
use jamfox::{Actor, Ctx, Error, Main, Pending, Player, PlayerId, Refusal, Setup, Snapshot};
use serde::{Deserialize, Serialize};

jamfox::actor_types! { Lobby = "lobby": jamfox::Nothing, key Main; }

#[derive(Serialize, Deserialize)]
enum Command {
    Join,
    Start,
}

#[derive(Serialize)]
struct Seats<'a> {
    seated: &'a [PlayerId],
    host: Option<&'a PlayerId>,
    started: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct LobbyGame {
    seated: Vec<PlayerId>,
    host: Option<PlayerId>,
    started: bool,
}

impl LobbyGame {
    fn send_seats(&self, ctx: &mut Ctx) {
        let seats = Seats { seated: &self.seated, host: self.host.as_ref(), started: self.started };
        if let Err(misuse) = ctx.send_all(seats) {
            eprintln!("{misuse}");
        }
    }
}

impl Actor for LobbyGame {
    type Command = Command;
    type Type = Lobby;
    type Persistence = Snapshot;

    fn start(_: &mut Setup, _: Main) -> Result<Self, Error> {
        Ok(LobbyGame::default())
    }

    fn on_connect(&mut self, ctx: &mut Ctx, _player: &Player) {
        self.send_seats(ctx);
    }

    fn on_command(state: Pending<'_, Self>, player: PlayerId, command: Command) -> Result<(), Refusal> {
        match command {
            Command::Join if state.started => Err(state.refuse("the game has started")),
            Command::Join if state.seated.len() >= 8 => Err(state.refuse("every seat is taken")),
            Command::Join => {
                let (lobby, ctx) = state.accept();
                lobby.host.get_or_insert_with(|| player.clone());
                if !lobby.seated.contains(&player) {
                    lobby.seated.push(player);
                }
                lobby.send_seats(ctx);
                Ok(())
            }
            Command::Start if state.host.as_ref() != Some(&player) => {
                Err(state.refuse("only the host starts the game"))
            }
            Command::Start => {
                let (lobby, ctx) = state.accept();
                lobby.started = true;
                lobby.send_seats(ctx);
                Ok(())
            }
        }
    }
}

fn main() {
    jamfox::run::<LobbyGame>()
}
```

## End an actor nobody uses

An actor lasts until it ends, so one made for a match or a room can end itself once it has been
empty for a while, with a timer that its last player leaving sets and its next arrival cancels:

```rust no_run
use std::time::Duration;

use jamfox::{Ctx, Next, Player, PlayerId, Timer};

const IDLE: Duration = Duration::from_secs(30 * 60);

fn on_disconnect(ctx: &mut Ctx, _player: PlayerId) {
    if ctx.players().is_empty() {
        let at = ctx.now() + IDLE;
        ctx.set_timer("idle", at);
    }
}

fn on_connect(ctx: &mut Ctx, _player: &Player) {
    ctx.cancel_timer("idle");
}

fn on_timer(ctx: &mut Ctx, timer: Timer) -> Next {
    if timer.name == "idle" && ctx.players().is_empty() {
        // Tell whatever keeps this actor, a lobby say, before ending: nothing else will.
        ctx.end();
    }
    Next::Done
}
```

These are the bodies of the handlers of the same names. Its store goes with it, so the next stub to
its key makes a fresh actor.

## One kind for every view, with serde(tag)

A message's kind is its variant's name, so a page handles each variant of an enum it is sent under
a kind of its own. An enum written with `#[serde(tag = "…")]` is sent instead under one kind, the
enum's name, with the variant in the tag's field, so a page handles it in one place and a variant
added later reaches the same handler.

```rust no_run
use jamfox::Ctx;
use serde::Serialize;

#[derive(Serialize)]
struct Seat {
    n: u32,
}

#[derive(Serialize)]
#[serde(tag = "view")]
enum View {
    /// Kind `View`, payload `{"view": "Lobby", "seats": [...]}`.
    Lobby { seats: Vec<String> },
    /// Kind `View`, payload `{"view": "Board", "cells": [...]}`.
    Board { cells: Vec<u8> },
    /// A newtype variant is sent as its content with the tag added, so its kind is `Seat`.
    Seat(Seat),
}

fn show_board(ctx: &mut Ctx, cells: Vec<u8>) {
    if let Err(misuse) = ctx.send_all(View::Board { cells }) {
        eprintln!("{misuse}");
    }
}
```

This is for messages a game sends. A `Command` or a `Message` the SDK reads must be a plain enum,
and one with `#[serde(tag)]` fails the start.

## A large value in chunked rows

A row holds at most 4 KiB, so a single value bigger than that is kept in chunks of a fixed size,
one row each. This is for a value of a fixed size whose missing chunks have a natural default,
here a map of 320 by 180 tiles at one bit a tile, 7,200 bytes, in which a chunk with no row is all
off. A value whose length varies would also keep its length in a row of its own, and delete the
chunks past its end when it shrinks.

A `Manual` actor stitches the chunks together in `start`, which runs on every instance. Its one
method that changes a tile also writes the chunk that holds it, so a change to one tile writes one
row.

- **The stored format** is `SIZE` and `CHUNK`. A later version that changes either breaks or
  orphans the rows the earlier one wrote, so treat such a change as a migration.
- **A chunk of 800 bytes**, twenty lines of the map, nine rows in all. Marked `jamfox::bytes`, a
  chunk is 809 bytes as the store holds it ([Bytes](/commands/#bytes)). A smaller chunk rewrites
  fewer bytes for each change, and a larger one means fewer rows for `start` to read: a restart
  reads every chunk, so its cost grows with the whole value.
- **Keys `00` to `08`**, padded so that the keys' bytewise order, in which the store lists them, is
  their numbers' order.
- **A player who connects is sent the whole map**, 7,209 bytes, and every player is sent each tile
  that changes, a few bytes.

The tests run in a world: an eviction brings the map back, and changing one tile writes one row.

```rust no_run test_harness
// map/src/main.rs
use jamfox::{
    Actor, Ctx, Error, Main, Manual, Pending, Player, PlayerId, Refusal, Setup, Store, within,
};
use serde::{Deserialize, Serialize};

jamfox::actor_types! { Map = "map": jamfox::Nothing, key Main; }

const WIDTH: u16 = 320;
const HEIGHT: u16 = 180;
/// The map's size, one bit a tile, and the size of each row's chunk, are the stored format: a later
/// version that changes either migrates the rows.
const SIZE: usize = WIDTH as usize * HEIGHT as usize / 8;
const CHUNK: usize = 800;
const ROWS: &str = "map";

#[derive(Serialize, Deserialize)]
enum Command {
    /// Turns the tile at `x`, `y` on or off.
    Set { x: u16, y: u16, on: bool },
}

/// A row, one chunk of the map; and what a player who connects is sent, the whole map.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Bits {
    #[serde(with = "jamfox::bytes")]
    bits: Vec<u8>,
}

/// What every player is sent when a tile changes.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Tile {
    x: u16,
    y: u16,
    on: bool,
}

struct Bitmap {
    bits: Vec<u8>,
}

/// Chunk `i`'s key, padded so that the keys' bytewise order is their numbers' order.
fn key(i: usize) -> String {
    format!("{i:02}")
}

impl Bitmap {
    /// The map from its rows. A chunk with no row is all off, so a new map has no rows.
    fn load(store: &Store) -> Result<Bitmap, Error> {
        let mut bits = vec![0; SIZE];
        for (i, part) in bits.chunks_mut(CHUNK).enumerate() {
            if let Some(chunk) = store.get::<Bits>(ROWS, &key(i))? {
                if chunk.bits.len() != part.len() {
                    return Err(format!(
                        "chunk {i} is {} bytes, not {}",
                        chunk.bits.len(),
                        part.len()
                    )
                    .into());
                }
                part.copy_from_slice(&chunk.bits);
            }
        }
        Ok(Bitmap { bits })
    }

    /// Turns a tile on or off, and writes the one chunk that holds it.
    fn set(&mut self, store: &mut Store, x: u16, y: u16, on: bool) {
        let tile = usize::from(y) * usize::from(WIDTH) + usize::from(x);
        let (byte, bit) = (tile / 8, 1 << (tile % 8));
        if on {
            self.bits[byte] |= bit;
        } else {
            self.bits[byte] &= !bit;
        }
        let i = byte / CHUNK;
        let part = &self.bits[i * CHUNK..SIZE.min((i + 1) * CHUNK)];
        let chunk = Bits {
            bits: part.to_vec(),
        };
        store
            .set(ROWS, &key(i), &chunk)
            .expect("a chunk is 809 bytes, within a row's limit");
    }
}

impl Actor for Bitmap {
    type Command = Command;
    type Type = Map;
    type Persistence = Manual;

    // A Manual actor starts on every instance, so this stitches the map together each time.
    fn start(setup: &mut Setup, _key: Main) -> Result<Self, Error> {
        Bitmap::load(setup.store())
    }

    fn on_connect(&mut self, ctx: &mut Ctx, player: &Player) {
        let map = Bits {
            bits: self.bits.clone(),
        };
        ctx.send(&player.id, map)
            .expect("7,209 bytes is within a message's 64 KiB");
    }

    fn on_command(
        state: Pending<'_, Self>,
        _player: PlayerId,
        command: Command,
    ) -> Result<(), Refusal> {
        let Command::Set { x, y, on } = command;
        state.check(within("Set.x", x, 0..WIDTH))?;
        state.check(within("Set.y", y, 0..HEIGHT))?;
        let (map, ctx) = state.accept();
        map.set(ctx.store_mut(), x, y, on);
        ctx.send_all(Tile { x, y, on })
            .expect("a tile is a few bytes");
        Ok(())
    }
}

fn main() {
    jamfox::run::<Bitmap>()
}

#[cfg(test)]
mod tests {
    use jamfox::test::{Connection, World, encoded_size, store};

    use super::*;

    fn received<T: serde::de::DeserializeOwned>(player: &Connection) -> T {
        let mut received = player.received();
        assert_eq!(received.len(), 1, "one message");
        received.remove(0).read()
    }

    #[test]
    fn a_chunk_is_809_bytes_as_a_row() {
        assert_eq!(
            encoded_size(&Bits {
                bits: vec![0xff; CHUNK]
            }),
            809
        );
    }

    #[test]
    fn the_map_comes_back_after_an_eviction() {
        let world = World::new();
        let map = world.actor("map", "main");
        let ada = world.player("ada").connect(&map);
        assert_eq!(received::<Bits>(&ada).bits, vec![0; SIZE]);

        let tile = Tile {
            x: 319,
            y: 179,
            on: true,
        };
        ada.send(&Command::Set {
            x: 319,
            y: 179,
            on: true,
        })
        .expect("the map ran the command");
        assert_eq!(received::<Tile>(&ada), tile);
        ada.disconnect();

        map.evict();
        let bo = world.player("bo").connect(&map);
        let mut expected = vec![0; SIZE];
        expected[SIZE - 1] = 0x80;
        assert_eq!(received::<Bits>(&bo).bits, expected);
    }

    #[test]
    fn changing_one_tile_writes_one_row() {
        let mut store = store();
        let mut map = Bitmap {
            bits: vec![0; SIZE],
        };

        // Line 20 begins chunk 1.
        map.set(&mut store, 5, 20, true);

        let keys: Vec<String> = store
            .list::<Bits>(ROWS, "")
            .map(|row| row.unwrap().0)
            .collect();
        assert_eq!(keys, ["01"]);
        assert_eq!(Bitmap::load(&store).unwrap().bits, map.bits);
    }
}
```

## A game that ticks

- A repeating timer drives the tick: `setup.set_repeating_timer("tick", period)` in `resume`,
  which runs on every instance and does nothing while the tick stands. The SDK sets it again after
  each firing, on its rhythm, and an actor that was away fires once rather than catching up
  ([Timers: Repeating](/timers/#repeating)). Don't keep a tick by hand from `start`: the first
  firing handled without setting it again stops it for good
  ([The tick that stops](/timers/#the-tick-that-stops)).
- Commands queue orders in small rows of their own, or in a small state, and the tick applies them,
  so a command writes a few bytes and the tick writes what it changed.
- A tick with more work than one quantum's fuel returns `Next::Again` between parts
  ([Timers: Work in parts](/timers/#work-in-parts)).
- Save a tick's state every tick, not every tenth: an actor kept only in memory between saves loses
  the ticks since the last one at every new instance, and players see the game jump back
  ([State: What state should not hold](https://docs.jamfox.com/concepts/state/#what-state-should-not-hold)).
- A tick's handler never panics on what grows with the game, since a firing that always crashes
  stalls the tick for good. Test the tick with the largest state the game allows.

## Before a deploy

A world plays the version it started with for good
([Versions](https://docs.jamfox.com/concepts/versions/)). Habits that keep what a game has saved,
sent and served readable by a later version of its code all the same:

- Never rename a variant or a field that a saved state, a row, a command or a page reads: a kind is
  a variant's name, and a struct is a map keyed by its fields' names. Keep the old name on the wire
  with `#[serde(rename = "…")]`, and give a field added to a saved type `#[serde(default)]`.
- Pin the SDK by a release's tag or a commit, and move the pin on purpose, with the game's tests
  run against the new one.
- Test the largest a `Snapshot` state or a row can get against the store's 4 KiB with
  `jamfox::test::encoded_size`, and the largest view against `jamfox::PAYLOAD_LIMIT`.
