---
title: Ctx and Setup
description: Everything a handler can do through Ctx - the clock, the players, sending, timers, the store, asking the platform and ending - grouped, with what Setup, the Ctx that start and resume get, can and cannot do, and how to write a helper that takes either.
---

Every handler but `on_command` and `on_message` gets a `&mut Ctx`, which is how it acts. `start` and
`resume` get a `&mut Setup`, a `Ctx` that cannot send or ask. `on_command` and `on_message` get a
[`Pending`](/commands/#pending), which hands over the `Ctx` once the handler accepts. Only the SDK
makes any of them.

Everything a handler does through its `Ctx` lands at the quantum's commit, or not at all if the
quantum crashes ([State: Commits](https://docs.jamfox.com/concepts/state/#commits)).

## What each can do

| Method                                        | `Ctx` | `Setup` | Explained in                                   |
| --------------------------------------------- | ----- | ------- | ---------------------------------------------- |
| `now() -> SystemTime`                         | yes   | yes     | [The clock](/clock-and-randomness/#the-clock)  |
| `event_time() -> SystemTime`                  | yes   | yes     | [The clock](/clock-and-randomness/#the-clock)  |
| `players() -> Vec<PlayerId>`                  | yes   | yes     | [Players](/players/#who-is-here)               |
| `send(&player, message)`                      | yes   | no      | [Players](/players/#sending-to-players)        |
| `send_all(message)`                           | yes   | no      | [Players](/players/#sending-to-players)        |
| `send_to(&stub, message)`                     | yes   | no      | [Messages](/messages/#sending)                 |
| `send_to_with(&stub, message, meta)`          | yes   | no      | [Messages](/messages/#sending)                 |
| `ask_profile(&player)`                        | yes   | no      | [Asking the platform](/platform/)              |
| `set_timer(name, at)`                         | yes   | yes     | [Timers](/timers/#setting-and-cancelling)      |
| `cancel_timer(name) -> bool`                  | yes   | yes     | [Timers](/timers/#setting-and-cancelling)      |
| `set_repeating_timer(name, period)`           | yes   | yes     | [Timers](/timers/#repeating)                   |
| `timer(name) -> Option<SystemTime>`           | yes   | yes     | [Timers](/timers/#reading-timers)              |
| `timers() -> Vec<(String, SystemTime)>`       | yes   | yes     | [Timers](/timers/#reading-timers)              |
| `store() -> &Store`                           | yes   | yes     | [The store](/state/#the-store)                 |
| `store_mut() -> &mut Store`                   | yes   | yes     | [The store](/state/#the-store)                 |
| `end()`                                       | yes   | yes     | [Ending an actor](/ending/)                    |

The four sends return `Result<(), Misuse>`, and `#[must_use]` warns when the result is dropped: a
message that cannot be sent is not sent, and the game decides what to do instead
([Errors](/errors/#misuse)).

## Why Setup cannot send

`start` and `resume` run whenever Jamfox makes an instance, which players must not notice. So
`Setup` has no `send`, `send_all`, `send_to`, `send_to_with` or `ask_profile`, and calling one is a
compile error. Send what a new state needs to say from a handler instead, such as `on_connect`.

## The types

```rust ignore
pub struct Ctx<P = Handling> { /* private */ }
pub type Setup = Ctx<Starting>;
pub enum Starting {}
pub enum Handling {}
```

`Starting` and `Handling` are only ever `Ctx`'s parameter. `Ctx` with no parameter is the handlers'
`Ctx<Handling>`.

## A helper that takes either

Write a helper generic over the parameter, `Ctx<P>`, to call it from `start`, `resume` and the
handlers alike. It can use everything both can. One that takes `&mut Ctx` can also send, and only a
handler can call it.

```rust no_run
use std::time::Duration;

use jamfox::{Actor, Ctx, Error, Main, Next, Pending, PlayerId, Refusal, Setup, Snapshot, Timer};
use serde::{Deserialize, Serialize};

const PERIOD: Duration = Duration::from_secs(10);

jamfox::actor_types! { Clock = "clock": jamfox::Nothing, key Main; }

#[derive(Deserialize)]
enum Command {
    Restart,
}

#[derive(Serialize)]
struct Tick;

/// Makes the tick repeat, which does nothing while it stands: from start, resume or a handler.
fn arm<P>(ctx: &mut Ctx<P>) {
    ctx.set_repeating_timer("tick", PERIOD)
        .expect("the name and PERIOD are constants the store takes");
}

#[derive(Serialize, Deserialize)]
struct Ticker;

impl Actor for Ticker {
    type Command = Command;
    type Type = Clock;
    type Persistence = Snapshot;

    fn start(_setup: &mut Setup, _key: Main) -> Result<Self, Error> {
        Ok(Ticker)
    }

    // On every instance, so that a version that adds the tick sets it in actors made before.
    fn resume(&mut self, setup: &mut Setup) -> Result<(), Error> {
        arm(setup);
        Ok(())
    }

    fn on_command(state: Pending<'_, Self>, _: PlayerId, command: Command) -> Result<(), Refusal> {
        let (_, ctx) = state.accept();
        match command {
            // A cancel first, so that the tick starts a new rhythm a period from now.
            Command::Restart => {
                ctx.cancel_timer("tick");
                arm(ctx);
            }
        }
        Ok(())
    }

    fn on_timer(&mut self, ctx: &mut Ctx, _timer: Timer) -> Next {
        // The SDK sets the tick again once this returns.
        ctx.send_all(Tick).expect("a unit struct is never too big");
        Next::Done
    }
}

fn main() {
    jamfox::run::<Ticker>()
}
```

A helper that sets a plain timer only if it is missing, `if ctx.timer("tick").is_none()`, is no
way to keep a tick: inside `on_timer`, the timer that fired still reads as standing until the
handler returns, so the guard sets nothing and the commit takes the timer down
([Timers](/timers/#a-firing)). `set_repeating_timer` has no such trap, and `arm` above may be called
from `on_timer` too.

## Pending

`on_command` and `on_message` get a `Pending` instead of `&mut self` and `&mut Ctx`. Until the
handler accepts, it can read the state and the `Ctx` and nothing else:

| Method                                              | What it does                                                         |
| --------------------------------------------------- | -------------------------------------------------------------------- |
| `*state`, `state.field`                             | reads the state, through `Deref`                                     |
| `state.ctx() -> &Ctx`                               | reads the clock, the players, the timers and the store               |
| `state.accept() -> (&mut A, &mut Ctx)`              | takes the command or message; it can no longer be refused            |
| `state.refuse(reason) -> Refusal`                   | refuses it, with a reason; borrows the `Pending`                     |
| `state.check(Result<T, E>) -> Result<T, Refusal>`   | hands back an `Ok`'s value, and refuses with an `Err`'s reason       |

`refuse` and `check` borrow the `Pending` and `accept` consumes it; an `Err` returned after `accept`
crashes ([Commands and refusals](/commands/#refusing-after-accepting)).

[Commands and refusals](/commands/#pending) says how to use them.
