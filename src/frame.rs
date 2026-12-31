//! The frames: what the runtime hands over in the inbox, what the SDK writes in the outbox, and the
//! channel that carries both. With `sys` and `region`, this module is the ABI.
//!
//! A frame is a `u32` length, then one message, every number little-endian. The runtime's messages
//! and the SDK's differ only in their head: the runtime says whom a message is from and when it
//! entered the actor's queue, and the SDK whom it is to, one address or many.
//!
//! ```text
//! inbox      := text(from) text(kind) u64(at) bytes(meta) bytes(payload)
//! outbox     := list(to) text(kind) bytes(meta) bytes(payload)
//! text(s)    := u32 len, len bytes of UTF-8
//! bytes(b)   := u32 len, len bytes
//! list(l)    := u32 count, then count x bytes(entry), each entry its fields (a text, today)
//! ```
//!
//! An address is a realm, a slash and a name, split at the first slash: `player/<id>` is a player,
//! and `jamfox/<service>` one of the runtime's services. `kind` is the word the recipient routes
//! on. `meta` is bytes a reply or a notice carries back as they were. `payload` is the message
//! itself. A player's is MessagePack, which the runtime carries and never reads; a service's is fields in the
//! encodings above, back to back, which [`Reader`] reads and [`Payload`] writes. A reader reads
//! the fields it knows and passes over whatever follows them, which is a field appended by a
//! runtime newer than this build, as the `jamfox:v0` contract's rules of compatibility allow. A peer is an address: the SDK knows a player's, and passes over any other's.
//! The services this build speaks with, and what each carries:
//!
//! ```text
//! jamfox/stubs   sends  Start: list(peer [bytes(document)]) [text(self)]
//!                       Connect: text(peer) [bytes(document)]   Disconnect: text(peer)
//!                       Undelivered: text(to) text(why) [text(kind)] [bytes(detail)]
//! jamfox/timers  takes  Set: text(name) u64(at)  Cancel: text(name)
//!                sends  Fired: text(name) u64(set_for)
//! jamfox/actor   takes  End   Answer: u64(frame) text(outcome) bytes(bytes)
//! ```
//!
//! A field in square brackets was appended during `v0`, so it may be left out, and it is read with
//! [`Reader::appended_text`] or [`Reader::appended_bytes`]. A player's document, in a `Start`'s
//! entry and in a `Connect`, is the JSON the platform says of them ([`Player`]); the runtime
//! carries it without reading it, and leaves it out only for a peer it was given none for.
//!
//! The rest of the SDK speaks in [`Message`]s and [`Out`]s, and never sees a length or a buffer.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::player::{self, ID_LIMIT};
use crate::region::{Buffers, Region};
use crate::sys;
use crate::{Player, PlayerId};

/// The end of every complaint about something the runtime handed over that this build cannot have
/// asked for.
pub(crate) const REBUILD: &str =
    "the runtime and this SDK disagree about the ABI, so rebuild the game against this runtime";

/// The end of the complaint about a player who arrives with no document, which a runtime from
/// before documents sends every player as: rebuilding the game changes nothing there.
pub(crate) const NO_DOCUMENT: &str = "the runtime running this actor is older than its SDK and \
     tells it nothing of who a player is, so no player reaches the game; update the jamfox \
     command to its latest release";

/// The realm of the runtime's own services.
pub(crate) const JAMFOX: &str = "jamfox";
/// The realm of the players.
pub(crate) const PLAYER: &str = "player";
/// The realm of the actors.
pub(crate) const ACTOR: &str = "actor";

/// The service that tells an actor of its instance and its peers, those who hold a stub to it,
/// and the kinds it sends.
pub(crate) const STUBS: &str = "stubs";
pub(crate) const START: &str = "Start";
pub(crate) const CONNECT: &str = "Connect";
pub(crate) const DISCONNECT: &str = "Disconnect";
/// What `jamfox/stubs` says of one of the actor's messages to another actor that did not run:
/// `text(to) text(why) [text(kind)] [bytes(detail)]`, carrying the message's meta. `detail` is
/// what the receiver gave with its answer: the reason when `why` is [`REFUSED`], the sentence when
/// it is [`FAILED`].
pub(crate) const UNDELIVERED: &str = "Undelivered";

/// The service that keeps an actor's timers, the kinds it takes, and the kind it sends when one
/// falls due.
pub(crate) const TIMERS: &str = "timers";
/// The runtime's service an actor ends itself through, and tells what came of a frame of its batch
/// through, and the kinds it takes.
pub(crate) const ACTOR_SERVICE: &str = "actor";
pub(crate) const END: &str = "End";
/// What came of a player's command or another actor's message, the frame at `frame` of the batch:
/// `u64(frame) text(outcome) bytes(bytes)`, its outcome [`REFUSED`] or [`FAILED`]. A frame with no
/// answer was taken.
pub(crate) const ANSWER: &str = "Answer";
/// The longest `bytes` an [`ANSWER`] may carry, 4 KiB: the runtime's limit for a stored value,
/// since it keeps the answer with the command, and it faults an outbox that passes it.
pub(crate) const ANSWER_LIMIT: usize = 4 * 1024;
pub(crate) const SET: &str = "Set";
pub(crate) const CANCEL: &str = "Cancel";
pub(crate) const FIRED: &str = "Fired";

/// The reply a runtime's service gives a request of a kind it does not know, `text(reason)`: from
/// `jamfox/actor`, what a runtime from before [`ANSWER`] answers one with.
pub(crate) const UNAVAILABLE: &str = "Unavailable";

/// The outcome of a frame the game's own code refused, its bytes the reason in the SDK's encoding;
/// and the `why` of an `Undelivered` for one of the actor's messages that its receiver refused.
pub(crate) const REFUSED: &str = "Refused";
/// The outcome of a frame that did not run, its bytes a UTF-8 sentence saying why; and the `why` of
/// an `Undelivered` for a message that did not run, with that sentence, or with none when its
/// receiver crashed on it.
pub(crate) const FAILED: &str = "Failed";

/// The longest meta, in bytes, a message to another actor may carry, 256: what
/// [`Ctx::send_to_with`](crate::Ctx::send_to_with) returns [`Misuse`](crate::Misuse) past, sending
/// nothing.
// The runtime's `META_LIMIT`. The runtime faults an outbox message with a longer one when one of
// its targets makes a request, which is a service in `jamfox/` other than `timers`; a `Set` or a
// `Cancel` to `jamfox/timers`, and a message to any address outside the runtime's realm, may carry
// any.
pub const META_LIMIT: usize = 256;

