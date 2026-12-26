//! Level table, shared-GLB floor groups and level aliasing.
//!
//! Multi-building hubs export one IMDF level per building per storey, and
//! several of those levels point at the same `glb_path`. A [`FloorGroup`] is
//! one renderable storey: every level sharing a GLB aliases to the group's
//! canonical level, so the renderer loads each GLB once and "this floor"
//! queries (snapping, search filters) see all member levels.

use std::collections::HashMap;

use serde::Serialize;

use super::l10n::CompactL10n;
use super::manifest::{ElevationSource, Floor, MANIFEST_ENTRY};
use crate::error::PackageError;

pub type LevelIdx = u16;
pub type GroupIdx = u16;

/// Most levels, and so most floor groups, one package may hold: indices are `u16`.
pub const MAX_LEVELS: usize = u16::MAX as usize;

/// The index the next of `len` levels or groups gets, or an error once the
/// `u16` index space is used up.
fn next_index(len: usize) -> Result<u16, PackageError> {
    if len >= MAX_LEVELS {
        return Err(PackageError::TooManyLevels { limit: MAX_LEVELS });
    }
    Ok(len as u16)
}

#[derive(Debug, Clone, Serialize)]
pub struct Level {
    pub level_id: String,
    pub short_name: String,
    pub name: CompactL10n,
    /// Schema 1.4: the manifest building this level belongs to.
    pub building_id: Option<String>,
    pub ordinal: i32,
    /// Datum-relative elevation in metres, as authored (height above the
    /// vertical datum, not the package frame). Use
    /// [`LoadedPackage::level_package_z_m`](super::LoadedPackage::level_package_z_m)
    /// when comparing against graph nodes, position estimates or barometer altitude.
    pub z_m: f64,
    #[serde(skip_serializing_if = "ElevationSource::is_unknown")]
    pub elevation_source: ElevationSource,
    pub group: GroupIdx,
    /// False for levels referenced by the graph but absent from `manifest.floors`.
    pub in_manifest: bool,
}

