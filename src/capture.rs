//! Screen capture primitives.
//! Primary engine: Windows Graphics Capture (D3D11). Fallback: DXGI Desktop Duplication,
//! then BitBlt/GDI for remote or incompatible graphics configurations.
use anyhow::{anyhow, Context, Result};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use windows::core::{IInspectable, Interface};
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::{IDirect3DDevice, IDirect3DSurface};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_FLAG_DO_NOT_WAIT,
    D3D11_MAP_READ, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIAdapter;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIOutput, IDXGIOutput1,
    IDXGIOutputDuplication, IDXGIResource, DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTPUT_DESC,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    MonitorFromWindow, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    pub stride: usize,
}

/// Optional output scaling applied right after a frame is mapped to the CPU: the frame is
/// resized into the chosen output size (`render_frame`, aspect-preserving letterbox or a native
/// copy when the output is the native size) before anything else sees it. `None` keeps the
/// capture untouched (default: native size).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameOutput {
    pub width: u32,
    pub height: u32,
    pub mode: crate::capture_mode::ModeConfig,
}

impl FrameOutput {
    pub fn apply(&self, frame: Frame) -> Frame {
        // This output is only attached when the caller needs a preset render or even-dimension
        // padding for a native frame; always render so odd native sizes are padded, not returned
        // unchanged (which would mismatch the encoder dimensions).
        crate::capture_mode::render_frame(&frame, &self.mode, self.width, self.height)
    }
}

pub struct GraphicsDevice {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub winrt: IDirect3DDevice,
}

/// Read back a staging texture without allowing D3D11 Map to wait indefinitely on a busy or
/// stalled graphics driver. DO_NOT_WAIT returns DXGI_ERROR_WAS_STILL_DRAWING while the GPU copy
/// is pending; retry briefly, then let the capture worker fail cleanly.
unsafe fn map_staging_read(
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
) -> Result<D3D11_MAPPED_SUBRESOURCE> {
    const DXGI_ERROR_WAS_STILL_DRAWING: u32 = 0x887A000A;
    let started = std::time::Instant::now();
    loop {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        match context.Map(
            texture,
            0,
            D3D11_MAP_READ,
            D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
            Some(&mut mapped),
        ) {
            Ok(()) => return Ok(mapped),
            Err(error)
                if error.code().0 as u32 == DXGI_ERROR_WAS_STILL_DRAWING
                    && started.elapsed() < Duration::from_millis(500) =>
            {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(error) if error.code().0 as u32 == DXGI_ERROR_WAS_STILL_DRAWING => {
                return Err(anyhow!("GPU frame readback did not complete within 500 ms"));
            }
            Err(error) => return Err(error.into()),
        }
    }
}

/// Lightweight adapter listing (no device is created).
pub fn list_adapters() -> Vec<(String, String, u64, bool)> {
    let mut out = Vec::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return out;
        };
        let mut i = 0u32;
        loop {
            let Ok(adapter) = factory.EnumAdapters1(i) else {
                break;
            };
            if let Ok(desc) = adapter.GetDesc1() {
                let end = desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len());
                let name = String::from_utf16_lossy(&desc.Description[..end]);
                let vram = desc.DedicatedVideoMemory as u64 / 1024 / 1024;
                let software = desc.Flags & 2 != 0; // DXGI_ADAPTER_FLAG_SOFTWARE
                let id = format!("{}:{}", desc.AdapterLuid.LowPart, desc.AdapterLuid.HighPart);
                out.push((id, name, vram, software));
            }
            i += 1;
            if i > 32 {
                break;
            }
        }
    }
    out
}

/// Resolve Auto to the DXGI adapter driving the target window's monitor. This keeps
/// WGC readback on the game's display adapter on hybrid-GPU laptops instead of allowing
/// DXGI's default adapter choice to select an unrelated integrated GPU.
pub fn gpu_for_window(gpu: &str, hwnd: Option<HWND>) -> String {
    if !gpu.trim().is_empty() && !gpu.eq_ignore_ascii_case("auto") {
        return gpu.to_string();
    }
    let Some(hwnd) = hwnd else {
        return "Auto".into();
    };

    // In hybrid-GPU systems the monitor may be physically wired to the integrated GPU even
    // while a game renders on the discrete adapter. For automatic game capture, prefer the
    // adapter with substantial dedicated VRAM; an explicit Settings choice still overrides
    // this. Fall back to the monitor-driving adapter on integrated-only systems.
    if let Some((id, name, vram_mb, _)) = list_adapters()
        .into_iter()
        .filter(|(_, _, vram_mb, software)| !software && *vram_mb >= 1024)
        .max_by_key(|(_, _, vram_mb, _)| *vram_mb)
    {
        crate::log::info(format!(
            "Auto GPU selection: preferring high-performance adapter '{name}' ({vram_mb} MiB dedicated VRAM) for replay capture target hwnd={:#x}",
            hwnd.0 as isize
        ));
        return id;
    }

    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if monitor.0.is_null() {
            return "Auto".into();
        }
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return "Auto".into();
        };
        let mut index = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(index) {
            let mut output_index = 0u32;
            while let Ok(output) = adapter.EnumOutputs(output_index) {
                if output
                    .GetDesc()
                    .map(|desc| desc.Monitor == monitor)
                    .unwrap_or(false)
                {
                    if let Ok(desc) = adapter.GetDesc1() {
                        return format!(
                            "{}:{}",
                            desc.AdapterLuid.LowPart, desc.AdapterLuid.HighPart
                        );
                    }
                }
                output_index += 1;
                if output_index > 32 {
                    break;
                }
            }
            index += 1;
            if index > 32 {
                break;
            }
        }
    }
    crate::log::warn("Could not map the target window's monitor to a DXGI adapter; falling back to Auto GPU selection");
    "Auto".into()
}

pub fn find_adapter(gpu: &str) -> Option<IDXGIAdapter1> {
    let want = gpu.trim();
    if want.is_empty() || want.eq_ignore_ascii_case("auto") {
        return None;
    }
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return None;
        };
        let mut i = 0u32;
        let mut best: Option<(u64, IDXGIAdapter1)> = None;
        loop {
            let Ok(adapter) = factory.EnumAdapters1(i) else {
                break;
            };
            let Ok(desc) = adapter.GetDesc1() else {
                i += 1;
                continue;
            };
            let end = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..end]);
            let id = format!("{}:{}", desc.AdapterLuid.LowPart, desc.AdapterLuid.HighPart);
            let software = desc.Flags & 2 != 0;
            if !software && (id.eq_ignore_ascii_case(want) || name.eq_ignore_ascii_case(want)) {
                best = Some((desc.DedicatedVideoMemory as u64, adapter));
                break;
            }
            i += 1;
            if i > 32 {
                break;
            }
        }
        best.map(|(_, a)| a)
    }
}

