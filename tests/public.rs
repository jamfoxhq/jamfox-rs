//! The SDK's public items that need no runtime: `within`, `PlayerId`, `Misuse`, `Profile` and
//! `ProfileError`.

use std::collections::BTreeMap;

use jamfox::{Misuse, PlayerId, Profile, ProfileError, within};

#[test]
fn a_value_inside_its_range_is_within_it() {
    assert_eq!(within("Increment.by", 1, 1..=10), Ok(()));
    assert_eq!(within("Increment.by", 10, 1..=10), Ok(()));
    assert_eq!(within("Reset.to", 0u8, 0..=100), Ok(()));
    assert_eq!(within("Scale.factor.by", 2.0, 0.5..=2.0), Ok(()));
    assert_eq!(within("Anything", i64::MIN, ..), Ok(()));
}

#[test]
fn a_value_below_its_minimum_says_so() {
    assert_eq!(
        within("Increment.by", 0, 1..=10),
        Err("Increment.by is 0, below its minimum of 1".to_owned())
    );
}

#[test]
fn a_value_above_its_maximum_says_so() {
    assert_eq!(
        within("Reset.to", 101, 0..=100),
        Err("Reset.to is 101, above its maximum of 100".to_owned())
    );
}

#[test]
fn a_float_is_written_as_rust_writes_it() {
    assert_eq!(
        within("Scale.factor.by", 0.25, 0.5..=2.0),
        Err("Scale.factor.by is 0.25, below its minimum of 0.5".to_owned())
    );
    assert_eq!(
        within("Scale.factor.by", 2.5, 0.5..=2.0),
        Err("Scale.factor.by is 2.5, above its maximum of 2".to_owned())
    );
}

#[test]
fn a_range_open_at_one_end_checks_the_other() {
    assert_eq!(within("Bet.chips", 1_000_000, 1..), Ok(()));
    assert_eq!(
        within("Bet.chips", 0, 1..),
        Err("Bet.chips is 0, below its minimum of 1".to_owned())
    );
    assert_eq!(within("Bet.chips", -5, ..=10), Ok(()));
    assert_eq!(
        within("Bet.chips", 11, ..=10),
        Err("Bet.chips is 11, above its maximum of 10".to_owned())
    );
}

#[test]
fn an_end_the_range_excludes_is_a_limit_the_value_may_not_reach() {
    assert_eq!(within("Move.rank", 7, 0..8), Ok(()));
    assert_eq!(
        within("Move.rank", 8, 0..8),
        Err("Move.rank is 8, at or above its limit of 8".to_owned())
    );
    assert_eq!(
        within("Move.rank", 10, ..8),
        Err("Move.rank is 10, at or above its limit of 8".to_owned())
    );
    let above_zero = (std::ops::Bound::Excluded(0.0), std::ops::Bound::Unbounded);
    assert_eq!(within("Speed", 0.5, above_zero), Ok(()));
    assert_eq!(
        within("Speed", 0.0, above_zero),
        Err("Speed is 0, at or below its limit of 0".to_owned())
    );
}

#[test]
fn a_value_that_compares_with_nothing_lies_in_no_range_with_an_end() {
    assert_eq!(
        within("Scale.factor.by", f64::NAN, 0.5..=2.0),
        Err("Scale.factor.by is NaN, below its minimum of 0.5".to_owned())
    );
    assert_eq!(
        within("Scale.factor.by", f64::NAN, ..=2.0),
        Err("Scale.factor.by is NaN, above its maximum of 2".to_owned())
    );
}

#[test]
fn a_player_id_is_a_plain_json_string() {
    let alice: PlayerId = serde_json::from_str(r#""alice""#).unwrap();
    assert_eq!(alice.as_str(), "alice");
    assert_eq!(alice.to_string(), "alice");
    assert_eq!(alice, "alice");
    assert_eq!(alice, *"alice");
    assert_eq!(&*alice, "alice");
    assert_eq!(serde_json::to_string(&alice).unwrap(), r#""alice""#);
}

#[test]
fn a_player_id_is_never_empty() {
    let error = serde_json::from_str::<PlayerId>(r#""""#).unwrap_err();
    assert_eq!(
        error.to_string(),
        "invalid value: string \"\", expected a player id, which is never empty"
    );
}

#[test]
fn a_player_id_is_at_most_64_bytes() {
    let longest = "é".repeat(32);
    let id: PlayerId = serde_json::to_string(&longest)
        .and_then(|json| serde_json::from_str(&json))
        .unwrap();
    assert_eq!(id.as_str(), longest);

    let error = serde_json::from_str::<PlayerId>(&format!(r#""{longest}a""#)).unwrap_err();
    assert_eq!(
        error.to_string(),
        "invalid length 65, expected a player id, which is at most 64 bytes"
    );
}

/// A row keyed by player gives its key back as text, which reads as an id under the wire's rules.
#[test]
fn a_player_id_is_read_from_text_under_the_same_rules() {
    let longest = "é".repeat(32);
    let alice: PlayerId = "alice".parse().unwrap();
    assert_eq!(alice, "alice");
    assert_eq!(
        PlayerId::try_from(longest.clone()).unwrap(),
        longest.as_str()
    );

    assert_eq!(
        "".parse::<PlayerId>(),
        Err(Misuse::NotAPlayerId { size: 0, limit: 64 })
    );
    let over = PlayerId::try_from(format!("{longest}a")).unwrap_err();
    assert_eq!(
        over,
        Misuse::NotAPlayerId {
            size: 65,
            limit: 64
        }
    );
    assert_eq!(
        over.to_string(),
        "text of 65 bytes is no player id, which is 1 to 64 bytes; a player's id comes from their \
         connection, or back from a row keyed by one"
    );
}

#[test]
fn a_player_id_keys_a_json_map() {
    let alice: PlayerId = serde_json::from_str(r#""alice""#).unwrap();
    let scores = BTreeMap::from([(alice.clone(), 3)]);
    let json = serde_json::to_string(&scores).unwrap();
    assert_eq!(json, r#"{"alice":3}"#);
    let read: BTreeMap<PlayerId, u32> = serde_json::from_str(&json).unwrap();
    assert_eq!(read, scores);
    // A map keyed by player ids is looked up by text, as a map keyed by strings is.
    assert_eq!(read.get("alice"), Some(&3));
}

#[test]
fn a_profile_reads_what_this_build_knows_ignores_the_rest_and_needs_a_handle() {
    let profile: Profile = serde_json::from_str(r#"{"handle":"alice","avatar":"a.png"}"#).unwrap();
    assert_eq!(profile.handle, "alice");
    // Every profile has a handle: one without is no profile.
    assert!(serde_json::from_str::<Profile>("{}").is_err());
}

#[test]
fn why_there_is_no_profile_reads_as_a_sentence() {
    assert_eq!(
        ProfileError::NotFound.to_string(),
        "the platform has no such player"
    );
    assert_eq!(
        ProfileError::Unavailable("it is down for maintenance".to_owned()).to_string(),
        "the platform could not answer: it is down for maintenance"
    );
}

#[test]
fn a_refusal_this_sdk_does_not_know_says_a_newer_one_may_say_more() {
    let misuse = Misuse::Refused {
        collection: "scores".to_owned(),
        key: "alice".to_owned(),
        code: -3,
    };
    assert_eq!(
        misuse.to_string(),
        "the runtime refused the value for scores/alice, with code -3, for a reason this build of \
         the SDK does not know; rebuilding the game against a newer SDK may say more"
    );
}
