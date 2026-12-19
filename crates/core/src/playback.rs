//! Voice packets of all speakers in, one mixed 48 kHz mono signal out.

use std::collections::{hash_map::Entry, HashMap, VecDeque};

use opus::{Channels, Decoder};
use voxden_proto::{UserId, VoicePacket, FRAME, SAMPLE_RATE};

use crate::jitter::{JitterBuffer, Playout};

struct Speaker {
    jitter: JitterBuffer,
    decoder: Decoder,
}

#[derive(Default)]
pub struct Mixer {
    speakers: HashMap<UserId, Speaker>,
    ready: VecDeque<f32>,
}

impl Mixer {
    pub fn push(&mut self, packet: VoicePacket) {
        let speaker = match self.speakers.entry(packet.sender) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let Ok(decoder) = Decoder::new(SAMPLE_RATE, Channels::Mono) else {
                    return;
                };
                entry.insert(Speaker {
                    jitter: JitterBuffer::default(),
                    decoder,
                })
            }
        };
        speaker.jitter.push(packet);
    }

    pub fn remove(&mut self, id: UserId) {
        self.speakers.remove(&id);
    }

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
        self.ready.pop_front().unwrap_or(0.0)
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
                    *m += s;
                }
            }
        }
        self.ready.extend(mix.map(soft_limit));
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
            mixer.push(VoicePacket {
                sender: 1,
                seq,
                opus: vec![0xff; 40],
            });
        }
        assert!((0..FRAME * 20).all(|_| mixer.next_sample().is_finite()));
    }
}
