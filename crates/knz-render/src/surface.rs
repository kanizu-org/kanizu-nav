//! Presenting to a surface the host owns: a `CAMetalLayer`, an Android
//! `ANativeWindow`, a canvas.
//!
//! This crate never sees a raw window pointer. The embedder turns its
//! platform handle into a [`wgpu::Surface`] (the one `unsafe` step, kept in
//! `knz-ffi`), opens the device with [`Gpu::for_surface`] and hands the
//! surface to a [`SurfacePresenter`], which owns the swapchain from then on:
//!
//! | Host event | Call |
//! |---|---|
//! | view created / `surfaceCreated` | [`attach_surface`](SurfacePresenter::attach_surface) |
//! | layout / `surfaceChanged` | [`resize`](SurfacePresenter::resize) |
//! | display link tick | [`render_to_surface`](SurfacePresenter::render_to_surface) |
//! | app leaves the foreground | [`set_suspended(true)`](SurfacePresenter::set_suspended) |
//! | view torn down / `surfaceDestroyed` | [`detach_surface`](SurfacePresenter::detach_surface) |
//!
//! Suspending and detaching both return only once the GPU has finished
//! everything submitted so far. iOS kills an app that touches Metal in the
//! background, and Android frees the native window the moment
//! `surfaceDestroyed` returns: neither may find work still in flight. The
//! device, the pipelines and the uploaded meshes survive a detach, so the
//! next attach costs a swapchain, not a station.

use knz_scene::FrameSnapshot;

use crate::gpu::{Gpu, RenderError};
use crate::renderer::{FrameStats, FrameTarget, Renderer, SampleBuffers};

/// What became of a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameStatus {
    /// Drawn and handed to the compositor.
    Presented,
    /// Not drawn: no surface, a zero-sized one, suspended, occluded, or the
    /// swapchain had no image ready. Nothing is wrong; try again next frame.
    Skipped,
    /// Not drawn because nothing changed since the last presented frame:
    /// zero GPU command buffers submitted. Maps to `KNZ_SURFACE_SKIPPED` in ABI v5.
    Unchanged,
    /// The surface or GPU device is gone for good: detach/recover and attach a new one.
    SurfaceLost,
}

/// A surface's swapchain and the buffers a frame is rasterised through.
#[derive(Default)]
pub struct SurfacePresenter {
    // Dropped first, by declaration order: the swapchain goes before anything else of the map does.
    surface: Option<wgpu::Surface<'static>>,
    /// The format and modes negotiated at attach; its size is the last one asked for.
    config: Option<wgpu::SurfaceConfiguration>,
    /// True once `config` has been applied at its current, non-zero size.
    configured: bool,
    samples: Option<SampleBuffers>,
    suspended: bool,
}

/// The format frames are rendered in, and the format the swapchain is
/// configured with when the two differ.
///
/// An sRGB swapchain format is taken as is. A surface that only offers a
/// linear format (common on GLES, and every WebGPU canvas) is given an sRGB
/// view where the device's sRGB views encode ([`Gpu::srgb_views`]); failing
/// that the renderer targets the linear format and encodes in the shader.
/// A WebGPU canvas (`canvas`) takes [`canvas_format`].
fn negotiate(formats: &[wgpu::TextureFormat], srgb_views: bool, canvas: bool) -> Option<(wgpu::TextureFormat, wgpu::TextureFormat)> {
    use wgpu::TextureFormat::{Bgra8Unorm, Bgra8UnormSrgb, Rgba8Unorm, Rgba8UnormSrgb};
    if let Some(&srgb) = [Bgra8UnormSrgb, Rgba8UnormSrgb].iter().find(|f| formats.contains(f)) {
        return Some((srgb, srgb));
    }
    let linear = if canvas { canvas_format(formats)? } else { *[Bgra8Unorm, Rgba8Unorm].iter().find(|f| formats.contains(f))? };
    Some((linear, if srgb_views { linear.add_srgb_suffix() } else { linear }))
}

