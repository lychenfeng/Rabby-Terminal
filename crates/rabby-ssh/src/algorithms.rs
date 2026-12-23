use russh::Preferred;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// Algorithm preference configuration (FR-SSH15).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AlgorithmPrefs {
    /// Key exchange algorithms in preference order.
    pub kex: Vec<String>,
    /// Cipher algorithms in preference order.
    pub cipher: Vec<String>,
    /// MAC algorithms in preference order.
    pub mac: Vec<String>,
    /// Host key algorithms in preference order.
    pub host_key: Vec<String>,
}

impl AlgorithmPrefs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a KEX algorithm.
    pub fn with_kex(mut self, algo: &str) -> Self {
        self.kex.push(algo.to_string());
        self
    }

    /// Add a cipher algorithm.
    pub fn with_cipher(mut self, algo: &str) -> Self {
        self.cipher.push(algo.to_string());
        self
    }

    /// Add a MAC algorithm.
    pub fn with_mac(mut self, algo: &str) -> Self {
        self.mac.push(algo.to_string());
        self
    }

    /// Add a host key algorithm.
    pub fn with_host_key(mut self, algo: &str) -> Self {
        self.host_key.push(algo.to_string());
        self
    }

    /// Convert to russh's Preferred algorithm configuration.
    ///
    /// Note: Algorithm strings are leaked to 'static to satisfy russh's
    /// `Cow<'static, [Name]>` requirement. In a production setting, these
    /// should come from a static table.
    pub fn to_preferred(&self) -> Preferred {
        let mut preferred = Preferred::default();

        if !self.kex.is_empty() {
            let names: Vec<russh::kex::Name> = self
                .kex
                .iter()
                .filter_map(|s| russh::kex::Name::try_from(s.as_str()).ok())
                .collect();
            if !names.is_empty() {
                preferred.kex = Cow::Owned(names);
            }
        }
        if !self.cipher.is_empty() {
            let names: Vec<russh::cipher::Name> = self
                .cipher
                .iter()
                .filter_map(|s| russh::cipher::Name::try_from(s.as_str()).ok())
                .collect();
            if !names.is_empty() {
                preferred.cipher = Cow::Owned(names);
            }
        }
        if !self.mac.is_empty() {
            let names: Vec<russh::mac::Name> = self
                .mac
                .iter()
                .filter_map(|s| russh::mac::Name::try_from(s.as_str()).ok())
                .collect();
            if !names.is_empty() {
                preferred.mac = Cow::Owned(names);
            }
        }
        if !self.host_key.is_empty() {
            let algorithms: Vec<russh::keys::ssh_key::Algorithm> = self
                .host_key
                .iter()
                .filter_map(|s| parse_host_key_algorithm(s))
                .collect();
            if !algorithms.is_empty() {
                preferred.key = Cow::Owned(algorithms);
            }
        }

        preferred
    }
}

fn parse_host_key_algorithm(name: &str) -> Option<russh::keys::ssh_key::Algorithm> {
    use russh::keys::ssh_key::{Algorithm, EcdsaCurve, HashAlg};
    match name.trim().to_ascii_lowercase().as_str() {
        "ssh-ed25519" | "ed25519" => Some(Algorithm::Ed25519),
        "ssh-rsa" => Some(Algorithm::Rsa { hash: None }),
        "rsa-sha2-512" => Some(Algorithm::Rsa {
            hash: Some(HashAlg::Sha512),
        }),
        "rsa-sha2-256" => Some(Algorithm::Rsa {
            hash: Some(HashAlg::Sha256),
        }),
        "ecdsa-sha2-nistp256" => Some(Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP256,
        }),
        "ecdsa-sha2-nistp384" => Some(Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP384,
        }),
        "ecdsa-sha2-nistp521" => Some(Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP521,
        }),
        "ssh-dss" => Some(Algorithm::Dsa),
        "sk-ssh-ed25519@openssh.com" => Some(Algorithm::SkEd25519),
        "sk-ecdsa-sha2-nistp256@openssh.com" => Some(Algorithm::SkEcdsaSha2NistP256),
        _ => None,
    }
}

/// Common KEX algorithms.
pub mod kex {
    pub const CURVE25519_SHA256: &str = "curve25519-sha256";
    pub const CURVE25519_LIBSSH_ORG: &str = "curve25519-sha256@libssh.org";
    pub const DH_GROUP14_SHA256: &str = "diffie-hellman-group14-sha256";
    pub const DH_GROUP16_SHA512: &str = "diffie-hellman-group16-sha512";
    pub const DH_GROUP18_SHA512: &str = "diffie-hellman-group18-sha512";
    pub const ECDH_SHA2_NISTP256: &str = "ecdh-sha2-nistp256";
    pub const ECDH_SHA2_NISTP384: &str = "ecdh-sha2-nistp384";
    pub const ECDH_SHA2_NISTP521: &str = "ecdh-sha2-nistp521";
}

