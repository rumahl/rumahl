import type { MessageKey } from "@rumahl/ui/i18n/locales/en";

type Translate = (key: MessageKey) => string;

export interface PermissionInfo {
  labelKey: MessageKey;
  descriptionKey: MessageKey;
  /** Filesystem grants that consent to concrete picked resources. */
  resourceScoped?: boolean;
}

/** OS-owned permissions with user-facing labels and plain-language explanations. */
export const PERMISSION_INFO: Readonly<Record<string, PermissionInfo>> = {
  "com.rumahl.os.network": {
    labelKey: "permissionBridge.name.network",
    descriptionKey: "permissionBridge.desc.network",
  },
  "com.rumahl.os.network.private": {
    labelKey: "permissionBridge.name.networkPrivate",
    descriptionKey: "permissionBridge.desc.networkPrivate",
  },
  "com.rumahl.os.network.internal": {
    labelKey: "permissionBridge.name.networkInternal",
    descriptionKey: "permissionBridge.desc.networkInternal",
  },
  "com.rumahl.os.files": {
    labelKey: "permissionBridge.name.localFiles",
    descriptionKey: "permissionBridge.desc.localFiles",
  },
  "rumahl.files.read": {
    labelKey: "permissionBridge.name.filesRead",
    descriptionKey: "permissionBridge.desc.filesRead",
    resourceScoped: true,
  },
  "rumahl.files.write": {
    labelKey: "permissionBridge.name.filesWrite",
    descriptionKey: "permissionBridge.desc.filesWrite",
    resourceScoped: true,
  },
  "com.rumahl.os.clipboard": {
    labelKey: "permissionBridge.name.clipboard",
    descriptionKey: "permissionBridge.desc.clipboard",
  },
  "com.rumahl.os.notification": {
    labelKey: "permissionBridge.name.notification",
    descriptionKey: "permissionBridge.desc.notification",
  },
  "com.rumahl.os.emergency": {
    labelKey: "permissionBridge.name.emergency",
    descriptionKey: "permissionBridge.desc.emergency",
  },
  "com.rumahl.os.window": {
    labelKey: "permissionBridge.name.window",
    descriptionKey: "permissionBridge.desc.window",
  },
  "com.rumahl.os.info": {
    labelKey: "permissionBridge.name.info",
    descriptionKey: "permissionBridge.desc.info",
  },
  "com.rumahl.os.settings": {
    labelKey: "permissionBridge.name.settings",
    descriptionKey: "permissionBridge.desc.settings",
  },
  "com.rumahl.os.background": {
    labelKey: "permissionBridge.name.background",
    descriptionKey: "permissionBridge.desc.background",
  },
  "com.rumahl.os.theme": {
    labelKey: "permissionBridge.name.theme",
    descriptionKey: "permissionBridge.desc.theme",
  },
  "com.rumahl.os.badge": {
    labelKey: "permissionBridge.name.badge",
    descriptionKey: "permissionBridge.desc.badge",
  },
  "com.rumahl.os.capabilities": {
    labelKey: "permissionBridge.name.capabilities",
    descriptionKey: "permissionBridge.desc.capabilities",
  },
  "com.rumahl.os.warnings": {
    labelKey: "permissionBridge.name.warnings",
    descriptionKey: "permissionBridge.desc.warnings",
  },
  "com.rumahl.os.startup": {
    labelKey: "permissionBridge.name.startup",
    descriptionKey: "permissionBridge.desc.startup",
  },
  "com.rumahl.os.camera": {
    labelKey: "permissionBridge.name.camera",
    descriptionKey: "permissionBridge.desc.camera",
  },
  "com.rumahl.os.microphone": {
    labelKey: "permissionBridge.name.microphone",
    descriptionKey: "permissionBridge.desc.microphone",
  },
  "com.rumahl.os.location": {
    labelKey: "permissionBridge.name.location",
    descriptionKey: "permissionBridge.desc.location",
  },
  "com.rumahl.os.usb": {
    labelKey: "permissionBridge.name.usb",
    descriptionKey: "permissionBridge.desc.usb",
  },
  "com.rumahl.os.bluetooth": {
    labelKey: "permissionBridge.name.bluetooth",
    descriptionKey: "permissionBridge.desc.bluetooth",
  },
  "com.rumahl.os.printing": {
    labelKey: "permissionBridge.name.printing",
    descriptionKey: "permissionBridge.desc.printing",
  },
  "com.rumahl.os.power": {
    labelKey: "permissionBridge.name.power",
    descriptionKey: "permissionBridge.desc.power",
  },
  "com.rumahl.os.accounts": {
    labelKey: "permissionBridge.name.accounts",
    descriptionKey: "permissionBridge.desc.accounts",
  },
};

export function permissionLabel(t: Translate, permission: string): string {
  const info = PERMISSION_INFO[permission];
  if (info) return t(info.labelKey);
  const tail = permission.replace(/^com\.rumahl\.os\./, "").replace(/^rumahl\./, "").replace(/[._-]+/g, " ").trim();
  return tail ? tail[0]!.toLocaleUpperCase() + tail.slice(1) : permission;
}

export function permissionDescription(t: Translate, permission: string): string {
  const info = PERMISSION_INFO[permission];
  return info ? t(info.descriptionKey) : "";
}

export function isResourceScopedPermission(permission: string): boolean {
  return PERMISSION_INFO[permission]?.resourceScoped === true || permission.startsWith("rumahl.files.");
}
