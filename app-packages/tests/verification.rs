mod support;

use std::fs;
use std::os::unix::fs::symlink;

use ed25519_dalek::SigningKey;
use rumahl_app_packages::{PackageManifest, PackageVerificationError, PackageVerifier};
use serde_json::json;

use support::{build_package, trust_store};

#[test]
fn verifies_a_signed_package() {
    let package = build_package(&[
        ("frontend/index.html", b"<html>notes</html>"),
        ("frontend/app.js", b"console.log('notes')"),
    ]);

    let verified = package.verify().unwrap();

    assert_eq!(verified.publisher_id().as_str(), "com.rumahl");
    assert_eq!(verified.signing_key_id(), "publisher-key-1");
    assert_eq!(verified.files().len(), 2);
    assert_eq!(verified.manifest().app().display_name(), "Notes");
    assert_eq!(
        verified.manifest().app().runtime().kind(),
        rumahl_core::RuntimeKind::Web
    );
    assert_eq!(
        verified
            .manifest()
            .to_app_manifest()
            .unwrap()
            .app_id()
            .as_str(),
        "com.rumahl.notes"
    );
}

#[test]
fn rejects_tampered_payload() {
    let package = build_package(&[("frontend/index.html", b"<html>notes</html>")]);

    fs::write(
        package.root().join("frontend/index.html"),
        b"<html>evil</html>",
    )
    .unwrap();

    assert!(matches!(
        package.verify().unwrap_err(),
        PackageVerificationError::FileSizeMismatch { .. }
            | PackageVerificationError::FileDigestMismatch(_)
    ));
}

#[test]
fn rejects_tampered_manifest() {
    let package = build_package(&[("frontend/index.html", b"<html>notes</html>")]);

    let mut manifest = fs::read(package.root().join("package.json")).unwrap();
    manifest.extend_from_slice(b" ");
    fs::write(package.root().join("package.json"), manifest).unwrap();

    assert!(matches!(
        package.verify().unwrap_err(),
        PackageVerificationError::InvalidSignature
    ));
}

#[test]
fn rejects_unknown_signing_key() {
    let package = build_package(&[("frontend/index.html", b"<html>notes</html>")]);
    let other = SigningKey::from_bytes(&[9_u8; 32]);

    let store = trust_store(&other, package.publisher, package.key_id);
    let error = PackageVerifier::new(store)
        .verify(package.root())
        .unwrap_err();

    assert!(matches!(error, PackageVerificationError::InvalidSignature));
}

#[test]
fn rejects_key_for_another_publisher() {
    let package = build_package(&[("frontend/index.html", b"<html>notes</html>")]);

    let store = trust_store(&package.signing_key, "com.example", package.key_id);
    let error = PackageVerifier::new(store)
        .verify(package.root())
        .unwrap_err();

    assert!(matches!(error, PackageVerificationError::UnknownSigningKey));
}

#[test]
fn rejects_unlisted_file() {
    let package = build_package(&[("frontend/index.html", b"<html>notes</html>")]);
    fs::write(package.root().join("frontend/extra.js"), b"extra").unwrap();

    assert!(matches!(
        package.verify().unwrap_err(),
        PackageVerificationError::UnlistedFile(path) if path == "frontend/extra.js"
    ));
}

#[test]
fn rejects_missing_file() {
    let package = build_package(&[("frontend/index.html", b"<html>notes</html>")]);
    fs::remove_file(package.root().join("frontend/index.html")).unwrap();

    assert!(matches!(
        package.verify().unwrap_err(),
        PackageVerificationError::MissingFile(path) if path == "frontend/index.html"
    ));
}

#[test]
fn rejects_symlinked_payload() {
    let package = build_package(&[("frontend/index.html", b"<html>notes</html>")]);
    symlink(
        package.root().join("frontend/index.html"),
        package.root().join("frontend/link.html"),
    )
    .unwrap();

    assert!(matches!(
        package.verify().unwrap_err(),
        PackageVerificationError::SymlinkRejected(path) if path == "frontend/link.html"
    ));
}

#[test]
fn rejects_path_traversal_in_manifest() {
    let manifest = json!({
        "formatVersion": 1,
        "publisherId": "com.rumahl",
        "app": {
            "appId": "com.rumahl.notes",
            "version": "1.0.0",
            "displayName": "Notes",
            "runtime": { "kind": "web", "entrypoints": [] },
        },
        "files": [{ "path": "../secret", "size": 0, "sha256": "0".repeat(64) }],
    });

    let error = PackageManifest::from_bytes(&serde_json::to_vec(&manifest).unwrap()).unwrap_err();
    assert!(matches!(
        error,
        rumahl_app_packages::PackageManifestError::InvalidFilePath
    ));
}

#[test]
fn rejects_unknown_manifest_fields() {
    let manifest = json!({
        "formatVersion": 1,
        "publisherId": "com.rumahl",
        "app": {
            "appId": "com.rumahl.notes",
            "version": "1.0.0",
            "displayName": "Notes",
            "runtime": { "kind": "web", "entrypoints": [] },
        },
        "files": [],
        "unexpected": true,
    });

    assert!(matches!(
        PackageManifest::from_bytes(&serde_json::to_vec(&manifest).unwrap()).unwrap_err(),
        rumahl_app_packages::PackageManifestError::Malformed(_)
    ));
}

#[test]
fn rejects_unsupported_format_version() {
    let manifest = json!({
        "formatVersion": 2,
        "publisherId": "com.rumahl",
        "app": {
            "appId": "com.rumahl.notes",
            "version": "1.0.0",
            "displayName": "Notes",
            "runtime": { "kind": "web", "entrypoints": [] },
        },
        "files": [],
    });

    assert!(matches!(
        PackageManifest::from_bytes(&serde_json::to_vec(&manifest).unwrap()).unwrap_err(),
        rumahl_app_packages::PackageManifestError::UnsupportedFormatVersion(2)
    ));
}

#[test]
fn unsigned_package_requires_explicit_permission_and_still_checks_payload() {
    let package = build_package(&[("frontend/index.html", b"<html>notes</html>")]);
    fs::remove_file(package.root().join("package.sig.json")).unwrap();

    let error = package.verify().unwrap_err();
    assert!(matches!(
        error,
        PackageVerificationError::DocumentRead {
            file: "package.sig.json",
            ..
        }
    ));

    let verified = PackageVerifier::new(package.trust_store())
        .with_allow_unsigned(true)
        .verify(package.root())
        .unwrap();
    assert_eq!(verified.signing_key_id(), "");
    assert_eq!(verified.files().len(), 1);

    fs::write(
        package.root().join("frontend/index.html"),
        b"<html>evil</html>",
    )
    .unwrap();
    assert!(matches!(
        PackageVerifier::new(package.trust_store())
            .with_allow_unsigned(true)
            .verify(package.root())
            .unwrap_err(),
        PackageVerificationError::FileSizeMismatch { .. }
            | PackageVerificationError::FileDigestMismatch(_)
    ));
}

#[test]
fn unsigned_permission_never_allows_system_packages() {
    let package = build_package(&[("frontend/index.html", b"<html>notes</html>")]);
    fs::remove_file(package.root().join("package.sig.json")).unwrap();
    let manifest_path = package.root().join("package.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["app"]["system"] = json!("app");
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();

    assert!(matches!(
        PackageVerifier::new(package.trust_store())
            .with_allow_unsigned(true)
            .verify(package.root())
            .unwrap_err(),
        PackageVerificationError::DocumentRead {
            file: "package.sig.json",
            ..
        }
    ));
}
