//! Keys: which actor of its type an actor is. A key is text on the wire, 1 to 64 of `A-Z`, `a-z`,
//! `0-9`, `-` and `_`, and each actor type says what Rust type its keys are and how they are
//! written ([`actor_types!`](crate::actor_types)). The same value always writes the same key, and
//! an actor reads its own back in [`Actor::start`](crate::Actor::start).
//!
//! Two encodings, and pages write both the same way (`jamfox.key` in the browser client):
//!
//! - **Text**, for a [`Key`]: a `String`, a [`PlayerId`] or an integer is its own text, `main`,
//!   `7` or a player's id, readable in logs and pages; [`Main`] is `main` and nothing else.
//! - **JSON**, for any other serde type (`key json (i32, i32)`): base64url, unpadded, of its JSON,
//!   so `(4, 7)` is `[4,7]`, which is `WzQsN10`. About 48 bytes of JSON fit. A map's JSON has no
//!   fixed order and a float's is written differently in JavaScript, so neither belongs in a key.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::PlayerId;
use crate::sys;

/// A value that is its own key, written as its text: a `String`, a [`PlayerId`], an integer or
/// [`Main`].
pub trait Key: Sized {
    /// Its text.
    fn to_key(&self) -> String;
    /// The value `text` is, if it is one.
    fn from_key(text: &str) -> Option<Self>;
}

impl Key for String {
    fn to_key(&self) -> String {
        self.clone()
    }

    fn from_key(text: &str) -> Option<String> {
        Some(text.to_owned())
    }
}

impl Key for PlayerId {
    fn to_key(&self) -> String {
        self.as_str().to_owned()
    }

    fn from_key(text: &str) -> Option<PlayerId> {
        PlayerId::new(text.to_owned())
    }
}

/// The one key of a type that has one actor, written `main`: a game's lobby, say. It reads no other
/// text, so a page that names any other key of the type reaches an actor that ends at once, and
/// the type has no actor but `main`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub struct Main;

impl Key for Main {
    fn to_key(&self) -> String {
        "main".to_owned()
    }

    fn from_key(text: &str) -> Option<Main> {
        (text == "main").then_some(Main)
    }
}

macro_rules! integer_keys {
    ($($integer:ty),*) => {$(
        impl Key for $integer {
            fn to_key(&self) -> String {
                self.to_string()
            }

            fn from_key(text: &str) -> Option<$integer> {
                text.parse().ok()
            }
        }
    )*};
}

integer_keys!(
    i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize
);

/// How an actor type's keys are written: [`Text`] or [`Json`], as [`actor_types!`](crate::actor_types)
/// declares. The two are the only ones, so that a method added to it is never a game's to write:
///
/// ```compile_fail,E0277
/// struct Mine;
/// impl jamfox::key::Encoding<u32> for Mine {
///     fn encode(_: &u32) -> Result<String, String> { Ok(String::new()) }
///     fn decode(_: &str) -> Option<u32> { None }
/// }
/// ```
pub trait Encoding<K>: sealed::Encoding {
    /// `key`'s text, or why it cannot be written: serde's reason, for a `json` key whose
    /// `Serialize` fails or whose JSON has a map whose keys are not strings.
    fn encode(key: &K) -> Result<String, String>;
    /// The key `text` writes, if it writes one.
    fn decode(text: &str) -> Option<K>;
}

/// The bound that keeps [`Encoding`] the SDK's: public, as a bound of a public trait must be, in a
/// module nothing outside the SDK can reach.
mod sealed {
    pub trait Encoding {}
}

/// Keys written as their own text ([`Key`]).
pub struct Text;

impl sealed::Encoding for Text {}

impl<K: Key> Encoding<K> for Text {
    fn encode(key: &K) -> Result<String, String> {
        Ok(key.to_key())
    }

    fn decode(text: &str) -> Option<K> {
        K::from_key(text)
    }
}

/// Keys written as base64url, unpadded, of their JSON.
pub struct Json;

impl sealed::Encoding for Json {}

impl<K: Serialize + DeserializeOwned> Encoding<K> for Json {
    fn encode(key: &K) -> Result<String, String> {
        let json = serde_json::to_vec(key).map_err(|error| error.to_string())?;
        Ok(base64url(&json))
    }

    fn decode(text: &str) -> Option<K> {
        serde_json::from_slice(&unbase64url(text)?).ok()
    }
}

/// Whether `text` can be a key on the wire: 1 to 64 of `A-Z`, `a-z`, `0-9`, `-` and `_`.
pub fn is_key(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A key of 128 random bits, written as 22 characters: so unlikely to be one any actor has had or
/// will have that a game may take it to be new, for an actor that is made once and named by
/// nothing else, such as a match a lobby starts. Nothing checks that it is unused.
pub fn unique_key() -> String {
    let mut bytes = [0; 16];
    sys::random(&mut bytes);
    base64url(&bytes)
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn base64url(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            text.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize]));
        }
    }
    text
}

/// The bytes `text` is the unpadded base64url of, only as [`base64url`] writes them: so that two
/// spellings of one value are never two keys, one with stray bits in its last character is none.
fn unbase64url(text: &str) -> Option<Vec<u8>> {
    if text.len() % 4 == 1 {
        return None;
    }
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3 + 2);
    for chunk in text.as_bytes().chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            let digit = ALPHABET.iter().position(|&a| a == c)? as u32;
            n |= digit << (18 - 6 * i);
        }
        let len = chunk.len() - 1;
        bytes.extend((0..len).map(|i| (n >> (16 - 8 * i)) as u8));
        if n & (0x00FF_FFFF >> (8 * len)) != 0 {
            return None;
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_keys_read_back_and_are_written_one_way() {
        assert_eq!(Json::encode(&(4, 7)), Ok("WzQsN10".to_owned()));
        assert_eq!(
            <Json as Encoding<(i32, i32)>>::decode("WzQsN10"),
            Some((4, 7))
        );
        for value in [
            vec![],
            vec![1u8],
            vec![1, 2],
            vec![1, 2, 3],
            vec![255, 0, 9, 200],
        ] {
            let text = base64url(&value);
            assert_eq!(unbase64url(&text), Some(value));
        }
        // `WzQsN11` has stray bits in its last character, and reads as no key.
        assert_eq!(unbase64url("WzQsN11"), None);
        assert_eq!(unbase64url("WzQsN1="), None);
        assert_eq!(unbase64url("W"), None);
    }

    #[test]
    fn text_keys_are_their_own_text() {
        assert_eq!(Text::encode(&-3i32), Ok("-3".to_owned()));
        assert_eq!(<Text as Encoding<u64>>::decode("7"), Some(7));
        assert_eq!(<Text as Encoding<u64>>::decode("x"), None);
        assert_eq!(Text::encode(&"main".to_owned()), Ok("main".to_owned()));
    }

    #[test]
    fn main_is_the_one_key_of_its_type() {
        assert_eq!(Text::encode(&Main), Ok("main".to_owned()));
        assert_eq!(<Text as Encoding<Main>>::decode("main"), Some(Main));
        assert_eq!(<Text as Encoding<Main>>::decode("lobby"), None);
        assert_eq!(<Text as Encoding<Main>>::decode("Main"), None);
    }

    #[test]
    fn a_unique_key_is_a_key_and_unlike_the_last() {
        let (one, two) = (unique_key(), unique_key());
        assert!(is_key(&one) && one.len() == 22, "{one}");
        assert_ne!(one, two);
    }
}
