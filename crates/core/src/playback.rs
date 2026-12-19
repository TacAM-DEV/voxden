//! Voice packets of all speakers in, one mixed 48 kHz mono signal out.

use std::collections::{hash_map::Entry, HashMap, VecDeque};

use opus::{Channels, Decoder};
use voxden_proto::{UserId, VoicePacket, FRAME, SAMPLE_RATE};

use crate::jitter::{JitterBuffer, Playout};

struct Speaker {
    jitter: JitterBuffer,
    decoder: Decoder,
    volume: f32,
    talking: bool,
    newest: u32,
}

#[derive(Default)]
pub struct Mixer {
    speakers: HashMap<UserId, Speaker>,
    ready: VecDeque<f32>,
    /// A sound of the program itself, played on top of the voices.
    sound: VecDeque<f32>,
    /// Plays only sounds, no voices.
    pub voices_muted: bool,
}

impl Mixer {
    /// `volume` is the gain for this speaker, 1.0 leaves the voice as it is.
    /// Returns whether the speaker starts (`true`) or stops talking with this packet.
    pub fn push(&mut self, packet: VoicePacket, volume: f32) -> Option<bool> {
        let speaker = match self.speakers.entry(packet.sender) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let Ok(decoder) = Decoder::new(SAMPLE_RATE, Channels::Mono) else {
                    return None;
                };
                entry.insert(Speaker {
                    jitter: JitterBuffer::default(),
                    decoder,
                    volume,
                    talking: false,
                    newest: packet.seq.wrapping_sub(1),
                })
            }
        };
        speaker.volume = volume;
        // A packet that was overtaken by the end is not a new start.
        let newer = packet.seq.wrapping_sub(speaker.newest) as i32 > 0;
        let talking = !packet.is_end();
        let change = newer && talking != speaker.talking;
        if newer {
            speaker.newest = packet.seq;
            speaker.talking = talking;
        }
        speaker.jitter.push(packet);
        change.then_some(talking)
    }

    /// Plays 48 kHz mono samples; while another sound is still playing it is
    /// ignored, or replaces that one if it is `urgent`.
    pub fn play(&mut self, samples: Vec<f32>, urgent: bool) {
        const FADE: usize = 240;
        if !urgent && !self.sound.is_empty() {
            return;
        }
        let old = std::mem::replace(&mut self.sound, samples.into());
        // Fade the old one out instead of cutting it off with a click.
        for (i, (new, old)) in self.sound.iter_mut().zip(old).take(FADE).enumerate() {
            *new += old * (1.0 - i as f32 / FADE as f32);
        }
    }

    pub fn has_sound(&self) -> bool {
        !self.sound.is_empty()
    }

    pub fn stop_sound(&mut self) {
        self.sound.clear();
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
        let voices = self.ready.pop_front().unwrap_or(0.0);
        soft_limit(sound + if self.voices_muted { 0.0 } else { voices })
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
        mixer.play(vec![0.1, 0.2], false);
        mixer.play(vec![0.3, 0.3], false);
        mixer.clear();
        let out: Vec<f32> = (0..3).map(|_| mixer.next_sample()).collect();
        assert_eq!(out, [0.1, 0.2, 0.0]);
        mixer.play(vec![0.1; 1000], false);
        mixer.play(vec![0.3; 1000], true);
        assert_eq!(mixer.next_sample(), 0.4);
        assert_eq!((0..999).map(|_| mixer.next_sample()).last(), Some(0.3));
        assert!(!mixer.has_sound());
    }

    #[test]
    fn notices_who_starts_and_stops() {
        let mut mixer = Mixer::default();
        let mut push = |seq, end: bool| {
            let opus = if end { Vec::new() } else { vec![1; 10] };
            mixer.push(
                VoicePacket {
                    sender: 1,
                    seq,
                    opus,
                },
                1.0,
            )
        };
        assert_eq!(push(5, false), Some(true));
        assert_eq!(push(6, false), None);
        assert_eq!(push(8, true), Some(false));
        assert_eq!(push(7, false), None, "late");
        assert_eq!(push(9, false), Some(true));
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
