//! Sounds to study to, made on this device: no files, no downloads.
//!
//! Port of the web's `lib/ambient.ts` (tests from `lib/ambient.test.ts`); iOS
//! `Logic/Ambient.swift` is the same. Each sound is a 20-second loop whose
//! tail is faded over its start, so the join can't be heard.

/// One sound in the picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ambience {
    Rain,
    Brown,
    Waves,
}

impl Ambience {
    pub const ALL: [Self; 3] = [Self::Rain, Self::Brown, Self::Waves];

    pub fn id(self) -> &'static str {
        match self {
            Self::Rain => "rain",
            Self::Brown => "brown",
            Self::Waves => "waves",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Rain => "Rain",
            Self::Brown => "Deep noise",
            Self::Waves => "Waves",
        }
    }

    /// What it actually sounds like, for screen readers.
    pub fn hint(self) -> &'static str {
        match self {
            Self::Rain => "Steady rainfall",
            Self::Brown => "Low, even hum",
            Self::Waves => "Slow surf",
        }
    }
}

pub const SAMPLE_RATE: u32 = 24_000;
/// Long enough that the ear stops hearing a repeat.
pub const LOOP_SECONDS: f64 = 20.0;
/// Long enough to hide the seam, short enough not to smear.
pub const FADE_SECONDS: f64 = 0.75;
/// The phones and the web play it quietly; so does this.
pub const VOLUME: f32 = 0.55;

