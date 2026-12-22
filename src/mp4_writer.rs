//! Minimal, standards-based ISO BMFF writer for already-encoded replay samples.
//!
//! This deliberately supports the encoder configuration used by ClipVault (H.264,
//! optional AAC-LC, 100-ns source timestamps). Unsupported/ambiguous bitstreams fail
//! closed so the caller can use the Media Foundation sink-writer remux path.
use crate::replay_encoded::EncodedDrain;
use anyhow::{anyhow, bail, ensure, Context, Result};
use std::io::Write;
use std::path::Path;

const MEDIA_TIMESCALE: u32 = 10_000_000;
const MOVIE_TIMESCALE: u32 = 1_000;

#[derive(Clone)]
struct Sample {
    data: Vec<u8>,
    pts: u64,
    duration: u32,
    sync: bool,
    track: Track,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Track { Video, Audio }

fn be16(out: &mut Vec<u8>, n: u16) { out.extend_from_slice(&n.to_be_bytes()); }
fn be32(out: &mut Vec<u8>, n: u32) { out.extend_from_slice(&n.to_be_bytes()); }
fn fullbox(out: &mut Vec<u8>, version: u8, flags: u32) {
    out.push(version); out.extend_from_slice(&[(flags >> 16) as u8, (flags >> 8) as u8, flags as u8]);
}
fn atom(kind: &[u8; 4], payload: Vec<u8>) -> Result<Vec<u8>> {
    let size = payload.len().checked_add(8).ok_or_else(|| anyhow!("MP4 box size overflow"))?;
    ensure!(size <= u32::MAX as usize, "MP4 box exceeds 4 GiB");
    let mut out = Vec::with_capacity(size);
    be32(&mut out, size as u32); out.extend_from_slice(kind); out.extend_from_slice(&payload);
    Ok(out)
}
fn container(kind: &[u8; 4], children: Vec<Vec<u8>>) -> Result<Vec<u8>> {
    atom(kind, children.into_iter().flatten().collect())
}
fn identity_matrix(out: &mut Vec<u8>) {
    for v in [0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000] { be32(out, v); }
}

fn split_nals(data: &[u8]) -> Result<Vec<&[u8]>> {
    let mut nals = Vec::new();
    let mut i = 0usize;
    let mut annex = false;
    while i + 3 <= data.len() {
        let prefix = if data[i..].starts_with(&[0,0,0,1]) { Some(4) }
            else if data[i..].starts_with(&[0,0,1]) { Some(3) } else { None };
        if let Some(p) = prefix {
            annex = true;
            let start = i + p;
            let mut end = start;
            while end + 3 <= data.len()
                && !data[end..].starts_with(&[0,0,1])
                && !data[end..].starts_with(&[0,0,0,1]) { end += 1; }
            let mut stop = end;
            if stop + 3 > data.len() { stop = data.len(); }
            if stop > start { nals.push(&data[start..stop]); }
            i = stop;
        } else { i += 1; }
    }
    if annex {
        ensure!(!nals.is_empty(), "empty Annex-B H.264 access unit");
        return Ok(nals);
    }
    let mut off = 0usize;
    while off < data.len() {
        ensure!(off + 4 <= data.len(), "truncated H.264 NAL length");
        let len = u32::from_be_bytes(data[off..off+4].try_into().unwrap()) as usize;
        off += 4;
        ensure!(len > 0 && off.checked_add(len).is_some_and(|end| end <= data.len()), "invalid H.264 NAL length");
        nals.push(&data[off..off+len]);
        off += len;
    }
    ensure!(!nals.is_empty(), "empty H.264 access unit");
    Ok(nals)
}

fn avcc_from_header_or_sample(header: &[u8], sample: &[u8]) -> Result<Vec<u8>> {
    if header.first() == Some(&1) {
        ensure!(header.len() >= 7, "truncated AVCDecoderConfigurationRecord");
        return Ok(header.to_vec());
    }
    let mut nals: Vec<&[u8]> = Vec::new();
    if !header.is_empty() {
        if let Ok(v) = split_nals(header) { nals.extend(v); }
    }
    if !nals.iter().any(|n| n.first().is_some_and(|b| b & 0x1f == 7))
        || !nals.iter().any(|n| n.first().is_some_and(|b| b & 0x1f == 8)) {
        nals.extend(split_nals(sample)?);
    }
    let sps = nals.iter().copied().find(|n| n.first().is_some_and(|b| b & 0x1f == 7))
        .ok_or_else(|| anyhow!("H.264 SPS missing from sequence header and first keyframe"))?;
    let pps = nals.iter().copied().find(|n| n.first().is_some_and(|b| b & 0x1f == 8))
        .ok_or_else(|| anyhow!("H.264 PPS missing from sequence header and first keyframe"))?;
    ensure!(sps.len() >= 4 && sps.len() <= u16::MAX as usize && pps.len() <= u16::MAX as usize,
        "unsupported H.264 SPS/PPS size");
    let mut out = vec![1, sps[1], sps[2], sps[3], 0xff, 0xe1];
    be16(&mut out, sps.len() as u16); out.extend_from_slice(sps);
    out.push(1); be16(&mut out, pps.len() as u16); out.extend_from_slice(pps);
    Ok(out)
}

fn to_avcc_sample(data: &[u8]) -> Result<Vec<u8>> {
    let nals = split_nals(data)?;
    let total = nals.iter().try_fold(0usize, |n, nal| n.checked_add(4 + nal.len()))
        .ok_or_else(|| anyhow!("H.264 sample size overflow"))?;
    ensure!(total <= u32::MAX as usize, "H.264 sample exceeds 4 GiB");
    let mut out = Vec::with_capacity(total);
    for nal in nals {
        ensure!(nal.len() <= u32::MAX as usize, "H.264 NAL exceeds 4 GiB");
        be32(&mut out, nal.len() as u32); out.extend_from_slice(nal);
    }
    Ok(out)
}

/// MF_MT_USER_DATA for AAC can be the two-byte AudioSpecificConfig or a
/// WAVEFORMATEX/HEAACWAVEINFO-style blob with the ASC after its 12-byte header.
/// Accept only an AAC-LC, 48-kHz, stereo configuration, matching our live encoder.
fn audio_specific_config(blob: &[u8]) -> Result<Vec<u8>> {
    for start in [0usize, 12usize] {
        if blob.len() < start + 2 { continue; }
        let candidate = &blob[start..];
        let object_type = candidate[0] >> 3;
        let frequency_index = ((candidate[0] & 7) << 1) | (candidate[1] >> 7);
        let channels = (candidate[1] >> 3) & 0x0f;
        if object_type == 2 && frequency_index == 3 && channels == 2 {
            return Ok(candidate[..2].to_vec());
        }
    }
    bail!("Media Foundation AAC user data did not contain AAC-LC 48-kHz stereo AudioSpecificConfig")
}

fn timestamps_in_order(values: impl Iterator<Item = i64>) -> bool {
    let mut previous = None;
    for value in values {
        if previous.is_some_and(|p| value <= p) { return false; }
        previous = Some(value);
    }
    true
}

fn sample_offsets(start: u64, samples: &[Sample]) -> Result<Vec<u32>> {
    let mut cursor = start;
    let mut offsets = Vec::with_capacity(samples.len());
    for sample in samples {
        ensure!(cursor <= u32::MAX as u64, "MP4 chunk offset exceeds 4 GiB");
        offsets.push(cursor as u32);
        cursor = cursor.checked_add(sample.data.len() as u64)
            .ok_or_else(|| anyhow!("MP4 chunk offset overflow"))?;
    }
    ensure!(cursor <= u32::MAX as u64, "MP4 chunk offset exceeds 4 GiB");
    Ok(offsets)
}

fn compress_runs(values: &[u32]) -> Vec<(u32,u32)> {
    let mut runs = Vec::new();
    for &v in values {
        if let Some(last) = runs.last_mut() {
            let pair: &mut (u32,u32) = last;
            if pair.1 == v { pair.0 += 1; continue; }
        }
        runs.push((1,v));
    }
    runs
}

fn make_stts(durations: &[u32]) -> Result<Vec<u8>> {
    let mut p = Vec::new(); fullbox(&mut p, 0, 0);
    let runs = compress_runs(durations);
    be32(&mut p, runs.len() as u32);
    for (count, dur) in runs { be32(&mut p,count); be32(&mut p,dur); }
    atom(b"stts",p)
}
fn make_stsc(count: usize) -> Result<Vec<u8>> {
    let mut p=Vec::new(); fullbox(&mut p,0,0);
    be32(&mut p, if count==0 {0} else {1});
    if count>0 { be32(&mut p,1); be32(&mut p,1); be32(&mut p,1); }
    atom(b"stsc",p)
}
fn make_stsz(sizes: &[u32]) -> Result<Vec<u8>> {
    let mut p=Vec::new(); fullbox(&mut p,0,0); be32(&mut p,0); be32(&mut p,sizes.len() as u32);
    for s in sizes { be32(&mut p,*s); } atom(b"stsz",p)
}
fn make_stco(offsets: &[u32]) -> Result<Vec<u8>> {
    let mut p=Vec::new(); fullbox(&mut p,0,0); be32(&mut p,offsets.len() as u32);
    for o in offsets { be32(&mut p,*o); } atom(b"stco",p)
}
fn make_stss(sync: &[u32]) -> Result<Vec<u8>> {
    let mut p=Vec::new(); fullbox(&mut p,0,0); be32(&mut p,sync.len() as u32);
    for n in sync { be32(&mut p,*n); } atom(b"stss",p)
}

fn mvhd(duration_100ns: u64, next_id: u32) -> Result<Vec<u8>> {
    let mut p=Vec::new(); fullbox(&mut p,0,0);
    be32(&mut p,0); be32(&mut p,0); be32(&mut p,MOVIE_TIMESCALE);
    be32(&mut p,((duration_100ns as u128 * MOVIE_TIMESCALE as u128 / MEDIA_TIMESCALE as u128).min(u32::MAX as u128)) as u32);
    be32(&mut p,0x0001_0000); be16(&mut p,0x0100); be16(&mut p,0);
    p.extend_from_slice(&[0;8]); identity_matrix(&mut p); p.extend_from_slice(&[0;24]); be32(&mut p,next_id);
    atom(b"mvhd",p)
}
fn tkhd(track_id: u32, duration_100ns: u64, width: u32, height: u32, audio: bool) -> Result<Vec<u8>> {
    let mut p=Vec::new(); fullbox(&mut p,0,7);
    be32(&mut p,0); be32(&mut p,0); be32(&mut p,track_id);
    be32(&mut p,0);
    be32(&mut p,((duration_100ns as u128 * MOVIE_TIMESCALE as u128 / MEDIA_TIMESCALE as u128).min(u32::MAX as u128)) as u32);
    p.extend_from_slice(&[0;8]); be16(&mut p,0); be16(&mut p,0);
    be16(&mut p,if audio {0x0100} else {0}); be16(&mut p,0);
    identity_matrix(&mut p); be32(&mut p,width << 16); be32(&mut p,height << 16);
    atom(b"tkhd",p)
}
fn mdhd(duration: u64) -> Result<Vec<u8>> {
    let mut p=Vec::new(); fullbox(&mut p,0,0); be32(&mut p,0); be32(&mut p,0);
    be32(&mut p,MEDIA_TIMESCALE); be32(&mut p,duration.min(u32::MAX as u64) as u32);
    be16(&mut p,0x55c4); be16(&mut p,0); atom(b"mdhd",p)
}
fn hdlr(audio: bool) -> Result<Vec<u8>> {
    let mut p=Vec::new(); fullbox(&mut p,0,0); be32(&mut p,0);
    p.extend_from_slice(if audio {b"soun"} else {b"vide"}); p.extend_from_slice(&[0;12]);
    p.extend_from_slice(if audio {b"ClipVault Sound\0"} else {b"ClipVault Video\0"});
    atom(b"hdlr",p)
}
fn data_info() -> Result<Vec<u8>> {
    let mut url=Vec::new(); fullbox(&mut url,0,1);
    container(b"dinf",vec![atom(b"dref",{
        let mut p=Vec::new(); fullbox(&mut p,0,0); be32(&mut p,1); p.extend_from_slice(&atom(b"url ",url)?); p
    })?])
}
fn avc1(avcc: &[u8], width: u32, height: u32) -> Result<Vec<u8>> {
    let mut p=vec![0;6]; be16(&mut p,1); p.extend_from_slice(&[0;16]);
    be16(&mut p,width as u16); be16(&mut p,height as u16);
    be32(&mut p,0x0048_0000); be32(&mut p,0x0048_0000); be32(&mut p,0);
    be16(&mut p,1); p.push(0); p.extend_from_slice(&[0;31]);
    be16(&mut p,0x0018); be16(&mut p,0xffff);
    p.extend_from_slice(&atom(b"avcC",avcc.to_vec())?);
    atom(b"avc1",p)
}
fn descriptor(tag: u8, body: &[u8]) -> Result<Vec<u8>> {
    ensure!(body.len() < 0x0fff_ffff, "MPEG-4 descriptor too large");
    let mut p=Vec::new(); p.push(tag);
    let n=body.len() as u32;
    if n < 0x80 { p.push(n as u8); }
    else if n < 0x4000 { p.push(((n>>7) as u8)|0x80); p.push((n&0x7f) as u8); }
    else if n < 0x20_0000 { p.push(((n>>14) as u8)|0x80); p.push(((n>>7) as u8)|0x80); p.push((n&0x7f) as u8); }
    else { p.push(((n>>21) as u8)|0x80); p.push(((n>>14) as u8)|0x80); p.push(((n>>7) as u8)|0x80); p.push((n&0x7f) as u8); }
    p.extend_from_slice(body); Ok(p)
}
fn mp4a(asc: &[u8]) -> Result<Vec<u8>> {
    let mut decoder=vec![0x40,0x15,0,0,0]; be32(&mut decoder,192_000); be32(&mut decoder,192_000);
    decoder.extend_from_slice(&descriptor(0x05,asc)?);
    let mut es=Vec::new(); be16(&mut es,1); es.push(0);
    es.extend_from_slice(&descriptor(0x04,&decoder)?);
    es.extend_from_slice(&descriptor(0x06,&[2])?);
    let esds=atom(b"esds",{let mut p=Vec::new();fullbox(&mut p,0,0);p.extend_from_slice(&descriptor(0x03,&es)?);p})?;
    let mut p=vec![0;6]; be16(&mut p,1); p.extend_from_slice(&[0;8]);
    be16(&mut p,2); be16(&mut p,16); be16(&mut p,0); be16(&mut p,0); be32(&mut p,48_000<<16);
    p.extend_from_slice(&esds); atom(b"mp4a",p)
}

fn edit_list(first_pts: u64, duration: u64) -> Result<Vec<u8>> {
    if first_pts == 0 { return Ok(Vec::new()); }
    let mut elst=Vec::new(); fullbox(&mut elst,0,0); be32(&mut elst,2);
    let offset=(first_pts as u128 * MOVIE_TIMESCALE as u128 / MEDIA_TIMESCALE as u128).min(u32::MAX as u128) as u32;
    be32(&mut elst,offset); be32(&mut elst,u32::MAX); be16(&mut elst,1); be16(&mut elst,0);
    let rest=(duration as u128 * MOVIE_TIMESCALE as u128 / MEDIA_TIMESCALE as u128).min(u32::MAX as u128) as u32;
    be32(&mut elst,rest); be32(&mut elst,0); be16(&mut elst,1); be16(&mut elst,0);
    container(b"edts",vec![atom(b"elst",elst)?])
}

#[allow(clippy::too_many_arguments)]
fn make_track(
    track_id: u32, audio: bool, samples: &[Sample], offsets: &[u32],
    duration: u64, first_pts: u64, avcc: &[u8], asc: &[u8], width: u32, height: u32,
) -> Result<Vec<u8>> {
    let sizes: Vec<u32>=samples.iter().map(|s|s.data.len() as u32).collect();
    let durations: Vec<u32>=samples.iter().map(|s|s.duration).collect();
    let sync: Vec<u32>=samples.iter().enumerate().filter(|(_,s)|s.sync).map(|(i,_)|i as u32+1).collect();
    let mut stsd=Vec::new(); fullbox(&mut stsd,0,0); be32(&mut stsd,1);
    stsd.extend_from_slice(&if audio {mp4a(asc)?} else {avc1(avcc,width,height)?});
    let mut stbl=vec![atom(b"stsd",stsd)?,make_stts(&durations)?,make_stsc(samples.len())?,make_stsz(&sizes)?,make_stco(offsets)?];
    if !audio { stbl.push(make_stss(&sync)?); }
    let stbl=container(b"stbl",stbl)?;
    let minf=if audio {
        let mut smhd=Vec::new();fullbox(&mut smhd,0,0);be16(&mut smhd,0);be16(&mut smhd,0);
        container(b"minf",vec![atom(b"smhd",smhd)?,data_info()?,stbl])?
    } else {
        let mut vmhd=Vec::new();fullbox(&mut vmhd,0,1);be16(&mut vmhd,0);be16(&mut vmhd,0);be16(&mut vmhd,0);be16(&mut vmhd,0);
        container(b"minf",vec![atom(b"vmhd",vmhd)?,data_info()?,stbl])?
    };
    let mdia=container(b"mdia",vec![mdhd(duration)?,hdlr(audio)?,minf])?;
    let tkhd=tkhd(track_id,duration.saturating_add(first_pts),if audio {0}else{width},if audio {0}else{height},audio)?;
    let edts=edit_list(first_pts,duration)?;
    let mut parts=vec![tkhd]; if !edts.is_empty(){parts.push(edts);} parts.push(mdia);
    container(b"trak",parts)
}

#[allow(clippy::too_many_arguments)]
fn build_moov(samples: &[Sample], video_count: usize, audio_count: usize, avcc: &[u8], asc: &[u8], drain: &EncodedDrain, offsets: &[u32]) -> Result<Vec<u8>> {
    let mut vi=Vec::new(); let mut ai=Vec::new(); let mut vo=Vec::new(); let mut ao=Vec::new();
    for (s,off) in samples.iter().zip(offsets) {
        match s.track { Track::Video=>{vi.push(s.clone());vo.push(*off)}, Track::Audio=>{ai.push(s.clone());ao.push(*off)} }
    }
    ensure!(vi.len()==video_count && ai.len()==audio_count,"internal MP4 track sample mismatch");
    let vdur=vi.iter().map(|s|s.duration as u64).sum::<u64>();
    let adur=ai.iter().map(|s|s.duration as u64).sum::<u64>();
    let vend=vi.last().map(|s|s.pts+s.duration as u64).unwrap_or(0);
    let aend=ai.last().map(|s|s.pts+s.duration as u64).unwrap_or(0);
    let duration=vend.max(aend);
    let first_v=vi.first().map(|s|s.pts).unwrap_or(0);
    let first_a=ai.first().map(|s|s.pts).unwrap_or(0);
    let mut tracks=vec![mvhd(duration,if audio_count>0{3}else{2})?,make_track(1,false,&vi,&vo,vdur,first_v,avcc,asc,drain.width,drain.height)?];
    if audio_count>0 { tracks.push(make_track(2,true,&ai,&ao,adur,first_a,avcc,asc,drain.width,drain.height)?); }
    container(b"moov",tracks)
}

/// Write a regular, non-fragmented MP4 in ftyp/moov/mdat order. Samples are copied
/// once; the writer never decodes or re-encodes them. Unsupported timestamps/configs
/// return an error and leave the caller free to invoke the Media Foundation fallback.
pub fn write_encoded_drain<F>(path: &Path, drain: &EncodedDrain, mut progress: F) -> Result<()>
where F: FnMut(u32) {
    ensure!(!drain.video.is_empty(),"replay buffer has no H.264 frames");
    ensure!(drain.video_codec.to_ascii_lowercase().contains("264"),"direct MP4 writer only supports H.264");
    let first_key=drain.video.iter().position(|s|s.keyframe).ok_or_else(||anyhow!("no H.264 sync sample"))?;
    ensure!(first_key==0,"drained H.264 clip does not start on a keyframe");
    ensure!(timestamps_in_order(drain.video.iter().map(|s|s.pts_100ns)),
        "H.264 presentation timestamps are reordered (B-frame/duplicate timestamps); using Media Foundation fallback");
    ensure!(timestamps_in_order(drain.audio.iter().map(|s|s.pts_100ns)),
        "AAC timestamps are not strictly increasing");
    let first_video=drain.video.first().unwrap();
    let avcc=avcc_from_header_or_sample(&drain.sequence_header,&first_video.data)?;
    let asc=if drain.audio.is_empty(){Vec::new()}else{audio_specific_config(&drain.audio_user_data)?};
    let frame_default = MEDIA_TIMESCALE / drain.fps.max(1);
    let mut samples=Vec::with_capacity(drain.video.len()+drain.audio.len());
    for (i,s) in drain.video.iter().enumerate() {
        let dur=drain.video.get(i+1).map(|n|(n.pts_100ns-s.pts_100ns) as u64)
            .unwrap_or(frame_default as u64);
        ensure!(dur>0 && dur<=u32::MAX as u64,"unsupported H.264 sample duration");
        samples.push(Sample{data:to_avcc_sample(&s.data)?,pts:s.pts_100ns.max(0) as u64,duration:dur as u32,sync:s.keyframe,track:Track::Video});
    }
    let audio_duration = ((1024u64 * MEDIA_TIMESCALE as u64) + 24_000) / 48_000;
    for (i, s) in drain.audio.iter().enumerate() {
        ensure!(s.data.len() <= u32::MAX as usize, "AAC sample exceeds 4 GiB");
        let duration = drain.audio.get(i + 1)
            .map(|next| next.pts_100ns.saturating_sub(s.pts_100ns) as u64)
            .unwrap_or(audio_duration);
        ensure!(duration > 0 && duration <= u32::MAX as u64, "unsupported AAC sample duration");
        samples.push(Sample {
            data: s.data.clone(),
            pts: s.pts_100ns.max(0) as u64,
            duration: duration as u32,
            sync: true,
            track: Track::Audio,
        });
    }
    samples.sort_by_key(|s|s.pts);
    let media_bytes=samples.iter().try_fold(0u64,|n,s|n.checked_add(s.data.len() as u64))
        .ok_or_else(||anyhow!("MP4 media data size overflow"))?;
    ensure!(media_bytes+8<=u32::MAX as u64,"MP4 mdat exceeds 4 GiB; use Media Foundation fallback");
    let ftyp=atom(b"ftyp",{let mut p=Vec::new();p.extend_from_slice(b"isom");be32(&mut p,0x200);p.extend_from_slice(b"isomiso2avc1mp41");p})?;
    let zero_offsets=vec![0u32;samples.len()];
    let moov0=build_moov(&samples,drain.video.len(),drain.audio.len(),&avcc,&asc,drain,&zero_offsets)?;
    let mdat_start=(ftyp.len()+moov0.len()+8) as u64;
    ensure!(mdat_start+media_bytes<=u32::MAX as u64,"MP4 chunk offset exceeds 4 GiB; use Media Foundation fallback");
    let offsets=sample_offsets(mdat_start,&samples)?;
    let moov=build_moov(&samples,drain.video.len(),drain.audio.len(),&avcc,&asc,drain,&offsets)?;
    ensure!(moov.len()==moov0.len(),"MP4 moov size changed while resolving offsets");
    if let Some(parent)=path.parent(){std::fs::create_dir_all(parent)?;}
    let tmp=path.with_extension("mp4-writing");
    let result=(||->Result<()> {
        let mut file=std::fs::File::create(&tmp).with_context(||format!("create {}",tmp.display()))?;
        file.write_all(&ftyp)?; file.write_all(&moov)?;
        be32_write(&mut file,(media_bytes+8) as u32)?; file.write_all(b"mdat")?;
        let total=samples.len().max(1); let mut done=0usize;
        for s in &samples { file.write_all(&s.data)?; done+=1; progress(((done*100)/total).min(99) as u32); }
        file.flush()?; file.sync_all()?; std::fs::rename(&tmp,path)
            .or_else(|e|{let _=std::fs::remove_file(path);std::fs::rename(&tmp,path).map_err(|_|e)})?;
        progress(100); Ok(())
    })();
    if result.is_err(){let _=std::fs::remove_file(&tmp);}
    result
}
fn be32_write(w: &mut impl Write, n:u32)->Result<()> { w.write_all(&n.to_be_bytes())?; Ok(()) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn atom_size_includes_header(){let b=atom(b"free",vec![1,2,3]).unwrap();assert_eq!(u32::from_be_bytes(b[0..4].try_into().unwrap()),11);}
    #[test] fn annex_b_nals_become_avcc_length_prefixed(){let data=[0,0,0,1,0x65,1,2,0,0,1,0x41,3];let out=to_avcc_sample(&data).unwrap();assert_eq!(&out[..4],&[0,0,0,3]);assert_eq!(&out[4..7],&[0x65,1,2]);assert_eq!(&out[7..11],&[0,0,0,2]);}
    #[test] fn avcc_samples_are_preserved_as_length_prefixed(){let data=[0,0,0,2,0x65,1];assert_eq!(to_avcc_sample(&data).unwrap(),data);}
    #[test] fn stts_coalesces_equal_durations(){let b=make_stts(&[10,10,20]).unwrap();assert_eq!(u32::from_be_bytes(b[12..16].try_into().unwrap()),2);assert_eq!(u32::from_be_bytes(b[16..20].try_into().unwrap()),2);assert_eq!(u32::from_be_bytes(b[20..24].try_into().unwrap()),10);}
    #[test] fn keyframe_table_is_one_based(){let b=make_stss(&[1,4]).unwrap();assert_eq!(u32::from_be_bytes(b[12..16].try_into().unwrap()),2);assert_eq!(u32::from_be_bytes(b[16..20].try_into().unwrap()),1);assert_eq!(u32::from_be_bytes(b[20..24].try_into().unwrap()),4);}
    #[test] fn aac_user_data_accepts_raw_and_mf_header(){let asc=[0x11,0x90];assert_eq!(audio_specific_config(&asc).unwrap(),asc);let mut blob=vec![0;12];blob.extend_from_slice(&asc);assert_eq!(audio_specific_config(&blob).unwrap(),asc);}
    #[test] fn rejects_reordered_video_pts(){assert!(!timestamps_in_order([0,333333,222222].into_iter()));}
    #[test]
    fn generated_mp4_is_readable_by_library_metadata_parser() {
        let drain = crate::replay_encoded::test_encoded_drain();
        let path = std::env::temp_dir().join(format!("clipvault-mp4-writer-{}.mp4", std::process::id()));
        let _ = std::fs::remove_file(&path);
        write_encoded_drain(&path, &drain, |_| {}).unwrap();
        let metadata = crate::library::parse_mp4_metadata(&path).expect("metadata parser accepts MP4");
        assert!(metadata.duration > 0.05, "duration was {}", metadata.duration);
        assert_eq!(metadata.size, Some((640, 480)));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn audio_samples_create_a_second_mp4_track() {
        let drain = crate::replay_encoded::test_encoded_drain_with_audio();
        let path = std::env::temp_dir().join(format!(
            "clipvault-mp4-audio-writer-{}.mp4",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        write_encoded_drain(&path, &drain, |_| {}).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let mut pos = 0usize;
        let mut track_count = 0usize;
        while pos + 8 <= bytes.len() {
            let size = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
            assert!(size >= 8 && pos + size <= bytes.len());
            if &bytes[pos + 4..pos + 8] == b"moov" {
                let mut child_pos = pos + 8;
                while child_pos + 8 <= pos + size {
                    let child_size = u32::from_be_bytes(
                        bytes[child_pos..child_pos + 4].try_into().unwrap(),
                    ) as usize;
                    assert!(child_size >= 8 && child_pos + child_size <= pos + size);
                    if &bytes[child_pos + 4..child_pos + 8] == b"trak" {
                        track_count += 1;
                    }
                    child_pos += child_size;
                }
                break;
            }
            pos += size;
        }
        assert_eq!(track_count, 2);
        let _ = std::fs::remove_file(path);
    }

    #[test] fn sample_offsets_follow_interleaved_mdat_layout(){
        let samples=vec![
            Sample{data:vec![1,2,3],pts:0,duration:1,sync:true,track:Track::Video},
            Sample{data:vec![4,5],pts:1,duration:1,sync:true,track:Track::Audio},
        ];
        assert_eq!(sample_offsets(100,&samples).unwrap(),vec![100,103]);
    }
    #[test] fn durations_are_retained_in_stts(){
        let b=make_stts(&[333333,333333,500000]).unwrap();
        assert_eq!(u32::from_be_bytes(b[12..16].try_into().unwrap()),2);
        assert_eq!(u32::from_be_bytes(b[16..20].try_into().unwrap()),2);
        assert_eq!(u32::from_be_bytes(b[20..24].try_into().unwrap()),333333);
        assert_eq!(u32::from_be_bytes(b[24..28].try_into().unwrap()),1);
        assert_eq!(u32::from_be_bytes(b[28..32].try_into().unwrap()),500000);
    }
}
