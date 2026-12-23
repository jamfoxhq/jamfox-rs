# The Jamfox Rust SDK

Jamfox runs multiplayer games whose logic lives on the server: each game is a world of actors, and
each actor is a Rust program built for `wasm32-wasip1` and run in Jamfox's sandbox. This is the SDK
a game's actors are written against, the cargo package `jamfox`. Its reference's sources are in
[`docs/`](docs), a page for each part of the API, whose Rust samples `cargo test` compiles.

## Installing it

A game depends on it by git URL, pinned to a tag, so that a new release changes nothing under the
game until it moves the pin:

```toml
[dependencies]
jamfox = { git = "https://github.com/jamfoxhq/jamfox-rs", tag = "v0.2.1" }
# or rev = "<commit>" in place of the tag
serde = { version = "1", features = ["derive"] }
```

The SDK is written in edition 2024 and needs Rust 1.98 or later, its `rust-version`. You don't
install Rust for it: the `jamfox` command builds, serves and tests a game's actors with the Rust it
ships and pins (`jamfox build`, `jamfox serve`, `jamfox test`).

Build and test with the newest release of the `jamfox` command. A tag of the SDK may ask the runtime
for something a command older than it lacks; that command then refuses the game's actor, or the
test's call, naming what it lacks, and a newer one is the fix. While the SDK's version is 0.x, a
tag that could break a game's actors or its tests raises the minor version.

## Using it

