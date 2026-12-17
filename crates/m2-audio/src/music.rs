//! Music decoded where it is mixed, for the browser: kira streams music by
//! decoding it on a thread of its own, and a page has one thread. Here an
//! MP3 frame is decoded each time the last one is used up, resampled to
//! the output's rate, played over and over, and faded in and out as kira's
//! streamed music is (linearly in decibels, [`MUSIC_FADE`] long).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use kira::info::Info;
use kira::sound::{Sound, SoundData};
use kira::{Decibels, Frame, interpolate_frame};

use crate::AudioError;
use crate::decode::MusicStream;
use crate::output::MUSIC_FADE;

/// Most of the piece's frames for one of the output's: an MP3 at 48 kHz
/// played at 3 kHz, the slowest a browser's output runs, is 16.
const MAX_STEP: f64 = 64.0;

/// Where music's frames come from: an MP3 file, or a test's samples.
pub(crate) trait Frames: Send {
    /// Frames per second.
    fn sample_rate(&self) -> u32;

    /// Appends the next frames to `out`; false at the end.
    fn read(&mut self, out: &mut Vec<Frame>) -> Result<bool, AudioError>;

    /// Goes back to the start.
    fn rewind(&mut self) -> Result<(), AudioError>;
}

impl Frames for MusicStream {
    fn sample_rate(&self) -> u32 {
        MusicStream::sample_rate(self)
    }

    fn read(&mut self, out: &mut Vec<Frame>) -> Result<bool, AudioError> {
        self.read_frame(out)
    }

    fn rewind(&mut self) -> Result<(), AudioError> {
        MusicStream::rewind(self)
    }
}

/// What a playing piece and its handle share.
#[derive(Default)]
struct Shared {
    /// Asked to fade out and end.
    stop: AtomicBool,
    /// The error it stopped on, until taken.
    error: Mutex<Option<AudioError>>,
}

/// A piece of music to play in place: what is handed to kira.
pub(crate) struct InPlace<F> {
    frames: F,
}

impl<F: Frames> InPlace<F> {
    pub(crate) fn new(frames: F) -> Self {
        Self { frames }
    }
}

impl<F: Frames + 'static> SoundData for InPlace<F> {
    type Error = AudioError;
    type Handle = InPlaceHandle;

    fn into_sound(self) -> Result<(Box<dyn Sound>, Self::Handle), Self::Error> {
        let (playing, handle) = Playing::start(self.frames)?;
        Ok((Box::new(playing), handle))
    }
}

/// A piece of music playing in place, to stop it or hear why it stopped.
pub(crate) struct InPlaceHandle {
    shared: Arc<Shared>,
}

impl InPlaceHandle {
    /// Fades the music out, then it ends.
    pub(crate) fn stop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }

    /// The error the music stopped on, once.
    pub(crate) fn pop_error(&mut self) -> Option<AudioError> {
        self.shared.error.lock().ok()?.take()
    }
}

/// The music as kira mixes it.
struct Playing<F> {
    frames: F,
    shared: Arc<Shared>,
    /// The piece's frames per second.
    rate: f64,
    /// The MP3 frame being played, and the next of its frames.
    decoded: Vec<Frame>,
    next: usize,
    /// The last four of the piece's frames: the output is between the
    /// second and the third, `fraction` of the way.
    recent: [Frame; 4],
    fraction: f64,
    /// The fade, in decibels: from silence up to 0, and back down to end.
    level: f32,
    stopping: bool,
    done: bool,
}

impl<F: Frames> Playing<F> {
    /// The piece from its start, silent until it fades in, and its handle.
    fn start(frames: F) -> Result<(Self, InPlaceHandle), AudioError> {
        let rate = f64::from(frames.sample_rate());
        if !rate.is_normal() {
            return Err(AudioError::Mp3("no sample rate".to_owned()));
        }
        let shared = Arc::new(Shared::default());
        let playing = Self {
            frames,
            shared: Arc::clone(&shared),
            rate,
            // An MP3 frame is at most 1,152 frames.
            decoded: Vec::with_capacity(1152),
            next: 0,
            recent: [Frame::ZERO; 4],
            fraction: 0.0,
            level: Decibels::SILENCE.0,
            stopping: false,
            done: false,
        };
        Ok((playing, InPlaceHandle { shared }))
    }

