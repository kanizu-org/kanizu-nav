//! Strict JSON reading shared by the three transit documents (SPEC §4).
//!
//! Every document is integers only: a `1.0`, `0.5` or `1e2` where an
//! integer belongs is an error, as are unknown fields, a field given twice,
//! a nullable field left out, and a wrong `schema`.

use std::fmt;

use serde::de::{self, DeserializeOwned};
use serde::{Deserialize, Deserializer, Serialize};

/// Whether synthetic data is acceptable. Production refuses it (§4.1, §4.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataMode {
    Production,
    Demo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocError {
    /// Not JSON, or not the document's shape: a fraction, an unknown or
    /// repeated field, a missing field or a wrong `schema`.
    Shape(String),
    /// Well formed, but its content breaks a rule of the format.
    Invalid(String),
    /// Synthetic data outside demo mode.
    SyntheticRefused,
}

impl fmt::Display for DocError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shape(why) => write!(f, "malformed transit document: {why}"),
            Self::Invalid(why) => write!(f, "invalid transit document: {why}"),
            Self::SyntheticRefused => f.write_str("synthetic transit data is refused outside demo mode"),
        }
    }
}

impl std::error::Error for DocError {}

pub(crate) fn invalid(why: impl Into<String>) -> DocError {
    DocError::Invalid(why.into())
}

pub(crate) fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, DocError> {
    serde_json::from_slice(bytes).map_err(|e| DocError::Shape(e.to_string()))
}

/// A field that must be present and may be `null`. Plain `Option` fields
/// would let a writer leave the field out, and a missing `delay_s` must not
/// read the same as a deliberate "unknown".
pub(crate) fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    Option::<T>::deserialize(d)
}

/// Japanese is required, English optional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Name {
    pub ja: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub en: Option<String>,
}

macro_rules! schema_tag {
    ($(#[$doc:meta])* $name:ident = $tag:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
        pub enum $name {
            #[default]
            #[serde(rename = $tag)]
            V1,
        }

        /// Only the string itself. A derived reader would also take serde's
        /// other spelling of a unit variant, `{"tag": null}`.
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                struct Tag;
                impl de::Visitor<'_> for Tag {
                    type Value = $name;

                    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                        f.write_str(concat!("the string \"", $tag, "\""))
                    }

                    fn visit_str<E: de::Error>(self, text: &str) -> Result<$name, E> {
                        if text == $tag {
                            Ok($name::V1)
                        } else {
                            Err(E::invalid_value(de::Unexpected::Str(text), &self))
                        }
                    }
                }
                d.deserialize_str(Tag)
            }
        }
    };
}

schema_tag!(
    /// `"schema": "transit-calibration.v1"`.
    CalibrationSchema = "transit-calibration.v1"
);
schema_tag!(
    /// `"schema": "transit-network.v1"`.
    NetworkSchema = "transit-network.v1"
);
schema_tag!(
    /// `"schema": "transit-live.v1"`.
    LiveSchema = "transit-live.v1"
);