pub fn create_graphics_device(gpu: &str) -> Result<GraphicsDevice> {
    let adapter = find_adapter(gpu);
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    let mut adapter_name = String::new();
    let mut adapter_id = String::new();
    unsafe {
        let levels = [D3D_FEATURE_LEVEL_11_0];
        let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        if let Some(ref a) = adapter {
            D3D11CreateDevice(
                a,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                flags,
                Some(&levels),
                7,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .or_else(|_| {
                D3D11CreateDevice(
                    a,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    flags,
                    None,
                    7,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            })
            .context("D3D11CreateDevice on selected GPU")?;
            if let Ok(desc) = a.GetDesc1() {
                let end = desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len());
                adapter_name = String::from_utf16_lossy(&desc.Description[..end]);
                adapter_id = format!("{}:{}", desc.AdapterLuid.LowPart, desc.AdapterLuid.HighPart);
            }
        } else {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                flags,
                Some(&levels),
                7,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .or_else(|_| {
                D3D11CreateDevice(
                    None::<&IDXGIAdapter>,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    flags,
                    None,
                    7,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            })
            .context("D3D11CreateDevice")?;
        }
        let device = device.ok_or_else(|| anyhow!("D3D11 device unavailable"))?;
        let context = context.ok_or_else(|| anyhow!("D3D11 context unavailable"))?;
        if adapter.is_none() {
            if let Ok(dxgi_device) = device.cast::<IDXGIDevice>() {
                if let Ok(a) = dxgi_device.GetAdapter() {
                    if let Ok(a1) = a.cast::<windows::Win32::Graphics::Dxgi::IDXGIAdapter1>() {
                        if let Ok(desc) = a1.GetDesc1() {
                            let end = desc
                                .Description
                                .iter()
                                .position(|&c| c == 0)
                                .unwrap_or(desc.Description.len());
                            adapter_name = String::from_utf16_lossy(&desc.Description[..end]);
                            adapter_id = format!(
                                "{}:{}",
                                desc.AdapterLuid.LowPart, desc.AdapterLuid.HighPart
                            );
                        }
                    }
                }
            }
        }
        let dxgi_device: IDXGIDevice = device.cast().context("IDXGIDevice cast")?;
        let inspectable: IInspectable = CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device)
            .context("CreateDirect3D11DeviceFromDXGIDevice")?;
        let winrt: IDirect3DDevice = inspectable.cast().context("IDirect3DDevice cast")?;
        if !adapter_name.is_empty() || !adapter_id.is_empty() {
            crate::log::info(format!(
                "D3D11 device on adapter '{}' (id {adapter_id})",
                adapter_name
            ));
        }
        Ok(GraphicsDevice {
            device,
            context,
            winrt,
        })
    }
}

/// Round a content size up to an even pool size (at least 2x2). Pure so it can be unit-tested.
pub fn pool_size_for(content_w: u32, content_h: u32) -> (u32, u32) {
    ((content_w.max(2) + 1) & !1, (content_h.max(2) + 1) & !1)
}

/// True when a WGC frame sized `frame_w` x `frame_h` matches a pool that is currently sized
/// for `content_w` x `content_h`. Frames from a stale pool (for example one created from the
/// outer window rect before WGC resized to DWM bounds) must be discarded, not returned.
fn wgc_frame_matches_pool(
    pool_size: (u32, u32),
    content_w: u32,
    content_h: u32,
    frame_w: u32,
    frame_h: u32,
) -> bool {
    let desired = pool_size_for(content_w, content_h);
    pool_size == desired && frame_w == desired.0 && frame_h == desired.1
}

/// Keeps the replay worker's COM MTA alive for the lifetime of its WinRT capture objects.
struct WgcComApartment;

impl WgcComApartment {
    fn initialize() -> Result<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_err() {
            return Err(anyhow!(
                "Could not initialise the replay worker's COM MTA for Windows Graphics Capture: {hr:?}"
            ));
        }
        Ok(Self)
    }
}

impl Drop for WgcComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub struct WgcCapture {
    pub device: GraphicsDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    staging: Option<(u32, u32, ID3D11Texture2D)>,
    /// Recycled CPU readback storage. Keeping the previous frame's allocation avoids
    /// allocating several megabytes on every capture tick at high resolutions.
    readback_buffer: Vec<u8>,
    /// Size the current frame pool was created with.
    pool_size: (u32, u32),
    pub width: u32,
    pub height: u32,
    /// The first WGC frame may take a short time to arrive after StartCapture; subsequent
    /// polling is non-blocking so fixed-rate recording can repeat the last good frame.
    has_captured_frame: bool,
    /// Optional output size/scaling applied to every grabbed frame.
    pub output: Option<FrameOutput>,
    /// Must be dropped after the WinRT capture objects above it.
    _com_apartment: WgcComApartment,
}

