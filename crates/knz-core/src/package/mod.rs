//! `.knznav` v1.0 / v1.1 reader.
//!
//! A [`LoadedPackage`] is immutable once built and is shared as
//! `Arc<LoadedPackage>`: a navigation session pins the archive (and its
//! `mmap`) for as long as a trip is active, and a package update is a new
//! `LoadedPackage` with a new generation swapped in at a session boundary.
//!
//! The backing bytes are a read-only file mapping (native), an `Arc<[u8]>`
//! or `Vec<u8>` (tests, hosts that hold the bytes), or an [`ArchiveSource`]
//! (the browser, where the archive stays in JavaScript memory). STORE entries
//! — every `.glb` — are served as subslices of a backing in memory, so a
//! 130 MiB archive is never copied to the heap; out of a source they are
//! copied in one entry at a time, as they are read.

pub mod context_labels;
pub mod l10n;
pub mod levels;
pub mod manifest;
pub mod poi;
pub mod zip;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::error::PackageError;
use crate::geo::EnuProjector;
use crate::routing::graph::{Graph, NodeIdx, TimeModel};
use crate::routing::spatial::{LevelScope, SpatialIndex};
use crate::search::SearchIndex;
use levels::{LevelIdx, Levels};
use manifest::{Manifest, MANIFEST_ENTRY};
use poi::{LockerBays, PoiTable};
pub use zip::ArchiveSource;
use zip::{ArchiveIndex, Data, Method, ZipLimits};

/// Where a bundle packs its 2D background plan when `entries` does not name it.
pub const CONTEXT_PLAN_ENTRY: &str = "context/plan.geojson";
/// Where a bundle packs its outdoor context props when `entries` does not name them.
pub const CONTEXT_PROPS_ENTRY: &str = "context/props.json";

/// Portals farther than this from any node on their level stay unbound.
const PORTAL_SNAP_RADIUS_M: f32 = 50.0;

static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

/// How much of the archive to hash while opening it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verify {
    /// Hash every member: `content_hash` and all per-entry checksums.
    /// Touches every page of the archive; use when a package first arrives.
    #[default]
    Full,
    /// Check `content_hash` against the manifest's checksum table and hash
    /// only the entries the loader parses. For reopening a file that was
    /// fully verified when it was stored under its content-addressed name.
    Index,
    /// Structural checks and CRC-32 only.
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlignmentPolicy {
    /// Refuse `schema_version` 1.1+ archives with a STORE payload off a
    /// 64-byte boundary, as the spec requires. 1.0 archives are only reported.
    #[default]
    RequireForV1_1,
    /// Never refuse; see [`LoadedPackage::alignment`].
    ReportOnly,
}

#[derive(Debug, Clone, Copy)]
pub struct OpenOptions {
    pub verify: Verify,
    pub alignment: AlignmentPolicy,
    pub limits: ZipLimits,
    /// Cap on any single JSON / GeoJSON entry after decompression.
    pub max_json_bytes: u64,
    pub time_model: TimeModel,
}

impl Default for OpenOptions {
    fn default() -> Self {
        Self {
            verify: Verify::Full,
            alignment: AlignmentPolicy::default(),
            limits: ZipLimits::default(),
            max_json_bytes: 64 << 20,
            time_model: TimeModel::default(),
        }
    }
}

impl OpenOptions {
    /// Options for reopening an archive already verified at download time.
    pub fn trusted_reopen() -> Self {
        Self { verify: Verify::Index, ..Self::default() }
    }
}

enum Backing {
    Shared(Arc<[u8]>),
    Owned(Vec<u8>),
    #[cfg(all(feature = "mmap", not(target_arch = "wasm32")))]
    Mapped(memmap2::Mmap),
    Source(Box<dyn ArchiveSource>),
}

impl Backing {
    fn data(&self) -> Data<'_> {
        match self {
            Self::Shared(bytes) => Data::Resident(bytes),
            Self::Owned(bytes) => Data::Resident(bytes),
            #[cfg(all(feature = "mmap", not(target_arch = "wasm32")))]
            Self::Mapped(map) => Data::Resident(map),
            Self::Source(source) => Data::Source(source.as_ref()),
        }
    }
}

/// 64-byte alignment of STORE payloads (required in 1.1+, recommended in 1.0).
#[derive(Debug, Clone, Default, Serialize)]
pub struct AlignmentReport {
    pub stored_entries: usize,
    pub aligned_entries: usize,
    pub misaligned: Vec<String>,
}

