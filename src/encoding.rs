//! The SDK's one encoding for a game's own values: what it stores, and what it sends to players and
//! to other actors.
//!
//! It is MessagePack, with a struct written as a map from its field names rather than an array of
//! its fields in order, so that a value an earlier or later version of its type wrote reads as
//! serde's attributes say: a field added since reads with `#[serde(default)]`, and a field the
//! reader does not know is ignored. NaN and the infinities read back as themselves.
//!
//! It is written as serde's human-readable formats are, so that a type that writes itself one way
//! for people and another for machines, such as a uuid, a date or an IP address, is written as the
//! string a page shows: what MessagePack holds carries no type, so a page could not tell 16 bytes
//! of a uuid from 16 bytes of anything else. A unit struct is nil, as `()` is ([`UnitAsNil`]).

use serde::de::DeserializeOwned;
use serde::ser::{
    Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant, SerializeTuple,
    SerializeTupleStruct, SerializeTupleVariant, Serializer,
};

use rmp_serde::config::{DefaultConfig, HumanReadableConfig, StructMapConfig};
use rmp_serde::decode::ReadReader;

/// The serializer every value the SDK writes goes through.
pub(crate) type Writer<'w> =
    rmp_serde::Serializer<&'w mut Vec<u8>, HumanReadableConfig<StructMapConfig<DefaultConfig>>>;

/// The deserializer every value the SDK reads goes through, reading from a slice that it moves
/// along, so that what is left after a value is there to see.
pub(crate) type Reader<'r, 'de> =
    rmp_serde::Deserializer<ReadReader<&'r mut &'de [u8]>, HumanReadableConfig<DefaultConfig>>;

pub(crate) fn writer(out: &mut Vec<u8>) -> Writer<'_> {
    rmp_serde::Serializer::new(out)
        .with_struct_map()
        .with_human_readable()
}

pub(crate) fn reader<'r, 'de>(rest: &'r mut &'de [u8]) -> Reader<'r, 'de> {
    rmp_serde::Deserializer::new(rest).with_human_readable()
}

/// `value`, encoded.
pub(crate) fn to_bytes<T: Serialize + ?Sized>(
    value: &T,
) -> Result<Vec<u8>, rmp_serde::encode::Error> {
    let mut out = Vec::new();
    value.serialize(UnitAsNil(&mut writer(&mut out)))?;
    Ok(out)
}

/// `bytes`, read as a `T`. Bytes left over after the value are an error: they are no value this
/// SDK wrote.
pub(crate) fn from_bytes<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, rmp_serde::decode::Error> {
    let mut rest = bytes;
    let value = T::deserialize(&mut reader(&mut rest))?;
    match rest.len() {
        0 => Ok(value),
        left => Err(serde::de::Error::custom(format_args!(
            "{left} bytes are left over after the value"
        ))),
    }
}

/// Why bytes did not read, in words a player or a developer can act on. rmp_serde says a value of
/// the wrong kind as the MessagePack marker it met, `wrong msgpack marker FixStr(5)`, which is said
/// here as what that marker begins: `found a string where its type has something else`; and bytes
/// cut short as the read that failed. serde's own reasons, such as a missing field, are already
/// words.
pub(crate) fn said(error: &rmp_serde::decode::Error) -> String {
    use rmp::Marker;
    use rmp_serde::decode::Error;
    let marker = match error {
        Error::TypeMismatch(marker) => marker,
        Error::InvalidMarkerRead(_) | Error::InvalidDataRead(_) => {
            return "it ends part way through a value".to_owned();
        }
        _ => return error.to_string(),
    };
    let what = match marker {
        Marker::Null => "nil",
        Marker::True | Marker::False => "a bool",
        Marker::FixPos(_)
        | Marker::FixNeg(_)
        | Marker::U8
        | Marker::U16
        | Marker::U32
        | Marker::U64
        | Marker::I8
        | Marker::I16
        | Marker::I32
        | Marker::I64 => "an integer",
        Marker::F32 | Marker::F64 => "a float",
        Marker::FixStr(_) | Marker::Str8 | Marker::Str16 | Marker::Str32 => "a string",
        Marker::Bin8 | Marker::Bin16 | Marker::Bin32 => "bytes",
        Marker::FixArray(_) | Marker::Array16 | Marker::Array32 => "an array",
        Marker::FixMap(_) | Marker::Map16 | Marker::Map32 => "a map",
        Marker::FixExt1
        | Marker::FixExt2
        | Marker::FixExt4
        | Marker::FixExt8
        | Marker::FixExt16
        | Marker::Ext8
        | Marker::Ext16
        | Marker::Ext32 => "an extension",
        Marker::Reserved => "a byte that begins no value",
    };
    format!("found {what} where its type has something else")
}

