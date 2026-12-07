mod connector;
mod contribution;
mod installed;
mod installed_registry;
mod lifecycle;
mod manifest;
mod oidc;
mod registrar;
mod registration;
mod settings;
mod stream_presentation;
mod surface;
mod validator;
mod version;

pub use contribution::{
    CommandContributionDeclaration, CommandContributionDeclarationError, ContributionDeclaration,
    SearchContributionDeclaration,
};

pub use manifest::{
    AppManifest, AppManifestError, RuntimeLifecycle, ServiceIsolation, ServiceProvider,
};

/// Permission that lets an installed app ask the OS to make an HTTP(S)
/// request to an origin the user explicitly approved. Containers and native
/// apps instead receive normal outbound connectivity (LAN and internet).
pub const APP_NETWORK_PERMISSION: &str = "com.rumahl.os.network";

/// Narrower form of [`APP_NETWORK_PERMISSION`]: public internet only.
///
/// Web apps reach public origins through the broker and may never resolve a
/// private address. Container apps get a bridge network whose forwarded
/// traffic to private, link-local, loopback and multicast destinations is
/// dropped by the host firewall.
pub const APP_NETWORK_INTERNET_PERMISSION: &str = "com.rumahl.os.network.internet";

/// Narrower form of [`APP_NETWORK_PERMISSION`]: local network only.
///
/// Web apps reach private and loopback origins through the broker and may
/// never resolve a public address. Container apps get a bridge network whose
/// forwarded traffic to non-private destinations is dropped by the host
/// firewall.
pub const APP_NETWORK_LOCAL_PERMISSION: &str = "com.rumahl.os.network.local";

/// The network reach an app's runtime may use.
///
/// `Full` is the historical meaning of [`APP_NETWORK_PERMISSION`]: brokered
/// public and private origins for web apps, LAN plus internet for containers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetworkEgress {
    /// No outbound network at all.
    #[default]
    None,
    /// Public internet only; private, link-local and multicast destinations
    /// stay unreachable.
    Internet,
    /// Local network only; public destinations stay unreachable.
    Local,
    /// Unrestricted outbound reach as described above.
    Full,
}

impl NetworkEgress {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Internet => "internet",
            Self::Local => "local",
            Self::Full => "full",
        }
    }

    /// Accepts the wire names plus the historical boolean encoding (`0`/`1`).
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "none" | "0" => Some(Self::None),
            "internet" => Some(Self::Internet),
            "local" => Some(Self::Local),
            "full" | "1" => Some(Self::Full),
            _ => None,
        }
    }

    /// Whether the runtime may send any outbound traffic.
    pub const fn allows_egress(self) -> bool {
        !matches!(self, Self::None)
    }

    /// Whether the runtime may reach private or link-local destinations.
    pub const fn allows_private(self) -> bool {
        matches!(self, Self::Local | Self::Full)
    }

    /// Whether the runtime may reach public destinations.
    pub const fn allows_public(self) -> bool {
        matches!(self, Self::Internet | Self::Full)
    }

    /// Resolves the manifest permissions into one reach.
    ///
    /// A scoped permission always wins over the broad one. Declaring both
    /// scopes is contradictory, so it grants nothing.
    pub fn from_permission_ids<'a>(ids: impl IntoIterator<Item = &'a str>) -> Self {
        let mut broad = false;
        let mut internet = false;
        let mut local = false;
        for id in ids {
            match id {
                APP_NETWORK_PERMISSION => broad = true,
                APP_NETWORK_INTERNET_PERMISSION => internet = true,
                APP_NETWORK_LOCAL_PERMISSION => local = true,
                _ => {}
            }
        }
        match (internet, local) {
            (true, false) => Self::Internet,
            (false, true) => Self::Local,
            (true, true) => Self::None,
            (false, false) if broad => Self::Full,
            (false, false) => Self::None,
        }
    }
}

pub use connector::{ConnectorDeclaration, ConnectorTarget, ConnectorTargetError};

pub use settings::{
    AppSettingDeclaration, AppSettingError, AppSettingKey, AppSettingKind, AppSettingOption,
    MAX_APP_SETTINGS,
};

pub use stream_presentation::{
    PreferredStreamSize, STREAMING_ENGINE_CAPABILITY, StreamPresentation, StreamPresentationError,
};

pub use surface::{
    SurfaceDeclaration, SurfaceIcon, SurfaceKind, SurfacePlacement, SurfaceSize, SurfaceSlot,
    SurfaceTone,
};

pub use oidc::{
    OidcCallbackPath, OidcCallbackPathError, OidcClientDeclaration, OidcClientDeclarationError,
    OidcClientType, OidcScope,
};

pub use version::{AppVersion, AppVersionError};

pub use validator::{AppManifestValidationError, AppManifestValidator};

pub use installed::{InstalledApp, InstalledAppError};

pub use registration::{PlatformRegistration, PlatformRegistrationError};

pub use registrar::{PlatformDeregistrationReport, PlatformRegistrar, PlatformRegistrarError};

pub use installed_registry::{InstalledAppRegistry, InstalledAppRegistryError};

pub use lifecycle::{AppLifecycle, AppLifecycleError, AppUninstallResult};

#[cfg(test)]
mod network_egress_tests {
    use super::*;

    #[test]
    fn scoped_network_permissions_narrow_the_reach() {
        assert_eq!(NetworkEgress::from_permission_ids([]), NetworkEgress::None);
        assert_eq!(
            NetworkEgress::from_permission_ids([APP_NETWORK_PERMISSION]),
            NetworkEgress::Full
        );
        assert_eq!(
            NetworkEgress::from_permission_ids([APP_NETWORK_INTERNET_PERMISSION]),
            NetworkEgress::Internet
        );
        assert_eq!(
            NetworkEgress::from_permission_ids([APP_NETWORK_LOCAL_PERMISSION]),
            NetworkEgress::Local
        );
        // A scoped permission is stricter and wins over the broad one.
        assert_eq!(
            NetworkEgress::from_permission_ids([
                APP_NETWORK_PERMISSION,
                APP_NETWORK_INTERNET_PERMISSION
            ]),
            NetworkEgress::Internet
        );
        // Two contradictory scopes grant nothing.
        assert_eq!(
            NetworkEgress::from_permission_ids([
                APP_NETWORK_INTERNET_PERMISSION,
                APP_NETWORK_LOCAL_PERMISSION
            ]),
            NetworkEgress::None
        );
    }

    #[test]
    fn wire_names_keep_the_historical_boolean() {
        for mode in [
            NetworkEgress::None,
            NetworkEgress::Internet,
            NetworkEgress::Local,
            NetworkEgress::Full,
        ] {
            assert_eq!(NetworkEgress::parse(mode.as_str()), Some(mode));
        }
        assert_eq!(NetworkEgress::parse("0"), Some(NetworkEgress::None));
        assert_eq!(NetworkEgress::parse("1"), Some(NetworkEgress::Full));
        assert_eq!(NetworkEgress::parse("lan"), None);
    }

    #[test]
    fn reach_helpers_are_consistent() {
        assert!(!NetworkEgress::None.allows_egress());
        assert!(!NetworkEgress::None.allows_private());
        assert!(!NetworkEgress::None.allows_public());
        assert!(NetworkEgress::Internet.allows_public());
        assert!(!NetworkEgress::Internet.allows_private());
        assert!(NetworkEgress::Local.allows_private());
        assert!(!NetworkEgress::Local.allows_public());
        assert!(NetworkEgress::Full.allows_private());
        assert!(NetworkEgress::Full.allows_public());
    }
}