impl AlignmentReport {
    pub fn fully_aligned(&self) -> bool {
        self.misaligned.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentHashCheck {
    Verified,
    /// The manifest has no `content_hash` (allowed in 1.0).
    Absent,
    /// Present, but verification was skipped or needs [`Verify::Full`].
    NotChecked,
}

#[derive(Debug, Clone, Serialize)]
pub struct VerificationReport {
    pub mode: Verify,
    pub content_hash: ContentHashCheck,
    pub entries_hashed: usize,
    pub bytes_hashed: u64,
    /// Archive members a full pass found outside the checksum table. Only
    /// ever non-empty for a package with no checksum table: in a checksummed
    /// package an unlisted member fails verification.
    pub unlisted_entries: Vec<String>,
}

/// One GLB inside the archive: a view of a backing in memory, a copy out of
/// an [`ArchiveSource`].
#[derive(Debug, Clone)]
pub struct GlbSlice<'a> {
    pub bytes: std::borrow::Cow<'a, [u8]>,
    /// Offset of `bytes` in the archive file.
    pub file_offset: u64,
    /// `file_offset % 64 == 0`.
    pub aligned: bool,
    /// Total length the GLB header declares.
    pub declared_len: u32,
}

/// Where one GLB sits in the archive, without its bytes: what a host that
/// maps or slices the file itself needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlbRange {
    /// Offset of the GLB in the archive file.
    pub file_offset: u64,
    /// Length of the stored entry in bytes.
    pub len: u64,
    /// `file_offset % 64 == 0`.
    pub aligned: bool,
    /// Total length the GLB header declares.
    pub declared_len: u32,
}

pub struct LoadedPackage {
    backing: Backing,
    archive: ArchiveIndex,
    manifest: Manifest,
    levels: Levels,
    graph: Graph,
    pois: PoiTable,
    search: SearchIndex,
    spatial: SpatialIndex,
    projector: EnuProjector,
    portal_nodes: Vec<Option<NodeIdx>>,
    building_labels: Vec<context_labels::BuildingLabel>,
    alignment: AlignmentReport,
    verification: VerificationReport,
    warnings: Vec<String>,
    generation: u64,
    max_json_bytes: u64,
}

impl std::fmt::Debug for LoadedPackage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoadedPackage")
            .field("station_id", &self.manifest.station_id)
            .field("generation", &self.generation)
            .field("bytes", &self.backing.data().size())
            .finish_non_exhaustive()
    }
}

/// Chunk size for streaming `Verify::Full` SHA-256 over `ArchiveSource` STORE entries.
const VERIFY_CHUNK_BYTES: usize = 256 << 10;

fn sha256_tag_of_digest(digest: impl IntoIterator<Item = u8>) -> String {
    let mut tag = String::with_capacity(7 + 64);
    tag.push_str("sha256:");
    for byte in digest {
        tag.push(char::from_digit(u32::from(byte >> 4), 16).expect("nibble"));
        tag.push(char::from_digit(u32::from(byte & 0xf), 16).expect("nibble"));
    }
    tag
}

fn sha256_tag(bytes: &[u8]) -> String {
    sha256_tag_of_digest(Sha256::digest(bytes))
}

/// `content_hash` = SHA-256 over one `"<path>:sha256:<hex>\n"` line per
/// member, sorted by path. `manifest.json` is not a member: it carries the hash.
pub fn content_hash_of(checksums: &BTreeMap<String, String>) -> String {
    let mut canonical = String::new();
    for (path, sum) in checksums {
        canonical.push_str(path);
        canonical.push(':');
        canonical.push_str(sum);
        canonical.push('\n');
    }
    sha256_tag(canonical.as_bytes())
}

/// Hashes members on demand and remembers which ones are done.
struct Verifier<'a> {
    mode: Verify,
    data: Data<'a>,
    archive: &'a ArchiveIndex,
    max_json_bytes: u64,
    hashed: Vec<String>,
    bytes_hashed: u64,
}

impl<'a> Verifier<'a> {
    fn check(&mut self, name: &str, bytes: &[u8], expected: Option<&String>) -> Result<String, PackageError> {
        self.check_hash(name, sha256_tag(bytes), bytes.len() as u64, expected)
    }

