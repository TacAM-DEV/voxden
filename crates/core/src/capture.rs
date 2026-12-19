//! Microphone samples in, Opus packets out.

use nnnoiseless::DenoiseState;
use opus::{Application, Bitrate, Channels, Encoder};
use voxden_proto::{FRAME, MAX_OPUS_BYTES, SAMPLE_RATE};

const BITRATE: i32 = 48_000;
/// Keep sending this long after the key is released, so the last syllable survives.
const PTT_HANG_FRAMES: u32 = 8;
const VOICE_HANG_FRAMES: u32 = 20;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gate {
    /// Never send (muted).
    Closed,
    PushToTalk {
        pressed: bool,
    },
    /// Send while the level is above the threshold (dBFS).
    VoiceActivation {
        threshold_db: f32,
    },
}

pub struct Capture {
    encoder: Encoder,
    denoiser: Box<DenoiseState<'static>>,
    pending: Vec<f32>,
    /// The previous silent frame, sent first so voice activation does not cut the onset.
    preroll: Option<Vec<f32>>,
    hang: u32,
    sending: bool,
    seq: u32,
    level_db: f32,
}

impl Capture {
    pub fn new() -> anyhow::Result<Self> {
        let mut encoder = Encoder::new(SAMPLE_RATE, Channels::Mono, Application::Voip)?;
        encoder.set_bitrate(Bitrate::Bits(BITRATE))?;
        encoder.set_inband_fec(true)?;
        encoder.set_packet_loss_perc(5)?;
        Ok(Self {
            encoder,
            denoiser: DenoiseState::new(),
            pending: Vec::with_capacity(FRAME * 2),
            preroll: None,
            hang: 0,
            sending: false,
            seq: 0,
            level_db: -100.0,
        })
    }

    pub fn is_sending(&self) -> bool {
        self.sending
    }

    /// Level of the last frame after noise suppression, in dBFS.
    pub fn level_db(&self) -> f32 {
        self.level_db
    }

    /// Takes 48 kHz mono samples and calls `send(seq, opus)` for every packet.
    pub fn push(
        &mut self,
        samples: &[f32],
        gate: Gate,
        denoise: bool,
        mut send: impl FnMut(u32, &[u8]),
    ) {
        self.pending.extend_from_slice(samples);
        while self.pending.len() >= FRAME {
            let mut frame: Vec<f32> = self.pending.drain(..FRAME).collect();
            if denoise {
                self.denoise(&mut frame);
            }
            self.level_db = level_db(&frame);
            self.process(frame, gate, &mut send);
        }
    }

    fn process(&mut self, frame: Vec<f32>, gate: Gate, send: &mut impl FnMut(u32, &[u8])) {
        let (open, hang) = match gate {
            Gate::Closed => {
                self.hang = 0;
                (false, 0)
            }
            Gate::PushToTalk { pressed } => (pressed, PTT_HANG_FRAMES),
            Gate::VoiceActivation { threshold_db } => {
                (self.level_db >= threshold_db, VOICE_HANG_FRAMES)
            }
        };
        if open {
            self.hang = hang;
        } else {
            self.hang = self.hang.saturating_sub(1);
        }

        if open || self.hang > 0 {
            if !self.sending {
                self.sending = true;
                let preroll = self.preroll.take();
                if let (Some(previous), Gate::VoiceActivation { .. }) = (preroll, gate) {
                    self.encode(&previous, send);
                }
            }
            self.encode(&frame, send);
        } else {
            if self.sending {
                self.sending = false;
                self.next_packet(&[], send);
            }
            self.preroll = Some(frame);
        }
    }

    fn encode(&mut self, frame: &[f32], send: &mut impl FnMut(u32, &[u8])) {
        let mut out = [0; MAX_OPUS_BYTES];
        if let Ok(len @ 1..) = self.encoder.encode_float(frame, &mut out) {
            self.next_packet(&out[..len], send);
        }
    }

    fn next_packet(&mut self, opus: &[u8], send: &mut impl FnMut(u32, &[u8])) {
        send(self.seq, opus);
        self.seq = self.seq.wrapping_add(1);
    }

    fn denoise(&mut self, frame: &mut [f32]) {
        // RNNoise works on 10 ms blocks in the 16-bit range.
        let mut input = [0.0; DenoiseState::FRAME_SIZE];
        let mut output = [0.0; DenoiseState::FRAME_SIZE];
        for block in frame.as_chunks_mut::<{ DenoiseState::FRAME_SIZE }>().0 {
            for (i, s) in input.iter_mut().zip(block.iter()) {
                *i = s * 32_767.0;
            }
            self.denoiser.process_frame(&mut output, &input);
            for (s, o) in block.iter_mut().zip(output) {
                *s = (o / 32_767.0).clamp(-1.0, 1.0);
            }
        }
    }
}

fn level_db(frame: &[f32]) -> f32 {
    let power = frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32;
    10.0 * power.max(1e-10).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(c: &mut Capture, gate: Gate, value: f32, frames: usize) -> Vec<(u32, bool)> {
        let samples: Vec<f32> = (0..FRAME * frames)
            .map(|i| if i % 100 < 50 { value } else { -value })
            .collect();
        let mut sent = Vec::new();
        c.push(&samples, gate, false, |seq, opus| {
            sent.push((seq, opus.is_empty()))
        });
        sent
    }

    #[test]
    fn push_to_talk_ends_with_a_marker() {
        let mut c = Capture::new().unwrap();
        assert!(run(&mut c, Gate::PushToTalk { pressed: false }, 0.5, 3).is_empty());
        let on = run(&mut c, Gate::PushToTalk { pressed: true }, 0.5, 5);
        assert_eq!(on.len(), 5);
        let off = run(&mut c, Gate::PushToTalk { pressed: false }, 0.5, 20);
        assert_eq!(off.iter().filter(|(_, end)| *end).count(), 1);
        assert!(off.last().unwrap().1);
        assert_eq!(off.last().unwrap().0 as usize, on.len() + off.len() - 1);
    }

    #[test]
    fn muting_stops_at_once() {
        let mut c = Capture::new().unwrap();
        run(&mut c, Gate::PushToTalk { pressed: true }, 0.5, 5);
        let sent = run(&mut c, Gate::Closed, 0.5, 5);
        assert_eq!(sent.len(), 1);
        assert!(sent[0].1);
    }

    #[test]
    fn voice_activation_follows_the_level() {
        let gate = Gate::VoiceActivation {
            threshold_db: -40.0,
        };
        let mut c = Capture::new().unwrap();
        assert!(run(&mut c, gate, 0.001, 10).is_empty());
        assert_eq!(run(&mut c, gate, 0.5, 4).len(), 5); // including the pre-roll
    }
}
