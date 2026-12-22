//! Sound cards. One thread owns the streams and opens them again when a device
//! disappears, the default device changes or the user picks another one.

use std::{
    fmt::Write,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{sync_channel, Receiver},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use anyhow::{anyhow, bail, Result};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    Device, FromSample, Sample, SampleFormat, SizedSample, Stream, SupportedStreamConfig,
};
use voxden_core::{
    capture::{Capture, Gate},
    resample::Resampler,
};
use voxden_proto::SAMPLE_RATE;

use crate::{
    controller::Shared,
    lang::{tf, tr},
    settings::TalkMode,
    sounds::Sound,
};

const CHECK_INTERVAL: Duration = Duration::from_millis(200);
/// How often to look for a new default device, and the pause after a failure.
const DEVICE_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq)]
pub enum Direction {
    Input,
    Output,
}

pub fn spawn(shared: Arc<Shared>) -> Result<()> {
    // Kept across device changes, so the packet numbers go on.
    let capture = Arc::new(Mutex::new(Capture::new()?));
    std::thread::Builder::new()
        .name("audio".into())
        .spawn(move || {
            let mut input = Slot::new(Direction::Input);
            let mut output = Slot::new(Direction::Output);
            loop {
                input.update(&shared, |device, config, failed| {
                    open_input(device, config, failed, shared.clone(), capture.clone())
                });
                output.update(&shared, |device, config, failed| {
                    open_output(device, config, failed, shared.clone())
                });
                std::thread::sleep(CHECK_INTERVAL);
            }
        })?;
    Ok(())
}

struct Slot {
    direction: Direction,
    open: Option<Open>,
    next_check: Instant,
    needed_until: Instant,
    wanted: Option<String>,
}

struct Open {
    _stream: Stream,
    name: String,
    failed: Arc<AtomicBool>,
}

impl Slot {
    fn new(direction: Direction) -> Self {
        Self {
            direction,
            open: None,
            next_check: Instant::now(),
            needed_until: Instant::now(),
            wanted: None,
        }
    }

    fn update(
        &mut self,
        shared: &Shared,
        open: impl FnOnce(&Device, &SupportedStreamConfig, Arc<AtomicBool>) -> Result<Stream>,
    ) {
        // The microphone is only open while connected, the speakers also for the sounds
        // around it.
        let online = shared.is_online();
        let sound = self.direction == Direction::Output && shared.mixer.lock().unwrap().has_sound();
        if online || sound {
            // Let the device play what it already has before it is closed.
            self.needed_until = Instant::now() + Duration::from_secs(1);
        }
        let needed = match self.direction {
            Direction::Input => online,
            Direction::Output => Instant::now() < self.needed_until,
        };
        if !needed {
            self.open = None;
            self.next_check = Instant::now();
            return;
        }
        let wanted = {
            let settings = shared.settings.lock().unwrap();
            match self.direction {
                Direction::Input => settings.input_device.clone(),
                Direction::Output => settings.output_device.clone(),
            }
        };
        if wanted != self.wanted {
            self.wanted = wanted;
            self.next_check = Instant::now();
        }
        if self.open.as_ref().is_some_and(|o| o.failed.load(Relaxed)) {
            self.open = None;
        }
        if Instant::now() < self.next_check {
            return;
        }
        self.next_check = Instant::now() + DEVICE_INTERVAL;

        let result = self.reopen_if_needed(open);
        if result.is_err() && self.direction == Direction::Output {
            // It would come much later, when it means nothing any more.
            shared.mixer.lock().unwrap().stop_sound();
        }
        let error = match self.direction {
            Direction::Input => &shared.input_error,
            Direction::Output => &shared.output_error,
        };
        *error.lock().unwrap() = result.err().map(|e| e.to_string());
    }

    fn reopen_if_needed(
        &mut self,
        open: impl FnOnce(&Device, &SupportedStreamConfig, Arc<AtomicBool>) -> Result<Stream>,
    ) -> Result<()> {
        let device = find_device(self.direction, self.wanted.as_deref())?;
        let name = device.name()?;
        if self.open.as_ref().is_some_and(|o| o.name == name) {
            return Ok(());
        }
        self.open = None;
        let config = default_config(&device, self.direction)?;
        let failed = Arc::new(AtomicBool::new(false));
        let stream = open(&device, &config, failed.clone())?;
        stream.play()?;
        self.open = Some(Open {
            _stream: stream,
            name,
            failed,
        });
        Ok(())
    }
}

fn default_config(device: &Device, direction: Direction) -> Result<SupportedStreamConfig> {
    Ok(match direction {
        Direction::Input => device.default_input_config()?,
        Direction::Output => device.default_output_config()?,
    })
}

