import { RumahlInput, RumahlSwitch } from "@rumahl/ui/components";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { Button } from "../components/Button";
import { RumahlButtonGroup } from "../components/RumahlButtonGroup";
import { PulseIcon } from "../icons";
import { SettingsHeading } from "../components/SettingsHeading";
import { useI18n } from "../i18n";
import type { MessageKey } from "../i18n/locales/en";
import { useOptionalOsModePolicy } from "../preferences/OsMode";
import { useShell } from "../shell/ShellContext";
import type { ShellRequest } from "../snapshot-client";
import {
  applyWebSettings,
  applyWifiNetwork,
  applyWiredNetwork,
  fetchNetworkSettings,
  fetchWebSettings,
  forgetWifiNetwork,
  NetworkSettingsError,
  runSystemNetworkTest,
  useSystemInfo,
  type NetworkSettings,
  type WebSettings,
  type NetworkTestResult,
  type NetworkInterface,
  type WiredNetworkSetting
} from "../system-info";
import { isAdministrator } from "./AdminSettings";
import { CopyDetails, InfoRow, ModeDetails, OverviewRows, formatBytes, primaryNetworkAdapter } from "./system-settings-parts";

const CHECK_LABELS: Record<string, MessageKey> = {
  gateway: "settings.system.check.gateway",
  "dns-server": "settings.system.check.dns",
  resolver: "settings.system.check.resolver",
  internet: "settings.system.check.internet"
};

const ADAPTER_KIND_LABELS: Record<string, MessageKey> = {
  wifi: "settings.system.adapterType.wifi",
  ethernet: "settings.system.adapterType.ethernet",
  virtual: "settings.system.adapterType.virtual",
  network: "settings.system.adapterType.network"
};

function isIpv4(value: string): boolean {
  const parts = value.split(".");
  return parts.length === 4 && parts.every((part) => /^\d{1,3}$/.test(part) && Number(part) <= 255 && String(Number(part)) === part);
}

function isUsableIpv4(value: string): boolean {
  if (!isIpv4(value)) return false;
  const first = Number(value.split(".")[0]);
  return first !== 0 && first !== 127 && first < 224 && value !== "255.255.255.255";
}

function isIpAddress(value: string): boolean {
  if (isIpv4(value)) return true;
  return value.includes(":") && value.length <= 45 && /^[0-9a-fA-F:.]+$/.test(value);
}

function errorMessageKey(failure: unknown, fallback: MessageKey): MessageKey {
  if (failure instanceof NetworkSettingsError) {
    if (failure.status === 403) return "settings.network.adminRequired";
    if (failure.code === "network-config-unavailable") return "settings.network.unavailable";
  }
  return fallback;
}

function adapterState(adapter: NetworkInterface): { label: MessageKey; dataState: "up" | "down" | "unknown" } {
  const state = adapter.state.toLowerCase();
  if (state === "up") return { label: "settings.system.interfaceUp", dataState: "up" };
  if (["down", "lowerlayerdown", "notpresent", "dormant"].includes(state)) {
    return { label: "settings.system.interfaceDown", dataState: "down" };
  }
  return { label: "settings.system.interfaceUnknown", dataState: "unknown" };
}

