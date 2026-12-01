import { useEffect, useState } from "react";
import { Button } from "@rumahl/ui/components";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import {
  connectWifi,
  disconnectWifi,
  fetchWifi,
  type WifiNetwork,
  type WifiState
} from "../apps/network-wifi-client";

/** Wi-Fi is optional hardware: the section only appears when the platform
 *  reports a wireless interface, so Ethernet-only devices stay unchanged. */
export function WifiSettings() {
  const { t } = useI18n();
  const { live } = useShell();
  const [state, setState] = useState<WifiState | null>(null);
  const [busy, setBusy] = useState(false);
  const [scanning, setScanning] = useState(false);
  const [choice, setChoice] = useState<WifiNetwork | null>(null);
  const [secret, setSecret] = useState("");
  const [error, setError] = useState<string | null>(null);

  const apply = (value: WifiState) => {
    setState(value);
    if (value.connected) {
      setChoice(null);
      setSecret("");
    }
  };

  useEffect(() => {
    if (!live) return;
    const controller = new AbortController();
    fetchWifi(live.request, controller.signal)
      .then((value) => apply(value))
      .catch(() => { /* no broker, no Wi-Fi section */ });
    return () => controller.abort();
  }, [live]);

  if (!live || !state?.available) return null;
  const readOnly = !state.administrator;

  const run = async (action: () => Promise<WifiState>, scanningState = false) => {
    setBusy(true);
    if (scanningState) setScanning(true);
    setError(null);
    try {
      apply(await action());
    } catch (failure) {
      const code = failure instanceof Error && "code" in failure
        ? String((failure as { code: unknown }).code)
        : "generic";
      setError(code);
    } finally {
      setBusy(false);
      setScanning(false);
    }
  };

  const scan = () => {
    if (!live) return;
    void run(() => fetchWifi(live.request, new AbortController().signal, true), true);
  };

  const connect = (network: WifiNetwork, passphrase: string) => {
    if (!live) return;
    void run(() => connectWifi(live.request, network.ssid, passphrase, new AbortController().signal));
  };

  const choose = (network: WifiNetwork) => {
    if (readOnly || busy) return;
    setError(null);
    if (network.security === "open") {
      connect(network, "");
      return;
    }
    setChoice(network);
    setSecret("");
  };

  const message = (code: string | null): string | null => {
    switch (code) {
      case null: return null;
      case "invalid-ssid":
      case "invalid-passphrase":
      case "invalid-request": return t("wifi.error.input");
      case "wifi-timeout": return t("wifi.error.timeout");
      case "wifi-connect-failed":
      case "wifi-auth-failed": return t("wifi.error.auth");
      case "unavailable": return t("wifi.error.unavailable");
      default: return t("wifi.error.generic");
    }
  };

  return <>
    <h3 className="section-title">{t("wifi.title")}</h3>
    <div className="settings-group">
      <div className="setting">
        <div className="copy">
          <strong>{t("wifi.connection")}</strong>
          <p>{state.connected ? t("wifi.connected", { ssid: state.connected }) : t("wifi.notConnected")}</p>
        </div>
        <div className="visual wifi-actions">
          <Button variant="secondary" loading={scanning} disabled={busy || readOnly} onClick={() => scan()}>
            {t("wifi.scan")}
          </Button>
          {state.connected ? <Button
            variant="secondary"
            disabled={busy || readOnly}
            onClick={() => { if (live) void run(() => disconnectWifi(live.request, new AbortController().signal)); }}
          >{t("wifi.disconnect")}</Button> : null}
        </div>
      </div>

      {readOnly ? <p className="settings-footnote">{t("wifi.readOnly")}</p> : null}

      {state.networks.length ? <ul className="wifi-networks">
        {state.networks.map((network) => <li key={network.ssid}>
          <button
            type="button"
            className="wifi-network"
            data-connected={network.connected || undefined}
            aria-label={network.ssid}
            disabled={busy || readOnly}
            onClick={() => choose(network)}
          >
            <span className="wifi-network__name">{network.ssid}</span>
            <span className="wifi-network__meta">
              {network.security === "open" ? t("wifi.open") : network.security}
              {network.connected ? ` · ${t("wifi.connectedShort")}` : ""}
            </span>
            <span className="wifi-network__signal" aria-hidden="true">{signalBars(network.signal)}</span>
          </button>
        </li>)}
      </ul> : <p className="settings-footnote">{scanning ? t("wifi.scanning") : t("wifi.empty")}</p>}

      {choice ? <div className="wifi-connect">
        <label className="network-field">
          <span>{t("wifi.password", { ssid: choice.ssid })}</span>
          <input
            className="rumahl-input"
            type="password"
            autoComplete="current-password"
            maxLength={63}
            value={secret}
            disabled={busy}
            onChange={(event) => setSecret(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter" && secret.length >= 8) connect(choice, secret);
            }}
          />
          <small>{t("wifi.passwordHint")}</small>
        </label>
        <div className="wifi-connect__actions">
          <Button
            variant="primary"
            loading={busy}
            disabled={secret.length < 8}
            onClick={() => connect(choice, secret)}
          >{t("wifi.connect")}</Button>
          <Button variant="secondary" disabled={busy} onClick={() => { setChoice(null); setSecret(""); }}>
            {t("wifi.cancel")}
          </Button>
        </div>
      </div> : null}

      {error ? <div className="setting"><div className="copy"><p className="settings-footnote" role="alert">{message(error)}</p></div></div> : null}
    </div>
  </>;
}

function signalBars(signal: number): string {
  if (signal >= 75) return "▂▄▆█";
  if (signal >= 50) return "▂▄▆";
  if (signal >= 25) return "▂▄";
  return "▂";
}