/// The `Start` from `jamfox/stubs`: the first message an instance is handed, before any other.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Start {
    /// The instant the instance's clock starts at.
    pub(crate) at: SystemTime,
    /// The players the actor has been told are here, as its store records them, each as their
    /// latest connect said: what is still queued behind the start has still to be told.
    pub(crate) players: BTreeMap<PlayerId, Player>,
    /// Why each player the list names who is left out of `players` was: their entry carried no
    /// document, or one that does not read. Said on stderr, as a `Connect` that does not read is,
    /// and the rest of the start is read, since one such entry failing every start of the actor
    /// would leave it unable to hear the `Connect` that mends it.
    pub(crate) left_out: Vec<String>,
    /// The actor's own address, `actor/<type>.<key>`, or empty from a runtime that names none.
    pub(crate) me: String,
}

/// One message the runtime handed over, decoded and owned, so that nothing the runtime writes later
/// can change it. What its payload holds is for whoever handles its sender and kind to read.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Message {
    /// The address it came from: a player, or one of the runtime's services.
    pub(crate) from: String,
    pub(crate) kind: String,
    /// When it entered the actor's queue: when the runtime took a player's command, connect or
    /// disconnect; when a service's reply was queued; the instant a timer fell due; and, for the
    /// start, the instant the instance's clock starts at.
    pub(crate) at: SystemTime,
    pub(crate) meta: Vec<u8>,
    pub(crate) payload: Vec<u8>,
}

/// Whom an outbox message goes to: a realm and a name, which the frame holds as one text with a
/// slash between, so that sending builds no string for an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Address<'a> {
    realm: &'static str,
    name: &'a str,
}

impl<'a> Address<'a> {
    /// The player whose id is `id`.
    pub(crate) const fn player(id: &'a str) -> Address<'a> {
        Address {
            realm: PLAYER,
            name: id,
        }
    }

    /// The actor whose address is `actor/` and `name`.
    pub(crate) const fn actor(name: &'a str) -> Address<'a> {
        Address { realm: ACTOR, name }
    }

    /// The runtime's service `service`.
    pub(crate) const fn jamfox(service: &'a str) -> Address<'a> {
        Address {
            realm: JAMFOX,
            name: service,
        }
    }

    /// How many bytes the address is, written out.
    fn len(self) -> usize {
        self.realm.len() + 1 + self.name.len()
    }
}

/// One outbox message, for [`Channel::push`].
pub(crate) struct Out<'a> {
    /// Everyone it goes to. The runtime handles each address on its own, as a message of its own,
    /// and a message to nobody reaches nobody.
    pub(crate) to: &'a [Address<'a>],
    pub(crate) kind: &'a str,
    pub(crate) meta: &'a [u8],
    pub(crate) payload: &'a [u8],
}

/// The inbox and the outbox, attached, and how far the outbox is written.
pub(crate) struct Channel {
    buffers: Buffers,
    /// How many bytes of whole frames the outbox holds since the runtime last took it: where the
    /// next frame goes, and what the outbox's length word says.
    cursor: u32,
    /// How many frames the batch the runtime last handed over holds: what the wait that ends it
    /// says is done, since a batch is handled whole before the next is asked for.
    batch: u32,
    /// Which frame of the batch is being handled, from 0: what a commit part way says is done,
    /// every frame before it having been handled.
    handling: u32,
}

impl Channel {
    /// Attaches the first inbox and outbox, and takes the start the runtime hands over there.
    ///
    /// # Panics
    ///
    /// If the runtime hands over anything but a `Start` from `jamfox/stubs` that reads, alone: the
    /// runtime and this SDK disagree about the ABI, and nothing can go on.
    pub(crate) fn open() -> (Channel, Start) {
        let (buffers, answer) = Buffers::attach();
        let mut channel = Channel {
            buffers,
            cursor: 0,
            batch: 0,
            handling: 0,
        };
        let answer = channel.hold(answer);
        assert!(
            answer == 1,
            "jamfox: the runtime answered the first attach with {answer}, where it hands over the \
             start; {REBUILD}"
        );
        match <[Result<Message, String>; 1]>::try_from(channel.received(1)) {
            Ok([Ok(first)]) => match Start::read(&first) {
                Ok(start) => (channel, start),
                Err(why) => panic!("jamfox: {why}; {REBUILD}"),
            },
            Ok([Err(why)]) => {
                panic!("jamfox: {why}, where the runtime hands over the start; {REBUILD}")
            }
            Err(frames) => panic!(
                "jamfox: the runtime's first attach handed over {frames:?}, not the start alone; \
                 {REBUILD}"
            ),
        }
    }

    /// Ends the quantum with `wait(max)`, which commits it, saying the whole of the last batch is
    /// done, and returns the next batch: between 1 and `max` messages, each decoded and owned, or
    /// why its frame holds none.
    ///
    /// # Panics
    ///
    /// If the runtime answers anything a wait for frames cannot.
    pub(crate) fn next(&mut self, max: u32) -> Vec<Result<Message, String>> {
        let answer = sys::wait(max, self.batch);
        // The runtime applied the outbox and zeroed its length word.
        self.cursor = 0;
        let count = self.hold(answer);
        assert!(
            count > 0,
            "jamfox: the runtime answered wait({max}) with {count}, where it hands over at least one \
             frame; {REBUILD}"
        );
        self.batch = count.unsigned_abs();
        self.handling = 0;
        self.received(self.batch)
    }

    /// The batch's frame at `index`, from 0, is about to be handled. Held to the runtime's count,
    /// since a batch that does not read whole is decoded into more or fewer messages than the
    /// frames the runtime handed over, and the runtime faults a commit that says more were
    /// finished.
    pub(crate) fn handling(&mut self, index: u32) {
        self.handling = index.min(self.batch);
    }

    /// The place in the batch of the frame being handled, from 0, as `wait`'s `done` counts frames:
    /// what an [`ANSWER`] names it by.
    pub(crate) fn frame(&self) -> u32 {
        self.handling
    }

    /// Ends the quantum with `wait(0)`, which commits it, saying the frames of the batch before the
    /// one being handled are done, and returns at the clock's next instant, in a new quantum, with
    /// nothing handed over.
    ///
    /// # Panics
    ///
    /// If the runtime hands anything over.
    pub(crate) fn commit_part_way(&mut self) {
        let answer = sys::wait(0, self.handling);
        self.cursor = 0;
        assert!(
            answer == 0,
            "jamfox: the runtime answered wait(0) with {answer}, where it hands nothing over; \
             {REBUILD}"
        );
    }

