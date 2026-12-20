//! Lightweight, data-driven localization for the UI.
//!
//! Locale files live in `locales/<code>.json` and are embedded at compile time.
//! Adding a language only requires a new JSON file plus an entry in [`LOCALE_SOURCES`].
//! Messages are addressed by dotted keys (for example `settings.general.title`);
//! missing keys fall back to English and then to the key itself.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

const FALLBACK_CODE: &str = "en";

/// Embedded locale files: `(code, native label, JSON contents)`.
const LOCALE_SOURCES: &[(&str, &str, &str)] = &[
    ("en", "English", include_str!("../locales/en.json")),
    ("zh", "中文", include_str!("../locales/zh.json")),
];

struct Locale {
    code: &'static str,
    label: &'static str,
    messages: HashMap<&'static str, &'static str>,
}

static LOCALES: OnceLock<Vec<Locale>> = OnceLock::new();
static CURRENT_LOCALE: AtomicUsize = AtomicUsize::new(0);

fn locales() -> &'static [Locale] {
    LOCALES.get_or_init(|| {
        LOCALE_SOURCES
            .iter()
            .map(|(code, label, json)| {
                let value: serde_json::Value = serde_json::from_str(json)
                    .unwrap_or_else(|error| panic!("Invalid locale file for {code}: {error}"));
                let mut messages = HashMap::new();
                flatten_into(&value, "", &mut messages);
                Locale {
                    code,
                    label,
                    messages,
                }
            })
            .collect()
    })
}

fn flatten_into(
    value: &serde_json::Value,
    prefix: &str,
    out: &mut HashMap<&'static str, &'static str>,
) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, child) in map {
                let full_key = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten_into(child, &full_key, out);
            }
        }
        serde_json::Value::String(text) => {
            let key: &'static str = Box::leak(prefix.to_string().into_boxed_str());
            let text: &'static str = Box::leak(text.clone().into_boxed_str());
            out.insert(key, text);
        }
        _ => {}
    }
}

fn fallback_index() -> usize {
    locales()
        .iter()
        .position(|locale| locale.code == FALLBACK_CODE)
        .unwrap_or(0)
}

/// Supported languages as `(code, native label)` pairs.
pub fn available_languages() -> Vec<(&'static str, &'static str)> {
    locales()
        .iter()
        .map(|locale| (locale.code, locale.label))
        .collect()
}

/// Resolve a stored/configured code (e.g. `"zh-CN"`) to a supported locale code.
pub fn normalize_code(code: &str) -> &'static str {
    let normalized = code.trim().to_ascii_lowercase();
    let base = normalized.split(['-', '_']).next().unwrap_or_default();
    locales()
        .iter()
        .find(|locale| locale.code == normalized || locale.code == base)
        .map(|locale| locale.code)
        .unwrap_or(FALLBACK_CODE)
}

/// Native display label for a language code (used by the language picker).
pub fn language_label(code: &str) -> &'static str {
    let normalized = normalize_code(code);
    locales()
        .iter()
        .find(|locale| locale.code == normalized)
        .map(|locale| locale.label)
        .unwrap_or(FALLBACK_CODE)
}

/// Switch the active UI language; unknown codes fall back to English.
pub fn set_language(code: &str) {
    let normalized = normalize_code(code);
    let index = locales()
        .iter()
        .position(|locale| locale.code == normalized)
        .unwrap_or_else(fallback_index);
    CURRENT_LOCALE.store(index, Ordering::Relaxed);
}

/// Code of the currently active language.
pub fn current_language() -> &'static str {
    locales()
        .get(CURRENT_LOCALE.load(Ordering::Relaxed))
        .map(|locale| locale.code)
        .unwrap_or(FALLBACK_CODE)
}

/// Translate a message key using the active language, falling back to English.
pub fn translate(key: &'static str) -> &'static str {
    let active_index = CURRENT_LOCALE.load(Ordering::Relaxed);
    if let Some(locale) = locales().get(active_index) {
        if let Some(text) = locale.messages.get(key) {
            return text;
        }
    }
    locales()
        .get(fallback_index())
        .and_then(|locale| locale.messages.get(key))
        .copied()
        .unwrap_or(key)
}

/// Translate a message key and substitute `{name}` placeholders.
pub fn translate_with(key: &'static str, args: &[(&str, &dyn Display)]) -> String {
    let mut text = translate(key).to_string();
    for (name, value) in args {
        text = text.replace(&format!("{{{name}}}"), &value.to_string());
    }
    text
}

/// Translate a message key, optionally with `{name} = value` placeholders.
#[macro_export]
macro_rules! t {
    ($key:literal) => {
        $crate::i18n::translate($key)
    };
    ($key:literal $(, $name:ident = $value:expr)+ $(,)?) => {
        $crate::i18n::translate_with(
            $key,
            &[$( (stringify!($name), &$value as &dyn ::std::fmt::Display) ),+],
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_keys(value: &serde_json::Value, prefix: &str, out: &mut Vec<String>) {
        if let serde_json::Value::Object(map) = value {
            for (key, child) in map {
                let full = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                if child.is_object() {
                    collect_keys(child, &full, out);
                } else {
                    out.push(full);
                }
            }
        }
    }

    #[test]
    fn locale_files_ship_the_same_keys() {
        let mut reference: Option<(String, Vec<String>)> = None;
        for (code, _label, json) in LOCALE_SOURCES {
            let value: serde_json::Value = serde_json::from_str(json).unwrap();
            let mut keys = Vec::new();
            collect_keys(&value, "", &mut keys);
            keys.sort();
            if let Some((reference_code, reference_keys)) = &reference {
                assert_eq!(
                    reference_keys, &keys,
                    "locale {code} keys differ from {reference_code}"
                );
            } else {
                reference = Some((code.to_string(), keys));
            }
        }
    }

    #[test]
    fn language_codes_normalize() {
        assert_eq!(normalize_code("en"), "en");
        assert_eq!(normalize_code("EN"), "en");
        assert_eq!(normalize_code("zh"), "zh");
        assert_eq!(normalize_code("zh-CN"), "zh");
        assert_eq!(normalize_code("zh_CN"), "zh");
        assert_eq!(normalize_code("unknown"), "en");
    }
}
