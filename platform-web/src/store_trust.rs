//! Fetch the root-signed store trust metadata and hand it to the root broker.
//!
//! The platform is unprivileged: it fetches the document but cannot decide
//! whether a publisher key is trusted. The broker reads the root keys, verifies
//! the signature, checks rollback and expiry, merges the built-in store and
//! writes the runtime trust store. Package installation reads that root-owned
//! file.

use crate::GatewayState;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

const DEFAULT_TRUST_URL: &str = "https://store.rumahl.com/api/trust";
const DEFAULT_SIGNATURE_URL: &str = "https://store.rumahl.com/api/trust-signature";
const DEFAULT_ROOT_KEYS: &str = "/etc/rumahl/store-root-keys.json";
const MAX_DOCUMENT: usize = 256 * 1024;
const REFRESH_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const FIRST_REFRESH: Duration = Duration::from_secs(30);

fn root_keys_path() -> std::path::PathBuf {
    std::env::var_os("RUMAHL_STORE_ROOT_KEYS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(DEFAULT_ROOT_KEYS))
}

fn urls() -> (String, String) {
    (
        std::env::var("RUMAHL_STORE_TRUST_URL").unwrap_or_else(|_| DEFAULT_TRUST_URL.to_owned()),
        std::env::var("RUMAHL_STORE_TRUST_SIGNATURE_URL")
            .unwrap_or_else(|_| DEFAULT_SIGNATURE_URL.to_owned()),
    )
}

async fn fetch(client: &reqwest::Client, url: &str) -> Option<String> {
    let response = client
        .get(url)
        .header("accept", "application/json")
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_DOCUMENT as u64)
    {
        return None;
    }
    let bytes = response.bytes().await.ok()?;
    if bytes.len() > MAX_DOCUMENT {
        return None;
    }
    String::from_utf8(bytes.to_vec()).ok()
}

/// Fetches both documents and asks the broker to verify and install them.
async fn refresh() -> Result<Value, &'static str> {
    let (trust_url, signature_url) = urls();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| "unavailable")?;
    let document = fetch(&client, &trust_url)
        .await
        .ok_or("trust-unavailable")?;
    let signature = fetch(&client, &signature_url)
        .await
        .ok_or("signature-unavailable")?;
    let response = tokio::task::spawn_blocking(move || {
        crate::host_config::request(&json!({
            "op": "store-trust-install",
            "document": document,
            "signature": signature,
        }))
    })
    .await
    .map_err(|_| "unavailable")?
    .map_err(|_| "unavailable")?;
    if response.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(response)
    } else {
        Err("rejected")
    }
}

/// Background refresh. Development images without root keys stay quiet.
pub(crate) fn start(state: Arc<GatewayState>) {
    if state.state_dir.is_none() || !root_keys_path().is_file() {
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    handle.spawn(async move {
        let mut failures = 0_u32;
        tokio::time::sleep(FIRST_REFRESH).await;
        loop {
            match refresh().await {
                Ok(result) => {
                    failures = 0;
                    eprintln!(
                        "store trust: version {} ({} publisher keys, {} catalog keys, expires {})",
                        result.get("version").and_then(Value::as_u64).unwrap_or(0),
                        result
                            .get("publisherKeys")
                            .and_then(Value::as_u64)
                            .unwrap_or(0),
                        result
                            .get("catalogKeys")
                            .and_then(Value::as_u64)
                            .unwrap_or(0),
                        result
                            .get("expires")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown"),
                    );
                }
                Err(_) => {
                    failures = failures.saturating_add(1);
                    eprintln!(
                        "store trust: refresh failed ({failures}), keeping the last verified store"
                    );
                }
            }
            // A transient cache mismatch recovers quickly; a persistent outage
            // backs off to the normal interval.
            let delay = if failures == 0 {
                REFRESH_INTERVAL
            } else if failures < 6 {
                Duration::from_secs(5 * 60)
            } else {
                REFRESH_INTERVAL
            };
            tokio::time::sleep(delay).await;
        }
    });
}
