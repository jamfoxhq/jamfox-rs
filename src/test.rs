//! What a test can do that an actor can't, granted by `jamfox exec`, which runs a game's tests, and
//! by nothing else: each function here calls into `jamfox:test`, an import module `jamfox build` and
//! the servers refuse, so an actor that calls one is refused by `jamfox build`, naming the import,
//! and none of this can reach a deployed game.
//!
//! Everything here panics on any target but `wasm32-wasip1`, and in a module not run by
//! `jamfox exec`.
//!
//! It is versioned as the rest of the crate is: while the version is 0.x, a release that could
//! break a game's tests raises the minor version, as one that could break its actors does, and a
//! game meets the change only when it moves its pin.
//!
//! # Actor tests
//!
//! A [`World`] plays the game's actors as the servers do, from the modules `jamfox test` builds
//! for the tests, on the test's clock: a test acts as players and as the platform, and reads what
//! a page and the platform would.
//!
//! ```no_run
//! use std::time::Duration;
//! use jamfox::test::World;
//!
//! let world = World::new();
//! let chess = world.actor("match", "main");
//! let alice = chess.connect("alice");
//! # #[derive(serde::Serialize)] enum Command { Move { from: String, to: String } }
//! let replies = alice.send(&Command::Move { from: "e2".into(), to: "e4".into() }).unwrap();
//! assert_eq!(replies.refusal::<String>(), None);
//! jamfox::test::advance(Duration::from_secs(600)); // timers fire on the way
//! chess.evict(); // the next event starts a new instance from the store
//! ```
//!
//! Every call runs whatever its act leads to at the clock's present instant before it returns, and
//! time passes only when the test advances it. A quantum that crashes fails the test at the call
//! that ran it, saying why and what the actors wrote, unless the call was made inside
//! [`allow_crashes`]. The test is the platform: what the actors ask of it waits in [`requests`] for
//! the test's [`reply`], a [`Reply`] such as [`Reply::found`].

use std::fmt;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{Profile, Store};

/// Moves the test's clock `by` forward. A test's clock reads one instant until something moves it,
/// as an actor's reads its quantum's instant, so code that reads the clock twice reads the same
/// time unless the test advances it between the two: the way to test what an actor does when time
/// has passed between two of its quanta. Sleeping is not: `std::thread::sleep` faults in a test as
/// it does in an actor.
///
/// ```no_run
/// use std::time::{Duration, SystemTime};
///
/// let before = SystemTime::now();
/// jamfox::test::advance(Duration::from_secs(90));
/// assert_eq!(SystemTime::now().duration_since(before).unwrap(), Duration::from_secs(90));
/// ```
#[track_caller]
pub fn advance(by: Duration) {
    // A test that advances by more than 584 years has asked for the end of time.
    let nanos = u64::try_from(by.as_nanos()).unwrap_or(u64::MAX);
    if let Err(why) = crate::sys::advance(nanos) {
        panic!("jamfox::test::advance: {why}");
    }
}

/// Mounts the assets of the actor type `actor_type` at the test's `/`, as every actor of that type
/// has them: `std::fs::read_to_string("/intro.txt")` then reads what an actor would. A test sees no
/// assets until it names a type, since the code it tests may be shared by several; it may name
/// another later, which replaces the first. A file it already has open stays open on the type it
/// was opened from.
///
/// The assets are the ones `jamfox test` builds the game's actors with before it runs the tests.
/// So this panics, at the line that called it, in a test run any other way, saying so, and for a
/// type the game does not have, naming the ones it has.
///
/// ```no_run
/// jamfox::test::assets("campaign");
/// let intro = std::fs::read_to_string("/intro.txt").unwrap();
/// ```
#[track_caller]
pub fn assets(actor_type: &str) {
    if let Err(why) = crate::sys::mount_assets(actor_type) {
        panic!("jamfox::test::assets({actor_type:?}): {why}");
    }
}

