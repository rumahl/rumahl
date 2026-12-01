import { useEffect, useRef, useState } from "react";
import { Button } from "@rumahl/ui/components";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import { SettingsHeading } from "../components/SettingsHeading";
import { WifiSettings } from "./WifiSettings";
import {
  fetchNetwork,
  saveNetwork,
  validateDraft,
  type NetworkMode,
  type NetworkState
} from "../apps/network-client";

function splitDns(value: string): string[] {
  return value.split(/[\s,]+/).map((item) => item.trim()).filter(Boolean).slice(0, 3);
}

export function NetworkSettingsPage() {
  const { t } = useI18n();
  const { live } = useShell();
  const [state, setState] = useState<NetworkState | null>(null);
  const [mode, setMode] = useState<NetworkMode>("dhcp");
  const [device, setDevice] = useState("");
  const [address, setAddress] = useState("");
  const [gateway, setGateway] = useState("");
  const [dns, setDns] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [busy, setBusy] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const apply = (value: NetworkState) => {
    setState(value);
    if (!value.config) return;
    setMode(value.config.mode);
    setDevice(value.config.interface);
    setAddress(value.config.address ?? "");
    setGateway(value.config.gateway ?? "");
    setDns(value.config.dns.join(", "));
  };

  useEffect(() => {
    if (!live) return;
    let cancelled = false;
    const controller = new AbortController();
    fetchNetwork(live.request, controller.signal)
      .then((value) => { if (!cancelled) apply(value); })
      .catch(() => { if (!cancelled) setState(null); });
    return () => {
      cancelled = true;
      controller.abort();
      if (timer.current) clearTimeout(timer.current);
    };
  }, [live]);

  const message = (code: string | null): string => {
    switch (code) {
      case "invalid-address": return t("network.error.address");
      case "invalid-gateway": return t("network.error.gateway");
      case "gateway-outside-subnet": return t("network.error.subnet");
      case "invalid-dns": return t("network.error.dns");
      case "invalid-interface":
      case "unknown-interface": return t("network.error.interface");
      case "apply-failed": return t("network.error.apply");
      case "unavailable": return t("network.error.unavailable");
      default: return t("network.error.generic");
    }
  };

  const submit = async () => {
    if (!live) return;
    const draft = {
      interface: device,
      mode,
      ...(mode === "static" ? { address: address.trim(), gateway: gateway.trim(), dns: splitDns(dns) } : {})
    };
    const invalid = validateDraft(draft);
    if (invalid) { setError(invalid); setSaved(false); return; }
    setBusy(true);
    setError(null);
    setSaved(false);
    try {
      const next = await saveNetwork(live.request, draft, new AbortController().signal);
      apply(next);
      setSaved(true);
      if (timer.current) clearTimeout(timer.current);
      // The interface may move to a new address; refresh the observed state
      // after networkd applied it without dropping the current page.
      timer.current = setTimeout(() => {
        fetchNetwork(live.request, new AbortController().signal)
          .then((value) => setState(value))
          .catch(() => { /* keep the last known state */ });
      }, 5000);
    } catch (failure) {
      const code = failure instanceof Error && "code" in failure ? String((failure as { code: unknown }).code) : "generic";
      setError(code);
    } finally {
      setBusy(false);
    }
  };

  const observedMode = state?.observed.mode ?? "none";
  const readOnly = state !== null && !state.administrator;

  return <section className="display-settings">
    <SettingsHeading title={t("network.title")} help={t("network.help")} back="/settings/system" />

    {state === null ? <p className="settings-footnote">{t("network.loading")}</p> : <>
      <h3 className="section-title">{t("network.status")}</h3>
        <div className="settings-group">
          <div className="setting setting--value">
            <div className="copy"><strong>{t("network.connection")}</strong></div>
            <div className="visual"><span>{t(`network.mode.${observedMode}`)}</span></div>
          </div>
          <div className="setting setting--value">
            <div className="copy"><strong>{t("network.addresses")}</strong></div>
            <div className="visual">
              {state.observed.addresses.length
                ? <ul className="network-addresses">{state.observed.addresses.map((item) => <li key={item}><code>{item}</code></li>)}</ul>
                : <span>{t("network.noAddress")}</span>}
            </div>
          </div>
          {state.observed.gateway ? <div className="setting setting--value">
            <div className="copy"><strong>{t("network.gateway")}</strong></div>
            <div className="visual"><code>{state.observed.gateway}</code></div>
          </div> : null}
          {state.observed.dns.length ? <div className="setting setting--value">
            <div className="copy"><strong>DNS</strong></div>
            <div className="visual"><code>{state.observed.dns.join(", ")}</code></div>
          </div> : null}
        </div>

      {!state.available ? <div className="settings-group">
        <div className="setting">
          <div className="copy"><strong>{t("network.unavailable")}</strong><p>{t("network.unavailableHelp")}</p></div>
        </div>
      </div> : <>
        <h3 className="section-title">{t("network.configuration")}</h3>
        {readOnly ? <p className="settings-footnote">{t("network.readOnly")}</p> : <div className="settings-group">
          <div className="setting">
            <div className="copy"><strong>{t("network.modeTitle")}</strong><p>{t("network.modeHelp")}</p></div>
            <div className="visual network-modes" role="radiogroup" aria-label={t("network.modeTitle")}>
              {(["dhcp", "static"] as const).map((value) => <button
                key={value}
                type="button"
                role="radio"
                aria-checked={mode === value}
                className="network-mode"
                data-selected={mode === value || undefined}
                disabled={busy}
                onClick={() => { setMode(value); setError(null); setSaved(false); }}
              >{t(`network.choice.${value}`)}</button>)}
            </div>
          </div>

          {mode === "static" ? <>
            <div className="setting setting--value">
              <div className="copy"><strong>{t("network.interface")}</strong></div>
              <div className="visual">
                {state.interfaces.length > 1
                  ? <select aria-label={t("network.interface")} value={device} disabled={busy} onChange={(event) => setDevice(event.target.value)}>
                    {state.interfaces.map((item) => <option key={item} value={item}>{item}</option>)}
                  </select>
                  : <code>{device || t("network.unavailableValue")}</code>}
              </div>
            </div>
            <div className="network-fields">
              <label className="network-field">
                <span>{t("network.field.address")}</span>
                <input className="rumahl-input" value={address} disabled={busy} placeholder="192.168.1.50/24" onChange={(event) => setAddress(event.target.value)} />
                <small>{t("network.field.addressHint")}</small>
              </label>
              <label className="network-field">
                <span>{t("network.field.gateway")}</span>
                <input className="rumahl-input" value={gateway} disabled={busy} placeholder="192.168.1.1" onChange={(event) => setGateway(event.target.value)} />
                <small>{t("network.field.gatewayHint")}</small>
              </label>
              <label className="network-field">
                <span>{t("network.field.dns")}</span>
                <input className="rumahl-input" value={dns} disabled={busy} placeholder="1.1.1.1, 9.9.9.9" onChange={(event) => setDns(event.target.value)} />
                <small>{t("network.field.dnsHint")}</small>
              </label>
            </div>
          </> : null}

          <div className="setting">
            <div className="copy">
              <strong>{t("network.apply")}</strong>
              <p>{saved ? t("network.saved") : t("network.applyHelp")}</p>
            </div>
            <div className="visual">
              <Button variant="primary" loading={busy} onClick={() => void submit()}>{t("network.save")}</Button>
            </div>
          </div>
          {error ? <div className="setting"><div className="copy"><p className="settings-footnote" role="alert">{message(error)}</p></div></div> : null}
        </div>}
      </>}
      <WifiSettings />
    </>}
  </section>;
}