    /// The piece's next frame: from the start again at its end; silence
    /// once it ends for good (nothing to play, or an error, kept for the
    /// handle).
    fn next_frame(&mut self) -> Frame {
        if self.next >= self.decoded.len() {
            self.decoded.clear();
            self.next = 0;
            match self.refill() {
                Ok(true) => {}
                Ok(false) => self.done = true,
                Err(error) => {
                    if let Ok(mut slot) = self.shared.error.lock() {
                        slot.get_or_insert(error);
                    }
                    self.done = true;
                }
            }
        }
        let frame = self.decoded.get(self.next).copied().unwrap_or(Frame::ZERO);
        self.next = self.next.saturating_add(1);
        frame
    }

    /// Decodes the next frames; at the end, from the start again. False if
    /// even the start has nothing.
    fn refill(&mut self) -> Result<bool, AudioError> {
        if self.frames.read(&mut self.decoded)? {
            return Ok(true);
        }
        self.frames.rewind()?;
        self.frames.read(&mut self.decoded)
    }
}

impl<F: Frames> Sound for Playing<F> {
    fn process(&mut self, out: &mut [Frame], dt: f64, _info: &Info) {
        if self.shared.stop.load(Ordering::Relaxed) {
            self.stopping = true;
        }
        // The piece's frames for each of the output's, and the fade's
        // decibels.
        let step = self.rate * dt;
        if !step.is_finite() || step <= 0.0 || step > MAX_STEP {
            // Not a rate sound is heard at (kira's mock backend runs at
            // 1 Hz): silence, rather than decoding the piece for nothing.
            out.fill(Frame::ZERO);
            return;
        }
        let fade = (-f64::from(Decibels::SILENCE.0) * dt / MUSIC_FADE.as_secs_f64()) as f32;
        for frame in out {
            if self.done {
                *frame = Frame::ZERO;
                continue;
            }
            let [previous, current, next, after] = self.recent;
            *frame = interpolate_frame(previous, current, next, after, self.fraction as f32)
                * Decibels(self.level).as_amplitude();
            if self.stopping {
                self.level -= fade;
                if self.level <= Decibels::SILENCE.0 {
                    self.done = true;
                }
            } else {
                self.level = (self.level + fade).min(0.0);
            }
            self.fraction += step;
            while self.fraction >= 1.0 && !self.done {
                self.fraction -= 1.0;
                let [_, current, next, after] = self.recent;
                self.recent = [current, next, after, self.next_frame()];
            }
        }
    }

    fn finished(&self) -> bool {
        self.done
    }
}

#[cfg(test)]
mod tests {
    use kira::info::MockInfoBuilder;

    use super::*;

    /// The output's rate in these tests.
    const OUTPUT: f64 = 48_000.0;

    /// A piece of `len` frames at `rate`, each 0.5 on both sides, given an
    /// MP3 frame's worth at a time; it fails once `fail_after` frames are
    /// given.
    struct Piece {
        rate: u32,
        len: usize,
        at: usize,
        given: usize,
        rewinds: usize,
        fail_after: Option<usize>,
    }

    impl Piece {
        fn new(rate: u32, len: usize) -> Self {
            Self {
                rate,
                len,
                at: 0,
                given: 0,
                rewinds: 0,
                fail_after: None,
            }
        }
    }

    impl Frames for Piece {
        fn sample_rate(&self) -> u32 {
            self.rate
        }

        fn read(&mut self, out: &mut Vec<Frame>) -> Result<bool, AudioError> {
            if self.fail_after.is_some_and(|after| self.given >= after) {
                return Err(AudioError::Mp3("a damaged frame".to_owned()));
            }
            let count = 1152.min(self.len - self.at);
            if count == 0 {
                return Ok(false);
            }
            out.extend(std::iter::repeat_n(Frame::from_mono(0.5), count));
            self.at += count;
            self.given += count;
            Ok(true)
        }

        fn rewind(&mut self) -> Result<(), AudioError> {
            self.at = 0;
            self.rewinds += 1;
            Ok(())
        }
    }

