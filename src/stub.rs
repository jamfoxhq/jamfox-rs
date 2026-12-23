//! Messages between actors: whom one goes to, what an actor that takes none takes, and why one did
//! not run.

use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::Misuse;
use crate::key::is_key;

/// An actor type, as [`actor_types!`](crate::actor_types) declares it: its name in `jamfox.toml`,
/// the messages it takes from other actors, and what its keys are and how they are written
/// ([`key`](crate::key)). Every crate that sends to it, and its own, names the same declaration,
/// so a sender and its receiver agree on the message by construction.
///
/// Only `actor_types!` implements it, so that a method added to it is never a game's to write:
///
/// ```compile_fail,E0277
/// enum Mine {}
/// impl jamfox::ActorType for Mine {
///     const NAME: &'static str = "mine";
///     type Message = jamfox::Nothing;
///     type Key = String;
///     fn encode(key: &String) -> Result<String, String> { Ok(key.clone()) }
///     fn decode(text: &str) -> Option<String> { Some(text.to_owned()) }
/// }
/// ```
pub trait ActorType: crate::__private::ActorType + 'static {
    /// Its name, as `jamfox.toml`'s `[actors.<name>]` has it.
    const NAME: &'static str;
    /// What it takes from other actors: an enum deriving `Serialize` and `Deserialize`, or
    /// [`Nothing`].
    type Message: Serialize + DeserializeOwned;
    /// What its keys are.
    type Key;
    /// `key` as the wire writes it, or why it cannot be written: serde's reason, for a `json` key.
    fn encode(key: &Self::Key) -> Result<String, String>;
    /// The key `text` writes, if it writes one.
    fn decode(text: &str) -> Option<Self::Key>;
}

/// An actor of an unknown type: what a [`Stub`] with no type parameter is, as
/// [`Actor::on_message`](crate::Actor::on_message) says a message came from.
pub enum AnyType {}

/// Another actor of the world, by its type and its key: what
/// [`Ctx::send_to`](crate::Ctx::send_to) sends to, `Stub<Table>`, made by `Table::new(key)`; and,
/// untyped, what [`Actor::on_message`](crate::Actor::on_message) says a message came from and
/// [`Actor::on_unhandled`](crate::Actor::on_unhandled) says one went to. Whatever reaches an actor
/// first, a stub opened or a message sent, makes it, and nothing is kept of a stub but its name, so
/// a stub kept in an actor's state is still good after a restart.
pub struct Stub<T = AnyType> {
    actor_type: String,
    key: String,
    of: PhantomData<fn() -> T>,
}

impl<T> Stub<T> {
    /// Its type's name.
    pub fn actor_type(&self) -> &str {
        &self.actor_type
    }

    /// Its key as the wire writes it.
    pub fn key_text(&self) -> &str {
        &self.key
    }

    /// Its name: its type and its key, `table.7`, as its address has it after `actor/`.
    pub fn name(&self) -> String {
        format!("{}.{}", self.actor_type, self.key)
    }

    /// The same actor, of no type the compiler knows.
    pub fn untyped(&self) -> Stub {
        Stub {
            actor_type: self.actor_type.clone(),
            key: self.key.clone(),
            of: PhantomData,
        }
    }
}

impl<T: ActorType> Stub<T> {
    /// The actor of type `T` with key `key`, or [`Misuse`] for a key it cannot have, making no
    /// stub: [`Misuse::NotAKey`] for a key whose text is not one the wire takes, 1 to 64 of `A-Z`,
    /// `a-z`, `0-9`, `-` and `_`, such as a `String` with a space in it or a `json` key whose JSON
    /// is longer than about 48 bytes; [`Misuse::Unwritable`] for a `json` key serde_json cannot
    /// write; and [`Misuse::KeyUnread`] for one whose text its type does not read back. A key
    /// that is one by construction, such as an integer, a [`PlayerId`](crate::PlayerId) or a
    /// fixed name, may `expect` it.
    pub fn new(key: impl Into<T::Key>) -> Result<Stub<T>, Misuse> {
        let key = T::encode(&key.into()).map_err(|reason| Misuse::Unwritable {
            what: format!("a key of a {} actor", T::NAME),
            reason,
        })?;
        // Refused here, where the game's own stack says which stub it was, rather than at every
        // send to it, which would come back as `NoSuchActor` long after.
        if !is_key(&key) {
            return Err(Misuse::NotAKey {
                actor_type: T::NAME,
                key,
            });
        }
        // So that every Stub<T> can say its key: `cast` and `Deserialize` make one only from a key
        // its type reads, and this checks the same.
        if T::decode(&key).is_none() {
            return Err(Misuse::KeyUnread {
                actor_type: T::NAME,
                key,
            });
        }
        Ok(Stub {
            actor_type: T::NAME.to_owned(),
            key,
            of: PhantomData,
        })
    }

