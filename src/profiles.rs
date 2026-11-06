//! Asking the platform who a player is: the wire of `jamfox/profiles`, a service of the runtime's
//! that the platform serves.
//!
//! A `Lookup` carries the player's id twice: as its payload, `text(player)`, which the platform
//! reads, and as its meta, which the reply carries back as it was. So the SDK keeps nothing
//! between a lookup and its reply, which may reach an instance that never asked: the reply's meta
//! says whom it is about, and its kind which of the three replies it is.

use crate::frame::{Address, Channel, Out, Payload, Reader};
use crate::{PlayerId, Profile, ProfileError};

/// The service's name, under the runtime's realm.
pub(crate) const SERVICE: &str = "profiles";

/// The one kind of request the service takes.
pub(crate) const LOOKUP: &str = "Lookup";

/// The kinds of its replies: a profile; no such player; and none now, which is the one reply any
/// of the runtime's services may give.
pub(crate) const FOUND: &str = "Found";
pub(crate) const NOT_FOUND: &str = "NotFound";
pub(crate) const UNAVAILABLE: &str = "Unavailable";

/// Writes the lookup that asks the platform who `player` is into `channel`'s outbox.
pub(crate) fn look_up(channel: &mut Channel, player: &PlayerId) {
    let payload = Payload::default().text(player).into_bytes();
    channel.push(&Out {
        to: &[Address::jamfox(SERVICE)],
        kind: LOOKUP,
        meta: player.as_bytes(),
        payload: &payload,
    });
}

/// Whom a reply is about: its meta, which the lookup it replies to wrote as a player's id. `None`
/// when the meta is no player's id, which no lookup this build makes can have.
pub(crate) fn about(meta: &[u8]) -> Option<PlayerId> {
    PlayerId::new(std::str::from_utf8(meta).ok()?.to_owned())
}

/// A reply, read: `kind` says which of the three it is, and `payload` holds the profile's JSON
/// document, nothing, or the reason there is none, and after it whatever a newer runtime
/// appended, which is passed over. A reply whose payload does not read, or of a
/// kind this build does not know, is still the one reply its lookup was owed, so it is
/// `Unavailable`, saying why, rather than nothing at all.
pub(crate) fn reply(kind: &str, payload: &[u8]) -> Result<Profile, ProfileError> {
    read(kind, payload).unwrap_or_else(|why| {
        Err(ProfileError::Unavailable(format!(
            "the profile could not be read: {why}"
        )))
    })
}

/// The reply of `kind` whose payload is `payload`, or why the payload does not read as what that
/// kind carries.
fn read(kind: &str, payload: &[u8]) -> Result<Result<Profile, ProfileError>, String> {
    let mut fields = Reader::new(payload);
    match kind {
        FOUND => {
            let document = fields.bytes("document")?;
            let profile = serde_json::from_slice(document).map_err(|e| e.to_string())?;
            Ok(Ok(profile))
        }
        NOT_FOUND => Ok(Err(ProfileError::NotFound)),
        UNAVAILABLE => {
            let reason = fields.text("reason")?;
            Ok(Err(ProfileError::Unavailable(reason.to_owned())))
        }
        other => Ok(Err(ProfileError::Unavailable(format!(
            "the runtime replied {other:?}, which this build does not know; rebuild the game against \
             this runtime"
        )))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(handle: &str) -> Profile {
        Profile {
            handle: handle.to_owned(),
        }
    }

    fn player(id: &str) -> PlayerId {
        PlayerId::new(id.to_owned()).unwrap()
    }

    /// A `Found` whose document is `document`.
    fn found(document: &[u8]) -> Result<Profile, ProfileError> {
        reply("Found", &Payload::default().bytes(document).into_bytes())
    }

    fn unavailable(reason: &str) -> Result<Profile, ProfileError> {
        Err(ProfileError::Unavailable(reason.to_owned()))
    }

    #[test]
    fn a_profile_found_reads_what_this_build_knows_and_ignores_the_rest() {
        assert_eq!(
            found(br#"{"handle":"alice","avatar":"a.png"}"#),
            Ok(named("alice"))
        );
    }

    #[test]
    fn a_profile_without_a_handle_is_unavailable_saying_why() {
        assert_eq!(
            found(b"{}"),
            unavailable("the profile could not be read: missing field `handle` at line 1 column 2")
        );
    }

    #[test]
    fn a_profile_that_is_not_a_profile_is_unavailable_saying_why() {
        assert_eq!(
            found(b"42"),
            unavailable(
                "the profile could not be read: invalid type: integer `42`, expected struct \
                 Profile at line 1 column 2"
            )
        );
    }

    #[test]
    fn a_player_the_platform_does_not_have_is_not_found() {
        assert_eq!(reply("NotFound", b""), Err(ProfileError::NotFound));
    }

    #[test]
    fn an_unavailable_reply_carries_its_reason() {
        let payload = Payload::default().text("the platform is down").into_bytes();
        assert_eq!(
            reply("Unavailable", &payload),
            unavailable("the platform is down")
        );
    }

    #[test]
    fn a_reply_kind_this_build_does_not_know_is_unavailable_saying_so() {
        assert_eq!(
            reply("Maybe", b"{}"),
            unavailable(
                "the runtime replied \"Maybe\", which this build does not know; rebuild the game \
                 against this runtime"
            )
        );
    }

    /// A field a newer runtime appends to a reply is passed over: each reply reads as it would
    /// without it.
    #[test]
    fn a_reply_with_a_field_appended_reads_as_without_it() {
        let appended = Payload::default().u64(7).text("new").into_bytes();
        let cases = [
            ("Found", Payload::default().bytes(br#"{"handle":"alice"}"#)),
            ("NotFound", Payload::default()),
            ("Unavailable", Payload::default().text("not now")),
        ];
        for (kind, payload) in cases {
            let payload = payload.into_bytes();
            let longer = [payload.as_slice(), &appended].concat();
            assert_eq!(reply(kind, &longer), reply(kind, &payload), "{kind}");
        }
        assert_eq!(
            reply(
                "Found",
                &Payload::default()
                    .bytes(br#"{"handle":"alice"}"#)
                    .into_bytes()
            ),
            Ok(named("alice"))
        );
    }

    /// A reply is the one its lookup was owed, so one whose payload does not read still reaches
    /// the game, as unavailable, saying why.
    #[test]
    fn a_reply_whose_payload_does_not_read_is_unavailable_saying_why() {
        let document = Payload::default().bytes(b"{}").into_bytes();
        let cases: [(&str, Vec<u8>, &str); 2] = [
            (
                "Found",
                document[..document.len() - 1].to_vec(),
                "its document is cut short",
            ),
            (
                "Unavailable",
                [&1u32.to_le_bytes()[..], &[0xFF]].concat(),
                "its reason is not UTF-8",
            ),
        ];
        for (kind, payload, why) in cases {
            assert_eq!(
                reply(kind, &payload),
                unavailable(&format!("the profile could not be read: {why}"))
            );
        }
    }

    /// What a lookup writes is what its reply is routed by: the player's id as the meta.
    #[test]
    fn a_reply_is_about_the_player_its_meta_names() {
        assert_eq!(about(b"bob"), Some(player("bob")));
        assert_eq!(about(b""), None);
        assert_eq!(about(&[0xFF]), None);
        assert_eq!(about("x".repeat(65).as_bytes()), None);
    }
}
