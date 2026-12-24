//! Timers: names that stand at instants, kept by the runtime with the actor's state.

use std::time::{Duration, SystemTime};

use crate::frame::{ns, time};
use crate::{Ctx, Misuse};

/// A timer firing: its name, and the instant it was set for. A later SDK may say more of a firing,
/// so a pattern on it needs `..`.
///
/// Its fields are there to be read, not assigned: [`repeat`](Timer::repeat) sets the timer named
/// `name` again, keeping its phase by `at`, so a handler that changed either would repeat another
/// timer, or the same one at another phase. A timer made with
/// [`Ctx::set_repeating_timer`](crate::Ctx::set_repeating_timer) is set again by the firing as the
/// runtime handed it over, whatever the handler does to these.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Timer {
    /// The name the game set it under.
    pub name: String,
    /// The instant it was set for, which is also the firing's
    /// [`event_time`](crate::Ctx::event_time). It fires at or after this instant, later when the
    /// actor was busy or a retry moved it, but this stays what the game set.
    pub at: SystemTime,
}

/// What [`Actor::on_timer`](crate::Actor::on_timer) returns: whether it has finished with the
/// firing, or has more to do in another part. A later SDK may give a handler more to say, so a
/// `match` needs an arm for the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[must_use = "on_timer returns it: Next::Done, or Next::Again to run again after a commit"]
pub enum Next {
    /// The firing is handled. The quantum goes on with the rest of its batch.
    Done,
    /// Commit what the handler has done so far, the state included, and call it again with the
    /// same firing, on a fresh budget. A crash from then on hands the firing over again, so the
    /// handler finds its progress where the last commit left it, in the state or in the store.
    Again,
}

impl Timer {
    /// Sets this timer again, once, at `at + k * period` for the smallest `k` that lands strictly
    /// after [`ctx.now()`](crate::Ctx::now), so a timer kept this way keeps its phase however late
    /// a firing was, and skips the firings it missed rather than running them all at once. Returns
    /// how many it skipped, `k - 1`; or [`Misuse::ZeroPeriod`] for a zero `period`, which would set
    /// the timer for now for ever, leaving the timer as it was. A game whose period is a constant
    /// may `expect` it.
    ///
    /// A timer that fires every period is better made with
    /// [`Ctx::set_repeating_timer`](crate::Ctx::set_repeating_timer), which sets it again after
    /// every firing by this same rule, with nothing for the handler to do or forget. This is for a
    /// period that changes from one firing to the next.
    #[must_use = "a zero period sets nothing, and a firing whose timer is left alone takes it down"]
    pub fn repeat<P>(&self, ctx: &mut Ctx<P>, period: Duration) -> Result<u64, Misuse> {
        if period.is_zero() {
            return Err(Misuse::ZeroPeriod {
                timer: self.name.clone(),
            });
        }
        let (next, missed) = next_after(ns(self.at), ns(ctx.now()), period.as_nanos());
        ctx.set_timer(&self.name, time(next));
        Ok(missed)
    }
}

/// The first `at + k * period` strictly after `now`, for `k` of at least 1, and how many firings
/// that skips, `k - 1`, all in nanoseconds. The arithmetic is in `u128`, so that no step
/// overflows, and an instant past what a `u64` can count is held at its end. `period` is not zero,
/// which [`Timer::repeat`] refuses before it gets here.
pub(crate) fn next_after(at: u64, now: u64, period: u128) -> (u64, u64) {
    let behind = u128::from(now.saturating_sub(at));
    // At least one step; and when a whole period or more has passed since `at`, enough to land
    // strictly after now, which is one more than the periods that fit in `behind`.
    let steps = if behind >= period {
        behind / period + 1
    } else {
        1
    };
    let next = u64::try_from(u128::from(at) + steps * period).unwrap_or(u64::MAX);
    let missed = u64::try_from(steps - 1).unwrap_or(u64::MAX);
    (next, missed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: u128 = 1_000_000_000;

    fn s(seconds: u64) -> u64 {
        seconds * 1_000_000_000
    }

    #[test]
    fn a_firing_on_time_repeats_a_period_later() {
        assert_eq!(next_after(s(10), s(10), 10 * SECOND), (s(20), 0));
    }

    #[test]
    fn a_late_firing_keeps_its_phase() {
        assert_eq!(next_after(s(10), s(13), 10 * SECOND), (s(20), 0));
    }

    #[test]
    fn a_firing_exactly_one_period_late_jumps_two_so_the_next_is_after_now() {
        assert_eq!(next_after(s(10), s(20), 10 * SECOND), (s(30), 1));
    }

    #[test]
    fn a_firing_an_hour_behind_skips_the_backlog() {
        // Set for 10 s, fired at 3,600 s: the 359 firings between are skipped.
        assert_eq!(next_after(s(10), s(3_600), 10 * SECOND), (s(3_610), 359));
    }

    #[test]
    fn a_firing_set_for_the_future_repeats_a_period_after_it() {
        assert_eq!(next_after(s(50), s(10), 10 * SECOND), (s(60), 0));
    }

    #[test]
    fn an_instant_past_what_a_u64_counts_is_held_at_its_end() {
        assert_eq!(next_after(u64::MAX - 5, u64::MAX - 5, 10), (u64::MAX, 0));
        assert_eq!(next_after(0, u64::MAX, 1), (u64::MAX, u64::MAX));
        assert_eq!(
            next_after(0, u64::MAX, u128::from(u64::MAX) * SECOND),
            (u64::MAX, 0)
        );
    }

    #[test]
    fn a_zero_period_is_misuse_and_sets_nothing() {
        let mut ctx: Ctx = Ctx::unattached();
        let timer = Timer {
            name: "tick".to_owned(),
            at: SystemTime::UNIX_EPOCH,
        };
        let misuse = timer.repeat(&mut ctx, Duration::ZERO).unwrap_err();
        assert_eq!(
            misuse,
            Misuse::ZeroPeriod {
                timer: "tick".to_owned()
            }
        );
        assert_eq!(
            misuse.to_string(),
            "timer tick was repeated with a period of zero, which would set it for now for ever; \
             give it a period of at least a nanosecond"
        );
        assert!(ctx.written().is_empty());
    }
}
