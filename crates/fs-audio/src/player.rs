//! Audio playback through cpal. The player is the editor's clock: the GUI
//! polls [`Player::position`] to move the video and the audio cursor.
//!
//! The device runs at its own rate; the track is resampled linearly in the
//! callback. The audible position is extrapolated from the last callback's
//! playback timestamp so the cursor moves smoothly between callbacks, and it
//! never runs back while a range plays.
//!
//! A track kept in stereo plays its left and right on the device's first two
//! channels, and a mono one the same samples on both; the channels a device
//! has beyond the front pair stay silent, as they do for any stereo sound.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::*};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

use crate::pcm::PcmBuffer;

#[derive(Debug, thiserror::Error)]
pub enum PlayerError {
    #[error("no audio output device")]
    NoDevice,
    #[error("audio device error: {0}")]
    Device(String),
}

impl From<cpal::Error> for PlayerError {
    fn from(e: cpal::Error) -> Self {
        PlayerError::Device(e.to_string())
    }
}

/// What the position heard is worked out from: where the last buffer began in the track and
/// when that is heard, both of one buffer of one `play`, and the furthest position told so far.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Clock {
    /// The `seek_gen` of the `play` this is the clock of: a buffer of the one before, noted
    /// late, is not taken.
    generation: u64,
    /// Source position of the first frame of the last buffer.
    pos: f64,
    /// Wall-clock nanoseconds (since `epoch`) when that frame becomes audible; `i64::MAX`
    /// before the first buffer.
    audible_ns: i64,
    /// The furthest position told since the `play`; the next one is never before it. The
    /// device's word on when a buffer will be heard wavers by milliseconds from one buffer to
    /// the next, more on a busy machine, and a position gone back over a frame's boundary
    /// would show the frame before once more.
    heard: i64,
}

impl Clock {
    /// Of a `play` from `start`, none of its buffers noted yet.
    fn started(generation: u64, start: i64) -> Self {
        Self {
            generation,
            pos: start as f64,
            audible_ns: i64::MAX,
            heard: start,
        }
    }

    /// The callback's note of a buffer of the play `generation`.
    fn buffer(&mut self, generation: u64, pos: f64, audible_ns: i64) {
        if generation == self.generation {
            (self.pos, self.audible_ns) = (pos, audible_ns);
        }
    }

    /// The sample heard at `now_ns` of a track of `rate` samples a second, within `start..=end`.
    fn heard_at(&mut self, now_ns: i64, rate: u32, start: i64, end: i64) -> i64 {
        let ahead = if self.audible_ns == i64::MAX {
            0.0
        } else {
            (now_ns - self.audible_ns).max(0) as f64 * 1e-9 * rate as f64
        };
        let now = (self.pos + ahead) as i64;
        self.heard = self.heard.max(now).clamp(start, end.max(start));
        self.heard
    }
}

/// State shared with the audio callback. Positions are in source samples.
struct Shared {
    playing: AtomicBool,
    /// Bumped by `play` so the callback picks up a new start position.
    seek_gen: AtomicU64,
    /// The `seek_gen` of the range the callback played to its end (`u64::MAX`: none). A flag
    /// the callback cleared could switch off a `play` that came while it filled its buffer.
    done_gen: AtomicU64,
    seek_to: AtomicI64,
    end: AtomicI64,
    volume: AtomicU32,
    /// Under a lock, so that a position is worked out from the place and the time of one
    /// buffer and never from one buffer's place and another's time. The callback only tries
    /// the lock, as it must not wait: a buffer it could not note is no loss, the position
    /// being extrapolated from the buffer before just as well.
    clock: Mutex<Clock>,
    epoch: Instant,
    /// The device is gone or is no longer the one the system plays on: nothing more will be
    /// heard of this stream, and no buffer of it will say that a range ended.
    lost: AtomicBool,
}