    /// Its key.
    pub fn key(&self) -> T::Key {
        T::decode(&self.key).expect(
            "every Stub<T> has a key its type reads: new checks it, and cast and Deserialize read it",
        )
    }
}

impl Stub {
    /// The actor at `address`, `actor/` and its name, or `None` for another realm's address, or
    /// for a name whose type is no actor type's name or whose key is no key.
    pub(crate) fn at(address: &str) -> Option<Stub> {
        let name = address.strip_prefix("actor/")?;
        let (actor_type, key) = name.split_once('.')?;
        (is_type_name(actor_type) && is_key(key)).then(|| Stub {
            actor_type: actor_type.to_owned(),
            key: key.to_owned(),
            of: PhantomData,
        })
    }

    /// Whether it is an actor of type `T`.
    pub fn is<T: ActorType>(&self) -> bool {
        self.cast::<T>().is_some()
    }

    /// It as an actor of type `T`, if it is one: of that type, with a key that type reads and
    /// writes back the same.
    pub fn cast<T: ActorType>(&self) -> Option<Stub<T>> {
        let key = T::decode(&self.key)?;
        let written = T::encode(&key).is_ok_and(|text| text == self.key);
        (self.actor_type == T::NAME && written).then(|| Stub {
            actor_type: self.actor_type.clone(),
            key: self.key.clone(),
            of: PhantomData,
        })
    }
}

/// Whether `text` is an actor type's name as `jamfox.toml` may give one: a slug, 1 to 40 of `a-z`,
/// `0-9` and `-`, the first a letter or a digit. The rule is the platform's, copied, since the
/// SDK depends on no crate of the runtime's; a name past it is one no game can have.
pub(crate) fn is_type_name(text: &str) -> bool {
    let lowercase_or_digit = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    text.len() <= 40
        && text.as_bytes().split_first().is_some_and(|(first, rest)| {
            lowercase_or_digit(*first) && rest.iter().all(|b| lowercase_or_digit(*b) || *b == b'-')
        })
}

impl<T: ActorType> From<Stub<T>> for Stub {
    fn from(stub: Stub<T>) -> Stub {
        stub.untyped()
    }
}

impl<T> fmt::Display for Stub<T> {
    /// The stub's address, `actor/` and its name, as the platform names it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "actor/{}", self.name())
    }
}

impl<T> fmt::Debug for Stub<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Stub({self})")
    }
}

impl<T> Clone for Stub<T> {
    fn clone(&self) -> Stub<T> {
        Stub {
            actor_type: self.actor_type.clone(),
            key: self.key.clone(),
            of: PhantomData,
        }
    }
}

impl<T> PartialEq for Stub<T> {
    fn eq(&self, other: &Stub<T>) -> bool {
        (&self.actor_type, &self.key) == (&other.actor_type, &other.key)
    }
}

impl<T> Eq for Stub<T> {}

impl<T> PartialOrd for Stub<T> {
    fn partial_cmp(&self, other: &Stub<T>) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<T> Ord for Stub<T> {
    fn cmp(&self, other: &Stub<T>) -> Ordering {
        (&self.actor_type, &self.key).cmp(&(&other.actor_type, &other.key))
    }
}

impl<T> Hash for Stub<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (&self.actor_type, &self.key).hash(state);
    }
}