impl WgcCapture {
    pub fn new(hwnd: isize, width: u32, height: u32, gpu: &str, cursor: bool) -> Result<Self> {
        // This constructor runs on the replay worker, not the UI thread. WinRT interop still
        // requires COM initialisation on that worker; keep the MTA alive until the capture
        // session, frame pool and device have all been released.
        let com_apartment = WgcComApartment::initialize()?;
        crate::log::info("WGC init: replay worker COM MTA ready");
        let device = create_graphics_device(gpu)?;
        crate::log::info("WGC init: D3D11/WinRT device ready");
        unsafe {
            crate::log::info("WGC init: creating GraphicsCaptureItem interop factory");
            let factory: IGraphicsCaptureItemInterop =
                windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                    .context("WGC interop factory")?;
            crate::log::info("WGC init: interop factory ready; creating capture item");
            let item: GraphicsCaptureItem = factory.CreateForWindow(HWND(hwnd as *mut _))?;
            crate::log::info("WGC init: capture item ready; creating frame pool");
            let raw = item.Size()?;
            let size = SizeInt32 {
                Width: raw.Width,
                Height: raw.Height,
            };
            // GraphicsCaptureItem.Size is the actual client content size. Do not
            // enlarge the WGC pool to the outer DWM window rect: that creates a padded
            // first surface and forces an avoidable pool recreation on the first frame.
            let (w, h) = if size.Width > 0 && size.Height > 0 {
                pool_size_for(size.Width as u32, size.Height as u32)
            } else {
                pool_size_for(width, height)
            };
            crate::log::info(format!(
                "WGC init: item content={}x{}, requested rect={}x{}, initial frame pool={}x{}",
                size.Width, size.Height, width, height, w, h
            ));
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &device.winrt,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                SizeInt32 {
                    Width: w as i32,
                    Height: h as i32,
                },
            )?;
            crate::log::info("WGC init: frame pool ready; creating capture session");
            let session = pool.CreateCaptureSession(&item)?;
            crate::log::info("WGC init: capture session ready; starting capture");
            let _ = session.SetIsCursorCaptureEnabled(cursor);
            let _ = session.SetIsBorderRequired(false);
            session.StartCapture()?;
            crate::log::info("WGC init: capture started successfully");
            Ok(Self {
                device,
                pool,
                session,
                staging: None,
                readback_buffer: Vec::new(),
                pool_size: (w, h),
                width: w,
                height: h,
                has_captured_frame: false,
                output: None,
                _com_apartment: com_apartment,
            })
        }
    }

    /// Choose an output size/scaling; `None` keeps the native captured size.
    pub fn set_output(&mut self, output: Option<FrameOutput>) {
        self.output = output;
    }

    /// Recreate the frame pool for a new window content size. Without this the pool keeps its
    /// creation size: when the captured window is resized, WGC frames are delivered at the pool
    /// size (scaled/stale padding for a grown window) until the pool matches the window again.
    /// The capture session stays attached; frames already obtained from the old pool are invalid
    /// after Recreate, so callers must finish copying before calling this.
    fn resize_pool(&mut self, content_w: u32, content_h: u32) -> Result<()> {
        let desired = pool_size_for(content_w, content_h);
        if desired == self.pool_size {
            return Ok(());
        }
        self.pool.Recreate(&self.device.winrt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, SizeInt32 { Width: desired.0 as i32, Height: desired.1 as i32 })
            .context("Windows Graphics Capture frame pool could not be recreated for the new window size")?;
        self.pool_size = desired;
        Ok(())
    }

    pub fn grab(&mut self) -> Result<Frame> {
        unsafe {
            // A frame already queued from an old pool can still carry the old dimensions even
            // after the content size has settled (or after Recreate). Never hand such a stale
            // frame to the encoder: it would trigger an encoder rebuild and replay-ring clear.
            for _ in 0..8 {
                // WGC is update-driven: a window may not produce a new frame on every
                // requested recording tick (for example, a 24 fps video inside a 60 fps
                // recording). Do not wait here for the next compositor update. The recorder
                // repeats its last good frame on a fixed-rate tick when this returns no frame.
                let frame = if self.has_captured_frame {
                    self.pool.TryGetNextFrame().context(
                        "No new frame is currently available from Windows Graphics Capture",
                    )?
                } else {
                    // Give capture startup a bounded opportunity to deliver its first surface.
                    let mut first = None;
                    // Some DWM/WGC targets do not publish their first surface immediately.
                    // Wait up to two seconds, but keep the wait bounded so a broken target
                    // cannot pin the replay worker or make shutdown wait indefinitely.
                    for attempt in 0..200 {
                        if let Ok(frame) = self.pool.TryGetNextFrame() {
                            first = Some(frame);
                            break;
                        }
                        if attempt < 199 {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    }
                    first.ok_or_else(|| {
                        anyhow!("Initial Windows Graphics Capture frame did not arrive")
                    })?
                };
                let content = frame
                    .ContentSize()
                    .ok()
                    .map(|s| SizeInt32 {
                        Width: s.Width,
                        Height: s.Height,
                    })
                    .unwrap_or(SizeInt32 {
                        Width: self.width as i32,
                        Height: self.height as i32,
                    });
                let w = content.Width.max(2) as u32;
                let h = content.Height.max(2) as u32;
                let surface: IDirect3DSurface = frame.Surface()?;
                let access: windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess =
                    surface.cast()?;
                let tex: ID3D11Texture2D = access.GetInterface()?;
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                tex.GetDesc(&mut desc);
                let real_w = if desc.Width > 0 { desc.Width } else { w };
                let real_h = if desc.Height > 0 { desc.Height } else { h };
                if !wgc_frame_matches_pool(self.pool_size, w, h, real_w, real_h) {
                    drop(tex);
                    drop(frame);
                    self.resize_pool(w, h)?;
                    continue;
                }
                let frame_out = self.copy_texture(&tex, real_w, real_h)?;
                drop(tex);
                drop(frame);
                self.width = real_w;
                self.height = real_h;
                self.has_captured_frame = true;
                return Ok(match self.output {
                    Some(out) => out.apply(frame_out),
                    None => frame_out,
                });
            }
            Err(anyhow!(
                "Windows Graphics Capture kept delivering frames with a mismatched size"
            ))
        }
    }

    unsafe fn copy_texture(
        &mut self,
        tex: &ID3D11Texture2D,
        width: u32,
        height: u32,
    ) -> Result<Frame> {
        let need_new = match &self.staging {
            Some((sw, sh, _)) => *sw != width || *sh != height,
            None => true,
        };
        if need_new {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut staging: Option<ID3D11Texture2D> = None;
            self.device
                .device
                .CreateTexture2D(&desc, None, Some(&mut staging))?;
            let staging = staging.ok_or_else(|| anyhow!("Staging texture unavailable"))?;
            self.staging = Some((width, height, staging));
        }
        let (_, _, staging) = self.staging.as_ref().unwrap();
        // The WGC frame texture is already a BGRA texture on the same device, so copy it
        // straight into the staging texture (no intermediate DEFAULT-usage copy texture).
        self.device.context.CopyResource(staging, tex);
        let mapped = map_staging_read(&self.device.context, staging)?;
        let stride = mapped.RowPitch as usize;
        let byte_len = stride
            .checked_mul(height as usize)
            .ok_or_else(|| anyhow!("WGC readback buffer size overflow"))?;
        let mut data = std::mem::take(&mut self.readback_buffer);
        data.resize(byte_len, 0);
        std::ptr::copy_nonoverlapping(mapped.pData as *const u8, data.as_mut_ptr(), byte_len);
        self.device.context.Unmap(staging, 0);
        Ok(Frame {
            width,
            height,
            bgra: data,
            stride,
        })
    }

    /// Return a previously consumed frame allocation to the capture worker for reuse.
    /// The frame is no longer referenced by the encoder when this is called.
    pub fn recycle_frame(&mut self, frame: Frame) {
        if frame.bgra.capacity() >= self.readback_buffer.capacity() {
            self.readback_buffer = frame.bgra;
        }
    }

    pub fn capture_png(&mut self, path: &Path) -> Result<(u32, u32)> {
        let frame = self.grab()?;
        crate::png::encode_png_from_bgra_opaque(
            frame.width,
            frame.height,
            &frame.bgra,
            frame.stride,
            path,
        )?;
        Ok((frame.width, frame.height))
    }
}

impl Drop for WgcCapture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
        self.staging = None;
    }
}