    /// Writes `out` into the outbox behind the frames already there. When the outbox has no room
    /// left for it, the SDK moves to a bigger one, with those frames copied into it, which it
    /// keeps: the runtime takes the outbox only at the `wait` that ends the quantum, so a quantum
    /// may send as much as it likes and none of it reaches the runtime before that.
    ///
    /// # Panics
    ///
    /// If the runtime hands a frame over at the attach that moves to a bigger outbox.
    pub(crate) fn push(&mut self, out: &Out<'_>) {
        let frame = out.encode();
        let len = length(frame.len());
        if let Some(needed) = grows(self.cursor, self.buffers.outbox().cap(), len) {
            let answer = self.buffers.grow_outbox(needed);
            assert!(
                answer == 0,
                "jamfox: the runtime handed over {answer} frames at an attach for a bigger outbox, \
                 where nothing was waiting; {REBUILD}"
            );
        }
        self.cursor = append(self.buffers.outbox(), self.cursor, &frame);
    }

    /// Empties the outbox of every frame this quantum has pushed, so that the `wait` that ends it
    /// sends none of them. A frame pushed is nothing until that `wait`, so this takes back all of
    /// it.
    pub(crate) fn discard(&mut self) {
        self.cursor = 0;
        self.buffers.outbox().write_len(0);
    }

    /// What a hand-over answered, once any frame that waits for a bigger inbox is in one: a −N
    /// moves to an inbox of at least N bytes, whose attach must hand that frame over.
    fn hold(&mut self, answer: i32) -> i32 {
        if answer >= 0 {
            return answer;
        }
        let needed = answer.unsigned_abs();
        let again = self.buffers.grow_inbox(needed);
        assert!(
            again == 1,
            "jamfox: the runtime asked for an inbox of {needed} bytes, then answered the attach of \
             one with {again}; {REBUILD}"
        );
        again
    }

    /// The `count` frames the runtime just wrote into the inbox.
    fn received(&self, count: u32) -> Vec<Result<Message, String>> {
        let inbox = self.buffers.inbox();
        let len = inbox.read_len();
        if len > inbox.cap() {
            return vec![Err(format!(
                "the inbox's length word says {len} bytes, more than its {}-byte capacity",
                inbox.cap()
            ))];
        }
        batch(&inbox.copy_out(0..len), count)
    }

    /// A channel whose buffers no runtime holds, for tests that make a `Ctx` without one. Frames
    /// pushed into it stay in its outbox, until one needs a bigger outbox, which only a runtime can
    /// be handed.
    #[cfg(test)]
    pub(crate) fn unattached() -> Channel {
        Channel {
            buffers: Buffers::unattached(),
            cursor: 0,
            // As if a batch of every frame a test hands the handlers were being handled, so that
            // each is answered at its own place.
            batch: u32::MAX,
            handling: 0,
        }
    }

    /// The outbox's frames so far, for tests.
    #[cfg(test)]
    pub(crate) fn written(&mut self) -> Vec<u8> {
        let cursor = self.cursor;
        self.buffers.outbox().copy_out(0..cursor)
    }
}

/// The outbox frame of an [`ANSWER`] for the frame at `frame`, as the SDK writes one, for tests.
#[cfg(test)]
pub(crate) fn answer(frame: u64, outcome: &str, bytes: &[u8]) -> Vec<u8> {
    let payload = Payload::default()
        .u64(frame)
        .text(outcome)
        .bytes(bytes)
        .into_bytes();
    Out {
        to: &[Address::jamfox(ACTOR_SERVICE)],
        kind: ANSWER,
        meta: &[],
        payload: &payload,
    }
    .encode()
}

/// How many bytes an outbox of `cap` bytes that holds `cursor` bytes of frames would have to hold
/// to take the next, of `len` bytes, behind them, when that is more than it does: `None` when the
/// frame fits where it is.
///
/// # Panics
///
/// If the frames would be more than the outbox's `u32` length word can say, which no wasm32
/// instance's memory could hold anyway.
fn grows(cursor: u32, cap: u32, len: u32) -> Option<u32> {
    let needed = u64::from(cursor) + u64::from(len);
    if needed <= u64::from(cap) {
        return None;
    }
    Some(u32::try_from(needed).unwrap_or_else(|_| {
        panic!("jamfox: {needed} bytes of frames are more than an outbox's length word can say")
    }))
}

/// Writes `frame` into `outbox` at `cursor`, then the length word that covers it, so that the
/// length word only ever counts whole frames. Returns where the next frame goes.
fn append(outbox: &mut Region, cursor: u32, frame: &[u8]) -> u32 {
    outbox.write_at(cursor, frame);
    let end = cursor + length(frame.len());
    outbox.write_len(end);
    end
}

/// The messages of a batch the runtime said holds `count` frames. A frame that does not read is an
/// `Err` saying why in its place, and the frames around it are kept. A frame whose length runs
/// past the batch ends the walk, since nothing after it can be found.
fn batch(bytes: &[u8], count: u32) -> Vec<Result<Message, String>> {
    let mut messages = Vec::new();
    let mut rest = bytes;
    for _ in 0..count {
        let Some((len, after)) = rest.split_first_chunk::<4>() else {
            messages.push(Err(format!(
                "the runtime said it handed over {count} frames, and the inbox ends after {}",
                messages.len()
            )));
            return messages;
        };
        let len = u32::from_le_bytes(*len);
        let Some((body, after)) = after.split_at_checked(len as usize) else {
            messages.push(Err(format!(
                "an inbox frame of {len} bytes runs past the end of its batch"
            )));
            return messages;
        };
        messages.push(Message::decode(body));
        rest = after;
    }
    if !rest.is_empty() {
        messages.push(Err(format!(
            "the inbox holds {} bytes after its last frame",
            rest.len()
        )));
    }
    messages
}

impl Message {
    /// The message a frame's body holds, or why it holds none.
    fn decode(body: &[u8]) -> Result<Message, String> {
        Message::read(body).map_err(|why| format!("an inbox frame could not be read: {why}"))
    }