/// As its address, so that an actor can keep stubs in its state.
impl<T> Serialize for Stub<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

/// From its address, refused when it names no actor.
impl<'de> Deserialize<'de> for Stub {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Stub, D::Error> {
        let address = String::deserialize(deserializer)?;
        Stub::at(&address)
            .ok_or_else(|| serde::de::Error::custom(format!("{address:?} names no actor")))
    }
}

/// From its address, refused when it names no actor of type `T`.
impl<'de, T: ActorType> Deserialize<'de> for Stub<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Stub<T>, D::Error> {
        let stub = Stub::deserialize(deserializer)?;
        stub.cast().ok_or_else(|| {
            serde::de::Error::custom(format!("{stub} is no actor of type {}", T::NAME))
        })
    }
}

/// Declares a game's actor types, once, in a crate every actor crate of the game depends on: each
/// one's Rust name, its name in `jamfox.toml`, the [`Message`](ActorType::Message) it takes, and
/// its key type, written as its own text (`key String`, `key PlayerId`, `key u64`, or `key Main`
/// for a type with one actor, [`Main`](crate::Main)) or as JSON
/// (`key json (i32, i32)`, for any serde type), as [`key`](crate::key) says.
///
/// ```
/// # use serde::{Deserialize, Serialize};
/// # #[derive(Serialize, Deserialize)] pub enum ToTable { Seat }
/// # #[derive(Serialize, Deserialize)] pub enum ToRegion { Arrive }
/// jamfox::actor_types! {
///     pub Lobby = "lobby": jamfox::Nothing, key jamfox::Main;
///     pub Table = "table": ToTable, key String;
///     pub Region = "region": ToRegion, key json (i32, i32);
/// }
///
/// let table = Table::new("7")?;
/// assert_eq!(table.to_string(), "actor/table.7");
/// assert_eq!(Region::new((4, 7))?.to_string(), "actor/region.WzQsN10");
/// assert_eq!(Lobby::new(jamfox::Main)?.to_string(), "actor/lobby.main");
/// assert!(Table::new("table 7").is_err());
/// # Ok::<(), jamfox::Misuse>(())
/// ```
///
/// Each makes a type with a `new(key)`, the [`Stub`] to that actor or [`Misuse`] for a key it
/// cannot have, and an actor of the type says so with `type Type = Table;` in its
/// [`Actor`](crate::Actor) impl.
#[macro_export]
macro_rules! actor_types {
    () => {};
    ($(#[$meta:meta])* $vis:vis $rust:ident = $name:literal : $message:ty, key json $key:ty; $($rest:tt)*) => {
        $crate::__actor_type!($(#[$meta])* $vis $rust, $name, $message, $key, $crate::key::Json);
        $crate::actor_types!($($rest)*);
    };
    ($(#[$meta:meta])* $vis:vis $rust:ident = $name:literal : $message:ty, key $key:ty; $($rest:tt)*) => {
        $crate::__actor_type!($(#[$meta])* $vis $rust, $name, $message, $key, $crate::key::Text);
        $crate::actor_types!($($rest)*);
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __actor_type {
    ($(#[$meta:meta])* $vis:vis $rust:ident, $name:literal, $message:ty, $key:ty, $encoding:ty) => {
        $(#[$meta])*
        #[doc = concat!("The actor type `", $name, "`: `", stringify!($rust), "::new(key)` is the stub to one of its actors.")]
        $vis enum $rust {}

        impl $crate::__private::ActorType for $rust {}

        impl $crate::ActorType for $rust {
            const NAME: &'static str = $name;
            type Message = $message;
            type Key = $key;

            fn encode(key: &$key) -> ::std::result::Result<::std::string::String, ::std::string::String> {
                <$encoding as $crate::key::Encoding<$key>>::encode(key)
            }

            fn decode(text: &str) -> ::std::option::Option<$key> {
                <$encoding as $crate::key::Encoding<$key>>::decode(text)
            }
        }

        impl $rust {
            /// The stub to this type's actor with key `key`, which whatever reaches it first makes,
            /// or [`Misuse`]($crate::Misuse) for a key it cannot have, as
            /// [`Stub::new`]($crate::Stub::new) says.
            // A type declared for its own actor alone may be sent to by nothing.
            #[allow(dead_code)]
            $vis fn new(
                key: impl ::std::convert::Into<$key>,
            ) -> ::std::result::Result<$crate::Stub<$rust>, $crate::Misuse> {
                $crate::Stub::new(key)
            }
        }
    };
}

/// The [`Message`](ActorType::Message) of an actor type that takes no messages from other actors: an
/// enum with no variants, so no message runs: each is answered as one the SDK could not read,
/// naming none it takes.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nothing {}

/// Why a message an actor sent another did not run, as
/// [`Actor::on_unhandled`](crate::Actor::on_unhandled) is told. The runtime may name reasons this
/// build does not know, and a later SDK may know them by name, so a `match` needs an arm for the
/// rest.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Unhandled {
    /// The receiver's `on_message` refused it, with this reason, as a player's command is refused.
    Refused(Reason),
    /// The game has no actor of the type it was sent to.
    NoSuchActor,
    /// It is larger than a message may be: a kind and a meta of at most 256 bytes and a payload of
    /// at most 64 KiB. [`send_to`](crate::Ctx::send_to) returns [`Misuse`](crate::Misuse) rather
    /// than send one past those, so an actor built with this SDK hears this only from a platform
    /// whose bounds are lower.
    TooBig,
    /// The receiver's handler crashed on it alone, so it was dropped; or the receiver, its store
    /// holding nothing, as one that has never started, failed to start so many times in a row,
    /// about four minutes' worth, that it was given up and deleted, and the next message to its key
    /// makes it afresh.
    Failed,
    /// Its receiver was never made, its world holding as many actors as a world may.
    TooManyActors,
    /// The receiver did not run it, and said why in this sentence. Its SDK says so when its build
    /// could not read it, a variant the receiver's `Message` does not have say, or the receiver had
    /// ended before it was handled. The runtime says `the game cannot run just now, so this command
    /// did not run` when the receiver has saved state and has failed to start many times in a row.
    NotRun(String),
    /// It will never be delivered, for a reason a newer runtime gives that this build does not
    /// know: the runtime's word for it.
    Undelivered(String),
}

impl fmt::Display for Unhandled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unhandled::Refused(reason) => write!(f, "refused: {reason}"),
            Unhandled::NoSuchActor => f.write_str("the game has no such actor"),
            Unhandled::TooBig => f.write_str("it is larger than a message may be"),
            Unhandled::Failed => f.write_str("the receiver crashed on it, or could not start"),
            Unhandled::TooManyActors => f.write_str("its world holds as many actors as it may"),
            Unhandled::NotRun(why) => write!(f, "not run: {why}"),
            Unhandled::Undelivered(why) => write!(f, "undelivered: {why}"),
        }
    }
}

/// Why another actor refused a message, as [`Unhandled::Refused`] carries it: whatever its
/// `on_message` refused with, in the SDK's encoding, which [`read`](Reason::read) reads as the type
/// the receiver refused with.
///
/// ```
/// # use jamfox::{Reason, Unhandled};
/// fn said(why: &Unhandled) -> Option<String> {
///     match why {
///         // A refusal with a string, as `state.refuse("the table is full")` and the SDK's own
///         // sentences are.
///         Unhandled::Refused(reason) => reason.read::<String>().ok(),
///         _ => None,
///     }
/// }
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct Reason(Vec<u8>);

impl Reason {
    pub(crate) fn new(bytes: Vec<u8>) -> Reason {
        Reason(bytes)
    }

    /// The reason, read as a `T`, or why it is no `T`, a refusal with a struct read as a string,
    /// say, in the words a store's read gives.
    pub fn read<T: DeserializeOwned>(&self) -> Result<T, String> {
        crate::encoding::from_bytes(&self.0).map_err(|e| crate::encoding::said(&e))
    }

    /// The reason as the receiver's SDK wrote it.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// The reason as JSON writes it, `"the table is full"` or `{"seats":4}`, so that a line on stderr
/// can say it whatever its type; a reason JSON cannot hold, such as a map keyed by pairs, is said
/// as its length.
impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.read::<serde_json::Value>() {
            Ok(value) => write!(f, "{value}"),
            Err(_) => write!(f, "{} bytes that JSON cannot say", self.0.len()),
        }
    }
}

impl fmt::Debug for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Reason({self})")
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::key::Key;
    use crate::{Misuse, PlayerId};

    crate::actor_types! {
        Table = "table": crate::Nothing, key String;
        Seat = "seat": crate::Nothing, key PlayerId;
        Region = "region": crate::Nothing, key json Vec<u8>;
        Pairs = "pairs": crate::Nothing, key json BTreeMap<(u8, u8), u8>;
        Street = "street": crate::Nothing, key OneWay;
    }

    #[test]
    fn a_key_the_wire_takes_makes_a_stub() {
        assert_eq!(Table::new("7").unwrap().to_string(), "actor/table.7");
        let key = "a".repeat(64);
        assert_eq!(Table::new(key.clone()).unwrap().key(), key);
        let player = PlayerId::new("01JAMFOXPLAYER".to_owned()).unwrap();
        assert_eq!(Seat::new(player).unwrap().key_text(), "01JAMFOXPLAYER");
    }

    #[test]
    fn a_string_key_with_a_space_is_not_a_key() {
        let misuse = Table::new("table 7").unwrap_err();
        assert_eq!(
            misuse,
            Misuse::NotAKey {
                actor_type: "table",
                key: "table 7".to_owned()
            }
        );
        assert_eq!(
            misuse.to_string(),
            "\"table 7\" cannot be the key of a table actor: a key is 1 to 64 of A-Z, a-z, 0-9, - \
             and _"
        );
    }

    #[test]
    fn an_empty_key_is_not_a_key() {
        assert_eq!(
            Table::new(""),
            Err(Misuse::NotAKey {
                actor_type: "table",
                key: String::new()
            })
        );
    }

    #[test]
    fn a_json_key_too_long_to_write_is_not_a_key() {
        assert!(matches!(
            Region::new(vec![0; 40]),
            Err(Misuse::NotAKey {
                actor_type: "region",
                ..
            })
        ));
    }

    #[test]
    fn a_json_key_serde_json_cannot_write_is_unwritable() {
        assert_eq!(
            Pairs::new(BTreeMap::from([((1, 2), 3)])),
            Err(Misuse::Unwritable {
                what: "a key of a pairs actor".to_owned(),
                reason: "key must be a string".to_owned()
            })
        );
    }

    #[test]
    fn an_address_whose_type_is_no_slug_is_no_stub() {
        use crate::Stub;

        assert_eq!(Stub::at("actor/table.7").unwrap().actor_type(), "table");
        assert_eq!(Stub::at("actor/7-seas.x").unwrap().actor_type(), "7-seas");
        let longest = format!("actor/{}.k", "a".repeat(40));
        assert!(Stub::at(&longest).is_some());
        for address in [
            "actor/.7",
            "actor/a/b.7",
            "actor/Table.7",
            "actor/-table.7",
            "actor/ta_ble.7",
            "actor/tablé.7",
            &format!("actor/{}.k", "a".repeat(41)),
        ] {
            assert!(Stub::at(address).is_none(), "{address}");
        }
    }

    /// A key type that writes what it does not read.
    #[derive(Clone)]
    struct OneWay;

    impl Key for OneWay {
        fn to_key(&self) -> String {
            "one-way".to_owned()
        }

        fn from_key(_: &str) -> Option<OneWay> {
            None
        }
    }

    #[test]
    fn a_key_its_type_does_not_read_back_is_unread() {
        assert_eq!(
            Street::new(OneWay),
            Err(Misuse::KeyUnread {
                actor_type: "street",
                key: "one-way".to_owned()
            })
        );
    }
}
