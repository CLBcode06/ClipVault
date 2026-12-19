//! Small dependency-free PNG writer and BGRA helpers for ClipVault screenshots.
use anyhow::{anyhow, Result};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for n in 0..256u32 {
        let mut c = n;
        for _ in 0..8 { c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 }; }
        table[n as usize] = c;
    }
    let mut c = 0xffff_ffffu32;
    for &b in data { c = table[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8); }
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

pub fn encode_png_from_bgra(width: u32, height: u32, bgra: &[u8], stride: usize, out_path: &Path) -> Result<()> {
    if width == 0 || height == 0 || stride < width as usize * 4 || bgra.len() < stride * height as usize {
        return Err(anyhow!("Invalid frame dimensions for PNG"));
    }
    let mut out = Vec::with_capacity((width as usize * height as usize * 3 / 2).max(1024));
    out.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);

    // Store pixel data in zlib's deflate "stored" blocks: fast, lossless, no dependencies.
    // Splitting by scanline groups keeps memory bounded for 4K frames.
    let rows_per_block = 16usize;
    let raw_len = (width as usize * 3 + 1) * height as usize;
    let mut z = Vec::with_capacity(raw_len + 16);
    z.extend_from_slice(&[0x78, 0x01]);
    let mut adler_a: u32 = 1;
    let mut adler_b: u32 = 0;
    let mut update_adler = |bytes: &[u8]| {
        for &b in bytes {
            adler_a = (adler_a + b as u32) % 65521;
            adler_b = (adler_b + adler_a) % 65521;
        }
    };
    let mut row = 0usize;
    while row < height as usize {
        let rows = (height as usize - row).min(rows_per_block);
        let block_len = rows * (width as usize * 3 + 1);
        let final_block = row + rows >= height as usize;
        z.push(if final_block { 1 } else { 0 });
        z.extend_from_slice(&(block_len as u16).to_le_bytes());
        z.extend_from_slice(&(!(block_len as u16)).to_le_bytes());
        let block_start = z.len();
        for r in 0..rows {
            z.push(0); // filter: None
            let off = (row + r) * stride;
            for x in 0..width as usize {
                let px = off + x * 4;
                z.push(bgra[px + 2]);
                z.push(bgra[px + 1]);
                z.push(bgra[px]);
            }
        }
        update_adler(&z[block_start..]);
        row += rows;
    }
    let adler = (adler_b << 16) | adler_a;
    z.extend_from_slice(&adler.to_be_bytes());
    // Stored deflate blocks are capped at 65535 bytes; compress split above uses up to
    // (width*3+1)*16 bytes, so split oversized blocks into 4K-friendly sub-blocks.
    if width as usize * 3 + 1 > 4094 {
        // Fall back to a streaming writer that guarantees legal stored blocks.
        return encode_png_streaming(width, height, bgra, stride, out_path);
    }
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    let file = File::create(out_path)?;
    let mut w = BufWriter::new(file);
    w.write_all(&out)?;
    w.flush()?;
    Ok(())
}

fn write_stored_block<W: Write>(w: &mut W, data: &[u8], final_block: bool, a: &mut u32, b: &mut u32) -> std::io::Result<()> {
    for &byte in data {
        *a = (*a + byte as u32) % 65521;
        *b = (*b + *a) % 65521;
    }
    let len = data.len() as u16;
    let header = [if final_block { 1 } else { 0 }];
    w.write_all(&header)?;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(&(!len).to_le_bytes())?;
    w.write_all(data)?;
    Ok(())
}

fn encode_png_streaming(width: u32, height: u32, bgra: &[u8], stride: usize, out_path: &Path) -> Result<()> {
    let mut out = Vec::new();
    out.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);

    let row_bytes = width as usize * 3 + 1;
    let mut z = Vec::with_capacity(row_bytes * height as usize + 16);
    z.extend_from_slice(&[0x78, 0x01]);
    let mut a = 1u32;
    let mut b = 0u32;
    let mut pending: Vec<u8> = Vec::with_capacity(65535);
    let mut line: Vec<u8> = vec![0u8; row_bytes];
    for y in 0..height as usize {
        line[0] = 0;
        let off = y * stride;
        for x in 0..width as usize {
            let px = off + x * 4;
            let dst = 1 + x * 3;
            line[dst] = bgra[px + 2];
            line[dst + 1] = bgra[px + 1];
            line[dst + 2] = bgra[px];
        }
        let mut start = 0usize;
        while start < line.len() {
            let room = 65535 - pending.len();
            let take = room.min(line.len() - start);
            pending.extend_from_slice(&line[start..start + take]);
            start += take;
            if pending.len() == 65535 {
                write_stored_block(&mut z, &pending, false, &mut a, &mut b)?;
                pending.clear();
            }
        }
    }
    if pending.is_empty() {
        // Empty image is impossible, but make sure a final block always exists.
        write_stored_block(&mut z, &[], true, &mut a, &mut b)?;
    } else {
        write_stored_block(&mut z, &pending, true, &mut a, &mut b)?;
    }
    let adler = (b << 16) | a;
    z.extend_from_slice(&adler.to_be_bytes());
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    let file = File::create(out_path)?;
    let mut w = BufWriter::new(file);
    w.write_all(&out)?;
    w.flush()?;
    Ok(())
}

pub fn bgra_to_rgba_in_place(buf: &mut [u8]) {
    for px in buf.chunks_exact_mut(4) {
        px.swap(0, 2);
        px[3] = 255;
    }
}

pub fn encode_png_from_bgra_opaque(width: u32, height: u32, bgra: &[u8], stride: usize, out_path: &Path) -> Result<()> {
    if width == 0 || height == 0 || stride < width as usize * 4 || bgra.len() < stride * height as usize {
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
                0 => { cand.copy_from_slice(&row); }
                1 => { for i in 0..rgb_row { let left = if i >= 3 { row[i - 3] } else { 0 }; cand[i] = row[i].wrapping_sub(left); } }
                2 => { for i in 0..rgb_row { cand[i] = row[i].wrapping_sub(prev[i]); } }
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
                        let pa = (p - a).abs(); let pb = (p - b).abs(); let pc = (p - c).abs();
                        let pred = if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c };
                        cand[i] = row[i].wrapping_sub(pred as u8);
                    }
                }
            }
            let mut score = 0u64;
            for &b in cand.iter() { let v = b as i8 as i32; score += v.unsigned_abs() as u64; }
            if score < best_score { best_score = score; best_filter = filter; best_buf.clear(); best_buf.extend_from_slice(&cand); }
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

pub fn encode_placeholder(width: u32, height: u32, out_path: &Path) -> Result<()> {
    let n = width.max(1) as usize * height.max(1) as usize * 4;
    let mut px = vec![0u8; n];
    for i in 0..width.max(1) as usize * height.max(1) as usize {
        px[i * 4] = 30;
        px[i * 4 + 1] = 20;
        px[i * 4 + 2] = 12;
        px[i * 4 + 3] = 255;
    }
    encode_png_from_bgra_opaque(width, height, &px, width.max(1) as usize * 4, out_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn crc_known_value() {
        assert_eq!(crc32(b"123456789"), 0xcbf43926);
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
        assert_eq!(u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]), 2);
        assert!(bytes.windows(4).any(|w| w == b"IDAT"));
    }
}
