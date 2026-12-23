//! What handlers act with: [`Ctx`], the [`Setup`] that `start` and `resume` get, which is a `Ctx`
//! too, and the [`Pending`] command that `on_command` either accepts or refuses with a [`Refusal`].

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::marker::PhantomData;
use std::ops::Deref;
use std::time::SystemTime;

use serde::Serialize;

use crate::frame::{
    self, ACTOR_SERVICE, ANSWER, ANSWER_LIMIT, Address, CANCEL, Channel, END, FAILED, META_LIMIT,
    Out, Payload, REFUSED, Reader, SET, Start, TIMERS,
};
use crate::persistence::Keep;
use crate::sys::{self, Refused};
use crate::{
    Actor, ActorType, Misuse, Next, PlayerId, Store, Stub, Timer, encoding, kind, profiles,
};

/// What a handler acts with: the clock, the players, messages, timers, the store and the platform.
///
/// Only [`run`](fn@crate::run) makes one, and a handler borrows it for the event it handles.
/// Everything it does lands at the quantum's commit, or not at all.
///
/// `P` says whose it is, and so what it can do. Every handler takes the default, `&mut Ctx`, which
/// can send and ask. `start` and `resume` take a [`Setup`], which is `Ctx<Starting>`, and cannot. A
/// function generic over `P` takes either, and can do what both can.
pub struct Ctx<P = Handling> {
    store: Store,
    channel: Channel,
    /// The instant stamped on the event being handled.
    event_time: SystemTime,
    /// Everyone connected as of the event being handled.
    players: BTreeSet<PlayerId>,
    /// The timers this batch has set, at the instant the runtime will hold, or taken down (`None`),
    /// by name, the latter including each timer whose firing it has handled and left alone, which
    /// the commit takes down. A read looks here before the store, so that a batch reads its own
    /// changes, and a firing whose name is here is one the batch has overtaken. Cleared when a new
    /// batch begins, and kept across a part way commit, since its batch goes on.
    overlay: BTreeMap<String, Option<u64>>,
    /// The name of the timer whose firing `on_timer` is handling, while it is.
    firing: Option<String>,
    /// What the firing's handler last did to its own timer, held back until it returns
    /// [`Next::Done`]: `Some(at)` set, `None` cancelled. A part way commit that told the runtime
    /// would settle the firing, so that a crash in a later part would not hand it over again and
    /// the rest of the work would wait for the timer's next firing, or never come. Each part way
    /// commit keeps it in the store instead, in [`HELD`], so that the instance a crash in a later
    /// part leads to holds it again when the firing is handed over.
    held: Option<Option<u64>>,
    /// Whether [`HELD`] may hold a row this instance has not read: one an earlier instance's part
    /// way commit left when a later part crashed. The first firing reads it, and deletes it with
    /// its last commit, and a crash discards the instance, so from then on this instance knows the
    /// row is not there unless it writes it.
    held_unread: bool,
    /// Whether the actor has ended itself in this batch.
    ended: bool,
    /// Whose `Ctx` this is, which is in the type alone.
    kind: PhantomData<P>,
}

impl<P> Ctx<P> {
    /// A `Ctx` for the instance whose start is `start`, before it has a state.
    pub(crate) fn new(channel: Channel, start: Start) -> Ctx<P> {
        Ctx {
            store: Store::new(),
            channel,
            event_time: start.at,
            players: start.players,
            overlay: BTreeMap::new(),
            firing: None,
            held: None,
            held_unread: true,
            ended: false,
            kind: PhantomData,
        }
    }

    /// This `Ctx`, as `Q`'s: the [`Setup`], as the handlers' once the state exists.
    pub(crate) fn into_kind<Q>(self) -> Ctx<Q> {
        let Ctx {
            store,
            channel,
            event_time,
            players,
            overlay,
            firing,
            held,
            held_unread,
            ended,
            kind: _,
        } = self;
        Ctx {
            store,
            channel,
            event_time,
            players,
            overlay,
            firing,
            held,
            held_unread,
            ended,
            kind: PhantomData,
        }
    }

    /// Takes back everything this quantum has pushed and set so far: its frames, timers among
    /// them, which the runtime reads only at the `wait` that ends the quantum, and the timers'
    /// changes the batch reads back. Its store writes are not taken back, since each reached the
    /// runtime when it was made.
    pub(crate) fn discard(&mut self) {
        self.channel.discard();
        self.overlay.clear();
    }

    /// The quantum's instant, which is what `SystemTime::now()` reads too: fixed for the whole
    /// quantum, and never earlier than the last quantum's.
    pub fn now(&self) -> SystemTime {
        // The runtime answers the clock with the quantum's instant, so this needs no copy of its
        // own.
        SystemTime::now()
    }

    /// The instant stamped on the event being handled: when the runtime took a command, a connect
    /// or a disconnect; the instant a timer was set for, which is `timer.at`; and for a profile,
    /// when the platform's reply was queued for the actor, which may be well before the quantum
    /// that hands it over. In `start` and `resume` it is the instant stamped on the start: the
    /// instant the instance's clock starts at.
    pub fn event_time(&self) -> SystemTime {
        self.event_time
    }

    /// Everyone connected as of the event being handled, sorted bytewise. In
    /// [`on_connect`](Actor::on_connect) it includes the newcomer, and in
    /// [`on_disconnect`](Actor::on_disconnect) it no longer includes the leaver. In `start` and
    /// `resume` it is everyone the actor had been told of when the start was handed over: an
    /// actor's first start finds nobody, because every connect is still queued behind it.
    pub fn players(&self) -> Vec<PlayerId> {
        self.players.iter().cloned().collect()
    }

    /// Puts timer `name` at `at`, replacing any instant it stood at. An instant at or before now
    /// fires at the clock's next instant, in a later batch. See [`Actor::on_timer`].
    ///
    /// ```no_run
    /// # use jamfox::Setup;
    /// # use std::time::Duration;
    /// # fn arm(setup: &mut Setup) {
    /// let d = Duration::from_secs(10);
    /// setup.set_timer("t", setup.now() + d);
    /// # }
    /// ```
    pub fn set_timer(&mut self, name: &str, at: SystemTime) {
        let at = frame::ns(at);
        self.change_timer(name, Some(at));
    }

    /// Takes timer `name` down, and says whether one stood, counting this batch's own changes.
    pub fn cancel_timer(&mut self, name: &str) -> bool {
        let stood = self.timer(name).is_some();
        self.change_timer(name, None);
        stood
    }

