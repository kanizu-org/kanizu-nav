//! `knz-render` — the unified wgpu 2D / 3D renderer of Sta.Navi.
//!
//! This crate is deliberately thin. `knz-scene` decides *what* is on screen —
//! which index ranges are opaque, which are a ghost layer, where the ribbon
//! runs, what is highlighted — and hands over a GPU-agnostic
//! [`FrameSnapshot`](knz_scene::FrameSnapshot). This crate only knows *how*
//! to put that on a GPU:
//!
//! | Pipeline | Passes |
//! |---|---|
//! | Opaque massing | floors, circulation, context tracks, unit highlight tint |
//! | Ghost | depth prepass, then an `Equal`-depth blend: one translucent layer |
//! | Route ribbon | pass 1 `Greater` (x-ray tint), pass 2 `LessEqual` with depth bias |
//! | Instanced props | one draw call per `catalog_id` |
//!
//! plus a sun shadow map, a glass pass and a shadow-catching studio floor.
//!
//! The look is `Palette::STA_NAVI`: an alabaster backdrop, warm ivory walls,
//! a warm key light with a cool sky fill, hemisphere ambient, elevation AO
//! and wall-top hairlines. Colour comes from vertices; there is no texture
//! besides the shadow map.
//!
//! Everything fits `wgpu::Limits::downlevel_webgl2_defaults()` — uniform
//! buffers only, no base vertex or first instance, index-only index buffers —
//! and [`Gpu::headless`] requests exactly those limits by default, so a
//! frame that renders here without a validation error renders on WebGL2.

#![forbid(unsafe_code)]

mod gpu;
pub mod png;
mod renderer;

pub use gpu::{Gpu, GpuOptions, RenderError};
pub use renderer::{
    render_to_png, render_to_rgba, Attachments, FrameStats, Offscreen, Renderer, RendererOptions, UploadStats, COLOR_FORMAT, MESH_WGSL, OVERLAY_WGSL, SHADERS,
    SHADOW_WGSL,
};
