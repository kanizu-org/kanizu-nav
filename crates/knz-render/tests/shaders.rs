//! GPU-less shader checks: every WGSL module parses, validates, fits the
//! WebGL2 resource model and translates to GLSL ES 3.00.

use naga::back::glsl;
use naga::valid::{Capabilities, ValidationFlags, Validator};
use naga::{AddressSpace, ShaderStage, TypeInner};

fn compile(name: &str, source: &str) -> (naga::Module, naga::valid::ModuleInfo) {
    let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
    // No optional capability is granted: anything beyond baseline WGSL fails here.
    let info = Validator::new(ValidationFlags::all(), Capabilities::empty()).validate(&module).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    (module, info)
}

#[test]
fn every_module_validates_without_optional_capabilities() {
    for (name, source) in knz_render::SHADERS {
        let (module, _) = compile(name, source);
        assert!(!module.entry_points.is_empty(), "{name} has no entry point");
    }
}

#[test]
fn every_entry_point_translates_to_glsl_es_300() {
    let mut translated = 0;
    for (name, source) in knz_render::SHADERS {
        let (module, info) = compile(name, source);
        for entry in &module.entry_points {
            assert!(matches!(entry.stage, ShaderStage::Vertex | ShaderStage::Fragment), "{name}::{} is not a render stage", entry.name);
            let options = glsl::Options { version: glsl::Version::Embedded { version: 300, is_webgl: true }, ..Default::default() };
            let pipeline = glsl::PipelineOptions { shader_stage: entry.stage, entry_point: entry.name.clone(), multiview: None };
            let mut out = String::new();
            let mut writer = glsl::Writer::new(&mut out, &module, &info, &options, &pipeline, naga::proc::BoundsCheckPolicies::default())
                .unwrap_or_else(|e| panic!("{name}::{}: {e}", entry.name));
            writer.write().unwrap_or_else(|e| panic!("{name}::{}: {e}", entry.name));
            assert!(out.starts_with("#version 300 es"), "{name}::{}: {}", entry.name, out.lines().next().unwrap_or_default());
            translated += 1;
        }
    }
    // vs_mesh, vs_building, vs_prop, fs_lit, fs_lit_clip, fs_lit_pip, fs_depth_only, fs_depth_portal, fs_building;
    // route ×4; the accuracy halo's two;
    // the plan's two vertex stages and two fragment stages (`fs_plan`, `fs_plan_depth_only`);
    // and the PiP composite quad's vertex + fragment stages (`vs_pip_quad`, `fs_pip_quad`).
    assert_eq!(translated, 21);
}

#[test]
fn fs_lit_stays_free_of_discard_while_fs_lit_clip_discards() {
    let (module, info) = compile("mesh.wgsl", knz_render::MESH_WGSL);
    let translate = |entry: &str| {
        let options = glsl::Options { version: glsl::Version::Embedded { version: 300, is_webgl: true }, ..Default::default() };
        let pipeline = glsl::PipelineOptions { shader_stage: ShaderStage::Fragment, entry_point: entry.to_owned(), multiview: None };
        let mut out = String::new();
        let mut writer = glsl::Writer::new(&mut out, &module, &info, &options, &pipeline, naga::proc::BoundsCheckPolicies::default())
            .unwrap_or_else(|e| panic!("mesh.wgsl::{entry}: {e}"));
        writer.write().unwrap_or_else(|e| panic!("mesh.wgsl::{entry}: {e}"));
        out
    };
    let lit = translate("fs_lit");
    let building = translate("fs_building");
    let lit_clip = translate("fs_lit_clip");
    let lit_pip = translate("fs_lit_pip");
    let depth_portal = translate("fs_depth_portal");
    assert!(!lit.contains("discard"), "fs_lit must stay 100% free of discard for TBDR Early-Z HSR:\n{lit}");
    assert!(!building.contains("discard"), "fs_building must stay free of discard:\n{building}");
    assert!(lit_clip.contains("discard"), "fs_lit_clip must discard fragments above the cutaway clip plane:\n{lit_clip}");
    assert!(lit_pip.contains("discard"), "fs_lit_pip must discard overhanging upper-slab fragments:\n{lit_pip}");
    assert!(depth_portal.contains("discard"), "fs_depth_portal must discard fragments outside the outer landing portal radius:\n{depth_portal}");
}

#[test]
fn resources_fit_the_webgl2_model() {
    let limits = wgpu::Limits::downlevel_webgl2_defaults();
    for (name, source) in knz_render::SHADERS {
        let (module, _) = compile(name, source);
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(module.to_ctx()).expect("layout");
        let mut uniform_buffers = 0;
        for (_, global) in module.global_variables.iter() {
            match global.space {
                AddressSpace::Uniform => {
                    uniform_buffers += 1;
                    let size = layouter[global.ty].size;
                    assert_eq!(size % 16, 0, "{name}: uniform block {:?} is {size} bytes, not a multiple of 16", global.name);
                    assert!(u64::from(size) <= limits.max_uniform_buffer_binding_size, "{name}: uniform block {:?} is too large", global.name);
                }
                AddressSpace::Handle => {}
                other => panic!("{name}: {:?} lives in {other:?}; WebGL2 has uniform buffers and textures only", global.name),
            }
        }
        assert!(uniform_buffers <= limits.max_uniform_buffers_per_shader_stage, "{name}: {uniform_buffers} uniform buffers");
        for entry in &module.entry_points {
            if entry.stage != ShaderStage::Vertex {
                continue;
            }
            let Some(result) = &entry.function.result else { continue };
            let varyings = match &module.types[result.ty].inner {
                TypeInner::Struct { members, .. } => members.iter().filter(|m| matches!(m.binding, Some(naga::Binding::Location { .. }))).count(),
                _ => 0,
            };
            assert!(varyings as u32 <= limits.max_inter_stage_shader_variables, "{name}::{}: {varyings} varyings", entry.name);
        }
    }
}

#[test]
fn uniform_blocks_match_the_sizes_the_renderer_writes() {
    let size_of = |source: &str, block: &str| {
        let (module, _) = compile(block, source);
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(module.to_ctx()).expect("layout");
        let (handle, _) = module.types.iter().find(|(_, t)| t.name.as_deref() == Some(block)).unwrap_or_else(|| panic!("no struct {block}"));
        layouter[handle].size
    };
    assert_eq!(size_of(knz_render::MESH_WGSL, "Globals"), 464);
    assert_eq!(size_of(knz_render::OVERLAY_WGSL, "Globals"), 464);
    assert_eq!(size_of(knz_render::MESH_WGSL, "Draw"), 144);
    assert_eq!(size_of(knz_render::PLAN_WGSL, "Globals"), 464);
    assert_eq!(size_of(knz_render::PLAN_WGSL, "Draw"), 144);
    assert_eq!(size_of(knz_render::PLAN_WGSL, "Inks"), (knz_scene::plan::INK_SLOTS * 16) as u32);
    assert_eq!(size_of(knz_render::PIP_WGSL, "PipQuad"), 64);
}
