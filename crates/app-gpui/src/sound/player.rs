//! The sound thread: it makes the sounds once, opens the sound device
//! on the first sound, starts each sound asked for, and closes the device
//! again after a little silence.
//!
//! [`Player`] is the thread's state with no clock and no device of its
//! own: it is told the time and given an [`Opener`], so tests drive it
//! with made-up times and a fake device. [`spawn`] runs it on a thread
//! with the computer's real sound device ([`DeviceOpener`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::synth::{self, RATE};
use super::{Moment, MOMENTS};

/// The device closes after this long with no sound.
pub const CLOSE_AFTER: Duration = Duration::from_secs(2);
/// After the device failed to open, sounds stay silent this long before
/// it is tried again, so a computer with no device does not try at every
/// click.
pub const RETRY_AFTER: Duration = Duration::from_secs(10);
/// The most sounds that play at once. A new one beyond it cuts the
/// oldest.
pub const MAX_VOICES: usize = 4;
/// Sounds turned off: the device closes this long after, so the
/// voices fade out (2 ms) and the device plays what it holds first.
const CLOSE_WHEN_OFF: Duration = Duration::from_millis(20);
/// One moment asked for again within this time plays once.
pub const THIN: Duration = Duration::from_millis(40);

/// Each moment is made at these pitches, a few cents apart; when it
/// repeats, the next one plays, so a run of the same sound never sounds
/// like a machine.
const TURNS: [f32; 3] = [0.0, 15.0, -12.0];
/// The picture building itself rises a little in pitch from block to
/// block; its taps are made from this many cents below to this many
/// above, 10 cents apart.
const TAP_CENTS: (i32, i32) = (-30, 230);

/// What the app asks of the sound thread.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Play this moment now.
    Play(Moment),
    /// Play these moments at these times, in place of those still
    /// waiting from an earlier `Later` (a picture that builds again
    /// starts its taps again).
    Later(Vec<Due>),
    /// Sounds on or off, and the loudness: 1 is the sounds as made.
    Settings { on: bool, loudness: f32 },
}

/// A sound that plays at a time: a moment at `at`, moved `cents` up or
/// down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Due {
    pub at: Instant,
    pub moment: Moment,
    pub cents: f32,
}

/// One sound as it is handed to the device: its samples (mono, at
/// [`RATE`]), its loudness, and a switch that cuts it short.
pub struct Voice {
    /// Which moment it is: for a device that keeps a list (the tests').
    #[cfg_attr(not(test), allow(dead_code))]
    pub moment: Moment,
    pub samples: Arc<[f32]>,
    pub gain: f32,
    pub stop: Arc<AtomicBool>,
}

/// An open sound device.
pub trait Output {
    fn start(&mut self, voice: Voice);

    /// `true` once the device went away or failed while open (headphones
    /// pulled out): it is dropped, and the next sound opens the device
    /// that is the default then.
    fn lost(&self) -> bool {
        false
    }
}

/// Opens the sound device. `None` when there is none or it fails.
pub trait Opener: Send {
    fn open(&mut self) -> Option<Box<dyn Output>>;
}

/// The sounds, made once: each moment at each of its pitches.
struct Bank {
    turns: Vec<Vec<Arc<[f32]>>>,
    taps: Vec<Arc<[f32]>>,
}

impl Bank {
    fn make() -> Self {
        let turns = MOMENTS
            .iter()
            .map(|&moment| {
                TURNS
                    .iter()
                    .map(|&cents| Arc::from(synth::make(moment, cents)))
                    .collect()
            })
            .collect();
        let taps = (TAP_CENTS.0..=TAP_CENTS.1)
            .step_by(10)
            .map(|cents| Arc::from(synth::make(Moment::BuildTap, cents as f32)))
            .collect();
        Self { turns, taps }
    }

    /// The sound of `moment` for its `turn`-th time, or, for a build tap,
    /// the one made nearest to `cents`.
    fn get(&self, moment: Moment, turn: usize, cents: f32) -> Arc<[f32]> {
        if moment == Moment::BuildTap {
            let step =
                ((cents.round() as i32 - TAP_CENTS.0) / 10).clamp(0, self.taps.len() as i32 - 1);
            return self.taps[step as usize].clone();
        }
        let turns = &self.turns[moment.index()];
        turns[turn % turns.len()].clone()
    }
}

