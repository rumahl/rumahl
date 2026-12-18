//! The permission catalog for the OS-owned `rumahl.` namespace.
//!
//! Third-party apps may freely request permissions in their own publisher
//! namespace (`com.example.…`). Permission ids owned by the OS itself are a
//! contract between app, shell and platform: an app can only request the ids
//! this catalog defines, in the scopes the platform actually honors. Anything
//! else is rejected at manifest validation, long before a grant could exist.

use super::{PermissionRequest, PermissionScope};

/// Prefix of the filesystem permission family.
pub const FILES_PERMISSION_PREFIX: &str = "rumahl.files.";
/// Read access to user-selected personal files.
pub const FILES_READ_PERMISSION: &str = "rumahl.files.read";
/// Write access to user-selected personal files.
pub const FILES_WRITE_PERMISSION: &str = "rumahl.files.write";
/// Access to the user's clipboard through the OS bridge.
pub const CLIPBOARD_PERMISSION: &str = "com.rumahl.os.clipboard";
/// Allows a streamed/runtime app to keep running after its last window closes
/// so background sync and notification work can continue.
pub const BACKGROUND_PERMISSION: &str = "com.rumahl.os.background";
/// Full public network access (internet hosts and public addresses).
pub const NETWORK_PERMISSION: &str = "com.rumahl.os.network";
/// Access to private network addresses (RFC 1918, ULA, carrier-grade NAT).
pub const NETWORK_PRIVATE_PERMISSION: &str = "com.rumahl.os.network.private";
/// Access to internal/loopback services running on this device.
pub const NETWORK_INTERNAL_PERMISSION: &str = "com.rumahl.os.network.internal";
/// Access to local files chosen by the user on this device.
pub const LOCAL_FILES_PERMISSION: &str = "com.rumahl.os.files";
/// Control the app's own window.
pub const WINDOW_PERMISSION: &str = "com.rumahl.os.window";
/// Read basic app, account and OS information for the app frame.
pub const INFO_PERMISSION: &str = "com.rumahl.os.info";
/// Send OS notifications on the user's behalf.
pub const NOTIFICATION_PERMISSION: &str = "com.rumahl.os.notification";
/// Read and write the app's own manifest settings.
pub const SETTINGS_PERMISSION: &str = "com.rumahl.os.settings";
/// Read the active shell theme palette.
pub const THEME_PERMISSION: &str = "com.rumahl.os.theme";
/// Set the app icon badge counter.
pub const BADGE_PERMISSION: &str = "com.rumahl.os.badge";
/// Invoke capabilities provided by other installed apps.
pub const CAPABILITIES_PERMISSION: &str = "com.rumahl.os.capabilities";
/// Publish weather warnings as a warning source.
pub const WARNINGS_PERMISSION: &str = "com.rumahl.os.warnings";
/// Send urgent emergency notifications that stay visible.
pub const EMERGENCY_PERMISSION: &str = "com.rumahl.os.emergency";
/// Start automatically when rumahl OS starts.
pub const STARTUP_PERMISSION: &str = "com.rumahl.os.startup";
/// Use the device camera.
pub const CAMERA_PERMISSION: &str = "com.rumahl.os.camera";
/// Use the device microphone.
pub const MICROPHONE_PERMISSION: &str = "com.rumahl.os.microphone";
/// Use approximate device location.
pub const LOCATION_PERMISSION: &str = "com.rumahl.os.location";
/// Access USB devices.
pub const USB_PERMISSION: &str = "com.rumahl.os.usb";
/// Access Bluetooth devices.
pub const BLUETOOTH_PERMISSION: &str = "com.rumahl.os.bluetooth";
/// Print documents through OS printers.
pub const PRINTING_PERMISSION: &str = "com.rumahl.os.printing";
/// Prevent the device from sleeping while the app is active.
pub const POWER_PERMISSION: &str = "com.rumahl.os.power";
/// Use the signed-in rumahl account for sign-in flows.
pub const ACCOUNTS_PERMISSION: &str = "com.rumahl.os.accounts";