    fn check_hash(&mut self, name: &str, actual: String, len: u64, expected: Option<&String>) -> Result<String, PackageError> {
        self.bytes_hashed += len;
        self.hashed.push(name.to_owned());
        match expected {
            Some(expected) if *expected != actual => Err(PackageError::ChecksumMismatch { name: name.to_owned(), expected: expected.clone(), actual }),
            _ => Ok(actual),
        }
    }

    /// Reads a JSON member, hashing it when the manifest lists a checksum.
    fn read_json(&mut self, name: &str, checksums: &BTreeMap<String, String>) -> Result<std::borrow::Cow<'a, [u8]>, PackageError> {
        let bytes = self.archive.read(self.data, name, self.max_json_bytes)?;
        if self.mode != Verify::None {
            if let Some(expected) = checksums.get(name) {
                self.check(name, &bytes, Some(expected))?;
            }
        }
        Ok(bytes)
    }

    /// Hashes every member not hashed yet; returns the full path → hash table.
    fn hash_remaining(&mut self, checksums: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>, PackageError> {
        if let Some(missing) = checksums.keys().find(|path| self.archive.get(path).is_none()) {
            return Err(PackageError::MissingEntry(missing.clone()));
        }
        let mut actual = BTreeMap::new();
        for entry in self.archive.entries().iter().filter(|e| !e.is_dir() && e.name != MANIFEST_ENTRY) {
            if self.hashed.contains(&entry.name) {
                // Already matched against the manifest's value.
                if let Some(sum) = checksums.get(&entry.name) {
                    actual.insert(entry.name.clone(), sum.clone());
                    continue;
                }
            }
            let sum = match entry.method {
                Method::Stored => match self.data {
                    Data::Resident(_) => {
                        let bytes = self.archive.stored(self.data, &entry.name)?;
                        self.check(&entry.name, &bytes, checksums.get(&entry.name))?
                    }
                    Data::Source(_) => {
                        let mut hasher = Sha256::new();
                        let mut pos = 0u64;
                        while pos < entry.compressed_size {
                            let len = ((entry.compressed_size - pos) as usize).min(VERIFY_CHUNK_BYTES);
                            let chunk = self.data.range(entry.data_offset + pos, len, "entry payload")?;
                            hasher.update(&chunk);
                            pos += len as u64;
                        }
                        self.check_hash(&entry.name, sha256_tag_of_digest(hasher.finalize()), entry.compressed_size, checksums.get(&entry.name))?
                    }
                },
                Method::Deflated => {
                    let mut hasher = Sha256::new();
                    let mut total = 0u64;
                    self.archive.stream_entry(self.data, &entry.name, u64::MAX, |chunk| -> Result<(), PackageError> {
                        hasher.update(chunk);
                        total += chunk.len() as u64;
                        Ok(())
                    })?;
                    self.check_hash(&entry.name, sha256_tag_of_digest(hasher.finalize()), total, checksums.get(&entry.name))?
                }
            };
            actual.insert(entry.name.clone(), sum);
        }
        Ok(actual)
    }
}

impl LoadedPackage {
    /// SHA-256 of the whole archive file, as 64 lowercase hex digits: what
    /// `sha256sum` prints for it. Reads every byte on each call, in pieces,
    /// so an archive behind an [`ArchiveSource`] is never copied in whole.
    pub fn archive_sha256(&self) -> Result<String, PackageError> {
        let data = self.backing.data();
        let (size, mut at, mut hasher) = (data.size(), 0, Sha256::new());
        while at < size {
            let len = (size - at).min(VERIFY_CHUNK_BYTES as u64);
            hasher.update(&data.range(at, len as usize, "archive")?);
            at += len;
        }
        Ok(sha256_tag_of_digest(hasher.finalize()).split_off("sha256:".len()))
    }

    /// Maps `path` read-only and opens it.
    ///
    /// The caller must uphold ADR-02's storage contract: package files are
    /// immutable and content-addressed, never truncated or rewritten in place
    /// while open.
    #[cfg(all(feature = "mmap", not(target_arch = "wasm32")))]
    #[allow(unsafe_code)] // The crate's only `unsafe`: see the SAFETY note below.
    pub fn open_mmap(path: impl AsRef<std::path::Path>, options: &OpenOptions) -> Result<Self, PackageError> {
        let file = std::fs::File::open(path)?;
        // SAFETY: the mapping is read-only and private to this handle. Its
        // contents stay valid as long as nothing truncates or rewrites the
        // file, which the immutable `<sha256>.knznav` storage contract
        // guarantees; the map lives exactly as long as the `LoadedPackage`
        // that hands out slices of it.
        let map = unsafe { memmap2::Mmap::map(&file)? };
        Self::load(Backing::Mapped(map), options)
    }

