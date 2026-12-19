//! Small streaming resampler (cubic interpolation). Good enough for speech;
//! most devices run at 48 kHz anyway and then samples pass through unchanged.

pub struct Resampler {
    /// Input samples per output sample.
    step: f64,
    /// Position between `history[1]` and `history[2]`.
    pos: f64,
    history: [f32; 4],
}

impl Resampler {
    pub fn new(from_hz: u32, to_hz: u32) -> Self {
        Self {
            step: from_hz as f64 / to_hz as f64,
            pos: 0.0,
            history: [0.0; 4],
        }
    }

    /// Produces one output sample, fetching input as needed.
    pub fn next(&mut self, mut input: impl FnMut() -> f32) -> f32 {
        if self.step == 1.0 {
            return input();
        }
        while self.pos >= 1.0 {
            self.shift(input());
            self.pos -= 1.0;
        }
        self.interpolate()
    }

    /// Feeds one input sample and emits zero or more output samples.
    pub fn push(&mut self, sample: f32, mut output: impl FnMut(f32)) {
        if self.step == 1.0 {
            return output(sample);
        }
        self.shift(sample);
        while self.pos < 1.0 {
            output(self.interpolate());
        }
        self.pos -= 1.0;
    }

    fn shift(&mut self, sample: f32) {
        self.history.rotate_left(1);
        self.history[3] = sample;
    }

    fn interpolate(&mut self) -> f32 {
        let [a, b, c, d] = self.history;
        let t = self.pos as f32;
        self.pos += self.step;
        b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f32, rate: f32, i: usize) -> f32 {
        (i as f32 * hz * std::f32::consts::TAU / rate).sin()
    }

    #[test]
    fn both_directions_keep_pitch_and_length() {
        for (from, to) in [
            (44_100u32, 48_000u32),
            (48_000, 44_100),
            (96_000, 48_000),
            (16_000, 48_000),
        ] {
            let mut pushed = Vec::new();
            let mut r = Resampler::new(from, to);
            for i in 0..from as usize {
                r.push(sine(440.0, from as f32, i), |s| pushed.push(s));
            }
            assert!(
                pushed.len().abs_diff(to as usize) <= 2,
                "{from}->{to}: {}",
                pushed.len()
            );

            let mut r = Resampler::new(from, to);
            let mut i = 0;
            let pulled: Vec<f32> = (0..to)
                .map(|_| {
                    r.next(|| {
                        i += 1;
                        sine(440.0, from as f32, i - 1)
                    })
                })
                .collect();
            for out in [pushed, pulled] {
                let crossings = out.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
                assert!(crossings.abs_diff(440) <= 2, "{from}->{to}: {crossings} Hz");
                assert!(out.iter().all(|s| s.abs() < 1.05));
            }
        }
    }
}
