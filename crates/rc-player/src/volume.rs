const FULL_VOLUME_OF_LIBMPV: f32 = 100.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Volume(f32);

impl Volume {
    pub const FULL: Self = Self(1.0);
    pub const SILENT: Self = Self(0.0);

    pub fn new(level: f32) -> Option<Self> {
        (0.0..=1.0).contains(&level).then_some(Self(level))
    }

    pub fn for_libmpv(self) -> f32 {
        self.0 * FULL_VOLUME_OF_LIBMPV
    }
}

#[cfg(test)]
mod tests {
    use super::Volume;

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
    fn a_volume_gives_the_number_libmpv_takes_from_nothing_to_a_hundred() {
        assert_eq!(Volume::SILENT.for_libmpv().to_bits(), 0.0_f32.to_bits());
        assert_eq!(Volume::FULL.for_libmpv().to_bits(), 100.0_f32.to_bits());
        assert_eq!(Volume(0.5).for_libmpv().to_bits(), 50.0_f32.to_bits());
    }
}
