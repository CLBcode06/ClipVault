//! Fast WIC JPEG encoding/decoding for the rolling replay buffer. Buffered frames are stored as
//! compressed JPEG bytes instead of raw BGRA so the replay buffer uses tens of megabytes rather
//! than gigabytes of RAM; frames are decoded back to BGRA when a clip is saved.
use anyhow::{anyhow, Result};
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR,
    GUID_WICPixelFormat32bppBGR, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapEncoderNoCache, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::{
    CoCreateInstance, IStream, CLSCTX_INPROC_SERVER, STREAM_SEEK_SET,
};

fn factory() -> Result<IWICImagingFactory> {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| anyhow!("WIC factory: {e}"))
    }
}

/// Encode a BGRA frame into JPEG bytes using WIC.
#[allow(dead_code)] // Compatibility wrapper for tests and external module callers.
pub fn encode_jpeg(width: u32, height: u32, bgra: &[u8], stride: usize) -> Result<Vec<u8>> {
    let mut scratch = Vec::new();
    encode_jpeg_with_scratch(width, height, bgra, stride, &mut scratch)
}

/// Encode using caller-owned BGRA-to-BGR scratch storage. The scratch allocation is retained
/// between frames, avoiding a full-frame RGB allocation on every replay-buffer push.
#[allow(dead_code)] // Compatibility wrapper; the replay hot path uses the reusable-output variant.
pub fn encode_jpeg_with_scratch(
    width: u32,
    height: u32,
    bgra: &[u8],
    stride: usize,
    rgb: &mut Vec<u8>,
) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    encode_jpeg_with_scratch_into(width, height, bgra, stride, rgb, &mut output)?;
    Ok(output)
}

/// Encode into caller-owned RGB and JPEG buffers. ReplayBuffer recycles the compressed output
/// vector after evicting old frames, avoiding a fresh compressed-frame allocation every tick.
pub fn encode_jpeg_with_scratch_into(
    width: u32,
    height: u32,
    bgra: &[u8],
    stride: usize,
    rgb: &mut Vec<u8>,
    bytes: &mut Vec<u8>,
) -> Result<()> {
    let min_stride = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| anyhow!("JPEG frame dimensions overflow"))?;
    let required = stride
        .checked_mul(height as usize)
        .ok_or_else(|| anyhow!("JPEG frame dimensions overflow"))?;
    if width == 0 || height == 0 || stride < min_stride || bgra.len() < required {
        return Err(anyhow!("Invalid frame for JPEG"));
    }
    unsafe {
        let f = factory()?;
        let stream: IStream = CreateStreamOnHGlobal(HGLOBAL::default(), true)
            .map_err(|e| anyhow!("JPEG memory stream: {e}"))?;
        let encoder = f.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame_opt = None;
        let mut bag = None;
        encoder.CreateNewFrame(&mut frame_opt, &mut bag)?;
        let frame = frame_opt.ok_or_else(|| anyhow!("WIC CreateNewFrame returned no frame"))?;
        frame.Initialize(None)?;
        frame.SetSize(width, height)?;
        let mut fmt = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut fmt)?;
        // WIC JPEG wants tightly packed 24bpp BGR rows.
        let row_rgb = (width as usize)
            .checked_mul(3)
            .ok_or_else(|| anyhow!("JPEG frame dimensions overflow"))?;
        let rgb_len = row_rgb
            .checked_mul(height as usize)
            .ok_or_else(|| anyhow!("JPEG frame dimensions overflow"))?;
        rgb.clear();
        rgb.resize(rgb_len, 0);
        for y in 0..height as usize {
            let src = y * stride;
            let dst = y * row_rgb;
            for x in 0..width as usize {
                let p = src + x * 4;
                rgb[dst + x * 3] = bgra[p];
                rgb[dst + x * 3 + 1] = bgra[p + 1];
                rgb[dst + x * 3 + 2] = bgra[p + 2];
            }
        }
        frame.WritePixels(height, width * 3, rgb.as_slice())?;
        frame.Commit()?;
        encoder.Commit()?;
        // Read the in-memory JPEG stream back out from position 0.
        let _ = stream.Seek(0, STREAM_SEEK_SET, None);
        bytes.clear();
        let estimate = width as usize * height as usize / 8 + 1024;
        if bytes.capacity() < estimate {
            bytes.reserve(estimate);
        }
        let mut buf = [0u8; 64 * 1024];
        loop {
            let mut read = 0u32;
            let hr = stream.Read(
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                buf.len() as u32,
                Some(&mut read),
            );
            if hr.is_err() {
                return Err(anyhow!("Reading JPEG stream failed: {hr:?}"));
            }
            if read == 0 {
                break;
            }
            bytes.extend_from_slice(&buf[..read as usize]);
            if bytes.len() > 64 * 1024 * 1024 {
                return Err(anyhow!("JPEG stream unexpectedly large"));
            }
        }
        if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
            return Err(anyhow!("WIC JPEG data has no SOI marker"));
        }
        Ok(())
    }
}

