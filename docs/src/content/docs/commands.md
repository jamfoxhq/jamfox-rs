---
title: Commands and refusals
description: How to declare an actor type's Command enum, how a command's kind and payload are read, how every message and row the SDK writes is encoded, and how on_command accepts, refuses or checks a command through Pending, with within for ranges.
---

A command is what a page sends an actor: a kind, such as `Move`, and a payload. The SDK reads it as
a variant of the actor type's `Command` enum and hands it to `on_command`, which accepts it or
refuses it. [Players and pages: Commands](https://docs.jamfox.com/concepts/players-and-pages/#commands)
says what the platform does with a command; this page is the SDK's side.

## The Command enum

`Actor::Command` is a plain enum deriving `Deserialize`. Derive `Serialize` too, so that a test can
send it as a page would ([Testing](/testing/)).

```rust no_run
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
enum Command {
    /// The page sends `send("Move", { from: "e2", to: "e4" })`.
    Move { from: String, to: String },
    /// The page sends `send("Resign", {})`.
    Resign,
    /// A field the page may leave out.
    Chat {
        text: String,
        #[serde(default)]
        to_team: bool,
    },
}
```

How a command is read:

- **The kind is the variant's name**, as serde names it: `Move`. A `#[serde(rename)]` changes it,
  and `#[serde(alias)]` and a `#[serde(other)]` variant work as they do anywhere in serde.
- **The payload is the variant's content**: a map of a struct variant's fields, by name. A unit
  variant takes nil or any map, and ignores what is in it. A struct variant reads nil as an empty
  map. A newtype or tuple variant reads its content as serde does. An empty payload reads as nil.
- **A member the variant has no field for is ignored**, at any depth, so a page or an actor of
  another version may send members this build does not know. A misspelt member is ignored too, and
  its field then takes its default, or the command is refused as missing it.
- **A missing member is refused**, unless its field is an `Option` or has `#[serde(default)]`.

The enum must be in serde's default representation. One with `#[serde(tag = "…")]`, with or without
`content`, or with `#[serde(untagged)]`, fails every start with advice, since a command's variant is
its kind, not a field of its payload.

Once a game is deployed, add variants and never rename them: a command a page sends of the old
kind would not run.

## What the SDK does not run

A command the SDK cannot read never reaches `on_command`. It is not a refusal, which is the game's
alone: the SDK answers it as a command that did not run, and the page's `send` fails with a sentence
that begins `the game could not read this command: `, as it fails for a command the game crashed
on. The batch goes on, so nothing a player sends can crash the actor this way. The sentence then
says why:

- its kind names no variant: `no handler for command Jump; this game takes Move, Resign, Chat`;
- its payload does not read as the variant: `Move could not be decoded: ` and serde's reason;
- bytes are left over after the variant's content.

A command queued for an actor that ended in its start, its key declined or not one its type writes, does not run either, and
its sentence begins `this actor has ended: ` ([Ending an actor](/ending/#declining-a-key)).

The runtime, too, answers a command as one that did not run when it is queued for an actor with
saved state that has failed to start many times in a row: the page's `send` fails with `the game
cannot run just now, so this command did not run`.

## Pending

`on_command` gets the state as a `Pending`: the state and its `Ctx`, both read-only.

- `state.accept()` takes the command and gives `(&mut Self, &mut Ctx)` to change.
- `state.refuse(reason)` refuses it, and gives the `Refusal` to return as `Err`.
- `state.check(result)` hands back an `Ok`'s value, and refuses with an `Err`'s reason, for `?`:
  `state.check(within(..))?` for a check that returns nothing, and
  `let at = state.check(state.stone_of(..))?` for a lookup that returns what it found.
- Before either, `state.field` reads the state, and `state.ctx()` reads the clock, the players, the
  timers and the store.

`refuse` and `check` borrow the `Pending`, and `accept` consumes it, so the compiler stops a change
to the state before `accept()` and a call to `refuse` or `check` after it, and the SDK crashes a
handler that returns `Err` after it ([Refusing after accepting](#refusing-after-accepting)). A
refused command has changed nothing. Returning `Ok(())` without accepting also changes
nothing, and tells nobody.

Since `refuse` borrows, a lookup that finds nothing can refuse in place, with
`.ok_or_else(|| state.refuse(..))?`, as
[Reading the state before accepting](#reading-the-state-before-accepting) shows.

```rust no_run
use jamfox::{Actor, Error, Main, Pending, PlayerId, Refusal, Setup, Snapshot, within};
use serde::{Deserialize, Serialize};

jamfox::actor_types! { Board = "board": jamfox::Nothing, key Main; }

#[derive(Serialize, Deserialize)]
enum Command {
    Place { x: u32, y: u32 },
    Take { x: u32, y: u32 },
    Clear,
}

/// A refusal with structure, which the page receives as `{ x, y, by }`.
#[derive(Serialize)]
struct Taken {
    x: u32,
    y: u32,
    by: PlayerId,
}

#[derive(Serialize)]
struct Placed {
    x: u32,
    y: u32,
    by: PlayerId,
}

#[derive(Default, Serialize, Deserialize)]
struct Grid {
    owner: Option<PlayerId>,
    stones: Vec<(u32, u32, PlayerId)>,
}

impl Grid {
    /// Where `player`'s stone at (x, y) is in the list, or why there is none.
    fn stone_of(&self, x: u32, y: u32, player: &PlayerId) -> Result<usize, &'static str> {
        self.stones
            .iter()
            .position(|s| (s.0, s.1, &s.2) == (x, y, player))
            .ok_or("you have no stone there")
    }
}

impl Actor for Grid {
    type Command = Command;
    type Type = Board;
    type Persistence = Snapshot;

    fn start(_: &mut Setup, _: Main) -> Result<Self, Error> {
        Ok(Grid::default())
    }

    fn on_command(
        state: Pending<'_, Self>,
        player: PlayerId,
        command: Command,
    ) -> Result<(), Refusal> {
        match command {
            Command::Place { x, y } => {
                // Refused here, nothing has changed.
                state.check(within("Place.x", x, 0..8))?;
                state.check(within("Place.y", y, 0..8))?;
                if let Some((_, _, by)) = state.stones.iter().find(|s| (s.0, s.1) == (x, y)) {
                    return Err(state.refuse(Taken { x, y, by: by.clone() }));
                }
                let (grid, ctx) = state.accept();
                // The first to place a stone owns the board.
                grid.owner.get_or_insert_with(|| player.clone());
                grid.stones.push((x, y, player.clone()));
                ctx.send_all(Placed { x, y, by: player })
                    .expect("two numbers and an id are never too big");
            }
            Command::Take { x, y } => {
                // check hands back where the stone is, a number, which borrows nothing.
                let at = state.check(state.stone_of(x, y, &player))?;
                let (grid, _ctx) = state.accept();
                grid.stones.remove(at);
            }
            Command::Clear => {
                if state.owner.as_ref() != Some(&player) {
                    return Err(state.refuse("only the board's owner clears it"));
                }
                let (grid, _ctx) = state.accept();
                grid.stones.clear();
            }
        }
        Ok(())
    }
}

fn main() {
    jamfox::run::<Grid>()
}
```

`player` is who sent the command, as the connection says. A `PlayerId` inside a command names
someone else and proves nothing about who sent it, and one longer than an id can be, 64 bytes, is
a command that does not decode, which does not run ([Players and views](/players/#playerid)).

### Reading the state before accepting

What a handler reads of `state` borrows the `Pending`, and `accept()` moves it, so a reference into
the state cannot be held across `accept()`. Copy out what you need before `accept`, or look it up
again after. This does not compile, because `seat` still borrows `state` when `accept()` moves it:

```rust ignore
let seat = state.seats.get(&player).ok_or_else(|| state.refuse("you have no seat"))?;
let (table, _ctx) = state.accept(); // error[E0505]: cannot move out of `state` because it is borrowed
table.moves.push(seat.n);
```

Copying the seat's number out first does:

```rust no_run
use std::collections::BTreeMap;

use jamfox::{Actor, Error, Main, Pending, PlayerId, Refusal, Setup, Snapshot};
use serde::{Deserialize, Serialize};

jamfox::actor_types! { TableType = "table": jamfox::Nothing, key Main; }

#[derive(Serialize, Deserialize)]
enum Command {
    Move,
}

#[derive(Serialize, Deserialize)]
struct Seat {
    n: u32,
}

#[derive(Default, Serialize, Deserialize)]
struct Table {
    seats: BTreeMap<PlayerId, Seat>,
    moves: Vec<u32>,
}

impl Actor for Table {
    type Command = Command;
    type Type = TableType;
    type Persistence = Snapshot;

    fn start(_: &mut Setup, _: Main) -> Result<Self, Error> {
        Ok(Table::default())
    }

    fn on_command(
        state: Pending<'_, Self>,
        player: PlayerId,
        command: Command,
    ) -> Result<(), Refusal> {
        match command {
            Command::Move => {
                let n = state
                    .seats
                    .get(&player)
                    .ok_or_else(|| state.refuse("you have no seat"))?
                    .n;
                let (table, _ctx) = state.accept();
                table.moves.push(n);
            }
        }
        Ok(())
    }
}

fn main() {
    jamfox::run::<Table>()
}
```

A value too big to copy is looked up again on the state `accept()` gives, where it can be changed
too.

### Refusing after accepting

Once `accept()` has taken the command, the handler returns `Ok(())`. The compiler stops a call to
`refuse` or `check` after `accept()` on the same `Pending`, but not a `Refusal` made before
`accept()` and returned after it. So the SDK checks at run time: a handler that returns `Err` after
`accept()` crashes the quantum, saying so on stderr
([Errors: Crashes the SDK causes](/errors/#crashes-the-sdk-causes)). That holds even when the
handler changed nothing after accepting, since the rule depends only on what was called. A crash
keeps nothing the quantum did
([State: What a crash loses](https://docs.jamfox.com/concepts/state/#what-a-crash-loses)), so a
refused command still has changed nothing, and the page's `send` fails as for any command the game
crashed on, never with a reason.

## within

```rust ignore
pub fn within<T: PartialOrd + Display>(field: &str, value: T, range: impl RangeBounds<T>)
    -> Result<(), String>;
```

Says whether `value` lies in `range`, in words a refusal can carry. It is made for `state.check`:

```rust
use jamfox::within;

assert_eq!(within("Bet.chips", 5, 1..=100), Ok(()));
assert_eq!(
    within("Bet.chips", 0, 1..=100),
    Err("Bet.chips is 0, below its minimum of 1".to_owned())
);
assert_eq!(
    within("Bet.chips", 101, 1..=100),
    Err("Bet.chips is 101, above its maximum of 100".to_owned())
);
assert_eq!(
    within("Move.rank", 8, 0..8),
    Err("Move.rank is 8, at or above its limit of 8".to_owned())
);
```

An end the range excludes says `at or below its limit of` or `at or above its limit of`. A value
that does not compare, such as a NaN, lies in no range with an end, and is refused by the range's
first end.

## Refusals

A reason is any `Serialize`, and reaches the page as a value: a string is a sentence, and a struct
or an enum is structured. serde decides the shape: a struct is a map of its fields, a unit struct or
`()` is nil, a unit variant a string, and a newtype its inner value.

A refusal is the command's answer, and goes to the page that sent it alone, whose `send` fails
with the reason ([Writing the page](https://docs.jamfox.com/guides/writing-the-page/)). The SDK
tells the runtime the answer in the commit that handled the command, and the runtime keeps it with
the command, so a command the page sends again, after a reconnection, a move or a failover, is
answered the same, reason and all. It is never a message of its own, so a game may send a message
of kind `Refused` as of any other. A refusal of another actor's message goes back to that actor
([Messages between actors](/messages/#when-a-message-does-not-run)).

A reason is at most 4 KiB as the SDK encodes it, the most the runtime keeps of one. One longer, or
one that cannot be written, is sent as a sentence of the SDK's in its place, such as `the reason
this was refused for was 5003 bytes, too big to send`, and a line on stderr says what went wrong.
The command is refused either way.

A refusal and a command that did not run need a `jamfox` command that takes them as answers. On an
older one the actor crashes at the first, saying `the runtime running this actor is older than its
SDK` and to update the `jamfox` command; that first one was taken as handled.

Only `Pending::refuse` and `Pending::check` make a `Refusal`, and one returned after `accept()`
crashes ([Refusing after accepting](#refusing-after-accepting)).

## The encoding

Every value the SDK sends or stores is MessagePack, written one way: commands and messages, a
refusal's reason, a `Snapshot` actor's state and every value in the store. A game's types derive
serde's traits, and none of the SDK's.

- A struct is a map from its fields' names, as serde names them, never an array by position. So a
  value written by an earlier or later version of its type reads as serde's attributes say: a field
  added since reads with `#[serde(default)]`, and a field the reader does not know is ignored.
- A type that serde writes one way for people and another for machines, such as a uuid, a date or
  an IP address, is written the way for people: a page gets the string it would show.
- NaN and the infinities arrive as themselves.
- A `Vec<u8>` is a list of integers, as any list is, unless its field is marked
  `jamfox::bytes` ([Bytes](#bytes)).
- A unit struct is nil, as `()` is, wherever it is in a value, so a page reads it as `null`. A
  message that is itself a unit struct or a unit variant is sent with an empty map as its payload.
- A map's keys need not be strings, but a page's object has only string keys. A command field such
  as `BTreeMap<u32, _>` refuses the `{"3": …}` a page sends, so key it by `String`, or take a list
  of pairs.
- The SDK does not turn on serde_json's `float_roundtrip` feature. A game that reads floats with
  serde_json itself, and needs each to read back as the float written, turns it on in its own
  `Cargo.toml`.

### Bytes

A `Vec<u8>`, a `[u8]` or a `[u8; N]` is written as serde writes any list, an array of integers:
1 byte each under 128 and 2 each from 128, so 3,000 random bytes take about 4,500. A field marked
`#[serde(with = "jamfox::bytes")]` is written as MessagePack's bytes, bin, instead: 1 byte each
after a length, so the same 3,000 take 3,003.

Mark a field by what the page wants of it. A list of numbers the page maps over, such as a hand of
cards, stays unmarked, and the browser client decodes it as an `Array`. Opaque binary data, such as
a bitmap or a compressed blob, is marked, and the client decodes it as a `Uint8Array`
([Values](https://docs.jamfox.com/client/values/)).

```rust
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Map {
    width: u16,
    /// One bit a tile.
    #[serde(with = "jamfox::bytes")]
    bits: Vec<u8>,
}

let map = Map { width: 320, bits: vec![0xff; 3000] };
// 3,000 bytes, and a few for the map, its fields' names and the length.
assert!(jamfox::test::encoded_size(&map) < 3100);
```

- It writes a `Vec<u8>`, a `Box<[u8]>`, a `[u8; N]`, or a `&[u8]` in a type that is only sent, and
  reads a `Vec<u8>`, a `Box<[u8]>` or a `[u8; N]`, the last only from exactly N bytes. An
  `Option<Vec<u8>>` is not served. An empty field is bin of no bytes.
- It reads bin, an array of integers from 0 to 255, so that a row or a message written before the
  field was marked still reads, and a string, as its UTF-8 bytes. So in an enum with
  `#[serde(untagged)]`, a variant of bytes placed before a variant of a `String` takes the string.
- It reads inside an enum with `#[serde(tag)]` or `#[serde(untagged)]`, and through
  `#[serde(flatten)]`, as it does anywhere else.
- Bytes have no JSON form, so a value holding them does not read as a `serde_json::Value`: a test
  reads such a message as the game's type ([Testing](/testing/#message-and-replies)).

The browser client decodes each message into a plain value, and encodes each command from one
([Browser client](https://docs.jamfox.com/reference/browser-client/)).

## Interior mutability

Keep `Cell`, `RefCell`, `Mutex` and atomics out of an actor's state. They can change the state
through the read-only `Pending`, and a `Snapshot` actor would then save that change although the
command was refused ([State: What state should not hold](https://docs.jamfox.com/concepts/state/#what-state-should-not-hold)).
