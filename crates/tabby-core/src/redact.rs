use std::sync::{Arc, RwLock};

/// Log redaction support (FR-SEC04 / T-C06).
///
/// Provides a mechanism to mask sensitive values (passwords, private keys,
/// tokens) before they reach log output. Secrets are registered by their
/// plaintext value; any occurrence in logged messages is replaced with a
/// redaction marker.

/// The default redaction marker.
pub const REDACTED: &str = "[REDACTED]";

/// A registry of sensitive values to redact from log output.
#[derive(Clone, Default)]
pub struct Redactor {
    patterns: Arc<RwLock<Vec<String>>>,
}

impl Redactor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a sensitive value to be redacted from logs.
    ///
    /// Values shorter than 4 characters are ignored (too short to redact
    /// safely without over-masking).
    pub fn register(&self, secret: &str) {
        if secret.len() < 4 {
            return;
        }
        let mut patterns = self.patterns.write().unwrap();
        if !patterns.iter().any(|p| p == secret) {
            patterns.push(secret.to_string());
        }
    }

    /// Register multiple sensitive values.
    pub fn register_all(&self, secrets: &[String]) {
        for secret in secrets {
            self.register(secret);
        }
    }

    /// Remove a registered secret.
    pub fn unregister(&self, secret: &str) {
        let mut patterns = self.patterns.write().unwrap();
        patterns.retain(|p| p != secret);
    }

    /// Clear all registered secrets.
    pub fn clear(&self) {
        let mut patterns = self.patterns.write().unwrap();
        patterns.clear();
    }

    /// Redact all registered secrets from a message.
    pub fn redact(&self, message: &str) -> String {
        let patterns = self.patterns.read().unwrap();
        let mut result = message.to_string();
        for pattern in patterns.iter() {
            result = result.replace(pattern, REDACTED);
        }
        result
    }

    /// Whether any secrets are registered.
    pub fn has_secrets(&self) -> bool {
        !self.patterns.read().unwrap().is_empty()
    }

    /// Number of registered secrets.
    pub fn count(&self) -> usize {
        self.patterns.read().unwrap().len()
    }
}

/// A tracing layer that redacts sensitive values from log output (FR-SEC04).
///
/// Note: full tracing-subscriber Layer integration requires the
/// `tracing-subscriber` crate. This struct provides the redaction helper;
/// wire it into your subscriber's format layer as needed.
pub struct RedactLayer {
    redactor: Redactor,
}

impl RedactLayer {
    pub fn new(redactor: Redactor) -> Self {
        Self { redactor }
    }

    /// Redact a string using the registered secrets.
    pub fn redact_str(&self, s: &str) -> String {
        self.redactor.redact(s)
    }

    /// Get the underlying redactor.
    pub fn redactor(&self) -> &Redactor {
        &self.redactor
    }
}

/// Convenience: redact a message using a global redactor.
///
/// The global redactor must be initialized with [`init_global_redactor`].
pub fn redact_message(message: &str) -> String {
    if let Some(redactor) = global_redactor() {
        redactor.redact(message)
    } else {
        message.to_string()
    }
}

static GLOBAL_REDACTOR: RwLock<Option<Redactor>> = RwLock::new(None);

/// Initialize the global redactor (call once at startup).
pub fn init_global_redactor(redactor: Redactor) {
    let mut global = GLOBAL_REDACTOR.write().unwrap();
    *global = Some(redactor);
}

/// Get a clone of the global redactor, if initialized.
pub fn global_redactor() -> Option<Redactor> {
    GLOBAL_REDACTOR.read().unwrap().clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_redactor_register_and_redact() {
        let redactor = Redactor::new();
        redactor.register("super-secret-password");
        assert!(redactor.has_secrets());

        let msg = "Connecting with password super-secret-password to host";
        let redacted = redactor.redact(msg);
        assert!(!redacted.contains("super-secret-password"));
        assert!(redacted.contains(REDACTED));
    }

    #[test]
    fn test_redactor_short_secret_ignored() {
        let redactor = Redactor::new();
        redactor.register("ab"); // Too short.
        assert!(!redactor.has_secrets());
    }

    #[test]
    fn test_redactor_multiple_secrets() {
        let redactor = Redactor::new();
        redactor.register("password123");
        redactor.register("key-abc-def");

        let msg = "password123 and key-abc-def leaked";
        let redacted = redactor.redact(msg);
        assert!(!redacted.contains("password123"));
        assert!(!redacted.contains("key-abc-def"));
    }

    #[test]
    fn test_redactor_unregister() {
        let redactor = Redactor::new();
        redactor.register("secret-value");
        assert_eq!(redactor.count(), 1);

        redactor.unregister("secret-value");
        assert_eq!(redactor.count(), 0);
        assert!(!redactor.has_secrets());
    }

    #[test]
    fn test_redactor_clear() {
        let redactor = Redactor::new();
        redactor.register("a-secret");
        redactor.register("another-secret");
        assert_eq!(redactor.count(), 2);

        redactor.clear();
        assert_eq!(redactor.count(), 0);
    }

    #[test]
    fn test_redactor_register_all() {
        let redactor = Redactor::new();
        redactor.register_all(&[
            "password1".to_string(),
            "password2".to_string(),
            "ab".to_string(), // Ignored (too short).
        ]);
        assert_eq!(redactor.count(), 2);
    }

    #[test]
    fn test_redactor_no_match() {
        let redactor = Redactor::new();
        redactor.register("secret");
        let msg = "nothing to see here";
        assert_eq!(redactor.redact(msg), msg);
    }

    #[test]
    fn test_redactor_clone_shares_state() {
        let redactor = Redactor::new();
        let cloned = redactor.clone();
        redactor.register("shared-secret");
        // The clone shares the same underlying patterns.
        assert!(cloned.has_secrets());
        assert_eq!(cloned.count(), 1);
    }

    #[test]
    fn test_redact_message_without_global() {
        // Without a global redactor, messages pass through unchanged.
        let msg = "some message";
        // Note: this test may run after init_global_redactor in other tests,
        // so we just verify it doesn't panic.
        let _ = redact_message(msg);
    }

    #[test]
    fn test_redact_layer_construction() {
        let redactor = Redactor::new();
        redactor.register("password123");
        let layer = RedactLayer::new(redactor.clone());
        assert_eq!(layer.redact_str("password123"), REDACTED);
    }
}