    /// The body's fields, in order, and whatever follows them passed over. The payload is read as
    /// bytes alone:
    /// only whoever handles the sender and the kind knows what is in it, so a message this build
    /// does not take is passed over whatever its payload holds.
    fn read(body: &[u8]) -> Result<Message, String> {
        let mut fields = Reader::new(body);
        let message = Message {
            from: fields.text("sender")?.to_owned(),
            kind: fields.text("kind")?.to_owned(),
            at: fields.instant("instant")?,
            meta: fields.bytes("meta")?.to_vec(),
            payload: fields.bytes("payload")?.to_vec(),
        };
        Ok(message)
    }
}

impl Start {
    /// The start `first` is, when it is the `Start` from `jamfox/stubs` and its payload reads as
    /// the peers list; or why it is not, for the panic that ends the instance.
    fn read(first: &Message) -> Result<Start, String> {
        if first.from.split_once('/') != Some((JAMFOX, STUBS)) || first.kind != START {
            return Err(format!(
                "the runtime's first message was {:?} from {:?}, not jamfox/stubs's Start",
                first.kind, first.from
            ));
        }
        let mut fields = Reader::new(&first.payload);
        let unreadable = |why: String| format!("the runtime's Start could not be read: {why}");
        let (players, left_out) = fields.peers().map_err(unreadable)?;
        let me = fields.appended_text("address").map_err(unreadable)?;
        Ok(Start {
            at: first.at,
            players,
            left_out,
            me: me.unwrap_or_default().to_owned(),
        })
    }
}

/// Fields read from the front of a frame's body, or of a service's payload. Each read names the
/// field it is for, so that what does not read says where.
pub(crate) struct Reader<'b> {
    rest: &'b [u8],
}

impl<'b> Reader<'b> {
    pub(crate) fn new(bytes: &'b [u8]) -> Reader<'b> {
        Reader { rest: bytes }
    }

    fn array<const N: usize>(&mut self, field: &str) -> Result<[u8; N], String> {
        let Some((bytes, rest)) = self.rest.split_first_chunk::<N>() else {
            return Err(format!("its {field} is cut short"));
        };
        self.rest = rest;
        Ok(*bytes)
    }

    pub(crate) fn u64(&mut self, field: &str) -> Result<u64, String> {
        self.array(field).map(u64::from_le_bytes)
    }

    /// An instant: nanoseconds since the Unix epoch.
    pub(crate) fn instant(&mut self, field: &str) -> Result<SystemTime, String> {
        self.u64(field).map(time)
    }

    pub(crate) fn bytes(&mut self, field: &str) -> Result<&'b [u8], String> {
        let len = u32::from_le_bytes(self.array(field)?);
        let Some((bytes, rest)) = self.rest.split_at_checked(len as usize) else {
            return Err(format!("its {field} is cut short"));
        };
        self.rest = rest;
        Ok(bytes)
    }

    pub(crate) fn text(&mut self, field: &str) -> Result<&'b str, String> {
        let bytes = self.bytes(field)?;
        std::str::from_utf8(bytes).map_err(|_| format!("its {field} is not UTF-8"))
    }

    /// A text appended to its shape after its first fields: `None` when the payload ends before
    /// it, as one an older runtime wrote does; a field begun and cut short still does not read.
    pub(crate) fn appended_text(&mut self, field: &str) -> Result<Option<&'b str>, String> {
        if self.rest.is_empty() {
            return Ok(None);
        }
        self.text(field).map(Some)
    }

    /// Bytes appended to a shape after its first fields, as
    /// [`appended_text`](Reader::appended_text) reads a text.
    pub(crate) fn appended_bytes(&mut self, field: &str) -> Result<Option<&'b [u8]>, String> {
        if self.rest.is_empty() {
            return Ok(None);
        }
        self.bytes(field).map(Some)
    }

    /// A peer: an address, which is a player's when its realm is `player`, read as their id, and
    /// `None` for any other realm's, which this build passes over. The runtime takes no player
    /// whose id is empty or longer than a `PlayerId` may be, nor a peer that is no address, so
    /// either is not one it can have written.
    pub(crate) fn peer(&mut self, field: &str) -> Result<Option<PlayerId>, String> {
        let address = self.text(field)?;
        let Some((realm, id)) = address.split_once('/') else {
            return Err(format!("its {field} is not an address"));
        };
        if realm != PLAYER {
            return Ok(None);
        }
        let player = PlayerId::new(id.to_owned()).ok_or_else(|| {
            format!(
                "its {field} names a player whose id is {} bytes, where a player's id is 1 to \
                 {ID_LIMIT}",
                id.len()
            )
        })?;
        Ok(Some(player))
    }

    /// The player `id`, as the document that follows their peer, `[bytes(document)]`, says they
    /// are; `None` when there is no document, or why not, when it does not read. What follows the
    /// document is passed over.
    pub(crate) fn document(&mut self, id: &PlayerId) -> Result<Option<Player>, String> {
        let Some(document) = self.appended_bytes("document")? else {
            return Ok(None);
        };
        player::player(id.clone(), document).map(Some)
    }

    /// The peers list, of which the players are kept, and a line for stderr for each player whose
    /// entry does not read as one, for want of a document that reads, saying who was left out and
    /// what to do. A count bigger than the bytes left could hold runs out of bytes, and is cut
    /// short, before it has set aside anything for peers that are not there; an entry whose peer
    /// does not read fails the whole list, since nothing says whom it was for.
    pub(crate) fn peers(&mut self) -> Result<(BTreeMap<PlayerId, Player>, Vec<String>), String> {
        let count = u32::from_le_bytes(self.array("peers list")?);
        let mut players = BTreeMap::new();
        let mut left_out = Vec::new();
        for _ in 0..count {
            let mut entry = self.entry("peers list")?;
            let Some(id) = entry.peer("peers list")? else {
                continue;
            };
            let left =
                |why: &str| format!("the Start from jamfox/stubs left player/{id} out: {why}");
            match entry.document(&id) {
                Ok(Some(player)) => {
                    players.insert(id, player);
                }
                Ok(None) => left_out.push(left(&format!(
                    "its entry carries no document; {NO_DOCUMENT}"
                ))),
                Err(why) => left_out.push(left(&format!("{why}; {REBUILD}"))),
            }
        }
        Ok((players, left_out))
    }

    /// A list's entry, `bytes` holding the entry's fields, to be read from the front: what follows
    /// the fields this build knows is a field a newer runtime appended to every entry.
    pub(crate) fn entry(&mut self, field: &str) -> Result<Reader<'b>, String> {
        self.bytes(field).map(Reader::new)
    }
}

/// A service's payload, written a field at a time in the ABI's encodings, back to back.
#[derive(Default)]
pub(crate) struct Payload {
    bytes: Vec<u8>,
}