    /// Sets timer `name` at `at`, or cancels it with `None`: at once, or, for the timer whose
    /// firing is being handled, when its handler returns [`Next::Done`]. Either way the batch
    /// reads it as changed from now on.
    fn change_timer(&mut self, name: &str, at: Option<u64>) {
        if self.firing.as_deref() == Some(name) {
            self.held = Some(at);
        } else {
            self.tell_timer(name, at);
        }
        self.overlay.insert(name.to_owned(), at);
    }

    /// A `Set` or a `Cancel` of timer `name` to `jamfox/timers`.
    fn tell_timer(&mut self, name: &str, at: Option<u64>) {
        match at {
            Some(at) => {
                let payload = Payload::default().text(name).u64(at).into_bytes();
                self.tell_timers(SET, &payload);
            }
            None => {
                let payload = Payload::default().text(name).into_bytes();
                self.tell_timers(CANCEL, &payload);
            }
        }
    }

    /// Ends this actor when the quantum commits; a quantum that crashes ends nothing. It handles
    /// what was queued for it before then, and nothing that reaches it after, which waits for its
    /// key's next life. Its timers stop, every page's stub to it closes for good, saying "this
    /// actor has ended", and what it sent is still delivered; then it is deleted, its file, its
    /// group and its archive with it, and the next contact with its key makes a fresh actor, as the
    /// first did. A match that is over, say, ends itself once it has told the lobby.
    pub fn end(&mut self) {
        self.ended = true;
        self.channel.push(&Out {
            to: &[Address::jamfox(ACTOR_SERVICE)],
            kind: END,
            meta: &[],
            payload: &[],
        });
    }

    /// The instant timer `name` stands at, counting this batch's own changes: the instant it was
    /// set for, never one a retry moved it to. A [`resume`](Actor::resume) that arms a timer a new
    /// version needs guards it with `if setup.timer(name).is_none()`.
    pub fn timer(&self, name: &str) -> Option<SystemTime> {
        let at = match self.overlay.get(name) {
            Some(changed) => *changed,
            None => sys::timer(name),
        };
        at.map(frame::time)
    }

    /// Every timer that stands, with its instant, sorted by name, counting this batch's own
    /// changes.
    pub fn timers(&self) -> Vec<(String, SystemTime)> {
        overlaid(sys::timers(), &self.overlay)
            .into_iter()
            .map(|(name, at)| (name, frame::time(at)))
            .collect()
    }

    /// The store, for reading.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// The store, for reading and writing.
    pub fn store_mut(&mut self) -> &mut Store {
        &mut self.store
    }

    /// A `Set` or a `Cancel` to `jamfox/timers`, which the runtime applies as it reads the outbox
    /// and replies nothing to.
    fn tell_timers(&mut self, kind: &str, payload: &[u8]) {
        self.channel.push(&Out {
            to: &[Address::jamfox(TIMERS)],
            kind,
            meta: &[],
            payload,
        });
    }

    /// Ends the quantum, which commits it, and returns the next batch, of at most `max` messages.
    pub(crate) fn next(&mut self, max: u32) -> Vec<Result<frame::Message, String>> {
        flush_stdout();
        let messages = self.channel.next(max);
        self.overlay.clear();
        messages
    }

    /// The event about to be handled was stamped `at`.
    pub(crate) fn handling(&mut self, at: SystemTime) {
        self.event_time = at;
    }

    /// The message at `index` of the batch, from 0, is about to be handled: every one before it
    /// has been, which a commit part way tells the runtime.
    pub(crate) fn dispatching(&mut self, index: usize) {
        // A batch is held in a wasm32 instance's memory, so its count fits in a u32.
        self.channel.handling(index as u32);
    }

    /// `player` connected.
    pub(crate) fn connected(&mut self, player: PlayerId) {
        self.players.insert(player);
    }

    /// `player` left.
    pub(crate) fn disconnected(&mut self, player: &PlayerId) {
        self.players.remove(player);
    }

    /// Refuses the frame being handled, a player's command or another actor's message, for
    /// `reason`, encoded: the game's own code said no. The runtime keeps the reason with the
    /// command, answers the page's `send` with it, or tells the sending actor, and answers the
    /// same command sent again with it too.
    ///
    /// A reason past the 4 KiB the runtime keeps would fault the quantum, so it is replaced by a
    /// sentence of the SDK's saying so, and a line on stderr says what the reason was. A refusal
    /// has no caller to hand an error to: it is the handler's return value, and the command is
    /// refused either way.
    pub(crate) fn refuse(&mut self, reason: &[u8]) {
        if reason.len() <= ANSWER_LIMIT {
            return self.answer(REFUSED, reason);
        }
        eprintln!(
            "jamfox: a reason this was refused for is {} bytes, more than the {ANSWER_LIMIT} \
             (4 KiB) a refusal may carry, so it is refused with a sentence saying so in its place; \
             refuse with a shorter reason",
            reason.len()
        );
        let sentence = format!(
            "the reason this was refused for was {} bytes, too big to send",
            reason.len()
        );
        self.answer(REFUSED, &encoding::sentence(&sentence));
    }

    /// Answers the frame being handled as one that did not run, `sentence` saying why, for a person
    /// to read: what the SDK says of a command it could not read, or of one that reached an actor
    /// that has ended. Its page's `send` fails with the sentence, and a sending actor hears it in
    /// `on_unhandled`. A sentence past what an answer may carry is cut short there.
    pub(crate) fn fail(&mut self, sentence: &str) {
        let mut end = sentence.len().min(ANSWER_LIMIT);
        while !sentence.is_char_boundary(end) {
            end -= 1;
        }
        self.answer(FAILED, &sentence.as_bytes()[..end]);
    }

    /// An `Answer` to `jamfox/actor` for the frame being handled, named by its place in the batch:
    /// with no meta, which the runtime does not read.
    fn answer(&mut self, outcome: &str, bytes: &[u8]) {
        let payload = Payload::default()
            .u64(self.channel.frame().into())
            .text(outcome)
            .bytes(bytes)
            .into_bytes();
        self.channel.push(&Out {
            to: &[Address::jamfox(ACTOR_SERVICE)],
            kind: ANSWER,
            meta: &[],
            payload: &payload,
        });
    }
}

