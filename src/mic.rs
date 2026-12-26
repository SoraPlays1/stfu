//! Listens to the chosen microphone on its own thread, and recovers when it's unplugged.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample, StreamConfig};

use crate::detector::{Analyzer, Detector, SILENCE_DB};
use crate::settings::Mic;
use crate::state::{MicStatus, Shared};

/// How often to look for a missing microphone and refresh the list of them.
const RETRY: Duration = Duration::from_secs(2);
/// A working microphone sends sound many times a second, even when it's quiet.
const STALLED: Duration = Duration::from_secs(5);

pub enum Command {
    /// The chosen microphone, pause or the settings window changed.
    Changed,
    Lost {
        stream: u64,
        status: MicStatus,
    },
}

/// Starts listening. `too_loud` is called repeatedly for as long as the Talker is Too Loud.
pub fn start(shared: Shared, too_loud: impl Fn() + Clone + Send + 'static) -> Sender<Command> {
    let (sender, receiver) = mpsc::channel();
    let commands = sender.clone();
    thread::spawn(move || run(&shared, too_loud, &commands, &receiver));
    sender
}

fn run(
    shared: &Shared,
    too_loud: impl Fn() + Clone + Send + 'static,
    commands: &Sender<Command>,
    receiver: &Receiver<Command>,
) {
    let host = cpal::default_host();
    let mut open: Option<(String, cpal::Stream)> = None;
    let mut stream_number = 0;
    loop {
        let (wanted, settings_open, heard_at) = {
            let state = shared.lock();
            (state.wanted_mic(), state.settings_open, state.heard_at)
        };
        if settings_open {
            // cpal panics if a microphone vanishes while its name is being read.
            if let Ok(mics) = catch_unwind(AssertUnwindSafe(|| connected(&host))) {
                shared.lock().mics = mics;
            }
        }

        let still_right = matches!((&open, &wanted), (Some((id, _)), Some(mic)) if *id == mic.id);
        if !still_right || heard_at.is_none_or(|at| at.elapsed() > STALLED) {
            open = None;
        }
        if open.is_none() {
            let status = match &wanted {
                None => idle_status(shared),
                Some(mic) => {
                    stream_number += 1;
                    // Gives the new stream a fresh chance before it counts as stalled.
                    shared.lock().heard_at = Some(Instant::now());
                    let ear = Ear::new(shared.clone(), too_loud.clone());
                    match listen(&host, mic, ear, stream_number, commands.clone()) {
                        Ok(stream) => {
                            open = Some((mic.id.clone(), stream));
                            MicStatus::Listening
                        }
                        Err(status) => status,
                    }
                }
            };
            let mut state = shared.lock();
            state.status = status;
            if open.is_none() {
                state.level_db = SILENCE_DB;
            }
        }

        match receiver.recv_timeout(RETRY) {
            Ok(Command::Lost { stream, status }) if stream == stream_number => {
                open = None;
                let mut state = shared.lock();
                state.status = status;
                state.level_db = SILENCE_DB;
                drop(state);
                // Reopening at once would spin if the microphone keeps failing.
                thread::sleep(Duration::from_millis(300));
            }
            Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn idle_status(shared: &Shared) -> MicStatus {
    if shared.lock().settings.mic.is_none() {
        MicStatus::NotChosen
    } else {
        MicStatus::Paused
    }
}

fn connected(host: &cpal::Host) -> Vec<Mic> {
    let mut mics: Vec<Mic> = host
        .input_devices()
        .into_iter()
        .flatten()
        .filter_map(|device| {
            Some(Mic {
                id: device.id().ok()?.to_string(),
                name: device.description().ok()?.name().to_owned(),
            })
        })
        .collect();
    mics.sort_by(|a, b| a.name.cmp(&b.name));
    mics
}

fn listen(
    host: &cpal::Host,
    mic: &Mic,
    ear: Ear<impl Fn() + Send + 'static>,
    stream: u64,
    commands: Sender<Command>,
) -> Result<cpal::Stream, MicStatus> {
    let id = mic.id.parse().map_err(|_| MicStatus::Missing)?;
    let device = host.device_by_id(&id).ok_or(MicStatus::Missing)?;
    let config = device.default_input_config().map_err(|e| status_for(&e))?;
    let format = config.sample_format();
    let config = config.config();
    let lost = move |error: cpal::Error| {
        // These are only reports. The sound keeps coming.
        if !matches!(
            error.kind(),
            ErrorKind::Xrun | ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged
        ) {
            let status = status_for(&error);
            let _ = commands.send(Command::Lost { stream, status });
        }
    };
    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, config, ear, lost),
        SampleFormat::F64 => build::<f64>(&device, config, ear, lost),
        SampleFormat::I8 => build::<i8>(&device, config, ear, lost),
        SampleFormat::I16 => build::<i16>(&device, config, ear, lost),
        SampleFormat::I24 => build::<cpal::I24>(&device, config, ear, lost),
        SampleFormat::I32 => build::<i32>(&device, config, ear, lost),
        SampleFormat::U8 => build::<u8>(&device, config, ear, lost),
        SampleFormat::U16 => build::<u16>(&device, config, ear, lost),
        other => {
            return Err(MicStatus::Failed(format!(
                "Its sound format ({other}) isn't supported."
            )));
        }
    }
    .map_err(|e| status_for(&e))?;
    stream.play().map_err(|e| status_for(&e))?;
    Ok(stream)
}

fn build<T>(
    device: &cpal::Device,
    config: StreamConfig,
    mut ear: Ear<impl Fn() + Send + 'static>,
    lost: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels.max(1));
    let mut analyzer = Analyzer::new(config.sample_rate);
    device.build_input_stream(
        config,
        move |samples: &[T], _: &_| {
            for moment in samples.chunks_exact(channels) {
                let sum: f32 = moment.iter().map(|&s| f32::from_sample_(s)).sum();
                ear.hear(&mut analyzer, sum / channels as f32);
            }
        },
        lost,
        None,
    )
}