impl Payload {
    pub(crate) fn text(mut self, text: &str) -> Payload {
        put(&mut self.bytes, text.as_bytes());
        self
    }

    pub(crate) fn u64(mut self, n: u64) -> Payload {
        self.bytes.extend_from_slice(&n.to_le_bytes());
        self
    }

    /// Bytes as a field, its length ahead of it: an answer's bytes, and a held timer's change.
    pub(crate) fn bytes(mut self, bytes: &[u8]) -> Payload {
        put(&mut self.bytes, bytes);
        self
    }

    /// Bytes as they are, with no length ahead of them: a field that runs to the end of its
    /// message, or a payload that is no service's.
    #[cfg(test)]
    pub(crate) fn raw(mut self, bytes: &[u8]) -> Payload {
        self.bytes.extend_from_slice(bytes);
        self
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

impl Out<'_> {
    /// The frame: its length, then its body.
    pub(crate) fn encode(&self) -> Vec<u8> {
        // The length goes in front once the body is written.
        let mut frame = vec![0; 4];
        frame.extend_from_slice(&length(self.to.len()).to_le_bytes());
        for address in self.to {
            // An entry of the list, which holds the address as a text.
            frame.extend_from_slice(&length(4 + address.len()).to_le_bytes());
            frame.extend_from_slice(&length(address.len()).to_le_bytes());
            frame.extend_from_slice(address.realm.as_bytes());
            frame.push(b'/');
            frame.extend_from_slice(address.name.as_bytes());
        }
        put(&mut frame, self.kind.as_bytes());
        put(&mut frame, self.meta);
        put(&mut frame, self.payload);
        let body = length(frame.len() - 4);
        frame[..4].copy_from_slice(&body.to_le_bytes());
        frame
    }
}

/// One length-prefixed field.
fn put(frame: &mut Vec<u8>, field: &[u8]) {
    frame.extend_from_slice(&length(field.len()).to_le_bytes());
    frame.extend_from_slice(field);
}

/// A length as the ABI writes it. Nothing in a wasm32 instance's memory is longer than a `u32` can
/// say, so this fails only on a target that is not one.
fn length(len: usize) -> u32 {
    u32::try_from(len).unwrap_or_else(|_| {
        panic!("jamfox: {len} bytes is more than a frame can say, whose lengths are u32s")
    })
}

/// An instant as the ABI carries it: nanoseconds since the Unix epoch, held at 0 for an instant
/// before the epoch and at `u64::MAX`, in the year 2554, for one past what a `u64` can count.
pub(crate) fn ns(at: SystemTime) -> u64 {
    match at.duration_since(UNIX_EPOCH) {
        Ok(since) => u64::try_from(since.as_nanos()).unwrap_or(u64::MAX),
        Err(_) => 0,
    }
}

/// The instant `ns` nanoseconds after the Unix epoch.
pub(crate) fn time(ns: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_nanos(ns)
}

#[cfg(test)]
mod tests {
    use serde::Serialize;

    use super::*;
    use crate::Ctx;

    /// An inbox frame's body as the runtime writes it.
    fn message(from: &str, kind: &str, at: u64, meta: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        put(&mut out, from.as_bytes());
        put(&mut out, kind.as_bytes());
        out.extend_from_slice(&at.to_le_bytes());
        put(&mut out, meta);
        put(&mut out, payload);
        out
    }

    /// A command from `player`, with no meta.
    fn command(player: &str, at: u64, kind: &str, payload: &[u8]) -> Vec<u8> {
        message(&format!("player/{player}"), kind, at, b"", payload)
    }

    /// A timer's firing, due and set for `at`.
    fn fired(name: &str, at: u64) -> Vec<u8> {
        let payload = Payload::default().text(name).u64(at).into_bytes();
        message("jamfox/timers", "Fired", at, b"", &payload)
    }

    /// A `Start` listing `peers`, each an address, as the runtime writes it, a player's with the
    /// document whose handle is their id.
    fn start(at: u64, peers: &[&str]) -> Message {
        let entries: Vec<Vec<u8>> = peers
            .iter()
            .map(|peer| {
                let entry = Payload::default().text(peer);
                match peer.strip_prefix("player/") {
                    Some(id) => entry.bytes(&document(id)),
                    None => entry,
                }
                .into_bytes()
            })
            .collect();
        listing(at, &entries)
    }

    /// A `Start` whose peers list holds `entries`, each an entry's fields.
    fn listing(at: u64, entries: &[Vec<u8>]) -> Message {
        let mut list = (entries.len() as u32).to_le_bytes().to_vec();
        for entry in entries {
            put(&mut list, entry);
        }
        Message::decode(&message("jamfox/stubs", "Start", at, b"", &list)).unwrap()
    }