struct Playing {
    moment: Moment,
    stop: Arc<AtomicBool>,
    ends: Instant,
}

/// The state of the sound thread.
pub struct Player {
    bank: Bank,
    opener: Box<dyn Opener>,
    output: Option<Box<dyn Output>>,
    failed_at: Option<Instant>,
    on: bool,
    loudness: f32,
    playing: Vec<Playing>,
    waiting: Vec<Due>,
    last_start: [Option<Instant>; MOMENTS.len()],
    turn: [usize; MOMENTS.len()],
    /// When the last sound ends.
    quiet_from: Option<Instant>,
    close_after: Duration,
    /// Sounds were turned off: the device closes at this time.
    close_at: Option<Instant>,
    /// When an open device was last lost.
    lost_at: Option<Instant>,
}

impl Player {
    /// Makes the sounds. Opens nothing.
    pub fn new(opener: Box<dyn Opener>, on: bool, loudness: f32) -> Self {
        Self {
            bank: Bank::make(),
            opener,
            output: None,
            failed_at: None,
            on,
            loudness,
            playing: Vec::new(),
            waiting: Vec::new(),
            last_start: [None; MOMENTS.len()],
            turn: [0; MOMENTS.len()],
            quiet_from: None,
            close_after: CLOSE_AFTER,
            close_at: None,
            lost_at: None,
        }
    }

    /// The same player, closing the device after `silence` instead of
    /// [`CLOSE_AFTER`].
    #[cfg(test)]
    pub fn closing_after(mut self, silence: Duration) -> Self {
        self.close_after = silence;
        self
    }

