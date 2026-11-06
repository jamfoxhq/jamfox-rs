//! A message's kind and payload, from serde's own name for the value sent.
//!
//! serde hands every serializer the name of a struct, or of an enum variant, as it serializes one.
//! [`Probe`] is a serializer that takes that name, from the outermost call only, as the kind, and
//! hands everything inside to the SDK's [encoding](crate::encoding), which writes the payload. So a
//! kind is the struct's or the variant's name as serde names it, `#[serde(rename)]` included, and
//! the payload is what MessagePack makes of the content: a map for a struct, the inner value for a
//! newtype, an array for a tuple, and an empty map for a unit. A value serde gives no name, such as
//! a number or a map, has no kind.

use serde::Serialize;

use crate::{Misuse, encoding};
use rmp_serde::encode::Error;
use serde::ser::{
    self, Impossible, SerializeMap, SerializeStruct, SerializeStructVariant, SerializeTupleStruct,
    SerializeTupleVariant, Serializer,
};

/// The longest kind, in bytes, a message to a player or to another actor may have, 256. A message
/// is sent with its type's name as its kind, so this bounds the names of a game's messages. The
/// send functions return [`Misuse`] for a longer one, sending nothing.
// The platform's bound on a page's command, which the browser client keeps too. The runtime does
// not bound it; the platform drops a larger message to a player, and answers one to an actor
// `TooBig`. The platform's tests check that every copy agrees.
pub const KIND_LIMIT: usize = 256;

/// The largest payload, in bytes, a message to a player or to another actor may carry, 64 KiB: its
/// MessagePack, as the send functions write it, and a refusal's kind and reason. The send
/// functions return [`Misuse`] past it, sending nothing, so a game with more to say sends it in
/// parts, each within this; a refusal whose reason would take it past is sent with a sentence
/// saying so in place of the reason.
// The residents' `PAYLOAD_LIMIT`, as `KIND_LIMIT` is theirs, and the JS client's.
pub const PAYLOAD_LIMIT: usize = 64 * 1024;

/// `message`'s kind and its payload as MessagePack, or [`Misuse`] for a value that has no name to
/// be its kind, a kind that is empty, content MessagePack cannot hold, or a kind or a payload
/// larger than a message may be.
pub(crate) fn message<T: Serialize + ?Sized>(
    message: &T,
) -> Result<(&'static str, Vec<u8>), Misuse> {
    let mut payload = Vec::new();
    let mut found = Found::Nothing;
    let written = message.serialize(Probe {
        found: &mut found,
        out: encoding::UnitAsNil(&mut encoding::writer(&mut payload)),
    });
    let kind = match (found, written) {
        (Found::Named(kind), Ok(())) => kind,
        (Found::Nameless(what), _) => return Err(Misuse::NoKind { what }),
        (Found::Named(kind), Err(e)) => {
            return Err(Misuse::Unwritable {
                what: format!("the message {kind}"),
                reason: e.to_string(),
            });
        }
        (Found::Nothing, Err(e)) => {
            return Err(Misuse::Unwritable {
                what: "a message".to_owned(),
                reason: e.to_string(),
            });
        }
        // A Serialize implementation cannot make the serializer's Ok without calling it.
        (Found::Nothing, Ok(())) => unreachable!("a message serialized without being serialized"),
    };
    if kind.is_empty() {
        return Err(Misuse::EmptyKind);
    }
    // As a Message type with a variant named Refused fails its actor's start: a client tells a
    // refusal by its kind.
    if kind == crate::frame::REFUSED {
        return Err(Misuse::RefusedKind);
    }
    // Refused here, where the game's own stack says which send it was, rather than dropped by the
    // server after the commit, where only a log line and a gap in the player's numbers say so.
    if kind.len() > KIND_LIMIT {
        return Err(Misuse::KindTooLong {
            kind,
            size: kind.len(),
            limit: KIND_LIMIT,
        });
    }
    if payload.len() > PAYLOAD_LIMIT {
        return Err(Misuse::PayloadTooBig {
            kind,
            size: payload.len(),
            limit: PAYLOAD_LIMIT,
        });
    }
    Ok((kind, payload))
}

