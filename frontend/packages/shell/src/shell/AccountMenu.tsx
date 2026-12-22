import { useCallback, useEffect, useRef, useState, type KeyboardEvent } from "react";
import { RumahlDialog, RumahlTooltip } from "@rumahl/ui/components";
import { featureReady, useFeatures } from "../features/ShellFeatures";
import { EditIcon, RefreshIcon, SettingsIcon, UserIcon } from "../icons";
import { ProfileImage, useAccount } from "../preferences/AccountProfile";
import { useI18n } from "../i18n";
import { MenuDropdown } from "./MenuDropdown";
import { useShell } from "./ShellContext";
import { flushSessionSnapshot } from "./session-snapshot";

export function SessionForm() {
  const signingOut = useRef(false);
  const features = useFeatures();
  return <form action="/logout" id="rumahl-sign-out" method="post" hidden onSubmit={event => {
    event.preventDefault();
    if (signingOut.current || !featureReady(features["session.signOut"])) return;
    signingOut.current = true;
    const form = event.currentTarget;
    const timeout = new Promise(resolve => window.setTimeout(resolve, 600));
    void Promise.race([flushSessionSnapshot(), timeout]).finally(() => form.submit());
  }} />;
}

export function AccountMenu({ className, expanded, onChange, align = "right" }: {
  className?: string | undefined;
  align?: "left" | "right";
  expanded?: boolean;
  onChange?: (open: boolean) => void;
}) {
  const { snapshot, open } = useShell();
  const { t } = useI18n();
  const available = featureReady(useFeatures()["session.signOut"]);
  const [visible, setVisible] = useState(false);
  const [switching, setSwitching] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  // Focus after the portal is mounted, once the outside-click guard knows the panel.
  const attachPanel = useCallback((element: HTMLDivElement | null) => {
    panel.current = element;
    element?.querySelector("button")?.focus({ preventScroll: true });
  }, []);
  const active = expanded ?? visible;
  const toggle = onChange ?? setVisible;
  const name = snapshot.user.displayName;
  const account = useAccount();

  useEffect(() => {
    if (!active) return;
    const outside = (event: Event) => {
      const target = event.target as Node;
      if (!trigger.current?.contains(target) && !panel.current?.contains(target)) toggle(false);
    };
    const escape = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape") { toggle(false); trigger.current?.focus(); }
    };
    document.addEventListener("pointerdown", outside);
    document.addEventListener("focusin", outside);
    window.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("pointerdown", outside);
      document.removeEventListener("focusin", outside);
      window.removeEventListener("keydown", escape);
    };
  }, [active, toggle]);

  function navigate(event: KeyboardEvent<HTMLDivElement>) {
    const buttons = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>("button:enabled"));
    const index = buttons.findIndex(button => button === document.activeElement);
    const next = { ArrowDown: index + 1, ArrowUp: index - 1, Home: 0, End: buttons.length - 1 }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    buttons[(next + buttons.length) % buttons.length]?.focus();
  }

  return <>
    <RumahlTooltip content={t("profile.open")}>
      <button ref={trigger} className={className} type="button" aria-label={t("profile.open")}
        aria-haspopup="menu" aria-expanded={active} onClick={() => toggle(!active)}
        onKeyDown={event => { if (event.key === "ArrowDown") { event.preventDefault(); toggle(true); } }}>
        <ProfileImage />
      </button>
    </RumahlTooltip>
    <MenuDropdown anchor={trigger} open={active} align={align} className="menubar__dropdown menubar__dropdown--account">
      <div ref={attachPanel} onKeyDown={navigate}>
        <div className="account-menu__header">
          <span className="control-center__avatar" aria-hidden="true"><ProfileImage /></span>
          <strong>{name}</strong>
        </div>
        {account?.canEdit && <button type="button" role="menuitem" onClick={() => {
          toggle(false);
          trigger.current?.focus();
          account.changePicture();
        }}>
          <EditIcon />{t("profile.changeAvatar")}
        </button>}
        <button type="button" role="menuitem" onClick={() => { toggle(false); open("/settings/account"); }}>
          <UserIcon />{t("settings.account")}
        </button>
        <button type="button" role="menuitem" onClick={() => { toggle(false); open("/settings"); }}>
          <SettingsIcon />{t("nav.settings")}
        </button>
        <div className="menubar__separator" role="separator" />
        <button type="button" role="menuitem" disabled={!available} onClick={() => { toggle(false); setSwitching(true); }}>
          <RefreshIcon />{t("profile.switchUser")}
        </button>
        <button type="submit" role="menuitem" form="rumahl-sign-out" disabled={!available}>
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M10 4H5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h5m5-13 5 5-5 5M9 12h11" /></svg>
          {t("session.signOut")}
        </button>
        {!available ? <p className="account-menu__hint">{t("features.demoUnavailable")}</p> : null}
      </div>
    </MenuDropdown>
    <RumahlDialog open={switching} onClose={() => { setSwitching(false); trigger.current?.focus(); }}
      title={t("profile.switchUser")} description={t("profile.switchHelp")} application="rumahl OS"
      confirmLabel={t("profile.switchUser")} cancelLabel={t("files.cancel")}
      onConfirm={() => { setSwitching(false); document.querySelector<HTMLFormElement>("#rumahl-sign-out")?.requestSubmit(); }} />
  </>;
}
