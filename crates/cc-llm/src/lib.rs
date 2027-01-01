//! Language models behind an API key: the services we know, where their keys are kept, and the agent that works with
//! them. The agent speaks ACP like those the user installs, so the app treats it the same way.
mod agent;
mod http;
mod wire;
pub use agent::serve;
use serde::{Deserialize, Serialize};
pub use wire::Protocol;

/// The variable that carries the key from the app to the agent.
pub const KEY_ENV: &str = "CIRCUITCRAFT_LLM_KEY";

pub struct Service {
    pub name: &'static str,
    pub protocol: Protocol,
    /// Empty if the user has to say where it is.
    pub url: &'static str,
    /// Where the user gets a key; empty if it takes none.
    pub keys: &'static str,
    /// What to begin with if the service offers it; otherwise the first model on its list.
    pub model: &'static str,
}
pub const SERVICES: [Service; 10] = {
    use Protocol::{Anthropic, Chat, Responses};
    const fn s(
        name: &'static str,
        protocol: Protocol,
        url: &'static str,
        keys: &'static str,
        model: &'static str,
    ) -> Service {
        Service {
            name,
            protocol,
            url,
            keys,
            model,
        }
    }
    [
        s(
            "Claude API",
            Anthropic,
            "https://api.anthropic.com/v1",
            "https://platform.claude.com/settings/keys",
            "claude-opus-5-6",
        ),
        s(
            "OpenAI API",
            Responses,
            "https://api.openai.com/v1",
            "https://platform.openai.com/api-keys",
            "gpt-6.3-astra",
        ),
        s(
            "Gemini API",
            Chat,
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "https://aistudio.google.com/apikey",
            "gemini-flash-latest",
        ),
        s(
            "OpenRouter",
            Chat,
            "https://openrouter.ai/api/v1",
            "https://openrouter.ai/settings/keys",
            "openrouter/auto",
        ),
        s(
            "DeepSeek",
            Chat,
            "https://api.deepseek.com/v1",
            "https://platform.deepseek.com/api_keys",
            "",
        ),
        s(
            "Mistral",
            Chat,
            "https://api.mistral.ai/v1",
            "https://console.mistral.ai/api-keys",
            "mistral-large-latest",
        ),
        s(
            "xAI",
            Chat,
            "https://api.x.ai/v1",
            "https://console.x.ai",
            "",
        ),
        s("Ollama", Chat, "http://localhost:11434/v1", "", ""),
        s("LM Studio", Chat, "http://localhost:1234/v1", "", ""),
        s("Another service", Chat, "", "", ""),
    ]
};

/// What the user chose for a service. The key is not here: it belongs in the keychain.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub url: String,
    pub model: String,
    /// A key for it is in the keychain.
    pub key: bool,
}

/// Is this an address we may use? A key never travels in the clear.
pub fn check(url: &str, key: &str) -> Result<(), String> {
    let uri: ureq::http::Uri = url
        .parse()
        .map_err(|_| format!("{url} is not an address. Example: https://example.com/v1"))?;
    let host = uri.host().unwrap_or_default();
    let here = ["localhost", "127.0.0.1", "[::1]"].contains(&host);
    match uri.scheme_str() {
        _ if host.is_empty() => Err(format!(
            "{url} is not a full address. Example: https://example.com/v1"
        )),
        Some("https") => Ok(()),
        Some("http") if here || key.is_empty() => Ok(()),
        Some("http") => {
            Err("The key would be sent unprotected. Use an address that starts with https.".into())
        }
        _ => Err("The address has to start with https:// or http://".into()),
    }
}

/// The keychain of the system: the key of a service by the service's name.
pub mod keys {
    fn entry(service: &str) -> Result<keyring::v1::Entry, String> {
        keyring::v1::Entry::new("CircuitCraft", service).map_err(|e| e.to_string())
    }
    pub fn load(service: &str) -> Result<Option<String>, String> {
        match entry(service)?.get_password() {
            Ok(key) => Ok(Some(key)),
            Err(keyring::v1::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
    pub fn save(service: &str, key: &str) -> Result<(), String> {
        entry(service)?.set_password(key).map_err(|e| e.to_string())
    }
    pub fn forget(service: &str) -> Result<(), String> {
        match entry(service)?.delete_credential() {
            Ok(()) | Err(keyring::v1::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_key_never_travels_in_the_clear() {
        for s in &SERVICES {
            assert!(s.url.is_empty() || check(s.url, "k").is_ok(), "{}", s.name);
        }
        assert!(check("http://example.com/v1", "k").is_err());
        assert!(check("http://localhost.example.com/v1", "k").is_err());
        assert!(check("http://192.168.1.5:11434/v1", "").is_ok());
        for bad in ["", "example", "file:///etc/passwd", "https://"] {
            assert!(check(bad, "").is_err(), "{bad}");
        }
    }
    #[test]
    #[ignore = "writes to the keychain of this computer and cleans up"]
    fn the_keychain_keeps_a_key() {
        let name = "a test of CircuitCraft";
        keys::save(name, "k1").unwrap();
        assert_eq!(keys::load(name).unwrap().as_deref(), Some("k1"));
        keys::forget(name).unwrap();
        assert_eq!(keys::load(name).unwrap(), None);
        keys::forget(name).unwrap();
    }
}