/// DXGI Desktop Duplication of the output containing the chosen monitor point.
pub struct DuplicationCapture {
    pub device: GraphicsDevice,
    duplication: IDXGIOutputDuplication,
    /// The duplicated output, kept so the duplication can be recreated after ACCESS_LOST.
    output: IDXGIOutput1,
    staging: Option<(u32, u32, ID3D11Texture2D)>,
    pub width: u32,
    pub height: u32,
    /// Desktop-space origin of this DXGI output (may be negative on left/upper monitors).
    pub desktop_origin: (i32, i32),
}

/// Releases an acquired Desktop Duplication frame exactly once, on every exit path (success,
/// error, early return or panic). `grab_cropped` previously released only on its happy path, so
/// a failed resource cast leaked the acquired frame and the next AcquireNextFrame failed.
struct FrameGuard<'a> {
    duplication: &'a IDXGIOutputDuplication,
    acquired: bool,
}

impl<'a> FrameGuard<'a> {
    fn new(duplication: &'a IDXGIOutputDuplication) -> Self {
        Self {
            duplication,
            acquired: false,
        }
    }
    fn mark_acquired(&mut self) {
        self.acquired = true;
    }
    fn release(&mut self) {
        if self.acquired {
            self.acquired = false;
            unsafe {
                let _ = self.duplication.ReleaseFrame();
            }
        }
    }
}

impl Drop for FrameGuard<'_> {
    fn drop(&mut self) {
        self.release();
    }
}

impl DuplicationCapture {
    pub fn new(screen_x: i32, screen_y: i32, gpu: &str) -> Result<Self> {
        unsafe {
            let device = create_graphics_device(gpu)?;
            let dxgi_device: IDXGIDevice = device.device.cast()?;
            let adapter: windows::Win32::Graphics::Dxgi::IDXGIAdapter = dxgi_device.GetAdapter()?;
            let first: IDXGIOutput = adapter.EnumOutputs(0)?;
            let mut chosen: Option<IDXGIOutput> = None;
            let mut idx = 0u32;
            while let Ok(o) = adapter.EnumOutputs(idx) {
                if let Ok(d) = o.GetDesc() {
                    if point_in_rect(screen_x, screen_y, &d.DesktopCoordinates) {
                        chosen = Some(o);
                        break;
                    }
                }
                idx += 1;
                if idx > 8 {
                    break;
                }
            }
            let output = chosen.unwrap_or(first);
            let desc: DXGI_OUTPUT_DESC = output.GetDesc()?;
            let output1: IDXGIOutput1 = output.cast()?;
            let duplication = output1.DuplicateOutput(&device.device)?;
            let width =
                (desc.DesktopCoordinates.right - desc.DesktopCoordinates.left).max(2) as u32;
            let height =
                (desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top).max(2) as u32;
            Ok(Self {
                device,
                duplication,
                output: output1,
                staging: None,
                width,
                height,
                desktop_origin: (desc.DesktopCoordinates.left, desc.DesktopCoordinates.top),
            })
        }
    }

    /// Recreate the output duplication after `DXGI_ERROR_ACCESS_LOST` (desktop switch, display
    /// mode change, lock screen / UAC secure desktop). The D3D device and output stay the same.
    fn recreate_duplication(&mut self) -> Result<()> {
        unsafe {
            self.staging = None;
            self.duplication = self
                .output
                .DuplicateOutput(&self.device.device)
                .context("Desktop Duplication could not be recreated after the desktop changed")?;
        }
        Ok(())
    }
    /// Grab the next frame, optionally copying only a crop rectangle (in frame coordinates,
    /// `(x, y, w, h)`) out of the mapped staging texture. The full-desktop CPU frame is never
    /// allocated when a crop is given: only the cropped rows are copied into the output buffer.
    /// The output is tightly packed (`stride = w * 4`) and has even width/height (see
    /// `crop_bounds`).
    pub fn grab_cropped(&mut self, crop: Option<(i32, i32, u32, u32)>) -> Result<Frame> {
        unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            // Bounded wait budget: up to 40 x 50 ms = 2 s for a changed desktop. Only
            // DXGI_ERROR_WAIT_TIMEOUT is retried; anything else is reported or recreated.
            let mut last_err: Option<windows::core::Error> = None;
            let mut acquired = false;
            let mut recreated = false;
            for _ in 0..40 {
                match self
                    .duplication
                    .AcquireNextFrame(50, &mut info, &mut resource)
                {
                    Ok(_) => {
                        acquired = true;
                        break;
                    }
                    Err(e) => {
                        match classify_acquire_error(true, e.code().0 as u32) {
                            ProbeAction::Retry => {
                                last_err = Some(e);
                            }
                            ProbeAction::Recreate if !recreated => {
                                // Desktop switch, mode change or secure desktop: recreate the
                                // duplication once and retry within the same budget.
                                recreated = true;
                                last_err = Some(e);
                                self.recreate_duplication()?;
                            }
                            _ => return Err(anyhow!("Desktop Duplication failed: {e}")),
                        }
                    }
                }
            }
            if !acquired {
                let detail = last_err
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "no frame".into());
                return Err(anyhow!(
                    "Desktop Duplication timed out waiting for a new frame ({detail})"
                ));
            }
            // Release the acquired frame on every path from here on.
            let mut guard = FrameGuard::new(&self.duplication);
            guard.mark_acquired();
            let resource = resource
                .ok_or_else(|| anyhow!("Desktop Duplication returned no frame resource"))?;
            let tex: ID3D11Texture2D = resource.cast()?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            let w = desc.Width.max(2);
            let h = desc.Height.max(2);
            let frame = Self::copy(&self.device, &mut self.staging, tex, w, h, crop);
            guard.release();
            let result = frame?;
            if crop.is_none() {
                self.width = w;
                self.height = h;
            }
            Ok(result)
        }
    }

    unsafe fn copy(
        device: &GraphicsDevice,
        staging: &mut Option<(u32, u32, ID3D11Texture2D)>,
        tex: ID3D11Texture2D,
        width: u32,
        height: u32,
        crop: Option<(i32, i32, u32, u32)>,
    ) -> Result<Frame> {
        let need_new = match staging {
            Some((sw, sh, _)) => *sw != width || *sh != height,
            None => true,
        };
        if need_new {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut st: Option<ID3D11Texture2D> = None;
            device.device.CreateTexture2D(&desc, None, Some(&mut st))?;
            *staging = Some((
                width,
                height,
                st.ok_or_else(|| anyhow!("Staging texture unavailable"))?,
            ));
        }
        let (_, _, st) = staging.as_ref().unwrap();
        device.context.CopyResource(st, &tex);
        let mapped = map_staging_read(&device.context, st)?;
        let pitch = mapped.RowPitch as usize;
        let result = if let Some((cx, cy, cw, ch)) = crop {
            match crop_bounds(width, height, cx, cy, cw, ch) {
                None => Err(anyhow!("Crop rectangle is outside the duplicated frame")),
                Some((x, y, cw, ch)) => {
                    let row = cw as usize * 4;
                    let ch = ch as usize;
                    let mut data = vec![0u8; row * ch];
                    let base = mapped.pData as *const u8;
                    for yy in 0..ch {
                        let src = base.add((y + yy) * pitch + x * 4);
                        let dst = data.as_mut_ptr().add(yy * row);
                        std::ptr::copy_nonoverlapping(src, dst, row);
                    }
                    Ok(Frame {
                        width: cw,
                        height: ch as u32,
                        bgra: data,
                        stride: row,
                    })
                }
            }
        } else {
            let stride = pitch;
            let mut data = vec![0u8; stride * height as usize];
            std::ptr::copy_nonoverlapping(mapped.pData as *const u8, data.as_mut_ptr(), data.len());
            Ok(Frame {
                width,
                height,
                bgra: data,
                stride,
            })
        };
        device.context.Unmap(st, 0);
        result
    }
    /// Save only the requested window rectangle from this duplicated output.
    pub fn capture_png_cropped(
        &mut self,
        path: &Path,
        crop: (i32, i32, u32, u32),
    ) -> Result<(u32, u32)> {
        let frame = self.grab_cropped(Some(crop))?;
        crate::png::encode_png_from_bgra_opaque(
            frame.width,
            frame.height,
            &frame.bgra,
            frame.stride,
            path,
        )?;
        Ok((frame.width, frame.height))
    }
}

