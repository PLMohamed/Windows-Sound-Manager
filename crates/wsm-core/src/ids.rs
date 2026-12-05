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
id_type!(ProfileId, "profile");

#[cfg(test)]
mod tests {
    use super::DeviceId;

    #[test]
    fn formats_with_prefix() {
        assert_eq!(DeviceId::new(7).to_string(), "device:7");
    }
}
