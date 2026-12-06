//! Hardened, zero-copy ZIP central-directory reader.
//!
//! The index stores offsets, never references, so the same [`ArchiveIndex`]
//! serves an `mmap`, an `Arc<[u8]>`, a plain `&[u8]` and an
//! [`ArchiveSource`]. STORE entries in memory are handed out as subslices of
//! the backing buffer, nothing copied; a source copies each range in as it is
//! read.
//!
//! Hardening, all enforced at [`ArchiveIndex::parse`] before any payload is
//! touched:
//! - entry names must be relative, forward-slash, free of `..` / `.` / NUL /
//!   drive prefixes, and unique;
//! - every payload must lie inside the buffer, before the central directory,
//!   and must not overlap another entry (overlapping-file zip bombs);
//! - only STORE and DEFLATE are accepted; encryption and multi-disk are not;
//! - declared decompressed sizes are capped per entry and archive-wide, and
//!   the caps are enforced again while inflating.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::error::PackageError;

const SIG_EOCD: u32 = 0x0605_4b50;
const SIG_EOCD64: u32 = 0x0606_4b50;
const SIG_EOCD64_LOCATOR: u32 = 0x0706_4b50;
const SIG_CENTRAL: u32 = 0x0201_4b50;
const SIG_LOCAL: u32 = 0x0403_4b50;

const EOCD_LEN: usize = 22;
const CENTRAL_LEN: usize = 46;
const LOCAL_LEN: usize = 30;

/// An archive held where the reader cannot borrow it (in the browser, a
/// JavaScript `ArrayBuffer` outside the wasm memory): ranges are copied in
/// as they are read, an entry at a time, and let go of after.
pub trait ArchiveSource: Send + Sync {
    /// The archive's length in bytes.
    fn size(&self) -> u64;
    /// A copy of the `len` bytes at `offset`. The range is always within
    /// [`size`](Self::size).
    fn read(&self, offset: u64, len: usize) -> std::io::Result<Vec<u8>>;
}

/// The bytes of an archive, as [`ArchiveIndex`] reads them.
#[derive(Clone, Copy)]
pub enum Data<'a> {
    /// In memory: ranges are borrowed.
    Resident(&'a [u8]),
    /// Behind a source: ranges are copied in.
    Source(&'a dyn ArchiveSource),
}

impl<'a> From<&'a [u8]> for Data<'a> {
    fn from(bytes: &'a [u8]) -> Self {
        Self::Resident(bytes)
    }
}

impl<'a> From<&'a Vec<u8>> for Data<'a> {
    fn from(bytes: &'a Vec<u8>) -> Self {
        Self::Resident(bytes)
    }
}

impl<'a> Data<'a> {
    /// The archive's length in bytes.
    pub fn size(&self) -> u64 {
        match self {
            Self::Resident(bytes) => bytes.len() as u64,
            Self::Source(source) => source.size(),
        }
    }

