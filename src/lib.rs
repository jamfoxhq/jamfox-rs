//! The Jamfox SDK: a game's actor, written in Rust.
//!
//! An actor is the part of a game that runs on the server. It hears players connect and leave,
//! takes their commands, sends them messages and keeps its state. Here it is one type, its actor
//! type, that implements [`Actor`], in a binary crate whose `main` hands that type to
//! [`run`](fn@run), built for `wasm32-wasip1`:
//!
//! ```no_run
//! use jamfox::{
//!     Actor, Ctx, Error, Next, Pending, Player, PlayerId, Refusal, Setup, Snapshot, Timer, within,
//! };
//! use serde::{Deserialize, Serialize};
//! use std::time::Duration;
//!
//! const TICK: &str = "tick";
//! const PERIOD: Duration = Duration::from_secs(10);
//!
//! #[derive(Deserialize)]
//! enum Command {
//!     Increment { by: i64 },
//! }
//!
//! #[derive(Serialize)]
//! struct Welcome {
//!     value: i64,
//!     /// The handle of everyone here, the newcomer among them.
//!     handles: Vec<String>,
//!     greeting: String,
//! }
//!
//! #[derive(Serialize)]
//! struct CounterChanged {
//!     value: i64,
//!     by: PlayerId,
//! }
//!
//! #[derive(Serialize)]
//! struct PlayerLeft {
//!     player: PlayerId,
//! }
//!
//! #[derive(Serialize)]
//! struct Tick {
//!     count: u64,
//! }
//!
//! #[derive(Default, Serialize, Deserialize)]
//! #[serde(default)]
//! struct Hello {
//!     value: i64,
//!     ticks: u64,
//!     #[serde(skip)]
//!     greeting: String,
//! }
//!
//! jamfox::actor_types! { HelloType = "hello": jamfox::Nothing, key String; }
//! impl Actor for Hello {
//!     type Command = Command;
//!     type Type = HelloType;
//!     // The SDK saves the whole state whenever it changes, and every later instance restores it.
//!     type Persistence = Snapshot;
//!
//!     // Once in the actor's life: every later instance restores the saved state instead.
//!     fn start(_setup: &mut Setup, _: String) -> Result<Self, Error> {
//!         Ok(Hello::default())
//!     }
//!
//!     // On every instance, since a deploy may change the asset. The tick repeats until it is
//!     // cancelled, and asking for it again while it stands does nothing.
//!     fn resume(&mut self, setup: &mut Setup) -> Result<(), Error> {
//!         setup.set_repeating_timer(TICK, PERIOD)?;
//!         let text = std::fs::read_to_string("/greeting.txt")
//!             .map_err(|e| format!("open /greeting.txt: {e}"))?;
//!         self.greeting = text.trim().to_owned();
//!         Ok(())
//!     }
//!
//!     fn on_command(
//!         state: Pending<'_, Self>,
//!         player: PlayerId,
//!         command: Command,
//!     ) -> Result<(), Refusal> {
//!         let Command::Increment { by } = command;
//!         // A refusal here leaves the state as it was.
//!         state.check(within("Increment.by", by, 1..=10))?;
//!         let (hello, ctx) = state.accept();
//!         hello.value += by;
//!         // A number and an id, which a message always has room for.
//!         ctx.send_all(CounterChanged {
//!             value: hello.value,
//!             by: player,
//!         })
//!         .expect("a counter's change is never too big");
//!         Ok(())
//!     }
//!
//!     fn on_connect(&mut self, ctx: &mut Ctx, player: &Player) {
//!         let welcome = Welcome {
//!             value: self.value,
//!             handles: ctx.players().into_iter().map(|p| p.profile.handle).collect(),
//!             greeting: self.greeting.clone(),
//!         };
//!         // The handles and the greeting can grow past what a message may carry, and the
//!         // player then misses the welcome rather than the actor crashing: the error says why.
//!         if let Err(misuse) = ctx.send(&player.id, welcome) {
//!             eprintln!("the welcome was not sent: {misuse}");
//!         }
//!     }
//!
//!     fn on_disconnect(&mut self, ctx: &mut Ctx, player: PlayerId) {
//!         // The leaver is already out of ctx.players(), so this does not reach them.
//!         ctx.send_all(PlayerLeft { player })
//!             .expect("a player's id is never too big");
//!     }
//!
//!     fn on_timer(&mut self, ctx: &mut Ctx, timer: Timer) -> Next {
//!         if timer.name != TICK {
//!             return Next::Done;
//!         }
//!         // The SDK sets the tick again once this returns.
//!         self.ticks += 1;
//!         ctx.send_all(Tick { count: self.ticks })
//!             .expect("a count is never too big");
//!         Next::Done
//!     }
//! }
//!
//! fn main() {
//!     jamfox::run::<Hello>()
//! }
//! ```
//!
//! A game's manifest names the SDK by git URL and a tag, and its code writes `jamfox::`:
//!
//! ```toml
//! [dependencies]
//! jamfox = { git = "https://github.com/jamfoxhq/jamfox-rs", tag = "v0.5.0" }
//! serde = { version = "1", features = ["derive"] }
//! ```
//!
//! # Events, quanta and commits
//!
//! The runtime hands an actor events in batches: a player connecting or leaving, a command, another
//! actor's message, a timer coming due. The SDK calls the handler for each, in order. A batch is
//! one quantum, and a quantum commits as a whole when its last handler returns: the store's writes,
//! the timers set and cancelled, the messages, and what came of each command it handled. A crash
//! commits none of it. A crash is a panic, a trap, a
//! quantum that uses up its fuel or sends more than one quantum may hold, a call the runtime
//! refuses, such as a sleep, or a fault jamfox does not classify.
//!
//! A crash does not lose its batch. When it leaves several events of the batch unfinished, the
//! commands, connects and disconnects among them are handed to the next instance again,
//! each in a quantum of its own, so that one which crashes again does so alone; and one that
//! crashes as the only event of its batch left unfinished is dropped, the first time or when it is
//! tried again alone. A dropped command's player is told so in the reply their page was waiting
//! for, and a dropped connect or disconnect is simply gone. A
//! timer's firing is never dropped: its timer stands until a commit finishes it, so the firings the
//! batch had not finished come back further off, each alone as the other events are, so that one
//! whose handler always crashes does not keep the others from running. The exception is one
//! whose timer a part way commit of the batch set or cancelled, which stands as that commit left
//! it (below). [`Actor::EVENTS_PER_COMMIT`] bounds a batch, and `1` gives each event
//! a quantum of its own from the start, which spares the other events of a batch from being run
//! again after a crash, at the cost of a commit for every event.
//!
//! A store that fails under a quantum, in a read, a write or the commit, commits none of it either
//! but loses nothing at first. The runtime takes the failure as none of the batch's doing and keeps
//! its commands, connects and disconnects, even one that is the only unfinished event of
//! its batch. About a second later it starts a new instance, and once that start passes, the
//! instance is handed them again, each alone, as after a crash, and one the store fails again is
//! tried again about a second after that. A store that fails the start too holds them, unhandled,
//! for as long as it fails. But a store that fails only on what one event touches, a damaged page
//! under its key, say, lets every start pass and fails every try, and would hold that event, and
//! everything queued behind it, for ever. So each try counts against the commands, connects and
//! disconnects it held, crashes counted with the store's failures, and one that has
//! failed five times is dropped as one that crashes alone is: a store that keeps failing tries an
//! event five times at most, the fifth try about four seconds after the first for an event with
//! nothing queued ahead of it. The batch's timer firings go as after a crash: they come back
//! further off each time, each alone, and are never dropped, for as long as the store fails.
//!
//! **Long work goes to a timer, in parts.** A quantum has a fuel budget and a bound on what it may
//! send. [`Actor::on_timer`] alone can go past them: it returns [`Next::Again`], and the SDK keeps
//! the state, commits what the handler has done so far, and calls it again with the same firing,
//! in a new quantum with a fresh budget. Only a timer's firing can be paused like this, because it
//! is the only event the runtime hands over again after a crash: a crash in a later part keeps
//! every part committed before it, and the handler, handed the firing again, carries on from where
//! its state or its rows say it got to. A command, or any other event, with long work to do queues
//! it in the state and sets a timer for now, whose handler does it ([`Actor::on_timer`] shows how).
//! Until the handler returns [`Next::Done`], every other event of the actor waits.
//!
//! A part way commit finishes the events of the batch ahead of the firing being handled, and the
//! firing is finished only by the commit after its handler returns `Next::Done`. So a crash behind
//! it in the batch, before that commit, hands it over again too, and its handler then runs its last
//! part again, from what the last part way commit kept. A timer that a part way commit set or
//! cancelled stands as that commit left it, so the SDK holds back a handler's change to its own
//! firing's timer, a [`Timer::repeat`] included, until the handler returns `Next::Done`, and sets
//! a repeating timer again only then. Each part
//! way commit keeps the held change, so a crash in a later part does not lose it, and a handler may
//! change its own timer in any part.
//!
//! # Snapshot and Manual
//!
//! Every actor type names what the SDK keeps of its state across instances, its
//! [`Actor::Persistence`]. The SDK saves a [`Snapshot`] actor's state whole, as MessagePack, at
//! every commit that changed it, so the actor type's own fields are its state. A [`Manual`] actor
//! writes its own rows to the store, a row at a time, which is the answer for a state too big to
//! save whole, or past the 4 KiB the store keeps in one row. Their handlers take the same
//! `&mut Ctx`.
//!
//! # Instances
//!
//! The runtime runs an actor in an instance, and makes a new instance whenever it chooses: after a
//! crash, after a deploy, after evicting an idle one, or when the actor moves. Everything in memory
//! goes with the old instance. Players must not be able to tell, so the SDK makes a new instance
//! look like the old one:
//! - [`Actor::start`] makes a new state when there is none to restore. For a [`Snapshot`] actor
//!   that is once in the actor's life, because the SDK saves the state at every commit that changed
//!   it and every later instance restores it. For a [`Manual`] actor, of which the SDK saves
//!   nothing, it is every instance.
//! - [`Actor::resume`] runs on every instance, once the state exists.
//! - Neither can send a message, because each runs
//!   when an instance is made, which players must not see. [`Setup`] has no way to.
//! - Connected players stay connected across instances, and [`Ctx::players`] says who they are.
//!   The platform records who the actor has been told of, with each one's profile, in its store, so
//!   an actor made again, after a restart say, first hears each of them leave who is no longer
//!   there.
//!
//! # Commands and refusals
//!
//! What players may send is the actor type's [`Actor::Command`], an enum, and each command reaches
//! [`Actor::on_command`] as a [`Pending`]: the state and its [`Ctx`], read-only. The handler either
//! accepts the command, which gives it the state and the `Ctx` to change, or refuses it with a
//! reason. Nothing before `accept()` can change the state, so a refused command has changed
//! nothing, and nothing after it can refuse ([`Pending`]).
//!
//! What came of a command is its answer, which the SDK tells the runtime in the commit that handled
//! it, and the runtime keeps with the command: the page's `send` resolves when the actor took it,
//! and fails with the reason when the game refused it. A command the page sends again, after a
//! reconnection or a move, is answered the same, reason and all. A refusal is the game's alone: a
//! command the SDK cannot read, one that names no variant or whose payload does not decode, never
//! reaches `on_command`, and is answered as one that did not run, with a sentence saying why,
//! which the page's `send` fails with; so is every command queued for an actor that has ended.
//! Either way the rest of the batch runs on. Another actor's message is answered the same, and its
//! sender hears of a refusal or a failure in [`Actor::on_unhandled`]. An actor built with this SDK
//! needs a runtime that takes these answers: an older `jamfox` command takes every command as
//! handled, so build and test with its latest release.
//!
//! # Too big to store or send
//!
//! A row of the store, a message and a meta each have a size they may not pass, and what passes it
//! is not stored or sent: [`Store::set`] and the sends ([`Ctx::send`], [`Ctx::send_all`],
//! [`Ctx::send_to`] and [`Ctx::send_to_with`]) return [`Misuse`], and the game decides what to do
//! instead. What is small by construction may `expect` it; what grows, such as a list of players,
//! is kept as rows of its own and sent in parts. A refusal is the handler's answer and has no
//! caller to hand an error to, so a reason past 4 KiB, the most the runtime keeps of one, or one
//! that cannot be written, is sent as a sentence of the SDK's saying so, with a line on stderr.
//!
//! # Names on the wire
//!
//! The wire is serde's. A command's kind is its variant's name, and a message's kind the name of
//! the struct or variant sent. So renaming a variant of a `Command` or a `Message`, or such a
//! struct, by hand or with `#[serde(rename)]`, changes the wire: once a game is deployed, it adds
//! variants and never renames them. Payloads are MessagePack, a struct written as a map whose keys are
//! its fields' names as serde names them: the field's own name unless the game asks for another
//! with serde's attributes. A type that serde writes one way for people and another for machines,
//! such as a uuid or a date, is written the way for people, as a page shows it. NaN and the
//! infinities arrive as themselves, and a map's keys need not be strings, though a page's object
//! has only string keys to send. A member of a command that its
//! variant has no field for is ignored, as serde ignores it, so a page or an actor of another
//! version may send members this build does not know. A misspelt member is ignored too, and its
//! field then takes its default, or the command is refused as missing it.
//!
//! # Timers
//!
//! A timer is a name and an instant, kept by the runtime with the actor's state, so it outlives
//! every instance. [`Ctx::set_timer`] puts one at an instant, [`Ctx::set_repeating_timer`] makes
//! one fire every period until it is cancelled, and [`Actor::on_timer`] runs in a
//! later quantum once that instant has passed: at least once, and again if its quantum crashes, or
//! the store fails under it, before a commit finishes it. Timers that come due together arrive
//! together, by instant and then by name, as many to a batch as [`Actor::EVENTS_PER_COMMIT`]
//! allows, save a firing the runtime has already run again after a crash or a store failure, which
//! arrives alone. A crash or a store failure, in any of the batch's handlers, runs again every
//! firing of the batch no commit had finished, further off and each alone, save one whose timer
//! a part way commit of the batch set or cancelled: that timer stands as that commit left it, to
//! fire when it next comes due, or never. Nothing an actor runs may sleep or
//! wait: to act later, it sets a timer.
//!
//! # The store
//!
//! [`Store`] is the actor's durable key/value store of MessagePack values, committed with each
//! quantum, which a handler reaches through [`Ctx::store`] and [`Ctx::store_mut`]. Collections
//! whose names begin `jamfox:` are the runtime's, and `jamfox:timers` reads as the timers that
//! stand. Collections whose names begin `sdk:` are this SDK's: a [`Snapshot`] actor's state is
//! kept in `sdk:state`, a timer's handler's change to its own timer, while it works in parts, in
//! `sdk:held`, and each repeating timer's period in `sdk:repeating`. An actor may read them, and a
//! write to one returns
//! [`Misuse::ReservedCollection`], writing nothing.
//!
//! A row is small: the store keeps a value of at most 4 KiB of MessagePack, under a collection's
//! name and a key of at most 256 bytes each, and [`Store::set`] returns [`Misuse`] past them,
//! having stored nothing. A Snapshot actor's whole state is one row, so a Snapshot is for small
//! state, and what grows is kept as rows of its own. Binary data is smaller in a field marked
//! [`jamfox::bytes`](bytes).
//!
//! # Who a player is
//!
//! A player connects as a [`Player`]: their [`PlayerId`], and the [`Profile`] the platform gives
//! with them, whose [`handle`](Profile::handle) is what a game shows. [`Actor::on_connect`] is
//! given it, and [`Ctx::players`] lists everyone here so, in every instance, with nothing for the
//! game to ask or keep. A profile is as fresh as the player's latest connect: one that changes
//! while the player is here reaches the actor the next time their page connects to it, as a
//! connect again with the new one.
//!
//! # What an actor's state should not hold
//!
//! - **A `HashMap` or a `HashSet`.** Each instance seeds their order from the operating system's
//!   randomness, so a restored state would serialize differently from the one that was saved, and
//!   a [`Snapshot`] actor's would be written again, unchanged, at each instance's first commit.
//!   `BTreeMap` and `BTreeSet` keep one order.
//! - **Interior mutability** (`Cell`, `RefCell`, `Mutex`, atomics). A [`Pending`] is read-only by
//!   type, so a change made through one before a refusal would escape that guarantee, and a
//!   Snapshot actor's state would be saved with it although the command was refused.
//! - **A value that reads back as another**, in a Snapshot actor's state, which the SDK restores
//!   from what it saved. `Option<Option<T>>` writes `Some(None)` as nil, the same as `None`,
//!   so it reads back as `None`, and a field serde skips when saving comes back as its default, so
//!   the state would change at an eviction, a deploy or a move. A float reads back as exactly the
//!   float that was saved, NaN and the infinities included.
//!
//! # Output and panics
//!
//! An actor writes to stdout and stderr as any program does, and the runtime relays what it writes.
//! A panic is a crash: its message and its place reach stderr, the quantum rolls back, and the
//! next instance begins from the last commit, handed again the events no commit had finished.
//! Jamfox builds actors with `panic = "abort"`.
//!
//! The SDK's own lines on stderr begin `jamfox: `. They say why a start failed, or what the runtime
//! handed over that this build cannot read or does not take: a frame that does not read, or a
//! message from a sender, or of a kind, it does not know. The SDK passes over such a message and
//! handles the rest of its batch. When the runtime can only have sent it because the two disagree,
//! the line advises rebuilding the game against the runtime; a message from another realm than the
//! runtime's, the players' and the actors' is said without that advice.
//!
//! # Outside a runtime
//!
//! Everything that reaches the runtime, [`run`](fn@run) included, panics on any target but
//! `wasm32-wasip1`, saying so. [`Ctx`], [`Setup`], [`Pending`] and [`Store`] have no public
//! constructor. A game's native tests therefore test its own functions.
#![deny(unsafe_code)]