    /// `true` while the sound device is open.
    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        self.output.is_some()
    }

    pub fn ask(&mut self, request: Request, now: Instant) {
        match request {
            Request::Play(moment) => self.play(moment, 0.0, now),
            Request::Later(due) => {
                self.waiting = if self.on { due } else { Vec::new() };
                self.waiting.sort_by_key(|due| due.at);
                self.tick(now);
            }
            Request::Settings { on, loudness } => {
                self.on = on;
                self.loudness = loudness.clamp(0.0, 4.0);
                if on {
                    self.close_at = None;
                } else {
                    // The voices fade out as a cut does; the device closes
                    // after the fade, so turning sounds off makes no click.
                    self.waiting.clear();
                    for playing in self.playing.drain(..) {
                        playing.stop.store(true, Ordering::Relaxed);
                    }
                    self.quiet_from = None;
                    if self.output.is_some() {
                        self.close_at = Some(now + CLOSE_WHEN_OFF);
                    }
                }
            }
        }
    }

    /// Starts the waiting sounds whose time has come, and closes the
    /// device after [`CLOSE_AFTER`] of silence.
    pub fn tick(&mut self, now: Instant) {
        if self.close_at.is_some_and(|at| now >= at) {
            self.close_at = None;
            self.output = None;
        }
        while let Some(due) = self.waiting.first().copied() {
            if due.at > now {
                break;
            }
            self.waiting.remove(0);
            // A sound more than a moment late is dropped: it would no
            // longer go with what it was for.
            if now.duration_since(due.at) < Duration::from_millis(60) {
                self.play(due.moment, due.cents, now);
            }
        }
        if self.waiting.is_empty()
            && self
                .quiet_from
                .is_some_and(|quiet| now >= quiet + self.close_after)
        {
            self.output = None;
            self.quiet_from = None;
            self.playing.clear();
        }
    }

    /// When the thread must next call [`Player::tick`], if ever.
    pub fn wake_at(&self) -> Option<Instant> {
        let close = self
            .quiet_from
            .filter(|_| self.output.is_some())
            .map(|quiet| quiet + self.close_after)
            .or(self.close_at);
        match (self.waiting.first().map(|due| due.at), close) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn play(&mut self, moment: Moment, cents: f32, now: Instant) {
        if !self.on || self.loudness <= 0.0 {
            return;
        }
        let index = moment.index();
        if moment != Moment::BuildTap
            && self.last_start[index].is_some_and(|last| now.duration_since(last) < THIN)
        {
            return;
        }
        if self.output.as_ref().is_some_and(|output| output.lost()) {
            self.output = None;
            self.playing.clear();
            self.quiet_from = None;
            // One quick reopen after a loss; a device lost again soon
            // after (a flaky USB or Bluetooth one) waits like a failed
            // open, so it is not set up again at every sound.
            if self
                .lost_at
                .is_some_and(|lost| now.duration_since(lost) < RETRY_AFTER)
            {
                self.failed_at = Some(now);
            }
            self.lost_at = Some(now);
        }
        if self.output.is_none() {
            if self
                .failed_at
                .is_some_and(|failed| now.duration_since(failed) < RETRY_AFTER)
            {
                return;
            }
            self.output = self.opener.open();
            if self.output.is_none() {
                self.failed_at = Some(now);
                return;
            }
            self.failed_at = None;
        }
        self.last_start[index] = Some(now);
        let samples = self.bank.get(moment, self.turn[index], cents);
        self.turn[index] += 1;

        // The same moment again cuts the one before; past the most at
        // once, the oldest is cut.
        self.playing.retain(|playing| playing.ends > now);
        for playing in self.playing.iter().filter(|p| p.moment == moment) {
            playing.stop.store(true, Ordering::Relaxed);
        }
        self.playing.retain(|playing| playing.moment != moment);
        while self.playing.len() >= MAX_VOICES {
            let oldest = self.playing.remove(0);
            oldest.stop.store(true, Ordering::Relaxed);
        }

        let ends = now + Duration::from_secs_f32(samples.len() as f32 / RATE as f32);
        let stop = Arc::new(AtomicBool::new(false));
        self.playing.push(Playing {
            moment,
            stop: stop.clone(),
            ends,
        });
        self.quiet_from = Some(self.quiet_from.map_or(ends, |quiet| quiet.max(ends)));
        if let Some(output) = self.output.as_mut() {
            output.start(Voice {
                moment,
                samples,
                gain: self.loudness,
                stop,
            });
        }
    }
}

/// Starts the sound thread with `make`'s player. The sounds are made on
/// the thread, so the window does not wait for them. The thread ends
/// when the returned sender and its clones are dropped.
pub fn spawn(make: impl FnOnce() -> Player + Send + 'static) -> Sender<Request> {
    let (send, receive) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("und-sound".into())
        .spawn(move || run(make(), receive));
    if let Err(err) = spawned {
        eprintln!("und: no sound thread: {err}");
    }
    send
}

