//! A field written as bytes, MessagePack's bin, rather than as a list of integers.
//!
//! serde writes a `Vec<u8>`, a `[u8]` or a `[u8; N]` as it writes any other list, element by
//! element, so each byte from 128 takes two bytes of MessagePack. A field marked
//! `#[serde(with = "jamfox::bytes")]` is written as bin instead, one byte each after a length of two
//! or three, so 3,000 random bytes take 3,003 rather than about 4,500. An empty field is bin of no
//! bytes. The browser client decodes bin as a `Uint8Array`
//! ([Values](https://docs.jamfox.com/client/values/)).
//!
//! ```
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Serialize, Deserialize)]
//! struct Chunk {
//!     #[serde(with = "jamfox::bytes")]
//!     bits: Vec<u8>,
//! }
//!
//! let chunk = Chunk { bits: vec![0xff; 3000] };
//! assert_eq!(jamfox::test::encoded_size(&chunk), 3009);
//! ```
//!
//! It writes a `Vec<u8>`, a `Box<[u8]>`, a `[u8; N]`, a `Cow<[u8]>`, or a `&[u8]` in a type that is
//! only sent. It reads any type made from a `Vec<u8>` by `TryFrom`: a `Vec<u8>`, a `Box<[u8]>`, a
//! `Cow<[u8]>`, or a `[u8; N]`, which reads bytes of exactly its length. An `Option<Vec<u8>>` is not
//! served. A `String` is no bytes, and does not compile:
//!
//! ```compile_fail,E0308
//! #[derive(serde::Serialize)]
//! struct Name {
//!     #[serde(with = "jamfox::bytes")]
//!     text: String,
//! }
//! ```
//!
//! It reads bin, an array of integers from 0 to 255, so that a field marked after a row or a
//! message was written still reads it, and a string, as its UTF-8 bytes. So in an enum with
//! `#[serde(untagged)]`, a variant of bytes placed before a variant of a `String` takes the string.
//! It reads the same inside an enum with `#[serde(tag)]` or `#[serde(untagged)]` and through
//! `#[serde(flatten)]`.
//!
//! Bytes have no JSON form, so a value with such a field does not read as a `serde_json::Value`;
//! a test reads a message holding one as the game's own type, or a type of the test's whose field
//! is marked too.

use std::any::type_name;

use serde::de::{self, Deserializer};
use serde::ser::Serializer;

// The serde_bytes crate does the writing and the reading; it is the SDK's to swap for another, so
// none of its types or traits is in these functions' signatures.

/// Writes `bytes` as bytes: `#[serde(with = "jamfox::bytes")]` calls it for a field's `Serialize`.
pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serde_bytes::serialize(bytes, serializer)
}

