use super::*;
use knz_scene::rail::RailDraw;

/// Not a station page: the same allocation follows the train into the corridor.
#[derive(Default)]
pub(super) struct RailBuffers {
    catalog: Option<(MeshBatchUpload, [Mat4; 2])>,
    buffer: Option<wgpu::Buffer>,
    bytes: Vec<u8>,
}

impl Drop for RailBuffers {
    fn drop(&mut self) {
        if let Some(buffer) = &self.buffer {
            buffer.destroy();
        }
        if let Some((batch, _)) = &self.catalog {
            for b in batch.vertex_pages.iter().chain(&batch.index_pages) {
                b.destroy();
            }
        }
    }
}

impl RailBuffers {
    pub(super) fn sync(&mut self, gpu: &Gpu, rail: &RailDraw) {
        if rail.instances.is_empty() {
            return;
        }
        self.catalog.get_or_insert_with(|| {
            let chunks = knz_scene::rail::meshes();
            (MeshBatchUpload::from_chunks(gpu, &chunks), chunks.map(|c| c.model))
        });
        let size = (rail.instances.len() * INSTANCE_STRIDE) as u64;
        if self.buffer.as_ref().is_none_or(|b| b.size() < size) {
            if let Some(old) = self.buffer.take() {
                old.destroy();
            }
            self.buffer = Some(gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("knz live cars"),
                size: size.next_power_of_two(),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        self.bytes.clear();
        for raw in &rail.instances {
            floats(&mut self.bytes, raw);
        }
        gpu.queue.write_buffer(self.buffer.as_ref().unwrap(), 0, &self.bytes);
    }

    pub(super) fn uniforms(&self, rail: &RailDraw, mut write: impl FnMut(&Mat4, &Mat4, [f32; 4])) {
        let Some((_, models)) = &self.catalog else { return };
        let mut color = Mat4::IDENTITY;
        color.0[12..15].copy_from_slice(&rail.tint);
        for run in &rail.runs {
            write(&models[run.mesh], &color, [1., run.recede, if run.highlight { -32. } else { -8. }, NO_SLAB]);
        }
    }

    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, bind: &wgpu::BindGroup, rail: &RailDraw, base: usize) -> (u32, u64, u32) {
        let Some((batch, _)) = &self.catalog else { return (0, 0, 0) };
        let mut triangles = 0;
        for (i, run) in rail.runs.iter().enumerate() {
            let m = batch.slots[run.mesh];
            pass.set_bind_group(1, bind, &[((base + i) as u64 * DRAW_SLOT) as u32]);
            pass.set_vertex_buffer(0, batch.vertex_pages[m.vertex_page].slice(m.vertex_offset..));
            pass.set_index_buffer(batch.index_pages[m.index_page].slice(m.index_offset..), wgpu::IndexFormat::Uint16);
            pass.set_vertex_buffer(1, self.buffer.as_ref().unwrap().slice(u64::from(run.range.start) * INSTANCE_STRIDE as u64..));
            let count = run.range.end - run.range.start;
            draw_indexed(pass, 0..m.index_count, count);
            triangles += u64::from(count) * u64::from(m.index_count / 3);
        }
        (rail.runs.len() as u32, triangles, rail.instances.len() as u32)
    }
}

#[test]
fn train_buffer_reused_for_1000_frames_destroyed_on_growth_and_teardown() {
    let gpu = match Gpu::headless(&Default::default()) {
        Ok(gpu) => gpu,
        Err(_) if std::env::var_os("KNZ_REQUIRE_GPU").is_none() => return,
        Err(e) => panic!("GPU required: {e}"),
    };
    let mut rail = RailDraw { instances: vec![[1.; 8]; 6], ..Default::default() };
    let mut buffers = RailBuffers::default();
    buffers.sync(&gpu, &rail);
    let first = buffers.buffer.clone().unwrap();
    for i in 0..1000 {
        rail.instances[0][0] = i as f32;
        buffers.sync(&gpu, &rail);
        assert_eq!(buffers.buffer.as_ref().unwrap(), &first);
        if i % 50 == 0 {
            gpu.queue.submit([]);
        }
    }
    gpu.queue.submit([]);
    rail.instances.resize(9, [1.; 8]);
    buffers.sync(&gpu, &rail);
    gpu.queue.submit([]);
    let grown = buffers.buffer.clone().unwrap();
    assert_eq!(grown.size(), 2 * first.size());
    let destroyed =
        |b: &wgpu::Buffer| matches!(gpu.validated(||gpu.queue.write_buffer(b,0,&[0;4])),Err(RenderError::Validation(msg)) if msg.contains("destroyed"));
    assert!(destroyed(&first));
    drop(buffers);
    assert!(destroyed(&grown));
}
