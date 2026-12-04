//! Level table, shared-GLB floor groups and level aliasing.
//!
//! Multi-building hubs export one IMDF level per building per storey, and
//! several of those levels point at the same `glb_path`. A [`FloorGroup`] is
//! one renderable storey: every level sharing a GLB aliases to the group's
//! canonical level, so the renderer loads each GLB once and "this floor"
//! queries (snapping, search filters) see all member levels.

use std::collections::HashMap;

use serde::Serialize;

use super::manifest::{Floor, L10n};

pub type LevelIdx = u16;
pub type GroupIdx = u16;

#[derive(Debug, Clone, Serialize)]
pub struct Level {
    pub level_id: String,
    pub short_name: String,
    pub name: L10n,
    pub ordinal: i32,
    /// Datum-relative elevation, as authored.
    pub z_m: f64,
    pub group: GroupIdx,
    /// False for levels referenced by the graph but absent from `manifest.floors`.
    pub in_manifest: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct FloorGroup {
    /// Empty for graph-only levels, which have no mesh.
    pub glb_path: String,
    pub canonical_level: LevelIdx,
    pub members: Vec<LevelIdx>,
    pub short_name: String,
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
    /// `floors` must already be in display order (bottom-up).
    pub(crate) fn from_floors(floors: &[Floor]) -> Self {
        let mut this = Self::default();
        let mut group_by_glb: HashMap<&str, GroupIdx> = HashMap::new();
        for floor in floors {
            let level = this.levels.len() as LevelIdx;
            let group = *group_by_glb.entry(floor.glb_path.as_str()).or_insert_with(|| {
                this.groups.push(FloorGroup {
                    glb_path: floor.glb_path.clone(),
                    canonical_level: level,
                    members: Vec::new(),
                    short_name: floor.short_name.clone(),
                    z_m: floor.z_m,
                });
                (this.groups.len() - 1) as GroupIdx
            });
            this.groups[group as usize].members.push(level);
            this.by_id.insert(floor.level_id.clone(), level);
            for (namespace, codes) in &floor.external_codes {
                for code in codes {
                    this.by_external_code.entry((namespace.clone(), code.clone())).or_insert(level);
                }
            }
            this.levels.push(Level {
                level_id: floor.level_id.clone(),
                short_name: floor.short_name.clone(),
                name: floor.name.clone(),
                ordinal: floor.ordinal,
                z_m: floor.z_m,
                group,
                in_manifest: true,
            });
        }
        this
    }

    /// Index of `level_id`, registering a mesh-less level when the graph
    /// references one the manifest does not declare.
    pub(crate) fn intern(&mut self, level_id: &str, z_m: f64) -> LevelIdx {
        if let Some(&level) = self.by_id.get(level_id) {
            return level;
        }
        let level = self.levels.len() as LevelIdx;
        let group = self.groups.len() as GroupIdx;
        let short_name: String = level_id.chars().take(8).collect();
        self.groups.push(FloorGroup { glb_path: String::new(), canonical_level: level, members: vec![level], short_name: short_name.clone(), z_m });
        self.levels.push(Level { level_id: level_id.to_owned(), name: L10n::same(short_name.clone()), short_name, ordinal: 0, z_m, group, in_manifest: false });
        self.by_id.insert(level_id.to_owned(), level);
        level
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
