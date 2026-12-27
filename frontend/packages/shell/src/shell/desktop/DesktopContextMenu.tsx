import type { ReactNode } from "react";
import type { ShellApp } from "../../apps/useShellApps";
import { useI18n } from "../../i18n";
import type { DesktopFile } from "../desktop-files";
import type { AppRuntimeStatus } from "../use-app-runtime";
import { ContextMenu, type MenuEntry } from "../../apps/files/ContextMenu";
import {
  FilePlusIcon,
  FolderIcon,
  OpenIcon,
  PencilIcon,
  PlusIcon,
  TrashIcon,
  UploadIcon
} from "../../apps/files/icons";
import {
  CheckIcon,
  DesktopIcon,
  GridIcon,
  PlayIcon,
  RefreshIcon,
  SettingsIcon,
  StopIcon
} from "../../icons";
import "./desktop-menu.css";

export interface DesktopMenuState {
  x: number;
  y: number;
  appId?: string;
  file?: DesktopFile;
  folderId?: string;
}

export interface DesktopContextMenuProps {
  menu: DesktopMenuState | null;
  app?: ShellApp | undefined;
  appSettingsPath?: string | undefined;
  appStatus?: AppRuntimeStatus | undefined;
  folderName?: string | undefined;
  hidden: readonly { id: string; title: string }[];
  widgets: boolean;
  onClose: () => void;
  onOpenFile: (file: DesktopFile) => void;
  onOpen: (appId: string) => void;
  onStartApp?: (() => void) | undefined;
  onStopApp?: (() => void) | undefined;
  onRestartApp?: (() => void) | undefined;
  onOpenAppSettings: (path: string) => void;
  onRemove: (appId: string) => void;
  onRemoveFromFolder?: (() => void) | undefined;
  moveTargets?: readonly { id: string; name: string }[] | undefined;
  onMoveToFolder?: ((folderId: string) => void) | undefined;
  onOpenFolder?: ((folderId: string) => void) | undefined;
  onRenameFolder?: ((folderId: string) => void) | undefined;
  onRemoveFolder?: ((folderId: string) => void) | undefined;
  onNewFolder?: (() => void) | undefined;
  onNewFile?: (() => void) | undefined;
  onNewAppFolder?: (() => void) | undefined;
  onUploadFile?: (() => void) | undefined;
  onRestoreApp: (appId: string) => void;
  onSave: () => void;
  onRestoreLayout: () => void;
  onShowDesktop: () => void;
  onResetLayout: () => void;
  onToggleWidgets: () => void;
  onOpenSettings: () => void;
}

function SectionLabel({ children }: { children: ReactNode }) {
  return <p className="desktop-menu__title">{children}</p>;
}