/// A sentence of the SDK's own, as a reason a refusal carries: a string.
pub(crate) fn sentence(text: &str) -> Vec<u8> {
    to_bytes(text).expect("MessagePack writes any string")
}

/// A unit struct written as nil, as `()` is, wherever it is in a value, rather than as the empty
/// array rmp_serde writes: a page reads nil as `null`, which says "nothing" as a unit struct means
/// it, where `[]` would be a list that happens to be empty. serde reads nil back as a unit struct.
///
/// Every other call goes to the serializer inside unchanged. A value inside a compound reaches its
/// serializer through the compound, so each one is wrapped in [`Nested`] on the way in, which
/// serializes it with this again.
pub(crate) struct UnitAsNil<S>(pub(crate) S);

/// A value inside a compound, serialized with [`UnitAsNil`].
struct Nested<'a, T: ?Sized>(&'a T);

impl<T: Serialize + ?Sized> Serialize for Nested<'_, T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(UnitAsNil(serializer))
    }
}

impl<S: Serializer> Serializer for UnitAsNil<S> {
    type Ok = S::Ok;
    type Error = S::Error;
    type SerializeSeq = UnitAsNil<S::SerializeSeq>;
    type SerializeTuple = UnitAsNil<S::SerializeTuple>;
    type SerializeTupleStruct = UnitAsNil<S::SerializeTupleStruct>;
    type SerializeTupleVariant = UnitAsNil<S::SerializeTupleVariant>;
    type SerializeMap = UnitAsNil<S::SerializeMap>;
    type SerializeStruct = UnitAsNil<S::SerializeStruct>;
    type SerializeStructVariant = UnitAsNil<S::SerializeStructVariant>;

    fn is_human_readable(&self) -> bool {
        self.0.is_human_readable()
    }

    fn serialize_unit_struct(self, _: &'static str) -> Result<S::Ok, S::Error> {
        self.0.serialize_unit()
    }

