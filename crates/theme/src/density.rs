#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Density {
    Compact,
    #[default]
    Comfortable,
}

impl Density {
    pub const fn pick(self, comfortable: f32, compact: f32) -> f32 {
        match self {
            Self::Comfortable => comfortable,
            Self::Compact => compact,
        }
    }

    pub const fn spacing(self) -> f32 {
        self.pick(1., 0.75)
    }
}

#[cfg(test)]
mod tests {
    use super::Density;

    #[test]
    fn pick_follows_density() {
        assert_eq!(Density::Comfortable.pick(26., 22.), 26.);
        assert_eq!(Density::Compact.pick(26., 22.), 22.);
        assert_eq!(Density::default(), Density::Comfortable);
    }

    #[test]
    fn compact_spacing_is_tighter() {
        assert_eq!(Density::Comfortable.spacing(), 1.);
        assert!(Density::Compact.spacing() < 1.);
    }
}
