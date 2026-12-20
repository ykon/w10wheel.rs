//! The notch sound: a click played for each notch of the vertical wheel sent in Real Wheel Mode
//! (an option, with its sound and its volume), as the Java and .NET versions (NotchSound).
//! Synthesized, no sound file: the same samples in each version of W10Wheel (the noise made by
//! xorshift32). Played as a WAV in memory by PlaySound (winmm) on a thread of its own: the hook
//! thread only counts the notches (play), it never waits for the sound. PlaySound plays one sound
//! at a time, a new one stops the one playing: the notches of a move are one sound, a click each,
//! CLICK_INTERVAL_MS apart (no more than MAX_CLICKS). Sounds started faster than it can play them
//! are queued by Windows instead, and go on after the scroll (for seconds): the player starts them
//! SOUND_INTERVAL apart at least. So a fast scroll plays fewer clicks than its notches (those over
//! MAX_CLICKS, and those of a sound stopped by the next): not heard as wrong, the clicks need not
//! match the notches exactly.

use std::f64::consts::PI;
use std::sync::{Condvar, Mutex, Once};
use std::thread;
use std::time::Duration;

use crate::config::{Config, NOTCH_SOUND_VOLUME_RANGE, NotchSoundKind};
use crate::win32;

pub const SAMPLE_RATE: u32 = 48_000;
pub const MAX_CLICKS: usize = 4;
pub const CLICK_INTERVAL_MS: f64 = 15.0;
/// Measured (.NET version): sounds started every 20 ms are not queued, every 8 ms they are
const SOUND_INTERVAL: Duration = Duration::from_millis(30);

/// The settings of the notch sound, as the hook thread plays it
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotchSoundConfig {
    pub enabled: bool,
    pub kind: NotchSoundKind,
    pub volume: i32,
}

impl NotchSoundConfig {
    pub fn from_config(config: &Config) -> Self {
        Self {
            enabled: config.notch_sound,
            kind: config.notch_sound_type,
            volume: config.notch_sound_volume,
        }
    }
}

fn samples(ms: f64) -> usize {
    (f64::from(SAMPLE_RATE) * ms / 1000.0) as usize
}

/// White noise (-1 to 1) of xorshift32 from seed (not 0)
fn noise(seed: u32, n: usize) -> Vec<f64> {
    let mut s = seed;
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            f64::from(s) / f64::from(u32::MAX) * 2.0 - 1.0
        })
        .collect()
}

/// A band-pass filter (biquad, 0 dB at its center f0)
fn band_pass(f0: f64, q: f64, x: &[f64]) -> Vec<f64> {
    let w0 = 2.0 * PI * f0 / f64::from(SAMPLE_RATE);
    let alpha = w0.sin() / (2.0 * q);
    let a0 = 1.0 + alpha;
    let b0 = alpha / a0;
    let b2 = -alpha / a0;
    let a1 = -2.0 * w0.cos() / a0;
    let a2 = (1.0 - alpha) / a0;
    let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
    x.iter()
        .map(|&xi| {
            let v = b0 * xi + b2 * x2 - a1 * y1 - a2 * y2;
            x2 = x1;
            x1 = xi;
            y2 = y1;
            y1 = v;
            v
        })
        .collect()
}

/// An attack of 0.15 ms, then an exponential decay of the time constant tau (ms)
fn decay(tau: f64, x: &[f64]) -> Vec<f64> {
    x.iter()
        .enumerate()
        .map(|(i, &v)| {
            let t = i as f64 * 1000.0 / f64::from(SAMPLE_RATE);
            v * (t / 0.15).min(1.0) * (-t / tau).exp()
        })
        .collect()
}

fn scale(k: f64, x: &[f64]) -> Vec<f64> {
    x.iter().map(|v| v * k).collect()
}

fn delay(n: usize, x: &[f64]) -> Vec<f64> {
    let mut res = vec![0.0; n];
    res.extend_from_slice(x);
    res
}

