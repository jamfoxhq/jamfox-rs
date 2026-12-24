---
title: Timers
description: Setting, moving, cancelling and reading named timers; a timer that repeats, with set_repeating_timer, and repeating by hand with Timer::repeat; on_timer, Timer and its fields; what a handler reads of its own timer; Next::Done and Next::Again for long work in parts; and long work started by a command.
---

A timer is a name and an instant, kept with the actor's store, so it outlives every instance. Once
its instant has passed, the actor's `on_timer` runs in a later quantum. How late a timer can fire,
how a failing firing is retried and what happens across restarts is in
[Time](https://docs.jamfox.com/concepts/time/). This page is the SDK's API.

## Setting and cancelling

```rust ignore
pub fn set_timer(&mut self, name: &str, at: SystemTime);
pub fn cancel_timer(&mut self, name: &str) -> bool;
```

`set_timer` puts the timer `name` at `at`. Setting a name that already stands moves it, so code
that runs on every instance can make sure a timer stands without making two. An instant at or
before now fires at the clock's next instant, in a later batch, never in the quantum that set it.
`cancel_timer` takes it down, and says whether one stood, and a [repeating](#repeating) timer stops
repeating with it. Both are on `Setup` too, so `start` and `resume` can set timers.

```rust no_run
use std::time::Duration;

use jamfox::Ctx;

const ROUND: Duration = Duration::from_secs(60);

/// Starts a round's clock, or restarts it: a second call moves the timer rather than adding one.
fn start_round(ctx: &mut Ctx) {
    let at = ctx.now() + ROUND;
    ctx.set_timer("round", at);
}

/// Stops the round's clock, saying whether it was running.
fn stop_round(ctx: &mut Ctx) -> bool {
    ctx.cancel_timer("round")
}
```

## Repeating

```rust ignore
pub fn set_repeating_timer(&mut self, name: &str, period: Duration) -> Result<(), Misuse>;
```

`set_repeating_timer` makes the timer `name` fire every `period` until it is cancelled. The SDK sets
it again after each firing, so the handler does nothing to keep it going. It is on `Setup` too, and
calling it again while the timer stands with the same period does nothing, so the way to keep a tick
is to call it from `resume`, which runs on every instance: an actor made before a version added the
tick gets it, and nothing doubles or moves a tick that stands.

| Case                                                          | What happens                                                                                                  |
| ------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------- |
| The first call                                                | the timer is set `period` from now                                                                            |
| A firing, once its handler returns `Next::Done`               | the SDK sets the timer at `timer.at + k * period`, for the smallest `k` that lands strictly after `ctx.now()` |
| A firing late by many periods, the actor evicted or busy      | it fires once, and the next firing is the next on its rhythm after now: the periods it missed never run      |
| Called again, the same period, the timer standing             | nothing changes, the rhythm included                                                                          |
| Called with another period, or over a timer that does not repeat | the timer is set `period` from now, and repeats by the new period                                          |
| `set_timer` on it                                             | its next firing moves there, and it repeats from there                                                        |
| `cancel_timer` on it                                          | it stops for good                                                                                             |
| Its handler sets or cancels it                                | the handler's change stands, and the SDK adds nothing                                                         |
| Its handler crashes                                           | the firing is handed over again, as any timer's is; the next firing is set in the commit that finishes it     |
| The actor ends itself in its handler                          | it is not set again                                                                                           |

The next firing is counted from the instant the last one was set for, not from when it ran, so a
tick keeps its rhythm however late each firing runs. It is set in the commit that finishes the
firing, so no crash or eviction can fall between the firing and the next. That the timer repeats,
and its period, is kept in the store with the actor, in the SDK's collection `sdk:repeating`, so a
new instance after an eviction, a restart or a deploy keeps it repeating. Neither a `Snapshot`
nor a `Manual` actor keeps anything of its own for it.

A zero `period` returns `Misuse::ZeroPeriod`, and a name past the store's 256 bytes for a key
`Misuse::NameTooLong`; either leaves the timer as it was. A game whose name and period are
constants may `expect` it in a handler, and `?` passes it on in `resume`. A timer fires at most
once a quantum, so a period shorter than the time between the actor's quanta fires once each.

```rust no_run
use std::time::Duration;

use jamfox::{Actor, Ctx, Error, Main, Next, Pending, PlayerId, Refusal, Setup, Snapshot, Timer};
use serde::{Deserialize, Serialize};

const TICK: &str = "tick";
const PERIOD: Duration = Duration::from_secs(10);

jamfox::actor_types! { World = "world": jamfox::Nothing, key Main; }

#[derive(Deserialize)]
enum Command {}

#[derive(Serialize)]
struct Tick {
    count: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct Ticker {
    ticks: u64,
}

impl Actor for Ticker {
    type Command = Command;
    type Type = World;
    type Persistence = Snapshot;

    fn start(_: &mut Setup, _: Main) -> Result<Self, Error> {
        Ok(Ticker::default())
    }

    // On every instance: it sets the tick the first time, and does nothing while the tick stands.
    fn resume(&mut self, setup: &mut Setup) -> Result<(), Error> {
        setup.set_repeating_timer(TICK, PERIOD)?;
        Ok(())
    }

    fn on_command(_: Pending<'_, Self>, _: PlayerId, command: Command) -> Result<(), Refusal> {
        match command {}
    }

    fn on_timer(&mut self, ctx: &mut Ctx, timer: Timer) -> Next {
        if timer.name != TICK {
            return Next::Done;
        }
        // Nothing here sets the tick again: the SDK does, once this returns.
        self.ticks += 1;
        if let Err(misuse) = ctx.send_all(Tick { count: self.ticks }) {
            eprintln!("the tick was not sent: {misuse}");
        }
        Next::Done
    }
}

fn main() {
    jamfox::run::<Ticker>()
}
```

### The tick that stops

A tick kept by hand, with `set_timer` in `start` and again in `on_timer`, stops for good the first
time a firing is handled without setting it again, and nothing says so:

```rust ignore
fn start(setup: &mut Setup, _: Main) -> Result<Self, Error> {
    if setup.timer(TICK).is_none() {
        setup.set_timer(TICK, setup.now() + PERIOD);
    }
    Ok(Ticker::default())
}

fn on_timer(&mut self, ctx: &mut Ctx, timer: Timer) -> Next {
    if self.paused {
        return Next::Done; // the commit takes the tick down, and nothing sets it again
    }
    ctx.set_timer(TICK, ctx.now() + PERIOD);
    // ...
    Next::Done
}
```

A `Snapshot` actor's `start` runs once in its life, and a new instance, after an eviction or a
restart, runs `resume`, not `start`, so the guard there never runs again. A guard such as
`if ctx.timer(TICK).is_none()` in `on_timer` does not help either: the firing's own timer still
stands while its handler runs ([A firing](#a-firing)). Use `set_repeating_timer`, from `resume`.

### Repeating by hand

```rust ignore
pub fn repeat<P>(&self, ctx: &mut Ctx<P>, period: Duration) -> Result<u64, Misuse>;
```

`timer.repeat` sets the timer that fired again once, by the rhythm `set_repeating_timer` keeps: at
`timer.at + k * period`, for the smallest `k` that lands strictly after `ctx.now()`. It returns how
many firings it skipped, `k - 1`, or `Misuse::ZeroPeriod` for a zero `period`, leaving the timer as
it was. It is for a schedule whose period changes from one firing to the next, such as a tick that
quickens as a round goes on. A handler that calls it with the same period on every firing does by
hand what `set_repeating_timer` does, and the tick stops on the first path that does not call it.
On a repeating timer it moves the next firing, as `set_timer` does, and the timer repeats by its
own period after that one.

## Reading timers

```rust ignore
pub fn timer(&self, name: &str) -> Option<SystemTime>;
pub fn timers(&self) -> Vec<(String, SystemTime)>;
```

`timer` is the instant `name` stands at, and `timers` every timer that stands, sorted by name. Both
count what this batch has set and cancelled already, and both give the instant the timer was set
for, never one a retry moved it to. `resume` uses `timer` to set what a new version needs once:

```rust no_run
use std::time::Duration;

use jamfox::{Error, Setup};

fn resume(setup: &mut Setup) -> Result<(), Error> {
    if setup.timer("daily").is_none() {
        let at = setup.now() + Duration::from_secs(24 * 60 * 60);
        setup.set_timer("daily", at);
    }
    Ok(())
}
```

## A firing

```rust ignore
fn on_timer(&mut self, ctx: &mut Ctx, timer: Timer) -> Next;

#[non_exhaustive]
pub struct Timer {
    pub name: String,
    pub at: SystemTime,
}
```

`timer.name` is the name it was set under, and `timer.at` the instant it was set for, however late
it fired. `ctx.event_time()` is `timer.at` too, and `ctx.now()` is the clock, so a handler judges
how much time has really passed by `ctx.now()`. Read the fields; do not change them, since
a repeating timer, and `timer.repeat`, set the timer named `timer.name` again by `timer.at`. `Timer` is
`#[non_exhaustive]`, so a pattern on it needs `..`.

While the handler runs, its own timer still stands, at `timer.at`: `ctx.timer(&timer.name)` reads
it. Once the handler returns `Next::Done`, the commit takes the timer down, unless it
[repeats](#repeating), or the handler set it again, with `ctx.set_timer` or `timer.repeat`, or
cancelled it.

**So "set it if it is missing" never re-arms a timer from its own handler.** A guard such as
`if ctx.timer(name).is_none() { ctx.set_timer(name, …) }` sees the firing timer, sets nothing, and
the commit then takes the timer down: the timer fires once and never again, with no error.
`set_repeating_timer` has no such trap: called from its own handler with the same period, it finds
the timer standing and does nothing, and the SDK sets the timer again as for any other firing.

`on_timer` does not run for a firing whose name its batch has already set or cancelled, since the
timer was moved before the firing was handled.

A firing runs at least once, and runs again if its quantum crashes, until a commit finishes it. So
a timer's handler must not panic on anything that can grow with the game, such as a row or a
message whose size depends on the players: a handler that always crashes stalls its timer for good
([Time: A firing that fails](https://docs.jamfox.com/concepts/time/#a-firing-that-fails)). Handle a
`Misuse` from a send or a store write there rather than `expect` it.

## Work in parts

```rust ignore
#[non_exhaustive]
pub enum Next {
    Done,
    Again,
}
```

`on_timer` returns `Next::Done` when it has finished with the firing. It returns `Next::Again` to
commit everything so far, the state included, and be called again with the same `timer`, in a new
quantum at the clock's next instant, with a fresh fuel budget: for work too long for one quantum,
or too much to send from one ([Time: Long work in parts](https://docs.jamfox.com/concepts/time/#long-work-in-parts)).

- Keep the progress in the state or in rows, and read it from there: a crash in a later part hands
  the firing over again, from what the last commit kept.
- What a part sends is delivered at that part's commit, and a later crash does not take it back.
  Never do in a part what cannot be done twice, such as dealing cards and sending them, before the
  progress that says it was done is in that part's commit.
- Until the handler returns `Next::Done`, every other event of the actor waits, commands included,
  so keep each part short.
- What the handler does to its own timer, with `set_timer`, `cancel_timer`,
  `set_repeating_timer` or `timer.repeat`, is held back until it returns `Next::Done`. It reads the
  timer as it left it all the same, and may change it in any part: each part's commit keeps the
  held change, in the store's `sdk:held`. A handler that keeps a schedule by hand calls
  `timer.repeat` in its first part alone.
- A repeating timer is set again once the last part returns `Next::Done`, at the first instant of
  its rhythm after the clock as that part found it. So a firing whose parts outlast a period
  skips the firings they ran over, rather than running them all as soon as it is done.

Only a timer's handler can work in parts, since a firing is the only event handed over again after
a crash. A command with long work queues it in the state and sets a timer for now, and the timer's
handler does it:

```rust no_run
use std::collections::VecDeque;

use jamfox::{Actor, Ctx, Error, Main, Next, Pending, PlayerId, Refusal, Setup, Snapshot, Timer};
use serde::{Deserialize, Serialize};

const PLANTING: &str = "planting";

jamfox::actor_types! { Farm = "farm": jamfox::Nothing, key Main; }

#[derive(Deserialize)]
enum Command {
    Plant { fields: u32 },
}

#[derive(Serialize)]
struct Planted {
    field: u32,
}

#[derive(Default, Serialize, Deserialize)]
struct Fields {
    to_plant: VecDeque<u32>,
}

impl Actor for Fields {
    type Command = Command;
    type Type = Farm;
    type Persistence = Snapshot;

    fn start(_: &mut Setup, _: Main) -> Result<Self, Error> {
        Ok(Fields::default())
    }

    fn on_command(state: Pending<'_, Self>, _: PlayerId, command: Command) -> Result<(), Refusal> {
        let Command::Plant { fields } = command;
        let state = state.check(jamfox::within("Plant.fields", fields, 1..=500))?;
        let (farm, ctx) = state.accept();
        farm.to_plant.extend(0..fields);
        let now = ctx.now();
        ctx.set_timer(PLANTING, now);
        Ok(())
    }

    fn on_timer(&mut self, ctx: &mut Ctx, timer: Timer) -> Next {
        if timer.name != PLANTING {
            return Next::Done;
        }
        // A hundred fields a part. What is left is in the state, so a part handed over again
        // after a crash starts where the last commit left off.
        for _ in 0..100 {
            let Some(field) = self.to_plant.pop_front() else {
                return Next::Done;
            };
            if let Err(misuse) = ctx.send_all(Planted { field }) {
                eprintln!("{misuse}");
            }
        }
        if self.to_plant.is_empty() { Next::Done } else { Next::Again }
    }
}

fn main() {
    jamfox::run::<Fields>()
}
```

`Next` is `#[non_exhaustive]`, so code that matches on one needs an arm for the rest.

## In tests

A test's clock stands still until the test moves it with `jamfox::test::advance`, and every timer
that comes due on the way fires, in order, at its own instant. A timer set for now fires at the
next instant, one nanosecond later, and each part after a `Next::Again` a nanosecond after the
last. A timer that falls due exactly where an advance ends fires within that advance, but a message
it sends another actor arrives only with the next ([Testing](/testing/#letting-messages-arrive),
[A timer firing](/testing/#a-timer-firing)).

A repeating timer fires at each instant of its rhythm on the way, since a test world runs each
firing at its own instant: `advance(Duration::from_millis(3_500))` fires a one-second tick three
times. A test that evicts the actor between firings, with `actor.evict()`, checks that the tick
survives a new instance; one that crashes a firing inside `allow_crashes` sees the firing handed
over later, and the periods it missed skipped.
