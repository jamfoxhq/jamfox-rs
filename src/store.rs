//! The durable key/value store, its values as MessagePack.

use std::any::type_name;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::Misuse;
use crate::sys::{self, Refused};

/// The actor's durable key/value store: rows of values, each under a collection and a key,
/// committed with each quantum and kept across instances.
///
/// A row is small: a value of at most 4 KiB of MessagePack, under a collection's name and a key of
/// at most 256 bytes each, which [`set`](Store::set) returns [`Misuse`] past. What grows is kept as
/// rows of its own.
///
/// A value is stored as MessagePack, with a struct written as a map from its field names, so a
/// value an earlier version of its type wrote reads as serde's attributes say: a field added since
/// reads with `#[serde(default)]`, and a field removed since is ignored. NaN and the
/// infinities read back as themselves, and a map's keys need not be strings. It is the encoding
/// the SDK sends messages in, so a type that writes itself one way for people and another for
/// machines, such as a uuid or a date, is stored as its text, as a page is sent it. Binary data is
/// smaller in a field marked [`jamfox::bytes`](crate::bytes).
///
/// A handler reaches it through [`Ctx::store`](crate::Ctx::store) to read and
/// [`Ctx::store_mut`](crate::Ctx::store_mut) to write, and `start` and `resume` through
/// [`Setup`](crate::Setup) likewise, and a test through [`jamfox::test::store`](crate::test::store),
/// which an actor cannot call: `jamfox build` refuses an actor that does. There is no other way to
/// one:
///
/// ```compile_fail,E0451
/// let store = jamfox::Store { _private: () };
/// ```
///
/// Collections whose names begin `jamfox:` are the runtime's. `jamfox:timers` reads as the timers
/// that stand, but its values are instants as 8 bytes, not MessagePack, so
/// [`Ctx::timers`](crate::Ctx::timers) is the way to read it. Collections whose names begin `sdk:`
/// are this SDK's: a [`Snapshot`](crate::Snapshot) actor's state is kept in `sdk:state`, a
/// timer's handler's change to its own timer, while it works in parts, in `sdk:held`, and each
/// [repeating](crate::Ctx::set_repeating_timer) timer's period in `sdk:repeating`. An actor may
/// read them, and a write to one returns [`Misuse::ReservedCollection`], writing nothing.
pub struct Store {
    _private: (),
}

/// What the names of the SDK's own collections begin with.
///
/// The SDK writes them itself: a Snapshot actor's state is saved in one, and the save is skipped
/// when the state's encoding is the row the SDK last read or wrote, which it does not read from the
/// store again. So an actor's own write to one would be committed unnoticed, and the next instance
/// would restore the row the actor wrote, or make a new state where it deleted the row, rather than
/// the state it was.
const SDK: &str = "sdk:";

/// What the names of the runtime's own collections begin with. The runtime crashes a quantum that
/// writes to one, so the SDK refuses the write first, where the game can hear why.
const RUNTIME: &str = "jamfox:";

impl Store {
    /// The one `Store`, which lives in the one `Ctx`, or a test's.
    pub(crate) fn new() -> Store {
        Store { _private: () }
    }

    /// The value at `collection`/`key`, or `None` when there is none, as there never is under a
    /// name longer than the store takes.
    ///
    /// A value that does not decode as a `T` is [`Misuse::ValueDoesNotFit`], which is usually a
    /// value written by an earlier version of the game. Reading it as an `rmpv::Value` (the `rmpv`
    /// crate, with its `with-serde` feature) is how to migrate it. In `start` and `resume`, whose
    /// error fails the start, `?` passes it on:
    ///
    /// ```no_run
    /// # use jamfox::{Error, Setup};
    /// # fn start(setup: &mut Setup) -> Result<u64, Error> {
    /// let turn = setup.store().get::<u64>("game", "turn")?.unwrap_or(0);
    /// # Ok(turn)
    /// # }
    /// ```
    pub fn get<T: DeserializeOwned>(
        &self,
        collection: &str,
        key: &str,
    ) -> Result<Option<T>, Misuse> {
        sys::get(collection, key)
            .map(|value| decode(collection, key, &value))
            .transpose()
    }

    /// The rows of `collection` whose keys start with `prefix`, in bytewise key order, read from
    /// the store a page at a time as the walk reaches them. An empty prefix walks the whole
    /// collection.
    ///
    /// Each row is its key and its value, or [`Misuse::ValueDoesNotFit`], naming the key, for a
    /// value that does not decode as a `T`, as [`get`](Store::get) says. The walk goes on past
    /// such a row, so a game that migrates rows can read the rest. A game that does not may stop
    /// at the first, as collecting into a `Result` does, or in `start` with `?`:
    ///
    /// ```no_run
    /// # use jamfox::{Error, Setup};
    /// # use std::collections::BTreeMap;
    /// # fn start(setup: &mut Setup) -> Result<BTreeMap<String, u64>, Error> {
    /// let scores = setup.store().list::<u64>("scores", "").collect::<Result<BTreeMap<_, _>, _>>()?;
    /// # Ok(scores)
    /// # }
    /// ```
    ///
    /// The walk borrows nothing, so a handler may write while it walks, and deleting a row once the
    /// walk has handed it out is safe:
    ///
    /// ```no_run
    /// # use jamfox::Ctx;
    /// # fn sweep(ctx: &mut Ctx) {
    /// for row in ctx.store().list::<bool>("invitations", "") {
    ///     match row {
    ///         Ok((key, true)) => {
    ///             ctx.store_mut()
    ///                 .delete("invitations", &key)
    ///                 .expect("invitations is the actor's own collection");
    ///         }
    ///         Ok(_) => {}
    ///         Err(misuse) => eprintln!("{misuse}"),
    ///     }
    /// }
    /// # }
    /// ```
    ///
    /// A row written or deleted ahead of the walk may or may not be seen, since the page it falls
    /// in may already have been read.
    pub fn list<T: DeserializeOwned>(
        &self,
        collection: &str,
        prefix: &str,
    ) -> impl Iterator<Item = Result<(String, T), Misuse>> + use<T> {
        let rows = sys::rows(collection, prefix);
        let collection = collection.to_owned();
        rows.map(move |(key, value)| {
            let value = decode(&collection, &key, &value)?;
            Ok((key, value))
        })
    }

