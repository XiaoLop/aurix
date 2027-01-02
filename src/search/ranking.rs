use std::cmp::Reverse;

/// Smaller tiers always come first. Popularity only breaks ties within a tier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    PinnedExact,
    Strong,
    Regular,
    Weak,
    Fallback,
}

impl Tier {
    /// Exact names are verified by the host. Automatic plugin matches are capped.
    pub fn for_plugin(self, builtin: bool) -> Self {
        if builtin || self == Self::PinnedExact {
            self
        } else {
            self.max(Self::Regular)
        }
    }

    pub fn with_pin(self, pinned: bool) -> Self {
        if pinned { Self::PinnedExact } else { self }
    }

    pub fn sort_key(self, preference: u32) -> (Self, Reverse<u32>) {
        (self, Reverse(preference))
    }
}

#[cfg(test)]
mod tests {
    use super::Tier::*;

    #[test]
    fn preference_never_overtakes_a_higher_tier() {
        let tiers = [PinnedExact, Strong, Regular, Weak, Fallback];
        for pair in tiers.windows(2) {
            assert!(pair[0].sort_key(0) < pair[1].sort_key(u32::MAX));
        }
        assert!(Weak.sort_key(1) < Weak.sort_key(0));
    }

    #[test]
    fn plugin_cap_preserves_explicit_choices_and_never_promotes_weak_matches() {
        assert_eq!(Strong.for_plugin(false), Regular);
        assert_eq!(Strong.for_plugin(true), Strong);
        assert_eq!(PinnedExact.for_plugin(false), PinnedExact);
        assert_eq!(Weak.for_plugin(false), Weak);
        assert_eq!(Fallback.for_plugin(false).with_pin(false), Fallback);
        assert_eq!(Fallback.for_plugin(false).with_pin(true), PinnedExact);
    }
}