/// A [`Store`] for a test, over the test's own store, as an actor's is over its own: empty when the
/// test begins, written as the test writes, and gone when the test ends. It is the one way to a
/// `Store` but a [`Ctx`](crate::Ctx)'s, so a test of code that takes a `&Store` or a `&mut Store`
/// can call it. Each test has a store of its own, and every `Store` a test makes is the same one.
///
/// ```no_run
/// let mut store = jamfox::test::store();
/// store.set("scores", "ada", &3).unwrap();
/// assert_eq!(store.get::<u32>("scores", "ada"), Ok(Some(3)));
/// ```
pub fn store() -> Store {
    crate::sys::test_store();
    Store::new()
}

/// A [`Profile`] whose handle is `handle`, for [`Reply::found`] to answer a profile's lookup with,
/// so that a test names the profile's fields in Rust, where a misspelt one fails to compile, rather
/// than in JSON. Any text is taken, a handle the platform would never give among them, so a test
/// can hand a game one. A field `Profile` gains later takes its default here, and gets a method of
/// its own to set it. Like [`encoded_size`], it calls nothing in the runtime, so it works on any
/// target.
///
/// ```
/// use jamfox::test::{Reply, profile};
///
/// let ada = profile("ada-l");
/// assert_eq!(ada.handle, "ada-l");
/// let reply = Reply::found(&ada);
/// # assert_eq!(reply, Reply::found(&serde_json::json!({ "handle": "ada-l" })));
/// ```
pub fn profile(handle: &str) -> Profile {
    Profile {
        handle: handle.to_owned(),
    }
}

/// How many bytes `value` takes as the store writes it, in the SDK's MessagePack, which is what the
/// store's limit for a value, 4 KiB, bounds: a test of a game's largest Snapshot state, or of its
/// largest row, asserts it is under the limit with this. Unlike the rest of this module it calls
/// nothing in the runtime, so it works on any target. Panics on a value that cannot be written.
///
/// ```
/// # #[derive(serde::Serialize)] struct Board { squares: Vec<u8> }
/// let board = Board { squares: vec![0; 64] };
/// assert!(jamfox::test::encoded_size(&board) < 4096);
/// ```
#[track_caller]
pub fn encoded_size(value: &impl Serialize) -> usize {
    match crate::store::to_bytes(value) {
        Ok(bytes) => bytes.len(),
        Err(why) => panic!("jamfox: the value cannot be written as the store writes it: {why}"),
    }
}

/// Runs `calls`, in which a quantum that crashes, in any world of the test's, fails nothing, and
/// answers what it answered and every crash it ran: in it, the worlds do what they do in production,
/// failing a command whose quantum crashed alone and trying a timer's firing again later. A crash
/// after it ends, a firing's next try say, fails the test as any other, so a test of how a game
/// recovers advances the clock inside it.
#[track_caller]
pub fn allow_crashes<R>(calls: impl FnOnce() -> R) -> (R, Vec<Crash>) {
    call(json!({ "call": "allow" }));
    let answered = calls();
    let allowed = call(json!({ "call": "allowed" }));
    (answered, field(&allowed, "crashes"))
}

/// Every request the actors of the test's worlds sent the platform since the test last asked, each
/// waiting for [`reply`]: the test is the platform, every service of it.
#[track_caller]
pub fn requests() -> Vec<Request> {
    let asked = call(json!({ "call": "requests" }));
    field(&asked, "requests")
}

/// Replies to `request` with `reply`, as the platform's service would.
#[track_caller]
pub fn reply(request: &Request, reply: Reply) {
    call(json!({
        "call": "reply",
        "id": request.id,
        "kind": reply.kind,
        "payload": reply.payload,
    }));
}

/// Worlds the test plays the game's actors in, as the servers play them: each holds any number of
/// actors of each type, made by whatever reaches them first. Every world of a test shares its
/// clock.
#[derive(Debug)]
pub struct World {
    id: String,
}