    /// Stores `value` at `collection`/`key`, as MessagePack, replacing any value there.
    ///
    /// A row is small: the store refuses a value over its limit, 4 KiB of MessagePack, and a
    /// collection's name or a key over its limit, 256 bytes each, and this returns
    /// [`Misuse`] for either, with nothing stored and any value already there kept. The limits are
    /// the runtime's, so a runtime that raises them raises them for every game. A later runtime may
    /// refuse a row for a reason this build does not know, which is [`Misuse::Refused`]. A write
    /// to a collection that is not the actor's is [`Misuse::ReservedCollection`], and a value whose
    /// `Serialize` fails is [`Misuse::Unwritable`]; nothing is stored for either. State that grows,
    /// such as a list of players or of moves, is kept as rows of its own, one a player or one an
    /// item, and walked with [`list`](Store::list):
    ///
    /// ```no_run
    /// # use jamfox::{Ctx, PlayerId};
    /// # use serde::Serialize;
    /// #[derive(Serialize)]
    /// struct Score { points: u64 }
    ///
    /// fn scored(ctx: &mut Ctx, player: &PlayerId, points: u64) {
    ///     // A score is a few bytes and a player's id at most 64, so neither can be too big.
    ///     ctx.store_mut()
    ///         .set("scores", player, &Score { points })
    ///         .expect("a score and a player's id are within the store's limits");
    /// }
    /// ```
    #[must_use = "the store refuses a row that is too big, and the game says what to do instead"]
    pub fn set<T: Serialize + ?Sized>(
        &mut self,
        collection: &str,
        key: &str,
        value: &T,
    ) -> Result<(), Misuse> {
        writable(collection)?;
        let value = to_bytes(value).map_err(|e| Misuse::Unwritable {
            what: format!("the value for {collection}/{key}"),
            reason: e.to_string(),
        })?;
        sys::set(collection, key, &value).map_err(|refused| match refused {
            Refused::Value => Misuse::ValueTooBig {
                collection: collection.to_owned(),
                key: key.to_owned(),
                size: value.len(),
            },
            Refused::Name => Misuse::NameTooLong {
                collection: collection.len(),
                key: key.len(),
            },
            Refused::Other(code) => Misuse::Refused {
                collection: collection.to_owned(),
                key: key.to_owned(),
                code,
            },
        })
    }

    /// Removes the value at `collection`/`key`, and says whether there was one; or
    /// [`Misuse::ReservedCollection`], removing nothing, for a collection that is not the actor's.
    #[must_use = "a delete from a collection that is not the actor's removes nothing"]
    pub fn delete(&mut self, collection: &str, key: &str) -> Result<bool, Misuse> {
        writable(collection)?;
        Ok(sys::delete(collection, key))
    }

    /// Removes every row of `collection` whose key starts with `prefix`, and says how many went;
    /// or [`Misuse::ReservedCollection`], removing nothing, for a collection that is not the
    /// actor's. An empty prefix empties the collection.
    #[must_use = "a delete from a collection that is not the actor's removes nothing"]
    pub fn delete_prefix(&mut self, collection: &str, prefix: &str) -> Result<u64, Misuse> {
        writable(collection)?;
        Ok(sys::delete_prefix(collection, prefix))
    }
}

/// Refuses a write to a collection that is not the actor's: one of the SDK's own, which the SDK
/// writes through `sys`, never through a `Store`, or one of the runtime's, which the runtime would
/// crash the quantum for. So only an actor's write meets this, before anything reaches the runtime.
fn writable(collection: &str) -> Result<(), Misuse> {
    if collection.starts_with(SDK) || collection.starts_with(RUNTIME) {
        return Err(Misuse::ReservedCollection {
            collection: collection.to_owned(),
        });
    }
    Ok(())
}

/// A stored value, read as a `T`. A value that does not fit is one an earlier version of the game
/// wrote, which only the game can migrate, so the error says how to read it.
fn decode<T: DeserializeOwned>(collection: &str, key: &str, value: &[u8]) -> Result<T, Misuse> {
    from_bytes(value).map_err(|e| Misuse::ValueDoesNotFit {
        collection: collection.to_owned(),
        key: key.to_owned(),
        ty: type_name::<T>(),
        reason: crate::encoding::said(&e),
    })
}

/// `value` as the store holds it: the SDK's [encoding](crate::encoding), as it sends messages in.
/// A Snapshot actor's state is written this way too.
pub(crate) fn to_bytes<T: Serialize + ?Sized>(
    value: &T,
) -> Result<Vec<u8>, rmp_serde::encode::Error> {
    crate::encoding::to_bytes(value)
}

/// A value as the store holds it, read as a `T`.
pub(crate) fn from_bytes<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, rmp_serde::decode::Error> {
    crate::encoding::from_bytes(bytes)
}
