use std::cmp::Reverse;

/// Smaller tiers and buckets always come first. Preference only breaks ties
/// within the same tier and bucket.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Pinned,
    Exact,
    Strong,
    Regular,
    Weak,
    Fallback,
}

impl Tier {
    /// Pins and exact names are verified by the host. Automatic plugin matches are capped.
    pub fn for_plugin(self, builtin: bool) -> Self {
        if builtin || matches!(self, Self::Pinned | Self::Exact) {
            self
        } else {
            self.max(Self::Regular)
        }
    }

    pub fn with_pin(self, pinned: bool) -> Self {
        if pinned { Self::Pinned } else { self }
    }

    pub fn sort_key(self, bucket: u8, preference: u32) -> (Self, u8, Reverse<u32>) {
        (self, bucket, Reverse(preference))
    }
}

#[cfg(test)]
mod tests {
    use super::Tier::*;

    #[test]
    fn preference_never_overtakes_a_higher_tier_or_bucket() {
        let tiers = [Pinned, Exact, Strong, Regular, Weak, Fallback];
        for pair in tiers.windows(2) {
            assert!(pair[0].sort_key(u8::MAX, 0) < pair[1].sort_key(0, u32::MAX));
        }
        assert!(Regular.sort_key(0, 0) < Regular.sort_key(1, u32::MAX));
        assert!(Weak.sort_key(0, 1) < Weak.sort_key(0, 0));
    }

    #[test]
    fn plugin_cap_preserves_explicit_choices_and_never_promotes_weak_matches() {
        assert_eq!(Strong.for_plugin(false), Regular);
        assert_eq!(Strong.for_plugin(true), Strong);
        assert_eq!(Pinned.for_plugin(false), Pinned);
        assert_eq!(Exact.for_plugin(false), Exact);
        assert_eq!(Weak.for_plugin(false), Weak);
        assert_eq!(Fallback.for_plugin(false).with_pin(false), Fallback);
        assert_eq!(Fallback.for_plugin(false).with_pin(true), Pinned);
    }
}