impl World {
    /// A new world. It panics in a test not run by `jamfox test`, which builds the game's actors
    /// first.
    #[track_caller]
    #[allow(clippy::new_without_default)]
    pub fn new() -> World {
        let made = call(json!({ "call": "world" }));
        World {
            id: field(&made, "world"),
        }
    }

    /// The world's actor of the type `actor_type` with the key `key`, as its type writes keys
    /// (`"7"`, or `jamfox::key::Json` for one written as JSON), compiled from the game's actors the
    /// first time a test names its type. Naming it makes nothing: a player's connect, or another
    /// actor's message, makes it, as in production. It panics for a type the game lacks, naming
    /// those it has.
    #[track_caller]
    pub fn actor(&self, actor_type: &str, key: &str) -> WorldActor {
        let name = format!("{actor_type}.{key}");
        call(json!({ "call": "actor", "world": self.id, "actor": name }));
        WorldActor {
            world: self.id.clone(),
            actor: name,
        }
    }
}

/// One actor of a world, by its name.
#[derive(Debug, Clone)]
pub struct WorldActor {
    world: String,
    actor: String,
}

impl WorldActor {
    /// `player`, connected to the actor as a page connects: the actor hears them arrive, and what
    /// it sends them reaches [`Player::received`]. `player` is held to the rule every player's id
    /// is, 1 to 64 of `A-Z`, `a-z`, `0-9`, `-` and `_`, and a test naming any other id fails here.
    /// It panics if the world turns them away; [`WorldActor::try_connect`] answers why instead.
    #[track_caller]
    pub fn connect(&self, player: &str) -> Player {
        self.try_connect(player)
            .unwrap_or_else(|refused| panic!("jamfox::test: {player} was turned away: {refused:?}"))
    }

    /// [`WorldActor::connect`], answering why the world turned the player away, as a page hears it.
    /// A test world turns no connect away, so it answers `Ok` there; it is for code that handles a
    /// refusal as a page's client hears one. An id no player could have fails the test, as in
    /// `connect`, rather than being answered. A connect to an actor whose start fails is not turned
    /// away: the player's next [`Player::send`] answers `Broken`.
    #[track_caller]
    pub fn try_connect(&self, player: &str) -> Result<Player, Undelivered> {
        let connected = call(json!({
            "call": "connect",
            "world": self.world,
            "actor": self.actor,
            "player": player,
        }));
        if let Some(refused) = connected.get("refused") {
            return Err(undelivered(refused));
        }
        Ok(Player {
            world: self.world.clone(),
            actor: self.actor.clone(),
            player: player.to_owned(),
        })
    }

    /// Evicts the actor's instance, as a crash does: its store, its timers and its players stay,
    /// and the next event starts a new instance from them, so its players should not be able to
    /// tell, as they should not when a server releases an actor nothing has been sent to for a
    /// while and makes it again from its file. It panics for an actor not made yet, which its world's first player makes.
    #[track_caller]
    pub fn evict(&self) {
        call(json!({ "call": "evict", "world": self.world, "actor": self.actor }));
    }
}

/// A player connected to a world's actor, as a page is.
#[derive(Debug)]
pub struct Player {
    world: String,
    actor: String,
    player: String,
}

