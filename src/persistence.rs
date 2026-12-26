//! What the SDK keeps of an actor's state across instances: the whole state, for a [`Snapshot`]
//! actor, or nothing of its own, for a [`Manual`] actor, which writes its own rows.

use std::any::type_name;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::run::fail_start;
use crate::store::{from_bytes, to_bytes};
use crate::sys::{self, Refused};

/// Where a Snapshot actor's state is kept: a collection of the SDK's own, under the empty key.
const STATE: &str = "sdk:state";
const STATE_KEY: &str = "";

/// What the SDK keeps of an actor's state across instances: [`Snapshot`] or [`Manual`], which an
/// actor type names as its [`Actor::Persistence`](crate::Actor::Persistence).
///
/// It decides whether [`run`](fn@crate::run) saves the state, so whether
/// [`Actor::start`](crate::Actor::start) runs once in the actor's life or on every instance. `A` is
/// the actor type, since a Snapshot is a persistence only of a state that serializes.
///
/// The SDK's two are the only ones:
///
/// ```compile_fail,E0277
/// enum Mine {}
/// impl<A> jamfox::Persistence<A> for Mine {}
/// ```
pub trait Persistence<A>: Keep<A> {}

/// The SDK saves the whole state, and every later instance restores it, so the actor type's own
/// fields are its state and an eviction is invisible to it.
///
/// [`run`](fn@crate::run) saves the state as MessagePack in the store, in collection `sdk:state`
/// under the key `""`, at the end of every quantum that changed it, in the same commit as
/// everything else the quantum did. So [`Actor::start`](crate::Actor::start) runs once in the
/// actor's life, and every later instance restores the state instead. A saved state that no longer
/// reads back as the actor type fails the start, with advice: a field added since it was saved
/// needs `#[serde(default)]`.
///
/// A Snapshot is for small state: the state is saved as one row, and the store refuses a value over
/// 4 KiB of MessagePack. A save the store refuses is a crash, with advice, as one that would not
/// read back is (below), so the command, message or firing that grew the state past it is dropped
/// or tried again, and the state stays what it last was. A state over the limit straight out of
/// [`Actor::start`](crate::Actor::start) has nothing to fall back to, so it fails every start.
/// State that grows, such as a list of players or of moves, is kept as rows of its own by a
/// [`Manual`] actor.
///
/// A firing is never dropped, so one whose [`on_timer`](crate::Actor::on_timer) grows the state
/// past 4 KiB stalls: it is tried again, alone and further off each time, from the state the last
/// commit kept, and crashes again at every try for as long as the handler grows the state the same
/// way. Neither its work nor its timer's next firing ever commits, while the
/// actor's other events go on between the tries.
///
/// To tell whether a quantum changed the state, the SDK encodes the whole state at the end of
/// every quantum and compares it with the row it last saved, whether or not a handler touched the
/// state. That encoding costs fuel in proportion to the state's size, in every quantum, which is
/// another reason to keep a Snapshot small.
///
/// A save that would not read back is a crash, so that a command or other message that led to it
/// is dropped once it crashes alone, and a firing is tried again further off, rather than every
/// later start failing: a field skipped when saving, as `#[serde(skip_serializing_if)]` skips one,
/// needs `#[serde(default)]` to be read. Every float reads back as exactly the float that was
/// saved, NaN and the infinities included. A value that reads back as another value is changed by
/// every save, and the SDK cannot see it, since what it writes is the same: `Option<Option<T>>`
/// writes `Some(None)` as nil, the same as `None`, so it reads back as `None`, and a field skipped
/// when saving comes back as its default.
///
/// The actor type must serialize, and the build fails otherwise:
///
/// ```compile_fail,E0277
/// # use jamfox::{Actor, Error, Pending, PlayerId, Refusal, Setup, Snapshot};
/// # use serde::Deserialize;
/// # #[derive(Deserialize)]
/// # enum Command { Ping }
/// #[derive(Deserialize)]
/// struct Ping;
///
/// jamfox::actor_types! { PingType = "demo": jamfox::Nothing, key String; }
/// impl Actor for Ping {
///     type Command = Command;
///     type Type = PingType;
///     type Persistence = Snapshot;
///     fn start(_: &mut Setup, _: String) -> Result<Self, Error> { Ok(Ping) }
///     fn on_command(_: Pending<'_, Self>, _: PlayerId, _: Command) -> Result<(), Refusal> {
///         Ok(())
///     }
/// }
/// ```
///
/// Every commit of a Snapshot actor saves its state with it: the end of a quantum, and a part way
/// commit when [`Actor::on_timer`](crate::Actor::on_timer) returns
/// [`Next::Again`](crate::Next::Again).
pub enum Snapshot {}