fn find_device(direction: Direction, name: Option<&str>) -> Result<Device> {
    let host = cpal::default_host();
    let Some(name) = name else {
        return match direction {
            Direction::Input => host
                .default_input_device()
                .ok_or(anyhow!(tr("no microphone found"))),
            Direction::Output => host
                .default_output_device()
                .ok_or(anyhow!(tr("no speakers found"))),
        };
    };
    devices(direction)?
        .into_iter()
        .find(|d| d.name().is_ok_and(|n| n == name))
        .ok_or_else(|| anyhow!(tf("\"{name}\" is not connected", &[&name])))
}

fn devices(direction: Direction) -> Result<Vec<Device>> {
    let host = cpal::default_host();
    Ok(match direction {
        Direction::Input => host.input_devices()?.collect(),
        Direction::Output => host.output_devices()?.collect(),
    })
}

pub fn device_names(direction: Direction) -> Vec<String> {
    let mut names: Vec<String> = devices(direction)
        .unwrap_or_default()
        .iter()
        .filter_map(|d| d.name().ok())
        .collect();
    names.dedup();
    names
}

/// Text for `--list-audio`. Opens no stream.
pub fn describe_devices() -> String {
    let mut text = String::new();
    for (title, direction) in [("Input", Direction::Input), ("Output", Direction::Output)] {
        let default = find_device(direction, None)
            .and_then(|d| Ok(d.name()?))
            .ok();
        for device in devices(direction).unwrap_or_default() {
            let name = device.name().unwrap_or_default();
            let mark = if Some(&name) == default.as_ref() {
                " (default)"
            } else {
                ""
            };
            let _ = match default_config(&device, direction) {
                Ok(c) => writeln!(
                    text,
                    "{title}: {name}{mark}: {} Hz, {} channels, {}",
                    c.sample_rate().0,
                    c.channels(),
                    c.sample_format()
                ),
                Err(e) => writeln!(text, "{title}: {name}{mark}: {e}"),
            };
        }
    }
    text
}

/// Calls `$build::<T>` with the sample type the device uses.
macro_rules! for_format {
    ($format:expr, $build:ident ( $($arg:expr),* )) => {
        match $format {
            SampleFormat::F32 => $build::<f32>($($arg),*),
            SampleFormat::I16 => $build::<i16>($($arg),*),
            SampleFormat::U16 => $build::<u16>($($arg),*),
            SampleFormat::I32 => $build::<i32>($($arg),*),
            SampleFormat::U8 => $build::<u8>($($arg),*),
            other => bail!("unsupported sample format {other}"),
        }
    };
}

fn open_input(
    device: &Device,
    config: &SupportedStreamConfig,
    failed: Arc<AtomicBool>,
    shared: Arc<Shared>,
    capture: Arc<Mutex<Capture>>,
) -> Result<Stream> {
    // The callback only hands samples over; encoding happens in its own thread,
    // which ends when the stream and with it the sender is dropped.
    let (sender, receiver) = sync_channel::<Vec<f32>>(64);
    let stream = for_format!(
        config.sample_format(),
        input_stream(device, config, failed, sender)
    )?;
    std::thread::Builder::new()
        .name("capture".into())
        .spawn(move || capture_loop(receiver, &shared, &capture))?;
    Ok(stream)
}

fn input_stream<T>(
    device: &Device,
    config: &SupportedStreamConfig,
    failed: Arc<AtomicBool>,
    sender: std::sync::mpsc::SyncSender<Vec<f32>>,
) -> Result<Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = config.channels() as usize;
    let mut resampler = Resampler::new(config.sample_rate().0, SAMPLE_RATE);
    Ok(device.build_input_stream(
        &config.config(),
        move |data: &[T], _| {
            let mut mono = Vec::with_capacity(data.len() / channels * 2);
            for frame in data.chunks_exact(channels) {
                let sum: f32 = frame.iter().map(|s| f32::from_sample(*s)).sum();
                resampler.push(sum / channels as f32, |s| mono.push(s));
            }
            let _ = sender.try_send(mono);
        },
        move |_| failed.store(true, Relaxed),
        None,
    )?)
}

/// Notices when the user talks although nobody can hear it.
#[derive(Default)]
struct MutedWarning {
    talked: f32,
    pause: f32,
}