impl Player {
    /// Sends `command` as the player's page would, and answers once the actor has answered it, as a
    /// page's `send` settles: with [`Replies`], which say whether the game refused it and why, when
    /// the actor took or refused it; or with why it did not run, [`Undelivered::NotRun`] with the
    /// SDK's sentence when the actor could not read it or had ended, and the rest when it never
    /// got to the actor. What the actor sends with `ctx.send` reaches [`Player::received`]. The same
    /// command sent again, after a reconnection say, is answered the same, so the answer is the
    /// actor's whatever happens to the connection. `command` is a variant of the
    /// actor's `Command`, written as the SDK writes a message: the variant's name is the kind, and
    /// its content the payload. A test sends to an actor of another crate with that crate's
    /// `Command`, which therefore lives where both crates can name it, beside the actor types. It
    /// panics if nothing handles the command at the present instant: whatever holds it up passes
    /// only as time does.
    #[track_caller]
    pub fn send(&self, command: &impl Serialize) -> Result<Replies, Undelivered> {
        let (kind, payload) = crate::kind::message(command)
            .unwrap_or_else(|misuse| panic!("jamfox::test: the command was not sent: {misuse}"));
        let sent = call(json!({
            "call": "send",
            "world": self.world,
            "actor": self.actor,
            "player": self.player,
            "kind": kind,
            "payload": payload,
        }));
        answered(&sent)
    }

    /// The messages that reached the player since the last read. Reading takes them, so a second
    /// read with no event between is empty.
    #[track_caller]
    pub fn received(&self) -> Vec<Message> {
        let read = call(json!({
            "call": "received",
            "world": self.world,
            "actor": self.actor,
            "player": self.player,
        }));
        field(&read, "messages")
    }

    /// Closes the player's page: the actor hears them leave.
    #[track_caller]
    pub fn disconnect(self) {
        call(json!({
            "call": "disconnect",
            "world": self.world,
            "actor": self.actor,
            "player": self.player,
        }));
    }
}

/// A message an actor sent a player: its kind, and its payload, in the SDK's encoding.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct Message {
    kind: String,
    payload: Vec<u8>,
}

impl Message {
    pub fn kind(&self) -> &str {
        &self.kind
    }

    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    /// The payload read as a `T`: the game's own type, or a `serde_json::Value` to look at it as
    /// a page would. It panics if it is not one.
    #[track_caller]
    pub fn read<T: DeserializeOwned>(&self) -> T {
        crate::encoding::from_bytes(&self.payload).unwrap_or_else(|error| {
            panic!(
                "jamfox::test: a {} message's payload is not the type asked for: {error}",
                self.kind
            )
        })
    }
}

/// What the actor answered a command it ran: that it took it, or that the game's own code refused
/// it, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replies {
    /// The reason, in the SDK's encoding, when the game refused the command.
    refused: Option<crate::Reason>,
}

impl Replies {
    /// The reason the game refused the command, if it did, read as a `T`: a `String` for a
    /// sentence, or the type the game refused with. `None` when the actor took the command. It
    /// panics if the reason is no `T`.
    #[track_caller]
    pub fn refusal<T: DeserializeOwned>(&self) -> Option<T> {
        let reason = self.refused.as_ref()?;
        Some(reason.read().unwrap_or_else(|why| {
            panic!(
                "jamfox::test: the command was refused for {reason}, which is not the type asked \
                 for: {why}"
            )
        }))
    }
}

/// What the runtime answered a test's `send` with: the actor's answer when the command reached it,
/// and otherwise why it never did.
#[track_caller]
fn answered(sent: &Value) -> Result<Replies, Undelivered> {
    let Some(answer) = sent.get("answer") else {
        let Some(why) = sent.get("undelivered") else {
            panic!(
                "jamfox::test: the runtime answered the command with {sent}, which holds neither \
                 an answer nor why there is none; {DISAGREE}"
            )
        };
        return Err(undelivered(why));
    };
    match answer.get("outcome").and_then(Value::as_str) {
        Some("Taken") => Ok(Replies { refused: None }),
        Some("Refused") => {
            let reason: Vec<u8> = field(answer, "reason");
            Ok(Replies {
                refused: Some(crate::Reason::new(reason)),
            })
        }
        Some("Failed") => match answer.get("sentence") {
            Some(sentence) => {
                let Some(sentence) = sentence.as_str() else {
                    panic!(
                        "jamfox::test: the runtime answered a failure with {sentence}, which is \
                         not a sentence; {DISAGREE}"
                    )
                };
                Err(Undelivered::NotRun(sentence.to_owned()))
            }
            // A crash dropped it.
            None => Err(Undelivered::Failed),
        },
        _ => panic!(
            "jamfox::test: the runtime answered the command with {answer}, which this build does \
             not know; {DISAGREE}"
        ),
    }
}