pub mod bytes;
mod command;
mod ctx;
mod encoding;
mod frame;
pub mod key;
mod kind;
mod misuse;
mod persistence;
mod player;
#[cfg(doctest)]
mod reference;
#[allow(unsafe_code)]
mod region;
mod run;
mod store;
mod stub;
#[allow(unsafe_code)]
mod sys;
pub mod test;
mod timer;

/// What `actor_types!` names in the crate that uses it, and nothing else should: the bound that
/// keeps [`ActorType`] the macro's to implement.
#[doc(hidden)]
pub mod __private {
    pub trait ActorType {}
}

use std::cmp::Ordering;
use std::fmt::Display;
use std::ops::{Bound, RangeBounds};

use serde::de::DeserializeOwned;

pub use ctx::{Ctx, Handling, Pending, Refusal, Setup, Starting};
pub use frame::META_LIMIT;
pub use key::{Main, unique_key};
pub use kind::{KIND_LIMIT, PAYLOAD_LIMIT};
pub use misuse::Misuse;
pub use persistence::{Manual, Persistence, Snapshot};
pub use player::{Player, PlayerId, Profile};
pub use run::run;
pub use store::Store;
pub use stub::{ActorType, AnyType, Nothing, Reason, Stub, Unhandled};
pub use timer::{Next, Timer};

