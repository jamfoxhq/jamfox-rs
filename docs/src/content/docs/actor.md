---
title: The Actor trait
description: The trait an actor type implements, item by item - Command, Type, Persistence, EVENTS_PER_COMMIT, start, resume and every handler - with when each runs and what each does by default, and jamfox::run, which calls them.
---

An actor type is one Rust type that implements `jamfox::Actor`, in a binary crate whose `main`
calls `jamfox::run`. This page lists everything the trait has.

## The whole trait

Here is an actor that writes every item of the trait out, each with a short body. Only `Command`,
`Type`, `Persistence`, `start` and `on_command` are required; the rest have defaults (below).

```rust no_run
use jamfox::{
    Actor, Ctx, Error, Main, Next, Pending, PlayerId, Profile, ProfileError, Refusal, Setup,
    Snapshot, Stub, Timer, Unhandled,
};
use serde::{Deserialize, Serialize};

jamfox::actor_types! { Room = "room": ToRoom, key Main; }

/// What a page may send.
#[derive(Deserialize)]
enum Command {
    Say { text: String },
}

/// What other actors may send.
#[derive(Serialize, Deserialize)]
enum ToRoom {
    Announce { text: String },
}

#[derive(Serialize)]
struct Said {
    text: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Chat {
    lines: u32,
}

impl Actor for Chat {
    type Command = Command;
    type Type = Room;
    type Persistence = Snapshot;
    const EVENTS_PER_COMMIT: u32 = u32::MAX;

    fn start(_setup: &mut Setup, _key: Main) -> Result<Self, Error> {
        Ok(Chat::default())
    }

    fn resume(&mut self, _setup: &mut Setup) -> Result<(), Error> {
        Ok(())
    }

    fn on_command(
        state: Pending<'_, Self>,
        _player: PlayerId,
        command: Command,
    ) -> Result<(), Refusal> {
        let Command::Say { text } = command;
        if text.is_empty() {
            return Err(state.refuse("say something"));
        }
        let (chat, ctx) = state.accept();
        chat.lines += 1;
        if let Err(misuse) = ctx.send_all(Said { text }) {
            eprintln!("not said: {misuse}");
        }
        Ok(())
    }

    fn on_message(state: Pending<'_, Self>, _from: Stub, message: ToRoom) -> Result<(), Refusal> {
        let ToRoom::Announce { text } = message;
        let (_chat, ctx) = state.accept();
        if let Err(misuse) = ctx.send_all(Said { text }) {
            eprintln!("not announced: {misuse}");
        }
        Ok(())
    }

    fn on_unhandled(&mut self, _ctx: &mut Ctx, to: Stub, kind: &str, _meta: &[u8], why: Unhandled) {
        eprintln!("a {kind} sent to {to} did not run: {why}");
    }

    fn on_connect(&mut self, ctx: &mut Ctx, player: PlayerId) {
        ctx.ask_profile(&player);
    }

    fn on_disconnect(&mut self, _ctx: &mut Ctx, _player: PlayerId) {}

    fn on_timer(&mut self, _ctx: &mut Ctx, _timer: Timer) -> Next {
        Next::Done
    }

    fn on_profile(
        &mut self,
        ctx: &mut Ctx,
        _player: PlayerId,
        profile: Result<Profile, ProfileError>,
    ) {
        if let Ok(profile) = profile {
            let text = format!("{} is here", profile.handle);
            ctx.send_all(Said { text }).expect("a handle is at most 40 bytes");
        }
    }
}

fn main() {
    jamfox::run::<Chat>()
}
```

## Associated types and the constant

| Item                | Required | What it is                                                                                         |
| ------------------- | -------- | -------------------------------------------------------------------------------------------------- |
| `Command`           | yes      | What pages may send: an enum deriving `Deserialize` ([Commands and refusals](/commands/)).         |
| `Type`              | yes      | The actor type as [`actor_types!`](/actor-types/) declares it: its name, its keys and its messages. |
| `Persistence`       | yes      | `Snapshot` or `Manual`: what the SDK keeps of the state across instances ([State](/state/)).        |
| `EVENTS_PER_COMMIT` | no       | How many events one quantum takes at most. Default `u32::MAX`.                                     |

`Command`, and the `Message` of `Type`, must be plain enums in serde's default representation.
The SDK checks both at every start: one with `#[serde(tag = "…")]`, `untagged` or `content` fails
the start with advice, and so does a `Message` with a variant named `Refused`.