impl MutedWarning {
    /// Returns whether to warn now: after a moment of talking, but not all the time.
    fn update(&mut self, talking: bool, seconds: f32) -> bool {
        const AFTER_SECONDS: f32 = 0.5;
        const PAUSE_SECONDS: f32 = 15.0;
        self.pause = (self.pause - seconds).max(0.0);
        // Gaps between words do not start it all over.
        let change = if talking { seconds } else { -seconds };
        self.talked = (self.talked + change).clamp(0.0, AFTER_SECONDS);
        let warn = self.talked >= AFTER_SECONDS && self.pause == 0.0;
        if warn {
            self.talked = 0.0;
            self.pause = PAUSE_SECONDS;
        }
        warn
    }
}

fn capture_loop(receiver: Receiver<Vec<f32>>, shared: &Shared, capture: &Mutex<Capture>) {
    let mut warning = MutedWarning::default();
    let mut was_sending = false;
    while let Ok(samples) = receiver.recv() {
        let may_talk = shared.may_talk();
        let (gate, open_gate, denoise) = {
            let s = shared.settings.lock().unwrap();
            let open_gate = match s.talk_mode {
                TalkMode::PushToTalk => Gate::PushToTalk {
                    pressed: shared.talk_button.load(Relaxed)
                        || shared.talk_key.load(Relaxed)
                        || shared.talk_remote.load(Relaxed),
                },
                TalkMode::VoiceActivation => Gate::VoiceActivation {
                    threshold_db: s.threshold_db,
                },
            };
            let muted = shared.muted.load(Relaxed) || shared.deafened.load(Relaxed);
            // The server would drop it: then nothing here may look like talking.
            let closed = muted || !may_talk;
            let gate = if closed { Gate::Closed } else { open_gate };
            (gate, open_gate, s.noise_suppression)
        };
        let session = shared.session.lock().unwrap().clone();
        let mut capture = capture.lock().unwrap();
        capture.push(&samples, gate, denoise, |seq, opus| {
            if let Some(session) = &session {
                session.send_voice(seq, opus);
            }
        });
        let (sending, level_db) = (capture.is_sending(), capture.level_db());
        drop(capture);
        shared.sending.store(sending, Relaxed);
        shared.level_db.set(level_db);

        if sending != was_sending {
            was_sending = sending;
            shared.play(if sending {
                Sound::TalkStart
            } else {
                Sound::TalkEnd
            });
        }
        let would_send = match open_gate {
            Gate::Closed => false,
            Gate::PushToTalk { pressed } => pressed,
            Gate::VoiceActivation { threshold_db } => level_db >= threshold_db,
        };
        let seconds = samples.len() as f32 / SAMPLE_RATE as f32;
        if warning.update(gate == Gate::Closed && would_send, seconds) {
            shared.play(Sound::TalkingWhileMuted);
        }
    }
    shared.sending.store(false, Relaxed);
    shared.level_db.set(-100.0);
}

fn open_output(
    device: &Device,
    config: &SupportedStreamConfig,
    failed: Arc<AtomicBool>,
    shared: Arc<Shared>,
) -> Result<Stream> {
    for_format!(
        config.sample_format(),
        output_stream(device, config, failed, shared)
    )
}

fn output_stream<T>(
    device: &Device,
    config: &SupportedStreamConfig,
    failed: Arc<AtomicBool>,
    shared: Arc<Shared>,
) -> Result<Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels() as usize;
    let mut resampler = Resampler::new(SAMPLE_RATE, config.sample_rate().0);
    Ok(device.build_output_stream(
        &config.config(),
        move |data: &mut [T], _| {
            let volume = shared.settings.lock().unwrap().volume;
            let mut mixer = shared.mixer.lock().unwrap();
            mixer.voices_muted = shared.deafened.load(Relaxed);
            for frame in data.chunks_mut(channels) {
                let s = resampler.next(|| mixer.next_sample()) * volume;
                // Surround devices: front left and right only, not the subwoofer and the rest.
                let front = channels.min(2);
                frame[..front].fill(T::from_sample(s.clamp(-1.0, 1.0)));
                frame[front..].fill(T::EQUILIBRIUM);
            }
        },
        move |_| failed.store(true, Relaxed),
        None,
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_when_talking_while_muted() {
        let mut warning = MutedWarning::default();
        let mut run = |talking, seconds: f32| {
            let steps = (seconds / 0.02) as usize;
            (0..steps).filter(|_| warning.update(talking, 0.02)).count()
        };
        assert_eq!(run(true, 0.3), 0, "a cough");
        assert_eq!(run(false, 5.0), 0);
        assert_eq!(run(true, 2.0), 1);
        assert_eq!(run(true, 10.0), 0, "not all the time");
        assert_eq!(run(true, 10.0), 1);
    }
}
