//! [`Misuse`]: a call the game made that the SDK or the runtime refused, as the game's own doing.

use std::fmt;

/// A call the game made that the SDK or the runtime refused, as the game's own doing, so the call
/// did nothing.
///
/// Every fault a game's own call causes, and that the game can handle, the SDK returns as a
/// `Result` with this as its error, one variant for each way the call went wrong:
///
/// - the store's calls ([`Store`](crate::Store)): a row past the store's limits, a write to a
///   collection that is the SDK's or the runtime's, a value whose `Serialize` fails, a value that
///   does not read as the type asked for, and a refusal for a reason this build does not know
///   ([`Misuse::Refused`]), since a later runtime may add one;
/// - the sends ([`Ctx::send`](crate::Ctx::send), [`send_all`](crate::Ctx::send_all),
///   [`send_to`](crate::Ctx::send_to) and [`send_to_with`](crate::Ctx::send_to_with)): a message
///   past [`KIND_LIMIT`], [`PAYLOAD_LIMIT`] or [`META_LIMIT`], a value with no name to be its
///   kind, an empty one or `Refused`, and content that cannot be written;
/// - [`Timer::repeat`](crate::Timer::repeat) with a period of zero;
/// - a stub's `new(key)` ([`Stub::new`](crate::Stub::new)) with a key its type cannot have;
/// - reading a [`PlayerId`](crate::PlayerId) from text that is none.
///
/// It is `#[non_exhaustive]`, since more cases join it.
///
/// Each variant says what was refused and, for a size, how big it was and the limit where the SDK
/// knows it. Its `Display` is a sentence saying what went wrong and what to do instead.
///
/// The store's limits are the runtime's, which the SDK does not copy: a value of at most 4 KiB, and
/// a collection's name and a key of at most 256 bytes each, when this was written.
///
/// It is the game's to handle, since only the game knows what else to do: a value that can grow is
/// better split into rows before it reaches the limit, and a message that can grow is better sent
/// in parts.
///
/// [`KIND_LIMIT`]: crate::KIND_LIMIT
/// [`PAYLOAD_LIMIT`]: crate::PAYLOAD_LIMIT
/// [`META_LIMIT`]: crate::META_LIMIT
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Misuse {
    /// A value for the store, `size` bytes of MessagePack, more than the store keeps in one row.
    ValueTooBig {
        /// The collection the value was for.
        collection: String,
        /// The key the value was for.
        key: String,
        /// The value's size, in bytes, as the store would have held it.
        size: usize,
    },
    /// A collection's name or a key for the store, at least one of them longer than the store
    /// takes. Each is its size, in bytes.
    NameTooLong {
        /// The collection's name's size, in bytes.
        collection: usize,
        /// The key's size, in bytes.
        key: usize,
    },
    /// A message's kind, the name of the struct or variant sent, longer than
    /// [`KIND_LIMIT`](crate::KIND_LIMIT).
    KindTooLong {
        /// The kind.
        kind: &'static str,
        /// The kind's size, in bytes.
        size: usize,
        /// The most it may be, in bytes: [`KIND_LIMIT`](crate::KIND_LIMIT).
        limit: usize,
    },
    /// A message with no name to be its kind: a value serde gives no name, such as a number, a
    /// string, a `Vec`, a map, a tuple, an `Option` or a `serde_json::Value`, rather than a struct
    /// or an enum variant.
    NoKind {
        /// What it is, such as `a number` or `a sequence, such as a Vec`.
        what: &'static str,
    },
    /// A message whose kind, the name of the struct or variant sent, is empty, as
    /// `#[serde(rename = "")]` makes it, so a client could not tell what it was sent.
    EmptyKind,
    /// A message whose kind is `Refused`, the kind a refusal comes back as, which a client would
    /// read as a refusal and not as the message it is.
    RefusedKind,
    /// A message's payload, `size` bytes of MessagePack, more than
    /// [`PAYLOAD_LIMIT`](crate::PAYLOAD_LIMIT).
    PayloadTooBig {
        /// The message's kind.
        kind: &'static str,
        /// The payload's size, in bytes.
        size: usize,
        /// The most it may be, in bytes: [`PAYLOAD_LIMIT`](crate::PAYLOAD_LIMIT).
        limit: usize,
    },
    /// A message's meta, `size` bytes, more than the 256 a meta may be.
    MetaTooBig {
        /// The message's kind.
        kind: &'static str,
        /// The meta's size, in bytes.
        size: usize,
        /// The most it may be, in bytes: [`META_LIMIT`](crate::META_LIMIT).
        limit: usize,
    },
    /// Text that is no player id, read as one with [`PlayerId`](crate::PlayerId)'s `FromStr` or
    /// `TryFrom<String>`: empty, or longer than any id the runtime takes.
    NotAPlayerId {
        /// The text's size, in bytes.
        size: usize,
        /// The most an id may be, in bytes.
        limit: usize,
    },
    /// A write, with [`Store::set`](crate::Store::set), [`delete`](crate::Store::delete) or
    /// [`delete_prefix`](crate::Store::delete_prefix), to a collection that is not the actor's:
    /// one whose name begins `sdk:`, the SDK's own, or `jamfox:`, the runtime's. Nothing was
    /// written.
    ReservedCollection {
        /// The collection's name.
        collection: String,
    },
    /// A value that could not be written, so nothing was stored or sent: a value for the store, a
    /// message's payload, or a `json` key, whose JSON cannot have a map whose keys are not strings.
    /// Its own `Serialize` failed, or it gave no length for a sequence or a map, which MessagePack
    /// writes first.
    Unwritable {
        /// What it was: `the value for <collection>/<key>`, or `the message <kind>`.
        what: String,
        /// serde's reason.
        reason: String,
    },
    /// A stored value that does not read as the type asked for, which is usually a value an
    /// earlier version of the game wrote, read by [`Store::get`](crate::Store::get) or a walk
    /// with [`Store::list`](crate::Store::list).
    ValueDoesNotFit {
        /// The collection the value is in.
        collection: String,
        /// The value's key.
        key: String,
        /// The type asked for, as Rust names it.
        ty: &'static str,
        /// serde's reason.
        reason: String,
    },
    /// [`Timer::repeat`](crate::Timer::repeat) with a period of zero, which would set the timer
    /// for now for ever. The timer was left as it was.
    ZeroPeriod {
        /// The timer's name.
        timer: String,
    },
    /// A key an actor type cannot have: its text, as the type writes it, is not 1 to 64 of `A-Z`,
    /// `a-z`, `0-9`, `-` and `_`, as a `String` with a space in it is, or a `json` key whose JSON
    /// is longer than about 48 bytes. No stub was made.
    NotAKey {
        /// The actor type's name.
        actor_type: &'static str,
        /// The key's text, as the type writes it.
        key: String,
    },
    /// A key whose text, as its actor type writes it, the type does not read back as a key, so a
    /// stub to it could not say its key: a key type whose `Key::from_key` does not read what its
    /// `to_key` writes, or a `json` key whose `Deserialize` does not read its `Serialize`. No stub
    /// was made.
    KeyUnread {
        /// The actor type's name.
        actor_type: &'static str,
        /// The key's text, as the type writes it.
        key: String,
    },
    /// A row the store refused for a reason this build of the SDK does not know, by the code the
    /// runtime answered: one a later runtime added, such as a quota. Nothing was stored.
    Refused {
        /// The collection the value was for.
        collection: String,
        /// The key the value was for.
        key: String,
        /// The runtime's code for the refusal, which is negative.
        code: i32,
    },
}

