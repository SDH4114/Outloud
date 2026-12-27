//! Rewrites and translates text: with what the system has, or with any server that speaks OpenAI's chat format.

use crate::{
    prefs::{Assistant, Preferences},
    sys::{self, Pair},
    words::{self, t, tf},
};
use serde_json::{Value, json};
use std::time::Duration;
use outloud_core::instructions::{self, Request};
use outloud_engine::language;

pub fn answer(request: &Request, preferences: &Preferences) -> Result<String, String> {
    let raw = match preferences.assistant {
        Assistant::Off => return Err(t("Choose an assistant in Settings to use this.")),
        Assistant::Apple if !sys::has_model() => {
            return Err(t("Apple’s on-device model isn’t available. Turn on Apple Intelligence in System Settings."));
        }
        Assistant::Apple => sys::ask_model(&request.system, &request.user)?,
        Assistant::Server => ask_server(request, preferences)?,
    };
    let text = instructions::clean(&raw);
    if text.is_empty() { Err(t("The assistant answered with nothing.")) } else { Ok(text) }
}

fn ask_server(request: &Request, preferences: &Preferences) -> Result<String, String> {
    let address = preferences.server_url.trim().trim_end_matches('/');
    if !address.starts_with("http://") && !address.starts_with("https://") {
        return Err(t("The assistant’s server address isn’t valid."));
    }
    let agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(30))).http_status_as_error(false).build().new_agent();
    let mut post = agent.post(format!("{address}/chat/completions"));
    if let Some(key) = key(address) {
        post = post.header("Authorization", format!("Bearer {key}"));
    }
    let body = json!({
        "model": preferences.server_model, "temperature": 0.2, "stream": false,
        "messages": [{"role": "system", "content": request.system}, {"role": "user", "content": request.user}],
    });
    let mut response = post.send_json(body).map_err(|e| e.to_string())?;
    let (code, text) = (response.status().as_u16(), response.body_mut().read_to_string().map_err(|e| e.to_string())?);
    if code != 200 {
        return Err(tf("The assistant’s server answered %@: %@", &[&code, &text.chars().take(200).collect::<String>()]));
    }
    let reply: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok(reply["choices"][0]["message"]["content"].as_str().unwrap_or_default().into())
}

// The servers' keys, in the system's own keeping. Each is for one server: another one mustn't get to see it.

/// The part of an address that says whose it is: `https://api.example.com`.
pub fn origin(address: &str) -> Option<String> {
    let (scheme, rest) = address.trim().split_once("://")?;
    let place = rest.split(['/', '?', '#', '\\']).next()?.rsplit('@').next()?;
    (!place.is_empty()).then(|| format!("{scheme}://{place}").to_lowercase())
}

fn entry(address: &str) -> Option<keyring::Entry> {
    // A trial must not see or touch the real ones.
    if crate::trial::name().is_some() {
        return None;
    }
    keyring::Entry::new("com.amikolabs.outloud", &format!("assistant {}", origin(address)?)).ok()
}
/// Up to 0.8 there was one key for whichever address was set, and before that one of Talky's. It goes to the server it was
/// used with last.
pub fn bring_key_over(from_talky: bool) {
    let address = crate::app::app().prefer(|p| p.server_url.clone());
    let find = |service: &str| {
        let old = keyring::Entry::new(service, "assistant").ok()?;
        Some((old.get_password().ok()?, old))
    };
    if let Some((old, place)) = find("com.amikolabs.outloud") {
        if key(&address).is_none() {
            set_key(&address, &old);
        }
        if key(&address).is_some() {
            let _ = place.delete_credential();
        }
    } else if from_talky
        && key(&address).is_none()
        && let Some((old, _)) = find("com.amikolabs.talky")
    {
        set_key(&address, &old);
    }
}
pub fn key(address: &str) -> Option<String> {
    entry(address)?.get_password().ok().filter(|k| !k.is_empty())
}
pub fn set_key(address: &str, key: &str) {
    if let Some(entry) = entry(address) {
        let _ = if key.is_empty() { entry.delete_credential() } else { entry.set_password(key) };
    }
}

// Translating

/// Asked for a language it doesn't know, Apple's model hands the text back as it was.
pub fn knows(language: &str, preferences: &Preferences) -> bool {
    match preferences.assistant {
        Assistant::Off => false,
        Assistant::Apple => sys::model_knows(language),
        Assistant::Server => true,
    }
}

/// Puts text into another language: with the system's translator where it knows both, otherwise with the assistant.
pub fn translate(text: &str, heard: Option<&str>, target: &str, preferences: &Preferences) -> Result<String, String> {
    // A dictation may hold several languages; the words say best which one this is mostly.
    let source = heard.or_else(|| language::guess::<&str>(text, &[]).map(|(code, _)| code));
    let Some(source) = source.filter(|s| *s != target) else { return Ok(text.into()) };
    let pair = sys::pair(source, target);
    if pair == Pair::Ready {
        return sys::translate(text, source, target);
    }
    if knows(target, preferences) && knows(source, preferences) {
        return answer(&instructions::translate(text, &words::language_in_english(target)), preferences);
    }
    let names = format!("{} → {}", words::language(source), words::language(target));
    Err(if pair == Pair::ToDownload {
        tf("Download %@ in Settings to translate", &[&names])
    } else {
        tf("Can’t translate %@. It needs an assistant that knows both", &[&names])
    })
}

/// Languages that the system's translator or the assistant writes.
pub fn targets(preferences: &Preferences) -> Vec<String> {
    let known = language::CODES.iter().filter(|c| knows(c, preferences)).map(|c| c.to_string());
    let mut all: Vec<_> = sys::translator_languages().into_iter().chain(known).collect();
    all.sort();
    all.dedup();
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_belongs_to_one_server() {
        assert_eq!(origin("https://API.example.com/v1").as_deref(), Some("https://api.example.com"));
        assert_eq!(origin(" http://localhost:11434/v1/ ").as_deref(), Some("http://localhost:11434"));
        assert_eq!(origin("https://api.example.com@evil.example/v1").as_deref(), Some("https://evil.example"));
        assert_ne!(origin("http://a.example"), origin("https://a.example"));
        assert_eq!((origin("localhost"), origin("https://")), (None, None));
    }
}