export function DesktopContextMenu(props: DesktopContextMenuProps) {
  const { t } = useI18n();
  const { menu } = props;
  if (!menu) return null;
  const containerApp = props.app?.runtime === "container" && !!props.app.installationId;
  const running = props.appStatus === "running";
  const statusLabel = running
    ? t("settings.appRuntime.running")
    : props.appStatus === "stopped"
      ? t("settings.appRuntime.stopped")
      : t("settings.appRuntime.unavailable");
  const entries: MenuEntry[] = [];

  if (menu.file) {
    entries.push({ label: t("files.open"), icon: <OpenIcon />, onSelect: () => props.onOpenFile(menu.file!) });
    if (props.moveTargets?.length && props.onMoveToFolder) {
      entries.push("separator", { id: "move-title", node: <SectionLabel>{t("desktop.menu.moveToFolder")}</SectionLabel> });
      for (const target of props.moveTargets) {
        entries.push({
          id: `move-${target.id}`,
          label: target.name,
          icon: <FolderIcon />,
          onSelect: () => props.onMoveToFolder?.(target.id)
        });
      }
    }
  } else if (menu.appId) {
    entries.push({ label: t("desktop.menu.open"), icon: <OpenIcon />, onSelect: () => props.onOpen(menu.appId!) });
    if (props.appSettingsPath) {
      entries.push({
        label: t("launcher.menu.settings"),
        icon: <SettingsIcon />,
        onSelect: () => props.onOpenAppSettings(props.appSettingsPath!)
      });
    }
    if (containerApp) {
      entries.push("separator", {
        id: "server-control",
        node: <div className="desktop-menu__server" data-running={running ? "true" : undefined}>
          <span className="desktop-menu__server-dot" aria-hidden="true" />
          <span className="desktop-menu__server-copy">
            <strong>{props.app?.title ?? t("settings.appRuntime")}</strong>
            <small>{statusLabel}</small>
          </span>
          <button
            type="button"
            role="menuitem"
            className={`desktop-menu__server-action${running ? " is-stop" : ""}`}
            onClick={() => {
              if (running) props.onStopApp?.();
              else props.onStartApp?.();
              props.onClose();
            }}
          >
            {running ? <StopIcon /> : <PlayIcon />}
            <span>{t(running ? "settings.appStop" : "settings.appStart")}</span>
          </button>
        </div>
      });
      entries.push({
        label: t("settings.appRestart"),
        icon: <RefreshIcon />,
        disabled: !running,
        onSelect: () => props.onRestartApp?.()
      });
    }
    if (menu.folderId && props.onRemoveFromFolder) {
      entries.push({
        label: t("launcher.menu.removeFromFolder"),
        icon: <FolderIcon />,
        onSelect: () => props.onRemoveFromFolder?.()
      });
    }
    if (props.moveTargets?.length && props.onMoveToFolder) {
      entries.push("separator", { id: "move-title", node: <SectionLabel>{t("desktop.menu.moveToAppFolder")}</SectionLabel> });
      for (const target of props.moveTargets) {
        entries.push({
          id: `move-${target.id}`,
          label: target.name,
          icon: <FolderIcon />,
          onSelect: () => props.onMoveToFolder?.(target.id)
        });
      }
    }
    entries.push("separator", {
      label: t("desktop.menu.remove"),
      icon: <TrashIcon />,
      danger: true,
      onSelect: () => props.onRemove(menu.appId!)
    });
  } else if (menu.folderId) {
    entries.push(
      { label: t("launcher.menu.openFolder"), icon: <FolderIcon />, onSelect: () => props.onOpenFolder?.(menu.folderId!) },
      { label: t("launcher.menu.renameFolder"), icon: <PencilIcon />, onSelect: () => props.onRenameFolder?.(menu.folderId!) },
      "separator",
      { label: t("launcher.menu.removeFolder"), icon: <TrashIcon />, danger: true, onSelect: () => props.onRemoveFolder?.(menu.folderId!) }
    );
  } else {
    entries.push(
      { label: t("desktop.menu.newAppFolder"), icon: <FolderIcon />, onSelect: () => props.onNewAppFolder?.() },
      { label: t("files.newFolder"), icon: <PlusIcon />, onSelect: () => props.onNewFolder?.() },
      { label: t("files.newFile"), icon: <FilePlusIcon />, onSelect: () => props.onNewFile?.() },
      { label: t("files.upload"), icon: <UploadIcon />, onSelect: () => props.onUploadFile?.() },
      "separator",
      { label: t("desktop.menu.save"), icon: <CheckIcon />, onSelect: () => props.onSave() },
      { label: t("desktop.menu.restore"), icon: <RefreshIcon />, onSelect: () => props.onRestoreLayout() },
      { label: t("desktop.menu.show"), icon: <DesktopIcon />, onSelect: () => props.onShowDesktop() },
      { label: t("desktop.menu.widgets"), icon: <GridIcon />, checked: props.widgets, onSelect: () => props.onToggleWidgets() },
      "separator",
      { label: t("desktop.menu.reset"), icon: <RefreshIcon />, onSelect: () => props.onResetLayout() }
    );
  }

  if (props.hidden.length > 0) {
    entries.push("separator", { id: "hidden-title", node: <SectionLabel>{t("desktop.menu.hidden")}</SectionLabel> });
    for (const app of props.hidden) {
      entries.push({
        id: `restore-${app.id}`,
        label: t("desktop.menu.restoreApp", { title: app.title }),
        icon: <GridIcon />,
        onSelect: () => props.onRestoreApp(app.id)
      });
    }
  }
  entries.push("separator", {
    label: t("desktop.menu.settings"),
    icon: <SettingsIcon />,
    onSelect: () => props.onOpenSettings()
  });

  return <ContextMenu
    x={menu.x}
    y={menu.y}
    items={entries}
    onClose={props.onClose}
    label={t("desktop.menu.label")}
  />;
}
