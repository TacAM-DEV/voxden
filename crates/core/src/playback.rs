//! Voice packets of all speakers in, one mixed 48 kHz mono signal out.

use std::collections::{hash_map::Entry, HashMap, VecDeque};

use opus::{Channels, Decoder};
use voxden_proto::{UserId, VoicePacket, FRAME, SAMPLE_RATE};

use crate::jitter::{JitterBuffer, Playout};

struct Speaker {
    jitter: JitterBuffer,
    decoder: Decoder,
    volume: f32,
}

#[derive(Default)]
pub struct Mixer {
    speakers: HashMap<UserId, Speaker>,
    ready: VecDeque<f32>,
    /// A sound of the program itself, played on top of the voices.
    sound: VecDeque<f32>,
}

impl Mixer {
    /// `volume` is the gain for this speaker, 1.0 leaves the voice as it is.
    pub fn push(&mut self, packet: VoicePacket, volume: f32) {
        let speaker = match self.speakers.entry(packet.sender) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let Ok(decoder) = Decoder::new(SAMPLE_RATE, Channels::Mono) else {
                    return;
                };
                entry.insert(Speaker {
                    jitter: JitterBuffer::default(),
                    decoder,
                    volume,
                })
            }
        };
        speaker.volume = volume;
        speaker.jitter.push(packet);
    }

    /// Plays 48 kHz mono samples; ignored while another sound is still playing,
    /// so that many changes at once do not pile up.
    pub fn play(&mut self, samples: Vec<f32>) {
        if self.sound.is_empty() {
            self.sound = samples.into();
        }
    }

    pub fn remove(&mut self, id: UserId) {
        self.speakers.remove(&id);
    }

    /// Forgets all voices.
    pub fn clear(&mut self) {
        self.speakers.clear();
        self.ready.clear();
    }

    pub fn is_speaking(&self, id: UserId) -> bool {
        self.speakers
            .get(&id)
            .is_some_and(|s| s.jitter.is_playing())
    }

    /// The next output sample. The sound card calls this, so its clock drives playback.
    pub fn next_sample(&mut self) -> f32 {
        if self.ready.is_empty() {
            self.mix_frame();
        }
        let sound = self.sound.pop_front().unwrap_or(0.0);
        soft_limit(self.ready.pop_front().unwrap_or(0.0) + sound)
    }

    fn mix_frame(&mut self) {
        let mut mix = [0.0f32; FRAME];
        let mut pcm = [0.0f32; FRAME];
        for speaker in self.speakers.values_mut() {
            let decoded = match speaker.jitter.pop() {
                Playout::Silence => continue,
                Playout::Frame(opus) => speaker.decoder.decode_float(&opus, &mut pcm, false),
                Playout::Lost(Some(next)) => speaker.decoder.decode_float(&next, &mut pcm, true),
                // An empty packet asks Opus to conceal the gap.
                Playout::Lost(None) => speaker.decoder.decode_float(&[], &mut pcm, false),
            };
            if let Ok(len) = decoded {
                for (m, s) in mix.iter_mut().zip(&pcm[..len]) {
                    *m += s * speaker.volume;
                }
            }
        }
        self.ready.extend(mix);
    }
}

/// Leaves normal levels alone and bends loud ones, so several voices do not clip harshly.
fn soft_limit(x: f32) -> f32 {
    const KNEE: f32 = 0.8;
    if x.abs() <= KNEE {
        return x;
    }
    let over = (x.abs() - KNEE) / (1.0 - KNEE);
    x.signum() * (KNEE + (1.0 - KNEE) * over.tanh())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiter_never_clips() {
        assert_eq!(soft_limit(0.5), 0.5);
        for i in -50..=50 {
            assert!(soft_limit(i as f32 / 10.0).abs() <= 1.0);
        }
    }

    #[test]
    fn broken_packets_do_no_harm() {
        let mut mixer = Mixer::default();
        for seq in 0..20 {
            let packet = VoicePacket {
                sender: 1,
                seq,
                opus: vec![0xff; 40],
            };
            mixer.push(packet, 1.0);
        }
        assert!((0..FRAME * 20).all(|_| mixer.next_sample().is_finite()));
    }

    #[test]
    fn sounds_play_once_and_survive_a_channel_change() {
        let mut mixer = Mixer::default();
        mixer.play(vec![0.1, 0.2]);
        mixer.play(vec![0.3, 0.3]);
        mixer.clear();
        let out: Vec<f32> = (0..3).map(|_| mixer.next_sample()).collect();
        assert_eq!(out, [0.1, 0.2, 0.0]);
    }

    #[test]
    fn volume_per_speaker() {
        let peak = |volume: f32| {
            let mut capture = crate::capture::Capture::new().unwrap();
            let mut mixer = Mixer::default();
            let tone: Vec<f32> = (0..FRAME * 20)
                .map(|i| 0.2 * (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin())
                .collect();
            let gate = crate::capture::Gate::PushToTalk { pressed: true };
            capture.push(&tone, gate, false, |seq, opus| {
                let opus = opus.to_vec();
                let sender = 1;
                mixer.push(VoicePacket { sender, seq, opus }, volume);
            });
            (0..FRAME * 10).fold(0.0f32, |max, _| max.max(mixer.next_sample().abs()))
        };
        let (normal, half) = (peak(1.0), peak(0.5));
        assert_eq!(peak(0.0), 0.0);
        assert!(normal > 0.1, "{normal}");
        assert!((half / normal - 0.5).abs() < 0.01, "{half} {normal}");
    }
}
