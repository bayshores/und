//! The app's sounds (#312): one short, quiet, low sound for each moment
//! of the app that a person causes or waits for. Nothing loops and
//! nothing plays while the app is idle.
//!
//! Any code asks for a sound with [`play`]`(Moment::Press)`. The sounds
//! are made in code ([`synth`]) and played on a thread of their own
//! ([`player`]), so a frame never waits for sound. With sounds off in the
//! settings, the app opens no sound device at all.
//!
//! In tests nothing plays and no device opens: [`play`] goes to the
//! [`Heard`] list of the test's own thread, or nowhere.

pub mod player;
pub mod synth;

use std::time::{Duration, Instant};

use crate::anim::motion::block_lands;

pub use player::{Due, Request};

/// Every moment of the app that has a sound.
pub const MOMENTS: [Moment; 17] = [
    Moment::BuildTap,
    Moment::Ready,
    Moment::Select,
    Moment::Press,
    Moment::View,
    Moment::WalkStep,
    Moment::WalkDone,
    Moment::Lift,
    Moment::Carry,
    Moment::Land,
    Moment::LightUp,
    Moment::GoDim,
    Moment::AgentStart,
    Moment::Answer,
    Moment::AgentDone,
    Moment::Cannot,
    Moment::Error,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Moment {
    /// One block arriving while the picture builds itself.
    BuildTap,
    /// The picture is built and the map is ready.
    Ready,
    /// Choosing a feature, a block, a bridge or a way in.
    Select,
    /// Pressing an action.
    Press,
    /// Changing the view: the exact picture, by feature, another look,
    /// into or out of the walk, another tab.
    View,
    /// A step of the walk.
    WalkStep,
    /// The walk is finished.
    WalkDone,
    /// Lifting a block.
    Lift,
    /// Carrying a lifted block one place further.
    Carry,
    /// Putting a block down.
    Land,
    /// A feature lights up.
    LightUp,
    /// A function goes dim again.
    GoDim,
    /// An agent starts.
    AgentStart,
    /// An answer arrives and its part of the picture fills in.
    Answer,
    /// The agent is finished.
    AgentDone,
    /// Something that cannot be done: the end of a list, a key that has
    /// nothing to do.
    Cannot,
    /// A warning or an error.
    Error,
}

impl Moment {
    /// Its place in [`MOMENTS`].
    pub fn index(self) -> usize {
        MOMENTS.iter().position(|m| *m == self).unwrap_or_default()
    }

    #[cfg(test)]
    pub fn name(self) -> &'static str {
        match self {
            Moment::BuildTap => "build-tap",
            Moment::Ready => "ready",
            Moment::Select => "select",
            Moment::Press => "press",
            Moment::View => "view",
            Moment::WalkStep => "walk-step",
            Moment::WalkDone => "walk-done",
            Moment::Lift => "lift",
            Moment::Carry => "carry",
            Moment::Land => "land",
            Moment::LightUp => "light-up",
            Moment::GoDim => "go-dim",
            Moment::AgentStart => "agent-start",
            Moment::Answer => "answer",
            Moment::AgentDone => "agent-done",
            Moment::Cannot => "cannot",
            Moment::Error => "error",
        }
    }
}

/// How loud the sounds are, a choice in the settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Loudness {
    /// The sounds as they are made: their loudest samples 8 to 20 dB
    /// under full scale.
    #[default]
    Quiet,
    /// 3 dB louder.
    Medium,
    /// 6 dB louder.
    Loud,
}

impl Loudness {
    pub const ALL: [Loudness; 3] = [Loudness::Quiet, Loudness::Medium, Loudness::Loud];

    /// What the samples are multiplied by.
    pub fn gain(self) -> f32 {
        match self {
            Loudness::Quiet => 1.0,
            Loudness::Medium => std::f32::consts::SQRT_2,
            Loudness::Loud => 2.0,
        }
    }

    /// Its word in the settings.
    pub fn word(self) -> &'static str {
        match self {
            Loudness::Quiet => "Quiet",
            Loudness::Medium => "Medium",
            Loudness::Loud => "Loud",
        }
    }
}