/// What only the handlers' `Ctx` can do: send and ask, which a player would see.
impl Ctx {
    /// Hands a timer's firing to `on_timer`, unless this batch has set or cancelled its name, for
    /// as many parts as the handler asks: between two, `kept` keeps the state and the quantum
    /// commits part way, keeping with it the handler's change to its own timer, which is told only
    /// once the handler is done. Then the batch reads the timer as gone, unless the handler set or
    /// cancelled it.
    pub(crate) fn fire<A: Actor>(
        &mut self,
        state: &mut A,
        timer: Timer,
        kept: &mut <A::Persistence as Keep<A>>::Kept,
    ) {
        // An earlier event of this batch set or cancelled the timer, which stands over a firing
        // the runtime read for the batch before that event ran: a timer set again fires again
        // later.
        if self.overlay.contains_key(&timer.name) {
            return;
        }
        let name = timer.name.clone();
        let set_for = frame::ns(timer.at);
        self.firing = Some(name.clone());
        // A part way commit of an earlier instance kept what the handler had done to its own timer
        // when a later part crashed; the handler reads its timer as it left it. A row of another
        // firing's is stale, its timer set again or cancelled after that crash, before the firing
        // was handed over again, and it goes with this firing's last commit.
        let row = if self.held_unread {
            sys::get(HELD, HELD_KEY)
        } else {
            None
        };
        self.held_unread = false;
        if let Some(at) = row.as_deref().and_then(|row| held_for(row, &name, set_for)) {
            self.held = Some(at);
            self.overlay.insert(name.clone(), at);
        }
        let mut stored = row.is_some();
        loop {
            match state.on_timer(self, timer.clone()) {
                Next::Done => break,
                // What follows an end reaches nothing, so there is no later part to run.
                Next::Again if self.ended => {
                    eprintln!(
                        "jamfox: on_timer for {name:?} returned Next::Again after the actor ended \
                         itself, so the rest is not run"
                    );
                    break;
                }
                Next::Again => {
                    <A::Persistence as Keep<A>>::keep(kept, state);
                    if let Some(at) = self.held {
                        keep_held(&name, set_for, at);
                        stored = true;
                    }
                    flush_stdout();
                    // The firing is not finished, so a crash from here on hands it over again,
                    // and the handler carries on from what this commit kept.
                    self.channel.commit_part_way();
                }
            }
        }
        self.firing = None;
        if let Some(at) = self.held.take() {
            self.tell_timer(&name, at);
        }
        // The change is told now, in the commit that finishes the firing, so the row goes with it.
        if stored {
            sys::delete(HELD, HELD_KEY);
        }
        // The commit takes a handed firing's timer down unless the batch set or cancelled its
        // name first, so the rest of the batch reads it as gone, as the store will have it, and
        // there is nothing to write.
        self.overlay.entry(name).or_insert(None);
    }

    /// Sends `message` to `to`, connected or not.
    ///
    /// Its kind is the name of the struct or enum variant `message` is, as serde names it, and its
    /// payload the value's content as MessagePack; a unit struct or a unit variant sends an empty
    /// map.
    ///
    /// What a quantum sends waits in the runtime for its commit, and a quantum may hold at most
    /// 65,536 messages and requests, of 64 MiB in all, each player a message goes to counting as a
    /// message of its own, with its address, kind and payload: the runtime ends one that sends past
    /// either as a crash, saying to send less or to commit part way with `wait(0)`. In this SDK a
    /// timer's handler with more to send commits part way by returning [`Next::Again`], which is
    /// that `wait(0)`, and sends the rest in the next part; any other handler sends less, or
    /// leaves the rest to a timer.
    ///
    /// A message to a player is bounded as a command is: a kind of at most 256 bytes and a payload
    /// of at most 64 KiB. A larger one is not sent, and this returns [`Misuse`] for it, rather than
    /// sending it for the server to drop; as it does, sending nothing, for a value with no name to
    /// be its kind (a number, a string, a `Vec`, a map, a tuple, an `Option`, a
    /// `serde_json::Value`), a kind that is empty, and content that cannot be written, such as a
    /// value whose own `Serialize` fails. A message that is small by construction may `expect` it;
    /// one that grows, such as a view of everything, has a smaller thing to send in its place, or
    /// is sent in parts:
    ///
    /// ```no_run
    /// # use jamfox::{Ctx, PlayerId};
    /// # use serde::Serialize;
    /// #[derive(Serialize)]
    /// struct Welcome { value: i64, players: Vec<PlayerId> }
    ///
    /// #[derive(Serialize)]
    /// struct Value { value: i64 }
    ///
    /// fn welcome(ctx: &mut Ctx, player: PlayerId, value: i64) {
    ///     // The list of players grows with the world, so the welcome may be too big to send: the
    ///     // player then hears the value alone, which is a number and cannot be.
    ///     if let Err(misuse) = ctx.send(&player, Welcome { value, players: ctx.players() }) {
    ///         eprintln!("{misuse}");
    ///         ctx.send(&player, Value { value }).expect("a number is never too big");
    ///     }
    /// }
    /// ```
    #[must_use = "a message that cannot be sent is not sent, and the game decides what to do instead"]
    pub fn send(&mut self, to: &PlayerId, message: impl Serialize) -> Result<(), Misuse> {
        let (kind, payload) = kind::message(&message)?;
        self.channel.push(&Out {
            to: &[Address::player(to)],
            kind,
            meta: &[],
            payload: &payload,
        });
        Ok(())
    }

    /// Sends `message` to the actor `to`, another of this world's, which the message makes if no
    /// stub has, encoded as [`send`](Ctx::send) encodes one to a player: its kind the struct's or
    /// the variant's name, and its payload the content as MessagePack. It reaches the receiver's
    /// [`on_message`](crate::Actor::on_message), decoded as its type's
    /// [`Message`](crate::ActorType::Message).
    ///
    /// It is kept with the commit that sends it, and goes from there at least once, after a
    /// restart included, and runs once at the receiver however often it arrives. Messages to one
    /// actor arrive in the order they were sent. If it never runs, refused by the receiver, not run
    /// by its SDK, or never deliverable, the actor hears of it in
    /// [`on_unhandled`](crate::Actor::on_unhandled).
    /// It is bounded as a command is: a kind of at most 256 bytes and a payload of at most 64 KiB,
    /// and a larger one is not sent, and returns [`Misuse`], as does a message
    /// [`send`](Ctx::send) cannot write, as it says.
    ///
    /// ```no_run
    /// # use jamfox::{Ctx, PlayerId};
    /// # use serde::{Deserialize, Serialize};
    /// #[derive(Serialize, Deserialize)]
    /// enum ToTable { Seat { players: Vec<PlayerId> } }
    ///
    /// jamfox::actor_types! { Table = "table": ToTable, key u64; }
    ///
    /// fn seat(ctx: &mut Ctx, table: u64, players: Vec<PlayerId>) {
    ///     let to = Table::new(table).expect("a number is always a key");
    ///     ctx.send_to(&to, ToTable::Seat { players })
    ///         .expect("a table seats a handful of players");
    /// }
    /// ```
    #[must_use = "a message that cannot be sent is not sent, and the game decides what to do instead"]
    pub fn send_to<T: ActorType>(
        &mut self,
        to: &Stub<T>,
        message: T::Message,
    ) -> Result<(), Misuse> {
        self.send_to_with(to, message, &[])
    }

