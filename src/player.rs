//! Who players are: their ids, and what the platform tells an actor of each as they connect.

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
/// connect past. So an id a player wrote into a command that is longer fails to decode with the
/// command instead, which then does not run, and an id read off the wire that is longer is one the
/// runtime cannot have written. It is a quarter of the store's 256 bytes for a key, so a key that
/// joins an id to a prefix, such as `season.<player>`, always fits. The platform's own ids,
/// 26-character ULIDs, are shorter; the bound is the runtime's, not the platform's rule for ids.
pub(crate) const ID_LIMIT: usize = 64;

impl PlayerId {
    /// The id `id`, or `None` for `""`, which names nobody, and for an id longer than
    /// `ID_LIMIT`, which no player the runtime takes has. Every id the SDK reads, off the wire or
    /// out of a command, is made here, so a game never holds one no player could have.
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

/// A connected player: their id, and what the platform tells the actor of them as they connect.
///
/// [`on_connect`](crate::Actor::on_connect) is given one, and [`Ctx::players`](crate::Ctx::players)
/// lists everyone connected as one apiece. What it holds is as fresh as the player's latest
/// connect, not as what the platform says of them now: a player who changes their handle while
/// here is heard to connect again with the new `Player` only the next time their page connects to
/// the actor, as after a reconnect or a move, and until then the actor keeps the one it was given.
/// A player who has left is told of again only when they come back, so a profile a game stored
/// for them is as old as their last connect.
///
/// It is `#[non_exhaustive]`: a later release may tell the actor more of a player, as a field of
/// its own, so a game reads a `Player` and never makes one.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Player {
    /// Who the player is, as every handler names them.
    pub id: PlayerId,
    /// What the player shows of themselves: their handle.
    pub profile: Profile,
}

/// What a player shows of themselves, given with them as they connect
/// ([`Player::profile`]).
///
/// The platform may say more than this build reads: whatever `Profile` has no field for is
/// ignored, so a game built today keeps working as profiles grow, and a member added later takes
/// its default when the platform leaves it out. Every profile has a handle.
///
/// Only the SDK makes one, from what the platform says; a test makes one with
/// [`jamfox::test::profile`](crate::test::profile), to make a player with
/// ([`World::player_as`](crate::test::World::player_as)). It serializes as a map of its fields by
/// name, as the platform writes it.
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
    /// instance to know a row holding a handle always fits the store. `jamfox serve` and
    /// `jamfox::test::profile` take whatever they are told, so a test can still hand a game
    /// another.
    pub handle: String,
}

/// What the runtime carries with a player's connect, as the platform writes it: a map of sections
/// in the SDK's own encoding, MessagePack, as it writes a struct, of which this build reads
/// `profile` and passes over the rest, so that a section added later reaches a game built today as
/// nothing at all.
#[derive(Deserialize)]
#[cfg_attr(test, derive(Serialize))]
struct Document {
    profile: Profile,
}

/// The player `id`, as the document the runtime carried with them, `document`, says they are; or
/// why it does not read as one: not a map, with no `profile` holding a `handle`, or with bytes
/// after it.
pub(crate) fn player(id: PlayerId, document: &[u8]) -> Result<Player, String> {
    let Document { profile } = crate::encoding::from_bytes(document).map_err(|e| {
        format!(
            "the document of player/{id} does not read: {}",
            crate::encoding::said(&e)
        )
    })?;
    Ok(Player { id, profile })
}

/// A player whose handle is their id, `id`, as the SDK's own tests connect one.
#[cfg(test)]
pub(crate) fn named(id: &str) -> Player {
    Player {
        id: PlayerId::new(id.to_owned()).expect("a test names a player by an id"),
        profile: Profile {
            handle: id.to_owned(),
        },
    }
}

/// The document of a player whose handle is `handle`, as the platform writes it, for the SDK's
/// own tests.
#[cfg(test)]
pub(crate) fn document(handle: &str) -> Vec<u8> {
    crate::encoding::to_bytes(&Document {
        profile: Profile {
            handle: handle.to_owned(),
        },
    })
    .unwrap()
}

/// `value` written as MessagePack's own kinds, as a document another writer could make, for the
/// SDK's own tests of documents the SDK would not write.
#[cfg(test)]
pub(crate) fn written(value: serde_json::Value) -> Vec<u8> {
    rmp_serde::to_vec(&value).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alice() -> PlayerId {
        PlayerId::new("alice".to_owned()).unwrap()
    }

    fn alice_as(handle: &str) -> Player {
        Player {
            id: alice(),
            profile: Profile {
                handle: handle.to_owned(),
            },
        }
    }

    /// The document of a player whose handle is `ada-l`, byte for byte as the platform writes
    /// it: a map of one section, `profile`, itself a map of one member, `handle`.
    const ADA_L: &[u8] = b"\x81\xa7profile\x81\xa6handle\xa5ada-l";

    #[test]
    fn a_document_reads_as_its_profile_and_passes_over_what_this_build_does_not_know() {
        assert_eq!(player(alice(), ADA_L), Ok(alice_as("ada-l")));
        let fuller = written(serde_json::json!({
            "friends": [1, 2],
            "profile": {"avatar": "a.png", "handle": "ada"},
            "x": null,
        }));
        assert_eq!(player(alice(), &fuller), Ok(alice_as("ada")));
    }

    /// The SDK writes a document as the platform does, so a test's player is told of as a
    /// server's would be.
    #[test]
    fn the_sdk_writes_a_document_byte_for_byte_as_the_platform_does() {
        let document = Document {
            profile: alice_as("ada-l").profile,
        };
        assert_eq!(crate::encoding::to_bytes(&document).unwrap(), ADA_L);
    }

    #[test]
    fn a_document_with_no_profile_or_no_handle_or_that_is_no_map_does_not_read() {
        let cases = [
            (written(serde_json::json!({})), "missing field `profile`"),
            (
                written(serde_json::json!({"profile": {}})),
                "missing field `handle`",
            ),
            (
                written(serde_json::json!(42)),
                "invalid type: integer `42`, expected struct Document",
            ),
            (
                br#"{"profile":{"handle":"ada"}}"#.to_vec(),
                // JSON text is no MessagePack map: its `{` is MessagePack's integer 123.
                "invalid type: integer `123`, expected struct Document",
            ),
            (
                ADA_L[..ADA_L.len() - 1].to_vec(),
                "it ends part way through a value",
            ),
            (
                [ADA_L, &[0xc0]].concat(),
                "1 bytes are left over after the value",
            ),
        ];
        for (document, why) in cases {
            assert_eq!(
                player(alice(), &document),
                Err(format!("the document of player/alice does not read: {why}"))
            );
        }
    }
}