/// What the outermost call told the probe.
enum Found {
    /// Nothing yet: the value has not called the serializer.
    Nothing,
    /// A struct or an enum variant, and its name.
    Named(&'static str),
    /// A value with no name, and what it is, for the error.
    Nameless(&'static str),
}

/// The SDK's serializer, writing the payload.
type Out<'a, 'b> = encoding::UnitAsNil<&'a mut encoding::Writer<'b>>;

/// The serializer a message is handed. It handles only the outermost call, and gives the SDK's
/// serializer everything inside it.
struct Probe<'a, 'b> {
    found: &'a mut Found,
    out: Out<'a, 'b>,
}

impl Probe<'_, '_> {
    fn named(&mut self, kind: &'static str) {
        *self.found = Found::Named(kind);
    }

    fn nameless<T>(self, what: &'static str) -> Result<T, Error> {
        *self.found = Found::Nameless(what);
        Err(ser::Error::custom(what))
    }
}

impl<'a, 'b> Serializer for Probe<'a, 'b> {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = Impossible<(), Error>;
    type SerializeTuple = Impossible<(), Error>;
    type SerializeTupleStruct = <Out<'a, 'b> as Serializer>::SerializeTupleStruct;
    type SerializeTupleVariant = Bare<<Out<'a, 'b> as Serializer>::SerializeTupleStruct>;
    type SerializeMap = Impossible<(), Error>;
    type SerializeStruct = <Out<'a, 'b> as Serializer>::SerializeStruct;
    type SerializeStructVariant = Bare<<Out<'a, 'b> as Serializer>::SerializeStruct>;

    fn serialize_unit_struct(mut self, name: &'static str) -> Result<(), Error> {
        self.named(name);
        empty_map(self.out)
    }

    fn serialize_unit_variant(
        mut self,
        _: &'static str,
        _: u32,
        variant: &'static str,
    ) -> Result<(), Error> {
        self.named(variant);
        empty_map(self.out)
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        mut self,
        name: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.named(name);
        value.serialize(self.out)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        mut self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.named(variant);
        value.serialize(self.out)
    }

    fn serialize_tuple_struct(
        mut self,
        name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleStruct, Error> {
        self.named(name);
        self.out.serialize_tuple_struct(name, len)
    }

    fn serialize_tuple_variant(
        mut self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleVariant, Error> {
        self.named(variant);
        self.out.serialize_tuple_struct(variant, len).map(Bare)
    }

    fn serialize_struct(
        mut self,
        name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStruct, Error> {
        self.named(name);
        self.out.serialize_struct(name, len)
    }

    fn serialize_struct_variant(
        mut self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStructVariant, Error> {
        self.named(variant);
        self.out.serialize_struct(variant, len).map(Bare)
    }

    fn serialize_bool(self, _: bool) -> Result<(), Error> {
        self.nameless("a bool")
    }

    fn serialize_i8(self, _: i8) -> Result<(), Error> {
        self.nameless("a number")
    }

    fn serialize_i16(self, _: i16) -> Result<(), Error> {
        self.nameless("a number")
    }

    fn serialize_i32(self, _: i32) -> Result<(), Error> {
        self.nameless("a number")
    }

    fn serialize_i64(self, _: i64) -> Result<(), Error> {
        self.nameless("a number")
    }

    fn serialize_i128(self, _: i128) -> Result<(), Error> {
        self.nameless("a number")
    }

    fn serialize_u8(self, _: u8) -> Result<(), Error> {
        self.nameless("a number")
    }

    fn serialize_u16(self, _: u16) -> Result<(), Error> {
        self.nameless("a number")
    }

    fn serialize_u32(self, _: u32) -> Result<(), Error> {
        self.nameless("a number")
    }

    fn serialize_u64(self, _: u64) -> Result<(), Error> {
        self.nameless("a number")
    }

    fn serialize_u128(self, _: u128) -> Result<(), Error> {
        self.nameless("a number")
    }

    fn serialize_f32(self, _: f32) -> Result<(), Error> {
        self.nameless("a number")
    }

    fn serialize_f64(self, _: f64) -> Result<(), Error> {
        self.nameless("a number")
    }

    fn serialize_char(self, _: char) -> Result<(), Error> {
        self.nameless("a char")
    }

    fn serialize_str(self, _: &str) -> Result<(), Error> {
        self.nameless("a string")
    }

    fn serialize_bytes(self, _: &[u8]) -> Result<(), Error> {
        self.nameless("bytes")
    }

    fn serialize_none(self) -> Result<(), Error> {
        self.nameless("an Option")
    }

    fn serialize_some<T: Serialize + ?Sized>(self, _: &T) -> Result<(), Error> {
        self.nameless("an Option")
    }

    fn serialize_unit(self) -> Result<(), Error> {
        self.nameless("()")
    }

    fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, Error> {
        self.nameless("a sequence, such as a Vec")
    }

    fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, Error> {
        self.nameless("a tuple")
    }

    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, Error> {
        self.nameless("a map, such as a serde_json::Value object")
    }
}

/// An empty map, the payload of a message that holds nothing.
fn empty_map(out: Out<'_, '_>) -> Result<(), Error> {
    SerializeMap::end(out.serialize_map(Some(0))?)
}

/// A variant's content without serde's wrapper: a struct variant is written as a map of one entry,
/// `{"Variant": {…}}`, and the variant's name is the kind here, so the payload is the inner `{…}`
/// alone, as a plain struct or tuple struct is written.
struct Bare<S>(S);

impl<S: SerializeStruct<Ok = (), Error = Error>> SerializeStructVariant for Bare<S> {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.0.serialize_field(key, value)
    }

    fn skip_field(&mut self, key: &'static str) -> Result<(), Error> {
        self.0.skip_field(key)
    }

    fn end(self) -> Result<(), Error> {
        self.0.end()
    }
}

impl<S: SerializeTupleStruct<Ok = (), Error = Error>> SerializeTupleVariant for Bare<S> {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.0.serialize_field(value)
    }

    fn end(self) -> Result<(), Error> {
        self.0.end()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde::Serialize;

    use super::*;

    use serde_json::{Value, json};

    /// A message's kind, and its payload read back as a value, so that a test can say what it
    /// holds as JSON says it; [`a_payload_is_message_pack`] pins the bytes.
    fn kind_and_payload<T: Serialize + ?Sized>(value: &T) -> (&'static str, Value) {
        let (kind, payload) = message(value).unwrap();
        (kind, rmp_serde::from_slice(&payload).unwrap())
    }

    #[derive(Serialize)]
    struct Welcome {
        value: i64,
        players: Vec<String>,
    }

    #[derive(Serialize)]
    struct Wrapped(u32);

    #[derive(Serialize)]
    struct Pair(u8, u8);

    #[derive(Serialize)]
    struct Ping;

    #[derive(Serialize)]
    enum Event {
        Started,
        Moved(String),
        Scored { by: String, points: u32 },
        Swapped(u8, u8),
    }

    /// An internally tagged enum, which a game may send as a view whose variant a page reads from
    /// a field, is a struct to serde: its kind is the enum's name for a unit or a struct variant,
    /// and the variant is the tag's field in the payload. A newtype variant is its content's struct
    /// with the tag added, so its kind is that struct's name.
    #[test]
    fn an_internally_tagged_enum_is_the_enums_name_with_the_variant_in_its_tag() {
        #[derive(Serialize)]
        #[serde(tag = "view")]
        enum View {
            Lobby,
            Board { cells: Vec<u8> },
            Seat(Welcome),
        }

        assert_eq!(
            kind_and_payload(&View::Lobby),
            ("View", json!({ "view": "Lobby" }))
        );
        assert_eq!(
            kind_and_payload(&View::Board { cells: vec![0, 1] }),
            ("View", json!({ "view": "Board", "cells": [0, 1] }))
        );
        let seat = View::Seat(Welcome {
            value: 1,
            players: vec![],
        });
        assert_eq!(
            kind_and_payload(&seat),
            (
                "Welcome",
                json!({ "view": "Seat", "value": 1, "players": [] })
            )
        );
    }

    #[test]
    fn a_struct_is_its_name_and_its_fields() {
        let welcome = Welcome {
            value: 3,
            players: vec!["alice".to_owned()],
        };
        assert_eq!(
            kind_and_payload(&welcome),
            ("Welcome", json!({"value": 3, "players": ["alice"]}))
        );
    }

    #[test]
    fn a_payload_is_message_pack() {
        let (_, payload) = message(&Event::Scored {
            by: "bob".to_owned(),
            points: 2,
        })
        .unwrap();
        // fixmap of 2: "by" → "bob", "points" → 2
        assert_eq!(payload, b"\x82\xa2by\xa3bob\xa6points\x02");
        let (_, empty) = message(&Ping).unwrap();
        assert_eq!(empty, b"\x80");
    }

    #[test]
    fn a_newtype_tuple_or_unit_struct_is_its_name_and_its_content() {
        assert_eq!(kind_and_payload(&Wrapped(7)), ("Wrapped", json!(7)));
        assert_eq!(kind_and_payload(&Pair(1, 2)), ("Pair", json!([1, 2])));
        assert_eq!(kind_and_payload(&Ping), ("Ping", json!({})));
    }

    #[test]
    fn a_variant_is_its_name_and_its_content_without_a_wrapper() {
        assert_eq!(kind_and_payload(&Event::Started), ("Started", json!({})));
        assert_eq!(
            kind_and_payload(&Event::Moved("e4".to_owned())),
            ("Moved", json!("e4"))
        );
        assert_eq!(
            kind_and_payload(&Event::Scored {
                by: "bob".to_owned(),
                points: 2
            }),
            ("Scored", json!({"by": "bob", "points": 2}))
        );
        assert_eq!(
            kind_and_payload(&Event::Swapped(3, 4)),
            ("Swapped", json!([3, 4]))
        );
    }

    #[test]
    fn a_reference_or_a_box_is_the_value_inside() {
        assert_eq!(kind_and_payload(&&Ping), ("Ping", json!({})));
        assert_eq!(
            kind_and_payload(&Box::new(Wrapped(1))),
            ("Wrapped", json!(1))
        );
    }

    #[test]
    fn serde_renames_are_the_kind() {
        #[derive(Serialize)]
        #[serde(rename = "board")]
        struct Board {}

        #[derive(Serialize)]
        enum Said {
            #[serde(rename = "chat")]
            Chat { text: String },
        }

        assert_eq!(kind_and_payload(&Board {}), ("board", json!({})));
        assert_eq!(
            kind_and_payload(&Said::Chat {
                text: "hi".to_owned()
            }),
            ("chat", json!({"text": "hi"}))
        );
    }

    #[test]
    fn rename_all_names_the_fields_in_the_order_they_are_declared() {
        #[derive(Serialize)]
        #[serde(rename_all = "PascalCase")]
        struct Welcome {
            last_seq: u64,
        }

        #[derive(Serialize)]
        #[serde(rename_all = "PascalCase")]
        struct Both {
            zulu: u8,
            alpha: u8,
        }

        assert_eq!(
            kind_and_payload(&Welcome { last_seq: 0 }),
            ("Welcome", json!({"LastSeq": 0}))
        );
        // A map's entries in the order they were written: "Zulu" → 1, then "Alpha" → 2.
        let (_, both) = message(&Both { zulu: 1, alpha: 2 }).unwrap();
        assert_eq!(both, b"\x82\xa4Zulu\x01\xa5Alpha\x02");
    }

    /// A unit struct whose name is given at run time, for kinds no derive would write.
    struct Named(&'static str);

    impl Serialize for Named {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            serializer.serialize_unit_struct(self.0)
        }
    }

    #[test]
    fn an_empty_kind_is_misuse() {
        let misuse = message(&Named("")).unwrap_err();
        assert_eq!(misuse, Misuse::EmptyKind);
        assert_eq!(
            misuse.to_string(),
            "a message's kind is empty, so a client could not tell what it was sent; remove the \
             #[serde(rename = \"\")] that empties it"
        );
    }

    #[test]
    fn a_message_named_refused_is_misuse() {
        assert_eq!(message(&Named("Refused")), Err(Misuse::RefusedKind));
    }

    #[test]
    fn a_payload_of_64_kib_is_sent() {
        #[derive(Serialize)]
        struct Blob(String);

        // The MessagePack is a str 16's marker, its two-byte length and the string.
        let (_, payload) = message(&Blob("a".repeat(PAYLOAD_LIMIT - 3))).unwrap();
        assert_eq!(payload.len(), PAYLOAD_LIMIT);
    }

    #[test]
    fn a_payload_over_64_kib_is_too_big_naming_the_kind_and_the_size() {
        #[derive(Serialize)]
        struct Blob(String);

        // One byte longer than the string that fits.
        let misuse = message(&Blob("a".repeat(PAYLOAD_LIMIT - 2))).unwrap_err();
        assert_eq!(
            misuse,
            Misuse::PayloadTooBig {
                kind: "Blob",
                size: PAYLOAD_LIMIT + 1,
                limit: PAYLOAD_LIMIT
            }
        );
        assert_eq!(
            misuse.to_string(),
            "the message Blob is 65537 bytes of MessagePack, 1 more than the 65536 (64 KiB) a message \
             may carry; send it in parts"
        );
    }

    #[test]
    fn a_kind_over_256_bytes_is_too_big() {
        let kind = "k".repeat(KIND_LIMIT + 1).leak();
        let misuse = message(&Named(kind)).unwrap_err();
        assert_eq!(
            misuse,
            Misuse::KindTooLong {
                kind,
                size: KIND_LIMIT + 1,
                limit: KIND_LIMIT
            }
        );
        let said = "'s kind is 257 bytes, 1 more than the 256 a kind may be; give the type a shorter \
                    name, or #[serde(rename)] it";
        assert!(misuse.to_string().ends_with(said), "{misuse}");
    }

    /// What a value with no name is, as the error names it.
    fn nameless<T: Serialize + ?Sized>(value: &T) -> &'static str {
        match message(value) {
            Err(Misuse::NoKind { what }) => what,
            other => panic!("a value with no name was {other:?}"),
        }
    }

    #[test]
    fn a_value_with_no_name_has_no_kind_saying_what_it_is() {
        assert_eq!(nameless(&42), "a number");
        assert_eq!(nameless("hello"), "a string");
        assert_eq!(nameless(&vec![1, 2]), "a sequence, such as a Vec");
        let map = "a map, such as a serde_json::Value object";
        assert_eq!(nameless(&BTreeMap::from([("a", 1)])), map);
        assert_eq!(nameless(&serde_json::json!({"kind": "Hi"})), map);
        assert_eq!(nameless(&(1, 2)), "a tuple");
        assert_eq!(nameless(&Some(Ping)), "an Option");
        assert_eq!(nameless(&()), "()");
        assert_eq!(
            message(&42).unwrap_err().to_string(),
            "a message must be a struct or an enum variant, whose name is its kind, and this one \
             is a number; send a struct deriving Serialize that holds it"
        );
    }

    #[test]
    fn content_that_cannot_be_written_is_misuse_naming_the_message() {
        /// A value whose own Serialize fails, as one holding a lock already taken might.
        struct Unwritable;

        impl Serialize for Unwritable {
            fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
                Err(ser::Error::custom("it is not ready"))
            }
        }

        #[derive(Serialize)]
        struct Scores {
            held: Unwritable,
        }

        let misuse = message(&Scores { held: Unwritable }).unwrap_err();
        assert_eq!(
            misuse,
            Misuse::Unwritable {
                what: "the message Scores".to_owned(),
                reason: "it is not ready".to_owned(),
            }
        );
    }

    /// A map whose keys are not strings, which JSON could not write, is written as it is.
    #[test]
    fn a_map_s_keys_need_not_be_strings() {
        #[derive(Serialize)]
        struct Scores {
            by_pair: BTreeMap<(u8, u8), u32>,
        }

        let (_, payload) = message(&Scores {
            by_pair: BTreeMap::from([((1, 2), 3)]),
        })
        .unwrap();
        // fixmap of 1: "by_pair" → fixmap of 1: [1, 2] → 3
        assert_eq!(payload, b"\x81\xa7by_pair\x81\x92\x01\x02\x03");
    }
}
