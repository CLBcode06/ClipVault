//! Small allocation helpers shared by the application and the reproducible replay benchmark.
use std::collections::VecDeque;

/// Transfer both replay queues into the save job without copying their elements.
pub(crate) fn take_replay_queues<T, U>(
    frames: &mut VecDeque<T>,
    audio: &mut VecDeque<U>,
) -> (VecDeque<T>, VecDeque<U>) {
    (std::mem::take(frames), std::mem::take(audio))
}

/// Copy one audio chunk into a reusable output buffer and pad it to the encoder's sample count.
/// The sample sequence and zero-padding are identical to clone-then-resize.
pub(crate) fn reuse_audio_chunk(scratch: &mut Vec<i16>, chunk: &[i16], target_samples: usize) {
    scratch.clear();
    scratch.extend_from_slice(chunk);
    if scratch.len() < target_samples {
        scratch.resize(target_samples, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_transfer_moves_capacity_and_values() {
        let mut frames = VecDeque::with_capacity(32);
        let mut audio = VecDeque::with_capacity(32);
        frames.push_back(vec![1u8, 2, 3]);
        audio.push_back(vec![4i16, 5, 6]);
        let frame_capacity = frames.capacity();
        let audio_capacity = audio.capacity();

        let (drained_frames, drained_audio) = take_replay_queues(&mut frames, &mut audio);

        assert_eq!(frames.capacity(), 0);
        assert_eq!(audio.capacity(), 0);
        assert_eq!(drained_frames.capacity(), frame_capacity);
        assert_eq!(drained_audio.capacity(), audio_capacity);
        assert_eq!(drained_frames[0], [1, 2, 3]);
        assert_eq!(drained_audio[0], [4, 5, 6]);
    }

    #[test]
    fn reusable_audio_buffer_matches_clone_and_resize() {
        let chunk = vec![123i16; 3200];
        let mut expected = chunk.clone();
        expected.resize(6400, 0);
        let mut scratch = Vec::new();

        reuse_audio_chunk(&mut scratch, &chunk, 6400);
        assert_eq!(scratch, expected);
        reuse_audio_chunk(&mut scratch, &chunk[..100], 6400);
        assert_eq!(&scratch[..100], &chunk[..100]);
        assert!(scratch[100..].iter().all(|sample| *sample == 0));
    }
}