/// The actor writes its own rows, and the SDK keeps nothing of its state.
///
/// What must outlive an instance, the actor keeps in the store itself, through
/// [`Ctx::store_mut`](crate::Ctx::store_mut): a row at a time, where a [`Snapshot`] is the whole
/// state at every commit, which is the answer for a state too big to save whole. The SDK has no
/// state to restore, so [`Actor::start`](crate::Actor::start) runs on every instance, and makes the
/// state from what the store holds; the actor type need not serialize. An actor that was a
/// Snapshot actor before finds the state its last Snapshot build saved still in `sdk:state` while
/// `start` and
/// [`Actor::resume`](crate::Actor::resume) run, to read and write out as rows of its own, and the
/// SDK deletes it in the same commit as the start: a start that fails leaves it.
///
/// ```no_run
/// use jamfox::{Actor, Error, Manual, Pending, PlayerId, Refusal, Setup};
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Deserialize)]
/// enum Command {
///     Plant { plot: u32 },
/// }
///
/// #[derive(Serialize)]
/// struct Planted {
///     plot: u32,
///     by: PlayerId,
/// }
///
/// /// The state is its rows, one to a plot, and the actor type itself holds nothing.
/// struct Farm;
///
/// jamfox::actor_types! { FarmType = "demo": jamfox::Nothing, key String; }
/// impl Actor for Farm {
///     type Command = Command;
///     type Type = FarmType;
///     type Persistence = Manual;
///
///     // On every instance, with nothing to make: the state is in the store.
///     fn start(_setup: &mut Setup, _: String) -> Result<Self, Error> {
///         Ok(Farm)
///     }
///
///     fn on_command(
///         state: Pending<'_, Self>,
///         player: PlayerId,
///         command: Command,
///     ) -> Result<(), Refusal> {
///         let Command::Plant { plot } = command;
///         let key = plot.to_string();
///         // Any row there, even one an earlier build wrote that reads as no player, holds it.
///         if state.ctx().store().get::<PlayerId>("plots", &key) != Ok(None) {
///             return Err(state.refuse("that plot is taken"));
///         }
///         let (_, ctx) = state.accept();
///         // One row written, however big the state: a plot's number and a player's id, each
///         // within the store's limits.
///         ctx.store_mut()
///             .set("plots", &key, &player)
///             .expect("a plot's row is within the store's limits");
///         ctx.send_all(Planted { plot, by: player })
///             .expect("a plot's number and a player's id are never too big");
///         Ok(())
///     }
/// }
///
/// fn main() {
///     jamfox::run::<Farm>()
/// }
/// ```
pub enum Manual {}

impl<A: Serialize + DeserializeOwned> Persistence<A> for Snapshot {}

impl<A> Persistence<A> for Manual {}

/// What a persistence does, which [`run`](fn@crate::run) calls on. It is public, as a bound of
/// [`Persistence`] must be, in a module nothing outside the SDK can reach, so that no actor type
/// can implement either: what the SDK keeps is the SDK's to do.
pub trait Keep<A> {
    /// What it holds of the state between commits.
    type Kept;

    /// On a new instance: the state it kept, read back, when it kept one, and what it holds of it.
    fn restore() -> (Self::Kept, Option<A>);

    /// On a new instance, once [`Actor::start`](crate::Actor::start), when it ran, and
    /// [`Actor::resume`](crate::Actor::resume) have, in the start quantum, before it commits.
    fn started() {}

    /// Keeps `state`, at the end of a quantum, before it commits.
    fn keep(kept: &mut Self::Kept, state: &A);
}

/// A Snapshot holds the row as it last read or wrote it, which is what the store holds: the actor
/// cannot write the row, since a `Store` refuses the `sdk:` collections, and a quantum that does
/// not commit evicts the instance, and this with it.
impl<A: Serialize + DeserializeOwned> Keep<A> for Snapshot {
    type Kept = Option<Vec<u8>>;

    fn restore() -> (Option<Vec<u8>>, Option<A>) {
        let Some(row) = sys::get(STATE, STATE_KEY) else {
            return (None, None);
        };
        let state = from_bytes(&row).unwrap_or_else(|e| {
            fail_start(format_args!(
                "the saved state no longer fits {}: {e}; give new fields #[serde(default)]",
                type_name::<A>()
            ))
        });
        (Some(row), Some(state))
    }

    /// Writes `state` if its encoding is not the row's, once it is shown to read back: a state
    /// saved that would not read back would fail every later start, where refusing the save
    /// crashes the quantum: a message that led to it is dropped once it crashes alone, and a
    /// firing is tried again further off. A state the store refuses as too big crashes the quantum
    /// the same way, since the save has no caller to hand an error to.
    fn keep(row: &mut Option<Vec<u8>>, state: &A) {
        let saved = save(state);
        if row.as_ref() == Some(&saved) {
            return;
        }
        if let Err(e) = from_bytes::<A>(&saved) {
            panic!(
                "jamfox: the state would not load back as {}: {e}; a field skipped when saving \
                 needs #[serde(default)]",
                type_name::<A>()
            );
        }
        match sys::set(STATE, STATE_KEY, &saved) {
            Ok(()) => {}
            // The SDK holds no copy of the store's limit, which is the runtime's, so the state's
            // size is what it can say.
            Err(Refused::Value) => panic!(
                "jamfox: the state is {} bytes of MessagePack, over the store's limit for a value, \
                 so it cannot be saved; a Snapshot is for small state: keep what grows as rows of \
                 its own through Ctx::store_mut, or make the actor Manual",
                saved.len()
            ),
            Err(Refused::Name) => panic!(
                "jamfox: the runtime refused {STATE}'s name as too long; the runtime and this SDK \
                 disagree about the ABI, so rebuild the game against this runtime"
            ),
            Err(Refused::Other(code)) => panic!(
                "jamfox: the runtime refused to save the state, with code {code}, for a reason \
                 this build of the SDK does not know; rebuilding the game against a newer SDK may \
                 say more"
            ),
        }
        *row = Some(saved);
    }
}