/// What [`Actor::start`] and [`Actor::resume`] may fail with. `?` converts any error into it, as
/// well as a `String` or a `&str`.
pub type Error = Box<dyn std::error::Error>;

/// Fills `bytes` with random bytes from the runtime's random source, WASI's `random_get`, which
/// the runtime answers from the operating system's on every call. [`unique_key`] draws from it,
/// and so does the `getrandom` crate, and `rand` through it. Nothing replays a draw: a quantum that
/// crashes and runs again draws afresh, so what was drawn and must not be drawn again, a hand
/// already dealt say, is kept in the game's state or rows. On a native target, as in a game's
/// native tests, it draws from the system's randomness instead.
///
/// ```
/// let mut seed = [0; 8];
/// jamfox::random(&mut seed);
/// let seed = u64::from_le_bytes(seed);
/// # let _ = seed;
/// ```
pub fn random(bytes: &mut [u8]) {
    sys::random(bytes);
}

/// What [`Actor::start`] returns, as an [`Error`], to decline its key: the actor is no actor of its
/// type, a region off the map say, so it ends at once rather than failing its start again and
/// again.
///
/// ```no_run
/// # use jamfox::{Actor, Decline, Error, Manual, Pending, PlayerId, Refusal, Setup};
/// # #[derive(serde::Deserialize)] enum Command {}
/// # struct Region;
/// # jamfox::actor_types! { RegionType = "region": jamfox::Nothing, key json (i32, i32); }
/// # impl Actor for Region {
/// #     type Command = Command;
/// #     type Type = RegionType;
/// #     type Persistence = Manual;
/// fn start(_: &mut Setup, (x, y): (i32, i32)) -> Result<Self, Error> {
///     if !(0..64).contains(&x) || !(0..64).contains(&y) {
///         return Err(Decline::new(format!("region ({x}, {y}) is off the map")).into());
///     }
///     Ok(Region)
/// }
/// #     fn on_command(_: Pending<'_, Self>, _: PlayerId, c: Command) -> Result<(), Refusal> {
/// #         match c {}
/// #     }
/// # }
/// ```
///
/// The actor ends in its first quantum, and whatever command or message was queued for it does not
/// run, answered with a sentence that says the actor has ended, and the reason; nothing new reaches
/// it once it has ended. What `start` did before it declined does not happen:
/// a timer it set never stands. A write it made to the [`Store`] reached the runtime as it was
/// made, so it commits with the end, but no handler of the actor ever reads it, and it goes when
/// the ended actor is deleted, with the rest of its store. It is what the SDK does with a key
/// its type does not read. Only `start`'s `Err` declines: a [`resume`](Actor::resume) that returns
/// one fails the start, as any other `Err` does. A [`Manual`] actor's `start` runs on every
/// instance, so one that declines on a later instance ends there, its state with it.
///
/// A `Decline` is found anywhere in the error's [`source`](std::error::Error::source) chain, so a
/// `start` that wraps its errors in an enum of its own, or in `anyhow`'s context, still declines,
/// provided each wrapper gives the error it wraps as its `source`. A later SDK may say more of a
/// decline, so a pattern on it needs `..`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Decline {
    reason: String,
}