/// Common cipher algorithms.
pub mod cipher {
    pub const CHACHA20_POLY1305: &str = "chacha20-poly1305@openssh.com";
    pub const AES256_GCM: &str = "aes256-gcm@openssh.com";
    pub const AES128_GCM: &str = "aes128-gcm@openssh.com";
    pub const AES256_CT: &str = "aes256-ctr";
    pub const AES192_CT: &str = "aes192-ctr";
    pub const AES128_CT: &str = "aes128-ctr";
}

/// Common MAC algorithms.
pub mod mac {
    pub const UMACK_64_ETM_POLY1305: &str = "umack-64@openssh.com";
    pub const HMAC_SHA256_ETM: &str = "hmac-sha2-256-etm@openssh.com";
    pub const HMAC_SHA256: &str = "hmac-sha2-256";
    pub const HMAC_SHA1_ETM: &str = "hmac-sha1-etm@openssh.com";
    pub const HMAC_SHA1: &str = "hmac-sha1";
}

/// Common host key algorithms.
pub mod host_key {
    pub const SSH_ED25519: &str = "ssh-ed25519";
    pub const ED25519: &str = "ed25519";
    pub const RSA_SHA2_512: &str = "rsa-sha2-512";
    pub const RSA_SHA2_256: &str = "rsa-sha2-256";
    pub const ECDSA_SHA2_NISTP256: &str = "ecdsa-sha2-nistp256";
    pub const SK_ED25519: &str = "sk-ssh-ed25519@openssh.com";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_algorithm_prefs_default() {
        let prefs = AlgorithmPrefs::default();
        assert!(prefs.kex.is_empty());
        assert!(prefs.cipher.is_empty());
        assert!(prefs.mac.is_empty());
        assert!(prefs.host_key.is_empty());
    }

    #[test]
    fn test_algorithm_prefs_builder() {
        let prefs = AlgorithmPrefs::new()
            .with_kex(kex::CURVE25519_SHA256)
            .with_cipher(cipher::CHACHA20_POLY1305)
            .with_mac(mac::HMAC_SHA256_ETM)
            .with_host_key(host_key::SSH_ED25519);

        assert_eq!(prefs.kex, vec![kex::CURVE25519_SHA256]);
        assert_eq!(prefs.cipher, vec![cipher::CHACHA20_POLY1305]);
        assert_eq!(prefs.mac, vec![mac::HMAC_SHA256_ETM]);
        assert_eq!(prefs.host_key, vec![host_key::SSH_ED25519]);
    }

    #[test]
    fn test_algorithm_prefs_to_preferred() {
        let prefs = AlgorithmPrefs::new()
            .with_kex(kex::CURVE25519_SHA256)
            .with_cipher(cipher::AES256_GCM)
            .with_host_key(host_key::SSH_ED25519)
            .with_host_key(host_key::RSA_SHA2_512);

        let preferred = prefs.to_preferred();
        assert_eq!(preferred.kex.len(), 1);
        assert_eq!(preferred.kex[0].as_ref(), kex::CURVE25519_SHA256);
        assert_eq!(preferred.cipher.len(), 1);
        assert_eq!(preferred.cipher[0].as_ref(), cipher::AES256_GCM);
        assert_eq!(preferred.key.len(), 2);
        assert_eq!(preferred.key[0], russh::keys::ssh_key::Algorithm::Ed25519);
        assert_eq!(
            preferred.key[1],
            russh::keys::ssh_key::Algorithm::Rsa {
                hash: Some(russh::keys::ssh_key::HashAlg::Sha512)
            }
        );
    }

    #[test]
    fn test_algorithm_prefs_serde() {
        let prefs = AlgorithmPrefs::new().with_kex(kex::CURVE25519_SHA256);
        let json = serde_json::to_string(&prefs).unwrap();
        let deserialized: AlgorithmPrefs = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.kex, vec![kex::CURVE25519_SHA256]);
    }

    #[test]
    fn test_multiple_algorithms() {
        let prefs = AlgorithmPrefs::new()
            .with_kex(kex::CURVE25519_SHA256)
            .with_kex(kex::DH_GROUP14_SHA256)
            .with_cipher(cipher::CHACHA20_POLY1305)
            .with_cipher(cipher::AES256_GCM);

        assert_eq!(prefs.kex.len(), 2);
        assert_eq!(prefs.cipher.len(), 2);
    }
}