/// A Manual actor keeps nothing of the SDK's, and holds nothing between commits.
impl<A> Keep<A> for Manual {
    type Kept = ();

    fn restore() -> ((), Option<A>) {
        ((), None)
    }

    /// Deletes the row a Snapshot build of the actor type may have left. Only once `start` and
    /// `resume` have run, since they can read it to migrate the state to its own rows; and in the
    /// start quantum, so that a start that fails rolls the delete back with the rest of it.
    fn started() {
        sys::delete(STATE, STATE_KEY);
    }

    fn keep(_kept: &mut (), _state: &A) {}
}

/// The state, as the row a Snapshot saves.
fn save<A: Serialize>(state: &A) -> Vec<u8> {
    to_bytes(state).unwrap_or_else(|e| panic!("jamfox: the state could not be saved: {e}"))
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    /// A Snapshot actor's state is restored from the row it saved, so a float has to come back as
    /// the float that was saved: one that moved by a bit at every eviction would make the state
    /// depend on when the runtime evicted it. MessagePack writes a float's bits, so every
    /// float does, NaN and the infinities among them. 985.6906946328695, which serde_json's default
    /// parse reads back as its neighbour, and a position stepped along as a game would step it,
    /// stay from when the state was saved as JSON, which a float now never passes through.
    #[test]
    fn a_float_a_snapshot_saves_reads_back_as_the_same_float() {
        #[derive(Serialize, Deserialize)]
        struct Walker {
            x: f64,
            odd: [f64; 3],
            path: Vec<f64>,
        }

        let mut at = 0.0_f64;
        let path = (1..=1000)
            .map(|step| {
                at += 1.0 / f64::from(step);
                at
            })
            .collect();
        let state = Walker {
            x: 985.6906946328695,
            odd: [f64::NAN, f64::INFINITY, f64::NEG_INFINITY],
            path,
        };

        let saved = save(&state);
        let restored: Walker = from_bytes(&saved).expect("the saved state reads back");

        assert_eq!(restored.x.to_bits(), state.x.to_bits());
        assert_eq!(restored.odd.map(f64::to_bits), state.odd.map(f64::to_bits));
        let moved = restored
            .path
            .iter()
            .zip(&state.path)
            .filter(|(restored, saved)| restored.to_bits() != saved.to_bits())
            .count();
        assert_eq!(moved, 0, "{moved} of the path's floats came back as others");
    }

    /// Tests of the row a Snapshot keeps, which only `jamfox exec` can give a test.
    #[cfg(all(target_arch = "wasm32", target_os = "wasi"))]
    mod stored {
        use super::*;

        #[derive(Serialize, Deserialize, Debug, PartialEq)]
        #[serde(tag = "phase")]
        enum Board {
            Playing {
                #[serde(with = "crate::bytes")]
                cells: Vec<u8>,
            },
        }

        #[derive(Serialize)]
        #[serde(tag = "phase")]
        enum Unmarked {
            Playing { cells: Vec<u8> },
        }

        /// A state with a field marked `jamfox::bytes`, even in a tagged enum, reads back as
        /// itself, so the save's check passes and the row is bin. A row saved before the field
        /// was marked restores, and the first save after rewrites it as bin, once.
        #[test]
        fn a_state_with_marked_bytes_saves_and_an_unmarked_row_restores() {
            crate::test::store();
            let cells: Vec<u8> = (0..=255).collect();
            let old = to_bytes(&Unmarked::Playing {
                cells: cells.clone(),
            })
            .unwrap();
            sys::set(STATE, STATE_KEY, &old).unwrap();

            let (mut row, state) = <Snapshot as Keep<Board>>::restore();
            let state = state.expect("the unmarked row restores");
            assert_eq!(state, Board::Playing { cells });
            assert_eq!(row.as_deref(), Some(&old[..]));

            <Snapshot as Keep<Board>>::keep(&mut row, &state);
            let saved = sys::get(STATE, STATE_KEY).unwrap();
            assert_eq!(saved, save(&state));
            assert!(saved.len() < old.len(), "{} < {}", saved.len(), old.len());
            assert_eq!(from_bytes::<Board>(&saved).unwrap(), state);
        }
    }
}