/// Plays `moment` now.
pub fn play(moment: Moment) {
    let quiet = ANSWERED.with(|answered| answered.get() > 0);
    if quiet && !matches!(moment, Moment::Cannot | Moment::Error) {
        return;
    }
    send(Request::Play(moment));
}

thread_local! {
    static ANSWERED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Runs `work`, an action whose sound already played when its key went
/// down: the sounds it asks for are not played again, only "cannot" and
/// "error" (the key could not tell those in advance).
pub fn already_heard<R>(work: impl FnOnce() -> R) -> R {
    ANSWERED.with(|answered| answered.set(answered.get() + 1));
    let out = work();
    ANSWERED.with(|answered| answered.set(answered.get().saturating_sub(1)));
    out
}

/// The taps of a picture that builds itself: `blocks` blocks rise one
/// after another from `begins`, and each one that lands at least 1/12 s
/// after the last tap gets one, a little higher than the one before, so
/// the run is soft and never one note again and again. The last landing
/// gets the "ready" sound instead. With less motion everything is there
/// at once: only "ready" plays, now.
pub fn picture_builds(begins: Instant, blocks: usize, reduce_motion: bool) {
    if reduce_motion || blocks == 0 {
        play(Moment::Ready);
        return;
    }
    send(Request::Later(build_due(begins, blocks)));
}

/// [`build_sounds`] at their times, for the sound thread.
pub fn build_due(begins: Instant, blocks: usize) -> Vec<Due> {
    build_sounds(blocks)
        .into_iter()
        .map(|(after, moment, cents)| Due {
            at: begins + after,
            moment,
            cents,
        })
        .collect()
}

/// The fastest the build taps come.
const TAPS_PER_SECOND: f32 = 12.0;

/// The sounds of a picture of `blocks` blocks building itself: when each
/// plays after the build begins, which, and how many cents up.
pub fn build_sounds(blocks: usize) -> Vec<(Duration, Moment, f32)> {
    let ready = block_lands(blocks.saturating_sub(1));
    let gap = 1.0 / TAPS_PER_SECOND - 1e-4;
    let mut out = Vec::new();
    let mut last = f32::NEG_INFINITY;
    for k in 0..blocks.saturating_sub(1) {
        let at = block_lands(k);
        if at - last < gap || ready - at < gap {
            continue;
        }
        last = at;
        // Up to a whole tone higher by the end, give or take a little.
        let wobble = [0.0, 30.0, -25.0, 15.0, -10.0, 25.0, -30.0][out.len() % 7];
        let cents = 200.0 * k as f32 / blocks.max(2) as f32 + wobble;
        out.push((Duration::from_secs_f32(at), Moment::BuildTap, cents));
    }
    out.push((Duration::from_secs_f32(ready), Moment::Ready, 0.0));
    out
}

/// When the lights of a picture come on (`canvas::lights`): the first
/// one starts `start` seconds after the picture shows, each next one
/// `step` later, each taking `len`.
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "the lights picture (#319) plays them")
)]
#[derive(Clone, Copy, Debug)]
pub struct LightTimes {
    pub start: f32,
    pub step: f32,
    pub len: f32,
}

/// The fastest the lights' sounds come.
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "the lights picture (#319) plays them")
)]
const LIGHTS_PER_SECOND: f32 = 8.0;
/// With less motion every light is on at once: "go dim" follows "light
/// up" this much later, so the two are heard apart.
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "the lights picture (#319) plays them")
)]
const DIM_AFTER: f32 = 0.15;

