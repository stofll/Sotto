//! Shared checks for sensitive values in diagnostics and free-form model IDs.

use regex::Regex;
use std::sync::LazyLock;

pub(crate) static REDACT_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        // OpenAI / Anthropic API keys.
        r"sk-[A-Za-z0-9_-]{16,}",
        r"sk-ant-[A-Za-z0-9_-]{16,}",
        r"sk-or-[A-Za-z0-9_-]{16,}",
        r"sk-proj-[A-Za-z0-9_-]{16,}",
        r"sk-live-[A-Za-z0-9_-]{16,}",
        r"AIzaSy[A-Za-z0-9_-]{20,}",
        r"ghp_[A-Za-z0-9]{20,}",
        // Groq, xAI and Hugging Face tokens, reachable through the
        // OpenAI-compatible provider.
        r"gsk_[A-Za-z0-9]{20,}",
        r"xai-[A-Za-z0-9]{20,}",
        r"hf_[A-Za-z0-9]{20,}",
        // Bearer / Basic auth headers.
        r"(?i)Bearer\s+[A-Za-z0-9._~+/=-]{8,}",
        r"(?i)Basic\s+[A-Za-z0-9+/=]{8,}",
        // `key = "..."` / `key: "..."` / `key = ...` JSON-ish assignments.
        r#"(?i)("?api[_-]?key"?\s*[:=]\s*"?)[^"\s,}]+"#,
        r#"(?i)("?secret"?\s*[:=]\s*"?)[^"\s,}]+"#,
        r#"(?i)("?password"?\s*[:=]\s*"?)[^"\s,}]+"#,
    ]
    .iter()
    .map(|source| Regex::new(source).expect("valid redact regex"))
    .collect()
});

/// The caller controls casing, length and how to represent a rejected label.
pub(crate) fn suspicious_model(lower: &str) -> bool {
    lower.starts_with("sk-")
        || lower.starts_with("rk-")
        || lower.starts_with("pk-")
        || lower.starts_with("gsk_")
        || lower.starts_with("csk-")
        || lower.starts_with("xai-")
        || lower.starts_with("aiza")
        || lower.starts_with("api-")
        || lower.contains("api_key")
        || lower.starts_with("key_")
        || lower.starts_with("secret_")
        || lower.starts_with("bearer")
        || lower.starts_with("token_")
        || lower.starts_with("eyj")
        || lower.contains("://")
        || lower.starts_with('/')
        || lower.starts_with('\\')
        || lower.as_bytes().get(1) == Some(&b':')
        || lower.contains("../")
        || lower.contains("/..")
}

#[cfg(test)]
mod tests {
    use super::suspicious_model;

    #[test]
    fn rejects_sensitive_model_labels_without_hiding_catalog_ids() {
        for label in ["small.en", "gigaam-v4", "org/model-1"] {
            assert!(!suspicious_model(label), "{label}");
        }
        for label in [
            "sk-test",
            "rk-test",
            "pk-test",
            "gsk_test",
            "csk-test",
            "xai-test",
            "aiza-test",
            "api-test",
            "user_api_key",
            "key_test",
            "secret_test",
            "bearer-test",
            "token_test",
            "eyj-example",
            "https://example.invalid",
            "/tmp/model",
            r"\share",
            r"c:\temp",
            "../model",
            "dir/..",
        ] {
            assert!(suspicious_model(label), "{label}");
        }
    }
}