    /// [`send_to`](Ctx::send_to), with `meta`, bytes of the sender's own that come back with the
    /// message to [`on_unhandled`](crate::Actor::on_unhandled) if it does not run: so that the
    /// sender, which keeps nothing of what it sent, can tell which it was.
    ///
    /// `meta` may be 256 bytes, a message's meta as the platform carries it, and a longer one is
    /// not sent, and returns [`Misuse`].
    #[must_use = "a message that cannot be sent is not sent, and the game decides what to do instead"]
    pub fn send_to_with<T: ActorType>(
        &mut self,
        to: &Stub<T>,
        message: T::Message,
        meta: &[u8],
    ) -> Result<(), Misuse> {
        let (kind, payload) = kind::message(&message)?;
        if meta.len() > META_LIMIT {
            return Err(Misuse::MetaTooBig {
                kind,
                size: meta.len(),
                limit: META_LIMIT,
            });
        }
        self.channel.push(&Out {
            to: &[Address::actor(&to.name())],
            kind,
            meta,
            payload: &payload,
        });
        Ok(())
    }

    /// Sends `message` to everyone in [`players`](Ctx::players), in that order, as
    /// [`send`](Ctx::send) does: in one message to them all, encoded and written once. The runtime
    /// holds a copy for each of them, so it counts towards what a quantum may hold once a player.
    /// With nobody connected it writes nothing. A message too big to send returns [`Misuse`], with
    /// nobody connected too, as does a message [`send`](Ctx::send) cannot write.
    #[must_use = "a message that cannot be sent is not sent, and the game decides what to do instead"]
    pub fn send_all(&mut self, message: impl Serialize) -> Result<(), Misuse> {
        // Encoded before anyone is counted, so that a message that cannot be sent says so with
        // nobody connected too, rather than waiting for the first player to find the bug.
        let (kind, payload) = kind::message(&message)?;
        if self.players.is_empty() {
            return Ok(());
        }
        // The set's order is the ids', and so the addresses', which all begin `player/`.
        let to: Vec<Address<'_>> = self.players.iter().map(|p| Address::player(p)).collect();
        self.channel.push(&Out {
            to: &to,
            kind,
            meta: &[],
            payload: &payload,
        });
        Ok(())
    }

    /// Asks the platform who `player` is. The reply arrives later, in [`Actor::on_profile`],
    /// about `player`, whenever the platform gives it: the runtime puts no deadline on it, though
    /// the platform may give up and reply unavailable. A reply is lost if the server restarts or
    /// the actor moves before it arrives. More than 256 lookups waiting for replies at once are
    /// replied unavailable, saying so, and more than 1,024 are dropped, unreplied: a game that
    /// asks in a loop holds a bounded number.
    pub fn ask_profile(&mut self, player: &PlayerId) {
        profiles::look_up(&mut self.channel, player);
    }
}

/// Where a part way commit keeps the change a firing's handler made to its own timer: a collection
/// of the SDK's own, under the empty key, since only one firing can be part way at a time.
const HELD: &str = "sdk:held";
const HELD_KEY: &str = "";

/// The row that keeps change `at` to the timer `name` whose firing set for `set_for` is part way:
/// the name, the instant and then the change, an instant or nothing for a cancel, in the SDK's own
/// encodings rather than the game's.
fn held_row(name: &str, set_for: u64, at: Option<u64>) -> Vec<u8> {
    let change = at.map(u64::to_le_bytes);
    Payload::default()
        .text(name)
        .u64(set_for)
        .bytes(change.as_ref().map_or(&[], |at| at.as_slice()))
        .into_bytes()
}

/// Keeps change `at` to the timer `name`, whose firing set for `set_for` is part way, until the
/// firing's last commit. A refusal is a crash, since a part way commit that went on without the
/// row would lose the change: the row is the timer's name and two instants, so only a name near
/// the store's limit for a value, which no game needs, is refused.
fn keep_held(name: &str, set_for: u64, at: Option<u64>) {
    match sys::set(HELD, HELD_KEY, &held_row(name, set_for, at)) {
        Ok(()) => {}
        // The SDK holds no copy of the store's limit, which is the runtime's, so the name's size
        // is what it can say.
        Err(Refused::Value) => panic!(
            "jamfox: a timer's name is {} bytes, too long for the store to keep its handler's \
             change to its own timer across a part way commit; give the timer a shorter name",
            name.len()
        ),
        Err(Refused::Name) => panic!(
            "jamfox: the runtime refused {HELD}'s name as too long; the runtime and this SDK \
             disagree about the ABI, so rebuild the game against this runtime"
        ),
        Err(Refused::Other(code)) => panic!(
            "jamfox: the runtime refused to keep a timer's handler's change to its own timer \
             across a part way commit, with code {code}, for a reason this build of the SDK does \
             not know; rebuilding the game against a newer SDK may say more"
        ),
    }
}

/// The change `row` keeps, if it is the firing of `name` set for `set_for`. A row that does not
/// read is stale too: only the SDK writes it, so it is one an SDK of another shape wrote.
fn held_for(row: &[u8], name: &str, set_for: u64) -> Option<Option<u64>> {
    let mut reader = Reader::new(row);
    let of = reader.text("timer's name").ok()?;
    let at = reader.u64("instant").ok()?;
    if of != name || at != set_for {
        return None;
    }
    match reader.bytes("change").ok()? {
        [] => Some(None),
        change => Some(Some(u64::from_le_bytes(change.try_into().ok()?))),
    }
}

/// Flushes stdout before a commit, since what a quantum printed belongs to it.
fn flush_stdout() {
    // A flush that fails has nowhere to report to, and what failed to print is all it loses.
    let _ = io::stdout().flush();
}

