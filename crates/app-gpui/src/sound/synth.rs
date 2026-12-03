//! The app's sounds, made in code: deep, dry thocks and soft latches.
//! Every sound is one short hit, a low body (under 250 Hz) with a little
//! texture on it (a contact noise, a wood mode that dies within a few
//! milliseconds). No melody, no two notes one after the other, no held
//! tone. A moment that means "more" gets a drop in pitch inside its hit
//! or a low thump under it.
//!
//! Everything here is plain arithmetic on mono `f32` samples at
//! [`RATE`], with no randomness from outside: the same call gives the
//! same samples on every computer and every run.

use std::f32::consts::{PI, TAU};

use super::Moment;

/// Samples per second of every sound.
pub const RATE: u32 = 48_000;
const RATE_F: f32 = RATE as f32;

/// The longest a sound may be, in seconds: 350 ms, and 500 ms for the
/// two moments that end something big.
pub fn longest(moment: Moment) -> f32 {
    match moment {
        Moment::Ready | Moment::AgentDone => 0.5,
        _ => 0.35,
    }
}

/// The loudest sample of each sound, in dB below full scale: quiet taps,
/// firmer presses, the fullest for landing and the agent finishing.
pub fn peak_db(moment: Moment) -> f32 {
    match moment {
        Moment::BuildTap => -20.0,
        Moment::Carry => -19.0,
        Moment::GoDim => -18.0,
        Moment::Select | Moment::View | Moment::Lift => -13.0,
        Moment::WalkStep | Moment::AgentStart | Moment::Answer | Moment::Cannot => -12.0,
        Moment::Press | Moment::Ready | Moment::LightUp | Moment::Error => -10.0,
        Moment::WalkDone => -9.0,
        Moment::Land | Moment::AgentDone => -8.0,
    }
}

/// The sound of `moment`, moved `cents` up or down (a run of taps, or a
/// moment that repeats fast, varies its pitch a little).
pub fn make(moment: Moment, cents: f32) -> Vec<f32> {
    let k = 2f32.powf(cents / 1200.0);
    let mut out = vec![0.0; at(0.8)];
    shape(&mut out, moment, k);
    finish(out, peak_db(moment), longest(moment))
}

fn shape(out: &mut [f32], moment: Moment, k: f32) {
    let f = |hz: f32| hz * k;
    match moment {
        Moment::BuildTap => thock(out, 0.0, f(200.0), 0.3, 0.012, 0.5, 1.0),
        Moment::Ready => {
            // One heavier hit: a long drop in pitch, a low thump under it.
            thock(out, 0.0, f(130.0), 0.8, 0.06, 0.7, 1.0);
            sub(out, 0.0, 55.0, 0.07, 0.6);
        }
        Moment::Select => thock(out, 0.0, f(180.0), 0.35, 0.018, 0.6, 1.0),
        Moment::Press => {
            // A key bottoming out: the thock and a short click with it.
            thock(out, 0.0, f(150.0), 0.4, 0.02, 0.9, 1.0);
            click(out, 0.0, 2600.0, 2.0, 0.25);
        }
        Moment::View => {
            // A latch, with a short slide into it and a softer one out of
            // it: the latch lands 12 ms after the start.
            noise_sweep(
                out,
                0.0,
                0.012,
                21,
                |t| 1500.0 + 100_000.0 * t,
                |t| 0.25 * (t / 0.012).powi(2),
            );
            thock(out, 0.012, f(160.0), 0.3, 0.02, 0.8, 1.0);
            noise_sweep(
                out,
                0.014,
                0.09,
                22,
                |t| 2400.0 - 20_000.0 * t,
                |t| 0.12 * env(t, 0.004, 0.02),
            );
        }
        Moment::WalkStep => thock(out, 0.0, f(165.0), 0.35, 0.022, 0.5, 1.0),
        Moment::WalkDone => {
            thock(out, 0.0, f(120.0), 0.7, 0.045, 0.6, 1.0);
            sub(out, 0.0, 60.0, 0.05, 0.5);
        }
        Moment::Lift => {
            // The pitch goes up inside the hit, and it starts soft.
            tone(
                out,
                0.0,
                0.2,
                |t| f(130.0) * (1.0 + 0.45 * (t / 0.08).min(1.0)),
                |t| env(t, 0.008, 0.035),
            );
            noise(out, 0.0, 0.02, 3, &mut [Biquad::low(1000.0)], |t| {
                0.2 * env(t, 0.001, 0.004)
            });
        }
        Moment::Carry => thock(out, 0.0, f(190.0), 0.3, 0.012, 0.4, 1.0),
        Moment::Land => {
            thock(out, 0.0, f(100.0), 0.6, 0.045, 1.4, 1.0);
            sub(out, 0.0, 50.0, 0.05, 0.7);
        }
        Moment::LightUp => {
            // The warmest: a rounder body with a slower edge, no click.
            tone(
                out,
                0.0,
                0.34,
                |t| f(150.0) * (1.0 + 0.15 * (-t / 0.02).exp()),
                |t| env(t, 0.008, 0.055),
            );
            tone(out, 0.0, 0.15, |_| f(300.0), |t| 0.3 * env(t, 0.008, 0.02));
            sub(out, 0.0, 75.0, 0.05, 0.4);
            soften(out, 700.0);
        }
        Moment::GoDim => {
            thock(out, 0.0, f(130.0), 0.2, 0.025, 0.3, 1.0);
            soften(out, 400.0);
        }
        Moment::AgentStart => {
            // A soft thock, then a breath out after it.
            thock(out, 0.0, f(140.0), 0.3, 0.03, 0.4, 1.0);
            noise_sweep(
                out,
                0.01,
                0.2,
                23,
                |t| 1400.0 - 5500.0 * t,
                |t| 0.1 * env(t, 0.02, 0.05),
            );
        }
        Moment::Answer => {
            thock(out, 0.0, f(175.0), 0.35, 0.022, 0.5, 1.0);
            click(out, 0.0, 3200.0, 3.0, 0.12);
        }
        Moment::AgentDone => {
            // Two layers at once: a deep thock falling far, and a thump.
            thock(out, 0.0, f(110.0), 0.7, 0.07, 0.8, 1.0);
            sub(out, 0.0, 55.0, 0.09, 0.6);
            noise(out, 0.0, 0.12, 29, &mut [Biquad::low(600.0)], |t| {
                0.15 * env(t, 0.002, 0.03)
            });
        }
        Moment::Cannot => {
            thock(out, 0.0, f(90.0), 0.1, 0.01, 0.8, 1.0);
            soften(out, 500.0);
        }
        Moment::Error => {
            // Two low bodies a little apart in pitch, struck together:
            // they rub, without a tune.
            thock(out, 0.0, f(95.0), 0.3, 0.05, 1.0, 1.0);
            thock(out, 0.0, f(101.0), 0.3, 0.05, 0.0, 0.8);
            soften(out, 600.0);
        }
    }
}