impl Level {
    /// True when the manifest declares this level's elevation as `"estimated"`.
    #[inline]
    pub fn elevation_is_estimated(&self) -> bool {
        self.elevation_source == ElevationSource::Estimated
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct FloorGroup {
    /// Empty for graph-only levels, which have no mesh.
    pub glb_path: String,
    pub canonical_level: LevelIdx,
    pub members: Vec<LevelIdx>,
    pub short_name: String,
    /// Datum-relative elevation in metres, as authored (same scale as [`Level::z_m`]).
    pub z_m: f64,
}

#[derive(Debug, Clone, Default)]
pub struct Levels {
    levels: Vec<Level>,
    groups: Vec<FloorGroup>,
    by_id: HashMap<String, LevelIdx>,
    /// `(namespace, code)` → level, from `floors[].external_codes`.
    by_external_code: HashMap<(String, String), LevelIdx>,
}

impl Levels {
    /// `floors` must already be in display order (bottom-up). Each
    /// `level_id` may appear once.
    pub(crate) fn from_floors(floors: &[Floor]) -> Result<Self, PackageError> {
        let mut this = Self::default();
        let mut group_by_glb: HashMap<&str, GroupIdx> = HashMap::new();
        for floor in floors {
            let level = next_index(this.levels.len())?;
            let group = match group_by_glb.get(floor.glb_path.as_str()) {
                Some(&group) => group,
                None => {
                    let group = next_index(this.groups.len())?;
                    this.groups.push(FloorGroup {
                        glb_path: floor.glb_path.clone(),
                        canonical_level: level,
                        members: Vec::new(),
                        short_name: floor.short_name.clone(),
                        z_m: floor.z_m,
                    });
                    group_by_glb.insert(floor.glb_path.as_str(), group);
                    group
                }
            };
            this.groups[group as usize].members.push(level);
            if this.by_id.insert(floor.level_id.clone(), level).is_some() {
                return Err(PackageError::schema(MANIFEST_ENTRY, format!("floors: duplicate level {}", floor.level_id)));
            }
            for (namespace, codes) in &floor.external_codes {
                for code in codes {
                    this.by_external_code.entry((namespace.clone(), code.clone())).or_insert(level);
                }
            }
            this.levels.push(Level {
                level_id: floor.level_id.clone(),
                short_name: floor.short_name.clone(),
                name: floor.name.clone(),
                building_id: floor.building_id.clone(),
                ordinal: floor.ordinal,
                z_m: floor.z_m,
                elevation_source: floor.elevation_source,
                group,
                in_manifest: true,
            });
        }
        Ok(this)
    }

    /// Index of `level_id`, registering a mesh-less level when the graph
    /// references one the manifest does not declare.
    pub(crate) fn intern(&mut self, level_id: &str, z_m: f64) -> Result<LevelIdx, PackageError> {
        if let Some(&level) = self.by_id.get(level_id) {
            return Ok(level);
        }
        let level = next_index(self.levels.len())?;
        let group = next_index(self.groups.len())?;
        let short_name: String = level_id.chars().take(8).collect();
        self.groups.push(FloorGroup { glb_path: String::new(), canonical_level: level, members: vec![level], short_name: short_name.clone(), z_m });
        self.levels.push(Level {
            level_id: level_id.to_owned(),
            name: CompactL10n::same(&short_name),
            building_id: None,
            short_name,
            ordinal: 0,
            z_m,
            elevation_source: ElevationSource::Unknown,
            group,
            in_manifest: false,
        });
        self.by_id.insert(level_id.to_owned(), level);
        Ok(level)
    }

    /// Names each level the graph added (absent from `manifest.floors`)
    /// after its IMDF `level` feature: `short_name`, else `name`. A level the
    /// IMDF does not name keeps its id prefix.
    pub(crate) fn name_undeclared(&mut self, level_geojson: &[u8]) -> Result<(), serde_json::Error> {
        // Read as a `Value`, which the POI index already links, rather than
        // through typed structs that cost the native and web builds their code.
        let file: serde_json::Value = serde_json::from_slice(level_geojson)?;
        for feature in file.get("features").and_then(|f| f.as_array()).into_iter().flatten() {
            let Some(&index) = feature.get("id").and_then(|id| id.as_str()).and_then(|id| self.by_id.get(id)) else { continue };
            let level = &mut self.levels[index as usize];
            if level.in_manifest {
                continue;
            }
            // A bare string, or a `{ja, en, zh-Hant, zh-Hans, ko}` map.
            let named = |key: &str| {
                let value = feature.get("properties")?.get(key)?;
                let text = |lang: &str| value.get(lang).and_then(|t| t.as_str()).unwrap_or_default();
                let label = match value.as_str() {
                    Some(text) => CompactL10n::same(text),
                    None => {
                        let ja = Some(text("ja")).filter(|t| !t.is_empty()).unwrap_or(text("en"));
                        CompactL10n::with_all(ja, text("en"), text("zh-Hant"), text("zh-Hans"), text("ko"), "")
                    }
                };
                Some(label).filter(|label| !label.ja().is_empty())
            };
            let (short_name, name) = (named("short_name"), named("name"));
            let Some(short) = short_name.as_ref().or(name.as_ref()) else { continue };
            level.short_name = short.en().to_owned();
            level.name = name.or(short_name).unwrap_or_default();
            self.groups[level.group as usize].short_name = level.short_name.clone();
        }
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.levels.len()
    }

    pub fn is_empty(&self) -> bool {
        self.levels.is_empty()
    }

    pub fn all(&self) -> &[Level] {
        &self.levels
    }

    pub fn get(&self, level: LevelIdx) -> &Level {
        &self.levels[level as usize]
    }

    pub fn index_of(&self, level_id: &str) -> Option<LevelIdx> {
        self.by_id.get(level_id).copied()
    }

    /// One entry per distinct floor GLB (plus mesh-less graph-only levels).
    pub fn groups(&self) -> &[FloorGroup] {
        &self.groups
    }

    pub fn group_of(&self, level: LevelIdx) -> &FloorGroup {
        &self.groups[self.levels[level as usize].group as usize]
    }

    /// Every building the members of `group` declare, sorted and without
    /// repeats: the storey's whole building membership, whichever member is canonical.
    pub fn buildings_of(&self, group: &FloorGroup) -> Vec<String> {
        let mut buildings: Vec<String> = group.members.iter().filter_map(|&m| self.levels[m as usize].building_id.clone()).collect();
        buildings.sort_unstable();
        buildings.dedup();
        buildings
    }

    /// The level whose GLB and display name stand for `level`'s storey.
    pub fn canonical(&self, level: LevelIdx) -> LevelIdx {
        self.group_of(level).canonical_level
    }

    /// True when both levels render from the same floor GLB.
    pub fn same_floor(&self, a: LevelIdx, b: LevelIdx) -> bool {
        self.levels[a as usize].group == self.levels[b as usize].group
    }

    /// Resolves an operator wire/display floor code (`external_codes`).
    pub fn by_external_code(&self, namespace: &str, code: &str) -> Option<LevelIdx> {
        self.by_external_code.get(&(namespace.to_owned(), code.to_owned())).copied()
    }

    /// Number of floor GLBs a renderer must load after deduplication.
    pub fn distinct_floor_glbs(&self) -> usize {
        self.groups.iter().filter(|g| !g.glb_path.is_empty()).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floor(i: usize) -> Floor {
        Floor {
            level_id: format!("l{i}"),
            ordinal: i as i32,
            short_name: format!("{i}F"),
            name: CompactL10n::same(&format!("{i}F")),
            building_id: None,
            z_m: i as f64,
            elevation_source: ElevationSource::Unknown,
            display_order: None,
            external_codes: Default::default(),
            glb_path: format!("3d/{i}.glb"),
            bbox_wgs84: None,
        }
    }

    #[test]
    fn level_and_group_counts_are_bounded_by_the_u16_index() {
        let floors: Vec<Floor> = (0..MAX_LEVELS + 1).map(floor).collect();
        assert!(matches!(Levels::from_floors(&floors), Err(PackageError::TooManyLevels { limit: MAX_LEVELS })), "65,536 levels are refused, not truncated");

        let mut levels = Levels::from_floors(&floors[..MAX_LEVELS]).expect("65,535 levels fit");
        assert_eq!((levels.len(), levels.groups().len()), (MAX_LEVELS, MAX_LEVELS));
        assert_eq!(levels.index_of("l65534"), Some(u16::MAX - 1));
        assert_eq!(levels.intern("l7", 0.0).unwrap(), 7, "a known level still resolves");
        assert!(matches!(levels.intern("graph-only", 0.0), Err(PackageError::TooManyLevels { .. })), "a graph-only level past the limit is refused");

        // Shared meshes: many levels, few groups.
        let shared: Vec<Floor> = (0..MAX_LEVELS + 1).map(|i| Floor { glb_path: "3d/shared.glb".into(), ..floor(i) }).collect();
        assert!(matches!(Levels::from_floors(&shared), Err(PackageError::TooManyLevels { .. })));
    }

    #[test]
    fn a_level_id_declared_twice_is_refused() {
        let floors = [floor(0), floor(1), Floor { glb_path: "3d/other.glb".into(), ..floor(0) }];
        match Levels::from_floors(&floors) {
            Err(err @ PackageError::Schema { .. }) => assert!(err.to_string().contains("duplicate level l0"), "{err}"),
            other => panic!("expected a schema error, got {:?}", other.map(|l| l.len())),
        }
    }
}
