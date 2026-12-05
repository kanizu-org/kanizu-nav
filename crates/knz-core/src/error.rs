//! Typed errors. Every failure a host app can hit carries a stable
//! [`code`](PackageError::code) so FFI layers never have to parse messages.

use std::fmt;

/// Why a `.knznav` archive could not be opened or read.
#[derive(Debug)]
#[non_exhaustive]
pub enum PackageError {
    Io(std::io::Error),
    /// The buffer is not a ZIP archive (no end-of-central-directory record).
    NotAZip(&'static str),
    /// A record runs past the end of the buffer.
    Truncated(&'static str),
    /// Valid ZIP, but a feature `.knznav` forbids (encryption, multi-disk,
    /// a compression method other than STORE / DEFLATE).
    UnsupportedZip(&'static str),
    /// Entry name escapes the archive root or is otherwise unsafe.
    UnsafePath {
        name: String,
        reason: &'static str,
    },
    DuplicateEntry(String),
    TooManyEntries {
        count: u64,
        limit: u64,
    },
    EntryOutOfBounds {
        name: String,
    },
    /// Two entries share payload bytes (overlapping-file zip bomb).
    OverlappingEntries {
        a: String,
        b: String,
    },
    MissingEntry(String),
    /// A zero-copy slice was requested for a DEFLATE entry.
    EntryNotStored {
        name: String,
    },
    /// Declared or actual decompressed size exceeds the configured cap.
    EntryTooLarge {
        name: String,
        size: u64,
        limit: u64,
    },
    /// Sum of declared decompressed sizes exceeds the archive-wide cap.
    TotalSizeExceeded {
        declared: u64,
        limit: u64,
    },
    Inflate {
        name: String,
        reason: &'static str,
    },
    CrcMismatch {
        name: String,
    },
    ChecksumMismatch {
        name: String,
        expected: String,
        actual: String,
    },
    ContentHashMismatch {
        expected: String,
        actual: String,
    },
    /// A checksummed package references a member its checksum table omits,
    /// so verification could not vouch for it.
    UnchecksummedEntry {
        name: String,
    },
    /// Full verification of a checksummed package found members its
    /// checksum table does not list.
    UnlistedEntries {
        names: Vec<String>,
    },
    /// `schema_version` 1.1+ requires `content_hash`.
    MissingContentHash,
    UnsupportedSchemaVersion {
        entry: String,
        found: String,
    },
    Json {
        entry: String,
        message: String,
    },
    /// Well-formed JSON that violates the v1 schema contract.
    Schema {
        entry: String,
        message: String,
    },
    UnsupportedFrame(String),
    /// `schema_version` 1.1+ STORE payload not on a 64-byte boundary.
    Misaligned {
        name: String,
        payload_offset: u64,
    },
    InvalidGlb {
        name: String,
        reason: &'static str,
    },
    /// The manifest and graph declare more levels than a `u16` index holds.
    TooManyLevels {
        limit: usize,
    },
}

impl PackageError {
    /// Stable machine-readable code for FFI consumers.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io(_) => "io",
            Self::NotAZip(_) => "not_a_zip",
            Self::Truncated(_) => "truncated",
            Self::UnsupportedZip(_) => "unsupported_zip",
            Self::UnsafePath { .. } => "unsafe_path",
            Self::DuplicateEntry(_) => "duplicate_entry",
            Self::TooManyEntries { .. } => "too_many_entries",
            Self::EntryOutOfBounds { .. } => "entry_out_of_bounds",
            Self::OverlappingEntries { .. } => "overlapping_entries",
            Self::MissingEntry(_) => "missing_entry",
            Self::EntryNotStored { .. } => "entry_not_stored",
            Self::EntryTooLarge { .. } => "entry_too_large",
            Self::TotalSizeExceeded { .. } => "total_size_exceeded",
            Self::Inflate { .. } => "inflate_failed",
            Self::CrcMismatch { .. } => "crc_mismatch",
            Self::ChecksumMismatch { .. } => "checksum_mismatch",
            Self::ContentHashMismatch { .. } => "content_hash_mismatch",
            Self::UnchecksummedEntry { .. } => "unchecksummed_entry",
            Self::UnlistedEntries { .. } => "unlisted_entries",
            Self::MissingContentHash => "missing_content_hash",
            Self::UnsupportedSchemaVersion { .. } => "unsupported_schema_version",
            Self::Json { .. } => "malformed_json",
            Self::Schema { .. } => "schema_violation",
            Self::UnsupportedFrame(_) => "unsupported_frame",
            Self::Misaligned { .. } => "misaligned_store_entry",
            Self::InvalidGlb { .. } => "invalid_glb",
            Self::TooManyLevels { .. } => "too_many_levels",
        }
    }

    pub(crate) fn schema(entry: &str, message: impl Into<String>) -> Self {
        Self::Schema { entry: entry.to_owned(), message: message.into() }
    }
}

impl fmt::Display for PackageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "I/O error: {e}"),
            Self::NotAZip(why) => write!(f, "not a ZIP/.knznav archive: {why}"),
            Self::Truncated(what) => write!(f, "archive truncated while reading {what}"),
            Self::UnsupportedZip(what) => write!(f, "unsupported ZIP feature: {what}"),
            Self::UnsafePath { name, reason } => write!(f, "unsafe entry path {name:?}: {reason}"),
            Self::DuplicateEntry(name) => write!(f, "duplicate entry {name:?}"),
            Self::TooManyEntries { count, limit } => write!(f, "archive declares {count} entries (limit {limit})"),
            Self::EntryOutOfBounds { name } => write!(f, "entry {name:?} lies outside the archive"),
            Self::OverlappingEntries { a, b } => write!(f, "entries {a:?} and {b:?} overlap"),
            Self::MissingEntry(name) => write!(f, "missing required entry: {name}"),
            Self::EntryNotStored { name } => write!(f, "entry {name:?} is compressed; no zero-copy slice available"),
            Self::EntryTooLarge { name, size, limit } => {
                write!(f, "entry {name:?} decompresses to {size} bytes (limit {limit})")
            }
            Self::TotalSizeExceeded { declared, limit } => {
                write!(f, "archive decompresses to {declared} bytes (limit {limit})")
            }
            Self::Inflate { name, reason } => write!(f, "cannot inflate {name:?}: {reason}"),
            Self::CrcMismatch { name } => write!(f, "CRC-32 mismatch in {name:?}"),
            Self::ChecksumMismatch { name, expected, actual } => {
                write!(f, "SHA-256 mismatch in {name:?}: expected {expected}, got {actual}")
            }
            Self::ContentHashMismatch { expected, actual } => {
                write!(f, "content_hash mismatch: manifest says {expected}, archive is {actual}")
            }
            Self::UnchecksummedEntry { name } => write!(f, "{name:?} is referenced by the manifest but has no checksum"),
            Self::UnlistedEntries { names } => write!(f, "{} archive member(s) are not in the checksum table: {}", names.len(), names.join(", ")),
            Self::MissingContentHash => write!(f, "content_hash is required for schema_version 1.1+"),
            Self::UnsupportedSchemaVersion { entry, found } => {
                write!(f, "{entry}: unsupported schema_version {found:?} (this reader supports 1.x)")
            }
            Self::Json { entry, message } => write!(f, "malformed JSON in {entry}: {message}"),
            Self::Schema { entry, message } => write!(f, "{entry} invalid ({message})"),
            Self::UnsupportedFrame(frame) => write!(f, "unsupported manifest.frame {frame:?}"),
            Self::Misaligned { name, payload_offset } => {
                write!(f, "STORE entry {name:?} starts at offset {payload_offset}, not on a 64-byte boundary (required in 1.1+)")
            }
            Self::InvalidGlb { name, reason } => write!(f, "{name:?} is not a valid GLB: {reason}"),
            Self::TooManyLevels { limit } => write!(f, "package declares more than {limit} levels"),
        }
    }
}

impl std::error::Error for PackageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for PackageError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
