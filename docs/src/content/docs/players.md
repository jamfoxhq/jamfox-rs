---
title: Players and views
description: PlayerId and every way to make, read and compare one; Player and the Profile a player connects with, and showing their handles; who is here with ctx.players() and ctx.player(&id); sending a message to one player or to everyone, what a message's kind and payload are, and when a send is refused; and sending each player a view of their own to keep secrets.
---

An actor knows a player by a `PlayerId`, hears them arrive, with who they are, and leave, and sends
them messages.
[Players and pages](https://docs.jamfox.com/concepts/players-and-pages/) says what the platform does
with each; this page is the SDK's API for it.

## PlayerId

```rust ignore
pub struct PlayerId(/* private */);
```

A player's id: stable, opaque and never empty. It means nothing to a person: show their handle
instead ([Profile](#profile)).

Two rules apply, and they differ:

- **Every id an actor is given as a player is 1 to 64 of `A-Z`, `a-z`, `0-9`, `-` and `_`.**
  Jamfox issues ids of no other form, `jamfox serve` ends a page whose `?player=` is of another
  form, and `jamfox test` fails a test that connects a player by one. So a player's id is always a
  valid key, and `key PlayerId` stubs to it always work
  ([Players and pages](https://docs.jamfox.com/concepts/players-and-pages/#what-an-actor-knows-about-a-player)).
- **A `PlayerId` itself checks only the length: 1 to 64 bytes of any text.** Parsing, `try_from`
  and deserializing all take `"bad id!"` or `"é"`, and refuse only an empty text and one longer
  than 64 bytes. So a `PlayerId` read out of a command or a row may be of a form no real player
  has, and a stub keyed by it then fails with `Misuse::NotAKey`.

A test's players are held to the first rule: a test that connects a player by an id of another
form, such as `"bob smith"`, fails at that call ([Testing](/testing/#worldactor)), so name them by
ids such as `alice` or `p-1`. A test can still hand an actor a `PlayerId` no real player has, in a
command or a message, to test what the actor makes of one.

Where one comes from:

- **A handler's argument.** `on_command` and `on_disconnect` are given the player's id, and
  `on_connect` the [`Player`](#player), whose `id` it is, as the connection says. This is the only
  id that proves who sent a command.
- **`ctx.players()`**, everyone connected, each a `Player` with its `id`.
- **Text**, with `str::parse` or `PlayerId::try_from(String)`, which return
  `Misuse::NotAPlayerId` for an empty text or one longer than 64 bytes, and take any other. Use it
  to read back an id you stored as text, such as a row's key, and in tests to name a player.
- **Deserializing**, under the same rules, so a `PlayerId` field in a command, a message or a saved
  state is checked for its length as it is read, and for nothing else.

An id made from text proves nothing about who is connected or that the player exists: it is only
text in the shape of an id. There is no `Default`, so a seat nobody has taken is an
`Option<PlayerId>`.

What it does:

- `as_str()`, `Deref<Target = str>`, `AsRef<str>` and `Display` give its text.
- It compares with a `str` and a `&str` (`player == "alice"`), and is `Eq`, `Ord` and `Hash`.
- It is `Borrow<str>`, so a `BTreeMap<PlayerId, _>` is looked up by `&str`.
- It serializes as a plain string, so it keys a map in JSON and in MessagePack.
- `PlayerId::from(&player)` is a copy, so that a stub keyed by a player is `Character::new(&player)`
  ([Actor types and keys](/actor-types/)).

```rust
use std::collections::BTreeMap;

use jamfox::{Misuse, PlayerId};

fn main() -> Result<(), Misuse> {
    let alice: PlayerId = "alice".parse()?;
    assert_eq!(alice, "alice");
    assert_eq!(alice.as_str(), "alice");
    assert_eq!(alice.to_string(), "alice");

    let bob = PlayerId::try_from("bob".to_owned())?;
    let scores = BTreeMap::from([(alice, 3), (bob, 1)]);
    assert_eq!(scores.get("bob"), Some(&1));

    assert_eq!("".parse::<PlayerId>(), Err(Misuse::NotAPlayerId { size: 0, limit: 64 }));
    // Only the length is checked: this is a PlayerId, though no real player has it.
    assert!("bad id!".parse::<PlayerId>().is_ok());
    Ok(())
}
```

## Player

```rust ignore
#[non_exhaustive]
pub struct Player {
    pub id: PlayerId,
    pub profile: Profile,
}
```

A connected player: their id, and the profile the platform gives with them as they connect.
`on_connect` is given one, and `ctx.players()` lists everyone here as one apiece. It is `Clone`,
`Debug` and `Eq`. It is `#[non_exhaustive]`: a later release may tell an actor more of a player,
as a field of its own, so a game reads a `Player` and never makes one; a test connects a player
with a profile of its choosing ([Testing: Who a player is](/testing/#who-a-player-is)).

What it holds is as fresh as the player's latest connect, not as what the platform says of them
now. A player who changes their handle while here is not told of at once: the new profile arrives
the next time their page connects to the actor, as after a reconnect or a move, when `on_connect`
runs again with the new `Player` and `ctx.players()` holds it from then on. `on_connect` may also
run again with a `Player` equal to the one the actor holds, so a game takes it as "bring this
page up to date", not as "something about the player changed". A player who has left is told of again
only when they come back, so a handle a game stored for a player who is not here is as old as
their last connect.

## Profile

```rust ignore
#[non_exhaustive]
pub struct Profile {
    pub handle: String,
}
```

What a player shows of themselves. `handle` is the player's public name on Jamfox: 1 to 40 bytes of
`a-z`, `0-9` and `-`, the first a letter or a digit. Show it where you would otherwise show their
id. A game may rely on that shape, for instance to know a row holding a handle always fits.
`Profile` is `#[non_exhaustive]`: the platform may say members this build does not know, which are
ignored. It serializes as a map of its fields by name, `{"handle": "ada-l"}`. A test makes one with
`jamfox::test::profile(handle)`, which takes any text.

Under `jamfox serve`, a player's handle is their id unless `jamfox serve` is told another
([Running it locally](https://docs.jamfox.com/guides/running-locally/)).

## Who is here

`ctx.players()` is everyone the actor has been told is connected, as of the event being handled,
each a `Player`, sorted bytewise by id. In `on_connect` it already includes the newcomer, and in
`on_disconnect` it no longer includes the leaver. In `start` and `resume` it is everyone the actor
had been told of when the instance started, each with the profile they last connected with; an
actor's first start finds nobody. The record survives every new instance, so an actor never needs
to keep its players' profiles itself
([Players and pages: What an actor knows](https://docs.jamfox.com/concepts/players-and-pages/#what-an-actor-knows-about-a-player)).

`ctx.player(&id)` is one of them, the `Player` with that id, or `None` if the actor has not been
told they are here: they never connected, or they have left. It borrows the player rather than
copying everyone, so a handler that wants one player's handle, such as a command's sender's, asks
for that one. A command's sender is almost always here, since a command comes over their
connection, but not always: a player left out of a start
([Errors: The SDK's lines on stderr](/errors/#the-sdks-lines-on-stderr)) can still send one. A
handler that needs the sender's profile says what happens without it; this one refuses the
command:

```rust no_run
use jamfox::{Actor, Error, Main, Manual, Pending, PlayerId, Refusal, Setup};
use serde::{Deserialize, Serialize};

jamfox::actor_types! { Square = "square": jamfox::Nothing, key Main; }

#[derive(Deserialize)]
enum Command {
    Shout { text: String },
}

/// A shout, and who shouted it, by handle.
#[derive(Serialize)]
struct Shouted {
    by: String,
    text: String,
}

struct Crier;

impl Actor for Crier {
    type Command = Command;
    type Type = Square;
    type Persistence = Manual;

    fn start(_: &mut Setup, _: Main) -> Result<Self, Error> {
        Ok(Crier)
    }

    fn on_command(
        state: Pending<'_, Self>,
        player: PlayerId,
        command: Command,
    ) -> Result<(), Refusal> {
        let Command::Shout { text } = command;
        let Some(here) = state.ctx().player(&player) else {
            return Err(state.refuse("the square does not know you are here yet"));
        };
        let by = here.profile.handle.clone();
        let (_, ctx) = state.accept();
        if let Err(misuse) = ctx.send_all(Shouted { by, text }) {
            eprintln!("the shout was not sent: {misuse}");
        }
        Ok(())
    }
}

fn main() {
    jamfox::run::<Crier>()
}
```

## Showing handles

Everyone's handle, sent to everyone whenever someone arrives or leaves. The actor keeps nothing:
`ctx.players()` already has every player's profile, in every instance.

```rust no_run
use std::collections::BTreeMap;

use jamfox::{Actor, Ctx, Error, Main, Manual, Pending, Player, PlayerId, Refusal, Setup};
use serde::{Deserialize, Serialize};

jamfox::actor_types! { Room = "room": jamfox::Nothing, key Main; }

#[derive(Deserialize)]
enum Command {}

/// Everyone's handle, by id, as each page shows it.
#[derive(Serialize)]
struct Names {
    names: BTreeMap<PlayerId, String>,
}

struct Lounge;

fn send_names(ctx: &mut Ctx) {
    let names = ctx
        .players()
        .into_iter()
        .map(|player| (player.id, player.profile.handle))
        .collect();
    if let Err(misuse) = ctx.send_all(Names { names }) {
        eprintln!("the names were not sent: {misuse}");
    }
}

impl Actor for Lounge {
    type Command = Command;
    type Type = Room;
    type Persistence = Manual;

    fn start(_: &mut Setup, _: Main) -> Result<Self, Error> {
        Ok(Lounge)
    }

    fn on_command(_: Pending<'_, Self>, _: PlayerId, command: Command) -> Result<(), Refusal> {
        match command {}
    }

    fn on_connect(&mut self, ctx: &mut Ctx, _player: &Player) {
        send_names(ctx);
    }

    fn on_disconnect(&mut self, ctx: &mut Ctx, _player: PlayerId) {
        send_names(ctx);
    }
}

fn main() {
    jamfox::run::<Lounge>()
}
```

The names grow with the players, so a room of thousands sends something smaller
([Sending to players](#sending-to-players)). [Testing: A handle](/testing/#a-handle) tests this
room.

## Sending to players

```rust ignore
pub fn send(&mut self, to: &PlayerId, message: impl Serialize) -> Result<(), Misuse>;
pub fn send_all(&mut self, message: impl Serialize) -> Result<(), Misuse>;
```

`send` sends one player a message. `send_all` sends everyone in `ctx.players()` the same message,
encoded once; with nobody connected it sends nothing, but still returns an error for a message that
could never be sent. Both are on the handlers' `Ctx` alone, not on `Setup`.

A message's **kind** is the name of the struct or enum variant sent, as serde names it, and its
**payload** is the value's content ([The encoding](/commands/#the-encoding)). The page handles it by
that kind, so a struct `Board` reaches the page's `on: { Board: … }`. Renaming the type, or
`#[serde(rename)]` on it, changes the kind.

A send returns `Err(Misuse)` and sends nothing for:

- a kind longer than `KIND_LIMIT`, 256 bytes: `Misuse::KindTooLong`;
- a payload longer than `PAYLOAD_LIMIT`, 64 KiB: `Misuse::PayloadTooBig`;
- a value with no name to be its kind, such as a number, a string, a `Vec`, a map, a tuple, an
  `Option` or a `serde_json::Value`: `Misuse::NoKind`; send a struct that holds it;
- a kind that is empty, as `#[serde(rename = "")]` makes one: `Misuse::EmptyKind`;
- content that cannot be written, such as a value whose own `Serialize` fails: `Misuse::Unwritable`.

A message small by construction, such as a number and an id, may `expect` its send. One that grows
with the game, such as a list of every player, has something smaller to send in its place, or is
sent in parts:

```rust no_run
use jamfox::{Ctx, PlayerId};
use serde::Serialize;

#[derive(Serialize)]
struct Welcome {
    value: i64,
    handles: Vec<String>,
}

#[derive(Serialize)]
struct Value {
    value: i64,
}

fn welcome(ctx: &mut Ctx, player: &PlayerId, value: i64) {
    // The list of handles grows with the world, so the welcome may be too big to send: the
    // player is then sent the value alone, which never is.
    let handles = ctx.players().into_iter().map(|p| p.profile.handle).collect();
    if let Err(misuse) = ctx.send(player, Welcome { value, handles }) {
        eprintln!("{misuse}");
        ctx.send(player, Value { value }).expect("a number is never too big");
    }
}
```

Besides these limits on each message, a quantum may send only so much in all; past it the quantum
crashes ([Limits: An actor's work](https://docs.jamfox.com/concepts/limits/#an-actors-work)). A
timer's handler with more to send sends the rest in a later part ([Timers](/timers/#work-in-parts)).

A message to a player who has no stub open to the actor is dropped. A player who comes back is
caught up by what `on_connect` sends them
([Players and pages: Messages to players](https://docs.jamfox.com/concepts/players-and-pages/#messages-to-players)).

## A view for each player

`send_all` sends everyone the same thing. A game in which players see different things, such as
their own hand of cards, sends each player their own view, and sends it again after every change.
A page draws whatever it was last sent, so a player who reconnects is up to date as soon as
`on_connect` has sent them their view.

```rust no_run
use jamfox::{Ctx, PlayerId};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Seat {
    player: PlayerId,
    hand: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
struct Table {
    seats: Vec<Seat>,
}

/// What one player is shown: their own hand, and how many cards each other seat holds.
#[derive(Serialize)]
struct View<'a> {
    hand: &'a [u8],
    others: Vec<usize>,
}

impl Table {
    fn view_for(&self, player: &PlayerId) -> View<'_> {
        let mine = self.seats.iter().find(|seat| &seat.player == player);
        let others = self.seats.iter().filter(|seat| &seat.player != player);
        View {
            hand: mine.map_or(&[], |seat| &seat.hand),
            others: others.map(|seat| seat.hand.len()).collect(),
        }
    }

    /// Sends every connected player their own view: the whole of what their page shows.
    fn send_views(&self, ctx: &mut Ctx) {
        for player in ctx.players() {
            if let Err(misuse) = ctx.send(&player.id, self.view_for(&player.id)) {
                eprintln!("{} was not sent their view: {misuse}", player.id);
            }
        }
    }
}
```

`View` borrows from the state, which a message may: a send encodes the value at once. Its kind is
`View` whatever its lifetime.

A player who is connected but holds no seat is a spectator. What they are sent is the game's to
choose. [Recipes](/recipes/#seat-only-those-who-ask) has a lobby that seats only those who ask.