    /// Opens an archive held in shared memory without copying it.
    pub fn from_bytes(bytes: Arc<[u8]>, options: &OpenOptions) -> Result<Self, PackageError> {
        Self::load(Backing::Shared(bytes), options)
    }

    /// Opens an archive the caller hands over, without copying it. For
    /// hosts that already hold the bytes in an owned buffer (a WASM fetch,
    /// a copy made at an FFI boundary).
    pub fn from_vec(bytes: Vec<u8>, options: &OpenOptions) -> Result<Self, PackageError> {
        Self::load(Backing::Owned(bytes), options)
    }

    /// Opens an archive that stays where `source` keeps it: the index and the
    /// entries the loader parses are copied in as they are read, and every
    /// later [`glb`](Self::glb) or [`read_text_entry`](Self::read_text_entry)
    /// copies its entry in again. For hosts whose archive lives outside this
    /// memory (a browser's JavaScript heap). `source` must not change while
    /// the package is open, as a mapped file must not.
    pub fn from_source(source: impl ArchiveSource + 'static, options: &OpenOptions) -> Result<Self, PackageError> {
        Self::load(Backing::Source(Box::new(source)), options)
    }

    /// Opens an archive from a borrowed buffer. The buffer is copied once so
    /// the package can outlive it; prefer [`from_bytes`](Self::from_bytes) or
    /// [`open_mmap`](Self::open_mmap) for large archives.
    pub fn from_slice(bytes: &[u8], options: &OpenOptions) -> Result<Self, PackageError> {
        Self::load(Backing::Shared(Arc::from(bytes)), options)
    }

