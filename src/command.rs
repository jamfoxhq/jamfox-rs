//! Commands: a game's `Command` enum, read from a command message's kind and payload.
//!
//! The kind names a variant and the payload is the variant's content in the SDK's
//! [encoding](crate::encoding), so a command reads as serde reads an externally tagged enum, with
//! the tag taken from the message rather than the payload. serde itself matches the kind against
//! the variants, so an alias or a `#[serde(other)]` variant works as it would anywhere else.

use std::fmt;

use crate::PAYLOAD_LIMIT;
use crate::encoding::{self, Reader};
use crate::frame::{Payload, Reader as Fields};
use serde::de::value::{MapDeserializer, StrDeserializer};
use serde::de::{
    self, DeserializeOwned, DeserializeSeed, Deserializer, EnumAccess, IgnoredAny,
    IntoDeserializer, MapAccess, VariantAccess, Visitor,
};

/// Checks that `C` is a plain enum in serde's default representation, the one a command message's
/// kind and payload can be read as, and returns its variants' names as serde gives them.
///
/// A start that finds otherwise fails, with the advice this returns: an enum with
/// `#[serde(tag = "…")]`, with or without `content`, or with `#[serde(untagged)]`, reads its
/// variant from inside the payload, where a command's payload does not hold it.
pub(crate) fn shape<C: DeserializeOwned>() -> Result<&'static [&'static str], String> {
    let mut variants = None;
    // The probe fails every call, so that nothing is built: only what C asked for matters.
    let _ = C::deserialize(Shape {
        variants: &mut variants,
    });
    variants.ok_or_else(|| {
        "the Command type must be a plain enum deriving Deserialize (serde's default \
         representation; no #[serde(tag)], untagged or content)"
            .to_owned()
    })
}

/// Reads a command whose message said `kind` and `payload`, or says why it cannot, in the sentence
/// its player is refused with.
///
/// The kind is checked first: one that names no variant is refused naming the ones there are. An
/// empty payload reads as nil. A unit variant takes nil or any map, whose entries it ignores; a
/// struct variant reads nil as an empty map; a newtype or a tuple variant reads its content as
/// serde does. A member the variant has no field for is ignored, at any depth, as serde ignores it.
pub(crate) fn decode<C: DeserializeOwned>(kind: &str, payload: &[u8]) -> Result<C, String> {
    const NIL: &[u8] = &[0xc0];
    let mut rest: &[u8] = if payload.is_empty() { NIL } else { payload };
    let command = C::deserialize(Kinded {
        kind,
        content: &mut encoding::reader(&mut rest),
    })
    .map_err(|refused| match refused {
        Refused::Kind([]) => {
            format!("no handler for command {kind}; this game takes no commands")
        }
        Refused::Kind(variants) => format!(
            "no handler for command {kind}; this game takes {}",
            variants.join(", ")
        ),
        Refused::Payload(why) => format!("{kind} could not be decoded: {why}"),
    })?;
    if !rest.is_empty() {
        return Err(format!(
            "{kind} could not be decoded: {} bytes are left over after its content",
            rest.len()
        ));
    }
    Ok(command)
}

/// Why a command did not decode.
#[derive(Debug)]
enum Refused {
    /// Its kind names no variant. These are the names that would.
    Kind(&'static [&'static str]),
    /// Its payload does not read as the variant, for serde's reason.
    Payload(String),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Kind(variants) => write!(f, "no variant of that name; there are {variants:?}"),
            Refused::Payload(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Refused {}

impl de::Error for Refused {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Refused::Payload(message.to_string())
    }

    /// serde's enums call this when the kind matches none of their variants, with the names
    /// that would have matched.
    fn unknown_variant(_: &str, expected: &'static [&'static str]) -> Self {
        Refused::Kind(expected)
    }
}

impl From<rmp_serde::decode::Error> for Refused {
    fn from(why: rmp_serde::decode::Error) -> Self {
        Refused::Payload(encoding::said(&why))
    }
}