fn add(a: &[f64], b: &[f64]) -> Vec<f64> {
    (0..a.len().max(b.len()))
        .map(|i| a.get(i).unwrap_or(&0.0) + b.get(i).unwrap_or(&0.0))
        .collect()
}

/// One click of the kind: its peak 1, its end faded out over 1 ms
pub fn synthesize(kind: NotchSoundKind) -> Vec<f64> {
    let raw = match kind {
        NotchSoundKind::Ratchet => add(
            &decay(0.5, &band_pass(3200.0, 2.0, &noise(4, samples(4.0)))),
            &delay(
                samples(2.5),
                &scale(
                    0.6,
                    &decay(0.7, &band_pass(3200.0, 2.0, &noise(5, samples(6.0)))),
                ),
            ),
        ),
        NotchSoundKind::Click => decay(1.5, &band_pass(2500.0, 1.0, &noise(2, samples(12.0)))),
        NotchSoundKind::Plastic => {
            let n = decay(2.0, &noise(6, samples(15.0)));
            add(
                &band_pass(2200.0, 8.0, &n),
                &scale(0.7, &band_pass(5500.0, 6.0, &n)),
            )
        }
    };
    let peak = raw.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    let fade = samples(1.0);
    let len = raw.len();
    raw.iter()
        .enumerate()
        .map(|(i, &v)| {
            let f = if i + fade >= len {
                (len - i) as f64 / fade as f64
            } else {
                1.0
            };
            v / peak * f
        })
        .collect()
}

/// n clicks (at least one), CLICK_INTERVAL_MS apart
pub fn clicks(click: &[f64], n: usize) -> Vec<f64> {
    let interval = samples(CLICK_INTERVAL_MS);
    let mut res = vec![0.0; (n.max(1) - 1) * interval + click.len()];
    for k in 0..n.max(1) {
        for (i, v) in click.iter().enumerate() {
            res[k * interval + i] += v;
        }
    }
    res
}

/// The peak of a volume (1 to 100): its square, as the loudness heard follows it better than the
/// volume itself (50: a quarter of the full scale)
pub fn amplitude_of_volume(volume: i32) -> f64 {
    let v = f64::from(volume.clamp(
        *NOTCH_SOUND_VOLUME_RANGE.start(),
        *NOTCH_SOUND_VOLUME_RANGE.end(),
    )) / 100.0;
    v * v
}

/// A WAV file image (PCM, 16 bits, mono) of x at the amplitude. Rounded half to even, as .NET
/// (Math.Round) and Java (Math.rint): the same samples.
pub fn wav_image(x: &[f64], amplitude: f64) -> Vec<u8> {
    let data = (x.len() * 2) as u32;
    let mut w = Vec::with_capacity(44 + x.len() * 2);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data).to_le_bytes());
    w.extend_from_slice(b"WAVE");
    w.extend_from_slice(b"fmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&1u16.to_le_bytes()); // mono
    w.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    w.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data.to_le_bytes());
    for v in x {
        let s = ((v * amplitude).clamp(-1.0, 1.0) * 32767.0).round_ties_even() as i16;
        w.extend_from_slice(&s.to_le_bytes());
    }
    w
}

/// What the player plays next: the notches not played yet, with the sound and the volume of the
/// last request. Those of a preview are kept until it is played: the hook thread may still have
/// the settings before (the dialog's change is sent to it, see EngineControl::set_config).
#[derive(Debug, PartialEq, Eq)]
struct Request {
    pending: usize,
    kind: NotchSoundKind,
    volume: i32,
    preview: bool,
}

impl Request {
    const fn new() -> Self {
        Self {
            pending: 0,
            kind: NotchSoundKind::Ratchet,
            volume: 50,
            preview: false,
        }
    }

    fn add_notches(&mut self, n: usize, kind: NotchSoundKind, volume: i32) {
        self.pending = self.pending.saturating_add(n);
        if !self.preview {
            self.kind = kind;
            self.volume = volume;
        }
    }