/// `stood`, the timers the store holds, with the batch's own changes made to them, sorted by name.
fn overlaid(
    stood: Vec<(String, u64)>,
    overlay: &BTreeMap<String, Option<u64>>,
) -> Vec<(String, u64)> {
    let mut timers: BTreeMap<String, u64> = stood.into_iter().collect();
    for (name, at) in overlay {
        match at {
            Some(at) => timers.insert(name.clone(), *at),
            None => timers.remove(name),
        };
    }
    timers.into_iter().collect()
}

/// What [`Actor::start`] and [`Actor::resume`] act with: a [`Ctx`] that cannot send or ask.
///
/// Both run whenever the platform makes an instance, which players must not notice, so neither can
/// do anything a player would see:
///
/// ```compile_fail,E0599
/// # use jamfox::{PlayerId, Setup};
/// # #[derive(serde::Serialize)] struct Hello;
/// fn greet(setup: &mut Setup, player: &PlayerId) {
///     setup.send(player, Hello);
/// }
/// ```
///
/// ```compile_fail,E0599
/// # use jamfox::Setup;
/// # #[derive(serde::Serialize)] struct Hello;
/// fn greet_everyone(setup: &mut Setup) {
///     setup.send_all(Hello);
/// }
/// ```
///
/// ```compile_fail,E0599
/// # use jamfox::{PlayerId, Setup};
/// fn look_up(setup: &mut Setup, player: &PlayerId) {
///     setup.ask_profile(player);
/// }
/// ```
///
/// Everything else it shares with the handlers' `Ctx`, so a function generic over the `Ctx`'s
/// parameter serves `start`, `resume` and the handlers alike:
///
/// ```no_run
/// use jamfox::{Actor, Ctx, Error, Next, Pending, PlayerId, Refusal, Setup, Snapshot, Timer};
/// use std::time::Duration;
/// # #[derive(serde::Deserialize)] enum Command {}
///
/// fn arm<P>(ctx: &mut Ctx<P>) {
///     if ctx.timer("tick").is_none() {
///         ctx.set_timer("tick", ctx.now() + Duration::from_secs(10));
///     }
/// }
///
/// #[derive(serde::Serialize, serde::Deserialize)]
/// struct Demo;
///
/// jamfox::actor_types! { DemoType = "demo": jamfox::Nothing, key String; }
/// impl Actor for Demo {
///     type Command = Command;
///     type Type = DemoType;
///     type Persistence = Snapshot;
///     fn start(setup: &mut Setup, _: String) -> Result<Self, Error> {
///         arm(setup);
///         Ok(Demo)
///     }
///     fn resume(&mut self, setup: &mut Setup) -> Result<(), Error> {
///         arm(setup);
///         Ok(())
///     }
///     fn on_command(_: Pending<'_, Self>, _: PlayerId, command: Command) -> Result<(), Refusal> {
///         match command {}
///     }
///     fn on_timer(&mut self, ctx: &mut Ctx, timer: Timer) -> Next {
///         // Not arm(ctx): the firing's own timer stands until its handler returns, so arm would
///         // see it and set nothing, and the commit would take it down.
///         timer.repeat(ctx, Duration::from_secs(10)).expect("the period is not zero");
///         Next::Done
///     }
/// }
/// ```
pub type Setup = Ctx<Starting>;

/// Whose a [`Setup`] is: `start`'s and `resume`'s, as against a handler's. It is only ever a type
/// parameter of [`Ctx`].
pub enum Starting {}

/// Whose the default [`Ctx`] is: the handlers', which can send and ask, as against a [`Setup`]. It
/// is only ever a type parameter of [`Ctx`].
pub enum Handling {}

/// A command not yet accepted: the state and its [`Ctx`], both read-only until
/// [`accept`](Pending::accept).
///
/// Only the SDK makes one, and [`refuse`](Pending::refuse), [`check`](Pending::check) and
/// [`accept`](Pending::accept) each consume it. So a handler either refuses the command or accepts
/// it, and a refused command has changed nothing, because nothing could change before it was
/// accepted:
///
/// ```compile_fail,E0594
/// # use jamfox::{Actor, Error, Manual, Pending, PlayerId, Refusal, Setup};
/// # #[derive(serde::Deserialize)] enum Command {}
/// struct Counter { value: i64 }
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
///
/// fn on_command(state: Pending<'_, Counter>, _: PlayerId, by: i64) -> Result<(), Refusal> {
///     state.value += by; // read-only until accept()
///     Ok(())
/// }
/// ```
///
/// That holds by type, except through interior mutability (`Cell`, `RefCell`, `Mutex`, atomics),
/// which an actor's state should not hold: a [`Snapshot`](crate::Snapshot) actor's state would be
/// saved with a change made that way although the command was then refused.
#[must_use = "this is the command, still waiting: bind it and accept() it to change the state"]
pub struct Pending<'a, A: Actor> {
    state: &'a mut A,
    ctx: &'a mut Ctx,
}

impl<'a, A: Actor> Pending<'a, A> {
    pub(crate) fn new(state: &'a mut A, ctx: &'a mut Ctx) -> Self {
        Pending { state, ctx }
    }

    /// The [`Ctx`], for reading: the clock, the players, the timers and the store. Sending,
    /// setting a timer, asking and writing wait for [`accept`](Pending::accept):
    ///
    /// ```compile_fail,E0596
    /// # use jamfox::{Actor, Error, Manual, Pending, PlayerId, Refusal, Setup};
    /// # #[derive(serde::Deserialize)] enum Command {}
    /// # struct Demo;
    /// # jamfox::actor_types! { DemoType = "demo": jamfox::Nothing, key String; }
    /// # impl Actor for Demo {
    /// #     type Command = Command;
    /// #     type Type = DemoType;
    /// #     type Persistence = Manual;
    /// #     fn start(_: &mut Setup, _: String) -> Result<Self, Error> { Ok(Demo) }
    /// #     fn on_command(_: Pending<'_, Self>, _: PlayerId, c: Command) -> Result<(), Refusal> {
    /// #         match c {}
    /// #     }
    /// # }
    /// # #[derive(serde::Serialize)] struct Hello;
    /// fn on_command(state: Pending<'_, Demo>, player: PlayerId, _: ()) -> Result<(), Refusal> {
    ///     state.ctx().send(&player, Hello);
    ///     Ok(())
    /// }
    /// ```
    ///
    /// ```compile_fail,E0596
    /// # use jamfox::{Actor, Error, Manual, Pending, PlayerId, Refusal, Setup};
    /// # #[derive(serde::Deserialize)] enum Command {}
    /// # struct Demo;
    /// # jamfox::actor_types! { DemoType = "demo": jamfox::Nothing, key String; }
    /// # impl Actor for Demo {
    /// #     type Command = Command;
    /// #     type Type = DemoType;
    /// #     type Persistence = Manual;
    /// #     fn start(_: &mut Setup, _: String) -> Result<Self, Error> { Ok(Demo) }
    /// #     fn on_command(_: Pending<'_, Self>, _: PlayerId, c: Command) -> Result<(), Refusal> {
    /// #         match c {}
    /// #     }
    /// # }
    /// fn on_command(state: Pending<'_, Demo>, player: PlayerId, _: ()) -> Result<(), Refusal> {
    ///     state.ctx().store_mut().set("seen", &player, &true);
    ///     Ok(())
    /// }
    /// ```
    pub fn ctx(&self) -> &Ctx {
        self.ctx
    }