fn point_in_rect(x: i32, y: i32, r: &RECT) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// GDI desktop capture fallback. Captures the primary display (or a rectangle within it).
pub fn gdi_capture(screen_w: i32, screen_h: i32, origin_x: i32, origin_y: i32) -> Result<Frame> {
    unsafe {
        let sw = if screen_w > 0 {
            screen_w
        } else {
            GetSystemMetrics(SM_CXSCREEN).max(640)
        };
        let sh = if screen_h > 0 {
            screen_h
        } else {
            GetSystemMetrics(SM_CYSCREEN).max(360)
        };
        // GetDC(NULL) uses virtual-desktop screen coordinates; negative origins are valid
        // for monitors positioned left of or above the primary display.
        let src_x = origin_x;
        let src_y = origin_y;
        let src_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(Some(src_dc));
        let bmp = CreateCompatibleBitmap(src_dc, sw, sh);
        let old = SelectObject(mem_dc, bmp.into());
        BitBlt(mem_dc, 0, 0, sw, sh, Some(src_dc), src_x, src_y, SRCCOPY)?;
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: sw,
                biHeight: -sh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let stride = sw as usize * 4;
        let mut data = vec![0u8; stride * sh as usize];
        let lines = GetDIBits(
            mem_dc,
            bmp,
            0,
            sh as u32,
            Some(data.as_mut_ptr() as *mut _),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        SelectObject(mem_dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem_dc);
        ReleaseDC(None, src_dc);
        if lines == 0 {
            return Err(anyhow!("GetDIBits returned no scanlines"));
        }
        Ok(Frame {
            width: sw as u32,
            height: sh as u32,
            bgra: data,
            stride,
        })
    }
}

struct StopToken(Arc<AtomicBool>);
impl StopToken {
    fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub struct RecorderControl {
    stop: StopToken,
    pub thread: Option<std::thread::JoinHandle<Result<()>>>,
}

impl RecorderControl {
    // NOTE: checking `stop` here would make the engine stop a clip the instant a second press
    // requests early stop, before the worker had a chance to flush and finalize the MP4.
    pub fn is_running(&self) -> bool {
        self.thread
            .as_ref()
            .map(|t| !t.is_finished())
            .unwrap_or(false)
    }
    pub fn request_stop(&mut self) {
        self.stop.stop();
    }
    pub fn join(&mut self) -> Result<()> {
        self.stop.stop();
        if let Some(t) = self.thread.take() {
            return match t.join() {
                Ok(result) => result,
                Err(_) => Err(anyhow!("Recording thread panicked")),
            };
        }
        Ok(())
    }
}

/// Handle used by the rolling replay worker to grab frames from the same capture chain as clips
/// (WGC -> Desktop Duplication -> GDI), without running the encoder.
pub struct ReplayCapture {
    rect: RECT,
    w: u32,
    h: u32,
    wgc: Option<WgcCapture>,
    dup: Option<DuplicationCapture>,
    /// Origin of the monitor duplicated by `dup` (for cropping full-desktop frames).
    dup_origin: (i32, i32),
    use_gdi: bool,
    /// Optional output size/scaling applied to every grabbed frame.
    output: Option<FrameOutput>,
}

impl ReplayCapture {
    /// Construct for a screen-space rectangle (window rect) with cropping for duplication frames.
    pub fn new_rect(
        hwnd: Option<HWND>,
        rect: RECT,
        gpu: &str,
        cursor: bool,
        prefer_wgc: bool,
    ) -> Self {
        let w = (rect.right - rect.left).max(2) as u32;
        let h = (rect.bottom - rect.top).max(2) as u32;
        // Prefer WGC when requested and avoid creating a Desktop Duplication device
        // alongside it. Initialising both paths needlessly exercises two DXGI capture
        // stacks and can trigger driver stalls on hybrid-GPU systems.
        crate::log::info(format!(
            "Capture init: backend preference={}, target={w}x{h}, hwnd_present={}, gpu={}",
            if prefer_wgc { "WGC" } else { "DXGI" },
            hwnd.is_some(),
            if gpu.trim().is_empty() { "Auto" } else { gpu }
        ));
        let wgc = if prefer_wgc {
            match hwnd {
                Some(hw) => match WgcCapture::new(hw.0 as isize, w, h, gpu, cursor) {
                    Ok(capture) => {
                        crate::log::info("Capture init: WGC backend ready");
                        Some(capture)
                    }
                    Err(error) => {
                        crate::log::info(format!(
                            "Capture init: WGC backend unavailable; trying fallback: {error:#}"
                        ));
                        None
                    }
                },
                None => {
                    crate::log::info(
                        "Capture init: WGC skipped because the target has no window handle",
                    );
                    None
                }
            }
        } else {
            None
        };
        let dup = if wgc.is_none() {
            crate::log::info("Capture init: attempting DXGI Desktop Duplication fallback");
            match DuplicationCapture::new(rect.left, rect.top, gpu) {
                Ok(capture) => {
                    crate::log::info("Capture init: DXGI Desktop Duplication ready");
                    Some(capture)
                }
                Err(error) => {
                    crate::log::info(format!(
                        "Capture init: DXGI Desktop Duplication unavailable: {error:#}"
                    ));
                    None
                }
            }
        } else {
            None
        };
        let dup_origin = dup
            .as_ref()
            .map(|d| d.desktop_origin)
            .unwrap_or((rect.left, rect.top));
        Self {
            rect,
            w,
            h,
            wgc,
            dup,
            dup_origin,
            use_gdi: false,
            output: None,
        }
    }
    pub fn start(&mut self) -> Result<()> {
        if self.wgc.is_some() || self.dup.is_some() {
            crate::log::info(format!(
                "Capture init: selected backend={}",
                if self.wgc.is_some() {
                    "WGC"
                } else {
                    "DXGI Desktop Duplication"
                }
            ));
            return Ok(());
        }
        crate::log::info(
            "Capture init: hardware capture backends unavailable; selecting GDI fallback",
        );
        self.use_gdi = true;
        Ok(())
    }
    /// Choose an output size/scaling; `None` keeps the native captured size.
    pub fn set_output(&mut self, output: Option<FrameOutput>) {
        self.output = output;
        if let Some(w) = self.wgc.as_mut() {
            w.set_output(output);
        }
    }
    fn scaled(&self, frame: Frame) -> Frame {
        match self.output {
            Some(out) => out.apply(frame),
            None => frame,
        }
    }
    /// Recycle a consumed WGC frame so the next readback can reuse its BGRA allocation.
    pub fn recycle_frame(&mut self, frame: Frame) {
        if let Some(wgc) = self.wgc.as_mut() {
            wgc.recycle_frame(frame);
        }
    }

    /// Return the D3D11 device used by the active capture backend. Replay's hardware encoder
    /// uses this exact device through MF's DXGI device manager to keep capture and encode on
    /// the same adapter on hybrid-GPU systems.
    pub fn d3d_device(&self) -> Option<ID3D11Device> {
        self.wgc
            .as_ref()
            .map(|capture| capture.device.device.clone())
            .or_else(|| {
                self.dup
                    .as_ref()
                    .map(|capture| capture.device.device.clone())
            })
    }

    pub fn grab(&mut self) -> Result<Frame> {
        // WGC applies the output scaling itself (set_output was forwarded above).
        if let Some(c) = self.wgc.as_mut() {
            // Do not fall through to Desktop Duplication just because WGC has no *new* frame:
            // that fallback can wait hundreds of milliseconds and defeat the fixed FPS clock.
            // The replay worker keeps and repeats its last successful WGC frame instead.
            return c.grab();
        }
        if let Some(d) = self.dup.as_mut() {
            // Crop straight out of the mapped staging texture: only the window-sized region is
            // copied to the CPU (no full-desktop BGRA allocation per frame).
            let crop = (
                self.rect.left - self.dup_origin.0,
                self.rect.top - self.dup_origin.1,
                self.w,
                self.h,
            );
            if let Ok(frame) = d.grab_cropped(Some(crop)) {
                return Ok(self.scaled(frame));
            }
        }
        let frame = gdi_capture(self.w as i32, self.h as i32, self.rect.left, self.rect.top)?;
        Ok(self.scaled(frame))
    }
}

/// Intersect the crop rectangle `[cx, cx + cw) x [cy, cy + ch)` with the source frame
/// `[0, src_w) x [0, src_h)` and round the intersection size down to even dimensions (required by
/// the JPEG/H.264 paths). Negative origins (a window partly off the left/top of the duplicated
/// output) shrink the intersection from the left/top instead of extending the right/bottom edge.
/// Returns `None` if the intersection is smaller than 2x2. Pure so it can be unit-tested.
fn crop_bounds(
    src_w: u32,
    src_h: u32,
    cx: i32,
    cy: i32,
    cw: u32,
    ch: u32,
) -> Option<(usize, usize, u32, u32)> {
    let sw = src_w as i64;
    let sh = src_h as i64;
    let left = (cx as i64).max(0);
    let top = (cy as i64).max(0);
    let right = ((cx as i64) + cw as i64).min(sw);
    let bottom = ((cy as i64) + ch as i64).min(sh);
    let w = (right - left).max(0) & !1;
    let h = (bottom - top).max(0) & !1;
    if w < 2 || h < 2 {
        return None;
    }
    Some((left as usize, top as usize, w as u32, h as u32))
}

/// Outcome of one Desktop Duplication `AcquireNextFrame` attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeAction {
    GotFrame,
    Retry,
    Recreate,
    Fatal,
}

/// Classify a Desktop Duplication `AcquireNextFrame` result. Only `DXGI_ERROR_WAIT_TIMEOUT` is
/// retried; `DXGI_ERROR_ACCESS_LOST` asks the caller to recreate the duplication (desktop switch,
/// mode change, lock screen / UAC secure desktop); any other error is fatal and reported as-is.
/// `is_err` is whether the call failed at all; `hresult` its HRESULT (as u32) in that case.
pub fn classify_acquire_error(is_err: bool, hresult: u32) -> ProbeAction {
    if !is_err {
        return ProbeAction::GotFrame;
    }
    match hresult {
        0x887A0027 => ProbeAction::Retry,    // DXGI_ERROR_WAIT_TIMEOUT
        0x887A0026 => ProbeAction::Recreate, // DXGI_ERROR_ACCESS_LOST
        _ => ProbeAction::Fatal,
    }
}

pub struct RecorderConfig {
    pub hwnd: isize,
    pub rect: RECT,
    pub out_path: std::path::PathBuf,
    pub duration: f64,
    /// Frame rate setting. `Unlimited` captures back to back and lets the encoder time
    /// frames from the capture clock (no fixed pacing).
    pub fps: crate::capture_mode::FpsSetting,
    pub bitrate_bps: u32,
    /// Output size/scaling applied to every captured frame (None: native, no scaling).
    pub output: Option<FrameOutput>,
    pub gpu: String,
    pub cursor: bool,
    pub prefer_wgc: bool,
    pub prefer_h264: bool,
    pub audio: Arc<std::sync::Mutex<crate::audio::AudioPipe>>,
    /// Filled by the encoder when a recording stops early for an external reason (disk full).
    pub stop_note: Arc<std::sync::Mutex<Option<String>>>,
}

/// Start a time-bounded recording to MP4 (H.264/HEVC via Media Foundation Sink Writer).
/// Returns an error (instead of panicking) if the capture worker thread cannot be created.
pub fn start_recording(cfg: RecorderConfig) -> Result<RecorderControl> {
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let handle = std::thread::Builder::new()
        .name("clipvault-capture".into())
        .stack_size(24 * 1024 * 1024)
        .spawn(move || record_thread(cfg, stop2))
        .context("Could not start the capture worker thread")?;
    Ok(RecorderControl {
        stop: StopToken(stop),
        thread: Some(handle),
    })
}

fn record_thread(cfg: RecorderConfig, stop: Arc<AtomicBool>) -> Result<()> {
    let mut last_error: Option<String> = None;
    let w = (cfg.rect.right - cfg.rect.left).max(2);
    let h = (cfg.rect.bottom - cfg.rect.top).max(2);
    let fps_label = match cfg.fps {
        crate::capture_mode::FpsSetting::Fixed(n) => format!("{n} fps"),
        crate::capture_mode::FpsSetting::Unlimited => "Unlimited fps".to_string(),
    };
    if cfg.prefer_wgc && cfg.hwnd != 0 {
        match WgcCapture::new(cfg.hwnd, w as u32, h as u32, &cfg.gpu, cfg.cursor) {
            Ok(mut cap) => {
                cap.set_output(cfg.output);
                crate::log::info(format!(
                    "Recording started with Windows Graphics Capture ({}x{}, {}, {} bps)",
                    w, h, fps_label, cfg.bitrate_bps
                ));
                match run_encoder(&cfg, stop.clone(), w, h, cfg.prefer_h264, &mut || {
                    cap.grab()
                }) {
                    Ok(()) => return Ok(()),
                    Err(e) => {
                        crate::log::info(format!(
                            "WGC capture/encode unavailable; trying fallbacks: {e}"
                        ));
                        last_error = Some(format!("WGC encode failed: {e}"));
                    }
                }
            }
            Err(e) => {
                crate::log::info(format!("WGC unavailable, falling back: {e}"));
                last_error = Some(format!("WGC unavailable: {e}"));
            }
        }
    }
    if stop.load(Ordering::Relaxed) {
        return Err(anyhow!(
            last_error.unwrap_or_else(|| "Recording cancelled".into())
        ));
    }
    match DuplicationCapture::new(cfg.rect.left, cfg.rect.top, &cfg.gpu) {
        Ok(mut dup) => {
            crate::log::info("Recording started with DXGI Desktop Duplication");
            // Copy only the target rectangle (in the duplicated output's frame coordinates)
            // out of the mapped staging texture instead of the whole desktop.
            let crop = (
                cfg.rect.left - dup.desktop_origin.0,
                cfg.rect.top - dup.desktop_origin.1,
                w.max(2) as u32,
                h.max(2) as u32,
            );
            let output = cfg.output;
            match run_encoder(&cfg, stop.clone(), w, h, cfg.prefer_h264, &mut || {
                let frame = dup.grab_cropped(Some(crop))?;
                Ok(match output {
                    Some(out) => out.apply(frame),
                    None => frame,
                })
            }) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    crate::log::info(format!(
                        "Desktop Duplication capture/encode unavailable; trying GDI: {e}"
                    ));
                    last_error = Some(format!("Desktop Duplication failed: {e}"));
                }
            }
        }
        Err(e) => {
            crate::log::info(format!(
                "Desktop Duplication unavailable, falling back to GDI: {e}"
            ));
            last_error = Some(format!("Desktop Duplication unavailable: {e}"));
        }
    }
    if stop.load(Ordering::Relaxed) {
        return Err(anyhow!(
            last_error.unwrap_or_else(|| "Recording cancelled".into())
        ));
    }
    crate::log::warn("Recording started with the GDI fallback capture");
    let output = cfg.output;
    let gdi_result = run_encoder(&cfg, stop.clone(), w, h, cfg.prefer_h264, &mut || {
        let frame = gdi_capture(w, h, cfg.rect.left, cfg.rect.top)?;
        Ok(match output {
            Some(out) => out.apply(frame),
            None => frame,
        })
    });

    match gdi_result {
        Ok(()) => Ok(()),
        Err(e) => {
            let msg = format!("{}{}", last_error.map(|x| x + "; ").unwrap_or_default(), e);
            crate::log::error(format!("Recording failed: {msg}"));
            Err(anyhow!(msg))
        }
    }
}

