---
title: Timers
description: Setting, moving, cancelling and reading named timers; on_timer, Timer and its fields; repeating a timer with Timer::repeat; what a handler reads of its own timer; Next::Done and Next::Again for long work in parts; and long work started by a command.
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
`cancel_timer` takes it down, and says whether one stood. Both are on `Setup` too, so `start` and
`resume` can set timers.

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
`timer.repeat` sets the timer named `timer.name` again by `timer.at`. `Timer` is
`#[non_exhaustive]`, so a pattern on it needs `..`.

While the handler runs, its own timer still stands, at `timer.at`: `ctx.timer(&timer.name)` reads
it. Once the handler returns `Next::Done`, the commit takes the timer
down, unless the handler set it again, with `ctx.set_timer` or `timer.repeat`, or cancelled it.

**So "set it if it is missing" never re-arms a timer from its own handler.** A guard such as
`if ctx.timer(name).is_none() { ctx.set_timer(name, …) }` sees the firing timer, sets nothing, and
the commit then takes the timer down: the timer fires once and never again, with no error. A
helper that makes sure a timer stands, called from `start`, `resume` and the other handlers
([Ctx and Setup](/ctx/#a-helper-that-takes-either)), must not be how `on_timer` re-arms its own
timer. There, call `timer.repeat` or `ctx.set_timer` unconditionally.

`on_timer` does not run for a firing whose name its batch has already set or cancelled, since the
timer was moved before the firing was handled.

A firing runs at least once, and runs again if its quantum crashes, until a commit finishes it. So
a timer's handler must not panic on anything that can grow with the game, such as a row or a
message whose size depends on the players: a handler that always crashes stalls its timer for good
([Time: A firing that fails](https://docs.jamfox.com/concepts/time/#a-firing-that-fails)). Handle a
`Misuse` from a send or a store write there rather than `expect` it.

## Repeating

```rust ignore
pub fn repeat<P>(&self, ctx: &mut Ctx<P>, period: Duration) -> Result<u64, Misuse>;
```

Sets the timer again at `timer.at + k * period`, for the smallest `k` that lands strictly after
`ctx.now()`. So a repeating timer keeps its phase however late a firing was, and an actor back from
an outage fires once rather than catching up. It returns how many firings it skipped, `k - 1`. A
zero `period` returns `Misuse::ZeroPeriod` and leaves the timer as it was; a game whose period is a
constant may `expect` it.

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

    // Once in the actor's life, since the state is a Snapshot; the timer then repeats itself.
    fn start(setup: &mut Setup, _: Main) -> Result<Self, Error> {
        setup.set_timer(TICK, setup.now() + PERIOD);
        Ok(Ticker::default())
    }

    fn on_command(_: Pending<'_, Self>, _: PlayerId, command: Command) -> Result<(), Refusal> {
        match command {}
    }

    fn on_timer(&mut self, ctx: &mut Ctx, timer: Timer) -> Next {
        if timer.name != TICK {
            return Next::Done;
        }
        let skipped = timer.repeat(ctx, PERIOD).expect("PERIOD is not zero");
        self.ticks += 1 + skipped;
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
- What the handler does to its own timer, with `set_timer`, `cancel_timer` or `timer.repeat`, is
  held back until it returns `Next::Done`. It reads the timer as it left it all the same, and may
  change it in any part: each part's commit keeps the held change, in the store's `sdk:held`. A
  handler that keeps a schedule calls `timer.repeat` in its first part alone.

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