    /// Refuses the command. `reason` is the command's answer: the page's `send` fails with it, as a
    /// value, and a command sent again, after a reconnection say, is answered with it too. A string
    /// is a sentence, and a struct or an enum is structured. serde decides the shape: a unit struct
    /// or `()` is nil, a unit variant a string, a newtype its inner value. For another actor's
    /// message, the sender hears it in [`on_unhandled`](Actor::on_unhandled) as
    /// [`Unhandled::Refused`](crate::Unhandled::Refused).
    ///
    /// Once [`accept`](Pending::accept) has taken the command, it can no longer be refused:
    ///
    /// ```compile_fail,E0382
    /// # use jamfox::{Actor, Error, Manual, Pending, PlayerId, Refusal, Setup};
    /// # #[derive(serde::Deserialize)] enum Command {}
    /// struct Counter { value: i64 }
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
    ///
    /// fn on_command(state: Pending<'_, Counter>, _: PlayerId, by: i64) -> Result<(), Refusal> {
    ///     let (counter, _ctx) = state.accept();
    ///     counter.value += by;
    ///     if counter.value > 10 {
    ///         return Err(state.refuse("the counter is full"));
    ///     }
    ///     Ok(())
    /// }
    /// ```
    ///
    /// A reason is at most 4 KiB, as the runtime keeps it with the command: once the handler
    /// returns, one larger is sent as a sentence of the SDK's saying so, and so is one that cannot
    /// be written; a line on stderr says what went wrong. The command is refused either way, and a
    /// refusal, which is the handler's answer, has no caller to hand an error to.
    pub fn refuse(self, reason: impl Serialize) -> Refusal {
        match encoding::to_bytes(&reason) {
            Ok(reason) => Refusal { reason },
            Err(e) => {
                eprintln!(
                    "jamfox: this was refused with a reason that cannot be written: {e}, so it is \
                     sent with a sentence saying so in its place; refuse with a string, or with a \
                     struct or enum deriving Serialize"
                );
                Refusal {
                    reason: encoding::sentence(
                        "the reason this was refused for could not be written",
                    ),
                }
            }
        }
    }

    /// Gives the `Pending` back when `result` is `Ok`, and refuses with its reason, as
    /// [`refuse`](Pending::refuse), when it is `Err`. Made for `?`:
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
    /// fn on_command(state: Pending<'_, Counter>, _: PlayerId, by: i64) -> Result<(), Refusal> {
    ///     let state = state.check(within("Increment.by", by, 1..=10))?;
    ///     let (counter, _ctx) = state.accept();
    ///     counter.value += by;
    ///     Ok(())
    /// }
    /// ```
    ///
    /// Like [`refuse`](Pending::refuse), it comes before [`accept`](Pending::accept) or not at all:
    ///
    /// ```compile_fail,E0382
    /// # use jamfox::{within, Actor, Error, Manual, Pending, PlayerId, Refusal, Setup};
    /// # #[derive(serde::Deserialize)] enum Command {}
    /// struct Counter { value: i64 }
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
    ///
    /// fn on_command(state: Pending<'_, Counter>, _: PlayerId, by: i64) -> Result<(), Refusal> {
    ///     let (counter, _ctx) = state.accept();
    ///     counter.value += by;
    ///     state.check(within("Counter.value", counter.value, ..=10))?;
    ///     Ok(())
    /// }
    /// ```
    pub fn check(self, result: Result<(), impl Serialize>) -> Result<Self, Refusal> {
        match result {
            Ok(()) => Ok(self),
            Err(reason) => Err(self.refuse(reason)),
        }
    }

    /// Accepts the command: the state and its [`Ctx`], to change. The command can no longer be
    /// refused.
    pub fn accept(self) -> (&'a mut A, &'a mut Ctx) {
        (self.state, self.ctx)
    }
}

impl<A: Actor> Deref for Pending<'_, A> {
    type Target = A;

    /// The state, read-only.
    fn deref(&self) -> &A {
        self.state
    }
}

/// A command refused, with its reason encoded, for [`Actor::on_command`] to return as
/// `Err`.
///
/// Only [`Pending::refuse`] and [`Pending::check`] make one, so only a command not yet accepted
/// can be refused:
///
/// ```compile_fail,E0451
/// # use jamfox::{Actor, Error, Manual, Pending, PlayerId, Refusal, Setup};
/// # #[derive(serde::Deserialize)] enum Command {}
/// # struct Demo;
/// # jamfox::actor_types! { DemoType = "demo": jamfox::Nothing, key String; }
/// # impl Actor for Demo {
/// #     type Command = Command;
/// #     type Type = DemoType;
/// #     type Persistence = Manual;
/// #     fn start(_: &mut Setup, _: String) -> Result<Self, Error> { Ok(Demo) }
/// #     fn on_command(_: Pending<'_, Self>, _: PlayerId, c: Command) -> Result<(), Refusal> {
/// #         match c {}
/// #     }
/// # }
/// fn on_command(state: Pending<'_, Demo>, _: PlayerId, _: ()) -> Result<(), Refusal> {
///     let _ = state.accept();
///     Err(Refusal { reason: b"too late".to_vec() })
/// }
/// ```
///
/// A refusal belongs to the command that made it. One kept from an earlier command and returned
/// after a later command's `accept()` would refuse a command that has changed the state.
#[must_use = "return it as Err(..) from on_command to refuse the command"]
pub struct Refusal {
    pub(crate) reason: Vec<u8>,
}

