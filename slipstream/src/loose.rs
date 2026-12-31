//! Values from the session bus whose types their senders choose, read without trusting them: a
//! hint or a property of a type Slipstream uses is kept in that type, and any other is skipped as
//! it is read. Read into zbus's own `Value`, a picture would become a value for every byte of it,
//! dozens of times its size, before anything could look at how big it is.

use std::fmt;

use serde::{
    Deserialize, Deserializer,
    de::{Error, IgnoredAny, SeqAccess, Visitor},
};
use zbus::zvariant::{Signature, Type};

/// A picture as the notification hints carry one, `(iiibiiay)`: width, height, bytes per row,
/// alpha, bits per sample, channels, and the pixels.
pub type Picture = (i32, i32, i32, bool, i32, i32, Vec<u8>);

#[derive(Debug, Clone, PartialEq)]
pub enum Loose {
    Text(String),
    Texts(Vec<String>),
    Flag(bool),
    /// A whole number of any width that fits.
    Number(i64),
    Picture(Picture),
    /// Something of a type nothing here uses.
    Other,
}

impl Loose {
    pub fn text(&self) -> Option<&str> {
        match self {
            Loose::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn number(&self) -> Option<i64> {
        match self {
            Loose::Number(number) => Some(*number),
            _ => None,
        }
    }
}

impl Type for Loose {
    const SIGNATURE: &'static Signature = &Signature::Variant;
}

impl<'de> Deserialize<'de> for Loose {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_struct("Variant", &["signature", "value"], LooseVisitor)
    }
}

struct LooseVisitor;

impl<'de> Visitor<'de> for LooseVisitor {
    type Value = Loose;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a variant")
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Loose, S::Error> {
        fn next<'de, T: Deserialize<'de>, S: SeqAccess<'de>>(seq: &mut S) -> Result<T, S::Error> {
            seq.next_element()?
                .ok_or_else(|| S::Error::custom("a variant with nothing in it"))
        }
        let signature: Signature = next(&mut seq)?;
        Ok(match signature.to_string().as_str() {
            "s" => Loose::Text(next(&mut seq)?),
            "as" => Loose::Texts(next(&mut seq)?),
            "b" => Loose::Flag(next(&mut seq)?),
            "y" => Loose::Number(next::<u8, _>(&mut seq)?.into()),
            "n" => Loose::Number(next::<i16, _>(&mut seq)?.into()),
            "q" => Loose::Number(next::<u16, _>(&mut seq)?.into()),
            "i" => Loose::Number(next::<i32, _>(&mut seq)?.into()),
            "u" => Loose::Number(next::<u32, _>(&mut seq)?.into()),
            "x" => Loose::Number(next(&mut seq)?),
            "t" => i64::try_from(next::<u64, _>(&mut seq)?).map_or(Loose::Other, Loose::Number),
            "(iiibiiay)" => Loose::Picture(next(&mut seq)?),
            _ => {
                next::<IgnoredAny, _>(&mut seq)?;
                Loose::Other
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use zbus::zvariant::{LE, Value, serialized::Context, to_bytes};

    use super::*;

    /// Every kind of hint in one message, as it comes off the bus: what isn't used is stepped
    /// over, and what follows it still reads right.
    #[test]
    fn each_value_is_read_in_its_own_type_and_the_rest_are_skipped() {
        let picture: Picture = (1, 1, 4, true, 8, 4, vec![1, 2, 3, 4]);
        let nested = HashMap::from([("deep", Value::from(vec![1.5f64, 2.5]))]);
        let sent: Vec<(Value, Loose)> = vec![
            (Value::from("hi"), Loose::Text("hi".into())),
            (Value::from(nested), Loose::Other),
            (
                Value::from(vec!["a", "b"]),
                Loose::Texts(vec!["a".into(), "b".into()]),
            ),
            (Value::from(true), Loose::Flag(true)),
            (Value::from(2.5f64), Loose::Other),
            (Value::from(2u8), Loose::Number(2)),
            (Value::from(-3i32), Loose::Number(-3)),
            (Value::from(1i64 << 40), Loose::Number(1 << 40)),
            (Value::from(u64::MAX), Loose::Other),
            (Value::from(picture.clone()), Loose::Picture(picture)),
            (Value::from(vec![0u8; 9]), Loose::Other),
            (Value::from(7u32), Loose::Number(7)),
        ];
        let (values, expected): (Vec<Value>, Vec<Loose>) = sent.into_iter().unzip();
        let bytes = to_bytes(Context::new_dbus(LE, 0), &values).unwrap();
        let (read, _): (Vec<Loose>, _) = bytes.deserialize().unwrap();
        assert_eq!(read, expected);
    }
}
