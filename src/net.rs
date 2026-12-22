//! Small blocking HTTP helpers (run them on worker threads, never on the UI thread).

use std::time::Duration;

pub const USER_AGENT: &str = concat!("CaVault/", env!("CARGO_PKG_VERSION"));

/// `status_as_error = false` lets the caller look at 404/409/422 themselves (the GitHub API needs that).
pub fn agent(status_as_error: bool) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(25)))
        .http_status_as_error(status_as_error)
        .user_agent(USER_AGENT)
        .build()
        .into()
}

pub fn get_bytes(url: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    let mut resp = agent(true).get(url).call().map_err(|e| format!("{}: {e}", host(url)))?;
    resp.body_mut().with_config().limit(max_bytes).read_to_vec().map_err(|e| format!("{}: {e}", host(url)))
}

/// GET with extra request headers (used for authenticated release downloads).
pub fn get_bytes_with(url: &str, headers: &[(&str, String)], max_bytes: u64) -> Result<Vec<u8>, String> {
    let mut req = agent(true).get(url);
    for (k, v) in headers {
        req = req.header(*k, v.as_str());
    }
    let mut resp = req.call().map_err(|e| format!("{}: {e}", host(url)))?;
    resp.body_mut().with_config().limit(max_bytes).read_to_vec().map_err(|e| format!("{}: {e}", host(url)))
}

pub fn get_json(url: &str) -> Result<serde_json::Value, String> {
    let bytes = get_bytes(url, 8 * 1024 * 1024)?;
    serde_json::from_slice(&bytes).map_err(|e| format!("unexpected response from {}: {e}", host(url)))
}

/// First of these environment variables that is set (the old GAMELIB_* names keep working).
pub fn env_any(names: &[&str]) -> Option<String> {
    names.iter().find_map(|n| std::env::var(n).ok().filter(|v| !v.is_empty()))
}

pub fn host(url: &str) -> &str {
    url.split("//").nth(1).and_then(|r| r.split('/').next()).unwrap_or(url)
}

/// Percent-encode for use inside a query string.
pub fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encoding() {
        assert_eq!(urlencode("X-COM: UFO & co"), "X-COM%3A%20UFO%20%26%20co");
        assert_eq!(urlencode("é"), "%C3%A9");
        assert_eq!(host("https://api.github.com/repos/x"), "api.github.com");
    }
}