/// A permission the OS itself defines, with the scopes grants may use.
pub struct OsPermission {
    id: &'static str,
    allowed_scopes: &'static [PermissionScope],
}

impl OsPermission {
    pub const fn id(&self) -> &'static str {
        self.id
    }

    pub const fn allowed_scopes(&self) -> &'static [PermissionScope] {
        self.allowed_scopes
    }

    fn allows_scope(&self, scope: PermissionScope) -> bool {
        self.allowed_scopes.contains(&scope)
    }
}

const USER_SCOPES: &[PermissionScope] = &[
    PermissionScope::UserOwn,
    PermissionScope::UserSelected,
    PermissionScope::Explicit,
];
const APP_SCOPES: &[PermissionScope] = &[
    PermissionScope::AppPrivate,
    PermissionScope::UserOwn,
    PermissionScope::UserSelected,
    PermissionScope::Explicit,
];

const READ: OsPermission = OsPermission {
    id: FILES_READ_PERMISSION,
    // Filesystem access is only ever granted for files the user picked.
    // `Explicit` scopes the grant to concrete resource keys; `UserSelected`
    // covers the picker-driven flow where the choice is the resource list.
    allowed_scopes: &[PermissionScope::UserSelected, PermissionScope::Explicit],
};

const WRITE: OsPermission = OsPermission {
    id: FILES_WRITE_PERMISSION,
    allowed_scopes: &[PermissionScope::UserSelected, PermissionScope::Explicit],
};

const PERMISSIONS: &[OsPermission] = &[
    READ,
    WRITE,
    OsPermission {
        id: CLIPBOARD_PERMISSION,
        allowed_scopes: &[
            PermissionScope::UserOwn,
            PermissionScope::UserSelected,
            PermissionScope::Explicit,
        ],
    },
    OsPermission {
        id: BACKGROUND_PERMISSION,
        allowed_scopes: APP_SCOPES,
    },
    OsPermission {
        id: NETWORK_PERMISSION,
        allowed_scopes: APP_SCOPES,
    },
    OsPermission {
        id: NETWORK_PRIVATE_PERMISSION,
        allowed_scopes: APP_SCOPES,
    },
    OsPermission {
        id: NETWORK_INTERNAL_PERMISSION,
        allowed_scopes: APP_SCOPES,
    },
    OsPermission {
        id: LOCAL_FILES_PERMISSION,
        allowed_scopes: USER_SCOPES,
    },
    OsPermission {
        id: WINDOW_PERMISSION,
        allowed_scopes: APP_SCOPES,
    },
    OsPermission {
        id: INFO_PERMISSION,
        allowed_scopes: APP_SCOPES,
    },
    OsPermission {
        id: NOTIFICATION_PERMISSION,
        allowed_scopes: APP_SCOPES,
    },
    OsPermission {
        id: SETTINGS_PERMISSION,
        allowed_scopes: APP_SCOPES,
    },
    OsPermission {
        id: THEME_PERMISSION,
        allowed_scopes: APP_SCOPES,
    },
    OsPermission {
        id: BADGE_PERMISSION,
        allowed_scopes: APP_SCOPES,
    },
    OsPermission {
        id: CAPABILITIES_PERMISSION,
        allowed_scopes: APP_SCOPES,
    },
    OsPermission {
        id: WARNINGS_PERMISSION,
        allowed_scopes: USER_SCOPES,
    },
    OsPermission {
        id: EMERGENCY_PERMISSION,
        allowed_scopes: USER_SCOPES,
    },
    OsPermission {
        id: STARTUP_PERMISSION,
        allowed_scopes: USER_SCOPES,
    },
    OsPermission {
        id: CAMERA_PERMISSION,
        allowed_scopes: USER_SCOPES,
    },
    OsPermission {
        id: MICROPHONE_PERMISSION,
        allowed_scopes: USER_SCOPES,
    },
    OsPermission {
        id: LOCATION_PERMISSION,
        allowed_scopes: USER_SCOPES,
    },
    OsPermission {
        id: USB_PERMISSION,
        allowed_scopes: USER_SCOPES,
    },
    OsPermission {
        id: BLUETOOTH_PERMISSION,
        allowed_scopes: USER_SCOPES,
    },
    OsPermission {
        id: PRINTING_PERMISSION,
        allowed_scopes: USER_SCOPES,
    },
    OsPermission {
        id: POWER_PERMISSION,
        allowed_scopes: USER_SCOPES,
    },
    OsPermission {
        id: ACCOUNTS_PERMISSION,
        allowed_scopes: USER_SCOPES,
    },
];

