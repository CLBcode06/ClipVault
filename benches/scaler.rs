//! Reproducible CPU scaler benchmark. Run with: cargo bench --bench scaler
//! Reports per-frame latency and effective output pixel throughput for common resolutions.

mod capture {
    pub struct Frame {
        pub width: u32,
        pub height: u32,
        pub bgra: Vec<u8>,
        pub stride: usize,
    }
}

#[allow(dead_code, clippy::all)]
#[path = "../src/capture_mode.rs"]
mod capture_mode;
#[allow(dead_code, unused_imports, clippy::all)]
#[path = "../src/models.rs"]
mod models;

use capture::Frame;
use capture_mode::{
    parse_fps, parse_resolution, parse_scaling, BitrateMode, ModeConfig, Resolution,
};
use std::hint::black_box;
use std::time::Instant;

fn main() {
    let source = Frame {
        width: 1920,
        height: 1080,
        bgra: vec![127; 1920 * 1080 * 4],
        stride: 1920 * 4,
    };
    for (name, resolution) in [("1080p", "1080p"), ("1440p", "1440p"), ("4K", "4K")] {
        let mode = ModeConfig {
            fps: parse_fps("60", 60),
            resolution: parse_resolution(resolution),
            scaling: parse_scaling("fit"),
            bitrate_mode: BitrateMode::Recommended,
            custom_bitrate_mbps: 12,
        };
        let (width, height) = match mode.resolution {
            Resolution::Native => (source.width, source.height),
            Resolution::Preset(preset) => preset.dimensions(),
        };
        let iterations = 8u32;
        let start = Instant::now();
        for _ in 0..iterations {
            let output = capture_mode::render_frame(black_box(&source), &mode, width, height);
            black_box(output);
        }
        let elapsed = start.elapsed().as_secs_f64();
        let ms_per_frame = elapsed * 1000.0 / iterations as f64;
        let megapixels_per_second =
            (width as f64 * height as f64 * iterations as f64 / 1_000_000.0) / elapsed;
        println!(
            "scaler={name} output={width}x{height} iterations={iterations} ms_per_frame={ms_per_frame:.2} MPix_per_second={megapixels_per_second:.2}"
        );
    }
}