fn run_encoder<F>(
    cfg: &RecorderConfig,
    stop: Arc<AtomicBool>,
    w: i32,
    h: i32,
    prefer_h264: bool,
    grab: &mut F,
) -> Result<()>
where
    F: FnMut() -> Result<Frame>,
{
    crate::encoder::record_to_mp4(
        &cfg.out_path,
        cfg.duration,
        cfg.fps,
        cfg.bitrate_bps.max(1_000_000),
        prefer_h264,
        stop,
        cfg.audio.clone(),
        w.max(2) as u32,
        h.max(2) as u32,
        &cfg.stop_note,
        grab,
    )
}

/// Writes a single PNG screenshot using the best available engine.
pub fn write_screenshot(
    out_path: &Path,
    window: Option<&HWND>,
    rect: RECT,
    gpu: &str,
    cursor: bool,
    wgc: bool,
) -> Result<(u32, u32, &'static str)> {
    let w = (rect.right - rect.left).max(2) as u32;
    let h = (rect.bottom - rect.top).max(2) as u32;
    if wgc {
        if let Some(hwnd) = window {
            match WgcCapture::new(hwnd.0 as isize, w, h, gpu, cursor) {
                Ok(mut cap) => match cap.capture_png(out_path) {
                    Ok((a, b)) => return Ok((a, b, "Windows Graphics Capture")),
                    Err(e) => crate::log::warn(format!(
                        "Screenshot: Windows Graphics Capture failed, trying next engine: {e:#}"
                    )),
                },
                Err(e) => crate::log::info(format!(
                    "Screenshot: Windows Graphics Capture unavailable: {e:#}"
                )),
            }
        }
    }
    match DuplicationCapture::new(rect.left, rect.top, gpu) {
        Ok(mut dup) => {
            let crop = (
                rect.left - dup.desktop_origin.0,
                rect.top - dup.desktop_origin.1,
                w,
                h,
            );
            match dup.capture_png_cropped(out_path, crop) {
                Ok((a, b)) => return Ok((a, b, "DXGI Desktop Duplication")),
                Err(e) => crate::log::info(format!(
                    "Screenshot: Desktop Duplication unavailable; falling back to GDI: {e:#}"
                )),
            }
        }
        Err(e) => crate::log::info(format!(
            "Screenshot: Desktop Duplication unavailable; falling back to GDI: {e:#}"
        )),
    }
    let frame = gdi_capture(w as i32, h as i32, rect.left, rect.top)?;
    crate::png::encode_png_from_bgra_opaque(
        frame.width,
        frame.height,
        &frame.bgra,
        frame.stride,
        out_path,
    )?;
    Ok((frame.width, frame.height, "GDI fallback"))
}