    /// The `len` bytes at `at`; `Truncated(what)` when they run past the end.
    pub fn range(&self, at: u64, len: usize, what: &'static str) -> Result<Cow<'a, [u8]>, PackageError> {
        match *self {
            Self::Resident(bytes) => {
                usize::try_from(at).ok().and_then(|start| bytes.get(start..start.checked_add(len)?)).map(Cow::Borrowed).ok_or(PackageError::Truncated(what))
            }
            Self::Source(source) => {
                if at.checked_add(len as u64).is_none_or(|end| end > source.size()) {
                    return Err(PackageError::Truncated(what));
                }
                let bytes = source.read(at, len)?;
                // A source that shrank under the package reads short.
                if bytes.len() != len {
                    return Err(PackageError::Truncated(what));
                }
                Ok(Cow::Owned(bytes))
            }
        }
    }
}

/// Byte boundary every STORE payload must start on in `schema_version` 1.1+.
pub const STORE_ALIGNMENT: u64 = 64;

/// Resource caps applied while indexing and inflating an archive.
#[derive(Debug, Clone, Copy)]
pub struct ZipLimits {
    pub max_entries: u64,
    /// Cap on a single DEFLATE entry's decompressed size.
    pub max_inflated_entry: u64,
    /// Cap on the sum of all DEFLATE entries' declared decompressed sizes.
    pub max_inflated_total: u64,
    pub max_name_len: usize,
}

impl Default for ZipLimits {
    fn default() -> Self {
        Self { max_entries: 4_096, max_inflated_entry: 128 << 20, max_inflated_total: 512 << 20, max_name_len: 1_024 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Stored,
    Deflated,
}

#[derive(Debug, Clone)]
pub struct ZipEntry {
    pub name: String,
    pub method: Method,
    pub crc32: u32,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub header_offset: u64,
    /// File offset of the first payload byte.
    pub data_offset: u64,
}

impl ZipEntry {
    pub fn is_dir(&self) -> bool {
        self.name.ends_with('/')
    }

    /// True when the payload starts on a 64-byte file-offset boundary.
    pub fn is_store_aligned(&self) -> bool {
        self.data_offset % STORE_ALIGNMENT == 0
    }
}

#[derive(Debug, Clone)]
pub struct ArchiveIndex {
    entries: Vec<ZipEntry>,
    by_name: HashMap<String, u32>,
    limits: ZipLimits,
}

struct Reader<'a> {
    data: Data<'a>,
}

impl<'a> Reader<'a> {
    fn bytes(&self, at: u64, len: usize, what: &'static str) -> Result<Cow<'a, [u8]>, PackageError> {
        self.data.range(at, len, what)
    }
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().expect("8-byte slice"))
}

fn validate_name(name: &str, limits: &ZipLimits) -> Result<(), &'static str> {
    if name.is_empty() {
        return Err("empty name");
    }
    if name.len() > limits.max_name_len {
        return Err("name too long");
    }
    if name.contains('\0') {
        return Err("embedded NUL");
    }
    if name.contains('\\') {
        return Err("backslash separator");
    }
    if name.starts_with('/') {
        return Err("absolute path");
    }
    if name.split('/').next().is_some_and(|first| first.contains(':')) {
        return Err("drive or scheme prefix");
    }
    let body = name.strip_suffix('/').unwrap_or(name);
    for component in body.split('/') {
        match component {
            ".." => return Err("parent-directory traversal"),
            "." => return Err("current-directory component"),
            "" => return Err("empty path component"),
            _ => {}
        }
    }
    Ok(())
}

impl ArchiveIndex {
    pub fn parse<'a>(data: impl Into<Data<'a>>, limits: ZipLimits) -> Result<Self, PackageError> {
        let data = data.into();
        let r = Reader { data };
        let size = data.size();
        if size < EOCD_LEN as u64 {
            return Err(PackageError::NotAZip("file is empty or truncated"));
        }

        // The EOCD sits at the very end, followed only by its own comment:
        // the last 22 bytes when there is none, as in every exported package.
        let last = r.bytes(size - EOCD_LEN as u64, EOCD_LEN, "end of central directory")?;
        let no_comment = u32_at(&last, 0) == SIG_EOCD && u16_at(&last, 20) == 0;
        let scan_floor = if no_comment { size - EOCD_LEN as u64 } else { size.saturating_sub((EOCD_LEN + u16::MAX as usize) as u64) };
        let tail = if no_comment { last } else { r.bytes(scan_floor, (size - scan_floor) as usize, "end of central directory")? };
        let eocd_in_tail = (0..=tail.len() - EOCD_LEN)
            .rev()
            .find(|&at| u32_at(&tail, at) == SIG_EOCD && at + EOCD_LEN + u16_at(&tail, at + 20) as usize == tail.len())
            .ok_or(PackageError::NotAZip("no end-of-central-directory record"))?;
        let eocd_at = scan_floor + eocd_in_tail as u64;
        let eocd = &tail[eocd_in_tail..eocd_in_tail + EOCD_LEN];
        if u16_at(eocd, 4) != 0 || u16_at(eocd, 6) != 0 {
            return Err(PackageError::UnsupportedZip("multi-disk archive"));
        }
        let mut entry_count = u64::from(u16_at(eocd, 10));
        let mut cd_size = u64::from(u32_at(eocd, 12));
        let mut cd_offset = u64::from(u32_at(eocd, 16));

        if entry_count == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF {
            let locator_at = eocd_at.checked_sub(20).ok_or(PackageError::Truncated("zip64 locator"))?;
            let locator = r.bytes(locator_at, 20, "zip64 locator")?;
            if u32_at(&locator, 0) != SIG_EOCD64_LOCATOR {
                return Err(PackageError::NotAZip("zip64 sizes without a zip64 locator"));
            }
            let eocd64 = r.bytes(u64_at(&locator, 8), 56, "zip64 end-of-central-directory")?;
            if u32_at(&eocd64, 0) != SIG_EOCD64 {
                return Err(PackageError::NotAZip("bad zip64 end-of-central-directory signature"));
            }
            if u32_at(&eocd64, 16) != 0 || u32_at(&eocd64, 20) != 0 {
                return Err(PackageError::UnsupportedZip("multi-disk archive"));
            }
            entry_count = u64_at(&eocd64, 32);
            cd_size = u64_at(&eocd64, 40);
            cd_offset = u64_at(&eocd64, 48);
        }

        if entry_count > limits.max_entries {
            return Err(PackageError::TooManyEntries { count: entry_count, limit: limits.max_entries });
        }
        let cd_end = cd_offset.checked_add(cd_size).ok_or(PackageError::Truncated("central directory"))?;
        if cd_end > eocd_at {
            return Err(PackageError::Truncated("central directory"));
        }

        let mut entries = Vec::with_capacity(entry_count as usize);
        let mut by_name = HashMap::with_capacity(entry_count as usize);
        let mut inflated_total = 0u64;
        let mut at = cd_offset;
        for _ in 0..entry_count {
            let h = &*r.bytes(at, CENTRAL_LEN, "central directory header")?;
            if u32_at(h, 0) != SIG_CENTRAL {
                return Err(PackageError::NotAZip("bad central directory signature"));
            }
            let flags = u16_at(h, 8);
            let method_raw = u16_at(h, 10);
            let crc32 = u32_at(h, 16);
            let mut compressed_size = u64::from(u32_at(h, 20));
            let mut uncompressed_size = u64::from(u32_at(h, 24));
            let name_len = u16_at(h, 28) as usize;
            let extra_len = u16_at(h, 30) as usize;
            let comment_len = u16_at(h, 32) as usize;
            let disk_start = u16_at(h, 34);
            let mut header_offset = u64::from(u32_at(h, 42));

            let name_bytes = r.bytes(at + CENTRAL_LEN as u64, name_len, "entry name")?;
            let extra = r.bytes(at + (CENTRAL_LEN + name_len) as u64, extra_len, "entry extra field")?;
            at += (CENTRAL_LEN + name_len + extra_len + comment_len) as u64;
            if at > cd_end {
                return Err(PackageError::Truncated("central directory"));
            }

            let name = match std::str::from_utf8(&name_bytes) {
                Ok(name) => name.to_owned(),
                Err(_) => return Err(PackageError::UnsafePath { name: String::from_utf8_lossy(&name_bytes).into_owned(), reason: "name is not UTF-8" }),
            };
            if let Err(reason) = validate_name(&name, &limits) {
                return Err(PackageError::UnsafePath { name, reason });
            }

            // Zip64 extended information: fields appear only for saturated values, in this order.
            let mut x = 0;
            while x + 4 <= extra.len() {
                let (id, size) = (u16_at(&extra, x), u16_at(&extra, x + 2) as usize);
                let body = extra.get(x + 4..x + 4 + size).ok_or(PackageError::Truncated("zip64 extra field"))?;
                if id == 0x0001 {
                    let mut p = 0;
                    let mut next = || -> Result<u64, PackageError> {
                        let v = body.get(p..p + 8).map(|b| u64_at(b, 0)).ok_or(PackageError::Truncated("zip64 extra field"));
                        p += 8;
                        v
                    };
                    if uncompressed_size == 0xFFFF_FFFF {
                        uncompressed_size = next()?;
                    }
                    if compressed_size == 0xFFFF_FFFF {
                        compressed_size = next()?;
                    }
                    if header_offset == 0xFFFF_FFFF {
                        header_offset = next()?;
                    }
                }
                x += 4 + size;
            }

            if disk_start != 0 && disk_start != 0xFFFF {
                return Err(PackageError::UnsupportedZip("multi-disk archive"));
            }
            if flags & 0x0041 != 0 {
                return Err(PackageError::UnsupportedZip("encrypted entry"));
            }
            let method = match method_raw {
                0 => Method::Stored,
                8 => Method::Deflated,
                _ => return Err(PackageError::UnsupportedZip("compression method other than STORE/DEFLATE")),
            };
            if method == Method::Stored && compressed_size != uncompressed_size {
                return Err(PackageError::EntryOutOfBounds { name });
            }

            let local = &*r.bytes(header_offset, LOCAL_LEN, "local file header").map_err(|_| PackageError::EntryOutOfBounds { name: name.clone() })?;
            if u32_at(local, 0) != SIG_LOCAL {
                return Err(PackageError::NotAZip("bad local file header signature"));
            }
            let local_name_len = u16_at(local, 26) as usize;
            let local_extra_len = u16_at(local, 28) as usize;
            let local_name = r
                .bytes(header_offset + LOCAL_LEN as u64, local_name_len, "local entry name")
                .map_err(|_| PackageError::EntryOutOfBounds { name: name.clone() })?;
            // A local header naming a different file is a parser-confusion attack.
            if local_name != name_bytes || u16_at(local, 8) != method_raw {
                return Err(PackageError::UnsupportedZip("local header disagrees with central directory"));
            }
            let data_offset = header_offset + (LOCAL_LEN + local_name_len + local_extra_len) as u64;
            let data_end = data_offset.checked_add(compressed_size);
            if data_end.is_none_or(|end| end > cd_offset) {
                return Err(PackageError::EntryOutOfBounds { name });
            }

            if method == Method::Deflated {
                if uncompressed_size > limits.max_inflated_entry {
                    return Err(PackageError::EntryTooLarge { name, size: uncompressed_size, limit: limits.max_inflated_entry });
                }
                inflated_total = inflated_total.saturating_add(uncompressed_size);
                if inflated_total > limits.max_inflated_total {
                    return Err(PackageError::TotalSizeExceeded { declared: inflated_total, limit: limits.max_inflated_total });
                }
            }

            if by_name.insert(name.clone(), entries.len() as u32).is_some() {
                return Err(PackageError::DuplicateEntry(name));
            }
            entries.push(ZipEntry { name, method, crc32, compressed_size, uncompressed_size, header_offset, data_offset });
        }

        let mut order: Vec<u32> = (0..entries.len() as u32).collect();
        order.sort_unstable_by_key(|&i| entries[i as usize].header_offset);
        for pair in order.windows(2) {
            let (a, b) = (&entries[pair[0] as usize], &entries[pair[1] as usize]);
            if b.header_offset < a.data_offset + a.compressed_size {
                return Err(PackageError::OverlappingEntries { a: a.name.clone(), b: b.name.clone() });
            }
        }

        Ok(Self { entries, by_name, limits })
    }

