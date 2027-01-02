//! The test game's ticker, `ticker.main`: a timer that repeats, made so by a command and again by
//! every instance's `resume`, as a game that keeps a tick does, and a record of its firings, which a
//! player can ask for.

use std::time::{Duration, SystemTime};

use jamfox::{Actor, Ctx, Error, Main, Next, Pending, PlayerId, Refusal, Setup, Snapshot, Timer};
use serde::{Deserialize, Serialize};

const TICK: &str = "tick";

/// How many firings the ticker records, so that its state stays far below the store's 4 KiB.
const RECORDED: usize = 16;

jamfox::actor_types! { Ticker = "ticker": jamfox::Nothing, key Main; }

/// What a player tells the ticker.
#[derive(Serialize, Deserialize)]
enum Command {
    /// Makes the tick repeat every `period`.
    Every { period: Duration },
    /// Cancels the tick.
    Cancel,
    /// Crashes the `nth` firing, counting from 1, when it is handled at the instant it was set
    /// for. A firing a crash hands over again is handled later than that, so it crashes once.
    CrashOnTime { nth: u32 },
    /// Sends the player a `Report`.
    Report,
}

/// The firings so far.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Report {
    /// How many have run.
    count: u32,
    /// The first of them, at most `RECORDED`, each as the instant it was set for and the instant
    /// it was handled at, in nanoseconds after the first `Every`.
    fired: Vec<(u64, u64)>,
}

#[derive(Default, Serialize, Deserialize)]
struct TickerGame {
    /// The instant of the first `Every`, in nanoseconds since the Unix epoch.
    origin: u64,
    /// The tick's period, while it repeats.
    every: Option<Duration>,
    crash: Option<u32>,
    count: u32,
    fired: Vec<(u64, u64)>,
}

fn ns(at: SystemTime) -> u64 {
    let since = at.duration_since(SystemTime::UNIX_EPOCH);
    u64::try_from(since.expect("the test's clock is after 1970").as_nanos())
        .expect("the test's clock is before 2554")
}

impl Actor for TickerGame {
    type Command = Command;
    type Type = Ticker;
    type Persistence = Snapshot;

    fn start(_setup: &mut Setup, _key: Main) -> Result<Self, Error> {
        Ok(TickerGame::default())
    }

    // On every instance, as a game that keeps a tick may: while the tick stands with this period,
    // the call does nothing, so it neither adds a second tick nor moves the first.
    fn resume(&mut self, setup: &mut Setup) -> Result<(), Error> {
        if let Some(period) = self.every {
            setup.set_repeating_timer(TICK, period)?;
        }
        Ok(())
    }

    fn on_command(
        state: Pending<'_, Self>,
        player: PlayerId,
        command: Command,
    ) -> Result<(), Refusal> {
        let (ticker, ctx) = state.accept();
        match command {
            Command::Every { period } => {
                if ticker.every.is_none() && ticker.count == 0 {
                    ticker.origin = ns(ctx.now());
                }
                ticker.every = Some(period);
                ctx.set_repeating_timer(TICK, period)
                    .expect("a test's period is not zero");
            }
            Command::Cancel => {
                ticker.every = None;
                ctx.cancel_timer(TICK);
            }
            Command::CrashOnTime { nth } => ticker.crash = Some(nth),
            Command::Report => {
                let report = Report {
                    count: ticker.count,
                    fired: ticker.fired.clone(),
                };
                ctx.send(&player, report).expect("a report is small");
            }
        }
        Ok(())
    }

    fn on_timer(&mut self, ctx: &mut Ctx, timer: Timer) -> Next {
        let (at, now) = (ns(timer.at), ns(ctx.now()));
        if self.crash == Some(self.count + 1) && now == at {
            panic!(
                "the ticker crashes firing {} on time, as it was told to",
                self.count + 1
            );
        }
        self.count += 1;
        if self.fired.len() < RECORDED {
            self.fired.push((at - self.origin, now - self.origin));
        }
        // Nothing sets the tick again here: the SDK does, once this returns.
        Next::Done
    }
}