/// The deserializer for [`shape`]: it records the variants an enum asks for, and fails
/// everything, so that no command is built.
struct Shape<'a> {
    variants: &'a mut Option<&'static [&'static str]>,
}

impl<'de> Deserializer<'de> for Shape<'_> {
    type Error = de::value::Error;

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        variants: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, Self::Error> {
        *self.variants = Some(variants);
        Err(de::Error::custom("only the variants were asked for"))
    }

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Self::Error> {
        Err(de::Error::custom("not a plain enum"))
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        option unit unit_struct newtype_struct seq tuple tuple_struct map struct identifier
        ignored_any
    }
}

/// A command as a deserializer: an enum whose variant is the message's kind and whose content is
/// the payload.
struct Kinded<'k, 'j, 'r, 'de> {
    kind: &'k str,
    content: &'j mut Reader<'r, 'de>,
}

impl<'de> Deserializer<'de> for Kinded<'_, '_, '_, 'de> {
    type Error = Refused;

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Refused> {
        visitor.visit_enum(self)
    }

    /// Only an enum reads as a command, and every start checks that the game's is one.
    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Refused> {
        Err(Refused::Payload(
            "the Command type is not a plain enum".to_owned(),
        ))
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        option unit unit_struct newtype_struct seq tuple tuple_struct map struct identifier
        ignored_any
    }
}

impl<'k, 'j, 'r, 'de> EnumAccess<'de> for Kinded<'k, 'j, 'r, 'de> {
    type Error = Refused;
    type Variant = Content<'j, 'r, 'de>;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Content<'j, 'r, 'de>), Refused> {
        let kind: StrDeserializer<'k, Refused> = self.kind.into_deserializer();
        let variant = seed.deserialize(kind)?;
        Ok((
            variant,
            Content {
                content: self.content,
            },
        ))
    }
}

/// The payload, read as the content of the variant the kind named.
struct Content<'j, 'r, 'de> {
    content: &'j mut Reader<'r, 'de>,
}

impl<'de> VariantAccess<'de> for Content<'_, '_, 'de> {
    type Error = Refused;

    fn unit_variant(self) -> Result<(), Refused> {
        Ok(self.content.deserialize_option(UnitContent)?)
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, Refused> {
        Ok(seed.deserialize(&mut *self.content)?)
    }

    fn tuple_variant<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value, Refused> {
        Ok(self.content.deserialize_tuple(len, visitor)?)
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Refused> {
        Ok(self
            .content
            .deserialize_option(StructContent { fields, visitor })?)
    }
}

/// A unit variant's content: nil, or a map, whose entries are ignored, so that a client that sends
/// an empty map for every command works.
struct UnitContent;

impl<'de> Visitor<'de> for UnitContent {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("nil or a map")
    }

    fn visit_none<E: de::Error>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_some<D: Deserializer<'de>>(self, content: D) -> Result<(), D::Error> {
        content.deserialize_map(self)
    }

    fn visit_map<M: MapAccess<'de>>(self, mut members: M) -> Result<(), M::Error> {
        while members.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(())
    }
}

/// A struct variant's content: nil reads as an empty map, so that a command whose fields all have
/// defaults can be sent with nothing.
struct StructContent<V> {
    fields: &'static [&'static str],
    visitor: V,
}

impl<'de, V: Visitor<'de>> Visitor<'de> for StructContent<V> {
    type Value = V::Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.visitor.expecting(f)
    }

    fn visit_none<E: de::Error>(self) -> Result<V::Value, E> {
        let nothing = std::iter::empty::<((), ())>();
        self.visitor.visit_map(MapDeserializer::new(nothing))
    }

    fn visit_some<D: Deserializer<'de>>(self, content: D) -> Result<V::Value, D::Error> {
        content.deserialize_struct("", self.fields, self.visitor)
    }
}