    fn load(backing: Backing, options: &OpenOptions) -> Result<Self, PackageError> {
        let data = backing.data();
        let archive = ArchiveIndex::parse(data, options.limits)?;
        let mut verifier =
            Verifier { mode: options.verify, data, archive: &archive, max_json_bytes: options.max_json_bytes, hashed: Vec::new(), bytes_hashed: 0 };
        let mut warnings = Vec::new();

        let manifest = Manifest::parse(&archive.read(data, MANIFEST_ENTRY, options.max_json_bytes)?)?;
        let checksums = &manifest.checksums;
        if options.verify != Verify::None {
            require_checksum_coverage(&manifest, &archive)?;
        }

        let mut alignment = AlignmentReport::default();
        for entry in archive.entries().iter().filter(|e| e.method == Method::Stored && !e.is_dir()) {
            alignment.stored_entries += 1;
            if entry.is_store_aligned() {
                alignment.aligned_entries += 1;
            } else if manifest.schema_version.is_v1_1_plus() && options.alignment == AlignmentPolicy::RequireForV1_1 {
                return Err(PackageError::Misaligned { name: entry.name.clone(), payload_offset: entry.data_offset });
            } else {
                alignment.misaligned.push(entry.name.clone());
            }
        }
        if !alignment.fully_aligned() {
            warnings.push(format!("{} STORE entr(ies) are not 64-byte aligned", alignment.misaligned.len()));
        }

        let mut levels = Levels::from_floors(&manifest.floors)?;
        let projector = EnuProjector::new(manifest.anchor, manifest.frame);
        let graph = {
            let bytes = verifier.read_json(&manifest.entries.network_graph, checksums)?;
            Graph::build(&manifest.entries.network_graph, &bytes, &projector, &mut levels, options.time_model, &mut warnings)?
        };
        // A level the graph reaches but `manifest.floors` leaves out has no
        // storey to draw; its IMDF level still names it for routes and guidance.
        if levels.all().iter().any(|level| !level.in_manifest) {
            let dir = manifest.entries.imdf_manifest.as_deref().and_then(|m| m.rsplit_once('/')).map_or("imdf", |(dir, _)| dir);
            let path = format!("{dir}/level.geojson");
            if archive.get(&path).is_some() {
                // Index verification only hashes members the loader parses.
                // A direct archive read would accept a tampered level file
                // when a package is reopened, and still use it to name floors.
                // A checksum miss is integrity, so it fails the open. A file
                // that will not parse only costs the names.
                let named = match verifier.read_json(&path, checksums) {
                    Err(error @ PackageError::ChecksumMismatch { .. }) => return Err(error),
                    other => other.map_err(|e| e.to_string()).and_then(|bytes| levels.name_undeclared(&bytes).map_err(|e| e.to_string())),
                };
                if let Err(error) = named {
                    warnings.push(format!("{path}: graph-only levels keep their ids ({error})"));
                }
            }
        }
        let mut pois = {
            let bytes = verifier.read_json(&manifest.entries.poi_index, checksums)?;
            PoiTable::build(&manifest.entries.poi_index, &bytes, &graph, &levels, &projector, &mut warnings)?
        };
        // Locker bays are POI detail, not routing: an absent or unreadable
        // placement file costs the counts, never the package. Its checksum is
        // the scene's to enforce, as before, or `Verify::Full`'s below.
        if let Some(path) = manifest.entries.prop_instances.as_deref().filter(|p| archive.get(p).is_some()) {
            let counted = archive.read(data, path, options.max_json_bytes).map_err(|e| e.to_string()).and_then(|bytes| LockerBays::by_unit(&bytes));
            match counted {
                Ok(by_unit) => pois.attach_locker_bays(&by_unit),
                Err(error) => warnings.push(format!("{path}: no locker bay counts ({error})")),
            }
        }

        // Building name labels are background context: a file that will not
        // parse costs the labels, never the package. A checksum miss is
        // integrity, so it fails the open, as for the level names above.
        let mut building_labels = Vec::new();
        if let Some(path) = manifest.entries.context_labels.as_deref() {
            let parsed = match verifier.read_json(path, checksums) {
                Err(error @ PackageError::ChecksumMismatch { .. }) => return Err(error),
                other => other.map_err(|e| e.to_string()).and_then(|bytes| {
                    context_labels::parse(
                        &bytes,
                        &projector,
                        |logo| archive.get(logo).is_some() && (checksums.is_empty() || checksums.contains_key(logo)),
                        &mut warnings,
                    )
                }),
            };
            match parsed {
                Ok(labels) => building_labels = labels,
                Err(error) => warnings.push(format!("{path}: no building labels ({error})")),
            }
        }

        // Mesh references must resolve to zero-copy GLBs; a missing mesh
        // degrades rendering but not routing, so it is a warning.
        let mut meshes: Vec<&str> = levels.groups().iter().map(|g| g.glb_path.as_str()).filter(|p| !p.is_empty()).collect();
        meshes.extend(manifest.entries.circulation_glb.as_deref());
        meshes.extend(manifest.entries.circulation_fallback_glb.as_deref());
        meshes.extend(manifest.entries.context_glb.as_deref());
        meshes.extend(manifest.entries.context_ground_glb.as_deref());
        for path in meshes {
            match archive.get(path) {
                None => warnings.push(format!("mesh missing from archive: {path}")),
                Some(entry) if entry.method != Method::Stored => warnings.push(format!("mesh is compressed, no zero-copy access: {path}")),
                Some(_) => {
                    glb_header(&archive, data, path)?;
                }
            }
        }

        let mut content_hash = match &manifest.content_hash {
            None => ContentHashCheck::Absent,
            Some(_) => ContentHashCheck::NotChecked,
        };
        let mut unlisted_entries: Vec<String> = Vec::new();
        if options.verify != Verify::None {
            let table = if options.verify == Verify::Full {
                let actual = verifier.hash_remaining(checksums)?;
                unlisted_entries = unlisted(&actual, checksums)?;
                // The manifest's table is what the exporter hashed; every
                // row of it was just checked against the archive.
                Some(if checksums.is_empty() { actual } else { checksums.clone() })
            } else {
                (!checksums.is_empty()).then(|| checksums.clone())
            };
            if let (Some(expected), Some(table)) = (&manifest.content_hash, table) {
                let actual = content_hash_of(&table);
                if *expected != actual {
                    return Err(PackageError::ContentHashMismatch { expected: expected.clone(), actual });
                }
                content_hash = ContentHashCheck::Verified;
            }
        }
        let verification = VerificationReport {
            mode: options.verify,
            content_hash,
            entries_hashed: verifier.hashed.len(),
            bytes_hashed: verifier.bytes_hashed,
            unlisted_entries,
        };

        let search = SearchIndex::build(&pois);
        let spatial = SpatialIndex::build(&graph, &levels);
        let portal_nodes = manifest
            .portals
            .iter()
            .map(|portal| {
                let level = levels.index_of(&portal.level_id)?;
                let [x, y, _] = projector.to_enu(portal.lon, portal.lat, portal.z_m);
                spatial.nearest(&graph, &levels, (x as f32, y as f32), level, LevelScope::Floor, PORTAL_SNAP_RADIUS_M).map(|snap| snap.node)
            })
            .collect::<Vec<_>>();
        let unbound = portal_nodes.iter().filter(|n| n.is_none()).count();
        if unbound > 0 {
            warnings.push(format!("{unbound} portal(s) could not be bound to a graph node"));
        }

        Ok(Self {
            archive,
            manifest,
            levels,
            graph,
            pois,
            search,
            spatial,
            projector,
            portal_nodes,
            building_labels,
            alignment,
            verification,
            warnings,
            generation: NEXT_GENERATION.fetch_add(1, Ordering::Relaxed),
            max_json_bytes: options.max_json_bytes,
            backing,
        })
    }