    fn add_preview(&mut self, kind: NotchSoundKind, volume: i32) {
        self.pending = self.pending.max(1);
        self.kind = kind;
        self.volume = volume;
        self.preview = true;
    }

    /// The clicks to play now (none if 0), with their sound and volume
    fn take(&mut self) -> (usize, NotchSoundKind, i32) {
        self.preview = false;
        (std::mem::take(&mut self.pending), self.kind, self.volume)
    }
}

static REQUEST: Mutex<Request> = Mutex::new(Request::new());
static WAKE: Condvar = Condvar::new();
static PLAYER: Once = Once::new();

/// The sounds of 1 to MAX_CLICKS clicks of a kind at a volume, as WAV images (PlaySound reads one
/// while it plays: never dropped while it may)
struct Sounds {
    kind: NotchSoundKind,
    volume: i32,
    images: Vec<Vec<u8>>,
}

impl Sounds {
    fn new(kind: NotchSoundKind, volume: i32) -> Self {
        let click = synthesize(kind);
        let amplitude = amplitude_of_volume(volume);
        let images = (1..=MAX_CLICKS)
            .map(|n| wav_image(&clicks(&click, n), amplitude))
            .collect();
        Self {
            kind,
            volume,
            images,
        }
    }
}

fn player_loop() {
    let mut current: Option<Sounds> = None;
    // The sounds before current: dropped when the next are made (stopped before current was
    // made, no longer read)
    let mut _previous: Option<Sounds> = None;
    loop {
        let (n, kind, volume) = {
            let mut req = REQUEST.lock().unwrap_or_else(|e| e.into_inner());
            while req.pending == 0 {
                req = WAKE.wait(req).unwrap_or_else(|e| e.into_inner());
            }
            req.take()
        };
        if !current
            .as_ref()
            .is_some_and(|s| s.kind == kind && s.volume == volume)
        {
            // The sound playing stopped before its sounds are kept as previous (dropped at the
            // next change)
            win32::stop_sound();
            _previous = current.replace(Sounds::new(kind, volume));
        }
        if let Some(sounds) = &current {
            let image = &sounds.images[n.min(MAX_CLICKS) - 1];
            // SAFETY: the image is kept (current, then previous) until a later play stops it
            unsafe { win32::play_sound_async(image) };
        }
        // The notches meanwhile are played as one sound, next
        thread::sleep(SOUND_INTERVAL);
    }
}

/// Started at the first sound. Of the normal priority, as the threads of the hooks and of the
/// sender (a thread made by Windows is, whatever the priority of the thread making it). If it
/// cannot be made, nothing is played.
fn wake_player() {
    PLAYER.call_once(|| {
        let _ = thread::Builder::new()
            .name("NotchSound".into())
            .spawn(player_loop);
    });
    WAKE.notify_one();
}

/// The clicks of n notches (on the hook thread: only counted, played on the player's thread).
/// Those not played yet are played with them, as one sound.
pub fn play(n: usize, kind: NotchSoundKind, volume: i32) {
    if n == 0 {
        return;
    }
    {
        let mut req = REQUEST.lock().unwrap_or_else(|e| e.into_inner());
        req.add_notches(n, kind, volume);
    }
    wake_player();
}

