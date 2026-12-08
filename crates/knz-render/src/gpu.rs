//! Device acquisition: headless, or for a surface the host created.

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

/// Monotonic GPU device creation epoch counter; increments on every new device.
static GPU_EPOCH: AtomicU64 = AtomicU64::new(1);

/// Why a frame could not be produced.
#[derive(Debug)]
pub enum RenderError {
    /// No adapter matched; carries what was looked for.
    NoAdapter(String),
    Device(String),
    /// A wgpu validation error (a pipeline or draw outside the requested limits).
    Validation(String),
    Readback(String),
    /// The surface cannot be presented to by this device.
    Surface(String),
    Io(std::io::Error),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAdapter(what) => write!(f, "no graphics adapter available ({what})"),
            Self::Device(e) => write!(f, "device request failed: {e}"),
            Self::Validation(e) => write!(f, "validation error: {e}"),
            Self::Readback(e) => write!(f, "readback failed: {e}"),
            Self::Surface(e) => write!(f, "surface unusable: {e}"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for RenderError {}

impl From<std::io::Error> for RenderError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

#[derive(Debug, Clone)]
pub struct GpuOptions {
    pub backends: wgpu::Backends,
    /// Accept a CPU rasteriser (lavapipe, llvmpipe, SwiftShader) when no GPU is present.
    pub allow_software: bool,
    /// Request exactly `Limits::downlevel_webgl2_defaults()`, so anything a
    /// WebGL2 / GLES 3.0 device could not do is a validation error here too.
    pub webgl2_limits: bool,
}

impl Default for GpuOptions {
    fn default() -> Self {
        Self { backends: wgpu::Backends::PRIMARY, allow_software: true, webgl2_limits: true }
    }
}

impl GpuOptions {
    /// OpenGL ES / WebGL class adapters only.
    pub fn gles() -> Self {
        Self { backends: wgpu::Backends::GL, ..Self::default() }
    }
}

/// A device and its queue, with what is known about the adapter behind them.
/// A clone is another handle to the same device.
#[derive(Clone)]
pub struct Gpu {
    /// The instance the adapter came from: surfaces for this device are created on it.
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub info: wgpu::AdapterInfo,
    pub downlevel: wgpu::DownlevelCapabilities,
    /// The limits the device was created with.
    pub limits: wgpu::Limits,
    pub webgl2_limits: bool,
    /// Whether a linear swapchain format may be drawn through an sRGB view
    /// ([`SurfacePresenter`](crate::SurfacePresenter)); where it is false the
    /// renderer draws to the linear format and the shaders encode. Set from
    /// the backend's downlevel flags. An embedder that finds the views not
    /// honoured clears it before attaching: a browser on a fallback WebGPU
    /// adapter (SwiftShader) shows a canvas drawn through one unencoded.
    pub srgb_views: bool,
    /// Monotonic epoch incremented each time a GPU device is created.
    pub epoch: u64,
    /// Set by wgpu's device-lost callback when the underlying GPU device is lost.
    lost: Arc<AtomicBool>,
}

/// ASCII case-insensitive substring match (zero heap allocation).
fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    let (h, n) = (haystack.as_bytes(), needle.as_bytes());
    if n.is_empty() {
        return true;
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

/// Selects fixed MSAA sample count (`1` or `4`) once at GPU/pipeline creation time.
///
/// NEVER toggled at runtime: low-tier mobile TBDR GPUs, OpenGL ES / WebGL2
/// fallbacks, software rasterisers, and texture-constrained adapters use `1×`
/// (no MSAA resolve buffer) to cut bandwidth and VRAM; capable hardware uses `4×`.
pub fn sample_count_for_adapter(info: &wgpu::AdapterInfo, limits: &wgpu::Limits) -> u32 {
    if info.device_type == wgpu::DeviceType::Cpu || info.backend == wgpu::Backend::Gl || limits.max_texture_dimension_2d <= 2048 {
        return 1;
    }
    const LOW_TIER: [&str; 13] = [
        "powervr",
        "mali-4",
        "mali-t",
        "mali-g31",
        "mali-g51",
        "mali-g52",
        "adreno (tm) 5",
        "adreno 5",
        "adreno (tm) 61",
        "adreno 61",
        "swiftshader",
        "llvmpipe",
        "lavapipe",
    ];
    if LOW_TIER.iter().any(|needle| contains_ascii_ci(&info.name, needle)) {
        return 1;
    }
    4
}

fn rank(info: &wgpu::AdapterInfo) -> (u8, u8) {
    let kind = match info.device_type {
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::VirtualGpu => 2,
        wgpu::DeviceType::Other => 3,
        wgpu::DeviceType::Cpu => 4,
    };
    let backend = match info.backend {
        wgpu::Backend::Vulkan | wgpu::Backend::Metal | wgpu::Backend::Dx12 => 0,
        _ => 1,
    };
    (kind, backend)
}

/// Bounded wait timeout for [`Gpu::wait_idle`] so a revoked or wedged mobile
/// command buffer (e.g. iOS 26.2 `MTLCommandBufferStatus::Error`) cannot spin
/// indefinitely on the main thread and trigger a watchdog kill (`0x8badf00d`).
#[cfg(not(target_arch = "wasm32"))]
const WAIT_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);

fn optional_device_features(supported: wgpu::Features) -> wgpu::Features {
    #[cfg(not(target_arch = "wasm32"))]
    if supported.contains(wgpu::Features::PIPELINE_CACHE) {
        return wgpu::Features::PIPELINE_CACHE;
    }
    #[cfg(target_arch = "wasm32")]
    let _ = supported;
    wgpu::Features::empty()
}

fn device_descriptor(limits: wgpu::Limits, required_features: wgpu::Features) -> wgpu::DeviceDescriptor<'static> {
    wgpu::DeviceDescriptor {
        label: Some("knz-render"),
        required_features,
        required_limits: limits,
        // Drops Android Vulkan gpu-allocator min block reservations 16x (128/64 MB -> 8/4 MB).
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..Default::default()
    }
}

fn instance_flags(base: wgpu::InstanceFlags, debug_assertions: bool) -> wgpu::InstanceFlags {
    let mut flags = base;
    if !debug_assertions {
        // knz-render issues zero indirect draws (verified by renderer tests); omit
        // wgpu-core's internal indirect-draw validation compute shaders in release.
        flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
    }
    flags
}

async fn open(instance: &wgpu::Instance, adapter: wgpu::Adapter, limits: wgpu::Limits, webgl2_limits: bool) -> Result<Gpu, String> {
    let required_features = optional_device_features(adapter.features());
    let descriptor = device_descriptor(limits.clone(), required_features);
    match adapter.request_device(&descriptor).await {
        Ok((device, queue)) => {
            let (instance, info, downlevel) = (instance.clone(), adapter.get_info(), adapter.get_downlevel_capabilities());
            let srgb_views = downlevel.flags.contains(wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS);
            let lost = Arc::new(AtomicBool::new(false));
            let flag = lost.clone();
            device.set_device_lost_callback(move |_reason, _message| {
                flag.store(true, Ordering::Release);
            });
            let epoch = GPU_EPOCH.fetch_add(1, Ordering::Relaxed);
            Ok(Gpu { instance, adapter, device, queue, info, downlevel, limits, webgl2_limits, srgb_views, epoch, lost })
        }
        Err(e) => Err(format!("{}: {e}", adapter.get_info().name)),
    }
}

/// The display a browser canvas belongs to. wgpu 29 makes a canvas surface
/// only on an instance created with a display handle.
#[cfg(target_arch = "wasm32")]
#[derive(Debug)]
struct WebDisplay;

#[cfg(target_arch = "wasm32")]
impl wgpu::rwh::HasDisplayHandle for WebDisplay {
    fn display_handle(&self) -> Result<wgpu::rwh::DisplayHandle<'_>, wgpu::rwh::HandleError> {
        Ok(wgpu::rwh::DisplayHandle::web())
    }
}