fn main() {
    jamfox::run::<TickerGame>()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use jamfox::test::{Connection, World, advance, allow_crashes};

    use super::{Command, Report};

    const MS: u64 = 1_000_000;
    const SECOND: u64 = 1_000 * MS;
    /// The crash test's period, 100 us, in nanoseconds.
    const PERIOD: u64 = 100_000;

    fn report(player: &Connection) -> Report {
        player
            .send(&Command::Report)
            .expect("the ticker ran the command");
        let mut received = player.received();
        assert_eq!(received.len(), 1, "one report");
        received.remove(0).read()
    }

    /// The instants the recorded firings were set for.
    fn set_for(report: &Report) -> Vec<u64> {
        report.fired.iter().map(|&(at, _)| at).collect()
    }

    fn every(player: &Connection, ms: u64) {
        every_period(player, Duration::from_millis(ms));
    }

    fn every_period(player: &Connection, period: Duration) {
        player
            .send(&Command::Every { period })
            .expect("the ticker ran the command");
    }

    #[test]
    fn a_repeating_timer_fires_every_period_as_the_clock_advances() {
        let world = World::new();
        let alice = world
            .player("alice")
            .connect(&world.actor("ticker", "main"));
        every(&alice, 1_000);

        advance(Duration::from_millis(3_500));

        let report = report(&alice);
        assert_eq!(report.count, 3);
        // Each handled at the instant it was set for, since nothing held the ticker up.
        assert_eq!(
            report.fired,
            [
                (SECOND, SECOND),
                (2 * SECOND, 2 * SECOND),
                (3 * SECOND, 3 * SECOND)
            ]
        );
    }

    /// An eviction between firings loses none, and the next instance's `resume`, which asks for
    /// the same tick again, neither doubles it nor moves it.
    #[test]
    fn a_repeating_timer_keeps_its_rhythm_across_evictions() {
        let world = World::new();
        let ticker = world.actor("ticker", "main");
        let alice = world.player("alice").connect(&ticker);
        every(&alice, 1_000);

        for _ in 0..4 {
            advance(Duration::from_millis(700));
            ticker.evict();
        }

        assert_eq!(set_for(&report(&alice)), [SECOND, 2 * SECOND]);
        ticker.evict();
        advance(Duration::from_millis(1_200));
        assert_eq!(
            set_for(&report(&alice)),
            [SECOND, 2 * SECOND, 3 * SECOND, 4 * SECOND]
        );
    }

    /// Asking for the tick again while it stands, by command or by `resume`, does nothing: there is
    /// still one firing a period, on the rhythm the first call set.
    #[test]
    fn asking_again_while_it_stands_neither_doubles_nor_moves_it() {
        let world = World::new();
        let alice = world
            .player("alice")
            .connect(&world.actor("ticker", "main"));
        every(&alice, 1_000);
        every(&alice, 1_000);
        advance(Duration::from_millis(400));
        every(&alice, 1_000);

        advance(Duration::from_millis(2_700));

        let report = report(&alice);
        assert_eq!(report.count, 3);
        assert_eq!(set_for(&report), [SECOND, 2 * SECOND, 3 * SECOND]);
    }

    /// A new period starts a new rhythm, a period from when it was asked for.
    #[test]
    fn a_new_period_sets_the_tick_a_new_period_from_now() {
        let world = World::new();
        let alice = world
            .player("alice")
            .connect(&world.actor("ticker", "main"));
        every(&alice, 1_000);
        advance(Duration::from_millis(1_500));
        every(&alice, 300);

        advance(Duration::from_millis(1_000));

        let report = report(&alice);
        assert_eq!(
            set_for(&report),
            [SECOND, 1_800 * MS, 2_100 * MS, 2_400 * MS]
        );
    }

    /// A cancel stops the tick for good: no firing follows it, and no later instance's `resume`
    /// brings it back.
    #[test]
    fn a_cancel_stops_it_for_good() {
        let world = World::new();
        let ticker = world.actor("ticker", "main");
        let alice = world.player("alice").connect(&ticker);
        every(&alice, 1_000);
        advance(Duration::from_millis(1_500));

        alice
            .send(&Command::Cancel)
            .expect("the ticker ran the command");
        advance(Duration::from_secs(5));
        ticker.evict();
        advance(Duration::from_secs(5));

        assert_eq!(report(&alice).count, 1);
    }

    /// A firing whose handler crashes is handed over again later, and the tick goes on: the firing
    /// that comes back runs once, however many periods late, and the next is due at the first
    /// instant of the rhythm after it, so the ticker never runs a firing for each period it missed.
    #[test]
    fn a_crash_loses_no_firing_and_the_periods_missed_are_skipped() {
        let world = World::new();
        let alice = world
            .player("alice")
            .connect(&world.actor("ticker", "main"));
        alice
            .send(&Command::CrashOnTime { nth: 2 })
            .expect("the ticker ran the command");
        every_period(&alice, Duration::from_micros(100));

        let ((), crashes) = allow_crashes(|| advance(Duration::from_millis(5)));

        assert_eq!(crashes.len(), 1, "{crashes:?}");
        let report = report(&alice);
        let (late_at, late_handled) = report.fired[1];
        assert_eq!(
            late_at,
            2 * PERIOD,
            "the second firing is the one set for 200 us"
        );
        assert!(
            late_handled > 4 * PERIOD,
            "the crash's retry came {late_handled} ns in, which misses too few periods to show"
        );
        // The firings after it are on the rhythm, from the first instant of it after the late one.
        let next = (late_handled / PERIOD + 1) * PERIOD;
        let expected: Vec<u64> = (0..14).map(|n| next + n * PERIOD).collect();
        assert_eq!(set_for(&report)[2..], expected);
        // None of the periods it missed ran: the count is the firings of the rhythm it was on.
        let on_time_after = (5 * MS - next) / PERIOD + 1;
        assert_eq!(u64::from(report.count), 2 + on_time_after);
    }
}
