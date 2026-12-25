//! An optional user-transferable secret, independent of the device identity.
//! Only explicit copying and private local storage should use the text form.
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{fmt, str::FromStr};
use zeroize::{Zeroize, Zeroizing};

const PREFIX: &str = "kw1_";
const INVALID: &str = "Paste the complete Discovery Key copied from Keywave.";

#[derive(Clone, PartialEq, Eq)]
pub struct DiscoveryKey([u8; 32]);

impl DiscoveryKey {
    // All zeroes are reserved and rejected in encoded private keys.
    // Open peers use this public value for the same protocol and key derivation.
    pub const fn open() -> Self {
        Self([0; 32])
    }

    pub fn is_open(&self) -> bool {
        self.0 == [0; 32]
    }

    pub fn generate() -> Result<Self, String> {
        let mut key = Self([0; 32]);
        getrandom::fill(&mut key.0)
            .map_err(|_| "Unable to generate a Discovery Key.".to_string())?;
        if key.is_open() {
            return Err("Unable to generate a Discovery Key.".to_string());
        }
        Ok(key)
    }

    pub(crate) fn bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn encode(&self) -> String {
        if self.is_open() {
            return String::new();
        }
        let mut text = String::with_capacity(PREFIX.len() + 43);
        text.push_str(PREFIX);
        URL_SAFE_NO_PAD.encode_string(self.0, &mut text);
        text
    }
}

impl Drop for DiscoveryKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for DiscoveryKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DiscoveryKey([redacted])")
    }
}

impl FromStr for DiscoveryKey {
    type Err = &'static str;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        if input.is_empty() {
            return Ok(Self::open());
        }
        let encoded = input.trim().strip_prefix(PREFIX).ok_or(INVALID)?;
        let mut key = Self([0; 32]);
        if encoded.len() != 43
            || URL_SAFE_NO_PAD.decode_slice(encoded, &mut key.0) != Ok(32)
            || key.0 == [0; 32]
        {
            return Err(INVALID);
        }
        Ok(key)
    }
}

impl Serialize for DiscoveryKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&Zeroizing::new(self.encode()))
    }
}

impl<'de> Deserialize<'de> for DiscoveryKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Zeroizing::new(String::deserialize(deserializer)?);
        value.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_keys_are_independent_and_copyable() {
        let key = DiscoveryKey::generate().unwrap();
        assert_ne!(key, DiscoveryKey::generate().unwrap());
        let text = key.encode();
        assert_eq!(text.len(), 47);
        assert_eq!(format!(" {text}\n").parse(), Ok(key.clone()));
        let json = serde_json::to_string(&key).unwrap();
        assert_eq!(serde_json::from_str::<DiscoveryKey>(&json).unwrap(), key);
        assert!(!format!("{key:?}").contains(&text));
    }

    #[test]
    fn rejects_malformed_imports_without_echoing_secrets() {
        let text = DiscoveryKey::generate().unwrap().encode();
        for invalid in [
            "   ",
            "passphrase",
            &text[4..],
            &text[..46],
            &format!("{text}="),
            &format!("kw1_{}", "*".repeat(43)),
            &format!("kw1_{}", "A".repeat(43)),
            &text.replacen("kw1_", "kw2_", 1),
        ] {
            assert_eq!(invalid.parse::<DiscoveryKey>(), Err(INVALID));
        }
    }
}