/// The output of `future` if it is ready on its first poll. A browser cannot
/// block on a promise; wgpu-core (WebGL2) resolves error scopes at once.
#[cfg(target_arch = "wasm32")]
fn poll_once<F: std::future::Future>(future: F) -> Option<F::Output> {
    struct Noop;
    impl std::task::Wake for Noop {
        fn wake(self: std::sync::Arc<Self>) {}
    }
    let waker = std::task::Waker::from(std::sync::Arc::new(Noop));
    match std::pin::pin!(future).poll(&mut std::task::Context::from_waker(&waker)) {
        std::task::Poll::Ready(output) => Some(output),
        std::task::Poll::Pending => None,
    }
}

impl Gpu {
    /// An instance to create a surface on, before there is a device: pass
    /// both to [`Gpu::for_surface`].
    pub fn instance(backends: wgpu::Backends) -> wgpu::Instance {
        #[cfg(target_arch = "wasm32")]
        let mut descriptor = wgpu::InstanceDescriptor::new_with_display_handle(Box::new(WebDisplay));
        #[cfg(not(target_arch = "wasm32"))]
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = backends;
        descriptor.flags = instance_flags(descriptor.flags, cfg!(debug_assertions));
        wgpu::Instance::new(descriptor)
    }

    /// Opens the best adapter without a window or surface: a real GPU first,
    /// a software rasteriser as the fallback, a clean error when there is neither.
    pub fn headless(options: &GpuOptions) -> Result<Self, RenderError> {
        let instance = Self::instance(options.backends);
        let mut adapters = pollster::block_on(instance.enumerate_adapters(options.backends));
        adapters.retain(|a| options.allow_software || a.get_info().device_type != wgpu::DeviceType::Cpu);
        // Typically 1–4 adapters; stable insertion sort avoids a ~4.5 kB driftsort monomorphization.
        for i in 1..adapters.len() {
            let mut j = i;
            while j > 0 && rank(&adapters[j].get_info()) < rank(&adapters[j - 1].get_info()) {
                adapters.swap(j - 1, j);
                j -= 1;
            }
        }
        let mut last_error = format!("backends {:?}, software {}", options.backends, if options.allow_software { "allowed" } else { "refused" });
        let limits = if options.webgl2_limits { wgpu::Limits::downlevel_webgl2_defaults() } else { wgpu::Limits::default() };
        for adapter in adapters {
            match pollster::block_on(open(&instance, adapter, limits.clone(), options.webgl2_limits)) {
                Ok(gpu) => return Ok(gpu),
                Err(error) => last_error = error,
            }
        }
        Err(RenderError::NoAdapter(last_error))
    }