An actor is one type that implements `Actor`, in a binary crate whose `main` hands it to `run`.
Each actor type is also declared, once, with `actor_types!` ([*Actor types and
keys*](#actor-types-and-keys)). `cargo doc --open` documents every item, and
[`example/`](example) is a small game to read whole: a lobby that opens numbered tables, and the
tables, which message the lobby, declare their types in a crate of their own, and end, with their
own tests.

```rust
pub fn run<A: Actor>() -> !  // A::Persistence says what it keeps of the game

pub trait Actor: Sized + 'static {
    type Command: DeserializeOwned;           // what players may send: an enum
    type Type: ActorType;                     // as actor_types! declares it: its name, messages, keys
    type Persistence: Persistence<Self>;      // Snapshot or Manual: what the SDK keeps of the game
    const EVENTS_PER_COMMIT: u32 = u32::MAX;  // the most frames a quantum takes; 1 runs each alone
    fn start(setup: &mut Setup, key: <Self::Type as ActorType>::Key) // a new game, when none is
        -> Result<Self, Error>;                                       // saved, for this actor's key
    fn resume(&mut self, setup: &mut Setup) -> Result<(), Error>;    // every instance; Ok by default
    fn on_command(state: Pending<'_, Self>, player: PlayerId, command: Self::Command)
        -> Result<(), Refusal>;
    fn on_message(state: Pending<'_, Self>, from: Stub, message: <Self::Type as ActorType>::Message)
        -> Result<(), Refusal> { /* refused */ }
    fn on_unhandled(&mut self, ctx: &mut Ctx, to: Stub, kind: &str, meta: &[u8],
                    why: Unhandled) { /* a line on stderr */ }
    fn on_connect(&mut self, ctx: &mut Ctx, player: PlayerId) {}
    fn on_disconnect(&mut self, ctx: &mut Ctx, player: PlayerId) {}
    fn on_timer(&mut self, ctx: &mut Ctx, timer: Timer) -> Next { Next::Done } // or Next::Again
    fn on_profile(&mut self, ctx: &mut Ctx, player: PlayerId,
                  profile: Result<Profile, ProfileError>) {}
}
```

Handlers act through `Ctx`, which reads the clock, players, timers and store, sends messages and
sets timers. A game derives serde's traits and none of the SDK's.

## Snapshot and Manual

Every actor type sets `type Persistence = Snapshot;` or `type Persistence = Manual;`.

A **Snapshot** actor's fields are its state. The SDK saves the whole value as MessagePack, in the
collection `sdk:state`, at the end of every quantum that changed it, in the same commit as
everything else, and restores it in every later instance, so eviction is invisible to the actor.
The type must be `Serialize` and `DeserializeOwned`. A state that would not read back, such as a
field skipped when saving without `#[serde(default)]`, crashes the quantum rather than being
saved. A saved state that no longer fits the type fails the start, with advice to give new fields
`#[serde(default)]`. A Snapshot is for small state: the state is one row of the store, which keeps
a value of at most 4 KiB, so a state that grows past it cannot be saved, and the save panics with
advice, crashing the quantum, which leaves the state as it last was. A state over the limit
straight out of `start` fails every start. State that grows belongs in rows of its own.

The SDK saves nothing of a **Manual** actor. It writes what must survive through `ctx.store_mut()`,
a row at a time, which suits state too big to save at every commit. An actor type changed from
Snapshot to Manual can migrate its last snapshot from `sdk:state` in `start` or `resume`; the SDK
deletes it in that commit.

How much a game should keep in a Snapshot, and how to lay out the rows of the rest, is in
[Sizing an actor](#sizing-an-actor).

## `start` and `resume`

`start` makes a new state when there is none: once in a Snapshot actor's life, and on every instance
of a Manual one. `resume` runs on every new instance once the state exists. It rebuilds what is not
saved, such as `#[serde(skip)]` fields or data from assets, which a deploy may change, and arms what
a new version needs, guarded by `if setup.timer(name).is_none()`.

Both take a `Setup`, a `Ctx` that cannot send or ask. The platform makes instances whenever it
needs to and players must not notice, so the types forbid anything a player would see. A helper
written as `fn arm<P>(ctx: &mut Ctx<P>)` works everywhere; one that takes `&mut Ctx` can also send
and ask, from any handler.

An `Err` from either fails the start: the SDK writes `jamfox: start failed: <reason>` to stderr and
traps, and nothing commits. Nobody is connected during an actor's first start.

## Commands and refusals

A command's kind names a variant of the actor's `Command` enum, and its payload is the variant's
content as MessagePack. The enum must use serde's default representation, or the start fails. Unknown
members are ignored, so pages and actors of other versions can send fields this build doesn't know;
the same goes for a misspelt one. An empty payload reads as nil. A kind with no variant, or a
payload that doesn't decode, never reaches `on_command`: the SDK answers it as a command that did
not run, saying why, and the page's `send` fails with that sentence.

A variant's name is its kind on the wire, a `Command`'s and a `Message`'s alike, and so is the name
of a struct sent as a message. Renaming one, by hand or with `#[serde(rename)]`, changes what pages
and other actors send and read, so once a game is deployed it adds variants and never renames them.

### The encoding

Everything the SDK sends and stores is MessagePack, written one way:

- A struct is a map from its fields' names, as serde names them, never an array by position, so a
  field added or removed reads as serde's attributes say.
- A type serde writes one way for people and another for machines, such as a uuid, a date or an IP
  address, is written the way for people: a page gets the string it would show.
- NaN and the infinities arrive as themselves, and bytes (`serde_bytes`) as bytes.
- A map's keys need not be strings, but a page's object has only string keys. A command field such
  as `BTreeMap<u32, _>` refuses the `{"3": …}` a page sends, so key it by `String`, or take a list
  of pairs.
- A unit struct is nil, as `()` is, wherever it is in a value, so a page reads it as `null`. A
  message that is itself a unit struct or a unit variant is an empty map.
- The SDK does not turn on serde_json's `float_roundtrip` feature. A game that reads floats with
  serde_json itself, and needs each to read back as the float written, turns it on in its own
  `Cargo.toml`.

The browser client decodes a message into a plain value and encodes a command from one
([the TypeScript SDK](https://github.com/jamfoxhq/jamfox-ts)).

`on_command` gets a `Pending`: the game and its `Ctx`, read-only. The handler either accepts the
command with `state.accept()`, which gives `&mut Self` and `&mut Ctx`, or refuses it with
`Err(state.refuse(reason))`. The types guarantee nothing changes the game before `accept()` and
nothing refuses after it. `state.check(result)?` refuses with an `Err`'s reason, and `within`
bounds a field:

```rust
let state = state.check(within("Increment.by", by, 1..=10))?;  // refused: nothing has changed
let (counter, ctx) = state.accept();
```

Returning `Ok(())` without accepting changes nothing and tells nobody.

A reason is any `Serialize`: a string, or a struct or enum for structured data. It is the
command's answer, which the SDK tells the runtime in the commit that handled the command and the
runtime keeps with it: the page's `send` fails with the reason, and the same command sent again,
after a reconnection or a move, is answered the same, reason and all. A refusal is the game's alone:
a command the SDK cannot read, or one queued for an actor that has ended, did not run, and the
page's `send` fails with the SDK's sentence saying why, as it does for a command the game crashed
on. A reason is at most 4 KiB as the SDK encodes it, the most the runtime keeps of one: a longer one
is sent as a sentence of the SDK's saying how long it was, with a line on stderr, since a refusal
has no caller to hand an error to; so is one whose reason cannot be written.

An actor built with this SDK needs a `jamfox` command, and a runtime, that takes these answers. On
an older one the actor crashes at its first refusal or failure, saying to update the `jamfox`
command; that first one was taken as handled.

Interior mutability (`Cell`, `RefCell`, `Mutex`, atomics) can change state through the read-only
`Pending`, and a Snapshot actor would save that change even for a refused command. Keep it out of
actor state.

`player` is who sent the command, according to the connection; a `PlayerId` inside a command proves
nothing about the sender. A `PlayerId` is 1 to 64 bytes, the runtime's limit, so a key that joins
one to a prefix of its own always fits the store's 256 bytes for a key, and a command naming a
longer one is refused. Its parsing checks only that length; the ids Jamfox gives actors are always
1 to 64 of `A-Z`, `a-z`, `0-9`, `-` and `_`.

## Messages and players

`ctx.send(&player, message)` sends a struct or enum variant: its kind is serde's name for it and its
payload is its content as MessagePack. A value with no name, such as a number, string, `Vec` or
`serde_json::Value`, is not sent, and the send returns `Misuse::NoKind`; so is one whose kind is
empty or whose content cannot be written. A message to a player whose page holds no stub to the actor, because
they are not connected or their page has closed it, is dropped; nothing keeps it for them, and their next
connect's `on_connect` is how they catch up. `send_all` sends one message to everyone in
`ctx.players()`. A message to a player is bounded as a command is: a kind of at most
`jamfox::KIND_LIMIT`, 256 bytes, and a payload of at most `jamfox::PAYLOAD_LIMIT`, 64 KiB. A larger
one is not sent: the send returns `Err(jamfox::Misuse)`, rather than the message reaching the server
to be dropped, and the game decides what to do instead. A message small by construction may
`expect` it; one that grows, such as a view of everything, is sent in parts, or something smaller is
sent in its place. A message to another actor is bounded the same way, and its meta to 256 bytes.

`ctx.players()` is who the actor has been told is here as of the event being handled, so it
includes the newcomer in `on_connect` and excludes the leaver in `on_disconnect`. The platform
keeps that record in the actor's store, so an actor made again, after a restart say, still has
its players, and a timer that came due meanwhile fires with them there. `on_connect` runs when a
player arrives, and when their page comes back having missed messages, as when its connection or
the server holding the actor changed under them. The runtime replays nothing, and the actor is not
told what the page missed: bringing the page up to date means sending the whole view again. `on_connect` cannot [work in parts](#work-in-parts), and one that crashes
alone is dropped, leaving the player connected and sent no view
([What a crash loses](#what-a-crash-loses)); so a view too big for one quantum is sent in parts from
a timer that `on_connect` sets for now. A page that comes back having missed nothing, while its player is still here, is not told of. A player is here once their
page opens a stub to the actor, and leaves when it closes the stub, or a few seconds after their
connection ends if it does not come back: a server that restarts, or an actor that moves, shows a
game no one leaving or arriving.

## Worlds

A world is one instance of a game: the actors one group of players shares. Any signed-in player
starts one from the game's page on jamfox.com, whether the game is in the catalogue or not, and is
taken to it at `/play/<id>`. That link is the invitation: anyone signed in who holds it can join,
and nothing else admits a player. A game has as many worlds as players start. Nobody owns one: no
record is kept of who started it, nothing lists worlds, and a world is kept until its game is
deleted.

A world plays the version of the game that was current when it started, for its whole life. A
deploy reaches the worlds started after it, not those already running.

Game code works inside one world. An actor reaches the actors and players of its own world, and a
page opens actors of its own world; neither can start a world, list worlds or send a player to
another. A game of many matches makes them as actors of one world, up to the world's limit on
actors ([*Limits*](#limits)). Nothing finds strangers to play with: a player reaches a world only
by its link. `jamfox serve` runs one world, and `jamfox::test::World::new()` makes a fresh one for
each test.

## Actor types and keys

A world holds any number of actors of each of its game's types. An actor is named by its type and
a **key** the game chooses, and whatever reaches a key first makes its actor: a page's stub, or
another actor's message. A game declares its types once, in a crate every actor crate of the game
depends on:

```rust
jamfox::actor_types! {
    pub Lobby  = "lobby":  ToLobby,  key Main;          // the name in jamfox.toml, the messages
    pub Table  = "table":  ToTable,  key String;        // it takes, and its keys
    pub Region = "region": ToRegion, key json (i32, i32);
}
```

Each makes a type whose `new(key)` is the stub to that actor, `Table::new("7")` or
`Region::new((4, 7))`, or `Err(jamfox::Misuse)` for a key it cannot have. An actor of the type says `type Type = Table;`, and its `start` is given its
key, read back as the type writes it, the one thing an actor is made with. What the key cannot say
comes in a message from whatever made the actor, which the actor waits for: a page may reach a new
table before the lobby's message that seats it does. An actor that needs its key later keeps it in
its state.

A key is 1 to 64 of `A-Z`, `a-z`, `0-9`, `-` and `_` on the wire. `key String`, `key PlayerId` and
an integer type write a key as its own text, `7` or a player's id, readable in logs. `key json T`
takes any serde type, written as base64url of its JSON, `(4, 7)` as `WzQsN10`. Maps and floats do
not belong in a key, since their JSON is not written one way only. `Type::new(key)` returns
`Misuse::NotAKey` for a key that does not write as one, a `String` with a space say, naming it,
`Misuse::Unwritable` for a `json` key serde_json cannot write, and `Misuse::KeyUnread` for one its
type does not read back; a key that is one by construction, an integer, a player's id or a fixed
name, may `expect` it. `jamfox::unique_key()` makes
a key of 128 random bits, 22 characters, too unlikely to meet another for a game to check, for a
match a lobby starts, say. `key Main` is for a type with one actor: `jamfox::Main` writes `main` and
reads nothing else, so `Lobby::new(Main)` is `lobby.main` and a page that names `lobby.x` gets
nowhere.

A key that is not one its type writes, `table.007` beside `table.7` or `lobby.x` say, ends that
actor at once, in its first quantum and before any of the game's code runs, and whatever was queued
for it does not run, answered "this actor has ended" with why. A key type can refuse values the same way: a newtype whose `from_key`
refuses them, or `#[serde(try_from = ..)]` on a `key json` type. A key the type reads but the game
has no actor for, a region off the map say, `start` declines with
`Err(jamfox::Decline::new("region (99, 3) is off the map").into())`, which ends the actor the same
way with the game's reason. Any other `Err` from `start` fails the start, which is tried again.

Any player of the world may open any actor, so an actor checks who sends to it: a character keyed
by a player's id refuses every other player's commands.

## Messages between actors

`ctx.send_to(&Table::new("7")?, message)` sends that actor a message of its type's
[`Message`](src/stub.rs), encoded as one to a player is, which makes the actor if nothing has. It
is kept with the commit that sends it, delivered at least once, after a restart included, and runs
once, in the order it was sent beside the others to that actor. `send_to_with` adds a meta of the
sender's own, up to 256 bytes, which comes back if the message does not run.

The receiver's `on_message` gets it decoded as its type's `Message`, a type of its own so that a
page can never send it, and takes or refuses it with the `Pending` it gets, as `on_command` does a
command. `from` is a `Stub` of no type the compiler knows: `from.is::<Lobby>()` and
`from.cast::<Table>()`, which gives the typed stub and its `key()`, say who it is. A message the
receiver cannot decode does not run, and its sender hears the SDK's sentence saying why. An actor
type that takes no messages declares `Nothing`. A `Stub`
serializes as its address, so an actor can keep stubs in its state.

A message that does not run comes back to its sender's `on_unhandled`, with its kind, its meta and
why: `Refused` with the receiver's reason, which `reason.read::<T>()` reads as the type the receiver
refused with, `NotRun` with the receiver's sentence for one its SDK could not read or that reached
it after it ended, or the runtime's for a receiver with saved state that keeps failing to start, `TooManyActors` for an actor never made because its world
holds as many as it may, 100, `NoSuchActor` for a type the game lacks, `TooBig` past a command's bounds, `Failed` when the receiver crashed on it alone or, holding no saved state,
failed to start ten times in a row, or `Undelivered` with the runtime's word for a reason this build of
the SDK does not know; `Unhandled` may gain variants, so a `match` on it needs an arm for the rest. The sender is not told when a
message has run.

A refusal, of a page's command or of another actor's message, is that one's answer, never a message
of its own, so `Refused` is a kind like any other. Every actor of a world runs the version the
world started on, so today
actors of different versions never meet. The SDK does not rely on that: a game's own message types
are the game's to keep compatible across its versions.

## Ending an actor

`ctx.end()` ends the actor once its handler's quantum commits. Every stub to it closes for good,
`Ended` on a page, and it handles what was queued for it already. Once everything it sent has been
answered it is deleted, with its store. A message or a stub to its key after that makes the key's
next life: a fresh actor, whose `start` sees an empty store, as for a key nobody has used. Nothing
lists a world's actors, so an actor that keeps others, a lobby keeping its tables, hears of an end
only if the ending actor tells it before it calls `end`.

An actor whose store holds nothing, as one that has never started, is deleted in the same way once
its start has failed ten times in a row: the messages sent to it come back `Failed`, and the next
message or stub to its key makes a fresh actor, which tries to start again. One whose store holds
something, a Snapshot actor whose saved state no longer reads back as its type say, keeps its store
and its place in the world, however often its start fails: nothing is deleted. Messages from other
actors still come back `Failed` after the tenth failure, and its start is tried again within a
minute while anything waits for it.

A page hears that the stub has ended, with Jamfox's sentence "this actor has ended" and never the
game's own reason, and nothing hands its player on to another actor. The page may open the same
key again, which reaches the fresh actor once the ended one is deleted. So a game that plays again
can reset the same actor and send the new view to the players it has, open a new actor under a new
key, or have each page open the same key again once its stub has ended.

A world holds at most 100 actors, or as many as Jamfox has set for its game, one that ended
counting until it is deleted. A game that makes actors for its players, such as a table each match,
ends each one when it is done with it.

## Keys nobody should make

Any player of a world can make an actor by opening a stub to a key nobody has used: a page with a
bug, a stale link to a table that ended, or a player who types addresses by hand. Such an actor
holds a place in the world until something ends it. A key its type rules out, or that `start`
declines, ends at once ([*Actor types and keys*](#actor-types-and-keys)). But a table a lobby never
made has a well-formed key, and only the game knows nobody made it. Either of two patterns ends such
an actor:

- **The guard:** an actor that waits to be set up, as a table waits for the lobby's `Seat`, arms a
  timer while it is not set up, cancels it in the handler that sets it up, and calls `ctx.end()`
  when it fires. A few minutes is plenty, since the maker's message is normally there in
  milliseconds. A Snapshot actor arms it in `start`, which runs once. A Manual actor's `start` runs
  on every instance, so it arms the timer only while its store has no mark of being set up, or a
  set-up actor would end itself after its next restart.

  ```rust
  fn start(setup: &mut Setup, key: String) -> Result<Self, Error> {
      setup.set_timer("unclaimed", setup.now() + Duration::from_secs(300));
      Ok(TableActor { key, seated: vec![] })
  }

  // In on_message, on the lobby's Seat:  ctx.cancel_timer("unclaimed");

  fn on_timer(&mut self, ctx: &mut Ctx, timer: Timer) -> Next {
      if timer.name == "unclaimed" && self.seated.is_empty() {
          ctx.end();
      }
      Next::Done
  }
  ```

- **Signed keys:** the maker puts a check on the keys it hands out, and the key type refuses a key
  whose check is wrong, so an actor nobody made ends before it runs any code. For example, the
  lobby makes a table's key from a random id and the first bytes of an HMAC of it under a secret,
  and the table's key type recomputes the HMAC from the same secret. The secret is a file in the
  actors' assets, which are never served to pages; it must not be in a public repository.

## Timers

`ctx.set_timer(name, at)` sets a named timer, replacing any earlier one of that name, and
`cancel_timer(name)` removes it. `timer(name)` and `timers()` read them.

In `on_timer`, `ctx.event_time()` is the instant the timer was set for, `timer.at`, however late it
fired, which is what `timer.repeat` keeps a timer's phase by. `ctx.now()` is the clock, the
quantum's instant, so a handler that judges how much time has really passed reads that, as a chess
clock's timer decides by `now()` whether a player's time has run out.

`on_timer` runs in a later quantum once the instant has passed, at least once: if its quantum
[crashes](#what-a-crash-loses), or the store fails under it, before a commit finishes the firing, it
runs again, further off each time. The commit that finishes a firing removes the timer unless the
batch set or cancelled that name. `timer.repeat(ctx, period)` re-arms a timer a whole number of
periods after this firing's instant, never in the past, and returns how many firings it skipped,
so an actor back from an outage fires once instead of replaying; or `Misuse::ZeroPeriod` for a
period of zero, setting nothing, which a constant period may `expect`.

Timers due together arrive in one batch, up to `EVENTS_PER_COMMIT`, and a crash or a store failure
anywhere in the batch runs again every firing no commit had finished, each alone, so that one whose
handler always crashes does not keep the others from running. The exception is a firing whose
timer a part way commit of the batch set or cancelled: the timer stands as that commit left it, and
fires when it next comes due, or never.

## Work in parts

`on_timer` returns `Next::Done` when it has finished with the firing, or `Next::Again` to do more
of it. `Next::Again` keeps the game, commits everything so far, and calls `on_timer` again with the
same `timer`, in a new quantum at the clock's next instant with a fresh budget. Use it for work too
long for one quantum, or too much to send from one. The commit does not finish the firing, so a
crash in a later part hands it over again, and the handler carries on from what the last commit
kept: keep the progress in the game, or in rows, and read it from there. Until the handler returns
`Next::Done`, every other event of the actor waits, commands included, so keep each part short.

What an early part sends is delivered at that part's commit, and a crash in a later part does not
take it back. So a handler must not do in an early part what it cannot do again, such as dealing
cards or drawing randomness and sending the result, before the progress that says it was done is
kept in that part's commit: a part handed over again runs from what the commit kept, and would deal
again.

The SDK holds back what the handler does to its own timer (`set_timer`, `cancel_timer`,
`timer.repeat`) until it returns `Next::Done`, since a part way commit that kept it would settle the
firing, and a crash in a later part would then not hand it over again. The handler reads the timer
as it left it all the same, and may change it in any part: each part way commit keeps the held
change in the store, so a part handed over again after a crash finds
the timer as an earlier part left it. A handler that keeps a schedule may call `timer.repeat` in its
first part alone.

Only `on_timer` can work in parts, because a firing is the only event handed over again after a
crash. A command with long work to do queues the work in the game and sets a timer for now,
`ctx.set_timer(name, ctx.now())`, and that timer's handler does the work, a part at a time, as the
example at `Actor::on_timer` in the API docs shows.

A part way commit finishes the events of the batch ahead of the firing, and the firing is finished
only by the commit after its handler returns `Next::Done`. So a crash behind it in the same batch,
before that commit, hands it over again too, and its last part runs again, from what the last part
way commit kept.

## Randomness

`jamfox::random(&mut bytes)` fills `bytes` from the runtime's random source, which the operating
system's feeds on every call, and from which `jamfox::unique_key()` draws too. The `getrandom` crate, and `rand` through it, reaches the same
source. Nothing replays a draw: a quantum that crashes and runs again draws afresh, which is
harmless when the crash took back everything the draw led to, but not after a part way commit has
sent it ([Work in parts](#work-in-parts)).

## The store

`ctx.store()` reads and `ctx.store_mut()` writes the actor's key/value store: rows under a
collection's name and a key, kept in order, which `list` walks. Collections beginning `jamfox:` belong to the
runtime (`jamfox:timers` lists the timers), and collections beginning `sdk:` to the SDK
(`sdk:state` holds a Snapshot actor's state): a game may read them, and `set`, `delete` and `delete_prefix` on
one return `Misuse::ReservedCollection`, writing nothing.

A row is small: a value of at most 4 KiB of MessagePack, under a collection's name and a key of at
most 256 bytes each. `set` returns `Result<(), jamfox::Misuse>`, and stores nothing past either,
nor a value whose own `Serialize` fails; the limits are the runtime's, and the SDK keeps no copy of
them. State that grows, such as a list of players or of moves, is kept as rows of its own, one a
player or one an item.

`get` returns `Result<Option<T>, Misuse>`, and a walk with `list` yields `Result<(key, T), Misuse>`
for each row: `Misuse::ValueDoesNotFit` is a value that does not read as the type asked for,
usually one an earlier version of the game wrote, which reading it as an `rmpv::Value` migrates. In
`start` and `resume`, `?` fails the start with it; a walk goes on past such a row, and collecting
it into a `Result` stops at the first.

## Asking the platform

`ctx.ask_profile(&player)` asks the platform for a player's profile. The reply arrives later in
`on_profile`: `Ok(Profile { handle })`, `ProfileError::NotFound` or `Unavailable(reason)`. A reply is
lost if the server restarts or the actor moves first, or if `on_profile` crashes when it is handed
the reply alone, so a game that needs it asks again.

## What a crash loses

A crash is whatever ends a quantum before it commits, save the store's failure (below): a panic, a
trap, a quantum that uses up its [fuel](#limits) or sends more than one quantum may hold, a call the runtime
refuses, such as a sleep, or a fault jamfox does not classify.

A crash loses only a command, connect, disconnect or profile reply that crashes alone. When a crash
leaves several events of a batch unfinished, the next instance is handed the commands, connects,
disconnects and profile replies among them again, each in a quantum of its own, and one of those is
dropped when it crashes as the only unfinished event of its batch, the first time or when it is
tried again alone. A dropped command's player is told the game failed on it; a dropped connect,
disconnect or profile reply is gone, though a player whose `on_connect` was dropped stays connected
and the next start lists them. A timer's firing is never dropped: the batch's unfinished firings
come back further off, each alone as the other events are, so that one whose handler always crashes
does not keep the others from running. One whose timer a part way commit of the batch set or
cancelled stands instead as that commit left it. `EVENTS_PER_COMMIT = 1` spares the
other events of a batch from running twice, at the cost of a commit per event.

A store that fails under a quantum, in a read, a write or the commit, loses nothing at first: the
batch's events are kept and handed to a new instance again, each alone. An event the store fails
five times is dropped as one that crashes alone is, and the batch's timer firings come back further
off each time, never dropped, for as long as the store fails.

## What actor state should not hold

- `HashMap` or `HashSet`: their order changes between instances, so a Snapshot actor is rewritten,
  unchanged, after every restore. Use `BTreeMap` and `BTreeSet`.
- Interior mutability, as described under [Commands and refusals](#commands-and-refusals).

## Limits

The numbers a game designs around:

- **Fuel**: each quantum may spend 1,000,000,000 units, roughly one per WebAssembly instruction,
  which is a few tens of milliseconds of work on today's servers. Every call into the runtime that
  moves bytes costs 1,000 more and 8 per byte. A quantum that runs out crashes. Each quantum starts with the whole budget
  again.
- **Messages**: a kind of at most `jamfox::KIND_LIMIT`, 256 bytes, and a payload of at most
  `jamfox::PAYLOAD_LIMIT`, 64 KiB, to a player or to an actor; a refusal's reason of at most
  4 KiB.
- **Store rows**: a value of at most 4 KiB, under a collection's name and a key of at most 256
  bytes each.
- **Actors**: a world holds at most 100, or a cap Jamfox has set for its game
  ([Ending an actor](#ending-an-actor)); one that ended counts until it is deleted.
- **Leaving**: a player whose connection ends leaves, `on_disconnect`, five seconds later if it
  has not come back.

## Sizing an actor

What an actor costs is mostly what it commits, so its shape matters more than its speed.

**What a commit costs.** Every quantum that changed anything commits.
- The actor waits until the commit is durable on more than one server. Events that arrive
  meanwhile join the next batch, so under heavy input an actor commits at most a few hundred times
  a second, however fast its players send.
- A commit writes at least one 4 KiB page to the actor's log.
- A row that changes writes its pages again. A value of up to about 1 KiB costs one page, and one
  up to the 4 KiB limit costs three.

So a commit costs roughly the rows it changed, and a busy actor commits often.

**Where state goes.**
- **Small state that seldom grows:** a Snapshot. Examples are a lobby's settings, a counter, or
  the seats of a small table.
- **Anything that grows or is big:** rows.
  - Give each item a row: a player, a move, a stretch of the map.
  - Write only the rows a handler changed.
  - Keep a copy in the actor's fields if the game wants one. A Manual actor's `start` rebuilds it
    from the rows on every instance.

  Two ways to keep the rows:
  - **Write each row in the handler that changed it.** A chess game keeps a row per move, and a
    move writes its own row and the few small rows it changed.
  - **Compare against a copy of what the rows hold, and write what differs.** A strategy game keeps
    its map in rows of 64 tiles, and its tick compares the match with what it last saved. This suits a tick that changes much of a big
    state, where tracking each change by hand is easy to get wrong.

  The first is simpler, and the one to start with.
- **A world that is big:** many actors. Make a region, a table or a guild an actor type with a
  key, and have them send each other messages.

  A world is one game's actors together, and they may be spread over many servers. One actor
  holding everything is one thread and one log.

**A game that ticks.**
- A timer drives the tick. `timer.repeat(ctx, period)` keeps its phase.
- Commands queue orders in small rows of their own, and the tick applies them. That way a command
  writes a few bytes and the tick writes what it changed.
- A tick with more work than one quantum's fuel returns `Next::Again` between parts
  ([Work in parts](#work-in-parts)).
- A command with long work queues it and sets a timer for now.

**A timer's handler must not be able to fail for ever.** A firing is never dropped: one whose
handler always crashes is tried again, alone and further off each time, for as long as the timer
stands. That includes an `expect` on a `Misuse`, an index out of range and a division by zero, and
it stalls the tick for good. The rule is the one for sends: in a timer's handler, `expect` only what
is bounded by construction, such as a row whose size the game caps, handle what can grow, and test
the tick with the largest state the game allows. A game whose rows are each bounded by construction, a move, a
clock or a run of 64 tiles, may `expect` on its store writes: a refused write is then a bug in the
game rather than a state it can reach.

**Don't save a tick's state only every N ticks.** It is tempting to keep what changes every tick in
memory and write it every N ticks to save writes. But every eviction, deploy, move and failover
then loses up to N ticks, which players see as the game jumping back. `resume` cannot tell them,
because it cannot send. The runtime moves actors whenever it chooses, so that loss is not rare.

**Test with evictions.** In an actor test, `actor.evict()` between steps makes the next event start
a new instance from what was saved. A row the game forgot to write then shows up as a test failure,
not as lost state in production. A thorough test evicts after every step and checks that the
players are told exactly what they would have been told without evictions.

## Output and panics

`println!` and `eprintln!` work as usual, and each line belongs to the quantum that printed it. A
panic is a crash: its message and location reach stderr, the quantum rolls back, and the next
instance starts from the last commit. Lines the SDK writes itself begin `jamfox: `, and include
advice to rebuild the game when the runtime sends something this build doesn't understand.

## Testing a game

Everything that reaches the runtime panics on any target but `wasm32-wasip1`, and `Ctx` and friends
have no public constructor, so a game's native tests test its own functions, such as its rules.
Under `jamfox test`, tests run in the sandbox, still without events. There, `jamfox::test` does what only a test may:
`advance(duration)` moves the test's clock, which otherwise reads one instant, as an actor's does
within a quantum; `assets("campaign")` mounts that actor type's assets at the test's `/`; and
`store()` is a `Store` of the test's own, for code that takes one; `encoded_size(&value)` is how
many bytes a value takes as the store writes it, to test a Snapshot state or a row against the
4 KiB limit; and `World` plays the game's
actors as the servers do, on the test's clock, a test acting as its players and as the platform:

```rust
#[test]
fn a_command_out_of_turn_is_refused_and_the_clock_runs_out() {
    let world = jamfox::test::World::new();
    let game = world.actor("game", "main");
    let (alice, bob) = (game.connect("alice"), game.connect("bob"));
    alice.send(&Command::Play { card: 3 }).unwrap();
    let replies = alice.send(&Command::Play { card: 4 }).unwrap();
    assert_eq!(replies.refusal::<String>(), Some("it is not your turn".to_owned()));
    jamfox::test::advance(std::time::Duration::from_secs(600)); // bob's turn times out
    assert!(bob.received().iter().any(|message| message.kind() == "TimedOut"));
}
```

What an actor sends with `ctx.send` reaches `received()`, each message's payload read with
`read::<T>()`; `send` answers with the actor's answer: `Ok` with its refusal, if any, read with
`refusal::<T>()`, or `Err(Undelivered::NotRun(sentence))` for a command the actor did not run, and
another `Undelivered` for one that never reached it.
The test is the platform: an actor's requests wait in `jamfox::test::requests()` for
`jamfox::test::reply(..)`, with a `Reply` such as `Reply::found(&serde_json::json!({ "handle": "ada" }))`,
which takes the profile as any value that serializes as its JSON. A crash fails the test
where it happened, unless the test wraps the call in `jamfox::test::allow_crashes(|| ..)`. A game's `Command` needs
`Serialize` beside `Deserialize` to be sent this way, and a test sends to another actor type with
that type's `Command`, so a `Command` that other actors' tests send lives in the crate that declares
the actor types. `jamfox build` refuses an actor that calls anything in `jamfox::test`.

## Recipes

Patterns that games have needed, written as one way to do each with the SDK as it is. None is the
only way, and none is something the SDK does for a game.

**A view for each player, for hidden information.** `send_all` sends everyone the same message, so
a game in which players see different things, such as their own hand of cards, sends each player
their own view instead. Each send is a message of its own, encoded once a player:

```rust
fn send_views(game: &Game, ctx: &mut Ctx) {
    for player in ctx.players() {
        // Only what this player may see: their own hand, and how many cards the others hold.
        let view = game.view_for(&player);
        if let Err(misuse) = ctx.send(&player, view) {
            eprintln!("{misuse}");
        }
    }
}
```

**A lobby that does not seat everyone who opens it.** Anyone holding a world's link who opens a
stub to an actor is in `ctx.players()`, so a game that should not seat every one of them seats only
those who ask, with a command of its own, and lets one of them, the first to join say, start the
game:

```rust
#[derive(Deserialize)]
enum Command { Join, Start }

fn on_command(state: Pending<'_, Lobby>, player: PlayerId, command: Command) -> Result<(), Refusal> {
    match command {
        Command::Join if state.started => Err(state.refuse("the game has started")),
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
```

A player who is connected but not seated is a spectator: what they are sent, and whether the game
sends them anything, is the game's to choose.

**Ending an actor nobody uses.** An actor lasts until it ends ([*Ending an actor*](#ending-an-actor)),
so one made for a match or a room can end itself once it has been empty for a while, with a timer
that its last player leaving sets and its next arrival cancels:

```rust
const IDLE: Duration = Duration::from_secs(30 * 60);

fn on_disconnect(&mut self, ctx: &mut Ctx, _: PlayerId) {
    if ctx.players().is_empty() {
        ctx.set_timer("idle", ctx.now() + IDLE);
    }
}

fn on_connect(&mut self, ctx: &mut Ctx, player: PlayerId) {
    ctx.cancel_timer("idle");
    self.send_view(ctx, &player);
}

fn on_timer(&mut self, ctx: &mut Ctx, timer: Timer) -> Next {
    if timer.name == "idle" && ctx.players().is_empty() {
        // Tell whatever keeps this actor, a lobby say, before ending: nothing else will.
        ctx.end();
    }
    Next::Done
}
```

Its store goes with it, so the next stub to its key makes a fresh actor.

**One kind for every view, with `#[serde(tag)]`.** A message's kind is its variant's name, so a page
handles each variant of an enum it is sent under a kind of its own. An enum written with
`#[serde(tag = "…")]` is sent instead as one kind, the enum's name, with the variant in the tag's
field, so a page handles it in one place and a variant added later reaches the same handler:

```rust
#[derive(Serialize)]
#[serde(tag = "view")]
enum View {
    Lobby { seats: Vec<String> },   // kind "View", payload {"view": "Lobby", "seats": [..]}
    Board { cells: Vec<u8> },       // kind "View", payload {"view": "Board", "cells": [..]}
}
```

A unit or a struct variant is sent so; a newtype variant, `Seat(Seat)`, is sent as its content's
struct with the tag added, so its kind is `Seat`, the inner struct's name. This is for messages a
game sends: a `Command` or a `Message` the SDK reads must be a plain enum, and one with
`#[serde(tag)]` fails the start.

**Before a deploy.** A world plays the version it started with for good, so a deploy reaches only
worlds started after it, which begin with nothing stored ([*Worlds*](#worlds)). The SDK does not
rely on that, and a game need not either. Habits that keep what a game has saved, sent and served
readable by a later version of its code:

- Never rename a variant or a field that a saved state, a row, a command or a page reads: a kind is
  a variant's name, and a struct is a map keyed by its fields' names. Keep the old name on the wire
  with `#[serde(rename = "…")]`, and give a field added to a saved type `#[serde(default)]`.
- Pin the SDK by a release's tag or a commit ([above](#installing-it)), and move the pin on purpose,
  with the game's tests run against the new one.
- Test the largest a Snapshot state or a row can get against the store's 4 KiB with
  `jamfox::test::encoded_size`, and the largest view against `jamfox::PAYLOAD_LIMIT`.

## Licence

Licensed under either of the [Apache License, Version 2.0](LICENSE-APACHE) or the
[MIT licence](LICENSE-MIT), at your option.