/// Mulberry32: small, seedable, and uniform enough for noise. The web uses
/// `Math.random`; a fixed seed here means the loop can be written to disk
/// once and reused.
pub fn seeded(seed: u32) -> impl FnMut() -> f64 {
    let mut a = seed;
    move || {
        a = a.wrapping_add(0x6d2b_79f5);
        let mut t = (a ^ (a >> 15)).wrapping_mul(1 | a);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

/// One-pole low-pass: lets the rumble through and softens the hiss.
struct LowPass {
    a: f64,
    y: f64,
}

impl LowPass {
    fn new(a: f64) -> Self {
        Self { a, y: 0.0 }
    }
    fn next(&mut self, x: f64) -> f64 {
        self.y += self.a * (x - self.y);
        self.y
    }
}

fn white(rng: &mut impl FnMut() -> f64) -> f64 {
    rng() * 2.0 - 1.0
}

/// `count` samples of one sound, in order.
fn voice(id: Ambience, rng: &mut impl FnMut() -> f64, count: usize) -> Vec<f64> {
    match id {
        // White noise added up, with a leak so it can't drift to one side.
        Ambience::Brown => {
            let mut last = 0.0;
            (0..count)
                .map(|_| {
                    last = (last + 0.02 * white(rng)) / 1.02;
                    last * 3.5
                })
                .collect()
        }
        // A soft hiss, plus droplets: short clicks fired at random, about
        // 2,600 a second, which the ear hears as rain.
        Ambience::Rain => {
            let (mut bed, mut grain, mut drop) = (LowPass::new(0.18), LowPass::new(0.45), 0.0);
            (0..count)
                .map(|_| {
                    if rng() < 0.11 {
                        drop = white(rng);
                    }
                    drop *= 0.86;
                    bed.next(white(rng)) * 1.6 + grain.next(drop) * 0.9
                })
                .collect()
        }
        // Deep noise under a slow swell, about 9.3 seconds long, so the swell
        // and the loop never line up and give away the repeat.
        Ambience::Waves => {
            let (mut last, mut phase, mut surf) = (0.0, 0.0_f64, LowPass::new(0.3));
            let step = 2.0 * std::f64::consts::PI / (9.3 * f64::from(SAMPLE_RATE));
            (0..count)
                .map(|_| {
                    last = (last + 0.02 * white(rng)) / 1.02;
                    phase += step;
                    // A floor of 0.18: the tide going out isn't silence.
                    let swell = 0.18 + 0.82 * ((1.0 - phase.cos()) / 2.0).powf(1.6);
                    (last * 3.2 + surf.next(white(rng)) * 0.35) * swell
                })
                .collect()
        }
    }
}

/// The loop: `seconds` of sound that joins onto itself, levelled so the
/// loudest sample is 0.85 and nothing can clip.
pub fn synthesize(
    id: Ambience,
    mut rng: impl FnMut() -> f64,
    sample_rate: u32,
    seconds: f64,
    fade_seconds: f64,
) -> Vec<f32> {
    let length = (f64::from(sample_rate) * seconds).floor() as usize;
    let fade = ((f64::from(sample_rate) * fade_seconds).floor() as usize).min(length >> 1);
    let raw = voice(id, &mut rng, length + fade);
    let mut out = raw[..length].to_vec();
    for i in 0..fade {
        let t = (i + 1) as f64 / (fade + 1) as f64 * (std::f64::consts::PI / 2.0);
        out[i] = raw[i] * t.sin() + raw[length + i] * t.cos();
    }
    let peak = out.iter().fold(0.0_f64, |m, s| m.max(s.abs()));
    let gain = if peak > 0.0 { 0.85 / peak } else { 1.0 };
    out.into_iter().map(|s| (s * gain) as f32).collect()
}

/// Mono 16-bit PCM, the plainest WAV there is.
pub fn encode_wav(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend(b"RIFF");
    out.extend((36 + data).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16_u32.to_le_bytes());
    out.extend(1_u16.to_le_bytes());
    out.extend(1_u16.to_le_bytes());
    out.extend(sample_rate.to_le_bytes());
    out.extend((sample_rate * 2).to_le_bytes());
    out.extend(2_u16.to_le_bytes());
    out.extend(16_u16.to_le_bytes());
    out.extend(b"data");
    out.extend(data.to_le_bytes());
    for s in samples {
        // Clamp first: past 1 would wrap to the other rail as a crack.
        let v = (f64::from(s.clamp(-1.0, 1.0)) * 32_767.0 + 0.5).floor() as i16;
        out.extend(v.to_le_bytes());
    }
    out
}

/// The whole loop as a WAV, at the quiet level it's played at.
pub fn wav(id: Ambience) -> Vec<u8> {
    let quiet: Vec<f32> = synthesize(id, seeded(7), SAMPLE_RATE, LOOP_SECONDS, FADE_SECONDS)
        .into_iter()
        .map(|s| s * VOLUME)
        .collect();
    encode_wav(&quiet, SAMPLE_RATE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loop_of(id: Ambience, seed: u32, fade: f64) -> Vec<f32> {
        synthesize(id, seeded(seed), 800, 1.0, fade)
    }

    #[test]
    fn every_sound_is_the_right_length_and_level() {
        for id in Ambience::ALL {
            let out = loop_of(id, 1, 0.25);
            assert_eq!(out.len(), 800);
            let peak = out.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
            assert!((peak - 0.85).abs() < 1e-5, "{id:?} reaches {peak}");
            assert_eq!(out, loop_of(id, 1, 0.25), "the same seed gives the same sound");
        }
    }

    #[test]
    fn it_joins_seamlessly_when_it_wraps() {
        for id in Ambience::ALL {
            let out = loop_of(id, 1, 0.25);
            let mut steps: Vec<f32> = out.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
            steps.sort_by(f32::total_cmp);
            let p99 = steps[(steps.len() as f64 * 0.99) as usize];
            assert!((out[0] - out[out.len() - 1]).abs() <= p99, "{id:?}");
        }
    }

    #[test]
    fn the_seam_is_owed_to_the_crossfade_not_chance() {
        for id in Ambience::ALL {
            let mean = |fade: f64| -> f32 {
                (1..=24)
                    .map(|s| {
                        let a = loop_of(id, s, fade);
                        (a[0] - a[a.len() - 1]).abs()
                    })
                    .sum::<f32>()
                    / 24.0
            };
            assert!(mean(0.25) < mean(0.0) / 2.0, "{id:?}");
        }
    }

    #[test]
    fn the_wav_header_describes_mono_16_bit_pcm() {
        let w = encode_wav(&[0.0, 1.0, -1.0, 2.0, -2.0], 22_050);
        assert_eq!(w.len(), 44 + 10);
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(&w[8..16], b"WAVEfmt ");
        assert_eq!(&w[36..40], b"data");
        let u32_at = |i: usize| u32::from_le_bytes([w[i], w[i + 1], w[i + 2], w[i + 3]]);
        let i16_at = |i: usize| i16::from_le_bytes([w[i], w[i + 1]]);
        assert_eq!((u32_at(4), u32_at(40)), (46, 10));
        assert_eq!((u32_at(24), u32_at(28)), (22_050, 44_100));
        assert_eq!((i16_at(20), i16_at(22), i16_at(32), i16_at(34)), (1, 1, 2, 16));
        // Scaled to the rails, and clamped rather than wrapped.
        let samples: Vec<i16> = (0..5).map(|i| i16_at(44 + i * 2)).collect();
        assert_eq!(samples, [0, 32_767, -32_767, 32_767, -32_767]);
    }

    #[test]
    fn ids_round_trip() {
        for a in Ambience::ALL {
            assert_eq!(Ambience::parse(a.id()), Some(a));
            assert!(!a.label().is_empty() && !a.hint().is_empty());
        }
        assert_eq!(Ambience::parse("silent"), None);
    }
}