fn run(mut player: Player, receive: Receiver<Request>) {
    loop {
        let asked = match player.wake_at() {
            Some(at) => receive.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => receive.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match asked {
            Ok(request) => player.ask(request, Instant::now()),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        player.tick(Instant::now());
    }
}

/// The computer's own sound device, through `rodio`.
pub struct DeviceOpener;

impl Opener for DeviceOpener {
    #[cfg(not(test))]
    fn open(&mut self) -> Option<Box<dyn Output>> {
        use rodio::cpal::BufferSize;
        use rodio::DeviceSinkBuilder;
        // A short buffer (about 10 ms), so a sound starts with the frame
        // it answers. The device's own setting when that one fails.
        // An error while it plays (the device went away) marks it lost,
        // and prints nothing.
        let lost = Arc::new(AtomicBool::new(false));
        let on_error = {
            let lost = lost.clone();
            move |_: rodio::cpal::Error| lost.store(true, Ordering::Relaxed)
        };
        let small = DeviceSinkBuilder::from_default_device().and_then(|builder| {
            builder
                .with_buffer_size(BufferSize::Fixed(512))
                .with_error_callback(on_error.clone())
                .open_stream()
        });
        // The device's own settings, then the others it offers.
        let mut sink = small
            .or_else(|_| {
                DeviceSinkBuilder::from_default_device()?
                    .with_error_callback(on_error)
                    .open_sink_or_fallback()
            })
            .ok()?;
        sink.log_on_drop(false);
        let (send, incoming) = mpsc::channel();
        sink.mixer().add(Mix {
            incoming,
            voices: Vec::with_capacity(2 * MAX_VOICES),
        });
        Some(Box::new(DeviceOutput {
            _sink: sink,
            send,
            lost,
        }))
    }

    /// Tests never open a sound device.
    #[cfg(test)]
    fn open(&mut self) -> Option<Box<dyn Output>> {
        None
    }
}

/// The open device: its voices go to the one [`Mix`] it plays.
#[cfg_attr(test, allow(dead_code))]
struct DeviceOutput {
    _sink: rodio::MixerDeviceSink,
    send: Sender<VoiceSource>,
    lost: Arc<AtomicBool>,
}

impl Output for DeviceOutput {
    fn start(&mut self, voice: Voice) {
        let _ = self.send.send(VoiceSource {
            samples: voice.samples,
            at: 0,
            gain: voice.gain,
            stop: voice.stop,
            fading: None,
        });
    }

    fn lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }
}

/// All the voices summed into one stream, under a soft limit: four loud
/// sounds at once never pass full scale and never clip hard.
struct Mix {
    incoming: Receiver<VoiceSource>,
    voices: Vec<VoiceSource>,
}

impl Iterator for Mix {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        while let Ok(voice) = self.incoming.try_recv() {
            self.voices.push(voice);
        }
        let mut sum = 0.0;
        self.voices.retain_mut(|voice| match voice.next() {
            Some(sample) => {
                sum += sample;
                true
            }
            None => false,
        });
        Some(soft_limit(sum))
    }
}

impl rodio::Source for Mix {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> rodio::ChannelCount {
        rodio::ChannelCount::MIN
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        rodio::SampleRate::new(RATE).unwrap_or(rodio::SampleRate::MIN)
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Below the knee a sample passes as it is; above, it bends smoothly
/// toward full scale and never reaches it.
const KNEE: f32 = 0.6;

fn soft_limit(x: f32) -> f32 {
    let size = x.abs();
    if size <= KNEE {
        return x;
    }
    let room = 1.0 - KNEE;
    (KNEE + room * ((size - KNEE) / room).tanh()).copysign(x)
}

/// The samples of one voice, for the [`Mix`]. When its switch is set
/// it fades out over 2 ms and ends, so a cut makes no click.
struct VoiceSource {
    samples: Arc<[f32]>,
    at: usize,
    gain: f32,
    stop: Arc<AtomicBool>,
    fading: Option<usize>,
}

const FADE: usize = (RATE / 500) as usize;

impl Iterator for VoiceSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.fading.is_none() && self.stop.load(Ordering::Relaxed) {
            self.fading = Some(FADE);
        }
        let sample = *self.samples.get(self.at)?;
        self.at += 1;
        let fade = match self.fading.as_mut() {
            Some(0) => return None,
            Some(left) => {
                *left -= 1;
                *left as f32 / FADE as f32
            }
            None => 1.0,
        };
        Some(sample * self.gain * fade)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// What the fake device was asked: each sound started, and how often
    /// it was opened and closed.
    #[derive(Default)]
    struct Log {
        opened: usize,
        closed: usize,
        started: Vec<(Moment, f32, Arc<AtomicBool>)>,
        samples: usize,
        /// The open device went away.
        lost: bool,
        /// Each device it opens goes away at once.
        flaky: bool,
    }

    struct FakeOpener {
        log: Arc<Mutex<Log>>,
        works: bool,
    }

    struct FakeOutput {
        log: Arc<Mutex<Log>>,
    }

    impl Opener for FakeOpener {
        fn open(&mut self) -> Option<Box<dyn Output>> {
            let mut log = self.log.lock().unwrap();
            log.opened += 1;
            log.lost = log.flaky;
            drop(log);
            self.works.then(|| {
                Box::new(FakeOutput {
                    log: self.log.clone(),
                }) as Box<dyn Output>
            })
        }
    }