/// The payload of a `Refused`, to a page or to another actor alike: `text(kind) bytes(reason)`, in
/// the encodings the ABI's own messages use, as the `jamfox:v0` contract has every SDK write it, naming
/// the kind of the command or message it refuses, and its reason in the SDK's encoding. The receiver
/// tells which of its own it was by the meta a refusal carries back; the kind is here so that an
/// actor, which keeps nothing of what it sent, can say what was refused, and a page's client hands
/// only the reason on. The wrapper is the ABI's, not the SDK's, so that an SDK of another encoding
/// writes and reads it the same way.
///
/// A payload larger than [`PAYLOAD_LIMIT`] would be dropped by the server after the commit, and the
/// sender would hear nothing at all, so its reason is replaced by a sentence of the SDK's saying
/// so, and a line on stderr says what the reason was. A refusal has no caller to hand an error to:
/// it is the handler's return value, and the command is refused either way.
pub(crate) fn refusal(kind: &str, reason: &[u8]) -> Vec<u8> {
    let payload = wrapped(kind, reason);
    if payload.len() <= PAYLOAD_LIMIT {
        return payload;
    }
    eprintln!(
        "jamfox: the refusal of a {kind} is {} bytes, more than the {PAYLOAD_LIMIT} (64 KiB) a \
         message may carry, so it is sent with a sentence saying so in place of its reason; refuse \
         with a shorter reason",
        payload.len()
    );
    let sentence = format!(
        "the reason this was refused for was {} bytes, too big to send",
        reason.len()
    );
    // Within the limit for any kind a sender's SDK writes, which is at most KIND_LIMIT bytes.
    wrapped(kind, &encoding::sentence(&sentence))
}

fn wrapped(kind: &str, reason: &[u8]) -> Vec<u8> {
    Payload::default().text(kind).bytes(reason).into_bytes()
}