    /// Mixes `seconds` of the piece at [`OUTPUT`], in blocks as kira asks.
    fn mix(playing: &mut Playing<Piece>, seconds: f64) -> Vec<Frame> {
        let info = MockInfoBuilder::new().build();
        let mut out = vec![Frame::ZERO; (seconds * OUTPUT) as usize];
        for block in out.chunks_mut(512) {
            playing.process(block, 1.0 / OUTPUT, &info);
        }
        out
    }

    #[test]
    fn music_fades_in_from_silence() {
        let (mut playing, _handle) = Playing::start(Piece::new(48_000, 1_000_000)).unwrap();
        let first = mix(&mut playing, 1.0);
        assert_eq!(first[0], Frame::ZERO);
        assert!(first[12_000].left < first[36_000].left);
        // Halfway through the fade, halfway in decibels: −30 dB.
        let halfway = 0.5 * 10f32.powf(-30.0 / 20.0);
        assert!(
            (first[47_999].left - halfway).abs() < 1e-3,
            "{:?}",
            first[47_999]
        );
        let rest = mix(&mut playing, 1.5);
        assert!((rest.last().unwrap().left - 0.5).abs() < 1e-6);
        assert!(!playing.finished());
    }

    #[test]
    fn music_is_resampled_to_the_output() {
        for rate in [24_000, 44_100] {
            let (mut playing, _handle) = Playing::start(Piece::new(rate, 1_000_000)).unwrap();
            mix(&mut playing, 1.0);
            // A second's worth read, give or take an MP3 frame.
            let read = playing.frames.given;
            let rate = rate as usize;
            assert!((rate..rate + 1152).contains(&read), "{rate}: {read}");
        }
    }

    #[test]
    fn music_plays_over_and_over() {
        let (mut playing, _handle) = Playing::start(Piece::new(48_000, 10_000)).unwrap();
        let out = mix(&mut playing, 3.0);
        // 3 s of a 10,000-frame piece: from the start 14 times.
        assert_eq!(playing.frames.rewinds, 14);
        assert!(!playing.finished());
        assert!((out.last().unwrap().left - 0.5).abs() < 1e-6);
    }

    #[test]
    fn stopped_music_fades_out_then_ends() {
        let (mut playing, mut handle) = Playing::start(Piece::new(48_000, 1_000_000)).unwrap();
        mix(&mut playing, 2.5);
        handle.stop();
        let out = mix(&mut playing, 1.0);
        assert!(out[0].left > out[24_000].left && out[24_000].left > 0.0);
        assert!(!playing.finished());
        let out = mix(&mut playing, 1.1);
        assert!(playing.finished());
        assert_eq!(*out.last().unwrap(), Frame::ZERO);
        assert!(handle.pop_error().is_none());
    }

    #[test]
    fn an_error_ends_the_music_and_is_told_once() {
        let mut piece = Piece::new(48_000, 1_000_000);
        piece.fail_after = Some(5_000);
        let (mut playing, mut handle) = Playing::start(piece).unwrap();
        let out = mix(&mut playing, 1.0);
        assert!(playing.finished());
        assert_eq!(*out.last().unwrap(), Frame::ZERO);
        assert!(matches!(handle.pop_error(), Some(AudioError::Mp3(_))));
        assert!(handle.pop_error().is_none());
    }

    #[test]
    fn an_output_too_slow_to_hear_is_left_silent() {
        let (mut playing, _handle) = Playing::start(Piece::new(44_100, 1_000_000)).unwrap();
        let info = MockInfoBuilder::new().build();
        let mut out = [Frame::from_mono(1.0); 8];
        playing.process(&mut out, 1.0, &info);
        assert_eq!(out, [Frame::ZERO; 8]);
        assert_eq!(playing.frames.given, 0, "nothing decoded");
        assert!(!playing.finished());
    }

    #[test]
    fn nothing_to_play_ends_at_once() {
        let (mut playing, mut handle) = Playing::start(Piece::new(48_000, 0)).unwrap();
        mix(&mut playing, 0.01);
        assert!(playing.finished());
        assert!(handle.pop_error().is_none());
        assert!(Playing::start(Piece::new(0, 10)).is_err());
    }
}