/// Why a command never got through, or a player was turned away, as a page's client hears it. The
/// runtime may come to give more reasons, so a `match` needs an arm for the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Undelivered {
    /// The actor's queue is full.
    Busy,
    /// Too many connects and commands were already waiting for whatever drives the world.
    Crowded,
    /// The world cannot run: its actor's start failed, and the player's stream was ended.
    Broken,
    /// Whatever drove the world has stopped.
    Stopped,
    /// The game has no actor of the type the player's stub names.
    NoSuchActor,
    /// The command's quantum crashed with it alone, so it was dropped, inside
    /// [`allow_crashes`].
    Failed,
    /// The command reached the actor, which did not run it, and its SDK said why in this sentence:
    /// the game could not read it, a variant its `Command` does not have say, or the actor had
    /// ended before it was handled. A page's `send` fails with the same sentence. In production the
    /// runtime answers so too, saying `the game cannot run just now, so this command did not run`,
    /// for a command queued for an actor with saved state that has failed to start many times in
    /// a row; a test world answers [`Undelivered::Broken`] for that actor instead.
    NotRun(String),
    /// The world ended the player's stream for one of theirs that came after.
    Replaced,
    /// A player's id the runtime does not take. A test world never answers it: a test that names
    /// such a player fails at the call.
    BadId,
    /// The actor was never made, its world holding as many actors as it may.
    Full,
    /// The actor ended, which closed the player's stub to it for good. Connecting to its key again
    /// makes its next life.
    Ended,
    /// A reason a newer runtime gives that this build does not know: the runtime's word for it.
    Other(String),
}

impl fmt::Display for Undelivered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Undelivered::NotRun(sentence) => write!(f, "the command did not run: {sentence}"),
            _ => write!(f, "the command never got through: {self:?}"),
        }
    }
}

impl std::error::Error for Undelivered {}

/// A quantum that crashed inside [`allow_crashes`]: whose it was, `<world>/<type>.<key>`,
/// and why, as the runtime says it. A later SDK may say more of a crash, so a pattern on it needs
/// `..`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[non_exhaustive]
pub struct Crash {
    pub actor: String,
    pub reason: String,
}

/// A request an actor sent the platform, waiting for the test to [`reply`] to it: whose it
/// was, `<world>/<type>.<key>`, the service and kind it asked, and its payload, its fields in the
/// ABI's encodings. A later SDK may say more of a request, so a pattern on it needs `..`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[non_exhaustive]
pub struct Request {
    id: u64,
    pub actor: String,
    pub service: String,
    pub kind: String,
    pub payload: Vec<u8>,
}

impl Request {
    /// The player a profile's lookup asks about, `ctx.ask_profile`'s request to `jamfox/profiles`;
    /// `None` for any other request.
    pub fn player(&self) -> Option<String> {
        if (self.service.as_str(), self.kind.as_str())
            != (crate::profiles::SERVICE, crate::profiles::LOOKUP)
        {
            return None;
        }
        let mut fields = crate::frame::Reader::new(&self.payload);
        fields.text("player").ok().map(str::to_owned)
    }
}

/// What the test replies to a request with, as a service of the platform's would: its kind, and its
/// payload, fields in the ABI's encodings, written for the replies the SDK reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    kind: String,
    payload: Vec<u8>,
}

impl Reply {
    /// A reply of `kind` whose payload is `payload`, as the runtime's ABI writes fields: for a
    /// service the SDK has no reply here for.
    pub fn new(kind: &str, payload: Vec<u8>) -> Reply {
        Reply {
            kind: kind.to_owned(),
            payload,
        }
    }