/// One wood thock at `f` Hz: a body that drops in pitch as it is struck
/// (by `drop`, over 8 ms), a wood mode at 2.76 f that dies in a few ms,
/// and a short contact noise. `ring` is the body's time constant.
fn thock(out: &mut [f32], start: f32, f: f32, drop: f32, ring: f32, contact: f32, gain: f32) {
    tone(
        out,
        start,
        ring * 7.0 + 0.01,
        |t| f * (1.0 + drop * (-t / 0.008).exp()),
        |t| gain * env(t, 0.0012, ring),
    );
    tone(
        out,
        start,
        0.05,
        |_| f * 2.76,
        |t| gain * 0.25 * env(t, 0.0008, 0.006),
    );
    noise(
        out,
        start,
        0.03,
        (f * 13.0) as u32 | 1,
        &mut [Biquad::low(1600.0), Biquad::high(150.0)],
        |t| gain * contact * env(t, 0.0006, 0.0035),
    );
}

/// A low thump felt more than heard: a sine that drops from 1.6 times
/// `f` to `f` in its first few ms and dies with time constant `decay`.
fn sub(out: &mut [f32], start: f32, f: f32, decay: f32, gain: f32) {
    tone(
        out,
        start,
        decay * 7.0 + 0.01,
        |t| f * (1.0 + 0.6 * (-t / 0.012).exp()),
        |t| gain * env(t, 0.002, decay),
    );
}

/// A short click of band-passed noise at `f` Hz, `ms` milliseconds long.
fn click(out: &mut [f32], start: f32, f: f32, ms: f32, gain: f32) {
    noise(
        out,
        start,
        ms / 1000.0 * 6.0,
        (f as u32).wrapping_mul(7) | 1,
        &mut [Biquad::band(f, 1.8)],
        |t| gain * env(t, 0.0004, ms / 1000.0),
    );
}

/// The sample index of `seconds`.
fn at(seconds: f32) -> usize {
    (seconds * RATE_F).round() as usize
}

/// An envelope: a rise of `attack` seconds (half a sine, so it starts
/// without a click), then an exponential fall with time constant `decay`.
fn env(t: f32, attack: f32, decay: f32) -> f32 {
    if t < 0.0 {
        0.0
    } else if t < attack {
        0.5 - 0.5 * (PI * t / attack).cos()
    } else {
        (-(t - attack) / decay).exp()
    }
}

/// Adds a sine into `out` from `start` seconds for `length` seconds.
/// `freq(t)` gives its frequency at `t` seconds into the tone, `amp(t)`
/// its loudness.
fn tone(
    out: &mut [f32],
    start: f32,
    length: f32,
    freq: impl Fn(f32) -> f32,
    amp: impl Fn(f32) -> f32,
) {
    let first = at(start);
    let mut phase = 0.0_f32;
    for n in 0..at(length) {
        let Some(sample) = out.get_mut(first + n) else {
            break;
        };
        let t = n as f32 / RATE_F;
        phase = (phase + freq(t) / RATE_F).fract();
        *sample += (TAU * phase).sin() * amp(t);
    }
}