    /// Opens the adapter that can present to `surface`, which was created on
    /// `instance`. Picking the adapter by its surface is what keeps an
    /// Android device off a queue family or an EGL config that cannot
    /// present. With `webgl2_limits` the device keeps the WebGL2 feature
    /// floor but takes the adapter's own texture sizes: a phone's swapchain
    /// is larger than WebGL2's guaranteed 2048 texels.
    pub fn for_surface(instance: &wgpu::Instance, surface: &wgpu::Surface<'_>, options: &GpuOptions) -> Result<Self, RenderError> {
        pollster::block_on(Self::for_surface_async(instance, surface, options))
    }

    /// [`Gpu::for_surface`] for a host that cannot block: a browser hands
    /// out its adapter and device only through promises.
    pub async fn for_surface_async(instance: &wgpu::Instance, surface: &wgpu::Surface<'_>, options: &GpuOptions) -> Result<Self, RenderError> {
        let request = wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(surface),
        };
        let adapter = instance.request_adapter(&request).await.map_err(|e| RenderError::NoAdapter(e.to_string()))?;
        if !options.allow_software && adapter.get_info().device_type == wgpu::DeviceType::Cpu {
            return Err(RenderError::NoAdapter("only a software rasteriser can present to this surface".to_owned()));
        }
        let limits = if options.webgl2_limits { wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()) } else { wgpu::Limits::default() };
        open(instance, adapter, limits, options.webgl2_limits).await.map_err(RenderError::Device)
    }

    /// Runs `work`, turning any validation error it raises into an `Err`
    /// instead of wgpu's default panic.
    ///
    /// In a browser nothing may block. WebGL2 (wgpu-core) settles the scope
    /// on its first poll, as natively. WebGPU settles it only on a later turn
    /// of the event loop, so there no scope is pushed here and this returns
    /// `Ok`: the embedder wraps the work in a scope of its own and awaits it
    /// (the wasm map's `attach` does), and an error outside any scope reaches
    /// the device's uncaptured-error handler.
    pub fn validated<T>(&self, work: impl FnOnce() -> T) -> Result<T, RenderError> {
        #[cfg(target_arch = "wasm32")]
        if self.info.backend == wgpu::Backend::BrowserWebGpu {
            return Ok(work());
        }
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let value = work();
        #[cfg(not(target_arch = "wasm32"))]
        let error = pollster::block_on(scope.pop());
        #[cfg(target_arch = "wasm32")]
        let error = poll_once(scope.pop()).flatten();
        match error {
            Some(error) => Err(RenderError::Validation(error.to_string())),
            None => Ok(value),
        }
    }

    /// Blocks (bounded to 500 ms natively) until everything submitted so far has
    /// finished on the GPU. If polling times out or fails (for example when iOS
    /// revokes an in-flight command buffer on backgrounding), marks the device
    /// lost instead of spinning forever on the main thread. A browser cannot
    /// block: there it only polls, and the browser orders the work against the
    /// canvas itself.
    pub fn wait_idle(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(WAIT_IDLE_TIMEOUT) }).is_err() {
            self.mark_lost();
        }
        #[cfg(target_arch = "wasm32")]
        let _ = self.device.poll(wgpu::PollType::Poll);
    }

    /// One line describing the adapter, for logs and reports.
    pub fn describe(&self) -> String {
        format!("{} ({:?}, {:?}{})", self.info.name, self.info.backend, self.info.device_type, if self.webgl2_limits { ", WebGL2 limits" } else { "" })
    }

    /// True once wgpu's device-lost callback has fired for this device.
    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    /// Marks this device lost (used by host-triggered loss recovery and tests).
    pub fn mark_lost(&self) {
        self.lost.store(true, Ordering::Release);
    }

    /// Replaces the device-lost callback while preserving [`Self::is_lost`] tracking.
    pub fn set_device_lost_hook(&self, hook: impl Fn(wgpu::DeviceLostReason, String) + Send + 'static) {
        let flag = self.lost.clone();
        self.device.set_device_lost_callback(move |reason, message| {
            flag.store(true, Ordering::Release);
            hook(reason, message);
        });
    }

    /// Fixed MSAA sample count (`1` or `4`) recommended for this adapter at
    /// pipeline/surface creation time (never toggled at runtime).
    pub fn recommended_sample_count(&self) -> u32 {
        sample_count_for_adapter(&self.info, &self.limits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(name: &str, backend: wgpu::Backend, device_type: wgpu::DeviceType) -> wgpu::AdapterInfo {
        wgpu::AdapterInfo {
            name: name.to_owned(),
            vendor: 0,
            device: 0,
            device_type,
            device_pci_bus_id: String::new(),
            driver: String::new(),
            driver_info: String::new(),
            backend,
            subgroup_min_size: 0,
            subgroup_max_size: 0,
            transient_saves_memory: false,
        }
    }

    #[test]
    fn sample_count_falls_back_to_1x_on_low_tier_software_and_gles() {
        let high = wgpu::Limits::default();
        let tiny = wgpu::Limits::downlevel_webgl2_defaults();

        assert_eq!(sample_count_for_adapter(&adapter("Apple A17 GPU", wgpu::Backend::Metal, wgpu::DeviceType::IntegratedGpu), &high), 4);
        assert_eq!(sample_count_for_adapter(&adapter("Adreno (TM) 740", wgpu::Backend::Vulkan, wgpu::DeviceType::IntegratedGpu), &high), 4);
        assert_eq!(sample_count_for_adapter(&adapter("Mali-G715", wgpu::Backend::Vulkan, wgpu::DeviceType::IntegratedGpu), &high), 4);

        // Software, GLES fallback, constrained limits, and weak mobile GPUs drop to 1x at creation.
        assert_eq!(sample_count_for_adapter(&adapter("llvmpipe", wgpu::Backend::Vulkan, wgpu::DeviceType::Cpu), &high), 1);
        assert_eq!(sample_count_for_adapter(&adapter("Adreno (TM) 740", wgpu::Backend::Gl, wgpu::DeviceType::IntegratedGpu), &high), 1);
        assert_eq!(sample_count_for_adapter(&adapter("Adreno (TM) 740", wgpu::Backend::Vulkan, wgpu::DeviceType::IntegratedGpu), &tiny), 1);
        assert_eq!(sample_count_for_adapter(&adapter("PowerVR Rogue GE8320", wgpu::Backend::Vulkan, wgpu::DeviceType::IntegratedGpu), &high), 1);
        assert_eq!(sample_count_for_adapter(&adapter("Mali-G52 MC2", wgpu::Backend::Vulkan, wgpu::DeviceType::IntegratedGpu), &high), 1);
        assert_eq!(sample_count_for_adapter(&adapter("Adreno (TM) 610", wgpu::Backend::Vulkan, wgpu::DeviceType::IntegratedGpu), &high), 1);
    }

    #[test]
    fn device_descriptor_uses_memory_usage_and_release_omits_indirect_validation() {
        let defaults = GpuOptions::default();
        assert_eq!(defaults.backends, wgpu::Backends::PRIMARY);
        assert!(defaults.allow_software);
        assert!(defaults.webgl2_limits);
        assert_eq!(GpuOptions::gles().backends, wgpu::Backends::GL);

        let desc = device_descriptor(wgpu::Limits::downlevel_webgl2_defaults(), optional_device_features(wgpu::Features::empty()));
        assert!(matches!(desc.memory_hints, wgpu::MemoryHints::MemoryUsage));
        assert_eq!(desc.required_features, wgpu::Features::empty());

        #[cfg(not(target_arch = "wasm32"))]
        {
            let with_cache = device_descriptor(wgpu::Limits::downlevel_webgl2_defaults(), optional_device_features(wgpu::Features::PIPELINE_CACHE));
            assert_eq!(with_cache.required_features, wgpu::Features::PIPELINE_CACHE);
        }

        // Release builds drop unused indirect-draw validation compute shaders; debug retains validation.
        let release_flags = instance_flags(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL, false);
        assert!(!release_flags.contains(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL));
        let debug_flags = instance_flags(wgpu::InstanceFlags::debugging(), true);
        assert!(debug_flags.contains(wgpu::InstanceFlags::VALIDATION));
        assert!(debug_flags.contains(wgpu::InstanceFlags::DEBUG));

        #[cfg(not(target_arch = "wasm32"))]
        assert_eq!(WAIT_IDLE_TIMEOUT, std::time::Duration::from_millis(500));
    }
}