    /// The document of a player whose handle is `handle`, as the platform writes it.
    fn document(handle: &str) -> Vec<u8> {
        format!(r#"{{"profile":{{"handle":"{handle}"}}}}"#).into_bytes()
    }

    /// The players a start lists, by id, each a player whose handle is their id.
    fn listed(ids: &[&str]) -> BTreeMap<PlayerId, Player> {
        ids.iter()
            .map(|id| (player(id), crate::player::named(id)))
            .collect()
    }

    /// A body with its frame's length in front.
    fn framed(body: &[u8]) -> Vec<u8> {
        let mut out = (body.len() as u32).to_le_bytes().to_vec();
        out.extend_from_slice(body);
        out
    }

    fn player(id: &str) -> PlayerId {
        PlayerId::new(id.to_owned()).unwrap()
    }

    fn unreadable(message: &Result<Message, String>) -> &str {
        match message {
            Err(why) => why,
            Ok(other) => panic!("expected a frame that does not read, got {other:?}"),
        }
    }

    #[test]
    fn a_message_is_read_from_its_fields_byte_for_byte() {
        // The sender, the kind, the instant, the meta and the payload, every length a u32 and the
        // instant a u64, little-endian. A meta is bytes, whatever they are: these are not UTF-8.
        #[rustfmt::skip]
        let body = [
            &[11, 0, 0, 0][..], b"player/dave",
            &[2, 0, 0, 0], b"Hi",
            &[8, 0, 0, 0, 0, 0, 0, 0],
            &[2, 0, 0, 0], &[0xFF, 0x00],
            &[2, 0, 0, 0], b"{}",
        ].concat();
        assert_eq!(
            Message::decode(&body),
            Ok(Message {
                from: "player/dave".to_owned(),
                kind: "Hi".to_owned(),
                at: time(8),
                meta: vec![0xFF, 0x00],
                payload: b"{}".to_vec(),
            })
        );
        // The payload is not read: a sender and a kind this build does not know are read whatever
        // their payload holds.
        let unknown = message("jamfox/moon", "Cheese", 1, b"", &[0xFF, 1, 2]);
        assert_eq!(Message::decode(&unknown).unwrap().payload, [0xFF, 1, 2]);
    }

    #[test]
    fn the_start_is_the_first_message_and_reads_as_its_players() {
        // The peers list: a u32 count, then each peer an entry holding its address as text and,
        // for a player, their document as bytes, of which the players are kept and any other
        // realm's peer passed over, with whatever follows it. Bytes after the document in an entry
        // are a field a newer runtime appended, passed over too.
        #[rustfmt::skip]
        let list = [
            &[3, 0, 0, 0][..],
            &[48, 0, 0, 0], &[12, 0, 0, 0], b"player/alice",
                &[28, 0, 0, 0], br#"{"profile":{"handle":"ada"}}"#,
            &[17, 0, 0, 0], &[11, 0, 0, 0], b"actor/lobby", &[0xAA, 0xBB],
            &[48, 0, 0, 0], &[10, 0, 0, 0], b"player/bob",
                &[28, 0, 0, 0], br#"{"profile":{"handle":"bo1"}}"#, &[0xAA, 0xBB],
        ].concat();
        let first = Message::decode(&message("jamfox/stubs", "Start", 5, b"", &list)).unwrap();
        let mut ada = crate::player::named("alice");
        ada.profile.handle = "ada".to_owned();
        let mut bo = crate::player::named("bob");
        bo.profile.handle = "bo1".to_owned();
        assert_eq!(
            Start::read(&first),
            Ok(Start {
                at: time(5),
                players: [(player("alice"), ada), (player("bob"), bo)].into(),
                left_out: Vec::new(),
                me: String::new(),
            })
        );
        assert_eq!(
            Start::read(&start(6, &[])).unwrap().players,
            BTreeMap::new()
        );
    }

    /// A player whose entry carries no document, or one that does not read, is left out of the
    /// start's players, saying why, and the entries after it are read: one such entry failing
    /// every start of the actor would keep it from ever hearing the connect that mends it.
    #[test]
    fn a_player_whose_document_does_not_read_is_left_out_of_the_start_and_the_rest_are_read() {
        let entry = |peer: &str, document: Option<&[u8]>| {
            let entry = Payload::default().text(peer);
            match document {
                Some(document) => entry.bytes(document),
                None => entry,
            }
            .into_bytes()
        };
        let cut = [
            Payload::default().text("player/dan").into_bytes(),
            vec![9, 0, 0, 0, b'{'],
        ]
        .concat();
        let first = listing(
            1,
            &[
                entry("player/alice", Some(&document("alice"))),
                entry("player/bob", None),
                entry("player/carol", Some(b"{}")),
                cut,
                entry("player/eve", Some(&document("eve"))),
            ],
        );

        let read = Start::read(&first).unwrap();

        assert_eq!(read.players, listed(&["alice", "eve"]));
        assert_eq!(
            read.left_out,
            [
                format!(
                    "the Start from jamfox/stubs left player/bob out: its entry carries no \
                     document; {NO_DOCUMENT}"
                ),
                format!(
                    "the Start from jamfox/stubs left player/carol out: the document of \
                     player/carol does not read: missing field `profile` at line 1 column 2; \
                     {REBUILD}"
                ),
                format!(
                    "the Start from jamfox/stubs left player/dan out: its document is cut short; \
                     {REBUILD}"
                ),
            ]
        );
    }

    /// The start says the actor's own address after the peers list, and a field a newer runtime
    /// appends after that, or after a frame's payload, is passed over: the start and the frame
    /// read as they would without it.
    #[test]
    fn a_start_says_the_actors_address_and_a_field_appended_after_it_is_passed_over() {
        let mut said = start(1, &["player/alice"]);
        said.payload
            .extend(Payload::default().text("actor/table.7").into_bytes());
        let mut appended = start(1, &["player/alice"]);
        appended.payload.extend(
            Payload::default()
                .text("actor/table.7")
                .u64(7)
                .text("new")
                .into_bytes(),
        );
        assert_eq!(Start::read(&said).unwrap().me, "actor/table.7");
        assert_eq!(Start::read(&appended), Start::read(&said));

        let frame = command("alice", 1, "Say", b"hi");
        let longer = [frame.as_slice(), &Payload::default().u64(7).into_bytes()].concat();
        assert_eq!(Message::decode(&longer), Message::decode(&frame));
        assert!(Message::decode(&frame).is_ok());
    }

    #[test]
    fn a_first_message_that_is_no_start_or_does_not_read_says_why() {
        let not_a_start = Message::decode(&fired("t", 1)).unwrap();
        let cut_short = Message::decode(&message(
            "jamfox/stubs",
            "Start",
            1,
            b"",
            &u32::MAX.to_le_bytes(),
        ))
        .unwrap();
        let long = format!("player/{}", "x".repeat(ID_LIMIT + 1));
        let cases = [
            (
                not_a_start,
                "the runtime's first message was \"Fired\" from \"jamfox/timers\", not jamfox/stubs's \
                 Start"
                    .to_owned(),
            ),
            (
                cut_short,
                "the runtime's Start could not be read: its peers list is cut short".to_owned(),
            ),
            (
                start(1, &["player/alice", "player/"]),
                "the runtime's Start could not be read: its peers list names a player whose id is 0 \
                 bytes, where a player's id is 1 to 64"
                    .to_owned(),
            ),
            (
                start(1, &[&long]),
                "the runtime's Start could not be read: its peers list names a player whose id is \
                 65 bytes, where a player's id is 1 to 64"
                    .to_owned(),
            ),
            (
                start(1, &["alice"]),
                "the runtime's Start could not be read: its peers list is not an address".to_owned(),
            ),
        ];
        for (first, why) in cases {
            assert_eq!(Start::read(&first), Err(why));
        }
    }

    #[test]
    fn a_peer_read_off_the_wire_is_a_player_whose_id_a_player_id_can_be_or_passed_over() {
        let read = |peer: &str| {
            let payload = Payload::default().text(peer).into_bytes();
            Reader::new(&payload).peer("peer")
        };
        let longest = "x".repeat(ID_LIMIT);
        assert_eq!(
            read(&format!("player/{longest}")),
            Ok(Some(player(&longest)))
        );
        assert_eq!(read("actor/lobby"), Ok(None));
        assert_eq!(
            read("player/"),
            Err(
                "its peer names a player whose id is 0 bytes, where a player's id is 1 to 64"
                    .to_owned()
            )
        );
        assert_eq!(
            read(&format!("player/{longest}x")),
            Err(
                "its peer names a player whose id is 65 bytes, where a player's id is 1 to 64"
                    .to_owned()
            )
        );
        assert_eq!(read("alice"), Err("its peer is not an address".to_owned()));
    }

    #[test]
    fn a_batch_holds_its_frames_in_order() {
        let first = command("alice", 1, "Say", b"hello");
        let second = fired("t", 2);
        let third = message("jamfox/stubs", "Disconnect", 3, b"", b"");
        let bytes = [framed(&first), framed(&second), framed(&third)].concat();
        let messages = batch(&bytes, 3);
        assert_eq!(
            messages,
            [
                Message::decode(&first),
                Message::decode(&second),
                Message::decode(&third)
            ]
        );
        assert_eq!(messages[1].as_ref().unwrap().kind, "Fired");
    }

    #[test]
    fn a_frame_that_does_not_read_is_unreadable_and_the_batch_goes_on() {
        let good = command("alice", 1, "Say", b"hi");
        let mut kind = command("alice", 1, "\u{1F600}", b"");
        // The kind's first byte, after the sender and the kind's length, becomes a lone
        // continuation byte.
        kind[(4 + 12) + 4] = 0x80;
        let mut sender = command("alice", 1, "Say", b"");
        sender[4] = 0x80;
        let cases: [(Vec<u8>, &str); 3] = [
            (
                good[..good.len() - 1].to_vec(),
                "an inbox frame could not be read: its payload is cut short",
            ),
            (
                kind,
                "an inbox frame could not be read: its kind is not UTF-8",
            ),
            (
                sender,
                "an inbox frame could not be read: its sender is not UTF-8",
            ),
        ];
        for (bad, why) in cases {
            let bytes = [framed(&good), framed(&bad), framed(&good)].concat();
            let messages = batch(&bytes, 3);
            assert_eq!(messages.len(), 3, "{why}");
            assert_eq!(unreadable(&messages[1]), why);
            assert_eq!(messages[0], Message::decode(&good));
            assert_eq!(messages[2], Message::decode(&good));
        }
    }

    #[test]
    fn a_frame_cut_short_names_the_field_it_ends_in() {
        let body = message("player/alice", "Say", 1, b"m", b"{}");
        // Each body cut three bytes into a field: past the sender (4 + 12), the kind (4 + 3), the
        // instant (8) and the meta (4 + 1), in turn.
        let cases: [(&[u8], &str); 6] = [
            (&body[..3], "sender"),
            (&body[..(4 + 12) + 3], "kind"),
            (&body[..(4 + 12) + (4 + 3) + 3], "instant"),
            (&body[..(4 + 12) + (4 + 3) + 8 + 3], "meta"),
            (&body[..(4 + 12) + (4 + 3) + 8 + (4 + 1) + 3], "payload"),
            (&[], "sender"),
        ];
        for (cut, field) in cases {
            assert_eq!(
                Message::decode(cut),
                Err(format!(
                    "an inbox frame could not be read: its {field} is cut short"
                ))
            );
        }
    }

    #[test]
    fn a_frame_running_past_the_batch_ends_the_walk() {
        let good = framed(&command("alice", 1, "Say", b"hi"));
        let mut overrunning = framed(&command("bob", 2, "Say", b"hi"));
        overrunning[..4].copy_from_slice(&1000u32.to_le_bytes());
        // The runtime said three, but nothing after the second frame can be found.
        let messages = batch(&[&good[..], &overrunning].concat(), 3);
        assert_eq!(messages.len(), 2);
        assert!(messages[0].is_ok());
        assert_eq!(
            unreadable(&messages[1]),
            "an inbox frame of 1000 bytes runs past the end of its batch"
        );
    }

    #[test]
    fn a_batch_must_hold_exactly_the_frames_the_runtime_counted() {
        let good = framed(&fired("t", 1));
        let messages = batch(&good, 2);
        assert_eq!(messages.len(), 2);
        assert_eq!(
            unreadable(&messages[1]),
            "the runtime said it handed over 2 frames, and the inbox ends after 1"
        );
        let messages = batch(&[&good[..], b"xyz"].concat(), 1);
        assert_eq!(
            unreadable(&messages[1]),
            "the inbox holds 3 bytes after its last frame"
        );
        assert_eq!(batch(&[], 0), []);
    }

    /// What `act` writes into the outbox of a handler's `Ctx`, with al and bo connected.
    fn written(act: impl FnOnce(&mut Ctx)) -> Vec<u8> {
        let mut ctx: Ctx = Ctx::unattached();
        ctx.connected(crate::player::named("al"));
        ctx.connected(crate::player::named("bo"));
        act(&mut ctx);
        ctx.written()
    }

    /// Every message the SDK writes, through the call that writes it, as the runtime reads it: the
    /// frame's length, then the targets' count and each target, the kind, the meta and the
    /// payload, every length a u32 and every number a u64, little-endian. The runtime's own tests
    /// hold a hand-written actor's frames to these same bytes.
    #[test]
    fn every_outbox_message_is_written_byte_for_byte_as_the_runtime_reads_it() {
        #[derive(Serialize)]
        struct Hi;

        #[rustfmt::skip]
        assert_eq!(written(|ctx| ctx.send(&player("al"), Hi).unwrap()), [
            &[0x24, 0, 0, 0][..],
            &[1, 0, 0, 0], &[13, 0, 0, 0], &[9, 0, 0, 0], b"player/al",
            &[2, 0, 0, 0], b"Hi",
            &[0, 0, 0, 0],
            &[1, 0, 0, 0], &[0x80],
        ].concat());
        // To everyone, in one message with a target apiece.
        #[rustfmt::skip]
        assert_eq!(written(|ctx| ctx.send_all(Hi).unwrap()), [
            &[0x35, 0, 0, 0][..],
            &[2, 0, 0, 0], &[13, 0, 0, 0], &[9, 0, 0, 0], b"player/al", &[13, 0, 0, 0], &[9, 0, 0, 0], b"player/bo",
            &[2, 0, 0, 0], b"Hi",
            &[0, 0, 0, 0],
            &[1, 0, 0, 0], &[0x80],
        ].concat());
        // A refusal is an answer to jamfox/actor, with no meta, naming the frame by its place in
        // the batch, a u64, beside the outcome and the reason. The runtime keeps the reason's bytes
        // untouched, which these, no value any SDK writes, show.
        #[rustfmt::skip]
        assert_eq!(written(|ctx| { ctx.dispatching(0x0102); ctx.refuse(&[0xFF, 0x00]) }), [
            &[0x43, 0, 0, 0][..],
            &[1, 0, 0, 0], &[16, 0, 0, 0], &[12, 0, 0, 0], b"jamfox/actor",
            &[6, 0, 0, 0], b"Answer",
            &[0, 0, 0, 0],
            &[25, 0, 0, 0], &[2, 1, 0, 0, 0, 0, 0, 0], &[7, 0, 0, 0], b"Refused", &[2, 0, 0, 0], &[0xFF, 0x00],
        ].concat());
        // A frame that did not run is answered so too, with a sentence in UTF-8.
        #[rustfmt::skip]
        assert_eq!(written(|ctx| ctx.fail("gone")), [
            &[0x44, 0, 0, 0][..],
            &[1, 0, 0, 0], &[16, 0, 0, 0], &[12, 0, 0, 0], b"jamfox/actor",
            &[6, 0, 0, 0], b"Answer",
            &[0, 0, 0, 0],
            &[26, 0, 0, 0], &[0; 8], &[6, 0, 0, 0], b"Failed", &[4, 0, 0, 0], b"gone",
        ].concat());
        // A timer set, then taken down. The cancel comes second, since cancelling a timer the
        // batch has not touched reads the store, which only a runtime has.
        let timers = written(|ctx| {
            ctx.set_timer("t", time(0x0102_0304_0506_0708));
            ctx.cancel_timer("t");
        });
        #[rustfmt::skip]
        assert_eq!(timers, [
            &[0x35, 0, 0, 0][..],
            &[1, 0, 0, 0], &[17, 0, 0, 0], &[13, 0, 0, 0], b"jamfox/timers",
            &[3, 0, 0, 0], b"Set",
            &[0, 0, 0, 0],
            &[13, 0, 0, 0], &[1, 0, 0, 0], b"t", &[8, 7, 6, 5, 4, 3, 2, 1],
            &[0x30, 0, 0, 0],
            &[1, 0, 0, 0], &[17, 0, 0, 0], &[13, 0, 0, 0], b"jamfox/timers",
            &[6, 0, 0, 0], b"Cancel",
            &[0, 0, 0, 0],
            &[5, 0, 0, 0], &[1, 0, 0, 0], b"t",
        ].concat());
    }

    #[test]
    fn a_message_to_nobody_is_written_with_no_targets() {
        let out = Out {
            to: &[],
            kind: "K",
            meta: &[],
            payload: &[],
        };
        #[rustfmt::skip]
        assert_eq!(out.encode(), [
            &[17, 0, 0, 0][..],
            &[0, 0, 0, 0],
            &[1, 0, 0, 0], b"K",
            &[0, 0, 0, 0],
            &[0, 0, 0, 0],
        ].concat());
    }

    #[test]
    fn an_instant_is_nanoseconds_since_the_epoch_held_inside_a_u64() {
        assert_eq!(ns(UNIX_EPOCH), 0);
        assert_eq!(ns(time(1)), 1);
        assert_eq!(ns(time(u64::MAX)), u64::MAX);
        assert_eq!(
            time(1_500_000_000),
            UNIX_EPOCH + Duration::from_millis(1_500)
        );
        // Past what a u64 counts: held at its end. Neither need exist on every target: wasm32-wasi
        // has no instant before the epoch.
        if let Some(past) = time(u64::MAX).checked_add(Duration::from_nanos(1)) {
            assert_eq!(ns(past), u64::MAX);
        }
        if let Some(before) = UNIX_EPOCH.checked_sub(Duration::from_nanos(1)) {
            assert_eq!(ns(before), 0);
        }
    }

    #[test]
    fn a_frame_that_fits_goes_at_the_cursor() {
        assert_eq!(grows(0, 100, 40), None);
        assert_eq!(grows(60, 100, 40), None);
        assert_eq!(grows(0, 100, 100), None);
    }

    #[test]
    fn a_frame_that_does_not_fit_behind_the_others_needs_an_outbox_for_them_all() {
        assert_eq!(grows(61, 100, 40), Some(101));
        assert_eq!(grows(100, 100, 1), Some(101));
        assert_eq!(grows(0, 100, 101), Some(101));
        assert_eq!(grows(99, 100, 101), Some(200));
        // The sum is exactly what a u32 can count.
        assert_eq!(grows(u32::MAX - 1, u32::MAX - 1, 1), Some(u32::MAX));
    }

    #[test]
    #[should_panic(expected = "8589934590 bytes of frames are more than an outbox's length word")]
    fn frames_past_what_a_u32_can_count_panic() {
        grows(u32::MAX, u32::MAX, u32::MAX);
    }

    #[test]
    fn the_length_word_counts_whole_frames_only() {
        let mut buffers = Buffers::unattached();
        let outbox = buffers.outbox();
        let first = cancel("a");
        let second = cancel("bc");
        let end = append(outbox, 0, &first);
        assert_eq!(end as usize, first.len());
        assert_eq!(outbox.read_len(), end);
        let end = append(outbox, end, &second);
        assert_eq!(end as usize, first.len() + second.len());
        assert_eq!(outbox.read_len(), end);
        assert_eq!(outbox.copy_out(0..end), [first, second].concat());
    }

    /// A `Cancel` of timer `name`, encoded.
    fn cancel(name: &str) -> Vec<u8> {
        let payload = Payload::default().text(name).into_bytes();
        Out {
            to: &[Address::jamfox(TIMERS)],
            kind: CANCEL,
            meta: &[],
            payload: &payload,
        }
        .encode()
    }

    #[test]
    fn frames_pushed_that_fit_stay_in_the_outbox_in_order() {
        let mut channel = Channel::unattached();
        let (first, second) = (cancel("a"), cancel("b"));
        for name in ["a", "b"] {
            let payload = Payload::default().text(name).into_bytes();
            channel.push(&Out {
                to: &[Address::jamfox(TIMERS)],
                kind: CANCEL,
                meta: &[],
                payload: &payload,
            });
        }
        assert_eq!(channel.written(), [first, second].concat());
    }
}