#[cfg(test)]
impl<P> Ctx<P> {
    /// A `Ctx` whose buffers no runtime holds, for tests of what handlers write. Nobody is
    /// connected, and no part way commit was left behind.
    pub(crate) fn unattached() -> Ctx<P> {
        let start = Start {
            at: std::time::UNIX_EPOCH,
            players: BTreeSet::new(),
            me: String::new(),
        };
        Ctx {
            held_unread: false,
            ..Ctx::new(Channel::unattached(), start)
        }
    }

    /// The outbox's frames so far.
    pub(crate) fn written(&mut self) -> Vec<u8> {
        self.channel.written()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde::Serialize;

    use super::*;
    use crate::{Error, Manual, PlayerId};

    struct Counter {
        value: i64,
    }

    crate::actor_types! { CounterType = "demo": crate::Nothing, key String; }
    impl Actor for Counter {
        type Command = ();
        type Type = CounterType;
        type Persistence = Manual;

        fn start(_: &mut crate::Setup, _: String) -> Result<Self, Error> {
            Ok(Counter { value: 0 })
        }

        fn on_command(_: Pending<'_, Self>, _: PlayerId, (): ()) -> Result<(), Refusal> {
            Ok(())
        }
    }

    fn refused(refusal: Result<Pending<'_, Counter>, Refusal>) -> String {
        match refusal {
            Ok(_) => panic!("expected a refusal"),
            // As JSON writes it, which is how a reason is said on stderr.
            Err(refusal) => crate::Reason::new(refusal.reason).to_string(),
        }
    }

    #[derive(Serialize, serde::Deserialize)]
    enum ToTable {
        Seat { n: u32 },
    }

    crate::actor_types! { Table = "table": ToTable, key String; }

    /// A message to another actor carries the caller's meta as it is, all 256 bytes of it, so that
    /// the notice that carries the meta back, if the message does not run, says which it was.
    #[test]
    fn a_message_to_an_actor_carries_the_callers_meta() {
        let mut ctx: Ctx = Ctx::unattached();
        ctx.send_to_with(&Table::new("7").unwrap(), ToTable::Seat { n: 2 }, &[1; 256])
            .unwrap();

        let written = Out {
            to: &[Address::actor("table.7")],
            kind: "Seat",
            meta: &[1; 256],
            // fixmap of 1: "n" → 2
            payload: b"\x81\xa1n\x02",
        }
        .encode();
        assert_eq!(ctx.written(), written);
    }

    #[test]
    fn a_meta_longer_than_a_message_may_carry_is_too_big_and_nothing_is_sent() {
        let mut ctx: Ctx = Ctx::unattached();
        let misuse = ctx
            .send_to_with(&Table::new("7").unwrap(), ToTable::Seat { n: 2 }, &[0; 257])
            .unwrap_err();
        assert_eq!(
            misuse,
            Misuse::MetaTooBig {
                kind: "Seat",
                size: 257,
                limit: 256
            }
        );
        assert_eq!(
            misuse.to_string(),
            "a Seat's meta is 257 bytes, 1 more than the 256 it may be"
        );
        assert!(ctx.written().is_empty());
    }

    #[test]
    fn a_message_too_big_to_send_is_too_big_and_nothing_is_sent() {
        #[derive(Serialize)]
        struct Blob(String);

        let mut ctx: Ctx = Ctx::unattached();
        let bob = PlayerId::new("bob".to_owned()).unwrap();
        ctx.connected(bob.clone());
        // A str 16's marker and length, and the string: one byte more than a message may carry.
        let blob = || Blob("a".repeat(crate::PAYLOAD_LIMIT - 2));
        let misuse = Misuse::PayloadTooBig {
            kind: "Blob",
            size: crate::PAYLOAD_LIMIT + 1,
            limit: crate::PAYLOAD_LIMIT,
        };
        assert_eq!(ctx.send(&bob, blob()), Err(misuse.clone()));
        assert_eq!(ctx.send_all(blob()), Err(misuse));
        assert!(ctx.written().is_empty());
    }

    /// A refusal is the frame's answer, which names the frame by its place in the batch and
    /// carries the reason as it is, up to the 4 KiB the runtime keeps of one.
    #[test]
    fn a_reason_as_large_as_an_answer_may_carry_is_sent_as_it_is() {
        let reason = vec![0xc0; ANSWER_LIMIT];
        let mut ctx: Ctx = Ctx::unattached();
        ctx.dispatching(3);
        ctx.refuse(&reason);
        assert_eq!(ctx.written(), frame::answer(3, REFUSED, &reason));
    }

    /// A reason one byte past what an answer may carry is sent as a sentence saying so, rather
    /// than faulting the quantum, or crashing the handler, which has no caller to hand an error
    /// to.
    #[test]
    fn a_reason_larger_than_an_answer_may_carry_is_replaced_by_a_sentence() {
        let reason = vec![0xc0; ANSWER_LIMIT + 1];
        let mut ctx: Ctx = Ctx::unattached();
        ctx.refuse(&reason);
        let sentence =
            encoding::sentence("the reason this was refused for was 4097 bytes, too big to send");
        assert_eq!(ctx.written(), frame::answer(0, REFUSED, &sentence));
    }

    /// The SDK's own sentence for a frame that did not run is cut short at what an answer may
    /// carry, and never inside a character.
    #[test]
    fn a_failure_is_its_sentence_cut_short_at_what_an_answer_may_carry() {
        let mut ctx: Ctx = Ctx::unattached();
        ctx.fail("this actor has ended");
        assert_eq!(
            ctx.written(),
            frame::answer(0, FAILED, b"this actor has ended")
        );

        // A three-byte character straddles the limit, so the sentence ends before it.
        let long = format!("{}\u{2026}", "x".repeat(ANSWER_LIMIT - 1));
        let mut ctx: Ctx = Ctx::unattached();
        ctx.fail(&long);
        let cut = "x".repeat(ANSWER_LIMIT - 1);
        assert_eq!(ctx.written(), frame::answer(0, FAILED, cut.as_bytes()));
    }

    #[test]
    fn a_string_reason_is_a_string() {
        let (mut state, mut ctx) = (Counter { value: 0 }, Ctx::unattached());
        let refusal = Pending::new(&mut state, &mut ctx).refuse("the board is full");
        assert_eq!(refusal.reason, b"\xb1the board is full");
    }

    #[test]
    fn a_struct_reason_is_a_map_of_its_fields() {
        #[derive(Serialize)]
        struct Illegal {
            from: &'static str,
            to: &'static str,
            reason: &'static str,
        }

        let (mut state, mut ctx) = (Counter { value: 0 }, Ctx::unattached());
        let refusal = Pending::new(&mut state, &mut ctx).refuse(Illegal {
            from: "e7",
            to: "e5",
            reason: "it is not your move",
        });
        assert_eq!(
            refusal.reason,
            b"\x83\xa4from\xa2e7\xa2to\xa2e5\xa6reason\xb3it is not your move"
        );
    }

    /// A unit struct is nil, as `()` is, so a page reads either as `null`.
    #[test]
    fn a_unit_reason_is_nil() {
        #[derive(Serialize)]
        struct Nope;

        let (mut state, mut ctx) = (Counter { value: 0 }, Ctx::unattached());
        assert_eq!(
            Pending::new(&mut state, &mut ctx).refuse(Nope).reason,
            b"\xc0"
        );
        assert_eq!(
            Pending::new(&mut state, &mut ctx).refuse(()).reason,
            b"\xc0"
        );
    }

    #[test]
    fn a_reason_that_cannot_be_written_is_replaced_by_a_sentence_saying_so() {
        /// A reason whose own Serialize fails.
        struct Unwritable;

        impl Serialize for Unwritable {
            fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("it is not ready"))
            }
        }