`EVENTS_PER_COMMIT` must be at least 1; 0 fails the build. The default takes everything queued that
fits into one quantum. When a quantum crashes, the other events of its batch are run again, each
alone ([State: What a crash loses](https://docs.jamfox.com/concepts/state/#what-a-crash-loses)). Set
it to `1` to give each event a quantum of its own from the start, so that no event is ever run a
second time because another crashed, at the cost of a commit for every event.

## start

```rust ignore
fn start(setup: &mut Setup, key: <Self::Type as ActorType>::Key) -> Result<Self, Error>;
```

Makes a new state when the SDK has none to restore:

- for a `Snapshot` actor, once in the actor's life, since every later instance restores the saved
  state instead;
- for a `Manual` actor, on every instance, since the SDK saves nothing of its state: `start` reads
  what it needs from the store.

`key` is the actor's key, read back as its type's key type, such as `u32` for `table.7`. It is the
one thing an actor is made with. Anything else, such as who opened a table, comes in a message from
whatever made it. An actor that needs its key later keeps it in its state.

The first `start` of an actor finds nobody connected: `setup.players()` is empty, because every
connect is still queued behind it.

An `Err` fails the start: the SDK writes `jamfox: start failed: <the error>` to stderr, and nothing
the start did is kept. Jamfox tries again later
([Actors and worlds: How an actor ends](https://docs.jamfox.com/concepts/actors-and-worlds/#how-an-actor-ends)).
An `Err` that is a [`Decline`](/ending/#declining-a-key) ends the actor at once instead.

`Setup` can read the clock, the players, the store and the timers, write rows and set timers, but
cannot send or ask the platform ([Ctx and Setup](/ctx/)).

## resume

```rust ignore
fn resume(&mut self, setup: &mut Setup) -> Result<(), Error> { Ok(()) }
```

Runs on every new instance, once the state exists: after `start`, or once the SDK has restored a
`Snapshot` actor's state. Use it to rebuild what is not saved, such as `#[serde(skip)]` fields or
data read from the actor type's assets, and to set a timer a new version needs, guarded by
`if setup.timer(name).is_none()`. An `Err` fails the start, as one from `start` does; a `Decline`
returned from `resume` is not a decline, only a failure.

## on_command

```rust ignore
fn on_command(state: Pending<'_, Self>, player: PlayerId, command: Self::Command)
    -> Result<(), Refusal>;
```

A command from `player`, decoded. `player` is who sent it, as the connection says. Accept it with
`state.accept()`, or refuse it with `Err(state.refuse(reason))` ([Commands and refusals](/commands/)).

## on_message

```rust ignore
fn on_message(state: Pending<'_, Self>, from: Stub, message: <Self::Type as ActorType>::Message)
    -> Result<(), Refusal> { Err(state.refuse("this actor takes no messages")) }
```

A message from another actor of the world, taken or refused as a command is. By default every
message is refused ([Messages between actors](/messages/#receiving)).

## on_unhandled

```rust ignore
fn on_unhandled(&mut self, ctx: &mut Ctx, to: Stub, kind: &str, meta: &[u8], why: Unhandled) {
    eprintln!("jamfox: a {kind} sent to {to} did not run: {why}");
}
```

A message this actor sent did not run: refused, or never deliverable. It runs once for each such
message. By default it writes that line to stderr ([Messages between actors](/messages/#when-a-message-does-not-run)).

## on_connect and on_disconnect

```rust ignore
fn on_connect(&mut self, ctx: &mut Ctx, player: PlayerId) {}
fn on_disconnect(&mut self, ctx: &mut Ctx, player: PlayerId) {}
```

`on_connect` runs when a player arrives, and again when their page comes back having missed
messages. `ctx.players()` already includes them, so send them everything their page shows.
`on_disconnect` runs when they leave, and `ctx.players()` no longer includes them. When each runs is
the platform's to say ([Players and pages: Connecting](https://docs.jamfox.com/concepts/players-and-pages/#connecting)).
By default both do nothing.

## on_timer

```rust ignore
fn on_timer(&mut self, ctx: &mut Ctx, timer: Timer) -> Next { Next::Done }
```

A timer came due. Return `Next::Done` once the firing is handled, or `Next::Again` to commit what
is done so far and be called again with the same firing ([Timers](/timers/)). By default it does
nothing.

## on_profile

```rust ignore
fn on_profile(&mut self, ctx: &mut Ctx, player: PlayerId, profile: Result<Profile, ProfileError>) {}
```

The platform's answer to `ctx.ask_profile(&player)` ([Asking the platform](/platform/)). By default
it does nothing.

## jamfox::run

```rust ignore
pub fn run<A: Actor>() -> !;
```

`main` calls it with the actor type, and does nothing else. On each new instance it:

1. checks that `Command` and the `Message` can be read, failing the start with advice if not;
2. checks that Jamfox started the actor as the type `actor_types!` names, failing the start with
   advice if the name differs from the one in `jamfox.toml`;
3. reads the actor's key as its type's key type, and ends the actor at once if the key is not one
   the type writes ([Ending an actor](/ending/#keys-the-type-does-not-write));
4. restores a `Snapshot` actor's saved state, or calls `start` when there is none, and for a
   `Manual` actor always calls `start`;
5. calls `resume`;
6. hands every event to its handler, one at a time, for as long as the instance lives.

Everything that reaches the runtime, `run` included, panics on any target but `wasm32-wasip1`,
saying so. So a plain `cargo test` can test a game's own functions, such as its rules, and nothing
that calls the SDK's handlers; `jamfox test` runs the rest ([Testing](/testing/)).

## Error

```rust ignore
pub type Error = Box<dyn std::error::Error>;
```

What `start` and `resume` return. `?` converts any error into it, and so do `.into()` on a `String`
or a `&str`, as `Err("no such map".into())`.