function WiredConfigCard({ adapter, configured, available, canEdit, request, onSaved }: {
  adapter: NetworkInterface;
  configured?: WiredNetworkSetting | undefined;
  available: boolean;
  canEdit: boolean;
  request: ShellRequest | undefined;
  onSaved: () => void;
}) {
  const { t } = useI18n();
  const [mode, setMode] = useState<"auto" | "static">(configured?.mode ?? "auto");
  const [address, setAddress] = useState(configured?.address ?? "");
  const [prefix, setPrefix] = useState(configured?.prefix ? String(configured.prefix) : "24");
  const [gateway, setGateway] = useState(configured?.gateway ?? "");
  const [dns, setDns] = useState((configured?.dns ?? []).join(", "));
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ tone: "success" | "error"; text: string } | null>(null);
  const configuredKey = configured
    ? `${configured.mode}|${configured.address ?? ""}|${configured.prefix ?? ""}|${configured.gateway ?? ""}|${(configured.dns ?? []).join(",")}`
    : "default";
  const previousKey = useRef(configuredKey);
  useEffect(() => {
    if (previousKey.current === configuredKey) return;
    previousKey.current = configuredKey;
    setMode(configured?.mode ?? "auto");
    setAddress(configured?.address ?? "");
    setPrefix(configured?.prefix ? String(configured.prefix) : "24");
    setGateway(configured?.gateway ?? "");
    setDns((configured?.dns ?? []).join(", "));
  }, [configuredKey, configured]);
  const state = adapterState(adapter);
  const kind = adapter.kind && ADAPTER_KIND_LABELS[adapter.kind] ? t(ADAPTER_KIND_LABELS[adapter.kind]!) : t("settings.system.adapterType.network");

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!request || !available || !canEdit || busy) return;
    setMessage(null);
    let payload: { interface: string; mode: "auto" | "static"; address?: string; prefix?: number; gateway?: string; dns?: string[] };
    if (mode === "static") {
      const cleanAddress = address.trim();
      const cleanGateway = gateway.trim();
      const servers = dns.split(/[,\s]+/).map((value) => value.trim()).filter(Boolean);
      const prefixNumber = Number(prefix);
      if (!isUsableIpv4(cleanAddress)) {
        setMessage({ tone: "error", text: t("settings.network.invalidAddress") });
        return;
      }
      if (!Number.isInteger(prefixNumber) || prefixNumber < 1 || prefixNumber > 32) {
        setMessage({ tone: "error", text: t("settings.network.invalidPrefix") });
        return;
      }
      if (cleanGateway && !isUsableIpv4(cleanGateway)) {
        setMessage({ tone: "error", text: t("settings.network.invalidGateway") });
        return;
      }
      if (servers.length > 3 || servers.some((server) => !isIpAddress(server))) {
        setMessage({ tone: "error", text: t("settings.network.invalidDns") });
        return;
      }
      payload = { interface: adapter.name, mode, address: cleanAddress, prefix: prefixNumber, gateway: cleanGateway, dns: servers };
    } else {
      payload = { interface: adapter.name, mode };
    }
    setBusy(true);
    try {
      await applyWiredNetwork(request, payload);
      setMessage({ tone: "success", text: t("settings.network.saved") });
      onSaved();
    } catch (failure) {
      setMessage({ tone: "error", text: t(errorMessageKey(failure, "settings.network.saveFailed")) });
    } finally {
      setBusy(false);
    }
  };

  return <article className="network-config-card">
    <header className="network-adapter__head">
      <div className="network-adapter__title">
        <strong>{adapter.name}</strong>
        <span>{kind}</span>
      </div>
      <span className="system-state" data-state={state.dataState}>{t(state.label)}</span>
    </header>
    <p className="settings-section-help">{t("settings.network.wiredSettingsHelp")}</p>
    <form className="network-config-form" onSubmit={(event) => void submit(event)}>
      <div className="network-field network-field--wide">
        <span>{t("settings.network.mode")}</span>
        <RumahlButtonGroup<"auto" | "static">
          label={t("settings.network.mode")}
          value={mode}
          disabled={!available || !canEdit || busy}
          onChange={setMode}
          options={[
            { value: "auto", label: t("settings.network.auto") },
            { value: "static", label: t("settings.network.static") }
          ]}
        />
      </div>
      {mode === "static" ? <div className="network-form-grid">
        <label className="network-field">
          <span>{t("settings.network.address")}</span>
          <RumahlInput type="text" inputMode="decimal" autoComplete="off" aria-label={`${adapter.name} ${t("settings.network.address")}`}
            value={address} disabled={busy || !canEdit} onChange={(event) => setAddress(event.target.value)} placeholder="192.168.1.50" />
        </label>
        <label className="network-field">
          <span>{t("settings.network.prefix")}</span>
          <RumahlInput type="text" inputMode="numeric" autoComplete="off" aria-label={`${adapter.name} ${t("settings.network.prefix")}`}
            value={prefix} disabled={busy || !canEdit} onChange={(event) => setPrefix(event.target.value)} placeholder="24" />
        </label>
        <label className="network-field">
          <span>{t("settings.network.gateway")}</span>
          <RumahlInput type="text" inputMode="decimal" autoComplete="off" aria-label={`${adapter.name} ${t("settings.network.gateway")}`}
            value={gateway} disabled={busy || !canEdit} onChange={(event) => setGateway(event.target.value)} placeholder="192.168.1.1" />
        </label>
        <label className="network-field network-field--wide">
          <span>{t("settings.network.dnsServers")}</span>
          <RumahlInput type="text" autoComplete="off" aria-label={`${adapter.name} ${t("settings.network.dnsServers")}`}
            value={dns} disabled={busy || !canEdit} onChange={(event) => setDns(event.target.value)} placeholder="1.1.1.1, 9.9.9.9" />
          <small>{t("settings.network.dnsHelp")}</small>
        </label>
      </div> : null}
      {message ? <p className="network-config-status" data-tone={message.tone} role={message.tone === "error" ? "alert" : "status"}>{message.text}</p> : null}
      <div className="network-config-actions">
        <Button type="submit" size="sm" variant="primary" loading={busy} disabled={!available || !canEdit || busy}>
          {t(busy ? "settings.network.applying" : "settings.network.apply")}
        </Button>
        <span className="settings-footnote">{t("settings.network.connectionMayDrop")}</span>
      </div>
    </form>
  </article>;
}

