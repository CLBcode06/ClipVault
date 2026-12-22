//! Small dependency-free PNG writer and BGRA helpers for ClipVault screenshots.
use anyhow::{anyhow, Result};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for n in 0..256u32 {
        let mut c = n;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        table[n as usize] = c;
    }
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c = table[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8);
    }
    c ^ 0xffff_ffff
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Write an opaque RGB8 PNG from a top-down BGRA frame (alpha is ignored; every pixel is opaque).
pub fn encode_png_from_bgra_opaque(
    width: u32,
    height: u32,
    bgra: &[u8],
    stride: usize,
    out_path: &Path,
) -> Result<()> {
    if width == 0
        || height == 0
        || stride < width as usize * 4
        || bgra.len() < stride * height as usize
    {
        return Err(anyhow!("Invalid frame dimensions for PNG"));
    }
    // Lossless PNG with real zlib deflate (miniz_oxide) and per-row adaptive filtering. RGB8
    // (no alpha) keeps screenshots small while staying bit-exact for their opaque pixels.
    let w = width as usize;
    let h = height as usize;
    let rgb_row = w * 3;
    let mut filtered = Vec::with_capacity((rgb_row + 1) * h);
    let mut row = vec![0u8; rgb_row];
    let mut prev = vec![0u8; rgb_row];
    let mut cand = vec![0u8; rgb_row];
    for y in 0..h {
        let off = y * stride;
        // Extract RGB for this row (from BGRA source).
        for x in 0..w {
            let px = off + x * 4;
            row[x * 3] = bgra[px + 2];
            row[x * 3 + 1] = bgra[px + 1];
            row[x * 3 + 2] = bgra[px];
        }
        // Try filters None(0), Sub(1), Up(2), Average(3), Paeth(4) and keep the one with the
        // lowest sum of absolute signed byte values (a standard PNG heuristic).
        let mut best_score = u64::MAX;
        let mut best_filter = 0u8;
        let mut best_buf: Vec<u8> = Vec::new();
        for filter in 0u8..5u8 {
            match filter {
                0 => {
                    cand.copy_from_slice(&row);
                }
                1 => {
                    for i in 0..rgb_row {
                        let left = if i >= 3 { row[i - 3] } else { 0 };
                        cand[i] = row[i].wrapping_sub(left);
                    }
                }
                2 => {
                    for i in 0..rgb_row {
                        cand[i] = row[i].wrapping_sub(prev[i]);
                    }
                }
                3 => {
                    for i in 0..rgb_row {
                        let left = if i >= 3 { row[i - 3] as u16 } else { 0 };
                        let up = prev[i] as u16;
                        cand[i] = row[i].wrapping_sub(((left + up) / 2) as u8);
                    }
                }
                _ => {
                    for i in 0..rgb_row {
                        let a = if i >= 3 { row[i - 3] as i16 } else { 0 };
                        let b = prev[i] as i16;
                        let c = if i >= 3 { prev[i - 3] as i16 } else { 0 };
                        let p = a + b - c;
                        let pa = (p - a).abs();
                        let pb = (p - b).abs();
                        let pc = (p - c).abs();
                        let pred = if pa <= pb && pa <= pc {
                            a
                        } else if pb <= pc {
                            b
                        } else {
                            c
                        };
                        cand[i] = row[i].wrapping_sub(pred as u8);
                    }
                }
            }
            let mut score = 0u64;
            for &b in cand.iter() {
                let v = b as i8 as i32;
                score += v.unsigned_abs() as u64;
            }
            if score < best_score {
                best_score = score;
                best_filter = filter;
                best_buf.clear();
                best_buf.extend_from_slice(&cand);
            }
        }
        filtered.push(best_filter);
        filtered.extend_from_slice(&best_buf);
        prev.copy_from_slice(&row);
    }
    // zlib stream: 0x78 0x9C + deflate + adler32.
    let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&filtered, 6);
    let mut out = Vec::with_capacity(compressed.len() + 1024);
    out.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &compressed);
    chunk(&mut out, b"IEND", &[]);
    let file = File::create(out_path)?;
    let mut wtr = BufWriter::new(file);
    wtr.write_all(&out)?;
    wtr.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn crc_known_value() {
        assert_eq!(crc32(b"123456789"), 0xcbf43926);
    }

    /// Minimal PNG reader used only by the tests: validates chunk CRCs, inflates the IDAT
    /// zlib stream and reverses the PNG row filters, returning RGB8 pixels.
    fn decode_png_rgb8(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let mut pos = 8usize;
        let mut width = 0u32;
        let mut height = 0u32;
        let mut idat = Vec::new();
        let mut saw_iend = false;
        while pos < bytes.len() {
            let len =
                u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
                    as usize;
            let kind = &bytes[pos + 4..pos + 8];
            let data = &bytes[pos + 8..pos + 8 + len];
            let crc = u32::from_be_bytes([
                bytes[pos + 8 + len],
                bytes[pos + 9 + len],
                bytes[pos + 10 + len],
                bytes[pos + 11 + len],
            ]);
            let mut check = Vec::with_capacity(4 + len);
            check.extend_from_slice(kind);
            check.extend_from_slice(data);
            assert_eq!(crc32(&check), crc, "chunk CRC mismatch for {:?}", kind);
            match kind {
                b"IHDR" => {
                    width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
                    height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
                    assert_eq!(
                        &data[8..13],
                        &[8, 2, 0, 0, 0],
                        "expected RGB8, no interlace"
                    );
                }
                b"IDAT" => idat.extend_from_slice(data),
                b"IEND" => {
                    saw_iend = true;
                    break;
                }
                _ => {}
            }
            pos += 12 + len;
        }
        assert!(saw_iend, "missing IEND");
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&idat)
            .expect("IDAT zlib stream must inflate");
        let row_len = width as usize * 3;
        assert_eq!(raw.len(), (row_len + 1) * height as usize);
        let mut out = vec![0u8; row_len * height as usize];
        for y in 0..height as usize {
            let filter = raw[y * (row_len + 1)];
            let src = &raw[y * (row_len + 1) + 1..y * (row_len + 1) + 1 + row_len];
            for i in 0..row_len {
                let a = if i >= 3 {
                    out[y * row_len + i - 3] as i16
                } else {
                    0
                };
                let b = if y > 0 {
                    out[(y - 1) * row_len + i] as i16
                } else {
                    0
                };
                let c = if i >= 3 && y > 0 {
                    out[(y - 1) * row_len + i - 3] as i16
                } else {
                    0
                };
                let pred: u8 = match filter {
                    0 => 0,
                    1 => a as u8,
                    2 => b as u8,
                    3 => ((a + b) / 2) as u8,
                    4 => {
                        let p = a + b - c;
                        let pa = (p - a).abs();
                        let pb = (p - b).abs();
                        let pc = (p - c).abs();
                        (if pa <= pb && pa <= pc {
                            a
                        } else if pb <= pc {
                            b
                        } else {
                            c
                        }) as u8
                    }
                    other => panic!("unexpected PNG filter {other}"),
                };
                out[y * row_len + i] = src[i].wrapping_add(pred);
            }
        }
        (width, height, out)
    }

    #[test]
    fn png_signature_and_chunks() {
        let dir = std::env::temp_dir().join("clipvault-png-test");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("pixel.png");
        let px = [0u8, 0, 255, 255, 0, 255, 0, 255];
        encode_png_from_bgra_opaque(2, 1, &px, 8, &path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&bytes[12..16], b"IHDR");
        assert_eq!(
            u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]),
            2
        );
        assert!(bytes.windows(4).any(|w| w == b"IDAT"));
    }

    #[test]
    fn png_output_is_a_valid_decodable_image() {
        // 5x3 image with a gradient and distinct pixels, padded stride (extra bytes per row).
        let (w, h, stride) = (5u32, 3u32, 5usize * 4 + 8);
        let mut bgra = vec![0u8; stride * h as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let p = y * stride + x * 4;
                bgra[p] = (x * 17) as u8; // B
                bgra[p + 1] = (y * 40 + 3) as u8; // G
                bgra[p + 2] = (200 - x * 30 + y) as u8; // R
                bgra[p + 3] = (x as u8).wrapping_mul(9).wrapping_add(y as u8); // alpha must be ignored
            }
        }
        let dir = std::env::temp_dir().join("clipvault-png-test");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("valid.png");
        encode_png_from_bgra_opaque(w, h, &bgra, stride, &path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let (dw, dh, rgb) = decode_png_rgb8(&bytes);
        assert_eq!((dw, dh), (5, 3));
        for y in 0..h as usize {
            for x in 0..w as usize {
                let p = y * stride + x * 4;
                let q = (y * w as usize + x) * 3;
                assert_eq!(rgb[q], bgra[p + 2], "R at {x},{y}");
                assert_eq!(rgb[q + 1], bgra[p + 1], "G at {x},{y}");
                assert_eq!(rgb[q + 2], bgra[p], "B at {x},{y}");
            }
        }
    }

    #[test]
    fn png_rejects_invalid_dimensions() {
        let dir = std::env::temp_dir().join("clipvault-png-test");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("bad.png");
        assert!(encode_png_from_bgra_opaque(0, 4, &[], 0, &path).is_err());
        assert!(encode_png_from_bgra_opaque(4, 0, &[0u8; 16], 16, &path).is_err());
        assert!(encode_png_from_bgra_opaque(4, 4, &[0u8; 16], 16, &path).is_err());
        assert!(encode_png_from_bgra_opaque(4, 4, &[0u8; 64], 8, &path).is_err());
    }
}
