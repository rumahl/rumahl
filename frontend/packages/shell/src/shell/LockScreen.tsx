import { useEffect, useState } from "react";
import { Button } from "@rumahl/ui/components";
import { useI18n } from "../i18n";
import { useClock } from "./clock";
import { useShell } from "./ShellContext";
import { flushSessionSnapshot } from "./session-snapshot";
import { unlockSession } from "./lock";

/**
 * Session lock. The server session stays valid; unlocking checks the password
 * again and the attempt is audited. Signing out uses the same snapshot flush as
 * the menu bar so staged work is not lost.
 */
export function LockScreen() {
  const { t, locale } = useI18n();
  const { snapshot, live } = useShell();
  const now = useClock(1000);
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setPassword("");
    setError(null);
  }, []);

  const unlock = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!live || busy) return;
    if (!password) { setError(t("lock.empty")); return; }
    setBusy(true);
    setError(null);
    try {
      const response = await live.request("/api/v1/shell/reauthenticate", {
        method: "POST",
        credentials: "same-origin",
        headers: { "Content-Type": "application/json", Accept: "application/json" },
        body: JSON.stringify({ password })
      });
      if (response.ok) {
        setPassword("");
        unlockSession();
        return;
      }
      setPassword("");
      setError(response.status === 403 ? t("lock.wrong") : t("lock.unavailable"));
    } catch {
      setPassword("");
      setError(t("lock.unavailable"));
    } finally {
      setBusy(false);
    }
  };

  const signOut = async () => {
    unlockSession();
    try { await flushSessionSnapshot(); } catch { /* best effort */ }
    const form = document.createElement("form");
    form.method = "post";
    form.action = "/logout";
    document.body.append(form);
    form.submit();
  };

  return <div className="lock-screen" role="dialog" aria-modal="true" aria-labelledby="lock-title">
    <div className="lock-screen__clock" aria-hidden="true">
      <time>{now ? new Intl.DateTimeFormat(locale, { hour: "2-digit", minute: "2-digit" }).format(now) : "--:--"}</time>
      <span>{now ? new Intl.DateTimeFormat(locale, { weekday: "long", day: "numeric", month: "long" }).format(now) : ""}</span>
    </div>
    <form className="lock-screen__card" onSubmit={(event) => void unlock(event)}>
      <span className="lock-screen__avatar" aria-hidden="true">{snapshot.user.displayName.slice(0, 1).toUpperCase()}</span>
      <h1 id="lock-title">{snapshot.user.displayName}</h1>
      <p>{t("lock.hint")}</p>
      <label className="lock-screen__field">
        <span className="visually-hidden">{t("lock.password")}</span>
        <input
          className="rumahl-input"
          type="password"
          name="password"
          autoComplete="current-password"
          autoFocus
          maxLength={1024}
          disabled={busy}
          placeholder={t("lock.password")}
          value={password}
          onChange={(event) => { setPassword(event.target.value); setError(null); }}
          aria-invalid={error ? true : undefined}
        />
      </label>
      {error ? <p className="lock-screen__error" role="alert">{error}</p> : null}
      <Button type="submit" variant="primary" loading={busy} disabled={busy}>{t("lock.unlock")}</Button>
      <button type="button" className="lock-screen__signout" onClick={() => void signOut()}>{t("lock.signOut")}</button>
    </form>
  </div>;
}
