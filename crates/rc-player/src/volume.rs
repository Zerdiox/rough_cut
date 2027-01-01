const SILENCE: f32 = 0.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Volume(f32);

impl Volume {
    pub const FULL: Self = Self(1.0);
    pub const SILENT: Self = Self(0.0);

    pub fn new(level: f32) -> Option<Self> {
        (0.0..=1.0).contains(&level).then_some(Self(level))
    }

    pub fn applied_to(self, sample: f32) -> f32 {
        let scaled = sample * self.0;
        if scaled.is_finite() { scaled } else { SILENCE }
    }
}

#[cfg(test)]
mod tests {
    use super::Volume;

    fn full() -> Volume {
        Volume(1.0)
    }

    #[test]
    fn a_volume_lies_between_silence_and_full() {
        assert_eq!(Volume::new(0.0), Some(Volume(0.0)));
        assert_eq!(Volume::new(0.0), Some(Volume::SILENT));
        assert_eq!(Volume::new(1.0), Some(Volume(1.0)));
        assert_eq!(Volume::new(1.1), None);
        assert_eq!(Volume::new(-0.1), None);
        assert_eq!(Volume::new(f32::NAN), None);
        assert_eq!(Volume::new(f32::INFINITY), None);
    }

    #[test]
    fn the_volume_scales_a_sample() {
        assert_eq!(Volume(0.5).applied_to(0.5).to_bits(), 0.25_f32.to_bits());
        assert_eq!(full().applied_to(-0.75).to_bits(), (-0.75_f32).to_bits());
    }

    #[test]
    fn no_volume_is_silence_whatever_the_sample() {
        for sample in [0.9, -0.9, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(Volume(0.0).applied_to(sample).abs().to_bits(), 0);
        }
    }

    #[test]
    fn a_sample_that_is_no_number_becomes_silence() {
        assert_eq!(full().applied_to(f32::NAN).to_bits(), 0);
        assert_eq!(full().applied_to(f32::INFINITY).to_bits(), 0);
    }
}