    impl Output for FakeOutput {
        fn start(&mut self, voice: Voice) {
            let mut log = self.log.lock().unwrap();
            log.samples += voice.samples.len();
            log.started.push((voice.moment, voice.gain, voice.stop));
        }

        fn lost(&self) -> bool {
            self.log.lock().unwrap().lost
        }
    }

    impl Drop for FakeOutput {
        fn drop(&mut self) {
            self.log.lock().unwrap().closed += 1;
        }
    }

    fn player(on: bool, works: bool) -> (Player, Arc<Mutex<Log>>) {
        let log = Arc::new(Mutex::new(Log::default()));
        let opener = FakeOpener {
            log: log.clone(),
            works,
        };
        (Player::new(Box::new(opener), on, 1.0), log)
    }

    fn started(log: &Arc<Mutex<Log>>) -> Vec<Moment> {
        log.lock().unwrap().started.iter().map(|s| s.0).collect()
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_device_opens_on_the_first_sound_and_closes_after_silence() {
        let (mut player, log) = player(true, true);
        let t0 = Instant::now();
        player.tick(t0);
        assert_eq!(
            log.lock().unwrap().opened,
            0,
            "nothing opens before a sound"
        );
        assert!(!player.is_open());

        player.ask(Request::Play(Moment::Press), t0);
        assert!(player.is_open());
        assert_eq!(started(&log), [Moment::Press]);
        let wake = player.wake_at().expect("it wakes to close the device");
        assert!(wake > t0 + CLOSE_AFTER && wake < t0 + CLOSE_AFTER + ms(400));

        // A second sound keeps it open; the silence counts from its end.
        player.ask(Request::Play(Moment::Select), t0 + ms(1500));
        player.tick(t0 + ms(2600));
        assert!(player.is_open());
        player.tick(t0 + ms(1500) + CLOSE_AFTER + ms(400));
        assert!(!player.is_open());
        let log = log.lock().unwrap();
        assert_eq!((log.opened, log.closed), (1, 1));
        assert_eq!(player.wake_at(), None, "nothing more to wake for");
    }

    #[test]
    fn with_sounds_off_nothing_opens_and_turning_them_off_closes_the_device() {
        let (mut player, log) = player(false, true);
        let t0 = Instant::now();
        for (n, moment) in MOMENTS.into_iter().enumerate() {
            player.ask(Request::Play(moment), t0 + ms(100 * n as u64));
        }
        player.ask(
            Request::Later(vec![Due {
                at: t0 + ms(50),
                moment: Moment::Ready,
                cents: 0.0,
            }]),
            t0,
        );
        player.tick(t0 + ms(100));
        assert_eq!(log.lock().unwrap().opened, 0);
        assert!(started(&log).is_empty());

        player.ask(
            Request::Settings {
                on: true,
                loudness: 1.0,
            },
            t0,
        );
        player.ask(Request::Play(Moment::Land), t0);
        assert!(player.is_open());
        let stop = log.lock().unwrap().started[0].2.clone();
        player.ask(
            Request::Settings {
                on: false,
                loudness: 1.0,
            },
            t0 + ms(10),
        );
        assert!(stop.load(Ordering::Relaxed), "off cuts what plays");
        player.tick(t0 + ms(11));
        assert!(player.is_open(), "the device stays while the voices fade");
        assert_eq!(player.wake_at(), Some(t0 + ms(10) + CLOSE_WHEN_OFF));
        player.tick(t0 + ms(10) + CLOSE_WHEN_OFF);
        assert!(!player.is_open(), "then it closes");
        assert_eq!(log.lock().unwrap().closed, 1);
        assert!(CLOSE_WHEN_OFF >= Duration::from_secs_f32(2.0 * FADE as f32 / RATE as f32));
    }

    #[test]
    fn a_device_lost_while_open_is_dropped_and_the_next_sound_opens_one_again() {
        let (mut player, log) = player(true, true);
        let t0 = Instant::now();
        player.ask(Request::Play(Moment::Press), t0);
        // Long before the 2 s of silence would close it.
        log.lock().unwrap().lost = true;
        player.ask(Request::Play(Moment::Select), t0 + ms(300));
        let log = log.lock().unwrap();
        assert_eq!((log.opened, log.closed), (2, 1));
        assert_eq!(
            log.started.iter().map(|s| s.0).collect::<Vec<_>>(),
            [Moment::Press, Moment::Select]
        );
    }

    #[test]
    fn a_device_that_is_lost_again_and_again_is_not_reopened_at_every_sound() {
        let (mut player, log) = player(true, true);
        log.lock().unwrap().flaky = true;
        let t0 = Instant::now();
        // Steady sounds for 10 s, 50 ms apart.
        for n in 0..200 {
            player.ask(Request::Play(Moment::Select), t0 + ms(50 * n));
        }
        assert_eq!(
            log.lock().unwrap().opened,
            2,
            "one open and one quick reopen"
        );
        player.ask(
            Request::Play(Moment::Select),
            t0 + ms(100) + RETRY_AFTER + ms(1),
        );
        assert_eq!(log.lock().unwrap().opened, 3, "tried again after a while");
    }

    #[test]
    fn four_loud_sounds_at_once_stay_under_full_scale() {
        let loudest = MOMENTS
            .iter()
            .map(|&moment| synth::make(moment, 0.0))
            .max_by(|a, b| peak(a).total_cmp(&peak(b)))
            .unwrap();
        let (send, incoming) = mpsc::channel();
        let mut mix = Mix {
            incoming,
            voices: Vec::new(),
        };
        let loud = crate::sound::Loudness::Loud.gain();
        for _ in 0..MAX_VOICES {
            send.send(VoiceSource {
                samples: Arc::from(loudest.clone()),
                at: 0,
                gain: loud,
                stop: Arc::new(AtomicBool::new(false)),
                fading: None,
            })
            .unwrap();
        }
        let summed: Vec<f32> = mix.by_ref().take(loudest.len()).collect();
        assert!(
            peak(&loudest) * loud * MAX_VOICES as f32 > 1.5,
            "the sum would clip"
        );
        assert!(peak(&summed) < 1.0, "{}", peak(&summed));
        assert!(peak(&summed) > 0.9, "it is limited, not turned down");
        // A single quiet sound passes as it is made.
        send.send(VoiceSource {
            samples: Arc::from(loudest.clone()),
            at: 0,
            gain: 1.0,
            stop: Arc::new(AtomicBool::new(false)),
            fading: None,
        })
        .unwrap();
        let alone: Vec<f32> = mix.take(loudest.len()).collect();
        assert_eq!(alone, loudest);
        assert!(peak(&loudest) <= KNEE);
    }

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0, |most, s| most.max(s.abs()))
    }