/// The format a WebGPU canvas is configured with: the first linear 8-bit
/// format it lists. wgpu lists the browser's preferred format first
/// (`bgra8unorm` on most desktops, `rgba8unorm` on Android), and any other
/// costs the browser a copy per frame.
pub fn canvas_format(formats: &[wgpu::TextureFormat]) -> Option<wgpu::TextureFormat> {
    formats.iter().copied().find(|f| matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm))
}

/// Builds the swapchain configuration for a surface: vsync, opaque alpha, and
/// double-buffered latency (`desired_maximum_frame_latency = 1`, which maps to
/// `CAMetalLayer.maximumDrawableCount = 2` on iOS Metal and lets Vulkan clamp
/// up to `caps.min_image_count - 1` when required).
fn surface_config(format: wgpu::TextureFormat, view_format: wgpu::TextureFormat, alpha_mode: wgpu::CompositeAlphaMode) -> wgpu::SurfaceConfiguration {
    wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        width: 0,
        height: 0,
        // Vsync, on every backend: the display link paces the frames.
        present_mode: wgpu::PresentMode::Fifo,
        desired_maximum_frame_latency: 1,
        alpha_mode,
        view_formats: if view_format == format { Vec::new() } else { vec![view_format] },
    }
}

impl SurfacePresenter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_attached(&self) -> bool {
        self.surface.is_some()
    }

    /// True once the swapchain is set up at a size with an area: frames can
    /// be drawn. False with no surface, a zero size, while suspended, and
    /// after a setup that failed.
    pub fn is_configured(&self) -> bool {
        self.configured
    }

    pub fn is_suspended(&self) -> bool {
        self.suspended
    }

    /// The format a [`Renderer`] must be built for to draw to the attached surface.
    pub fn format(&self) -> Option<wgpu::TextureFormat> {
        self.config.as_ref().map(|config| config.view_formats.first().copied().unwrap_or(config.format))
    }

    /// Takes over `surface`, which must come from `gpu.instance`, replacing
    /// any surface attached before. Returns the format to build the
    /// [`Renderer`] for. A zero width or height is accepted: the swapchain
    /// is configured by the first [`resize`](Self::resize) that has an area.
    ///
    /// On an error nothing is attached: `surface` is dropped and the
    /// presenter is as [`detach_surface`](Self::detach_surface) leaves it,
    /// so the host may release its window.
    pub fn attach_surface(&mut self, gpu: &Gpu, surface: wgpu::Surface<'static>, width_px: u32, height_px: u32) -> Result<wgpu::TextureFormat, RenderError> {
        self.detach_surface(gpu);
        let capabilities = surface.get_capabilities(&gpu.adapter);
        let (format, view_format) = negotiate(&capabilities.formats, gpu.srgb_views, gpu.info.backend == wgpu::Backend::BrowserWebGpu)
            .ok_or_else(|| RenderError::Surface(format!("no 8-bit RGBA or BGRA format among {:?}", capabilities.formats)))?;
        let alpha_mode = if capabilities.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            capabilities.alpha_modes.first().copied().unwrap_or(wgpu::CompositeAlphaMode::Auto)
        };
        self.config = Some(surface_config(format, view_format, alpha_mode));
        self.surface = Some(surface);
        if let Err(error) = self.resize(gpu, width_px, height_px) {
            // A surface that could not be configured is not kept: nothing may go on pointing at the host's window.
            self.detach_surface(gpu);
            return Err(error);
        }
        Ok(view_format)
    }

    /// Reconfigures the swapchain for a new size in physical pixels. A zero
    /// width or height (a view before layout) parks the surface: frames are
    /// skipped until it has an area again.
    pub fn resize(&mut self, gpu: &Gpu, width_px: u32, height_px: u32) -> Result<(), RenderError> {
        let (Some(surface), Some(config)) = (&self.surface, &mut self.config) else { return Ok(()) };
        let limit = gpu.limits.max_texture_dimension_2d;
        (config.width, config.height) = (width_px.min(limit), height_px.min(limit));
        self.configured = false;
        if config.width == 0 || config.height == 0 || self.suspended {
            return Ok(());
        }
        gpu.validated(|| surface.configure(&gpu.device, config))?;
        self.configured = true;
        Ok(())
    }

    /// Stops (or resumes) drawing. Suspending waits for the GPU to finish
    /// what was submitted: call it from the host's "will resign active"
    /// handler and return from that handler only after it has.
    pub fn set_suspended(&mut self, gpu: &Gpu, suspended: bool) {
        if self.suspended == suspended {
            return;
        }
        self.suspended = suspended;
        if suspended {
            gpu.wait_idle();
        } else if let Some((width, height)) = self.config.as_ref().map(|config| (config.width, config.height)) {
            // A swapchain sized while suspended, or invalidated in the background, is set up afresh.
            let _ = self.resize(gpu, width, height);
        }
    }

    /// Drops transient MSAA/depth sample buffers while suspended (when no
    /// active render pass references them). Recreated lazily on the next
    /// presented frame after resume. Returns `true` if buffers were released.
    pub fn release_transient(&mut self) -> bool {
        if self.suspended && self.samples.is_some() {
            self.samples = None;
            true
        } else {
            false
        }
    }

    /// Lets go of the surface: waits for the GPU, then destroys the
    /// swapchain and the sample buffers. Safe to call with nothing attached.
    /// The host's window may be released as soon as this returns.
    pub fn detach_surface(&mut self, gpu: &Gpu) {
        if self.surface.is_none() {
            return;
        }
        gpu.wait_idle();
        self.surface = None;
        self.config = None;
        self.configured = false;
        self.samples = None;
    }

    /// Draws `frame` to the surface and presents it.
    pub fn render_to_surface(&mut self, gpu: &Gpu, renderer: &mut Renderer, frame: &FrameSnapshot) -> (FrameStatus, FrameStats) {
        if gpu.is_lost() {
            return (FrameStatus::SurfaceLost, FrameStats::default());
        }
        let skipped = (FrameStatus::Skipped, FrameStats::default());
        let Some(format) = self.format().filter(|format| *format == renderer.format()) else { return skipped };
        let (Some(surface), Some(config)) = (&self.surface, &self.config) else { return skipped };
        if self.suspended || !self.configured {
            return skipped;
        }
        let mut acquired = surface.get_current_texture();
        if matches!(acquired, wgpu::CurrentSurfaceTexture::Outdated) {
            // The window changed under the swapchain (a rotation): set it up again and retry once.
            surface.configure(&gpu.device, config);
            acquired = surface.get_current_texture();
        }
        let (texture, suboptimal) = match acquired {
            wgpu::CurrentSurfaceTexture::Success(texture) => (texture, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(texture) => (texture, true),
            wgpu::CurrentSurfaceTexture::Lost => return (FrameStatus::SurfaceLost, FrameStats::default()),
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Outdated
            | wgpu::CurrentSurfaceTexture::Validation => return skipped,
        };
        let sample_count = renderer.options().sample_count;
        if !self.samples.as_ref().is_some_and(|s| s.fits(config.width, config.height, format, sample_count)) {
            self.samples = Some(SampleBuffers::new(gpu, config.width, config.height, format, sample_count));
        }
        let samples = self.samples.as_ref().expect("sample buffers were just made");
        let color = texture.texture.create_view(&wgpu::TextureViewDescriptor { format: Some(format), ..Default::default() });
        let stats = renderer.render_into(gpu, frame, &FrameTarget { color: &color, samples });
        texture.present();
        if suboptimal {
            surface.configure(&gpu.device, config);
        }
        (FrameStatus::Presented, stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::TextureFormat::{Bgra8Unorm, Bgra8UnormSrgb, Rgba16Float, Rgba8Unorm, Rgba8UnormSrgb};

    #[test]
    fn the_swapchain_format_is_srgb_whenever_the_surface_can_show_it() {
        // A CAMetalLayer: BGRA only.
        assert_eq!(negotiate(&[Bgra8Unorm, Bgra8UnormSrgb, Rgba16Float], true, false), Some((Bgra8UnormSrgb, Bgra8UnormSrgb)));
        // Vulkan on Android usually leads with RGBA.
        assert_eq!(negotiate(&[Rgba8Unorm, Rgba8UnormSrgb], true, false), Some((Rgba8UnormSrgb, Rgba8UnormSrgb)));
        // A linear-only surface gets an sRGB view where the backend has one …
        assert_eq!(negotiate(&[Rgba8Unorm], true, false), Some((Rgba8Unorm, Rgba8UnormSrgb)));
        assert_eq!(negotiate(&[Bgra8Unorm], true, false), Some((Bgra8Unorm, Bgra8UnormSrgb)));
        // … and is drawn to directly, the shader encoding, where it has not.
        assert_eq!(negotiate(&[Rgba8Unorm], false, false), Some((Rgba8Unorm, Rgba8Unorm)));
        assert_eq!(negotiate(&[Rgba16Float], true, false), None);
        assert_eq!(negotiate(&[], true, false), None);
    }

    #[test]
    fn a_webgpu_canvas_is_drawn_in_the_browsers_preferred_format() {
        // wgpu lists the browser's preferred format first: `bgra8unorm` on most desktops, `rgba8unorm` on Android.
        assert_eq!(negotiate(&[Bgra8Unorm, Rgba8Unorm, Rgba16Float], true, true), Some((Bgra8Unorm, Bgra8UnormSrgb)));
        assert_eq!(negotiate(&[Rgba8Unorm, Bgra8Unorm, Rgba16Float], true, true), Some((Rgba8Unorm, Rgba8UnormSrgb)));
        assert_eq!(negotiate(&[Rgba8Unorm, Bgra8Unorm, Rgba16Float], false, true), Some((Rgba8Unorm, Rgba8Unorm)));
        assert_eq!(canvas_format(&[Rgba16Float, Rgba8Unorm, Bgra8Unorm]), Some(Rgba8Unorm));
        assert_eq!(canvas_format(&[Rgba16Float]), None);
        // Natively the order stays BGRA first, whatever the surface lists first.
        assert_eq!(negotiate(&[Rgba8Unorm, Bgra8Unorm], false, false), Some((Bgra8Unorm, Bgra8Unorm)));
    }

    #[test]
    fn a_presenter_with_no_surface_reports_nothing_attached() {
        let presenter = SurfacePresenter::new();
        assert!(!presenter.is_attached() && !presenter.is_suspended() && !presenter.is_configured());
        assert_eq!(presenter.format(), None);
    }

    #[test]
    fn surface_config_uses_double_buffered_frame_latency() {
        let srgb = surface_config(Bgra8UnormSrgb, Bgra8UnormSrgb, wgpu::CompositeAlphaMode::Opaque);
        assert_eq!(srgb.desired_maximum_frame_latency, 1);
        assert_eq!(srgb.present_mode, wgpu::PresentMode::Fifo);
        assert_eq!(srgb.alpha_mode, wgpu::CompositeAlphaMode::Opaque);
        assert!(srgb.view_formats.is_empty());

        let linear_with_srgb_view = surface_config(Bgra8Unorm, Bgra8UnormSrgb, wgpu::CompositeAlphaMode::Opaque);
        assert_eq!(linear_with_srgb_view.desired_maximum_frame_latency, 1);
        assert_eq!(linear_with_srgb_view.view_formats, vec![Bgra8UnormSrgb]);
    }
}