/// Decode JPEG bytes into a tightly packed BGRA buffer (stride = width * 4).
pub fn decode_jpeg(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    if bytes.is_empty() {
        return Err(anyhow!("Empty JPEG"));
    }
    unsafe {
        let f = factory()?;
        let stream = windows::Win32::UI::Shell::SHCreateMemStream(Some(bytes))
            .ok_or_else(|| anyhow!("JPEG mem stream failed"))?;
        let decoder =
            f.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 {
            return Err(anyhow!("JPEG has zero size"));
        }
        let converter = f.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppBGR,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let stride = w * 4;
        let mut pixels = vec![0u8; stride as usize * h as usize];
        converter.CopyPixels(std::ptr::null(), stride, &mut pixels)?;
        Ok((w, h, pixels))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn jpeg_round_trip() {
        let (w, h) = (320u32, 200u32);
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let p = (y * w as usize + x) * 4;
                bgra[p] = (x % 256) as u8;
                bgra[p + 1] = (y % 256) as u8;
                bgra[p + 2] = ((x + y) % 256) as u8;
                bgra[p + 3] = 255;
            }
        }
        let t0 = std::time::Instant::now();
        let mut rgb_scratch = Vec::new();
        let jpeg = super::encode_jpeg_with_scratch(w, h, &bgra, (w * 4) as usize, &mut rgb_scratch)
            .expect("encode");
        let enc_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let scratch_capacity = rgb_scratch.capacity();
        let _second =
            super::encode_jpeg_with_scratch(w, h, &bgra, (w * 4) as usize, &mut rgb_scratch)
                .expect("encode with reused scratch");
        assert_eq!(rgb_scratch.capacity(), scratch_capacity);
        assert!(jpeg.len() > 100);
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        let t1 = std::time::Instant::now();
        let (dw, dh, decoded) = super::decode_jpeg(&jpeg).expect("decode");
        let dec_ms = t1.elapsed().as_secs_f64() * 1000.0;
        assert_eq!((dw, dh), (w, h));
        assert_eq!(decoded.len(), bgra.len());
        // JPEG is lossy, so just check the average per-channel error is small.
        let mut err: u64 = 0;
        for (a, b) in bgra
            .as_chunks::<4>()
            .0
            .iter()
            .zip(decoded.as_chunks::<4>().0.iter())
        {
            for c in 0..3 {
                err += (a[c] as i32 - b[c] as i32).unsigned_abs() as u64;
            }
        }
        let mean = err as f64 / (w as f64 * h as f64 * 3.0);
        eprintln!(
            "jpeg test: {} bytes, encode {:.1}ms decode {:.1}ms mean_err {:.2}",
            jpeg.len(),
            enc_ms,
            dec_ms,
            mean
        );
        assert!(mean < 12.0, "JPEG round-trip error too high: {mean}");
    }
}