    /// No reply now, for `reason`: the one reply every service may give.
    pub fn unavailable(reason: &str) -> Reply {
        let payload = crate::frame::Payload::default().text(reason).into_bytes();
        Reply::new(crate::profiles::UNAVAILABLE, payload)
    }

    /// A profile's lookup answered with `profile`, written as its JSON document, which the actor's
    /// `on_profile` reads as a [`Profile`]: one [`profile`] made, or any other `Serialize`, such as
    /// `serde_json::json!({ "handle": "ada" })`, for a document a `Profile` would not write.
    #[track_caller]
    pub fn found(profile: &impl Serialize) -> Reply {
        let document = serde_json::to_vec(profile)
            .unwrap_or_else(|error| panic!("jamfox::test: the profile is not JSON: {error}"));
        let payload = crate::frame::Payload::default()
            .bytes(&document)
            .into_bytes();
        Reply::new(crate::profiles::FOUND, payload)
    }

    /// A profile's lookup answered that there is no such player.
    pub fn not_found() -> Reply {
        Reply::new(crate::profiles::NOT_FOUND, Vec::new())
    }
}

/// What the runtime and this SDK disagreeing about the ABI is told as.
const DISAGREE: &str =
    "the runtime and this SDK disagree about the ABI, so rebuild the test against this runtime";

/// A call that plays the worlds, with its JSON input, answering its JSON answer; it panics, at the
/// test's line, with why the runtime refused what the test asked.
#[track_caller]
fn call(input: Value) -> Value {
    let input = input.to_string();
    match crate::sys::worlds(input.as_bytes()) {
        Ok(answer) => serde_json::from_slice(&answer).unwrap_or_else(|error| {
            panic!("jamfox::test: the runtime answered with what is not JSON ({error}); {DISAGREE}")
        }),
        Err(why) => panic!("jamfox::test: {why}"),
    }
}

/// `answer[name]` read as a `T`; it panics if it does not read as one.
#[track_caller]
fn field<T: DeserializeOwned>(answer: &Value, name: &str) -> T {
    serde_json::from_value(answer.get(name).cloned().unwrap_or(Value::Null)).unwrap_or_else(
        |error| {
            panic!(
                "jamfox::test: the runtime's answer's {name} does not read ({error}); {DISAGREE}"
            )
        },
    )
}