    #[test]
    fn a_missing_device_is_silent_and_is_not_tried_at_every_sound() {
        let (mut player, log) = player(true, false);
        let t0 = Instant::now();
        for n in 0..20 {
            player.ask(Request::Play(Moment::Select), t0 + ms(100 * n));
        }
        assert_eq!(log.lock().unwrap().opened, 1);
        assert!(started(&log).is_empty());
        assert_eq!(player.wake_at(), None);
        player.ask(Request::Play(Moment::Select), t0 + RETRY_AFTER + ms(1));
        assert_eq!(log.lock().unwrap().opened, 2, "tried again after a while");
    }

    #[test]
    fn the_same_sound_again_cuts_the_one_before_and_fast_repeats_are_thinned() {
        let (mut player, log) = player(true, true);
        let t0 = Instant::now();
        player.ask(Request::Play(Moment::Select), t0);
        player.ask(Request::Play(Moment::Select), t0 + ms(10));
        assert_eq!(started(&log).len(), 1, "10 ms later it is the same click");
        player.ask(Request::Play(Moment::Select), t0 + ms(60));
        let log = log.lock().unwrap();
        assert_eq!(log.started.len(), 2);
        assert!(log.started[0].2.load(Ordering::Relaxed), "the first is cut");
        assert!(!log.started[1].2.load(Ordering::Relaxed));
    }