/// Reads bin, an array of integers from 0 to 255, or a string's UTF-8 bytes, as a `T`:
/// `#[serde(with = "jamfox::bytes")]` calls it for a field's `Deserialize`.
pub fn deserialize<'de, T, D>(deserializer: D) -> Result<T, D::Error>
where
    T: TryFrom<Vec<u8>>,
    D: Deserializer<'de>,
{
    let bytes: Vec<u8> = serde_bytes::deserialize(deserializer)?;
    let len = bytes.len();
    T::try_from(bytes).map_err(|_| {
        de::Error::custom(format_args!(
            "{len} bytes do not make a {}",
            type_name::<T>()
        ))
    })
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use serde::{Deserialize, Serialize};

    use crate::encoding::{from_bytes, to_bytes};

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct Marked {
        #[serde(with = "crate::bytes")]
        data: Vec<u8>,
    }

    #[derive(Serialize)]
    struct Unmarked {
        data: Vec<u8>,
    }

    /// `{"data": …}`: a map of one, then the field's name.
    const DATA: [u8; 6] = [0x81, 0xa4, b'd', b'a', b't', b'a'];

    fn with_data(value: &[u8]) -> Vec<u8> {
        [&DATA[..], value].concat()
    }

    #[test]
    fn a_marked_field_is_bin_and_reads_back() {
        let marked = Marked {
            data: vec![1, 2, 255],
        };
        let written = to_bytes(&marked).unwrap();
        assert_eq!(written, with_data(&[0xc4, 3, 1, 2, 255]));
        assert_eq!(from_bytes::<Marked>(&written).unwrap(), marked);
    }

    /// An empty field is bin of no bytes, not an empty array.
    #[test]
    fn an_empty_marked_field_is_bin_of_no_bytes() {
        let empty = Marked { data: vec![] };
        let written = to_bytes(&empty).unwrap();
        assert_eq!(written, with_data(&[0xc4, 0]));
        assert_eq!(from_bytes::<Marked>(&written).unwrap(), empty);
    }

    /// A row or a message written before the field was marked, an array of integers, reads as well
    /// as bin does; a number that is no byte is refused.
    #[test]
    fn a_marked_field_reads_an_array_of_integers() {
        let old = to_bytes(&Unmarked {
            data: vec![1, 2, 255],
        })
        .unwrap();
        assert_eq!(old, with_data(&[0x93, 1, 2, 0xcc, 255]));
        assert_eq!(
            from_bytes::<Marked>(&old).unwrap(),
            Marked {
                data: vec![1, 2, 255]
            }
        );
        assert_eq!(
            from_bytes::<Marked>(&with_data(&[0x90])).unwrap(),
            Marked { data: vec![] }
        );

        let error = from_bytes::<Marked>(&with_data(&[0x91, 0xcd, 1, 0x2c])).unwrap_err();
        assert!(error.to_string().contains("300"), "{error}");
    }

    /// Every run of bytes writes as bin, and every type made from a `Vec<u8>` reads; a `[u8; N]`
    /// reads only bytes of its length.
    #[test]
    fn a_box_an_array_and_a_slice_are_bytes_too() {
        #[derive(Serialize, Deserialize, Debug, PartialEq)]
        struct Owned {
            #[serde(with = "crate::bytes")]
            boxed: Box<[u8]>,
            #[serde(with = "crate::bytes")]
            fixed: [u8; 4],
        }
        #[derive(Serialize)]
        struct Sent<'a> {
            #[serde(with = "crate::bytes")]
            slice: &'a [u8],
            #[serde(with = "crate::bytes")]
            cow: Cow<'a, [u8]>,
        }

        let owned = Owned {
            boxed: vec![9, 200].into_boxed_slice(),
            fixed: [1, 2, 3, 255],
        };
        let written = to_bytes(&owned).unwrap();
        assert_eq!(
            written,
            b"\x82\xa5boxed\xc4\x02\x09\xc8\xa5fixed\xc4\x04\x01\x02\x03\xff"
        );
        assert_eq!(from_bytes::<Owned>(&written).unwrap(), owned);

        let sent = Sent {
            slice: &[7, 255],
            cow: Cow::Borrowed(&[]),
        };
        assert_eq!(
            to_bytes(&sent).unwrap(),
            b"\x82\xa5slice\xc4\x02\x07\xff\xa3cow\xc4\x00"
        );

        #[derive(Deserialize, Debug)]
        struct Fixed {
            #[serde(with = "crate::bytes")]
            #[allow(dead_code)]
            data: [u8; 4],
        }
        let error = from_bytes::<Fixed>(&with_data(&[0xc4, 3, 1, 2, 3])).unwrap_err();
        assert_eq!(error.to_string(), "3 bytes do not make a [u8; 4]");
    }

    /// serde reads these through a buffer of its own, which holds bytes as bytes, so a marked field
    /// reads back in each, in both forms.
    #[test]
    fn a_marked_field_reads_back_in_tagged_untagged_and_flattened_types() {
        #[derive(Serialize, Deserialize, Debug, PartialEq)]
        #[serde(tag = "view")]
        enum Tagged {
            Board {
                #[serde(with = "crate::bytes")]
                cells: Vec<u8>,
            },
        }
        #[derive(Serialize, Deserialize, Debug, PartialEq)]
        #[serde(tag = "t", content = "c")]
        enum Adjacent {
            Board(#[serde(with = "crate::bytes")] Vec<u8>),
        }
        #[derive(Serialize, Deserialize, Debug, PartialEq)]
        #[serde(untagged)]
        enum Untagged {
            Board {
                #[serde(with = "crate::bytes")]
                cells: Vec<u8>,
            },
        }
        #[derive(Serialize, Deserialize, Debug, PartialEq)]
        struct Flattened {
            #[serde(flatten)]
            inner: Marked,
            n: u8,
        }
        #[derive(Serialize)]
        #[serde(tag = "view")]
        enum OldTagged {
            Board { cells: Vec<u8> },
        }

        let cells = vec![0, 1, 255];
        let tagged = Tagged::Board {
            cells: cells.clone(),
        };
        assert_eq!(
            from_bytes::<Tagged>(&to_bytes(&tagged).unwrap()).unwrap(),
            tagged
        );
        let old = to_bytes(&OldTagged::Board {
            cells: cells.clone(),
        })
        .unwrap();
        assert_eq!(from_bytes::<Tagged>(&old).unwrap(), tagged);

        let adjacent = Adjacent::Board(cells.clone());
        assert_eq!(
            from_bytes::<Adjacent>(&to_bytes(&adjacent).unwrap()).unwrap(),
            adjacent
        );

        let untagged = Untagged::Board {
            cells: cells.clone(),
        };
        assert_eq!(
            from_bytes::<Untagged>(&to_bytes(&untagged).unwrap()).unwrap(),
            untagged
        );
        assert_eq!(from_bytes::<Untagged>(&old).unwrap(), untagged);

        let flattened = Flattened {
            inner: Marked { data: cells },
            n: 1,
        };
        assert_eq!(
            from_bytes::<Flattened>(&to_bytes(&flattened).unwrap()).unwrap(),
            flattened
        );
    }

    /// Bytes have no JSON form, so a value holding them does not read as a `serde_json::Value`,
    /// which a test reading a message as one meets.
    #[test]
    fn a_marked_field_does_not_read_as_a_json_value() {
        let written = to_bytes(&Marked { data: vec![1] }).unwrap();
        let error = from_bytes::<serde_json::Value>(&written).unwrap_err();
        assert_eq!(
            error.to_string(),
            "invalid type: byte array, expected any valid JSON value"
        );
    }

    /// A field marked with the serde_bytes crate itself is plain MessagePack bin too, so each reads
    /// what the other wrote, in a tagged enum as well.
    #[test]
    fn a_field_marked_with_serde_bytes_and_a_marked_field_read_each_other() {
        #[derive(Serialize, Deserialize, Debug, PartialEq)]
        struct Theirs {
            #[serde(with = "serde_bytes")]
            data: Vec<u8>,
        }
        for data in [vec![], vec![1, 2, 255]] {
            let theirs = to_bytes(&Theirs { data: data.clone() }).unwrap();
            let ours = to_bytes(&Marked { data: data.clone() }).unwrap();
            assert_eq!(from_bytes::<Marked>(&theirs).unwrap().data, data);
            assert_eq!(from_bytes::<Theirs>(&ours).unwrap().data, data);
        }

        #[derive(Serialize, Deserialize, Debug, PartialEq)]
        #[serde(tag = "view")]
        enum Tagged {
            Board {
                #[serde(with = "serde_bytes")]
                cells: Vec<u8>,
            },
        }
        let tagged = Tagged::Board {
            cells: vec![1, 255],
        };
        assert_eq!(
            from_bytes::<Tagged>(&to_bytes(&tagged).unwrap()).unwrap(),
            tagged
        );
    }

    /// A string reads as its UTF-8 bytes, so in an untagged enum a variant of bytes before a
    /// variant of a string takes the string.
    #[test]
    fn a_marked_field_reads_a_string_as_its_utf_8_bytes() {
        let text = to_bytes(&serde_json::json!({ "data": "hé" })).unwrap();
        assert_eq!(
            from_bytes::<Marked>(&text).unwrap(),
            Marked {
                data: "hé".as_bytes().to_vec()
            }
        );

        #[derive(Deserialize, Debug, PartialEq)]
        #[serde(untagged)]
        enum Either {
            Bytes(#[serde(with = "crate::bytes")] Vec<u8>),
            Text(String),
        }
        assert_eq!(
            from_bytes::<Either>(&to_bytes("hi").unwrap()).unwrap(),
            Either::Bytes(b"hi".to_vec())
        );
    }

    /// A command may carry the field as bin or as an array of integers.
    #[test]
    fn a_command_reads_a_marked_field_from_either_form() {
        #[derive(Deserialize, Debug, PartialEq)]
        enum Command {
            Upload {
                #[serde(with = "crate::bytes")]
                data: Vec<u8>,
            },
        }
        let upload = Command::Upload {
            data: vec![1, 2, 255],
        };
        let bin = with_data(&[0xc4, 3, 1, 2, 255]);
        let array = with_data(&[0x93, 1, 2, 0xcc, 255]);
        assert_eq!(
            crate::command::decode::<Command>("Upload", &bin),
            Ok(upload)
        );
        assert_eq!(
            crate::command::decode::<Command>("Upload", &array),
            Ok(Command::Upload {
                data: vec![1, 2, 255]
            })
        );
    }

    /// A message's payload holds the field as bin.
    #[test]
    fn a_message_sends_a_marked_field_as_bin() {
        let (kind, payload) = crate::kind::message(&Marked { data: vec![7] }).unwrap();
        assert_eq!(kind, "Marked");
        assert_eq!(payload, with_data(&[0xc4, 1, 7]));
    }

    /// 3,000 random bytes take about half as much again unmarked, since each from 128 takes two.
    #[test]
    fn three_thousand_random_bytes_take_three_thousand_and_three_marked() {
        let mut random = vec![0; 3000];
        crate::random(&mut random);
        let marked = to_bytes(&Marked {
            data: random.clone(),
        })
        .unwrap();
        assert_eq!(marked.len(), DATA.len() + 3003);

        let unmarked = to_bytes(&Unmarked {
            data: random.clone(),
        })
        .unwrap();
        let from_128 = random.iter().filter(|&&b| b >= 128).count();
        assert_eq!(unmarked.len(), DATA.len() + 3 + 3000 + from_128);
    }

    /// A key written as JSON (`key json`) keeps a marked field as JSON's array of numbers, and
    /// reads it back.
    #[test]
    fn a_json_key_reads_back_a_marked_field() {
        use crate::key::{Encoding, Json};
        let key = Marked { data: vec![1, 255] };
        let text = <Json as Encoding<Marked>>::encode(&key).unwrap();
        assert_eq!(<Json as Encoding<Marked>>::decode(&text), Some(key));
    }

    /// Tests of what reaches the store, which only `jamfox exec` can give a test.
    #[cfg(all(target_arch = "wasm32", target_os = "wasi"))]
    mod stored {
        use super::*;
        use crate::Misuse;

        /// 3,000 random bytes fit a row marked, and are over its 4 KiB unmarked.
        #[test]
        fn three_thousand_random_bytes_fit_a_row_only_marked() {
            let mut store = crate::test::store();
            let mut random = vec![0; 3000];
            // Every byte from 128, so that the unmarked value is over the limit whatever is drawn.
            crate::random(&mut random);
            random.iter_mut().for_each(|b| *b |= 0x80);

            let marked = Marked { data: random };
            store.set("map", "0", &marked).unwrap();
            assert_eq!(store.get::<Marked>("map", "0"), Ok(Some(marked)));

            let unmarked = Unmarked {
                data: vec![0x80; 3000],
            };
            assert!(matches!(
                store.set("map", "1", &unmarked),
                Err(Misuse::ValueTooBig { size: 6009, .. })
            ));
        }
    }
}