impl Decline {
    /// Declines the key, `reason` saying why to whatever was queued for the actor.
    pub fn new(reason: impl Into<String>) -> Decline {
        Decline {
            reason: reason.into(),
        }
    }

    /// Why the key was declined.
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

impl Display for Decline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for Decline {}

/// Says whether `value` lies in `range`, in the words a refusal needs: `Err("{field} is {value},
/// below its minimum of {min}")`, or `"… above its maximum of {max}"`, or, for an end the range
/// excludes, `"… at or below its limit of {min}"` and `"… at or above its limit of {max}"`.
///
/// It is made for refusing a command before accepting it, through [`Pending::check`]:
///
/// ```no_run
/// # use jamfox::{within, Actor, Error, Manual, Pending, PlayerId, Refusal, Setup};
/// # #[derive(serde::Deserialize)] enum Command {}
/// # struct Counter { value: i64 }
/// # jamfox::actor_types! { CounterType = "demo": jamfox::Nothing, key String; }
/// # impl Actor for Counter {
/// #     type Command = Command;
/// #     type Type = CounterType;
/// #     type Persistence = Manual;
/// #     fn start(_: &mut Setup, _: String) -> Result<Self, Error> { Ok(Counter { value: 0 }) }
/// #     fn on_command(_: Pending<'_, Self>, _: PlayerId, c: Command) -> Result<(), Refusal> {
/// #         match c {}
/// #     }
/// # }
/// fn increment(state: Pending<'_, Counter>, by: i64) -> Result<(), Refusal> {
///     // Refused here, nothing has changed.
///     state.check(within("Increment.by", by, 1..=10))?;
///     let (counter, _ctx) = state.accept();
///     counter.value += by;
///     Ok(())
/// }
/// ```
///
/// A value that does not compare, such as a NaN, lies in no range that has an end, and is refused
/// by the first end the range has.
pub fn within<T: PartialOrd + Display>(
    field: &str,
    value: T,
    range: impl RangeBounds<T>,
) -> Result<(), String> {
    // An end refuses a value that does not compare with it, as `RangeBounds::contains` does,
    // rather than let it through.
    let below = match range.start_bound() {
        Bound::Included(min) if value.partial_cmp(min).is_none_or(Ordering::is_lt) => {
            Some(format!("below its minimum of {min}"))
        }
        Bound::Excluded(min) if value.partial_cmp(min).is_none_or(Ordering::is_le) => {
            Some(format!("at or below its limit of {min}"))
        }
        _ => None,
    };
    let outside = below.or_else(|| match range.end_bound() {
        Bound::Included(max) if value.partial_cmp(max).is_none_or(Ordering::is_gt) => {
            Some(format!("above its maximum of {max}"))
        }
        Bound::Excluded(max) if value.partial_cmp(max).is_none_or(Ordering::is_ge) => {
            Some(format!("at or above its limit of {max}"))
        }
        _ => None,
    });
    match outside {
        None => Ok(()),
        Some(why) => Err(format!("{field} is {value}, {why}")),
    }
}

/// An actor type: an actor's state, and its handlers for what happens to it.
///
/// [`run`](fn@run) calls them. [`start`](Actor::start) makes the state and
/// [`resume`](Actor::resume) readies each instance, both with a [`Setup`].
/// [`on_command`](Actor::on_command) takes the state as a [`Pending`]. Every other handler takes it
/// as `&mut self`, with a `&mut` [`Ctx`] to act with.
// The default handlers ignore their arguments, which are named for the docs.
#[allow(unused_variables)]
pub trait Actor: Sized + 'static {
    /// What players may send: an enum deriving `Deserialize`.
    ///
    /// A command's kind is its variant's name, as serde names it, and its payload the variant's
    /// content as MessagePack: a map for a struct variant. An empty payload reads as nil, so a
    /// unit variant takes nil or any map, and a struct variant reads nil as an empty map. A member the
    /// variant has no field for is ignored, at any depth. A missing member is refused unless its
    /// field is an `Option` or has `#[serde(default)]`.
    ///
    /// A command whose kind names no variant, or whose payload does not decode, does not run: the
    /// SDK answers it as one it could not read, saying which kinds the actor takes, or serde's
    /// reason, and the page's `send` fails with that sentence. The type is checked at every
    /// start: anything but a plain enum in serde's default representation, such as one with
    /// `#[serde(tag)]`, fails the start with advice.
    type Command: DeserializeOwned;

