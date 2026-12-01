//! Boot-chain and Secure Boot status.
//!
//! The firmware state comes from the EFI variable; the image state comes from
//! the ESP, where the build writes `secure-boot-mode` and the signing
//! certificate when an operator signed the chain. This is a status surface
//! only: it cannot change the boot chain.

use crate::server::{authenticate, credential, error, secure_headers};
use crate::{GatewayState, ShellIdentity};
use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const SECURE_BOOT_VARIABLE: &str =
    "/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c";

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new().route("/api/v1/shell/security", axum::routing::get(get_security))
}

async fn session_identity(
    state: &Arc<GatewayState>,
    headers: &HeaderMap,
) -> Result<ShellIdentity, Response> {
    let token = credential(headers).map_err(|_| error(StatusCode::UNAUTHORIZED))?;
    authenticate(state, &token)
        .await
        .map_err(|_| error(StatusCode::UNAUTHORIZED))
}

/// The efivar is an attribute header plus a one-byte value.
fn parse_secure_boot(bytes: &[u8]) -> &'static str {
    match bytes.get(4) {
        Some(1) => "enabled",
        Some(0) => "disabled",
        _ => "unavailable",
    }
}

fn firmware_secure_boot() -> &'static str {
    match std::fs::read(SECURE_BOOT_VARIABLE) {
        Ok(bytes) => parse_secure_boot(&bytes),
        Err(_) => "unavailable",
    }
}

fn boot_dir() -> PathBuf {
    std::env::var_os("RUMAHL_BOOT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/boot"))
}

/// `signed` means the ESP chain was signed but GRUB does not enforce kernel
/// signatures; `enforcing` is reserved for an image that does.
fn image_mode(boot: &Path) -> &'static str {
    match std::fs::read_to_string(boot.join("EFI/BOOT/secure-boot-mode")) {
        Ok(value) if value.trim() == "enforcing" => "enforcing",
        Ok(value) if value.trim() == "signed" => "signed",
        _ => "unsigned",
    }
}

fn payload() -> Value {
    let boot = boot_dir();
    json!({
        "securityVersion": 1,
        "secureBoot": {
            "firmware": firmware_secure_boot(),
            "image": image_mode(&boot),
            "certificate": boot.join("EFI/BOOT/rumahl-secureboot.crt").is_file(),
        }
    })
}

async fn get_security(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if session_identity(&state, &headers).await.is_err() {
        return error(StatusCode::UNAUTHORIZED);
    }
    let mut response = axum::Json(payload()).into_response();
    secure_headers(&mut response);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn efivar_values_map_to_stable_states() {
        assert_eq!(parse_secure_boot(&[6, 0, 0, 0, 1]), "enabled");
        assert_eq!(parse_secure_boot(&[6, 0, 0, 0, 0]), "disabled");
        assert_eq!(parse_secure_boot(&[]), "unavailable");
        assert_eq!(parse_secure_boot(&[6, 0, 0, 0]), "unavailable");
    }

    #[test]
    fn image_mode_requires_a_marker() {
        let directory = tempfile::tempdir().unwrap();
        let boot = directory.path();
        assert_eq!(image_mode(boot), "unsigned");
        std::fs::create_dir_all(boot.join("EFI/BOOT")).unwrap();
        std::fs::write(boot.join("EFI/BOOT/secure-boot-mode"), "signed\n").unwrap();
        assert_eq!(image_mode(boot), "signed");
        std::fs::write(boot.join("EFI/BOOT/secure-boot-mode"), "enforcing\n").unwrap();
        assert_eq!(image_mode(boot), "enforcing");
        std::fs::write(boot.join("EFI/BOOT/secure-boot-mode"), "nonsense\n").unwrap();
        assert_eq!(image_mode(boot), "unsigned");
    }
}
