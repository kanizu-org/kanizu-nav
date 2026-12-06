//! Device acquisition: headless, or for a surface the host created.

use std::fmt;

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

async fn open(instance: &wgpu::Instance, adapter: wgpu::Adapter, limits: wgpu::Limits, webgl2_limits: bool) -> Result<Gpu, String> {
    let descriptor = wgpu::DeviceDescriptor {
        label: Some("knz-render"),
        required_features: wgpu::Features::empty(),
        required_limits: limits.clone(),
        memory_hints: wgpu::MemoryHints::Performance,
        ..Default::default()
    };
    match adapter.request_device(&descriptor).await {
        Ok((device, queue)) => {
            let (instance, info, downlevel) = (instance.clone(), adapter.get_info(), adapter.get_downlevel_capabilities());
            let srgb_views = downlevel.flags.contains(wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS);
            Ok(Gpu { instance, adapter, device, queue, info, downlevel, limits, webgl2_limits, srgb_views })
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
        wgpu::Instance::new(descriptor)
    }

    /// Opens the best adapter without a window or surface: a real GPU first,
    /// a software rasteriser as the fallback, a clean error when there is neither.
    pub fn headless(options: &GpuOptions) -> Result<Self, RenderError> {
        let instance = Self::instance(options.backends);
        let mut adapters = pollster::block_on(instance.enumerate_adapters(options.backends));
        adapters.retain(|a| options.allow_software || a.get_info().device_type != wgpu::DeviceType::Cpu);
        adapters.sort_by_key(|a| rank(&a.get_info()));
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

    /// Blocks until everything submitted so far has finished on the GPU. A
    /// browser cannot block: there it only polls, and the browser orders
    /// the work against the canvas itself.
    pub fn wait_idle(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        #[cfg(target_arch = "wasm32")]
        let _ = self.device.poll(wgpu::PollType::Poll);
    }

    /// One line describing the adapter, for logs and reports.
    pub fn describe(&self) -> String {
        format!("{} ({:?}, {:?}{})", self.info.name, self.info.backend, self.info.device_type, if self.webgl2_limits { ", WebGL2 limits" } else { "" })
    }
}
