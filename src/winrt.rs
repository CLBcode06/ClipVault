//! WinRT Graphics Capture programmatic-access probe.
//! Windows 11 requires an app to be granted *Programmatic* capture access (a package/permission
//! concept) for unattended Graphics Capture. We expose a candidate's capability without
//! blocking startup; the capture layer itself gracefully falls back to DXGI / GDI where WGC is
//! unavailable or not yet granted.
#[derive(Clone, Debug, Default)]
pub struct CaptureAccess {
    pub available: bool,
    pub status: String,
    pub checked: bool,
}

pub fn probe_capture_access() -> CaptureAccess {
    let mut out = CaptureAccess {
        checked: true,
        ..CaptureAccess::default()
    };
    // GraphicsCaptureSession::IsSupported() is the portable capability query on Windows 10 2004+.
    match windows::Graphics::Capture::GraphicsCaptureSession::IsSupported() {
        Ok(true) => {
            out.available = true;
            out.status = "Windows Graphics Capture is supported on this system. If Windows asks for recording permission, allow it once.".into();
        }
        Ok(false) => {
            out.status =
                "Graphics Capture is not supported; ClipVault will use DXGI/GDI capture.".into();
        }
        Err(_) => {
            out.status = "Graphics Capture support could not be queried; other capture engines will be used.".into();
        }
    }
    out
}