/// The sounds of `lit` lights coming on one after the other and of `dim`
/// functions that went dark: "light up" as each light is half on, no
/// faster than `LIGHTS_PER_SECOND`, and one "go dim" once the last light
/// is on. When each plays after the picture shows, which, and how many
/// cents up. With less motion, one of each at once.
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "the lights picture (#319) plays them")
)]
pub fn lights_sounds(
    lit: usize,
    dim: usize,
    times: LightTimes,
    reduce_motion: bool,
) -> Vec<(Duration, Moment, f32)> {
    let mut out = Vec::new();
    let secs = Duration::from_secs_f32;
    if reduce_motion {
        if lit > 0 {
            out.push((Duration::ZERO, Moment::LightUp, 0.0));
        }
        if dim > 0 {
            let after = if lit > 0 { DIM_AFTER } else { 0.0 };
            out.push((secs(after), Moment::GoDim, 0.0));
        }
        return out;
    }
    let gap = 1.0 / LIGHTS_PER_SECOND - 1e-4;
    let mut last = f32::NEG_INFINITY;
    for k in 0..lit {
        let at = times.start + times.step * k as f32 + times.len / 2.0;
        if at - last < gap {
            continue;
        }
        last = at;
        out.push((secs(at), Moment::LightUp, 0.0));
    }
    if dim > 0 {
        let all_on = times.start + times.step * lit.saturating_sub(1) as f32 + times.len;
        let at = if lit > 0 { all_on } else { times.start };
        out.push((secs(at), Moment::GoDim, 0.0));
    }
    out
}

/// The picture with its lights shows from `begins`: [`lights_sounds`] at
/// their times. In place of sounds still waiting from before.
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "the lights picture (#319) plays them")
)]
pub fn lights_come_on(
    begins: Instant,
    lit: usize,
    dim: usize,
    times: LightTimes,
    reduce_motion: bool,
) {
    let due = lights_sounds(lit, dim, times, reduce_motion)
        .into_iter()
        .map(|(after, moment, cents)| Due {
            at: begins + after,
            moment,
            cents,
        })
        .collect();
    send(Request::Later(due));
}

/// Sounds on or off, and how loud.
pub fn settings(on: bool, loudness: Loudness) {
    send(Request::Settings {
        on,
        loudness: loudness.gain(),
    });
}

#[cfg(not(test))]
static SOUNDS: std::sync::OnceLock<std::sync::mpsc::Sender<Request>> = std::sync::OnceLock::new();

/// Starts the sound thread, once, for the whole app. The device opens
/// only when a sound plays.
#[cfg(not(test))]
pub fn start(on: bool, loudness: Loudness) {
    SOUNDS.get_or_init(|| {
        player::spawn(move || {
            player::Player::new(Box::new(player::DeviceOpener), on, loudness.gain())
        })
    });
}

/// Tests start no sound thread.
#[cfg(test)]
pub fn start(_on: bool, _loudness: Loudness) {}

#[cfg(not(test))]
fn send(request: Request) {
    if let Some(sender) = SOUNDS.get() {
        let _ = sender.send(request);
    }
}

#[cfg(test)]
fn send(request: Request) {
    heard::record(request);
}

#[cfg(test)]
pub use heard::Heard;
#[cfg(test)]
pub use track::Track;

/// A sound track made by the app's own sound thread code, for a clip
/// made from the app's own frames: what plays when, with no device.
#[cfg(test)]
mod track {
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use super::player::{Opener, Output, Player, Voice};
    use super::synth::RATE;
    use super::Request;

    type Started = Arc<Mutex<Vec<Voice>>>;

    struct Recorder(Started);

    impl Opener for Recorder {
        fn open(&mut self) -> Option<Box<dyn Output>> {
            Some(Box::new(Recorder(self.0.clone())))
        }
    }

    impl Output for Recorder {
        fn start(&mut self, voice: Voice) {
            self.0.lock().unwrap().push(voice);
        }
    }

    struct Placed {
        at: f32,
        samples: Arc<[f32]>,
        gain: f32,
        stop: Arc<AtomicBool>,
        cut: Option<f32>,
    }

    /// The player, told the times of a clip in seconds.
    pub struct Track {
        player: Player,
        started: Started,
        placed: Vec<Placed>,
        t0: Instant,
        now: f32,
        /// What played, for the clip's notes: seconds and moment.
        pub log: Vec<(f32, super::Moment)>,
    }

    impl Track {
        pub fn new() -> Self {
            let started: Started = Arc::default();
            Self {
                player: Player::new(Box::new(Recorder(started.clone())), true, 1.0),
                started,
                placed: Vec::new(),
                t0: Instant::now(),
                now: 0.0,
                log: Vec::new(),
            }
        }