/// A `Refused`'s payload read back: the kind it refuses and its reason, in the encoding of the SDK
/// that refused, or `None` for a payload that is no refusal, which no SDK writes. Bytes after the
/// reason are passed over, as a field a later SDK appends would be.
pub(crate) fn refused(payload: &[u8]) -> Option<(String, Vec<u8>)> {
    let mut fields = Fields::new(payload);
    let kind = fields.text("kind").ok()?;
    let reason = fields.bytes("reason").ok()?;
    Some((kind.to_owned(), reason.to_vec()))
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use serde_json::{Value, json};

    use super::*;

    /// A refusal is the kind and the reason in the ABI's encodings, and reads back as them; a field
    /// a later SDK appends is passed over; and a payload that is no refusal reads as none.
    #[test]
    fn a_refusal_reads_back_as_its_kind_and_its_reason() {
        let reason = encoding::sentence("full");
        let written = refusal("Seat", &reason);
        // text(kind): length 4, "Seat"; bytes(reason): length 5, the string "full"
        assert_eq!(written, b"\x04\0\0\0Seat\x05\0\0\0\xa4full");
        assert_eq!(refused(&written), Some(("Seat".to_owned(), reason.clone())));
        let appended = [&written[..], b"\x01\0\0\0x"].concat();
        assert_eq!(refused(&appended), Some(("Seat".to_owned(), reason)));
        assert_eq!(refused(b"\xa4full"), None);
        assert_eq!(refused(b""), None);
    }

    #[derive(Debug, PartialEq, Deserialize)]
    enum Command {
        Increment {
            by: i64,
        },
        Rename {
            to: String,
            #[serde(default)]
            note: String,
        },
        Resign,
        Echo(Value),
        Swap(u8, u8),
        Nested {
            inner: Inner,
        },
        Flat {
            #[serde(flatten)]
            inner: Inner,
        },
        Defaulted {
            #[serde(default)]
            count: u32,
            maybe: Option<String>,
        },
    }

    #[derive(Debug, PartialEq, Deserialize)]
    struct Inner {
        value: u8,
    }

    /// The command `kind` whose payload is `payload` written as a page's client writes it.
    fn read(kind: &str, payload: Value) -> Result<Command, String> {
        decode(kind, &rmp_serde::to_vec(&payload).unwrap())
    }

    #[test]
    fn a_kind_that_names_no_variant_is_refused_naming_those_there_are() {
        assert_eq!(
            read("Bogus", json!({})),
            Err(
                "no handler for command Bogus; this game takes Increment, Rename, Resign, Echo, \
                 Swap, Nested, Flat, Defaulted"
                    .to_owned()
            )
        );
        // The kind is checked before the payload is read.
        assert_eq!(
            decode::<Command>("Bogus", b"\xc1"),
            Err(
                "no handler for command Bogus; this game takes Increment, Rename, Resign, Echo, \
                 Swap, Nested, Flat, Defaulted"
                    .to_owned()
            )
        );
    }

    #[test]
    fn an_enum_with_no_variants_takes_no_commands() {
        #[derive(Debug, Deserialize)]
        enum Nothing {}

        assert_eq!(
            decode::<Nothing>("Anything", b"").unwrap_err(),
            "no handler for command Anything; this game takes no commands"
        );
    }

    #[test]
    fn a_payload_that_does_not_decode_is_refused_with_serdes_reason() {
        assert_eq!(
            read("Increment", json!({"by": "three"})),
            Err(
                "Increment could not be decoded: found a string where its type has something else"
                    .to_owned()
            )
        );
        // A map of one entry, cut short.
        assert_eq!(
            decode::<Command>("Increment", b"\x81"),
            Err("Increment could not be decoded: it ends part way through a value".to_owned())
        );
        let mut trailing = rmp_serde::to_vec(&json!({"by": 1})).unwrap();
        trailing.push(0x80);
        assert_eq!(
            decode::<Command>("Increment", &trailing),
            Err(
                "Increment could not be decoded: 1 bytes are left over after its content"
                    .to_owned()
            )
        );
    }

    #[test]
    fn a_member_the_variant_has_no_field_for_is_ignored_at_any_depth() {
        assert_eq!(
            read("Increment", json!({"by": 3, "extra": 1})),
            Ok(Command::Increment { by: 3 })
        );
        assert_eq!(
            read(
                "Nested",
                json!({"inner": {"value": 2, "volume": 11}, "other": [1]})
            ),
            Ok(Command::Nested {
                inner: Inner { value: 2 }
            })
        );
        assert_eq!(
            read("Flat", json!({"value": 4, "volume": 11})),
            Ok(Command::Flat {
                inner: Inner { value: 4 }
            })
        );
        assert_eq!(read("Resign", json!({"why": "bored"})), Ok(Command::Resign));
    }

    #[test]
    fn a_unit_variant_takes_nothing_nil_or_any_map() {
        assert_eq!(decode::<Command>("Resign", b""), Ok(Command::Resign));
        for payload in [json!(null), json!({}), json!({"a": 1})] {
            assert_eq!(
                read("Resign", payload.clone()),
                Ok(Command::Resign),
                "{payload}"
            );
        }
        assert_eq!(
            read("Resign", json!(5)),
            Err(
                "Resign could not be decoded: invalid type: integer `5`, expected nil or a map"
                    .to_owned()
            )
        );
    }

    #[test]
    fn a_struct_variant_reads_nothing_and_nil_as_an_empty_map() {
        let none = Ok(Command::Defaulted {
            count: 0,
            maybe: None,
        });
        assert_eq!(decode::<Command>("Defaulted", b""), none);
        for payload in [json!(null), json!({})] {
            assert_eq!(
                read("Defaulted", payload.clone()),
                Ok(Command::Defaulted {
                    count: 0,
                    maybe: None
                }),
                "{payload}"
            );
        }
        assert_eq!(
            read("Defaulted", json!({"count": 2, "maybe": "x"})),
            Ok(Command::Defaulted {
                count: 2,
                maybe: Some("x".to_owned())
            })
        );
    }

    #[test]
    fn a_missing_field_is_refused_unless_it_has_a_default() {
        assert_eq!(
            decode::<Command>("Increment", b""),
            Err("Increment could not be decoded: missing field `by`".to_owned())
        );
        assert_eq!(
            read("Increment", json!({})),
            Err("Increment could not be decoded: missing field `by`".to_owned())
        );
        assert_eq!(
            read("Rename", json!({"to": "Rook"})),
            Ok(Command::Rename {
                to: "Rook".to_owned(),
                note: String::new()
            })
        );
    }

    #[test]
    fn newtype_and_tuple_variants_read_their_content() {
        assert_eq!(
            read("Echo", json!({"a": [1, 2.5, null]})),
            Ok(Command::Echo(json!({"a": [1, 2.5, null]})))
        );
        assert_eq!(
            decode::<Command>("Echo", b""),
            Ok(Command::Echo(Value::Null))
        );
        assert_eq!(read("Swap", json!([1, 2])), Ok(Command::Swap(1, 2)));
        assert_eq!(
            read("Swap", json!([1])),
            Err(
                "Swap could not be decoded: invalid length 1, expected tuple variant \
                 Command::Swap with 2 elements"
                    .to_owned()
            )
        );
    }

    /// What JSON could not carry, a float that is no number and a map keyed by numbers, reads as
    /// it was written.
    #[test]
    fn what_json_could_not_carry_reads_as_it_was_written() {
        #[derive(Debug, Deserialize)]
        enum Exact {
            Floats(Vec<f64>),
            Keyed(std::collections::BTreeMap<u32, String>),
        }

        let floats = rmp_serde::to_vec(&[f64::NAN, f64::INFINITY]).unwrap();
        let Ok(Exact::Floats(read)) = decode::<Exact>("Floats", &floats) else {
            panic!("floats read")
        };
        assert!(read[0].is_nan() && read[1] == f64::INFINITY, "{read:?}");
        let keyed = rmp_serde::to_vec(&std::collections::BTreeMap::from([(3u32, "c")])).unwrap();
        let Ok(Exact::Keyed(read)) = decode::<Exact>("Keyed", &keyed) else {
            panic!("a map keyed by numbers reads")
        };
        assert_eq!(read[&3], "c");
    }

    #[test]
    fn an_alias_and_an_other_variant_work_as_serde_says() {
        #[derive(Debug, PartialEq, Deserialize)]
        enum Lenient {
            #[serde(alias = "Hello")]
            Hi,
            #[serde(other)]
            Unknown,
        }

        assert_eq!(decode::<Lenient>("Hello", b""), Ok(Lenient::Hi));
        assert_eq!(decode::<Lenient>("Whatever", b"\x80"), Ok(Lenient::Unknown));
    }

    #[test]
    fn the_shape_of_a_plain_enum_is_its_variants() {
        assert_eq!(
            shape::<Command>(),
            Ok(&[
                "Increment",
                "Rename",
                "Resign",
                "Echo",
                "Swap",
                "Nested",
                "Flat",
                "Defaulted"
            ][..])
        );
    }

    #[test]
    fn anything_but_a_plain_enum_has_no_shape_and_gets_advice() {
        #[derive(Deserialize)]
        #[serde(tag = "type")]
        #[allow(dead_code)]
        enum Tagged {
            A,
        }

        #[derive(Deserialize)]
        #[serde(tag = "t", content = "c")]
        #[allow(dead_code)]
        enum Adjacent {
            A,
        }

        #[derive(Deserialize)]
        #[serde(untagged)]
        #[allow(dead_code)]
        enum Untagged {
            A(u8),
        }

        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct NotAnEnum {
            a: u8,
        }

        let advice = "the Command type must be a plain enum deriving Deserialize (serde's \
                      default representation; no #[serde(tag)], untagged or content)";
        assert_eq!(shape::<Tagged>().unwrap_err(), advice);
        assert_eq!(shape::<Adjacent>().unwrap_err(), advice);
        assert_eq!(shape::<Untagged>().unwrap_err(), advice);
        assert_eq!(shape::<NotAnEnum>().unwrap_err(), advice);
        assert_eq!(shape::<u32>().unwrap_err(), advice);
    }
}