pub fn write_gdi_screenshot(out_path: &Path, w: i32, h: i32, x: i32, y: i32) -> Result<(u32, u32)> {
    let frame = gdi_capture(w, h, x, y)?;
    crate::png::encode_png_from_bgra_opaque(
        frame.width,
        frame.height,
        &frame.bgra,
        frame.stride,
        out_path,
    )?;
    Ok((frame.width, frame.height))
}

#[cfg(test)]
mod tests {
    use super::{classify_acquire_error, crop_bounds, Frame, FrameOutput, ProbeAction};

    #[test]
    fn frame_output_pads_odd_native_dimensions_to_even() {
        let mode = crate::capture_mode::ModeConfig {
            fps: crate::capture_mode::FpsSetting::Fixed(15),
            resolution: crate::capture_mode::Resolution::Native,
            scaling: crate::capture_mode::Scaling::Native,
            bitrate_mode: crate::capture_mode::BitrateMode::Recommended,
            custom_bitrate_mbps: 12,
        };
        let src = Frame {
            width: 321,
            height: 241,
            bgra: vec![7u8; 321 * 241 * 4],
            stride: 321 * 4,
        };
        let out = FrameOutput {
            width: 322,
            height: 242,
            mode,
        }
        .apply(src);
        assert_eq!((out.width, out.height), (322, 242));
        assert_eq!(out.stride, 322 * 4);
        assert_eq!(&out.bgra[..4], &[7, 7, 7, 7]);
        // Right/bottom padding is black and the output buffer matches the aligned size.
        assert_eq!(&out.bgra[321 * 4..322 * 4], &[0, 0, 0, 0]);
        assert_eq!(out.bgra.len(), 322 * 242 * 4);
    }