/// One click of the sound and the volume, also when the notch sound is disabled (a change of them
/// in the settings dialog). Not added to the clicks not played yet: changes faster than the player
/// play one click, not several (those not played yet are played with this sound and volume).
pub fn preview(kind: NotchSoundKind, volume: i32) {
    {
        let mut req = REQUEST.lock().unwrap_or_else(|e| e.into_inner());
        req.add_preview(kind, volume);
    }
    wake_player();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_click_is_synthesized_the_same_every_time_its_peak_at_the_full_scale() {
        for kind in NotchSoundKind::ALL {
            let click = synthesize(kind);
            assert_eq!(click, synthesize(kind));
            let peak = click.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
            assert!((peak - 1.0).abs() < 1e-9, "{kind:?}: {peak}");
            // No more than 20 ms (a notch of a fast move is not cut much by the next one)
            assert!((1..=SAMPLE_RATE as usize / 50).contains(&click.len()));
        }
        assert_ne!(
            synthesize(NotchSoundKind::Ratchet),
            synthesize(NotchSoundKind::Click)
        );
    }

    #[test]
    fn the_clicks_of_the_notches_of_a_move_are_click_interval_ms_apart_in_one_sound() {
        let click = synthesize(NotchSoundKind::Click);
        let interval = (f64::from(SAMPLE_RATE) * CLICK_INTERVAL_MS / 1000.0) as usize;
        let three = clicks(&click, 3);
        assert_eq!(three.len(), 2 * interval + click.len());
        assert_eq!(clicks(&click, 1), click);
        assert_eq!(&three[2 * interval..], click.as_slice());
    }

    #[test]
    fn the_wav_image_is_16_bit_mono_pcm_at_the_amplitude_of_the_volume() {
        let click = synthesize(NotchSoundKind::Ratchet);
        let image = wav_image(&click, amplitude_of_volume(50));
        let u16_at = |i: usize| u16::from_le_bytes([image[i], image[i + 1]]);
        let u32_at = |i: usize| u32::from_le_bytes(image[i..i + 4].try_into().unwrap());
        let n = click.len() as u32;
        assert_eq!(&image[0..4], b"RIFF");
        assert_eq!(u32_at(4), 36 + n * 2);
        assert_eq!(&image[8..12], b"WAVE");
        assert_eq!(&image[12..16], b"fmt ");
        assert_eq!(u16_at(20), 1);
        assert_eq!(u16_at(22), 1);
        assert_eq!(u32_at(24), SAMPLE_RATE);
        assert_eq!(u16_at(34), 16);
        assert_eq!(&image[36..40], b"data");
        assert_eq!(u32_at(40), n * 2);
        assert_eq!(image.len(), 44 + click.len() * 2);
        // 50: a quarter of the full scale (the square of the volume)
        let peak = (44..image.len())
            .step_by(2)
            .map(|i| i32::from(i16::from_le_bytes([image[i], image[i + 1]])).abs())
            .max();
        assert_eq!(peak, Some(8192));
        assert_eq!(amplitude_of_volume(100), 1.0);
        assert!((amplitude_of_volume(1) - 0.0001).abs() < 1e-12);
        assert_eq!(amplitude_of_volume(0), amplitude_of_volume(1));
        assert_eq!(amplitude_of_volume(101), 1.0);
    }

    #[test]
    fn a_preview_not_played_yet_keeps_its_sound_over_the_notches_of_the_settings_before() {
        use NotchSoundKind::{Click, Plastic, Ratchet};
        let mut req = Request::new();
        // Notches: the last sound and volume
        req.add_notches(2, Ratchet, 50);
        req.add_notches(1, Click, 60);
        assert_eq!(req.take(), (3, Click, 60));

        // The volume changed to 80 in the dialog, then a move with the settings before (the hook
        // thread does not have the new ones yet): played with the preview's
        req.add_preview(Ratchet, 80);
        req.add_notches(2, Ratchet, 50);
        assert_eq!(req.take(), (3, Ratchet, 80));
        // Once it is played, the notches set them again
        req.add_notches(1, Plastic, 50);
        assert_eq!(req.take(), (1, Plastic, 50));

        // Previews faster than the player: one click of the last
        req.add_preview(Click, 10);
        req.add_preview(Plastic, 20);
        assert_eq!(req.take(), (1, Plastic, 20));
        assert_eq!(req.take().0, 0);
    }

    #[test]
    fn the_noise_is_xorshift32_as_the_java_and_dotnet_versions() {
        // xorshift32 from 1: 270369, 67634689, 2647435461 (Marsaglia)
        let expected: Vec<f64> = [270_369u32, 67_634_689, 2_647_435_461]
            .iter()
            .map(|&s| f64::from(s) / f64::from(u32::MAX) * 2.0 - 1.0)
            .collect();
        assert_eq!(noise(1, 3), expected);
    }
}