    /// Process-unique, monotonically increasing load counter: the first half
    /// of every result [`Fence`](crate::routing::Fence).
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The archive's length in bytes.
    pub fn size(&self) -> u64 {
        self.backing.data().size()
    }

    /// The whole archive, as mapped or shared; `None` for an
    /// [`ArchiveSource`], which this package holds no copy of.
    pub fn bytes(&self) -> Option<&[u8]> {
        match self.backing.data() {
            Data::Resident(bytes) => Some(bytes),
            Data::Source(_) => None,
        }
    }

    /// True when the archive is a file mapping rather than heap memory.
    pub fn is_memory_mapped(&self) -> bool {
        match self.backing {
            Backing::Shared(_) | Backing::Owned(_) | Backing::Source(_) => false,
            #[cfg(all(feature = "mmap", not(target_arch = "wasm32")))]
            Backing::Mapped(_) => true,
        }
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn levels(&self) -> &Levels {
        &self.levels
    }

    /// Height of `level` in the package frame (`Level.z_m - manifest.anchor.elev_m`),
    /// matching graph nodes, position estimates and barometer altitude.
    #[inline]
    pub fn level_package_z_m(&self, level: LevelIdx) -> f32 {
        (self.levels.get(level).z_m - self.manifest.anchor.elev_m) as f32
    }

    pub fn graph(&self) -> &Graph {
        &self.graph
    }

    pub fn pois(&self) -> &PoiTable {
        &self.pois
    }

    pub fn search_index(&self) -> &SearchIndex {
        &self.search
    }

    pub fn archive(&self) -> &ArchiveIndex {
        &self.archive
    }

    pub fn projector(&self) -> &EnuProjector {
        &self.projector
    }

    pub fn alignment(&self) -> &AlignmentReport {
        &self.alignment
    }

    pub fn verification(&self) -> &VerificationReport {
        &self.verification
    }

    /// Recoverable oddities found while loading.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Graph node each `manifest.portals[]` entry is bound to, in manifest order.
    pub fn portal_nodes(&self) -> &[Option<NodeIdx>] {
        &self.portal_nodes
    }

    /// A STORE-compressed GLB. In memory, a view into the archive's backing
    /// that lives as long as this package; out of an [`ArchiveSource`], a
    /// copy of the entry.
    pub fn glb(&self, path: &str) -> Result<GlbSlice<'_>, PackageError> {
        glb_slice(&self.archive, self.backing.data(), path)
    }

    /// Where the GLB at `path` sits, as [`glb`](Self::glb) checks it, but
    /// reading its 12-byte header only: nothing of the entry is copied.
    pub fn glb_range(&self, path: &str) -> Result<GlbRange, PackageError> {
        let declared_len = glb_header(&self.archive, self.backing.data(), path)?;
        let entry = self.archive.stored_entry(path)?;
        Ok(GlbRange { file_offset: entry.data_offset, len: entry.compressed_size, aligned: entry.data_offset % zip::STORE_ALIGNMENT == 0, declared_len })
    }

