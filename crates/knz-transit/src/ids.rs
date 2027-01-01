//! Identifiers shared by every transit document (SPEC §4.4).
//!
//! The core never parses a train number or an ODPT identifier: they are
//! opaque, non-empty labels. Only [`ServiceDate`] has structure.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Milliseconds since the Unix epoch, UTC. Always the corrected clock (§6.2).
pub type UnixMs = i64;

/// Longest identifier accepted from a document.
const MAX_ID_BYTES: usize = 128;

macro_rules! text_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(Box<str>);

        impl $name {
            pub fn new(text: impl Into<String>) -> Result<Self, IdError> {
                Self::try_from(text.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// Invented, such as `odpt.Railway:Synthetic.Demo`: the operator, which comes first
            /// after the colon, is `Synthetic`. No real operator has that name.
            pub fn is_synthetic(&self) -> bool {
                let local = self.0.split_once(':').map_or(&*self.0, |(_, local)| local);
                local.split('.').next().is_some_and(|operator| operator.eq_ignore_ascii_case("synthetic"))
            }
        }

        impl TryFrom<String> for $name {
            type Error = IdError;
            fn try_from(text: String) -> Result<Self, IdError> {
                check_text(&text)?;
                Ok(Self(text.into_boxed_str()))
            }
        }

        impl From<$name> for String {
            fn from(id: $name) -> String {
                id.0.into()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

text_id!(
    /// `odpt.Railway:…`, or the synthetic demo railway.
    RailwayId
);
text_id!(
    /// `odpt.RailDirection:…`.
    RailDirection
);
text_id!(
    /// `odpt.Station:…`: a station on a railway, not a package.
    StationRef
);
text_id!(
    /// As printed by the operator. Not unique across railways (`1683K`).
    TrainNumber
);
text_id!(
    /// A formation of one length and car layout, shared by both faces of a journey.
    FormationId
);
text_id!(
    /// One platform edge that serves one track.
    FaceId
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdError {
    Empty,
    TooLong,
    ControlCharacter,
    BadDate,
    BadSha256,
}

impl fmt::Display for IdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "identifier is empty",
            Self::TooLong => "identifier is longer than 128 bytes",
            Self::ControlCharacter => "identifier contains a control character",
            Self::BadDate => "service date must be a real date written YYYY-MM-DD",
            Self::BadSha256 => "package_sha256 must be 64 lowercase hex digits",
        })
    }
}

impl std::error::Error for IdError {}

fn check_text(text: &str) -> Result<(), IdError> {
    if text.is_empty() {
        Err(IdError::Empty)
    } else if text.len() > MAX_ID_BYTES {
        Err(IdError::TooLong)
    } else if text.chars().any(char::is_control) {
        Err(IdError::ControlCharacter)
    } else {
        Ok(())
    }
}

/// A service day as the operator's calendar names it, `YYYY-MM-DD`.
/// Times in a network document count seconds from this day's start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ServiceDate {
    year: u16,
    month: u8,
    day: u8,
}

impl ServiceDate {
    pub fn new(year: u16, month: u8, day: u8) -> Result<Self, IdError> {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => return Err(IdError::BadDate),
        };
        if (1..=days).contains(&day) && (1000..=9999).contains(&year) {
            Ok(Self { year, month, day })
        } else {
            Err(IdError::BadDate)
        }
    }
}

impl TryFrom<String> for ServiceDate {
    type Error = IdError;
    fn try_from(text: String) -> Result<Self, IdError> {
        let b = text.as_bytes();
        let digits = |range: std::ops::Range<usize>| -> Result<u16, IdError> {
            b[range].iter().try_fold(0u16, |acc, &c| if c.is_ascii_digit() { Ok(acc * 10 + u16::from(c - b'0')) } else { Err(IdError::BadDate) })
        };
        if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
            return Err(IdError::BadDate);
        }
        Self::new(digits(0..4)?, digits(5..7)? as u8, digits(8..10)? as u8)
    }
}

impl From<ServiceDate> for String {
    fn from(date: ServiceDate) -> String {
        date.to_string()
    }
}

impl fmt::Display for ServiceDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// SHA-256 of the exact `.knznav` bytes a client opens, as 64 lowercase hex digits.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PackageSha256(Box<str>);

impl PackageSha256 {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for PackageSha256 {
    type Error = IdError;
    fn try_from(text: String) -> Result<Self, IdError> {
        if text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            Ok(Self(text.into_boxed_str()))
        } else {
            Err(IdError::BadSha256)
        }
    }
}

impl From<PackageSha256> for String {
    fn from(sha: PackageSha256) -> String {
        sha.0.into()
    }
}

/// One run of one train. The same number on two railways is two trains,
/// and the same number on two service dates is two runs.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ServiceKey {
    pub railway: RailwayId,
    pub service_date: ServiceDate,
    pub train_number: TrainNumber,
}