    /// Which actor type this is, as [`actor_types!`] declares it: its name in `jamfox.toml`, its
    /// keys, and what other actors of the world may send it, its
    /// [`Message`](ActorType::Message), an enum read from a message's kind and payload as a
    /// command is, or [`Nothing`] for an actor that takes none.
    ///
    /// The message is a type of its own so that a page cannot send it: what a page sends is a
    /// [`Command`](Actor::Command), and a variant only the message has is no command a page can
    /// send. It is checked at every start as `Command` is.
    type Type: ActorType;

    /// What the SDK keeps of the state across instances: [`Snapshot`], the whole state, saved at
    /// every commit that changed it and restored on every later instance, or [`Manual`], nothing,
    /// the actor writing its own rows to the store. A Snapshot actor's type must serialize.
    type Persistence: Persistence<Self>;

    /// How many events a quantum takes at most: the batch the SDK asks the runtime for. `u32::MAX`,
    /// the default, takes everything queued that fits. A crash that leaves several events of a
    /// batch unfinished has the commands, connects and disconnects among them handed over
    /// again, each alone, so that only one that crashes alone is dropped, and the timers' firings
    /// among them come back further off, each alone too; `1` gives each event a quantum of its own
    /// from the start, which spares the others that second run, at the cost of a commit for every
    /// event.
    ///
    /// It must be at least 1, and the build fails otherwise:
    ///
    /// ```compile_fail,E0080
    /// # use jamfox::{Actor, Error, Pending, PlayerId, Refusal, Setup, Snapshot};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Deserialize)]
    /// # enum Command { Ping }
    /// #[derive(Serialize, Deserialize)]
    /// struct Ping;
    ///
    /// jamfox::actor_types! { PingType = "demo": jamfox::Nothing, key String; }
    /// impl Actor for Ping {
    ///     type Command = Command;
    ///     type Type = PingType;
    ///     type Persistence = Snapshot;
    ///     const EVENTS_PER_COMMIT: u32 = 0;
    ///     fn start(_: &mut Setup, _: String) -> Result<Self, Error> { Ok(Ping) }
    ///     fn on_command(_: Pending<'_, Self>, _: PlayerId, _: Command) -> Result<(), Refusal> {
    ///         Ok(())
    ///     }
    /// }
    ///
    /// fn main() { jamfox::run::<Ping>() }
    /// ```
    const EVENTS_PER_COMMIT: u32 = u32::MAX;

