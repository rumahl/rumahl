#![cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("rumahl-platform-buildroot requires Linux (or macOS for host tests)");

mod docker_image_channel;
mod docker_image_importer;
mod docker_runtime_target;
mod namespace_secret_target;
mod native_artifact_channel;
mod native_artifact_importer;
mod native_runtime_target;
mod os_events;
mod os_layout;
mod package_importer;
mod runtime_provider;
mod runtime_secret_server;
mod runtime_secrets;
mod runtime_target_router;
mod staged_docker_image_resolver;
mod staged_docker_image_writer;
mod stream_session;
pub mod system_update;
#[cfg(test)]
mod test_support;
mod tpm2_key_provider;
mod upstream;

pub use docker_image_channel::{
    UnixDockerImageImporter, UnixDockerImageImporterConfig, UnixDockerImageImporterConfigError,
    UnixDockerImageImporterError, UnixDockerImageServer, UnixDockerImageServerConfig,
    UnixDockerImageServerConfigError, UnixDockerImageServerError,
};
pub use docker_image_importer::{
    ContainerImageImporter, DockerImageImportError, DockerImageImporter, DockerImageImporterConfig,
    DockerImageImporterConfigError, DockerImageTarget, MAX_ARCHIVE_BYTES, MAX_IMAGE_ENV_ENTRIES,
    MAX_IMAGE_ENV_LINE_BYTES, StagedImage, StagedImageEnvironment,
};
pub use docker_runtime_target::{
    ContainerImageSource, DockerImageReference, DockerImageReferenceError, DockerImageResolver,
    DockerRuntimeTarget, DockerRuntimeTargetConfig, DockerRuntimeTargetConfigError,
    DockerRuntimeTargetError,
};
pub use namespace_secret_target::{
    NamespaceRuntimeSecretTarget, NamespaceRuntimeSecretTargetConfig,
    NamespaceRuntimeSecretTargetConfigError, NamespaceRuntimeSecretTargetError,
};
pub use native_artifact_channel::{
    UnixNativeArtifactImporter, UnixNativeArtifactImporterConfig,
    UnixNativeArtifactImporterConfigError, UnixNativeArtifactImporterError,
    UnixNativeArtifactServer, UnixNativeArtifactServerConfig, UnixNativeArtifactServerConfigError,
    UnixNativeArtifactServerError,
};
pub use native_artifact_importer::{
    MAX_NATIVE_ARTIFACT_BYTES, NativeArtifactImporter, NativeArtifactReadError,
    NativeArtifactStore, NativeArtifactStoreConfig, NativeArtifactStoreConfigError,
    NativeArtifactStoreError, NativeArtifactTarget, NativeArtifactUnavailable,
    StagedNativeArtifact, UnavailableNativeArtifactImporter, read_staged_native_artifact,
};
pub use native_runtime_target::{
    NativeRuntimeTarget, NativeRuntimeTargetConfig, NativeRuntimeTargetConfigError,
    NativeRuntimeTargetError,
};
pub use os_events::{append_os_event, os_event_spool_path, report_os_event};
pub use os_layout::{
    ADMIN_HOME, APPS_ROOT, FilesystemLayout, HOME_ROOT, LayoutError, STATE_ROOT, SYSTEM_ROOT,
    USER_DIRECTORIES,
};
pub use package_importer::{
    InstalledPackage, PackageImportError, PackageImporter, PackageImporterConfig,
    PackageImporterConfigError, PublishedInstall,
};
pub use runtime_provider::{
    RuntimeControlTarget, RuntimeControlTargetOutcome, RuntimeEndpointAddress,
    RuntimeEndpointAddressError, RuntimeInstallationSpec, RuntimeSpecFlags, SharedServiceBinding,
    UnixAppRuntimeProvider,
    UnixAppRuntimeProviderConfig, UnixAppRuntimeProviderConfigError, UnixAppRuntimeProviderError,
    UnixRuntimeControlServer, UnixRuntimeControlServerConfig, UnixRuntimeControlServerConfigError,
    UnixRuntimeControlServerError,
};
pub use runtime_secret_server::{
    RuntimeOidcClientSecret, RuntimeSecretRemoval, RuntimeSecretTarget, RuntimeSecretTargetOutcome,
    UnixRuntimeSecretServer, UnixRuntimeSecretServerConfig, UnixRuntimeSecretServerConfigError,
    UnixRuntimeSecretServerError,
};
pub use runtime_secrets::{
    UnixRuntimeSecretDelivery, UnixRuntimeSecretDeliveryConfig,
    UnixRuntimeSecretDeliveryConfigError, UnixRuntimeSecretDeliveryError,
};
pub use runtime_target_router::{RuntimeTargetRouter, RuntimeTargetRouterError};
pub use staged_docker_image_resolver::{
    StagedDockerImageResolver, StagedDockerImageResolverConfig,
    StagedDockerImageResolverConfigError, StagedDockerImageResolverError,
};
pub use staged_docker_image_writer::{
    StagedDockerImageWriter, StagedDockerImageWriterConfig, StagedDockerImageWriterConfigError,
    StagedDockerImageWriterError,
};
pub use stream_session::{
    StreamPolicy, StreamSessionSpec, StreamSessionSpecError, StreamTransport,
};
pub use tpm2_key_provider::{
    Tpm2Authorization, Tpm2Object, Tpm2SealedKey, Tpm2SealedKeyError, Tpm2UnsealKeyProvider,
    Tpm2UnsealKeyProviderError,
};
pub use upstream::{UpstreamInstallError, UpstreamInstaller, UpstreamInstallerConfig};