    fn serialize_bool(self, v: bool) -> Result<S::Ok, S::Error> {
        self.0.serialize_bool(v)
    }
    fn serialize_i8(self, v: i8) -> Result<S::Ok, S::Error> {
        self.0.serialize_i8(v)
    }
    fn serialize_i16(self, v: i16) -> Result<S::Ok, S::Error> {
        self.0.serialize_i16(v)
    }
    fn serialize_i32(self, v: i32) -> Result<S::Ok, S::Error> {
        self.0.serialize_i32(v)
    }
    fn serialize_i64(self, v: i64) -> Result<S::Ok, S::Error> {
        self.0.serialize_i64(v)
    }
    fn serialize_i128(self, v: i128) -> Result<S::Ok, S::Error> {
        self.0.serialize_i128(v)
    }
    fn serialize_u8(self, v: u8) -> Result<S::Ok, S::Error> {
        self.0.serialize_u8(v)
    }
    fn serialize_u16(self, v: u16) -> Result<S::Ok, S::Error> {
        self.0.serialize_u16(v)
    }
    fn serialize_u32(self, v: u32) -> Result<S::Ok, S::Error> {
        self.0.serialize_u32(v)
    }
    fn serialize_u64(self, v: u64) -> Result<S::Ok, S::Error> {
        self.0.serialize_u64(v)
    }
    fn serialize_u128(self, v: u128) -> Result<S::Ok, S::Error> {
        self.0.serialize_u128(v)
    }
    fn serialize_f32(self, v: f32) -> Result<S::Ok, S::Error> {
        self.0.serialize_f32(v)
    }
    fn serialize_f64(self, v: f64) -> Result<S::Ok, S::Error> {
        self.0.serialize_f64(v)
    }
    fn serialize_char(self, v: char) -> Result<S::Ok, S::Error> {
        self.0.serialize_char(v)
    }
    fn serialize_str(self, v: &str) -> Result<S::Ok, S::Error> {
        self.0.serialize_str(v)
    }
    fn serialize_bytes(self, v: &[u8]) -> Result<S::Ok, S::Error> {
        self.0.serialize_bytes(v)
    }
    fn serialize_none(self) -> Result<S::Ok, S::Error> {
        self.0.serialize_none()
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<S::Ok, S::Error> {
        self.0.serialize_some(&Nested(value))
    }
    fn serialize_unit(self) -> Result<S::Ok, S::Error> {
        self.0.serialize_unit()
    }
    fn serialize_unit_variant(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
    ) -> Result<S::Ok, S::Error> {
        self.0.serialize_unit_variant(name, index, variant)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        value: &T,
    ) -> Result<S::Ok, S::Error> {
        self.0.serialize_newtype_struct(name, &Nested(value))
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<S::Ok, S::Error> {
        self.0
            .serialize_newtype_variant(name, index, variant, &Nested(value))
    }
    fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq, S::Error> {
        self.0.serialize_seq(len).map(UnitAsNil)
    }
    fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple, S::Error> {
        self.0.serialize_tuple(len).map(UnitAsNil)
    }
    fn serialize_tuple_struct(
        self,
        name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleStruct, S::Error> {
        self.0.serialize_tuple_struct(name, len).map(UnitAsNil)
    }
    fn serialize_tuple_variant(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleVariant, S::Error> {
        self.0
            .serialize_tuple_variant(name, index, variant, len)
            .map(UnitAsNil)
    }
    fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap, S::Error> {
        self.0.serialize_map(len).map(UnitAsNil)
    }
    fn serialize_struct(
        self,
        name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStruct, S::Error> {
        self.0.serialize_struct(name, len).map(UnitAsNil)
    }
    fn serialize_struct_variant(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStructVariant, S::Error> {
        self.0
            .serialize_struct_variant(name, index, variant, len)
            .map(UnitAsNil)
    }
}

impl<S: SerializeSeq> SerializeSeq for UnitAsNil<S> {
    type Ok = S::Ok;
    type Error = S::Error;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), S::Error> {
        self.0.serialize_element(&Nested(value))
    }
    fn end(self) -> Result<S::Ok, S::Error> {
        self.0.end()
    }
}

impl<S: SerializeTuple> SerializeTuple for UnitAsNil<S> {
    type Ok = S::Ok;
    type Error = S::Error;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), S::Error> {
        self.0.serialize_element(&Nested(value))
    }
    fn end(self) -> Result<S::Ok, S::Error> {
        self.0.end()
    }
}

impl<S: SerializeTupleStruct> SerializeTupleStruct for UnitAsNil<S> {
    type Ok = S::Ok;
    type Error = S::Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), S::Error> {
        self.0.serialize_field(&Nested(value))
    }
    fn end(self) -> Result<S::Ok, S::Error> {
        self.0.end()
    }
}

impl<S: SerializeTupleVariant> SerializeTupleVariant for UnitAsNil<S> {
    type Ok = S::Ok;
    type Error = S::Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), S::Error> {
        self.0.serialize_field(&Nested(value))
    }
    fn end(self) -> Result<S::Ok, S::Error> {
        self.0.end()
    }
}

impl<S: SerializeMap> SerializeMap for UnitAsNil<S> {
    type Ok = S::Ok;
    type Error = S::Error;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), S::Error> {
        self.0.serialize_key(&Nested(key))
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), S::Error> {
        self.0.serialize_value(&Nested(value))
    }
    fn end(self) -> Result<S::Ok, S::Error> {
        self.0.end()
    }
}

impl<S: SerializeStruct> SerializeStruct for UnitAsNil<S> {
    type Ok = S::Ok;
    type Error = S::Error;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), S::Error> {
        self.0.serialize_field(key, &Nested(value))
    }
    fn skip_field(&mut self, key: &'static str) -> Result<(), S::Error> {
        self.0.skip_field(key)
    }
    fn end(self) -> Result<S::Ok, S::Error> {
        self.0.end()
    }
}

