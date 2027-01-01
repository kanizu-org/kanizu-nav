//! World buffers are independent of the progressive station page allocator.
//! A change of render origin only rewrites the per-draw transform.
use super::*;
use knz_scene::world::{WorldDraw, WorldPass};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct WorldBuffers {
    flat: Option<(Arc<FloorPlan>, PlanBuffers)>,
    meshes: Vec<(Arc<MeshChunk>, MeshBatchUpload)>,
}

impl WorldBuffers {
    pub(super) fn sync(&mut self, gpu: &Gpu, world: &WorldDraw) {
        if !self.flat.as_ref().zip(world.flat.as_ref()).is_some_and(|((a, _), b)| Arc::ptr_eq(a, b)) {
            self.flat = world.flat.as_ref().and_then(|p| PlanBuffers::upload(gpu, p).map(|b| (p.clone(), b)));
        }
        // Drop evictions before allocating their replacements.
        self.meshes.retain(|(c, _)| world.meshes.iter().any(|m| Arc::ptr_eq(c, &m.chunk)));
        for (i, m) in world.meshes.iter().enumerate() {
            if let Some(j) = self.meshes.iter().position(|(c, _)| Arc::ptr_eq(c, &m.chunk)) {
                self.meshes.swap(i, j);
            } else {
                let upload = MeshBatchUpload::from_chunks(gpu, std::slice::from_ref(&m.chunk));
                self.meshes.insert(i, (m.chunk.clone(), upload));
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
            let upload = &self.world.meshes[i].1;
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