    pub fn entries(&self) -> &[ZipEntry] {
        &self.entries
    }

    pub fn get(&self, name: &str) -> Option<&ZipEntry> {
        self.by_name.get(name).map(|&i| &self.entries[i as usize])
    }

    fn require(&self, name: &str) -> Result<&ZipEntry, PackageError> {
        self.get(name).ok_or_else(|| PackageError::MissingEntry(name.to_owned()))
    }

    fn payload<'a>(&self, data: Data<'a>, entry: &ZipEntry) -> Result<Cow<'a, [u8]>, PackageError> {
        // Bounds were proven against this archive's central directory in `parse`.
        data.range(entry.data_offset, entry.compressed_size as usize, "entry payload")
    }

    /// The STORE entry `name`, or why it is not one.
    pub fn stored_entry(&self, name: &str) -> Result<&ZipEntry, PackageError> {
        let entry = self.require(name)?;
        match entry.method {
            Method::Stored => Ok(entry),
            Method::Deflated => Err(PackageError::EntryNotStored { name: name.to_owned() }),
        }
    }

    /// The bytes of a STORE entry: a view into resident `data`, a copy out of a source.
    pub fn stored<'a>(&self, data: impl Into<Data<'a>>, name: &str) -> Result<Cow<'a, [u8]>, PackageError> {
        self.payload(data.into(), self.stored_entry(name)?)
    }

    /// Entry bytes: as [`stored`](Self::stored) for STORE, inflated
    /// (size-capped, CRC-checked) for DEFLATE. `cap` further restricts the
    /// decompressed size.
    pub fn read<'a>(&self, data: impl Into<Data<'a>>, name: &str, cap: u64) -> Result<Cow<'a, [u8]>, PackageError> {
        let entry = self.require(name)?;
        let limit = cap.min(self.limits.max_inflated_entry);
        if entry.uncompressed_size > limit {
            return Err(PackageError::EntryTooLarge { name: name.to_owned(), size: entry.uncompressed_size, limit });
        }
        let payload = self.payload(data.into(), entry)?;
        let bytes = match entry.method {
            Method::Stored => payload,
            Method::Deflated => {
                // The declared size is the hard output ceiling: a stream that
                // tries to produce more is a bomb, not a bigger file.
                let out = miniz_oxide::inflate::decompress_to_vec_with_limit(&payload, entry.uncompressed_size as usize).map_err(|e| match e.status {
                    miniz_oxide::inflate::TINFLStatus::HasMoreOutput => {
                        PackageError::EntryTooLarge { name: name.to_owned(), size: entry.uncompressed_size + 1, limit: entry.uncompressed_size }
                    }
                    _ => PackageError::Inflate { name: name.to_owned(), reason: "corrupt DEFLATE stream" },
                })?;
                if out.len() as u64 != entry.uncompressed_size {
                    return Err(PackageError::Inflate { name: name.to_owned(), reason: "decompressed size differs from header" });
                }
                Cow::Owned(out)
            }
        };
        if crc32fast::hash(&bytes) != entry.crc32 {
            return Err(PackageError::CrcMismatch { name: name.to_owned() });
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_validation() {
        let limits = ZipLimits::default();
        for ok in ["manifest.json", "3d/floors/1f.glb", "imdf/", "a/b/c.d"] {
            assert!(validate_name(ok, &limits).is_ok(), "{ok}");
        }
        for bad in ["", "/etc/passwd", "../x", "a/../b", "a/./b", "a//b", "C:/x", "a\\b", "a\0b", "./a", ".."] {
            assert!(validate_name(bad, &limits).is_err(), "{bad:?}");
        }
    }
}
