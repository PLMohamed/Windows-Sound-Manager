//! Opaque identifiers used across the domain.

use std::fmt;

macro_rules! id_type {
    ($name:ident, $prefix:literal) => {
        #[derive(
            Debug,
            Clone,
            Copy,
            PartialEq,
            Eq,
            PartialOrd,
            Ord,
            Hash,
            serde::Serialize,
            serde::Deserialize,
        )]
        pub struct $name(u64);

        impl $name {
            #[must_use]
            pub const fn new(value: u64) -> Self {
                Self(value)
            }

            #[must_use]
            pub const fn get(self) -> u64 {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(formatter, "{}:{}", $prefix, self.0)
            }
        }

        impl From<u64> for $name {
            fn from(value: u64) -> Self {
                Self::new(value)
            }
        }
    };
}

id_type!(DeviceId, "device");
id_type!(ApplicationId, "app");
id_type!(SessionId, "session");
id_type!(RouteId, "route");
id_type!(SourceId, "source");
id_type!(ProfileId, "profile");

/// FNV-1a 64-bit hash used to derive stable identifiers from opaque strings.
///
/// Windows endpoint and session identifiers are opaque COM strings that must
/// never reach the domain. Hashing keeps the domain IDs stable across
/// refreshes and process restarts; the 64-bit collision probability is
/// negligible for a machine's endpoint and session counts.
#[must_use]
pub fn fnv1a64(input: &str) -> u64 {
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

    let mut hash = FNV_OFFSET_BASIS;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::{DeviceId, fnv1a64};

    #[test]
    fn formats_with_prefix() {
        assert_eq!(DeviceId::new(7).to_string(), "device:7");
    }

    #[test]
    fn hash_is_deterministic_and_distinct() {
        assert_eq!(fnv1a64("session-a"), fnv1a64("session-a"));
        assert_ne!(fnv1a64("session-a"), fnv1a64("session-b"));
    }
}