    /// The floor mesh for `level`; levels sharing a storey return the same slice.
    pub fn floor_glb(&self, level: LevelIdx) -> Result<GlbSlice<'_>, PackageError> {
        self.glb(self.floor_glb_path(level)?)
    }

    /// As [`glb_range`](Self::glb_range), for the floor mesh of `level`.
    pub fn floor_glb_range(&self, level: LevelIdx) -> Result<GlbRange, PackageError> {
        self.glb_range(self.floor_glb_path(level)?)
    }

    fn floor_glb_path(&self, level: LevelIdx) -> Result<&str, PackageError> {
        let path = &self.levels.group_of(level).glb_path;
        if path.is_empty() {
            return Err(PackageError::MissingEntry(format!("floor mesh for level {}", self.levels.get(level).level_id)));
        }
        Ok(path)
    }

    pub fn circulation_glb(&self) -> Option<Result<GlbSlice<'_>, PackageError>> {
        self.manifest.entries.circulation_glb.as_deref().map(|path| self.glb(path))
    }

    pub fn context_glb(&self) -> Option<Result<GlbSlice<'_>, PackageError>> {
        self.manifest.entries.context_glb.as_deref().map(|path| self.glb(path))
    }

    /// The background streetscape GLB (`entries.context_ground_glb`), if declared.
    pub fn context_ground_glb(&self) -> Option<Result<GlbSlice<'_>, PackageError>> {
        self.manifest.entries.context_ground_glb.as_deref().map(|path| self.glb(path))
    }

    /// Where the 2D background plan is: `entries.context_plan_geojson`, else
    /// [`CONTEXT_PLAN_ENTRY`] when the archive carries it; `None` without one.
    pub fn context_plan_path(&self) -> Option<&str> {
        match self.manifest.entries.context_plan_geojson.as_deref() {
            Some(path) => self.archive.get(path).is_some().then_some(path),
            None => self.archive.get(CONTEXT_PLAN_ENTRY).is_some().then_some(CONTEXT_PLAN_ENTRY),
        }
    }

    /// The building name labels of `entries.context_labels`, highest priority
    /// first; empty without the entry.
    pub fn building_labels(&self) -> &[context_labels::BuildingLabel] {
        &self.building_labels
    }

    /// The bytes of a building label's logo, hashed against the manifest's
    /// checksum whatever [`Verify`] mode the package was opened with: a logo
    /// reaches a shell as is, so a tampered one must not. Only a path a
    /// [`building_labels`](Self::building_labels) entry names is served.
    pub fn label_logo(&self, path: &str) -> Result<std::borrow::Cow<'_, [u8]>, PackageError> {
        if !self.building_labels.iter().any(|label| label.logo.as_deref() == Some(path)) {
            return Err(PackageError::MissingEntry(path.to_owned()));
        }
        let bytes = self.archive.read(self.backing.data(), path, self.max_json_bytes.min(context_labels::MAX_LOGO_BYTES))?;
        if let Some(expected) = self.manifest.checksums.get(path) {
            let actual = sha256_tag(&bytes);
            if *expected != actual {
                return Err(PackageError::ChecksumMismatch { name: path.to_owned(), expected: expected.clone(), actual });
            }
        }
        Ok(bytes)
    }

    /// Where the outdoor context props JSON is: `entries.context_props`, else
    /// [`CONTEXT_PROPS_ENTRY`] when the archive carries it; `None` without one.
    pub fn context_props_path(&self) -> Option<&str> {
        match self.manifest.entries.context_props.as_deref() {
            Some(path) => self.archive.get(path).is_some().then_some(path),
            None => self.archive.get(CONTEXT_PROPS_ENTRY).is_some().then_some(CONTEXT_PROPS_ENTRY),
        }
    }

    /// Bytes of any STORE entry (`.pmtiles`, `.png`, …): zero-copy in
    /// memory, copied out of an [`ArchiveSource`].
    pub fn stored(&self, path: &str) -> Result<std::borrow::Cow<'_, [u8]>, PackageError> {
        self.archive.stored(self.backing.data(), path)
    }

    /// Bytes of a JSON / GeoJSON / SVG entry, inflated under the size cap.
    pub fn read_text_entry(&self, path: &str) -> Result<std::borrow::Cow<'_, [u8]>, PackageError> {
        self.archive.read(self.backing.data(), path, self.max_json_bytes)
    }

    /// Streams a JSON / GeoJSON / SVG entry in bounded chunks (64 KiB DEFLATE
    /// ring buffer), enforcing the text size cap and CRC-32 without inflating
    /// the whole entry into a contiguous buffer.
    pub fn stream_text_entry<E: From<PackageError>>(&self, path: &str, on_chunk: impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        self.archive.stream_entry(self.backing.data(), path, self.max_json_bytes, on_chunk)
    }

    /// Hashes every member against the manifest: `content_hash` and all
    /// per-entry checksums. What [`Verify::Full`] does at open time.
    pub fn verify_full(&self) -> Result<VerificationReport, PackageError> {
        let data = self.backing.data();
        let checksums = &self.manifest.checksums;
        let mut verifier =
            Verifier { mode: Verify::Full, data, archive: &self.archive, max_json_bytes: self.max_json_bytes, hashed: Vec::new(), bytes_hashed: 0 };
        require_checksum_coverage(&self.manifest, &self.archive)?;
        let actual = verifier.hash_remaining(checksums)?;
        let unlisted_entries = unlisted(&actual, checksums)?;
        let content_hash = match &self.manifest.content_hash {
            None => ContentHashCheck::Absent,
            Some(expected) => {
                let computed = content_hash_of(if checksums.is_empty() { &actual } else { checksums });
                if *expected != computed {
                    return Err(PackageError::ContentHashMismatch { expected: expected.clone(), actual: computed });
                }
                ContentHashCheck::Verified
            }
        };
        Ok(VerificationReport {
            mode: Verify::Full,
            content_hash,
            entries_hashed: verifier.hashed.len(),
            bytes_hashed: verifier.bytes_hashed,
            unlisted_entries,
        })
    }

    /// Nearest graph node to a point in the package frame.
    pub fn snap_xy(&self, x: f32, y: f32, level: LevelIdx, scope: LevelScope, max_distance_m: f32) -> Option<crate::routing::spatial::Snap> {
        self.spatial.nearest(&self.graph, &self.levels, (x, y), level, scope, max_distance_m)
    }

    /// Nearest graph node to a WGS84 position.
    pub fn snap_lon_lat(&self, lon: f64, lat: f64, level: LevelIdx, scope: LevelScope, max_distance_m: f32) -> Option<crate::routing::spatial::Snap> {
        let [x, y, _] = self.projector.to_enu(lon, lat, self.levels.get(level).z_m);
        self.snap_xy(x as f32, y as f32, level, scope, max_distance_m)
    }
}

