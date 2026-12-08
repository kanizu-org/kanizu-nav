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
//! plus a glass pass.
//!
//! The look is Kanizu's Sta.Navi theme ([`knz_scene::Theme`]): a warm grey
//! backdrop, vertex-coloured massing under a shadowless sky / ground
//! hemisphere with a soft sun, and wall-top hairlines. Colour comes from
//! vertices; there is no texture and no shadow pass.
//!
//! Everything fits `wgpu::Limits::downlevel_webgl2_defaults()` — uniform
//! buffers only, no base vertex or first instance, index-only index buffers —
//! and [`Gpu::headless`] requests exactly those limits by default, so a
//! frame that renders here without a validation error renders on WebGL2.
//!
//! A frame goes to an [`Offscreen`] target (tests, tools) or, through a
//! [`SurfacePresenter`], to a swapchain the host owns. The colour format is
//! the target's, not this crate's: a [`Renderer`] is built for
//! `Rgba8UnormSrgb`, `Bgra8UnormSrgb` or whatever else the surface speaks.

#![forbid(unsafe_code)]

mod gpu;
pub mod png;
mod renderer;
mod surface;

pub use gpu::{sample_count_for_adapter, Gpu, GpuOptions, RenderError};
pub use renderer::{
    pipeline_cache_fingerprint, render_to_png, render_to_rgba, Attachments, FrameStats, InstalledPages, MeshBatchUpload, MeshUpload, Offscreen, PlanUpload,
    PropsUpload, Renderer, RendererOptions, UploadStats, MESH_WGSL, OVERLAY_WGSL, PIP_WGSL, PLAN_WGSL, SHADERS,
};
pub use surface::{canvas_format, FrameStatus, SurfacePresenter};