impl Shared {
    fn clock(&self) -> MutexGuard<'_, Clock> {
        self.clock.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Player {
    pcm: PcmBuffer,
    shared: Arc<Shared>,
    device_rate: u32,
    device_name: String,
    _stream: cpal::Stream,
}

/// Names of the available output devices.
pub fn output_devices() -> Vec<String> {
    let host = cpal::default_host();
    host.output_devices()
        .map(|it| {
            it.filter_map(|d| d.description().ok().map(|n| n.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

impl Player {
    /// Open the default output device (or the one whose name matches
    /// `device`).
    pub fn new(pcm: PcmBuffer, device: Option<&str>) -> Result<Self, PlayerError> {
        let host = cpal::default_host();
        let dev = match device {
            Some(name) => host
                .output_devices()?
                .find(|d| d.description().is_ok_and(|n| n.to_string() == name))
                .or_else(|| host.default_output_device()),
            None => host.default_output_device(),
        }
        .ok_or(PlayerError::NoDevice)?;
        let device_name = dev.description().map(|n| n.to_string()).unwrap_or_default();
        // prefer the track's own rate when the device supports it
        let supported = dev.default_output_config()?;
        let cfg = dev
            .supported_output_configs()
            .ok()
            .and_then(|mut it| {
                it.find(|c| {
                    c.sample_format() == supported.sample_format()
                        && c.channels() == supported.channels()
                        && (c.min_sample_rate()..=c.max_sample_rate()).contains(&pcm.rate())
                })
            })
            .map(|c| c.with_sample_rate(pcm.rate()))
            .unwrap_or(supported);
        let shared = Arc::new(Shared {
            playing: AtomicBool::new(false),
            seek_gen: AtomicU64::new(0),
            done_gen: AtomicU64::new(u64::MAX),
            seek_to: AtomicI64::new(0),
            end: AtomicI64::new(0),
            volume: AtomicU32::new(1f32.to_bits()),
            clock: Mutex::new(Clock::started(0, 0)),
            epoch: Instant::now(),
            lost: AtomicBool::new(false),
        });
        let device_rate = cfg.sample_rate();
        let stream = match cfg.sample_format() {
            SampleFormat::F32 => build::<f32>(&dev, &cfg.config(), &pcm, &shared)?,
            SampleFormat::I16 => build::<i16>(&dev, &cfg.config(), &pcm, &shared)?,
            SampleFormat::I32 => build::<i32>(&dev, &cfg.config(), &pcm, &shared)?,
            SampleFormat::U16 => build::<u16>(&dev, &cfg.config(), &pcm, &shared)?,
            SampleFormat::F64 => build::<f64>(&dev, &cfg.config(), &pcm, &shared)?,
            f => {
                return Err(PlayerError::Device(format!(
                    "unsupported sample format {f:?}"
                )));
            }
        };
        stream.play()?;
        Ok(Self {
            pcm,
            shared,
            device_rate,
            device_name,
            _stream: stream,
        })
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }
    pub fn device_rate(&self) -> u32 {
        self.device_rate
    }
    pub fn pcm(&self) -> &PcmBuffer {
        &self.pcm
    }

    /// Play samples `[start, end)`.
    pub fn play(&self, start: i64, end: i64) {
        let s = &self.shared;
        let start = start.max(0);
        // held from before the callback can see the new range until the clock is this play's:
        // no position is told of the old clock with the new range
        let mut clock = s.clock();
        s.seek_to.store(start, SeqCst);
        s.end.store(end.min(self.pcm.len()), SeqCst);
        *clock = Clock::started(s.seek_gen.fetch_add(1, SeqCst) + 1, start);
        s.playing.store(true, SeqCst);
    }

    /// Play from `start_ms` to `end_ms`.
    pub fn play_ms(&self, start_ms: i64, end_ms: i64) {
        self.play(
            self.pcm.ms_to_sample(start_ms),
            self.pcm.ms_to_sample(end_ms),
        );
    }

    pub fn stop(&self) {
        self.shared.playing.store(false, SeqCst);
    }

    /// Move the end of the range being played (dragging a marker while playing).
    pub fn set_end(&self, end: i64) {
        self.shared.end.store(end.min(self.pcm.len()), SeqCst);
    }

    pub fn set_end_ms(&self, end_ms: i64) {
        self.set_end(self.pcm.ms_to_sample(end_ms));
    }

    pub fn end(&self) -> i64 {
        self.shared.end.load(SeqCst)
    }

    pub fn is_playing(&self) -> bool {
        let s = &self.shared;
        s.playing.load(SeqCst)
            && s.done_gen.load(SeqCst) != s.seek_gen.load(SeqCst)
            && !self.is_lost()
    }

    /// Whether the output device went away (headphones pulled out) or another one became the
    /// system's default since this player was made: it plays nothing any more, and a new one,
    /// on the device there is now, takes its place.
    pub fn is_lost(&self) -> bool {
        self.shared.lost.load(SeqCst)
    }

    pub fn set_volume(&self, v: f32) {
        self.shared
            .volume
            .store(v.clamp(0.0, 4.0).to_bits(), SeqCst);
    }

    /// Sample currently heard: the range's start until its first buffer is, and from one call
    /// to the next never an earlier one while the range plays.
    pub fn position(&self) -> i64 {
        let s = &self.shared;
        let mut clock = s.clock();
        let now = s.epoch.elapsed().as_nanos() as i64;
        clock.heard_at(
            now,
            self.pcm.rate(),
            s.seek_to.load(SeqCst),
            s.end.load(SeqCst),
        )
    }

    pub fn position_ms(&self) -> i64 {
        self.pcm.sample_to_ms(self.position())
    }
}

fn build<T>(
    dev: &cpal::Device,
    cfg: &cpal::StreamConfig,
    pcm: &PcmBuffer,
    shared: &Arc<Shared>,
) -> Result<cpal::Stream, PlayerError>
where
    T: SizedSample + FromSample<f32>,
{
    let pcm = pcm.clone();
    let sh = shared.clone();
    let channels = cfg.channels as usize;
    let step = pcm.rate() as f64 / cfg.sample_rate as f64;
    let mut gen_seen = u64::MAX;
    let mut pos = 0f64;
    let data_cb = move |out: &mut [T], info: &cpal::OutputCallbackInfo| {
        // read again when a `play` came in between: its range, not the last one's position
        // with the new end
        let (g, playing, end) = loop {
            let g = sh.seek_gen.load(Acquire);
            if g != gen_seen {
                gen_seen = g;
                pos = sh.seek_to.load(Acquire) as f64;
            }
            let playing = sh.playing.load(Acquire) && sh.done_gen.load(Acquire) != g;
            let end = sh.end.load(Acquire) as f64;
            if sh.seek_gen.load(Acquire) == g {
                break (g, playing, end);
            }
        };
        let vol = f32::from_bits(sh.volume.load(Relaxed));
        if playing {
            // when the first frame of this buffer will be heard
            let ts = info.timestamp();
            let latency = ts
                .playback
                .checked_duration_since(ts.callback)
                .unwrap_or_default();
            let audible = sh.epoch.elapsed() + latency;
            // after a `play` since, the clock is that play's and does not take this buffer
            if let Ok(mut clock) = sh.clock.try_lock() {
                clock.buffer(g, pos, audible.as_nanos() as i64);
            }
        }
        let samples = pcm.samples();
        // the side is read after the samples: it has one for each of them
        let side = (channels > 1).then(|| pcm.side()).flatten();
        let side = side.map(|s| &s[..samples.len()]);
        let mut finished = !playing;
        for frame in out.chunks_mut(channels) {
            let (left, right) = if finished || pos >= end {
                finished = true;
                (0.0, 0.0)
            } else {
                let i = pos.floor() as usize;
                let t = (pos - i as f64) as f32;
                let at = |of: &[i16]| {
                    let a = of.get(i).copied().unwrap_or(0) as f32;
                    let b = of.get(i + 1).copied().unwrap_or(0) as f32;
                    (a + (b - a) * t) / 32768.0 * vol
                };
                pos += step;
                let mid = at(samples);
                side.map_or((mid, mid), |s| stereo(mid, at(s)))
            };
            let of = |v: f32| T::from_sample(v.clamp(-1.0, 1.0));
            match frame {
                [l, r, rest @ ..] => {
                    (*l, *r) = (of(left), of(right));
                    rest.fill(of(0.0));
                }
                // one channel: there is no side, both are the sample
                rest => rest.fill(of(left)),
            }
        }
        if playing && finished {
            sh.done_gen.store(g, Release);
        }
    };
    let sh = shared.clone();
    let err_cb = move |e: cpal::Error| {
        if ends_stream(e.kind()) {
            sh.lost.store(true, SeqCst);
        }
        eprintln!("audio stream error: {e}");
    };
    Ok(dev.build_output_stream::<T, _, _>(*cfg, data_cb, err_cb, None)?)
}

/// Whether a stream that reported this error plays no more. A glitch, a thread without its
/// real-time priority and a stream that followed the default device to another one go on.
fn ends_stream(kind: cpal::ErrorKind) -> bool {
    use cpal::ErrorKind::*;
    !matches!(kind, Xrun | RealtimeDenied | DeviceChanged)
}

/// Left and right of a sample and its side.
fn stereo(mid: f32, side: f32) -> (f32, f32) {
    (mid + side, mid - side)
}

#[cfg(test)]
mod tests {
    use super::Clock;

    const MS: i64 = 1_000_000;

    #[test]
    fn the_position_waits_at_the_start_for_the_first_buffer() {
        let mut c = Clock::started(1, 4800);
        assert_eq!(c.heard_at(0, 48000, 4800, 96000), 4800);
        assert_eq!(c.heard_at(50 * MS, 48000, 4800, 96000), 4800);
        // the first buffer will be heard at 60 ms: the start till then, and on from it after
        c.buffer(1, 4800.0, 60 * MS);
        assert_eq!(c.heard_at(55 * MS, 48000, 4800, 96000), 4800);
        assert_eq!(c.heard_at(70 * MS, 48000, 4800, 96000), 4800 + 480);
    }

    #[test]
    fn the_position_never_runs_back() {
        let mut c = Clock::started(1, 0);
        c.buffer(1, 0.0, 0);
        assert_eq!(c.heard_at(10 * MS, 48000, 0, 96000), 480);
        // the next buffer, 480 samples on, is said to be heard at 12 ms and not at the 10 the
        // last one led to: 2 ms behind what was told already
        c.buffer(1, 480.0, 12 * MS);
        assert_eq!(c.heard_at(11 * MS, 48000, 0, 96000), 480);
        assert_eq!(c.heard_at(12 * MS, 48000, 0, 96000), 480);
        assert_eq!(c.heard_at(14 * MS, 48000, 0, 96000), 576);
        // and one said to be heard earlier moves it on at once
        c.buffer(1, 960.0, 14 * MS);
        assert_eq!(c.heard_at(15 * MS, 48000, 0, 96000), 1008);
    }

    #[test]
    fn a_buffer_of_the_play_before_is_not_taken() {
        let mut c = Clock::started(1, 0);
        c.buffer(1, 48000.0, 0);
        assert_eq!(c.heard_at(0, 48000, 0, 96000), 48000);
        // played again from an earlier place while the callback was filling a buffer
        c = Clock::started(2, 2400);
        c.buffer(1, 48480.0, 10 * MS);
        assert_eq!(c.heard_at(20 * MS, 48000, 2400, 96000), 2400);
        c.buffer(2, 2400.0, 30 * MS);
        assert_eq!(c.heard_at(40 * MS, 48000, 2400, 96000), 2880);
    }

    #[test]
    fn the_position_stays_within_the_range() {
        let mut c = Clock::started(1, 1000);
        c.buffer(1, 1000.0, 0);
        assert_eq!(c.heard_at(1000 * MS, 48000, 1000, 5000), 5000);
        // the end drawn back while it plays: no further than it
        assert_eq!(c.heard_at(1000 * MS, 48000, 1000, 3000), 3000);
        // an end before the start is the start
        assert_eq!(c.heard_at(1000 * MS, 48000, 1000, 0), 1000);
    }

    #[test]
    fn a_stream_ends_with_its_device() {
        use cpal::ErrorKind::*;
        // the default device changed or went: WASAPI's stream stays with the one it was made for
        for kind in [DeviceNotAvailable, StreamInvalidated, BackendError] {
            assert!(super::ends_stream(kind), "{kind:?}");
        }
        for kind in [Xrun, RealtimeDenied, DeviceChanged] {
            assert!(!super::ends_stream(kind), "{kind:?}");
        }
    }

    #[test]
    fn left_and_right_of_mid_and_side() {
        // (L + R) / 2 and (L - R) / 2 give L and R back
        for (l, r) in [(1.0f32, -1.0f32), (0.25, 0.75), (0.0, 0.0), (-0.5, -0.5)] {
            assert_eq!(super::stereo((l + r) / 2.0, (l - r) / 2.0), (l, r));
        }
    }
}