/// Repeatable white noise (xorshift).
struct Noise(u32);

impl Noise {
    fn new(seed: u32) -> Self {
        Noise(seed.max(1))
    }

    fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

/// A second-order filter (the forms of the RBJ audio EQ cookbook).
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    x: [f32; 2],
    y: [f32; 2],
}

impl Biquad {
    fn low(freq: f32) -> Self {
        Self::new(freq, 0.707, |cos, _| {
            ((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0)
        })
    }

    fn high(freq: f32) -> Self {
        Self::new(freq, 0.707, |cos, _| {
            ((1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0)
        })
    }

    fn band(freq: f32, q: f32) -> Self {
        Self::new(freq, q, |_, alpha| (alpha, 0.0, -alpha))
    }

    fn new(freq: f32, q: f32, b: impl Fn(f32, f32) -> (f32, f32, f32)) -> Self {
        let w = TAU * freq.clamp(20.0, 18_000.0) / RATE_F;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * q);
        let (b0, b1, b2) = b(cos, alpha);
        let a0 = 1.0 + alpha;
        Biquad {
            b: [b0 / a0, b1 / a0, b2 / a0],
            a: [-2.0 * cos / a0, (1.0 - alpha) / a0],
            x: [0.0; 2],
            y: [0.0; 2],
        }
    }

    fn step(&mut self, input: f32) -> f32 {
        let out = self.b[0] * input + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [input, self.x[0]];
        self.y = [out, self.y[0]];
        out
    }
}

/// Adds filtered noise into `out` from `start` seconds for `length`
/// seconds, shaped by `amp(t)`.
fn noise(
    out: &mut [f32],
    start: f32,
    length: f32,
    seed: u32,
    filters: &mut [Biquad],
    amp: impl Fn(f32) -> f32,
) {
    let mut source = Noise::new(seed);
    let first = at(start);
    for n in 0..at(length) {
        let Some(sample) = out.get_mut(first + n) else {
            break;
        };
        let mut x = source.next();
        for filter in filters.iter_mut() {
            x = filter.step(x);
        }
        *sample += x * amp(n as f32 / RATE_F);
    }
}

/// Adds noise through a band filter whose middle moves: `freq(t)` Hz at
/// `t` seconds, set again every 32 samples.
fn noise_sweep(
    out: &mut [f32],
    start: f32,
    length: f32,
    seed: u32,
    freq: impl Fn(f32) -> f32,
    amp: impl Fn(f32) -> f32,
) {
    let mut source = Noise::new(seed);
    let first = at(start);
    let mut filter = Biquad::band(freq(0.0), 1.2);
    for n in 0..at(length) {
        let t = n as f32 / RATE_F;
        if n % 32 == 0 {
            let fresh = Biquad::band(freq(t), 1.2);
            filter.b = fresh.b;
            filter.a = fresh.a;
        }
        let Some(sample) = out.get_mut(first + n) else {
            break;
        };
        *sample += filter.step(source.next()) * amp(t);
    }
}

/// Runs `out` through a gentle low-pass, to take the edge off.
fn soften(out: &mut [f32], freq: f32) {
    let mut filter = Biquad::low(freq);
    for sample in out.iter_mut() {
        *sample = filter.step(*sample);
    }
}

/// Makes a sound ready to play: trims the silent tail, fades both ends
/// over a few milliseconds, never runs past `longest` seconds (a tail
/// past it fades out over its last 20 ms), and scales it so its loudest
/// sample is `peak_db` dB below full scale.
fn finish(mut out: Vec<f32>, peak_db: f32, longest: f32) -> Vec<f32> {
    let floor = out.iter().fold(0.0_f32, |m, s| m.max(s.abs())) * 1e-3;
    let end = out
        .iter()
        .rposition(|s| s.abs() > floor)
        .map_or(0, |n| n + 1);
    out.truncate(end.max(at(0.02)).min(at(longest)));
    let fade_in = at(0.002);
    let fade_out = if out.len() >= at(longest) {
        at(0.02)
    } else {
        at(0.004).min(out.len() / 4)
    };
    for (n, sample) in out.iter_mut().take(fade_in).enumerate() {
        *sample *= n as f32 / fade_in as f32;
    }
    for (n, sample) in out.iter_mut().rev().take(fade_out).enumerate() {
        *sample *= n as f32 / fade_out as f32;
    }
    let peak = out.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
    if peak > 0.0 {
        let gain = 10f32.powf(peak_db / 20.0) / peak;
        for sample in &mut out {
            *sample *= gain;
        }
    }
    out
}