    #[test]
    fn at_most_a_few_sounds_play_at_once() {
        let (mut player, log) = player(true, true);
        let t0 = Instant::now();
        let moments = [
            Moment::Ready,
            Moment::Land,
            Moment::LightUp,
            Moment::Error,
            Moment::AgentDone,
        ];
        for (n, moment) in moments.into_iter().enumerate() {
            player.ask(Request::Play(moment), t0 + ms(5 * n as u64));
        }
        let log = log.lock().unwrap();
        let cut: Vec<bool> = log
            .started
            .iter()
            .map(|s| s.2.load(Ordering::Relaxed))
            .collect();
        assert_eq!(cut, [true, false, false, false, false]);
        assert_eq!(MAX_VOICES, 4);
    }

    #[test]
    fn sounds_asked_for_later_play_at_their_time_and_a_new_build_replaces_the_old() {
        let (mut player, log) = player(true, true);
        let t0 = Instant::now();
        let due = |after: u64, moment| Due {
            at: t0 + ms(after),
            moment,
            cents: 0.0,
        };
        player.ask(
            Request::Later(vec![due(200, Moment::BuildTap), due(100, Moment::BuildTap)]),
            t0,
        );
        assert_eq!(player.wake_at(), Some(t0 + ms(100)));
        player.tick(t0 + ms(101));
        assert_eq!(started(&log), [Moment::BuildTap]);
        // Built again before the second tap: only the new one's sounds.
        player.ask(Request::Later(vec![due(300, Moment::Ready)]), t0 + ms(150));
        player.tick(t0 + ms(301));
        assert_eq!(started(&log), [Moment::BuildTap, Moment::Ready]);
        // One that comes far too late is dropped.
        player.ask(Request::Later(vec![due(400, Moment::Ready)]), t0 + ms(350));
        player.tick(t0 + ms(900));
        assert_eq!(started(&log).len(), 2);
    }

    #[test]
    fn the_loudness_goes_with_each_sound() {
        let (mut player, log) = player(true, true);
        let t0 = Instant::now();
        player.ask(
            Request::Settings {
                on: true,
                loudness: 2.0,
            },
            t0,
        );
        player.ask(Request::Play(Moment::Press), t0);
        assert_eq!(log.lock().unwrap().started[0].1, 2.0);
    }

    #[test]
    fn the_thread_plays_off_the_caller_and_closes_the_device_after_silence() {
        let log = Arc::new(Mutex::new(Log::default()));
        let opener = FakeOpener {
            log: log.clone(),
            works: true,
        };
        let send = spawn(move || Player::new(Box::new(opener), true, 1.0).closing_after(ms(30)));
        send.send(Request::Play(Moment::Press)).unwrap();
        let waited = Instant::now();
        while log.lock().unwrap().closed == 0 {
            assert!(waited.elapsed() < Duration::from_secs(20), "never closed");
            std::thread::sleep(ms(5));
        }
        let log = log.lock().unwrap();
        assert_eq!((log.opened, log.closed), (1, 1));
        let moments: Vec<Moment> = log.started.iter().map(|s| s.0).collect();
        assert_eq!(moments, [Moment::Press]);
        assert!(log.samples > 0);
    }

    #[test]
    fn tests_never_open_the_sound_device() {
        assert!(DeviceOpener.open().is_none());
    }

    #[test]
    fn a_cut_voice_fades_out_in_two_milliseconds() {
        let stop = Arc::new(AtomicBool::new(false));
        let mut source = VoiceSource {
            samples: Arc::from(vec![0.5; 4800]),
            at: 0,
            gain: 1.0,
            stop: stop.clone(),
            fading: None,
        };
        assert_eq!(source.by_ref().take(10).count(), 10);
        stop.store(true, Ordering::Relaxed);
        let rest: Vec<f32> = source.collect();
        assert_eq!(rest.len(), FADE);
        assert!(rest.windows(2).all(|w| w[1] <= w[0]));
        assert!(rest.last().copied().unwrap_or(1.0) < 0.01);
    }
}
