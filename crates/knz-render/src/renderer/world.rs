//! World buffers are independent of the progressive station page allocator.
//! A change of render origin only rewrites the per-draw transform.
use super::*;
use knz_scene::world::{WorldDraw, WorldPass};
use std::sync::Arc;

// Unlike station uploads, world pages never move into the shared allocator.
// Explicitly release them on eviction or teardown rather than waiting for JS GC.
struct WorldUpload {
    chunk: Arc<MeshChunk>,
    batch: MeshBatchUpload,
}

impl Drop for WorldUpload {
    fn drop(&mut self) {
        for page in self.batch.vertex_pages.iter().chain(&self.batch.index_pages) {
            page.destroy();
        }
    }
}

#[derive(Default)]
pub(super) struct WorldBuffers {
    flat: Option<(Arc<FloorPlan>, PlanBuffers)>,
    meshes: Vec<WorldUpload>,
}

impl WorldBuffers {
    pub(super) fn sync(&mut self, gpu: &Gpu, world: &WorldDraw) {
        if !self.flat.as_ref().zip(world.flat.as_ref()).is_some_and(|((a, _), b)| Arc::ptr_eq(a, b)) {
            self.flat = world.flat.as_ref().and_then(|p| PlanBuffers::upload(gpu, p).map(|b| (p.clone(), b)));
        }
        // Drop evictions before allocating their replacements.
        self.meshes.retain(|entry| world.meshes.iter().any(|m| Arc::ptr_eq(&entry.chunk, &m.chunk)));
        for (i, m) in world.meshes.iter().enumerate() {
            if let Some(j) = self.meshes.iter().position(|entry| Arc::ptr_eq(&entry.chunk, &m.chunk)) {
                self.meshes.swap(i, j);
            } else {
                let batch = MeshBatchUpload::from_chunks(gpu, std::slice::from_ref(&m.chunk));
                self.meshes.insert(i, WorldUpload { chunk: m.chunk.clone(), batch });
            }
        }
    }

    pub(super) fn plan(&self) -> Option<&PlanBuffers> {
        self.flat.as_ref().map(|(_, p)| p)
    }

    pub(super) fn uniforms(world: &WorldDraw, mut write: impl FnMut(&Mat4, &Mat4, [f32; 4])) {
        for m in &world.meshes {
            let mut normal = m.model.normal_matrix();
            // Normals are vectors (w=0), leaving column 3 free for the one
            // context exclusion rectangle. Only tile draws consult it.
            let tag = match m.pass {
                WorldPass::Building => {
                    normal.0[12..16].copy_from_slice(&world.context);
                    -2.
                }
                WorldPass::Shell => -3.,
                WorldPass::Fade => -24.,
                _ => -8.,
            };
            write(&m.model, &normal, [m.alpha, 0., tag, NO_SLAB]);
        }
    }
}

impl Renderer {
    pub(super) fn draw_world(&self, pass: &mut wgpu::RenderPass<'_>, world: &WorldDraw, base: usize, stage: WorldPass) -> (u32, u64) {
        let mut draws = 0;
        let mut triangles = 0;
        for (i, m) in world.meshes.iter().enumerate() {
            if m.pass != stage && !(stage == WorldPass::Building && m.pass == WorldPass::Shell) {
                continue;
            }
            let upload = &self.world.meshes[i].batch;
            let slot = upload.slots[0];
            pass.set_bind_group(1, &self.draws_bind, &[((base + i) as u64 * DRAW_SLOT) as u32]);
            pass.set_vertex_buffer(0, upload.vertex_pages[0].slice(..));
            pass.set_index_buffer(upload.index_pages[0].slice(..), wgpu::IndexFormat::Uint16);
            draw_indexed(pass, 0..slot.index_count, 1);
            draws += 1;
            triangles += u64::from(slot.index_count / 3);
        }
        (draws, triangles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use knz_scene::math::Vec3;
    use knz_scene::mesh::{MaterialClass, TriSoup};
    use knz_scene::world::WorldMesh;

    #[test]
    fn world_mesh_pages_are_destroyed_on_replacement_eviction_and_drop() {
        let gpu = match Gpu::headless(&Default::default()) {
            Ok(gpu) => gpu,
            Err(e) if std::env::var_os("KNZ_REQUIRE_GPU").is_none() => {
                eprintln!("skipped: {e}");
                return;
            }
            Err(e) => panic!("GPU required: {e}"),
        };
        let mut soup = TriSoup::new();
        soup.aabb(Vec3::ZERO, Vec3::splat(1.), [255; 4], [255; 4], MaterialClass::Matte);
        let chunk = soup.into_chunks().remove(0);
        let mesh = |pass| WorldMesh { chunk: Arc::new(chunk.clone()), model: chunk.model, pass, alpha: 1. };
        let mut draw = WorldDraw { meshes: vec![mesh(WorldPass::Building), mesh(WorldPass::Ground)], ..Default::default() };
        let mut buffers = WorldBuffers::default();
        buffers.sync(&gpu, &draw);
        // Keep references alive: a plain Rust drop would leave every page writable.
        let pages = |batch: &MeshBatchUpload| batch.vertex_pages.iter().chain(&batch.index_pages).cloned().collect::<Vec<_>>();
        let check = |buffers: &[wgpu::Buffer], destroyed: bool| {
            assert_eq!(buffers.len(), 2);
            for buffer in buffers {
                let result = gpu.validated(|| gpu.queue.write_buffer(buffer, 0, &[0; 4]));
                if destroyed {
                    assert!(matches!(&result, Err(RenderError::Validation(msg)) if msg.contains("destroyed")), "{result:?}");
                } else {
                    result.unwrap();
                }
            }
        };
        let tile = pages(&buffers.meshes[0].batch);
        let ground = pages(&buffers.meshes[1].batch);
        draw.meshes[1] = mesh(WorldPass::Ground);
        buffers.sync(&gpu, &draw);
        check(&ground, true);
        check(&tile, false);
        let replacement = pages(&buffers.meshes[1].batch);
        draw.meshes.remove(0);
        buffers.sync(&gpu, &draw);
        check(&tile, true);
        check(&replacement, false);
        drop(buffers);
        check(&replacement, true);
    }
}