        /// The instant of `t` seconds into the clip.
        pub fn instant(&self, t: f32) -> Instant {
            self.t0 + Duration::from_secs_f32(t)
        }

        /// Runs the player up to `t` (it wakes at the times it asks
        /// for, as its thread does), then hands it `request`.
        pub fn ask(&mut self, t: f32, request: Request) {
            self.run_to(t);
            self.player.ask(request, self.instant(t));
            self.place(t);
        }

        pub fn run_to(&mut self, t: f32) {
            while let Some(wake) = self.player.wake_at() {
                let at = wake.duration_since(self.t0).as_secs_f32();
                if at > t {
                    break;
                }
                self.player.tick(wake);
                self.place(at);
            }
            self.now = t;
        }

        fn place(&mut self, t: f32) {
            for placed in &mut self.placed {
                if placed.cut.is_none() && placed.stop.load(Ordering::Relaxed) {
                    placed.cut = Some(t);
                }
            }
            for voice in self.started.lock().unwrap().drain(..) {
                self.log.push((t, voice.moment));
                self.placed.push(Placed {
                    at: t,
                    samples: voice.samples,
                    gain: voice.gain,
                    stop: voice.stop,
                    cut: None,
                });
            }
        }

        /// The track as 16-bit mono WAV, `seconds` long.
        pub fn write(&mut self, path: &Path, seconds: f32) {
            self.run_to(seconds);
            let mut out = vec![0.0_f32; (seconds * RATE as f32) as usize];
            let fade = (RATE / 500) as usize;
            for placed in &self.placed {
                let first = (placed.at * RATE as f32).round() as usize;
                let cut = placed
                    .cut
                    .map(|cut| ((cut - placed.at) * RATE as f32) as usize);
                for (n, sample) in placed.samples.iter().enumerate() {
                    let left = match cut {
                        Some(cut) if n >= cut + fade => break,
                        Some(cut) if n >= cut => (cut + fade - n) as f32 / fade as f32,
                        _ => 1.0,
                    };
                    if let Some(o) = out.get_mut(first + n) {
                        *o += sample * placed.gain * left;
                    }
                }
            }
            let mut bytes = Vec::with_capacity(44 + out.len() * 2);
            let data = out.len() as u32 * 2;
            bytes.extend_from_slice(b"RIFF");
            bytes.extend_from_slice(&(36 + data).to_le_bytes());
            bytes.extend_from_slice(b"WAVEfmt ");
            bytes.extend_from_slice(&16u32.to_le_bytes());
            bytes.extend_from_slice(&1u16.to_le_bytes());
            bytes.extend_from_slice(&1u16.to_le_bytes());
            bytes.extend_from_slice(&RATE.to_le_bytes());
            bytes.extend_from_slice(&(RATE * 2).to_le_bytes());
            bytes.extend_from_slice(&2u16.to_le_bytes());
            bytes.extend_from_slice(&16u16.to_le_bytes());
            bytes.extend_from_slice(b"data");
            bytes.extend_from_slice(&data.to_le_bytes());
            for s in out {
                let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            std::fs::write(path, bytes).unwrap();
            let log: String = self
                .log
                .iter()
                .map(|(t, moment)| format!("{t:.3} {}\n", moment.name()))
                .collect();
            std::fs::write(path.with_extension("txt"), log).unwrap();
        }
    }
}

#[cfg(test)]
mod heard {
    use std::cell::RefCell;

    use super::{Moment, Request};

    thread_local! {
        static CURRENT: RefCell<Option<Vec<Request>>> = const { RefCell::new(None) };
    }

    pub fn record(request: Request) {
        CURRENT.with(|current| {
            if let Some(list) = current.borrow_mut().as_mut() {
                list.push(request);
            }
        });
    }

    /// While alive, every sound asked for on this thread is written down
    /// instead of played. Each test runs on its own thread, so two tests
    /// never share one list.
    pub struct Heard(());