    /// Makes a new state, when the SDK has none to restore: once in the actor's life for a
    /// [`Snapshot`] actor, and on every instance for a [`Manual`] one, of which the SDK saves
    /// nothing.
    ///
    /// `key` is which actor of its type this is, its key read back as its type writes it: the
    /// one thing an actor is made with, whatever reached it first. What cannot be told from the
    /// key comes in a message from whatever made it, and an actor that needs its key later keeps
    /// it in its state.
    ///
    /// An actor's first start finds nobody connected, because every connect is still queued
    /// behind it, so `setup.players()` is empty there. An `Err` fails the start: the SDK writes
    /// `jamfox: start failed: {err}` to stderr and traps, and nothing commits. An `Err` that is a
    /// [`Decline`] instead ends the actor at once, and whatever was queued for it does not run,
    /// answered with the reason: for a key that names no actor the game has, such as a region off the map. A
    /// [`Manual`] actor that declines on a later instance ends there, its state with it.
    fn start(setup: &mut Setup, key: <Self::Type as ActorType>::Key) -> Result<Self, Error>;

    /// Runs on every new instance, once the state exists: after [`start`](Actor::start), or once
    /// the SDK has restored a [`Snapshot`] actor's state.
    ///
    /// It rebuilds what is not saved, such as `#[serde(skip)]` fields and data read from the
    /// game's assets, which a deploy may change, and arms what a new version needs, guarded by
    /// `if setup.timer(..).is_none()`. It cannot send, because it runs whenever the
    /// platform makes an instance, which players must not notice. An `Err` fails the start as
    /// `start`'s does.
    fn resume(&mut self, setup: &mut Setup) -> Result<(), Error> {
        Ok(())
    }

