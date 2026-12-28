//! Signed application package format and offline verification.
//!
//! A package is a directory containing a signed [`PackageManifest`]
//! (`package.json`), a detached Ed25519 signature (`package.sig.json`) and the
//! immutable payload files the manifest enumerates and hashes.
//!
//! Verification is deliberately split from publication. This crate answers only
//! whether a package is authentic, complete and internally consistent. Importing
//! or publishing the verified payload is a separate, later participant.
//!
//! ```text
//! <package-root>/
//!   package.json       signed manifest (app identity, entrypoints, file hashes)
//!   package.sig.json   detached Ed25519 signature over package.json
//!   frontend/index.html
//!   runtime/server.oci
//! ```

mod digest;
mod manifest;
mod native;
mod publish;
mod publisher;
mod sign;
mod signature;
mod verifier;

pub use manifest::{
    AppDistribution, DistributionKind, MANIFEST_FILE, MAX_FILE_BYTES, MAX_FILES,
    MAX_MANIFEST_BYTES, MAX_PACKAGE_BYTES, PackageAppManifest, PackageFile, PackageManifest,
    PackageManifestError,
};
pub use native::{
    NativeArtifactPublishError, NativeArtifactPublisher, NativeArtifactPublisherConfig,
    NativeArtifactPublisherConfigError, PublishedNativeArtifacts,
};
pub use publish::{
    PublishedAssets, WebAssetPublishError, WebAssetPublisher, WebAssetPublisherConfig,
    WebAssetPublisherConfigError,
};
pub use publisher::{
    MAX_PUBLISHER_REGISTRATION_BYTES, PUBLISHER_REGISTRATION_KIND, PublisherRegistration,
    PublisherRegistrationError, canonical_document, current_unix_seconds,
};
pub use sign::{
    GeneratedKey, KeyStore, PackageSignError, PackageSigner, trust_store_json, write_key_store,
};
pub use signature::{
    MAX_SIGNATURE_BYTES, MAX_TRUST_STORE_BYTES, SIGNATURE_FILE, SignatureEnvelope,
    SignatureEnvelopeError, SignatureVerificationError, TrustStore, TrustStoreError, TrustedKey,
};
pub use verifier::{PackageVerificationError, PackageVerifier, VerifiedFile, VerifiedPackage};
