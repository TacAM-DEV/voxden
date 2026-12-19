//! Per-speaker jitter buffer: puts packets in order and hides uneven arrival.

use std::collections::BTreeMap;

use voxden_proto::VoicePacket;

const MIN_TARGET: usize = 2;
const MAX_TARGET: usize = 10;
/// Frames above the target before one is skipped to get the delay back down.
const SLACK: usize = 3;
/// Frames to conceal when nothing arrives before the speaker counts as silent.
const MAX_CONCEAL: usize = 5;
/// Clean frames (10 s) before the delay is reduced again.
const CALM_FRAMES: usize = 500;
/// A jump this large means a new numbering, not a late packet.
const MAX_JUMP: u32 = 100;

#[derive(Debug, PartialEq, Eq)]
pub enum Playout {
    Silence,
    Frame(Vec<u8>),
    /// A lost frame; the following packet, if known, carries a low-quality copy (FEC).
    Lost(Option<Vec<u8>>),
}

pub struct JitterBuffer {
    packets: BTreeMap<u32, Vec<u8>>,
    /// Next sequence number to play; while not playing, the lowest one accepted.
    next: Option<u32>,
    playing: bool,
    target: usize,
    waited: usize,
    concealed: usize,
    calm: usize,
}

impl Default for JitterBuffer {
    fn default() -> Self {
        Self {
            packets: BTreeMap::new(),
            next: None,
            playing: false,
            target: 3,
            waited: 0,
            concealed: 0,
            calm: 0,
        }
    }
}

impl JitterBuffer {
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn push(&mut self, packet: VoicePacket) {
        if let Some(next) = self.next {
            if packet.seq.abs_diff(next) > MAX_JUMP {
                self.packets.clear();
                self.stop(None);
            } else if packet.seq < next {
                return;
            }
        }
        self.packets.insert(packet.seq, packet.opus);
        // Nobody takes packets out while there is no output device.
        if self.packets.len() > MAX_JUMP as usize {
            self.packets.pop_first();
        }
    }

    /// Call once per 20 ms.
    pub fn pop(&mut self) -> Playout {
        if !self.playing {
            let Some((&first, _)) = self.packets.first_key_value() else {
                return Playout::Silence;
            };
            let complete = self.packets.values().any(Vec::is_empty);
            if self.packets.len() < self.target && !complete && self.waited < self.target {
                self.waited += 1;
                return Playout::Silence;
            }
            self.playing = true;
            self.concealed = 0;
            self.next = Some(first);
        }

        // Too far behind, e.g. after a network hiccup or because the clocks differ: catch up.
        if self.packets.len() > self.target + SLACK {
            if let Some((seq, opus)) = self.packets.pop_first() {
                if opus.is_empty() {
                    return self.end(seq);
                }
                self.next = Some(seq.wrapping_add(1));
            }
        }

        let next = self.next.unwrap_or_default();
        match self.packets.remove(&next) {
            Some(opus) if opus.is_empty() => self.end(next),
            Some(opus) => {
                self.next = Some(next.wrapping_add(1));
                self.concealed = 0;
                self.calm += 1;
                if self.calm >= CALM_FRAMES {
                    self.calm = 0;
                    self.target = (self.target - 1).max(MIN_TARGET);
                }
                Playout::Frame(opus)
            }
            None if self.packets.is_empty() => {
                // Nothing there yet. Keep `next`, so late packets still get played.
                self.calm = 0;
                if self.concealed == 0 {
                    self.target = (self.target + 1).min(MAX_TARGET);
                }
                self.concealed += 1;
                if self.concealed > MAX_CONCEAL {
                    self.stop(self.next);
                    return Playout::Silence;
                }
                Playout::Lost(None)
            }
            None => {
                let after = next.wrapping_add(1);
                self.next = Some(after);
                let fec = self.packets.get(&after).filter(|p| !p.is_empty()).cloned();
                Playout::Lost(fec)
            }
        }
    }

    fn end(&mut self, seq: u32) -> Playout {
        self.stop(Some(seq.wrapping_add(1)));
        Playout::Silence
    }

    fn stop(&mut self, next: Option<u32>) {
        self.playing = false;
        self.waited = 0;
        self.concealed = 0;
        self.next = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(seq: u32) -> VoicePacket {
        VoicePacket {
            sender: 1,
            seq,
            opus: vec![seq as u8 + 1],
        }
    }
    fn end(seq: u32) -> VoicePacket {
        VoicePacket {
            sender: 1,
            seq,
            opus: vec![],
        }
    }
    fn frames(j: &mut JitterBuffer, n: usize) -> Vec<u8> {
        (0..n)
            .filter_map(|_| match j.pop() {
                Playout::Frame(f) => Some(f[0]),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn reorders_and_ignores_duplicates() {
        let mut j = JitterBuffer::default();
        for s in [1, 0, 2, 2, 3] {
            j.push(packet(s));
        }
        j.push(end(4));
        assert_eq!(frames(&mut j, 10), [1, 2, 3, 4]);
        assert!(!j.is_playing());
    }

    #[test]
    fn waits_before_starting() {
        let mut j = JitterBuffer::default();
        j.push(packet(0));
        assert_eq!(j.pop(), Playout::Silence);
        j.push(packet(1));
        j.push(packet(2));
        assert_eq!(j.pop(), Playout::Frame(vec![1]));
    }

    #[test]
    fn single_loss_uses_the_next_packet() {
        let mut j = JitterBuffer::default();
        for s in [0, 2, 3] {
            j.push(packet(s));
        }
        assert_eq!(j.pop(), Playout::Frame(vec![1]));
        assert_eq!(j.pop(), Playout::Lost(Some(vec![3])));
        assert_eq!(j.pop(), Playout::Frame(vec![3]));
    }

    #[test]
    fn late_packets_still_play_and_silence_follows_a_lost_end() {
        let mut j = JitterBuffer::default();
        for s in 0..3 {
            j.push(packet(s));
        }
        assert_eq!(frames(&mut j, 3), [1, 2, 3]);
        assert_eq!(j.pop(), Playout::Lost(None));
        j.push(packet(3));
        assert_eq!(j.pop(), Playout::Frame(vec![4]));
        for _ in 0..MAX_CONCEAL {
            assert_eq!(j.pop(), Playout::Lost(None));
        }
        assert_eq!(j.pop(), Playout::Silence);
        assert!(!j.is_playing());
    }

    #[test]
    fn catches_up_after_a_burst() {
        let mut j = JitterBuffer::default();
        for s in 0..30 {
            j.push(packet(s));
        }
        for s in 30..60 {
            j.pop();
            j.push(packet(s));
        }
        assert!(
            j.packets.len() <= j.target + SLACK + 1,
            "{} left",
            j.packets.len()
        );
    }

    #[test]
    fn next_talk_spurt_and_new_numbering() {
        let mut j = JitterBuffer::default();
        j.push(packet(0));
        j.push(end(1));
        assert_eq!(frames(&mut j, 5), [1]);
        j.push(packet(0)); // late duplicate of the old spurt
        assert_eq!(frames(&mut j, 5), [0u8; 0]);
        j.push(packet(2));
        j.push(end(3));
        assert_eq!(frames(&mut j, 5), [3]);
        j.push(VoicePacket {
            sender: 1,
            seq: 5000,
            opus: vec![9],
        });
        j.push(end(5001));
        assert_eq!(frames(&mut j, 5), [9]);
    }
}