    /// A command from `player`, decoded.
    ///
    /// `state` is read-only until `state.accept()`, which gives `&mut Self` and `&mut Ctx` to
    /// change. `state.refuse(reason)` refuses the command instead, and the page's `send` fails with
    /// `reason`. Return `Err(state.refuse(..))` to refuse and `Ok(())` otherwise;
    /// `Ok(())` without accepting changes nothing and tells nobody. [`Pending::check`] refuses with
    /// an `Err`'s reason, and hands back an `Ok`'s value, for `?`. Once the command is accepted the
    /// handler returns `Ok(())`, or crashes the quantum ([`Pending`]).
    ///
    /// `player` is who sent the command, as the connection says: a [`PlayerId`] inside a command
    /// names someone else, and proves nothing about who sent it.
    fn on_command(
        state: Pending<'_, Self>,
        player: PlayerId,
        command: Self::Command,
    ) -> Result<(), Refusal>;

    /// A message from the actor `from`, decoded, which it sent with
    /// [`Ctx::send_to`](crate::Ctx::send_to).
    ///
    /// It is taken as a command is: `state` is read-only until `state.accept()`, and
    /// `state.refuse(reason)` refuses the message instead, which the sender hears of in its
    /// [`on_unhandled`](Actor::on_unhandled), and after `accept()` it cannot ([`Pending`]). A
    /// message that does not decode does not run, and its sender hears the SDK's sentence saying
    /// why, as a page does of a command. It runs once however often the message arrives, and
    /// messages from one actor run in the order it sent them. By default every message is refused.
    fn on_message(
        state: Pending<'_, Self>,
        from: Stub,
        message: <Self::Type as ActorType>::Message,
    ) -> Result<(), Refusal> {
        Err(state.refuse("this actor takes no messages"))
    }

    /// A message this actor sent the actor `to` with [`Ctx::send_to`](crate::Ctx::send_to) did not
    /// run: `kind` is its kind, `meta` what it was sent with, empty unless it was sent with
    /// [`Ctx::send_to_with`](crate::Ctx::send_to_with), and `why` whether `to` refused it, did not
    /// run it, or it could never be delivered. It runs once for each such message, as a command
    /// does. By default it writes a line to stderr.
    fn on_unhandled(&mut self, ctx: &mut Ctx, to: Stub, kind: &str, meta: &[u8], why: Unhandled) {
        eprintln!("jamfox: a {kind} sent to {to} did not run: {why}");
    }

    /// `player` connected: their id, and the profile the platform gives with them, whose handle is
    /// what to show. [`Ctx::players`] already includes them, as `player`.
    ///
    /// It runs when the player arrives, and again for a player who is here when their client comes
    /// back having missed messages, as when its connection or the server holding the actor changed
    /// under them, or when it comes back with a profile that differs from the one the actor was
    /// given, the player having changed their handle, say: send whatever brings them up to date,
    /// usually their whole view, and take the profile as the player's from then on. A client that
    /// comes back having missed nothing, with the same profile, while the player is still here, is
    /// not told of; but it may run again with a `Player` equal to the one the actor holds, so it
    /// says the player's page needs bringing up to date, not that anything about them changed. If its quantum crashes, the player stays connected: it runs again alone if it
    /// shared the quantum with other events, and if it crashes alone the connect is dropped and it
    /// does not run again for it, the next instance's start listing the player instead, with the
    /// profile the connect carried.
    fn on_connect(&mut self, ctx: &mut Ctx, player: &Player) {}

    /// `player` left. [`Ctx::players`] no longer includes them.
    ///
    /// If its quantum crashes, the player has still left: it runs again alone if it shared the
    /// quantum with other events, and if it crashes alone the leaving is dropped and it does not
    /// run again for it, the next instance's start leaving the player out instead. It runs a few
    /// seconds after the player's connection ended, unless they came back meanwhile, as a page
    /// does whose server restarted or moved; so after the server restarts, or the actor is made
    /// again for any other reason, it runs for every player the actor had been told of who did not
    /// come back, a few seconds in, and a timer that came due while the actor was not running
    /// fires first, with them still in [`Ctx::players`].
    fn on_disconnect(&mut self, ctx: &mut Ctx, player: PlayerId) {}