/// Every OS-owned permission id the platform honors.
pub fn os_permission_catalog() -> &'static [OsPermission] {
    PERMISSIONS
}

/// Looks up an OS-owned permission id.
pub fn os_permission(id: &str) -> Option<&'static OsPermission> {
    os_permission_catalog()
        .iter()
        .find(|permission| permission.id() == id)
}

/// True when the permission id belongs to the OS-owned files family and must
/// therefore be validated against the catalog.
pub fn is_files_permission(id: &str) -> bool {
    id.starts_with(FILES_PERMISSION_PREFIX)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OsPermissionCatalogError {
    UnknownPermission {
        permission: String,
    },
    ScopeNotAllowed {
        permission: String,
        scope: PermissionScope,
    },
}

/// Validates a manifest's permission request against the OS catalog.
///
/// Unknown OS-owned ids and unsupported scopes are rejected; permissions
/// outside the OS namespaces pass through untouched.
pub fn os_permission_catalog_validate(
    request: &PermissionRequest,
) -> Result<(), OsPermissionCatalogError> {
    let permission = request.permission().as_str();

    let Some(definition) = os_permission(permission) else {
        if is_files_permission(permission) {
            return Err(OsPermissionCatalogError::UnknownPermission {
                permission: permission.to_owned(),
            });
        }
        return Ok(());
    };

    if !definition.allows_scope(request.requested_scope()) {
        return Err(OsPermissionCatalogError::ScopeNotAllowed {
            permission: permission.to_owned(),
            scope: request.requested_scope(),
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::PermissionId;

    fn request(permission: &str, scope: PermissionScope) -> PermissionRequest {
        PermissionRequest::new(PermissionId::parse(permission).unwrap(), scope, false, None)
    }

    #[test]
    fn files_permissions_accept_user_selected_and_explicit() {
        for id in [FILES_READ_PERMISSION, FILES_WRITE_PERMISSION] {
            for scope in [PermissionScope::UserSelected, PermissionScope::Explicit] {
                assert!(os_permission_catalog_validate(&request(id, scope)).is_ok());
            }
        }
    }

    #[test]
    fn files_permissions_reject_other_scopes() {
        for scope in [
            PermissionScope::AppPrivate,
            PermissionScope::UserOwn,
            PermissionScope::FamilyShared,
            PermissionScope::System,
        ] {
            assert_eq!(
                os_permission_catalog_validate(&request(FILES_READ_PERMISSION, scope)),
                Err(OsPermissionCatalogError::ScopeNotAllowed {
                    permission: FILES_READ_PERMISSION.to_owned(),
                    scope,
                })
            );
        }
    }

    #[test]
    fn unknown_files_permission_is_rejected() {
        assert_eq!(
            os_permission_catalog_validate(&request(
                "rumahl.files.delete",
                PermissionScope::Explicit
            )),
            Err(OsPermissionCatalogError::UnknownPermission {
                permission: "rumahl.files.delete".to_owned()
            })
        );
    }

    #[test]
    fn third_party_permissions_are_untouched() {
        assert!(
            os_permission_catalog_validate(&request(
                "com.rumahl.notes.export",
                PermissionScope::UserOwn
            ))
            .is_ok()
        );
        assert!(
            os_permission_catalog_validate(&request(
                "rumahl.apps.launch",
                PermissionScope::UserOwn
            ))
            .is_ok()
        );
    }
}