/// A checksummed package vouches for every member the manifest references:
/// a referenced member without a checksum row fails verification instead of
/// being read unverified. A package with no checksum table makes no claim.
fn require_checksum_coverage(manifest: &Manifest, archive: &ArchiveIndex) -> Result<(), PackageError> {
    if manifest.checksums.is_empty() {
        return Ok(());
    }
    match manifest.referenced_paths().into_iter().find(|path| archive.get(path).is_some() && !manifest.checksums.contains_key(*path)) {
        Some(name) => Err(PackageError::UnchecksummedEntry { name: name.to_owned() }),
        None => Ok(()),
    }
}

/// Members hashed by a full pass that the checksum table does not list. In
/// a checksummed package any such member fails verification; without a
/// table they are only reported.
fn unlisted(actual: &BTreeMap<String, String>, checksums: &BTreeMap<String, String>) -> Result<Vec<String>, PackageError> {
    let names: Vec<String> = actual.keys().filter(|path| !checksums.contains_key(*path)).cloned().collect();
    if !names.is_empty() && !checksums.is_empty() {
        return Err(PackageError::UnlistedEntries { names });
    }
    Ok(names)
}

/// Checks the 12-byte header of the GLB at `path`, reading nothing more;
/// returns its declared length.
fn glb_header(archive: &ArchiveIndex, data: Data<'_>, path: &str) -> Result<u32, PackageError> {
    let entry = archive.stored_entry(path)?;
    let invalid = |reason| PackageError::InvalidGlb { name: path.to_owned(), reason };
    if entry.compressed_size < 12 {
        return Err(invalid("shorter than the 12-byte GLB header"));
    }
    let header = data.range(entry.data_offset, 12, "GLB header")?;
    if &header[0..4] != b"glTF" {
        return Err(invalid("missing glTF magic"));
    }
    if u32::from_le_bytes([header[4], header[5], header[6], header[7]]) != 2 {
        return Err(invalid("not a glTF 2.0 binary"));
    }
    let declared_len = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    if u64::from(declared_len) > entry.compressed_size || declared_len < 12 {
        return Err(invalid("declared length disagrees with the entry size"));
    }
    Ok(declared_len)
}

fn glb_slice<'a>(archive: &ArchiveIndex, data: Data<'a>, path: &str) -> Result<GlbSlice<'a>, PackageError> {
    let declared_len = glb_header(archive, data, path)?;
    let bytes = archive.stored(data, path)?;
    let file_offset = archive.get(path).map_or(0, |e| e.data_offset);
    Ok(GlbSlice { bytes, file_offset, aligned: file_offset % zip::STORE_ALIGNMENT == 0, declared_len })
}