    /// A timer came due. Returns [`Next::Done`] once the handler has finished with the firing, or
    /// [`Next::Again`] to do more of it in another part.
    ///
    /// It runs at least once. The timer stands until a commit finishes its firing: the commit at
    /// the end of its batch, or a part way commit made for a firing behind it in the batch. If the
    /// quantum crashes, or the store fails under it, before then, the timer stands again further
    /// off and the handler is handed the firing again, unless a part way commit kept a set or
    /// cancel of its name. The commit that finishes the firing takes the timer down unless the
    /// batch has set or cancelled its name since the firing was handed over, and once the handler
    /// has returned `Next::Done` the rest of the batch reads the timer as the commit will leave it:
    /// gone, unless it repeats ([`Ctx::set_repeating_timer`]) or the handler set it again, as
    /// [`Timer::repeat`] does. It does not run for a
    /// firing whose name its batch has already set or cancelled.
    ///
    /// **Work in parts.** `Next::Again` keeps the state, commits everything so far, and calls the
    /// handler again with the same `timer`, in a new quantum at the clock's next instant with a
    /// fresh fuel budget: for work too long for one quantum, or too much to send from one. The
    /// commit does not finish the firing, so a crash in a later part hands it over again, and the
    /// handler carries on from what the last commit kept. So it keeps its progress in the state, or
    /// in rows, and reads it from there. Until it returns `Next::Done`, every other event of the
    /// actor waits, commands included, so each part should be short.
    ///
    /// The SDK holds back what the handler does to its own timer, with [`Ctx::set_timer`],
    /// [`Ctx::cancel_timer`], [`Ctx::set_repeating_timer`] or [`Timer::repeat`], until the handler
    /// returns `Next::Done`, and sets a repeating timer the handler left alone again only then: a
    /// part
    /// way commit that kept it would settle the firing, and a crash in a later part would then not
    /// hand it over again. The handler reads the timer as it left it all the same, and may change
    /// it in any part: each part way commit keeps the held change in the store, in `sdk:held`, so
    /// a part handed over again after a crash finds the timer as an earlier part left it. A handler
    /// that keeps a schedule may call `timer.repeat` in its first part alone.
    ///
    /// Only this handler can work in parts, because a firing is the only event that is handed over
    /// again after a crash. A command with long work to do queues it in the state and sets a timer
    /// for now, and the timer's handler does it:
    ///
    /// ```no_run
    /// use std::collections::VecDeque;
    ///
    /// use jamfox::{Actor, Ctx, Error, Next, Pending, PlayerId, Refusal, Setup, Snapshot, Timer};
    ///
    /// const PLANTING: &str = "planting";
    ///
    /// #[derive(serde::Deserialize)]
    /// enum Command {
    ///     Plant { fields: u32 },
    /// }
    ///
    /// #[derive(serde::Serialize)]
    /// struct Planted {
    ///     field: u32,
    /// }
    ///
    /// #[derive(serde::Serialize, serde::Deserialize)]
    /// struct Farm {
    ///     to_plant: VecDeque<u32>,
    /// }
    ///
    /// jamfox::actor_types! { FarmType = "farm": jamfox::Nothing, key String; }
    /// impl Actor for Farm {
    ///     type Command = Command;
    ///     type Type = FarmType;
    ///     type Persistence = Snapshot;
    ///
    ///     fn start(_: &mut Setup, _: String) -> Result<Self, Error> {
    ///         Ok(Farm { to_plant: VecDeque::new() })
    ///     }
    ///
    ///     fn on_command(
    ///         state: Pending<'_, Self>,
    ///         _: PlayerId,
    ///         command: Command,
    ///     ) -> Result<(), Refusal> {
    ///         let (farm, ctx) = state.accept();
    ///         let Command::Plant { fields } = command;
    ///         farm.to_plant.extend(0..fields);
    ///         let now = ctx.now();
    ///         ctx.set_timer(PLANTING, now);
    ///         Ok(())
    ///     }
    ///
    ///     fn on_timer(&mut self, ctx: &mut Ctx, timer: Timer) -> Next {
    ///         if timer.name != PLANTING {
    ///             return Next::Done;
    ///         }
    ///         // A hundred fields a part. What is left is in the state, so a part handed
    ///         // over again after a crash starts where the last commit left off.
    ///         for _ in 0..100 {
    ///             let Some(field) = self.to_plant.pop_front() else {
    ///                 return Next::Done;
    ///             };
    ///             ctx.send_all(Planted { field }).expect("a field's number is never too big");
    ///         }
    ///         if self.to_plant.is_empty() { Next::Done } else { Next::Again }
    ///     }
    /// }
    /// ```
    fn on_timer(&mut self, ctx: &mut Ctx, timer: Timer) -> Next {
        Next::Done
    }
}