    #[test]
    fn crop_bounds_rounds_to_even_and_clamps() {
        assert_eq!(
            crop_bounds(1920, 1080, 10, 20, 800, 600),
            Some((10, 20, 800, 600))
        );
        assert_eq!(
            crop_bounds(1920, 1080, 10, 20, 801, 601),
            Some((10, 20, 800, 600))
        );
        // Crop extending past the right/bottom edge is clamped to the source.
        assert_eq!(
            crop_bounds(1920, 1080, 1900, 1070, 100, 100),
            Some((1900, 1070, 20, 10))
        );
        // Negative origin: the rectangle [cx, cx + cw) intersects the source => width is
        // cw + cx (95 -> 94 even), NOT the full requested 100 (the old clamp-to-zero bug).
        assert_eq!(
            crop_bounds(1920, 1080, -5, -5, 100, 100),
            Some((0, 0, 94, 94))
        );
        // Anchored on the right/bottom edge with a negative origin: full source retained.
        assert_eq!(
            crop_bounds(1920, 1080, -100, -50, 2020, 1130),
            Some((0, 0, 1920, 1080))
        );
        // Spanning the whole left edge to the middle of the source.
        assert_eq!(
            crop_bounds(1000, 800, -200, -100, 700, 500),
            Some((0, 0, 500, 400))
        );
        // Odd intersection width rounds down after intersection (97 -> 96).
        assert_eq!(
            crop_bounds(1920, 1080, -3, 0, 100, 100),
            Some((0, 0, 96, 100))
        );
        // Outside the source or degenerate: no frame.
        assert_eq!(crop_bounds(1920, 1080, 1920, 0, 100, 100), None);
        assert_eq!(crop_bounds(1920, 1080, 0, 0, 1, 100), None);
        assert_eq!(crop_bounds(1920, 1080, -100, 0, 100, 100), None);
        assert_eq!(crop_bounds(1920, 1080, 0, -50, 100, 50), None);
        assert_eq!(crop_bounds(1920, 1080, 0, 0, 0, 100), None);
        assert_eq!(crop_bounds(1920, 1080, i32::MIN, i32::MIN, 100, 100), None);
        // Overflowing right/bottom edge is clamped with i64 arithmetic instead of wrapping.
        assert_eq!(crop_bounds(1920, 1080, i32::MAX, 0, u32::MAX, 100), None);
        assert_eq!(
            crop_bounds(1920, 1080, 1900, 0, u32::MAX, 100),
            Some((1900, 0, 20, 100))
        );
    }

    #[test]
    fn acquire_errors_classify_timeout_access_lost_and_fatal() {
        // DXGI_ERROR_WAIT_TIMEOUT = 0x887A0027
        assert_eq!(classify_acquire_error(true, 0x887A0027), ProbeAction::Retry);
        // DXGI_ERROR_ACCESS_LOST = 0x887A0026 -> recreate the duplication
        assert_eq!(
            classify_acquire_error(true, 0x887A0026),
            ProbeAction::Recreate
        );
        // DXGI_ERROR_DEVICE_REMOVED = 0x887A0005 / RESET 0x887A0007 / INVALID_CALL 0x887A0001 -> fatal
        assert_eq!(classify_acquire_error(true, 0x887A0005), ProbeAction::Fatal);
        assert_eq!(classify_acquire_error(true, 0x887A0007), ProbeAction::Fatal);
        assert_eq!(classify_acquire_error(true, 0x887A0001), ProbeAction::Fatal);
        // Any other error is fatal rather than silently treated as a timeout.
        assert_eq!(classify_acquire_error(true, 0x80004005), ProbeAction::Fatal);
        // HRESULT is only inspected for failures; a success never retries.
        assert_eq!(
            classify_acquire_error(false, 0x887A0027),
            ProbeAction::GotFrame
        );
    }

    #[test]
    fn wgc_pool_size_tracks_content_size_and_stays_even() {
        assert_eq!(super::pool_size_for(1280, 720), (1280, 720));
        assert_eq!(super::pool_size_for(1281, 721), (1282, 722));
        assert_eq!(super::pool_size_for(0, 0), (2, 2));
        assert_eq!(super::pool_size_for(1, 1), (2, 2));
        assert_eq!(super::pool_size_for(1920, 1080), (1920, 1080));
        assert_eq!(super::pool_size_for(3840, 2160), (3840, 2160));
    }

    #[test]
    fn wgc_discards_frames_from_a_stale_pool_or_wrong_content_size() {
        // Matching content size and pool/frame dimensions are accepted.
        assert!(super::wgc_frame_matches_pool(
            (1920, 1032),
            1920,
            1032,
            1920,
            1032
        ));
        // A stale pool created from outer GetWindowRect dimensions (includes DWM borders)
        // must be rejected so the capture resizes the pool instead of returning it.
        assert!(!super::wgc_frame_matches_pool(
            (1936, 1048),
            1920,
            1032,
            1936,
            1048
        ));
        // Even after the pool was resized, a stale queued frame at the old texture size is
        // rejected until a frame matching the new pool dimensions arrives.
        assert!(!super::wgc_frame_matches_pool(
            (1920, 1032),
            1920,
            1032,
            1936,
            1048
        ));
        // Odd content sizes round up to the even pool size; the delivered frame must use it.
        assert!(super::wgc_frame_matches_pool(
            (1920, 1032),
            1919,
            1031,
            1920,
            1032
        ));
        assert!(!super::wgc_frame_matches_pool(
            (1920, 1032),
            1919,
            1031,
            1919,
            1031
        ));
    }
}