/** Settings → System → Network: real wired/Wi-Fi configuration plus status. */
export function NetworkSettings() {
  const { t, locale } = useI18n();
  const { snapshot, live } = useShell();
  const { data, error, loading, refresh } = useSystemInfo(live?.request);
  const admin = isAdministrator(snapshot.user.role);
  const { advancedSettings, terminal: developer } = useOptionalOsModePolicy();
  const [addresses, setAddresses] = useState<string[]>([]);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<NetworkTestResult | null>(null);
  const [testFailed, setTestFailed] = useState(false);
  const [netSettings, setNetSettings] = useState<NetworkSettings | null>(null);
  const [webSettings, setWebSettings] = useState<WebSettings | null>(null);
  const [webBusy, setWebBusy] = useState(false);
  const [webMessage, setWebMessage] = useState<{ tone: "success" | "error"; text: string } | null>(null);
  const [settingsError, setSettingsError] = useState(false);
  const [settingsRevision, setSettingsRevision] = useState(0);
  const [wifiSsid, setWifiSsid] = useState("");
  const [wifiSecurity, setWifiSecurity] = useState<"psk" | "open">("psk");
  const [wifiPassword, setWifiPassword] = useState("");
  const [wifiHidden, setWifiHidden] = useState(false);
  const [wifiBusy, setWifiBusy] = useState(false);
  const [wifiMessage, setWifiMessage] = useState<{ tone: "success" | "error"; text: string } | null>(null);
  const [forgetSsid, setForgetSsid] = useState<string | null>(null);
  const [forgetBusy, setForgetBusy] = useState<string | null>(null);
  const unavailable = t("settings.system.unavailable");
  const network = data?.system.network ?? null;
  const adapters = network?.interfaces ?? [];
  const activeAdapter = primaryNetworkAdapter(adapters);
  const primaryAddress = activeAdapter?.addresses[0] ?? null;
  const connected = Boolean(activeAdapter);
  const wiredAdapters = adapters.filter((adapter) => adapter.kind !== "wifi" && adapter.kind !== "virtual");
  const wifiAdapters = adapters.filter((adapter) => adapter.kind === "wifi");
  const configAvailable = netSettings?.available === true;
  const canEdit = configAvailable && admin;
  const webAvailable = webSettings?.available === true;
  const canEditWeb = webAvailable && admin;
  const savedWifi = netSettings?.wifi ?? [];

  useEffect(() => {
    const request = live?.request;
    if (!request) return;
    let disposed = false;
    const load = async () => {
      try {
        const response = await request("/api/v1/device/addresses", { credentials: "same-origin", cache: "no-store" });
        if (!response?.ok) throw new Error("addresses unavailable");
        const body = await response.json() as { addresses?: unknown };
        const list = Array.isArray(body.addresses) ? body.addresses.filter((entry): entry is string => typeof entry === "string") : [];
        if (!disposed) setAddresses(list);
      } catch {
        if (!disposed) setAddresses([]);
      }
    };
    void load();
    return () => { disposed = true; };
  }, [live?.request]);

  useEffect(() => {
    const request = live?.request;
    if (!request) {
      setNetSettings(null);
      return;
    }
    let disposed = false;
    fetchNetworkSettings(request).then((value) => {
      if (disposed) return;
      setNetSettings(value);
      setSettingsError(false);
    }).catch(() => {
      if (disposed) return;
      setNetSettings(null);
      setSettingsError(true);
    });
    return () => { disposed = true; };
  }, [live?.request, settingsRevision]);

  useEffect(() => {
    const request = live?.request;
    if (!request) {
      setWebSettings(null);
      return;
    }
    let disposed = false;
    fetchWebSettings(request).then((value) => {
      if (!disposed) setWebSettings(value);
    }).catch(() => {
      if (!disposed) setWebSettings({ available: false, redirectHttpToHttps: false });
    });
    return () => { disposed = true; };
  }, [live?.request]);

  const reloadSettings = () => setSettingsRevision((value) => value + 1);

  const toggleWebRedirect = async (checked: boolean) => {
    if (!live?.request || !canEditWeb || webBusy) return;
    setWebBusy(true);
    setWebMessage(null);
    try {
      setWebSettings(await applyWebSettings(live.request, checked));
      setWebMessage({ tone: "success", text: t("settings.network.webSaved") });
    } catch (failure) {
      setWebMessage({
        tone: "error",
        text: t(failure instanceof NetworkSettingsError && failure.status === 403
          ? "settings.network.adminRequired" : "settings.network.webSaveFailed")
      });
    } finally {
      setWebBusy(false);
    }
  };

  const testConnectivity = async () => {
    if (!live?.request || testing) return;
    setTesting(true);
    setTestFailed(false);
    try {
      setTestResult(await runSystemNetworkTest(live.request));
    } catch {
      setTestResult(null);
      setTestFailed(true);
    } finally {
      setTesting(false);
    }
  };

  const addWifi = async (event: FormEvent) => {
    event.preventDefault();
    if (!live?.request || !canEdit || wifiBusy) return;
    setWifiMessage(null);
    const ssid = wifiSsid.trim();
    if (!ssid || ssid.length > 32) {
      setWifiMessage({ tone: "error", text: t("settings.network.wifiInvalidSsid") });
      return;
    }
    if (wifiSecurity === "psk" && (wifiPassword.length < 8 || wifiPassword.length > 63)) {
      setWifiMessage({ tone: "error", text: t("settings.network.wifiInvalidPassword") });
      return;
    }
    setWifiBusy(true);
    try {
      await applyWifiNetwork(live.request, {
        ssid,
        security: wifiSecurity,
        ...(wifiSecurity === "psk" ? { password: wifiPassword } : {}),
        hidden: wifiHidden
      });
      setWifiSsid("");
      setWifiPassword("");
      setWifiHidden(false);
      setWifiMessage({ tone: "success", text: t("settings.network.wifiSaved") });
      reloadSettings();
    } catch (failure) {
      setWifiMessage({ tone: "error", text: t(errorMessageKey(failure, "settings.network.wifiSaveFailed")) });
    } finally {
      setWifiBusy(false);
    }
  };

  const forgetWifi = async (ssid: string) => {
    if (!live?.request || !canEdit || forgetBusy) return;
    setForgetBusy(ssid);
    setWifiMessage(null);
    try {
      await forgetWifiNetwork(live.request, ssid);
      setForgetSsid(null);
      setWifiMessage({ tone: "success", text: t("settings.network.saved") });
      reloadSettings();
    } catch (failure) {
      setWifiMessage({ tone: "error", text: t(errorMessageKey(failure, "settings.network.wifiForgetFailed")) });
    } finally {
      setForgetBusy(null);
    }
  };

  const bytes = (value: number | null | undefined) => typeof value === "number" ? formatBytes(locale, value) : unavailable;
  const speed = (value: number | null | undefined) => typeof value === "number"
    ? `${new Intl.NumberFormat(locale, { maximumFractionDigits: 0 }).format(value)} Mbit/s`
    : unavailable;

  return <section className="display-settings system-settings network-settings settings-system-redesign">
    <SettingsHeading title={t("settings.system.network")} help={t("settings.system.networkHelp")} back="/settings/system" />

    <OverviewRows
      icon={<PulseIcon />}
      label={t("settings.system.networkStatus")}
      value={network ? t(connected ? "settings.system.networkConnected" : "settings.system.networkDisconnected") : loading ? t("admin.loading") : unavailable}
      facts={advancedSettings ? [
        { label: t("settings.system.primaryAdapter"), value: activeAdapter?.name || t("settings.system.noActiveAdapter") },
        { label: t("settings.system.ipAddress"), value: primaryAddress || t("settings.system.noAddress") }
      ] : []}
      actions={<Button size="sm" onClick={refresh} loading={loading} disabled={!live?.request || loading}>{t("settings.system.refresh")}</Button>}
    />

    {error ? <p className="settings-footnote" role="status">{t("settings.system.refreshFailed")}</p> : null}
    <h3 className="section-title">{t("settings.system.connectivity")}</h3>
    <div className="settings-group system-connectivity">
      <div className="setting">
        <div className="copy"><strong>{t("settings.system.testConnectivity")}</strong><p>{t("settings.system.testConnectivityHelp")}</p></div>
        <div className="visual"><Button size="sm" loading={testing} disabled={testing || !live?.request} onClick={() => void testConnectivity()}>{t(testing ? "settings.system.testing" : "settings.system.testConnectivity")}</Button></div>
      </div>
      {testResult && testResult.checks.length === 0 ? <div className="setting"><div className="copy"><p>{t("settings.system.noChecks")}</p></div></div> : null}
      {testResult ? testResult.checks.map((check) => {
        const label = CHECK_LABELS[check.id] ? t(CHECK_LABELS[check.id]!) : check.id;
        return <div className="setting setting--value" key={check.id}>
          <div className="copy"><strong>{label}</strong>{check.target ? <p><code>{check.target}</code></p> : null}</div>
          <div className="visual"><span className="system-state" data-state={check.ok ? "up" : "down"}>{t(check.ok ? "settings.system.reachable" : "settings.system.unreachable")}</span></div>
        </div>;
      }) : null}
      {testFailed ? <div className="setting"><div className="copy"><p role="alert">{t("settings.system.checkFailed")}</p></div></div> : null}
    </div>

    <h3 className="section-title">{t("settings.network.webAccess")}</h3>
    <p className="settings-section-help">{t("settings.network.webAccessHelp")}</p>
    <div className="settings-group">
      <div className="setting">
        <div className="copy">
          <strong>{t("settings.network.redirectHttps")}</strong>
          <p>{t("settings.network.redirectHttpsHelp")}</p>
        </div>
        <div className="visual">
          <RumahlSwitch aria-label={t("settings.network.redirectHttps")}
            checked={webSettings?.redirectHttpToHttps === true}
            disabled={!canEditWeb || webBusy}
            onChange={(event) => void toggleWebRedirect(event.target.checked)} />
        </div>
      </div>
      {webSettings && !webSettings.available ? <div className="setting">
        <div className="copy"><p>{t("settings.network.unavailable")}</p></div>
      </div> : null}
    </div>
    {webMessage ? <p className="network-config-status" data-tone={webMessage.tone} role={webMessage.tone === "error" ? "alert" : "status"}>{webMessage.text}</p> : null}

    {(netSettings && !netSettings.available) || settingsError ? <p className="network-config-status" data-tone="error" role="status">{t("settings.network.unavailable")}</p> : null}
    {netSettings?.available && !admin ? <p className="network-config-status" data-tone="error" role="status">{t("settings.network.adminRequired")}</p> : null}

    <ModeDetails label={t("settings.network.wiredSettings")}>
      <div className="network-config-list">
        {wiredAdapters.length === 0 ? <div className="settings-group">
          <div className="setting"><div className="copy"><p>{error && !network ? unavailable : t("settings.network.noWiredAdapters")}</p></div></div>
        </div> : wiredAdapters.map((adapter) => <WiredConfigCard
          key={adapter.name}
          adapter={adapter}
          configured={netSettings?.wired.find((entry) => entry.interface === adapter.name)}
          available={configAvailable}
          canEdit={canEdit}
          request={live?.request}
          onSaved={() => { reloadSettings(); refresh(); }}
        />)}
      </div>

    </ModeDetails>

    <h3 className="section-title">{t("settings.network.wifi")}</h3>
    <p className="settings-section-help">{t("settings.network.wifiHelp")}</p>
    {wifiAdapters.length === 0 ? <p className="settings-footnote">{t("settings.network.noWifiHardware")}</p> : null}
    <div className="settings-group network-wifi-list">
      {savedWifi.length === 0 ? <div className="setting"><div className="copy"><p>{t("settings.network.wifiNone")}</p></div></div> : savedWifi.map((profile) => <div className="setting network-saved-wifi" key={profile.ssid}>
        <div className="copy">
          <strong>{profile.ssid}</strong>
          <p>
            {profile.security === "psk" ? t("settings.network.wifiPskTag") : t("settings.network.wifiOpenTag")}
            {profile.hidden ? ` · ${t("settings.network.wifiHiddenTag")}` : ""}
          </p>
        </div>
        <div className="visual network-config-actions">
          {forgetSsid === profile.ssid ? <>
            <span className="settings-footnote">{t("settings.network.wifiForgetConfirm", { ssid: profile.ssid })}</span>
            <Button size="sm" disabled={forgetBusy === profile.ssid || !canEdit} onClick={() => setForgetSsid(null)}>{t("settings.network.wifiForgetCancel")}</Button>
            <Button size="sm" variant="danger" loading={forgetBusy === profile.ssid} disabled={forgetBusy === profile.ssid || !canEdit} onClick={() => void forgetWifi(profile.ssid)}>{t("settings.network.wifiForget")}</Button>
          </> : <Button size="sm" disabled={!canEdit || forgetBusy !== null} onClick={() => setForgetSsid(profile.ssid)}>{t("settings.network.wifiForget")}</Button>}
        </div>
      </div>)}
    </div>

    <article className="network-config-card">
      <header className="network-adapter__head">
        <div className="network-adapter__title"><strong>{t("settings.network.wifiJoin")}</strong></div>
      </header>
      <form className="network-config-form" onSubmit={(event) => void addWifi(event)}>
        <div className="network-form-grid">
          <label className="network-field network-field--wide">
            <span>{t("settings.network.wifiSsid")}</span>
            <RumahlInput type="text" autoComplete="off" maxLength={32} aria-label={t("settings.network.wifiSsid")}
              value={wifiSsid} disabled={!canEdit || wifiBusy} onChange={(event) => setWifiSsid(event.target.value)} />
          </label>
          <div className="network-field network-field--wide">
            <span>{t("settings.network.wifiSecurity")}</span>
            <RumahlButtonGroup<"psk" | "open">
              label={t("settings.network.wifiSecurity")}
              value={wifiSecurity}
              disabled={!canEdit || wifiBusy}
              onChange={setWifiSecurity}
              options={[
                { value: "psk", label: t("settings.network.wifiPsk") },
                { value: "open", label: t("settings.network.wifiOpen") }
              ]}
            />
          </div>
          {wifiSecurity === "psk" ? <label className="network-field network-field--wide">
            <span>{t("settings.network.wifiPassword")}</span>
            <RumahlInput type="password" autoComplete="new-password" maxLength={63} aria-label={t("settings.network.wifiPassword")}
              value={wifiPassword} disabled={!canEdit || wifiBusy} onChange={(event) => setWifiPassword(event.target.value)} />
          </label> : null}
          <div className="network-switch-row network-field--wide">
            <span>{t("settings.network.wifiHidden")}</span>
            <RumahlSwitch aria-label={t("settings.network.wifiHidden")} checked={wifiHidden}
              disabled={!canEdit || wifiBusy} onChange={(event) => setWifiHidden(event.target.checked)} />
          </div>
        </div>
        {wifiMessage ? <p className="network-config-status" data-tone={wifiMessage.tone} role={wifiMessage.tone === "error" ? "alert" : "status"}>{wifiMessage.text}</p> : null}
        <div className="network-config-actions">
          <Button type="submit" size="sm" variant="primary" loading={wifiBusy} disabled={!canEdit || wifiBusy}>{t(wifiBusy ? "settings.network.applying" : "settings.network.apply")}</Button>
        </div>
      </form>
    </article>

    <ModeDetails label={t("settings.system.networkDetails")}>
      {developer && network ? <div className="settings-device-overview__actions"><CopyDetails details={network.interfaces.map(
        (adapter) => ({ label: adapter.name, value: adapter.addresses.join(", ") || unavailable })
      )} /></div> : null}
      <div className="settings-group">
        <InfoRow label={t("settings.system.hostname")} value={network?.hostname || unavailable} mono />
        <InfoRow label={t("settings.system.gateway")} value={network?.gateway || unavailable} mono />
        <InfoRow label={t("settings.system.dns")} value={network && network.dns.length > 0 ? network.dns.join(", ") : unavailable} mono />
        <InfoRow label={t("settings.system.dnsSearch")} value={network?.dnsSearch && network.dnsSearch.length > 0 ? network.dnsSearch.join(", ") : unavailable} mono />
      </div>

      <h3 className="section-title">{t("settings.system.networkAdapters")}</h3>
      <div className="network-adapters">
        {adapters.length === 0 ? <div className="settings-group">
          <div className="setting setting--value">
            <div className="copy"><strong>{t("settings.system.networkAdapters")}</strong></div>
            <div className="visual"><span>{error && !network ? unavailable : t("settings.system.noInterfaces")}</span></div>
          </div>
        </div> : adapters.map((adapter) => {
          const state = adapterState(adapter);
          const kind = adapter.kind && ADAPTER_KIND_LABELS[adapter.kind] ? t(ADAPTER_KIND_LABELS[adapter.kind]!) : t("settings.system.adapterType.network");
          return <article className="network-adapter" key={adapter.name}>
            <header className="network-adapter__head">
              <div className="network-adapter__title">
                <strong>{adapter.name}</strong>
                <span>{kind}</span>
              </div>
              <span className="system-state" data-state={state.dataState}>{t(state.label)}</span>
            </header>
            <div className="network-adapter__addresses">
              {adapter.addresses.length > 0
                ? adapter.addresses.map((address) => <code key={address}>{address}</code>)
                : <span className="network-adapter__empty">{t("settings.system.noAddress")}</span>}
            </div>
            <dl className="network-adapter__facts">
              <div><dt>{t("settings.system.macAddress")}</dt><dd><code>{adapter.mac || unavailable}</code></dd></div>
              <div><dt>{t("settings.system.mtu")}</dt><dd>{adapter.mtu ? `${adapter.mtu} B` : unavailable}</dd></div>
              <div><dt>{t("settings.system.linkSpeed")}</dt><dd>{speed(adapter.speedMbps)}</dd></div>
              <div><dt>{t("settings.system.trafficReceived")}</dt><dd>{bytes(adapter.rxBytes)}</dd></div>
              <div><dt>{t("settings.system.trafficSent")}</dt><dd>{bytes(adapter.txBytes)}</dd></div>
            </dl>
          </article>;
        })}
      </div>

      {addresses.length > 0 ? <>
        <h3 className="section-title">{t("settings.system.addresses")}</h3>
        <div className="settings-group">
          <div className="setting setting--value">
            <div className="copy"><strong>{t("settings.system.addresses")}</strong></div>
            <div className="visual"><ul className="system-addresses">{addresses.map((address) => <li key={address}><a href={address}>{address}</a></li>)}</ul></div>
          </div>
        </div>
        <p className="settings-footnote">{t("settings.system.addressesHelp")}</p>
      </> : null}
    </ModeDetails>
  </section>;
}