impl<S: SerializeStructVariant> SerializeStructVariant for UnitAsNil<S> {
    type Ok = S::Ok;
    type Error = S::Error;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), S::Error> {
        self.0.serialize_field(key, &Nested(value))
    }
    fn skip_field(&mut self, key: &'static str) -> Result<(), S::Error> {
        self.0.skip_field(key)
    }
    fn end(self) -> Result<S::Ok, S::Error> {
        self.0.end()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::net::Ipv4Addr;

    use serde::{Deserialize, Serialize};

    use super::*;

    /// Bytes a game marks as bytes with the serde_bytes crate itself, rather than with
    /// `jamfox::bytes`, are written as MessagePack bin, which a page reads as a Uint8Array, rather
    /// than as an array of numbers; nested in a struct as well.
    #[test]
    fn bytes_marked_as_bytes_are_bin_and_read_back() {
        #[derive(Serialize, Deserialize, PartialEq, Debug)]
        struct Blob {
            #[serde(with = "serde_bytes")]
            data: Vec<u8>,
        }

        let buf = serde_bytes::ByteBuf::from(vec![1, 2, 255]);
        let written = to_bytes(&buf).unwrap();
        assert_eq!(written, [0xc4, 3, 1, 2, 255]);
        assert_eq!(from_bytes::<serde_bytes::ByteBuf>(&written).unwrap(), buf);

        let blob = Blob { data: vec![7; 300] };
        let written = to_bytes(&blob).unwrap();
        // A map of one, "data", then bin 16 of 300 bytes.
        assert_eq!(
            written[..8],
            [0x81, 0xa4, b'd', b'a', b't', b'a', 0xc5, 0x01]
        );
        assert_eq!(written[8], 0x2c);
        assert_eq!(from_bytes::<Blob>(&written).unwrap(), blob);
    }

    /// A struct is a map from its field names, so a reader with a field more or less reads it.
    #[test]
    fn a_struct_is_a_map_read_by_its_field_names() {
        #[derive(Serialize)]
        struct Old {
            x: u8,
            gone: bool,
        }
        #[derive(Deserialize, Debug, PartialEq)]
        struct New {
            x: u8,
            #[serde(default)]
            added: u8,
        }
        let written = to_bytes(&Old { x: 7, gone: true }).unwrap();
        // fixmap of 2: "x" → 7, "gone" → true
        assert_eq!(written, b"\x82\xa1x\x07\xa4gone\xc3");
        assert_eq!(from_bytes::<New>(&written).unwrap(), New { x: 7, added: 0 });
    }

    /// A type with a human-readable form is written as it, as JSON wrote it.
    #[test]
    fn a_type_with_a_form_for_people_is_written_in_it() {
        let written = to_bytes(&Ipv4Addr::new(10, 0, 0, 1)).unwrap();
        assert_eq!(written, b"\xa810.0.0.1");
        assert_eq!(
            from_bytes::<Ipv4Addr>(&written).unwrap(),
            Ipv4Addr::new(10, 0, 0, 1)
        );
    }

    #[test]
    fn floats_read_back_exactly_nan_and_the_infinities_included() {
        let floats = vec![
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            985.690_694_632_869_5,
        ];
        let back: Vec<f64> = from_bytes(&to_bytes(&floats).unwrap()).unwrap();
        assert!(back[0].is_nan());
        assert_eq!(back[1..], floats[1..]);
    }

    #[test]
    fn a_map_s_keys_need_not_be_strings() {
        let map = BTreeMap::from([(3u32, "c"), (1, "a")]);
        let back: BTreeMap<u32, String> = from_bytes(&to_bytes(&map).unwrap()).unwrap();
        assert_eq!(
            back,
            BTreeMap::from([(1, "a".to_owned()), (3, "c".to_owned())])
        );
    }

    #[test]
    fn a_value_of_the_wrong_kind_is_said_in_words() {
        let error = from_bytes::<u32>(&to_bytes("three").unwrap()).unwrap_err();
        assert_eq!(
            said(&error),
            "found a string where its type has something else"
        );
    }

    /// A unit struct is nil wherever it is, as `()` is, and reads back as itself.
    #[test]
    fn a_unit_struct_is_nil_wherever_it_is() {
        #[derive(Serialize, Deserialize, Debug, PartialEq)]
        struct Pending;
        #[derive(Serialize, Deserialize, Debug, PartialEq)]
        struct Board {
            offer: Pending,
            offers: Vec<Pending>,
            maybe: Option<Pending>,
        }

        assert_eq!(to_bytes(&Pending).unwrap(), b"\xc0");
        let board = Board {
            offer: Pending,
            offers: vec![Pending],
            maybe: Some(Pending),
        };
        let written = to_bytes(&board).unwrap();
        // fixmap of 3: "offer" → nil, "offers" → [nil], "maybe" → nil
        assert_eq!(written, b"\x83\xa5offer\xc0\xa6offers\x91\xc0\xa5maybe\xc0");
        let back: Board = from_bytes(&written).unwrap();
        assert_eq!(back.offer, Pending);
    }

    #[test]
    fn bytes_left_over_after_the_value_are_an_error() {
        let mut written = to_bytes(&7u8).unwrap();
        written.push(0xc0);
        let error = from_bytes::<u8>(&written).unwrap_err().to_string();
        assert!(error.contains("1 bytes are left over"), "{error}");
    }
}
