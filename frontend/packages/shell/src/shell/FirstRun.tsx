import { useEffect, useRef, useState } from "react";
import { Button } from "@rumahl/ui/components";
import { useI18n } from "../i18n";
import { useShellPreferences } from "../preferences/ShellPreferences";
import { useLocation } from "react-router";
import { useShell } from "./ShellContext";

const RESET_EVENT = "rumahl:first-run-reset";

function storageKey(owner: string): string {
  return `rumahl.first-run.v1:${owner}`;
}

function isDone(owner: string): boolean {
  try { return localStorage.getItem(storageKey(owner)) === "done"; } catch { return true; }
}

function markDone(owner: string): void {
  try { localStorage.setItem(storageKey(owner), "done"); } catch { /* per session */ }
}

/**
 * First-run welcome after the device setup or the first sign-in. It is a normal
 * rumahl window over a dimmed desktop, not a separate wizard page: every action
 * opens the real app, and the tour is remembered per account.
 */
export function FirstRun() {
  const { t } = useI18n();
  const { snapshot, open, mode, live } = useShell();
  const preferences = useShellPreferences();
  const location = useLocation();
  // Preferences load after hydration; "snapshot" only marks the server-provided
  // placeholder. Waiting for the real owner keeps the same storage key before
  // and after a reload, and keeps SSR and the first client render identical.
  const ownerId = preferences.preferences?.ownerId;
  const owner = ownerId && ownerId !== "snapshot" ? ownerId : null;
  const demo = Boolean(live?.demo);
  // Keep the last resolved owner: a snapshot refresh can briefly reset the
  // provider between the click and the state update.
  const knownOwner = useRef<string | null>(null);
  if (owner) knownOwner.current = owner;
  const [visible, setVisible] = useState(false);
  // An explicit replay is allowed over a settings page; the automatic first
  // run waits for the desktop so it can never pop over an app the user opened.
  const [forced, setForced] = useState(false);
  const [step, setStep] = useState(1);

  useEffect(() => {
    if (!owner || demo) { setVisible(false); return; }
    setVisible(!isDone(owner));
  }, [owner, demo]);
  useEffect(() => {
    const reset = () => { setStep(1); setForced(true); setVisible(Boolean(owner)); };
    window.addEventListener(RESET_EVENT, reset);
    return () => window.removeEventListener(RESET_EVENT, reset);
  }, [owner]);
  useEffect(() => {
    if (!visible) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") { if (knownOwner.current) markDone(knownOwner.current); setForced(false); setVisible(false); }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [visible, owner]);

  if (!visible) return null;
  if (!forced && location.pathname !== "/") return null;

  const finish = (target?: string) => {
    if (knownOwner.current) markDone(knownOwner.current);
    setForced(false);
    setVisible(false);
    if (target) open(target);
  };
  const labels = [t("firstRun.stepWelcome"), t("firstRun.stepPersonalize"), t("firstRun.stepApps")];
  const role = snapshot.user.role ?? "owner";
  const welcomeTitle = role === "owner" || role === "administrator" ? t("firstRun.welcomeTitle") : t("firstRun.welcomeTitleMember");

  return <div className="first-run" role="dialog" aria-modal="true" aria-labelledby="first-run-title">
    <section className="first-run__window">
      <header className="first-run__titlebar">
        <span className="first-run__mark" aria-hidden="true">r</span>
        <strong>{t("firstRun.title")}</strong>
        <span className="first-run__badge">{t("firstRun.stepOf", { step })}</span>
      </header>
      <div className="first-run__body">
        <ol className="first-run__progress" aria-label={t("firstRun.progress")}>
          {labels.map((label, index) => <li
            key={label}
            data-state={index + 1 < step ? "done" : index + 1 === step ? "current" : "todo"}
          ><span aria-hidden="true" />{label}</li>)}
        </ol>

        {step === 1 ? <section className="first-run__panel">
          <span className="first-run__hero" aria-hidden="true">r</span>
          <h1 id="first-run-title">{welcomeTitle}</h1>
          <p>{t("firstRun.welcomeLead")}</p>
          <dl className="first-run__facts">
            <div><dt>{t("firstRun.account")}</dt><dd>{snapshot.user.displayName}</dd></div>
            <div><dt>{t("firstRun.deviceMode")}</dt><dd>{t(`mode.${mode}`)}</dd></div>
            <div><dt>{t("firstRun.accountRole")}</dt><dd>{t(`admin.role.${role}`)}</dd></div>
          </dl>
        </section> : step === 2 ? <section className="first-run__panel">
          <h1 id="first-run-title">{t("firstRun.personalizeTitle")}</h1>
          <p>{t("firstRun.personalizeLead")}</p>
          <div className="first-run__choices">
            <button type="button" className="first-run__choice" onClick={() => finish("/settings/display")}>
              <strong>{t("firstRun.openDisplay")}</strong>
              <small>{t("firstRun.openDisplayHelp")}</small>
            </button>
            <button type="button" className="first-run__choice" onClick={() => finish("/settings/display/themes")}>
              <strong>{t("firstRun.openThemes")}</strong>
              <small>{t("firstRun.openThemesHelp")}</small>
            </button>
          </div>
        </section> : <section className="first-run__panel">
          <h1 id="first-run-title">{t("firstRun.appsTitle")}</h1>
          <p>{t("firstRun.appsLead")}</p>
          <div className="first-run__choices">
            <button type="button" className="first-run__choice" onClick={() => finish("/app/store")}>
              <strong>{t("firstRun.openStore")}</strong>
              <small>{t("firstRun.openStoreHelp")}</small>
            </button>
            <button type="button" className="first-run__choice" onClick={() => finish("/settings/system")}>
              <strong>{t("firstRun.openUpdates")}</strong>
              <small>{t("firstRun.openUpdatesHelp")}</small>
            </button>
          </div>
        </section>}

        <footer className="first-run__actions">
          <button type="button" className="first-run__skip" onClick={() => finish()}>{t("firstRun.skip")}</button>
          <div className="first-run__buttons">
            {step > 1 ? <Button variant="secondary" onClick={() => setStep(step - 1)}>{t("firstRun.back")}</Button> : null}
            {step < 3
              ? <Button variant="primary" onClick={() => setStep(step + 1)}>{t("firstRun.continue")}</Button>
              : <Button variant="primary" onClick={() => finish()}>{t("firstRun.finish")}</Button>}
          </div>
        </footer>
      </div>
    </section>
  </div>;
}

/** Clears the remembered state and re-opens the welcome window. */
export function replayFirstRun(owner: string): void {
  try { localStorage.removeItem(storageKey(owner)); } catch { /* ignore */ }
  window.dispatchEvent(new Event(RESET_EVENT));
}