    impl Heard {
        pub fn new() -> Self {
            CURRENT.with(|current| *current.borrow_mut() = Some(Vec::new()));
            Self(())
        }

        /// The moments asked to play now since the last call, in order.
        /// Other requests stay for [`Heard::take_requests`].
        pub fn take(&self) -> Vec<Moment> {
            CURRENT.with(|current| {
                let mut current = current.borrow_mut();
                let Some(list) = current.as_mut() else {
                    return Vec::new();
                };
                let mut played = Vec::new();
                list.retain(|request| match request {
                    Request::Play(moment) => {
                        played.push(*moment);
                        false
                    }
                    _ => true,
                });
                played
            })
        }

        /// Everything asked of the sounds since the last call.
        pub fn take_requests(&self) -> Vec<Request> {
            CURRENT.with(|current| {
                current
                    .borrow_mut()
                    .as_mut()
                    .map(std::mem::take)
                    .unwrap_or_default()
            })
        }
    }

    impl Drop for Heard {
        fn drop(&mut self) {
            CURRENT.with(|current| *current.borrow_mut() = None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::synth::{longest, make, peak_db, RATE};
    use super::*;

    const TIMES: LightTimes = LightTimes {
        start: 1.6,
        step: 0.09,
        len: 0.35,
    };

    #[test]
    fn the_lights_tick_as_they_come_on_and_go_dim_sounds_once_after() {
        let sounds = lights_sounds(12, 2, TIMES, false);
        let lights: Vec<f32> = sounds
            .iter()
            .filter(|s| s.1 == Moment::LightUp)
            .map(|s| s.0.as_secs_f32())
            .collect();
        assert!((lights[0] - (1.6 + 0.175)).abs() < 1e-4, "{lights:?}");
        assert!(
            lights.windows(2).all(|w| w[1] - w[0] >= 1.0 / 8.0 - 1e-3),
            "no faster than eight a second: {lights:?}"
        );
        assert!(lights.len() < 12 && lights.len() >= 5, "{lights:?}");
        let dims: Vec<f32> = sounds
            .iter()
            .filter(|s| s.1 == Moment::GoDim)
            .map(|s| s.0.as_secs_f32())
            .collect();
        assert_eq!(dims.len(), 1, "one for all the dim functions");
        let last_on = 1.6 + 0.09 * 11.0 + 0.35;
        assert!((dims[0] - last_on).abs() < 1e-4);
        assert!(dims[0] > *lights.last().unwrap());
        // Nothing lit and nothing dim: no sound.
        assert!(lights_sounds(0, 0, TIMES, false).is_empty());
        assert!(lights_sounds(0, 0, TIMES, true).is_empty());
        // Only dim: "go dim" when the lights would start.
        assert_eq!(
            lights_sounds(0, 1, TIMES, false),
            [(Duration::from_secs_f32(1.6), Moment::GoDim, 0.0)]
        );
    }

    #[test]
    fn with_less_motion_one_light_up_and_one_go_dim_play_at_once() {
        let sounds = lights_sounds(12, 2, TIMES, true);
        assert_eq!(
            sounds,
            [
                (Duration::ZERO, Moment::LightUp, 0.0),
                (Duration::from_secs_f32(DIM_AFTER), Moment::GoDim, 0.0)
            ]
        );
    }

    #[test]
    fn the_lights_ask_the_sound_thread_for_their_sounds_at_their_times() {
        let heard = Heard::new();
        let begins = Instant::now();
        lights_come_on(begins, 3, 1, TIMES, false);
        let asked = heard.take_requests();
        let [Request::Later(due)] = asked.as_slice() else {
            panic!("{asked:?}");
        };
        assert_eq!(due.first().map(|d| d.moment), Some(Moment::LightUp));
        assert_eq!(due.last().map(|d| d.moment), Some(Moment::GoDim));
        assert!(due.iter().all(|d| d.at > begins));
    }

    fn rms_levels(sound: &[f32], ms: f32) -> Vec<f32> {
        let frame = (ms / 1000.0 * RATE as f32) as usize;
        sound
            .chunks(frame)
            .map(|c| {
                let rms = (c.iter().map(|s| s * s).sum::<f32>() / c.len() as f32).sqrt();
                20.0 * rms.max(1e-9).log10()
            })
            .collect()
    }

    /// How many separate sharp onsets a sound has: a 5 ms level within
    /// 18 dB of the loudest and at least 8 dB above the level 15 ms
    /// before. Onsets closer than 40 ms count as one.
    fn onsets(sound: &[f32]) -> usize {
        let levels = rms_levels(sound, 5.0);
        let top = levels.iter().fold(f32::MIN, |m, v| m.max(*v));
        let mut count = 0;
        let mut last: Option<usize> = None;
        for i in 0..levels.len() {
            let before = if i >= 3 { levels[i - 3] } else { -180.0 };
            if levels[i] >= top - 18.0 && levels[i] - before >= 8.0 {
                if last.is_none_or(|l| i - l > 8) {
                    count += 1;
                }
                last = Some(i);
            }
        }
        count
    }

    #[test]
    fn every_sound_is_one_short_quiet_hit_with_silence_at_both_ends() {
        for moment in MOMENTS {
            let sound = make(moment, 0.0);
            let name = moment.name();
            let seconds = sound.len() as f32 / RATE as f32;
            assert!(seconds <= longest(moment) + 1e-3, "{name} is {seconds} s");
            assert!(seconds >= 0.02, "{name} is only {seconds} s");
            let peak = sound.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
            let peak_dbfs = 20.0 * peak.log10();
            assert!(
                (peak_dbfs - peak_db(moment)).abs() < 0.01,
                "{name} peaks at {peak_dbfs} dBFS"
            );
            assert!(peak_dbfs <= -8.0, "{name} is too loud");
            assert!(sound[0].abs() < 1e-3 && sound[sound.len() - 1].abs() < 1e-3);
            assert_eq!(onsets(&sound), 1, "{name} has more than one hit");
        }
    }

    #[test]
    fn the_hit_of_every_sound_lands_within_20_ms_of_its_start() {
        for moment in MOMENTS {
            let sound = make(moment, 0.0);
            let levels = rms_levels(&sound, 1.0);
            let top = levels.iter().fold(f32::MIN, |m, v| m.max(*v));
            let hit = levels.iter().position(|l| *l >= top - 3.0).unwrap();
            assert!(hit <= 20, "{} hits after {hit} ms", moment.name());
        }
    }

    #[test]
    fn the_sounds_are_the_same_on_every_run() {
        for moment in MOMENTS {
            assert_eq!(make(moment, 0.0), make(moment, 0.0), "{}", moment.name());
        }
        let a = make(Moment::Select, 15.0);
        assert_ne!(a, make(Moment::Select, 0.0), "a turn is a little different");
    }

    #[test]
    fn a_picture_building_itself_taps_softly_and_ends_on_ready() {
        let sounds = build_sounds(21);
        let (last, rest) = sounds.split_last().unwrap();
        assert_eq!(last.1, Moment::Ready);
        assert!((last.0.as_secs_f32() - block_lands(20)).abs() < 1e-3);
        assert!(rest.iter().all(|s| s.1 == Moment::BuildTap));
        // Every other block: no more than 12 taps a second.
        for pair in sounds.windows(2) {
            assert!(pair[1].0 - pair[0].0 >= Duration::from_millis(83));
        }
        assert_eq!(rest.len(), 10);
        // It rises through the run.
        assert!(rest.last().unwrap().2 > rest[0].2 + 100.0);
        assert_eq!(
            build_sounds(1),
            [(Duration::from_secs_f32(block_lands(0)), Moment::Ready, 0.0)]
        );
    }

    #[test]
    fn a_test_hears_what_was_asked_and_nothing_plays() {
        play(Moment::Press);
        let heard = Heard::new();
        play(Moment::Select);
        picture_builds(Instant::now(), 0, false);
        assert_eq!(heard.take(), [Moment::Select, Moment::Ready]);
        drop(heard);
        play(Moment::Press);
        assert!(Heard::new().take().is_empty());
    }
}
