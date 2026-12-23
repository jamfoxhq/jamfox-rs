---
title: The clock and randomness
description: What ctx.now(), ctx.event_time() and SystemTime::now() read in each handler, why times in state are SystemTime, and random numbers with jamfox::random, getrandom and rand, which nothing replays.
---

## The clock

```rust ignore
pub fn now(&self) -> SystemTime;
pub fn event_time(&self) -> SystemTime;
```

`ctx.now()` is the quantum's instant, which is what `SystemTime::now()` reads too: fixed for the
whole quantum, and never earlier than the last quantum's. Computing does not move it
([Time: The clock an actor reads](https://docs.jamfox.com/concepts/time/#the-clock-an-actor-reads)).

`ctx.event_time()` is the instant stamped on the event being handled:

| Handler                          | `event_time()`                                                     |
| -------------------------------- | ------------------------------------------------------------------ |
| `on_command`, `on_message`       | when the runtime took the command or message                       |
| `on_connect`, `on_disconnect`    | when the runtime took the arrival or the leaving                   |
| `on_timer`                       | the instant the timer was set for, `timer.at`, however late it fired |
| `on_profile`                     | when the platform's answer was queued, which may be well before    |
| `start`, `resume`                | the instant the instance's clock starts at                          |

Keep times in state as `SystemTime`, which a `Snapshot` state saves and reads back. An `Instant`
starts again with each instance, so one kept in state means nothing after a restart.

A deadline is kept as a `SystemTime` and judged by `ctx.now()`, which `Pending::ctx()` reads
before a command is accepted ([Recipes](/recipes/#a-deadline-shown-on-a-page)).

In tests the clock starts at midnight UTC on 1 January 2000, and moves only when the test advances
it ([Testing](/testing/#the-clock)).

## Randomness

```rust ignore
pub fn random(bytes: &mut [u8]);
```

`jamfox::random` fills `bytes` with random bytes from the runtime's random source, which the
operating system feeds on every call. `jamfox::unique_key` draws from it, and so does the
`getrandom` crate, and `rand` through it. In a plain `cargo test`, natively, it draws from the
system's randomness instead.

Nothing replays a draw: a quantum that crashes and runs again draws afresh. That is harmless when
the crash took back everything the draw led to. What was drawn and must not be drawn again, a hand
already dealt say, is kept in the state or in rows, and a timer's handler working in parts keeps it
before it sends what it drew ([Timers: Work in parts](/timers/#work-in-parts)).

```rust
/// A shuffled deck of `n` cards, by Fisher and Yates.
fn shuffled(n: u8) -> Vec<u8> {
    let mut deck: Vec<u8> = (0..n).collect();
    for i in (1..deck.len()).rev() {
        let mut bytes = [0; 8];
        jamfox::random(&mut bytes);
        let j = (u64::from_le_bytes(bytes) % (i as u64 + 1)) as usize;
        deck.swap(i, j);
    }
    deck
}

fn main() {
    let deck = shuffled(52);
    assert_eq!(deck.len(), 52);
}
```

The remainder there is very slightly uneven. `jamfox::random` gives bytes; for numbers spread
evenly over a range, a crate such as `rand` reaches the same source through `getrandom`.

Tests draw real randomness too, as production does, so a test that depends on the order of a
`HashMap` can pass on one run and fail on the next
([Testing a game: The sandbox](https://docs.jamfox.com/guides/testing/#the-sandbox)).