        let (mut state, mut ctx) = (Counter { value: 0 }, Ctx::unattached());
        let refusal = Pending::new(&mut state, &mut ctx).refuse(Unwritable);
        assert_eq!(
            refusal.reason,
            encoding::sentence("the reason this was refused for could not be written")
        );
    }

    #[test]
    fn check_gives_the_command_back_when_ok_and_refuses_with_the_reason_otherwise() {
        let (mut state, mut ctx) = (Counter { value: 0 }, Ctx::unattached());
        let pending = Pending::new(&mut state, &mut ctx);
        let Ok(pending) = pending.check(Ok::<(), &str>(())) else {
            panic!("an Ok refuses nothing")
        };
        let (counter, _) = pending.accept();
        counter.value += 1;
        assert_eq!(state.value, 1);

        let pending = Pending::new(&mut state, &mut ctx);
        assert_eq!(
            refused(pending.check(crate::within("Increment.by", 0, 1..=10))),
            r#""Increment.by is 0, below its minimum of 1""#
        );
        assert_eq!(state.value, 1);
    }

    #[test]
    fn the_timers_read_are_those_stored_with_the_batchs_own_changes() {
        let stood = vec![
            ("a".to_owned(), 1),
            ("b".to_owned(), 2),
            ("c".to_owned(), 3),
        ];
        let overlay = BTreeMap::from([
            ("b".to_owned(), None),
            ("c".to_owned(), Some(30)),
            ("d".to_owned(), Some(4)),
            ("e".to_owned(), None),
        ]);
        assert_eq!(
            overlaid(stood, &overlay),
            [
                ("a".to_owned(), 1),
                ("c".to_owned(), 30),
                ("d".to_owned(), 4)
            ]
        );
    }

    #[test]
    fn a_timer_set_or_cancelled_reads_back_from_the_batch() {
        let mut ctx: Ctx = Ctx::unattached();
        ctx.set_timer("t", frame::time(5));
        assert_eq!(ctx.timer("t"), Some(frame::time(5)));
        // Read from the batch: nothing reaches the runtime, which would read the store.
        assert!(ctx.cancel_timer("t"));
        assert_eq!(ctx.timer("t"), None);
        assert!(!ctx.cancel_timer("t"));
        let to_timers = |kind, payload: &[u8]| {
            Out {
                to: &[Address::jamfox(TIMERS)],
                kind,
                meta: &[],
                payload,
            }
            .encode()
        };
        let set = Payload::default().text("t").u64(5).into_bytes();
        let cancel = Payload::default().text("t").into_bytes();
        assert_eq!(
            ctx.written(),
            [
                to_timers(SET, &set),
                to_timers(CANCEL, &cancel),
                to_timers(CANCEL, &cancel),
            ]
            .concat()
        );
    }

    #[test]
    fn a_discard_takes_back_the_frames_and_timers_pushed_so_far() {
        let mut ctx: Ctx = Ctx::unattached();
        ctx.set_timer("t", frame::time(5));
        ctx.end();
        ctx.discard();
        assert!(ctx.written().is_empty());
        assert!(ctx.overlay.is_empty());
        // What is pushed after it is written as it would have been into a fresh outbox.
        ctx.end();
        let end = Out {
            to: &[Address::jamfox(ACTOR_SERVICE)],
            kind: END,
            meta: &[],
            payload: &[],
        }
        .encode();
        assert_eq!(ctx.written(), end);
    }

    #[test]
    fn a_held_change_reads_back_for_its_own_firing_alone() {
        let set = held_row("tick", 5, Some(15));
        let cancel = held_row("tick", 5, None);
        assert_eq!(held_for(&set, "tick", 5), Some(Some(15)));
        assert_eq!(held_for(&cancel, "tick", 5), Some(None));
        assert_eq!(
            held_for(&set, "tick", 6),
            None,
            "a firing set for another instant"
        );
        assert_eq!(held_for(&set, "tock", 5), None, "another timer's firing");
        assert_eq!(
            held_for(&set[..set.len() - 1], "tick", 5),
            None,
            "a row cut short"
        );
    }

    #[test]
    fn a_message_goes_to_everyone_connected_in_order_encoded_once() {
        #[derive(Serialize)]
        struct Tick {
            count: u64,
        }

        let mut ctx: Ctx = Ctx::unattached();
        ctx.send_all(Tick { count: 0 }).unwrap();
        assert!(ctx.written().is_empty(), "nobody is connected");
        for player in ["bob", "alice"] {
            ctx.connected(PlayerId::new(player.to_owned()).unwrap());
        }
        ctx.send_all(Tick { count: 1 }).unwrap();
        let tick = Out {
            to: &[Address::player("alice"), Address::player("bob")],
            kind: "Tick",
            meta: &[],
            // fixmap of 1: "count" → 1
            payload: b"\x81\xa5count\x01",
        };
        assert_eq!(ctx.written(), tick.encode());
    }

    #[test]
    fn a_message_that_cannot_be_sent_is_misuse_with_nobody_connected() {
        let mut ctx: Ctx = Ctx::unattached();
        assert_eq!(ctx.send_all(5), Err(Misuse::NoKind { what: "a number" }));
        assert!(ctx.written().is_empty());
    }
}