impl fmt::Display for Misuse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Misuse::ValueTooBig {
                collection,
                key,
                size,
            } => write!(
                f,
                "the value for {collection}/{key} is {size} bytes of MessagePack, more than the \
                 store keeps in one row; keep what grows as rows of their own, such as one a \
                 player or one an item"
            ),
            Misuse::NameTooLong { collection, key } => write!(
                f,
                "a row's collection name is {collection} bytes and its key {key} bytes, and the \
                 store takes neither past its limit for a name; name rows with identifiers, such \
                 as a kind of record and a player's id, and keep what is data in the value"
            ),
            Misuse::KindTooLong { kind, size, limit } => write!(
                f,
                "the message {kind}'s kind is {size} bytes, {} more than the {limit} a kind may \
                 be; give the type a shorter name, or #[serde(rename)] it",
                size.saturating_sub(*limit)
            ),
            Misuse::NoKind { what } => write!(
                f,
                "a message must be a struct or an enum variant, whose name is its kind, and this \
                 one is {what}; send a struct deriving Serialize that holds it"
            ),
            Misuse::EmptyKind => f.write_str(
                "a message's kind is empty, so a client could not tell what it was sent; remove \
                 the #[serde(rename = \"\")] that empties it",
            ),
            Misuse::RefusedKind => f.write_str(
                "a message's kind is Refused, which is the kind a refusal comes back as, so a \
                 client would take it for one; rename the type",
            ),
            Misuse::PayloadTooBig { kind, size, limit } => write!(
                f,
                "the message {kind} is {size} bytes of MessagePack, {} more than the {limit} ({} KiB) a \
                 message may carry; send it in parts",
                size.saturating_sub(*limit),
                limit / 1024
            ),
            Misuse::MetaTooBig { kind, size, limit } => write!(
                f,
                "a {kind}'s meta is {size} bytes, {} more than the {limit} it may be",
                size.saturating_sub(*limit)
            ),
            Misuse::NotAPlayerId { size, limit } => write!(
                f,
                "text of {size} bytes is no player id, which is 1 to {limit} bytes; a player's \
                 id comes from their connection, or back from a row keyed by one"
            ),
            Misuse::ReservedCollection { collection } => {
                let whose = if collection.starts_with("jamfox:") {
                    "the runtime's"
                } else {
                    "the SDK's"
                };
                write!(
                    f,
                    "the collection {collection} is {whose} own, for an actor to read and never \
                     to write; keep the actor's own rows in a collection whose name begins with \
                     neither sdk: nor jamfox:"
                )
            }
            Misuse::Unwritable { what, reason } => {
                write!(f, "{what} could not be written: {reason}")
            }
            Misuse::ValueDoesNotFit {
                collection,
                key,
                ty,
                reason,
            } => write!(
                f,
                "the value at {collection}/{key} does not fit {ty}: {reason}; a value an earlier \
                 version of the game wrote can be read as rmpv::Value, from the rmpv crate with \
                 its with-serde feature, to migrate it"
            ),
            Misuse::ZeroPeriod { timer } => write!(
                f,
                "timer {timer} was repeated with a period of zero, which would set it for now for \
                 ever; give it a period of at least a nanosecond"
            ),
            Misuse::NotAKey { actor_type, key } => write!(
                f,
                "{key:?} cannot be the key of a {actor_type} actor: a key is 1 to 64 of A-Z, a-z, \
                 0-9, - and _"
            ),
            Misuse::KeyUnread { actor_type, key } => write!(
                f,
                "{key:?}, a {actor_type} actor's key as its type writes it, does not read back as \
                 one, so a stub could not say its key; make the key type read what it writes"
            ),
            Misuse::Refused {
                collection,
                key,
                code,
            } => write!(
                f,
                "the runtime refused the value for {collection}/{key}, with code {code}, for a \
                 reason this build of the SDK does not know; rebuilding the game against a newer \
                 SDK may say more"
            ),
        }
    }
}

impl std::error::Error for Misuse {}