/// A refusal, by the name the runtime gives it; a name this build does not know is passed
/// through as [`Undelivered::Other`], as every other unknown the runtime may name is.
#[track_caller]
fn undelivered(name: &Value) -> Undelivered {
    let Some(name) = name.as_str() else {
        panic!("jamfox::test: the runtime refused with {name}, which is not a name; {DISAGREE}")
    };
    match name {
        "Busy" => Undelivered::Busy,
        "Crowded" => Undelivered::Crowded,
        "Broken" => Undelivered::Broken,
        "Stopped" => Undelivered::Stopped,
        "NoSuchActor" => Undelivered::NoSuchActor,
        "Failed" => Undelivered::Failed,
        "Replaced" => Undelivered::Replaced,
        "BadId" => Undelivered::BadId,
        "Full" => Undelivered::Full,
        "Ended" => Undelivered::Ended,
        other => Undelivered::Other(other.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    #[cfg(all(target_arch = "wasm32", target_os = "wasi"))]
    #[test]
    fn advancing_moves_both_clocks_by_exactly_that_much_and_nothing_else_moves_them() {
        use std::time::{Instant, SystemTime};

        let (wall, steady) = (SystemTime::now(), Instant::now());
        assert_eq!(SystemTime::now(), wall, "the clock moved by itself");

        super::advance(Duration::from_secs(90));

        assert_eq!(
            SystemTime::now().duration_since(wall).unwrap(),
            Duration::from_secs(90)
        );
        assert_eq!(steady.elapsed(), Duration::from_secs(90));
    }

    #[cfg(all(target_arch = "wasm32", target_os = "wasi"))]
    #[test]
    fn every_store_a_test_makes_is_its_one_store() {
        let mut store = super::store();
        assert_eq!(store.get::<u32>("scores", "ada"), Ok(None));
        store.set("scores", "ada", &3).unwrap();
        assert_eq!(super::store().get::<u32>("scores", "ada"), Ok(Some(3)));
    }

    /// A profile a test makes is answered as the document the platform would send, which the
    /// actor reads back as that same profile, any handle included.
    #[test]
    fn a_profile_a_test_makes_reaches_the_actor_as_itself() {
        use super::{Reply, profile};

        for handle in ["ada-l", "Not A Handle!"] {
            let made = profile(handle);
            let reply = Reply::found(&made);
            assert_eq!(
                reply,
                Reply::found(&serde_json::json!({ "handle": handle }))
            );
            assert_eq!(
                crate::profiles::reply(&reply.kind, &reply.payload),
                Ok(made)
            );
        }
    }

    #[test]
    fn every_refusal_name_reads_as_its_own_and_an_unknown_one_is_passed_through() {
        use super::{Undelivered, undelivered};
        use serde_json::json;

        assert_eq!(undelivered(&json!("Crowded")), Undelivered::Crowded);
        assert_eq!(undelivered(&json!("Busy")), Undelivered::Busy);
        assert_eq!(undelivered(&json!("Stopped")), Undelivered::Stopped);
        assert_eq!(undelivered(&json!("Broken")), Undelivered::Broken);
        assert_eq!(
            undelivered(&json!("Evaporated")),
            Undelivered::Other("Evaporated".to_owned())
        );
    }

    /// Each answer the runtime gives a test's `send` reads as the page's `send` would settle: taken,
    /// refused with the reason, did not run with the SDK's sentence, or crashed; and one with no
    /// answer as what never reached the actor.
    #[test]
    fn every_answer_reads_as_a_page_hears_it() {
        use super::{Undelivered, answered};
        use serde_json::json;

        let taken = answered(&json!({ "answer": { "outcome": "Taken" } })).unwrap();
        assert_eq!(taken.refusal::<String>(), None);
        // The string "no", as the SDK writes it.
        let refused = json!({ "answer": { "outcome": "Refused", "reason": [0xa2, b'n', b'o'] } });
        let refused = answered(&refused).unwrap();
        assert_eq!(refused.refusal::<String>().as_deref(), Some("no"));
        let not_run = json!({
            "answer": { "outcome": "Failed", "sentence": "this actor has ended: closed" },
        });
        assert_eq!(
            answered(&not_run).unwrap_err(),
            Undelivered::NotRun("this actor has ended: closed".to_owned())
        );
        let crashed = json!({ "answer": { "outcome": "Failed" } });
        assert_eq!(answered(&crashed).unwrap_err(), Undelivered::Failed);
        assert_eq!(
            answered(&json!({ "undelivered": "Broken" })).unwrap_err(),
            Undelivered::Broken
        );
    }

    /// An answer with neither the actor's answer nor why there is none is the runtime and the SDK
    /// disagreeing, not a command taken.
    #[test]
    #[should_panic(expected = "holds neither an answer nor why there is none")]
    fn an_answer_with_neither_panics_saying_the_runtime_disagrees() {
        let _ = super::answered(&serde_json::json!({}));
    }

    #[cfg(not(all(target_arch = "wasm32", target_os = "wasi")))]
    #[test]
    #[should_panic(expected = "jamfox:test.store exists only in a test that jamfox exec runs")]
    fn outside_jamfox_exec_making_a_store_panics_saying_so() {
        let _ = super::store();
    }

    #[cfg(not(all(target_arch = "wasm32", target_os = "wasi")))]
    #[test]
    #[should_panic(expected = "jamfox:test.advance exists only in a test that jamfox exec runs")]
    fn outside_jamfox_exec_advancing_panics_saying_so() {
        super::advance(Duration::from_secs(1));
    }
}
