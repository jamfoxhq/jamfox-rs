//! Who players are: their ids, and what the platform says about them.

use std::borrow::Borrow;
use std::fmt;
use std::ops::Deref;
use std::str::FromStr;

use serde::de::{self, Unexpected};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::Misuse;

/// A player's id: stable, opaque, and never empty.
///
/// The platform chooses it, and it means nothing to a person; [`Profile::handle`] is what to show
/// them. It serializes as a plain string, so it can key a map. Deserializing refuses `""`,
/// and an id longer than 64 bytes, and there is no default, so a seat nobody has taken is an
/// `Option<PlayerId>`:
///
/// ```compile_fail,E0599
/// let nobody = jamfox::PlayerId::default();
/// ```
///
/// The sender of a command is [`on_command`](crate::Actor::on_command)'s `player`. A `PlayerId`
/// inside a command names someone else, and proves nothing about who sent it.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct PlayerId(String);

/// The longest id, in bytes, a `PlayerId` is: the runtime's `PLAYER_ID_LIMIT`, which it refuses a
/// connect past, and no longer than a request's meta may be (`META_LIMIT`), where a profile lookup
/// carries the id, a longer meta faulting the outbox and crashing the quantum that asked. So an id
/// a player wrote into a command, which a game may well ask the platform about, fails to decode
/// with the command instead, which then does not run, and an id read off the wire that is longer is one the runtime cannot have
/// written. It is a quarter of the store's 256 bytes for a key, so a key that joins an id to a
/// prefix, such as `season.<player>`, always fits. The platform's own ids, 26-character ULIDs, are
/// shorter; the bound is the runtime's, not the platform's rule for ids.
pub(crate) const ID_LIMIT: usize = 64;

impl PlayerId {
    /// The id `id`, or `None` for `""`, which names nobody, and for an id longer than
    /// `ID_LIMIT`, which no player the runtime takes has. Every id the SDK reads, off the wire or
    /// out of a command, is made here, so a game never holds one it could not ask about.
    pub(crate) fn new(id: String) -> Option<PlayerId> {
        if id.is_empty() || id.len() > ID_LIMIT {
            return None;
        }
        Some(PlayerId(id))
    }

    /// The id, as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An id read back from text, such as the key of a row keyed by player, which the store gives
/// back as a `String`: refused with [`Misuse::NotAPlayerId`], as the wire's ids are refused, when
/// it is empty or longer than any id the runtime takes.
///
/// A `PlayerId` made this way proves nothing about who is connected, or that the player exists:
/// it is only text that has the shape of an id. Who sent a command is what the connection says,
/// [`on_command`](crate::Actor::on_command)'s `player`.
///
/// ```
/// use jamfox::PlayerId;
///
/// let alice: PlayerId = "01J9Z3K5V8Q2W7X4R6T1Y0B3NM".parse()?;
/// assert_eq!(alice, "01J9Z3K5V8Q2W7X4R6T1Y0B3NM");
/// assert!(PlayerId::try_from(String::new()).is_err());
/// # Ok::<(), jamfox::Misuse>(())
/// ```
impl TryFrom<String> for PlayerId {
    type Error = Misuse;

    fn try_from(id: String) -> Result<PlayerId, Misuse> {
        let size = id.len();
        PlayerId::new(id).ok_or(Misuse::NotAPlayerId {
            size,
            limit: ID_LIMIT,
        })
    }
}

/// An id read back from text, as `TryFrom<String>` reads one, and proving no more.
impl FromStr for PlayerId {
    type Err = Misuse;

    fn from_str(id: &str) -> Result<PlayerId, Misuse> {
        PlayerId::try_from(id.to_owned())
    }
}

/// A copy, so that a stub keyed by a player is `Character::new(&player)`.
impl From<&PlayerId> for PlayerId {
    fn from(player: &PlayerId) -> PlayerId {
        player.clone()
    }
}

impl fmt::Display for PlayerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Deref for PlayerId {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for PlayerId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for PlayerId {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl PartialEq<str> for PlayerId {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for PlayerId {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl Serialize for PlayerId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for PlayerId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        if id.len() > ID_LIMIT {
            let expected = format!("a player id, which is at most {ID_LIMIT} bytes");
            return Err(de::Error::invalid_length(id.len(), &expected.as_str()));
        }
        PlayerId::new(id).ok_or_else(|| {
            de::Error::invalid_value(Unexpected::Str(""), &"a player id, which is never empty")
        })
    }
}

/// What the platform says about a player, in answer to
/// [`Ctx::ask_profile`](crate::Ctx::ask_profile).
///
/// The platform may say more than this build reads: whatever `Profile` has no field for is
/// ignored, so a game built today keeps working as profiles grow. Every profile has a handle, so a
/// document without one does not read, and the lookup is answered
/// [`Unavailable`](ProfileError::Unavailable) rather than with a blank name; a member added later
/// takes its default when the platform leaves it out.
///
/// Only the SDK makes one, from the platform's document; a test makes one with
/// [`jamfox::test::profile`](crate::test::profile), to answer a lookup with. It serializes as that
/// document, a map of its fields by name, which is what lets
/// [`Reply::found`](crate::test::Reply::found) take it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Profile {
    /// The player's handle: the public name they are known by, on Jamfox and in every game, which
    /// is theirs alone on the platform and which they may change. It is what a game shows where it
    /// would otherwise show their id.
    ///
    /// The platform guarantees its shape: 1 to 40 bytes, each a lowercase ASCII letter, a digit or
    /// a hyphen, the first a letter or a digit. A handle is also the slug of the player's personal
    /// team, which games are named under, so it keeps a slug's rule. A game may rely on it, for
    /// instance to know a row holding a handle always fits the store. `jamfox serve`,
    /// `jamfox::test::profile` and `jamfox::test::reply` take whatever they are told, so a test can
    /// still hand a game another.
    pub handle: String,
}

/// Why there is no [`Profile`]. A later SDK may tell more reasons apart, so a `match` needs an arm
/// for the rest.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProfileError {
    /// The platform has no such player: an id nobody has, or an account that has gone. Asking
    /// again will not change it.
    NotFound,
    /// The platform could not answer now, for the reason given: it failed or timed itself out,
    /// this runtime serves no profiles, the actor already had as many requests outstanding as it
    /// may, or the reply could not be read. Asking again later may work.
    Unavailable(String),
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProfileError::NotFound => f.write_str("the platform has no such player"),
            ProfileError::Unavailable(reason) => {
                write!(f, "the platform could not answer: {reason}")
            }
        }
    }
}

impl std::error::Error for ProfileError {}