fn status_for(error: &cpal::Error) -> MicStatus {
    match error.kind() {
        ErrorKind::DeviceNotAvailable => MicStatus::Missing,
        ErrorKind::PermissionDenied => MicStatus::Blocked,
        ErrorKind::DeviceBusy => MicStatus::Busy,
        _ => MicStatus::Failed(error.to_string()),
    }
}

/// Follows what one microphone hears and reports when the Talker is Too Loud.
struct Ear<F> {
    detector: Detector,
    shared: Shared,
    too_loud: F,
}

impl<F: Fn()> Ear<F> {
    fn new(shared: Shared, too_loud: F) -> Self {
        Self {
            detector: Detector::default(),
            shared,
            too_loud,
        }
    }

    fn hear(&mut self, analyzer: &mut Analyzer, sample: f32) {
        let Some(frame) = analyzer.push(sample) else {
            return;
        };
        let now = Instant::now();
        let mut state = self.shared.lock();
        state.level_db = frame.level_db;
        state.heard_at = Some(now);
        if let Some(calibration) = &mut state.calibration {
            calibration.step(frame);
            // What was said during calibration shouldn't count right after it.
            self.detector = Detector::default();
            return;
        }
        let Some(limit) = state.settings.limit() else {
            return;
        };
        if self.detector.step(frame, limit.limit_db) {
            state.too_loud_at = Some(now);
            drop(state);
            (self.too_loud)();
        }
    }
}

/// Plays a 16-bit .wav file over and over in place of a microphone, for testing.
pub fn simulate(shared: Shared, file: PathBuf, too_loud: impl Fn() + Send + 'static) {
    thread::spawn(move || {
        let mut wav = hound::WavReader::open(&file).expect("the test recording can be read");
        let spec = wav.spec();
        let samples: Vec<f32> = wav
            .samples::<i16>()
            .map(|s| f32::from(s.expect("a 16-bit recording")) / 32768.0)
            .collect();
        shared.lock().status = MicStatus::Listening;
        let mut ear = Ear::new(shared, too_loud);
        let mut analyzer = Analyzer::new(spec.sample_rate);
        let channels = usize::from(spec.channels);
        let started = Instant::now();
        for (i, moment) in samples.chunks_exact(channels).cycle().enumerate() {
            let due = Duration::from_secs_f64(i as f64 / f64::from(spec.sample_rate));
            if let Some(early) = due.checked_sub(started.elapsed()) {
                thread::sleep(early);
            }
            ear.hear(&mut analyzer, moment.iter().sum::<f32>() / channels as f32);
        }
    });
}
