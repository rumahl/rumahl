import { useState } from "react";
import { createPortal } from "react-dom";
import { buttonClass, RumahlButtonGroup, RumahlSearchField, RumahlSelect } from "@rumahl/ui/components";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import { EventMonitor } from "../shell/EventMonitor";
import { MobileNavBar } from "../components/MobileNavBar";
import { useAppTopbarHost } from "../components/ProtectedWindow";
import { useElementWidth } from "../components/useElementWidth";
import { featureReady, useFeature } from "../features/ShellFeatures";
import { ShellLink } from "../routing/ShellLink";
import { AppIcon } from "../apps/AppTile";
import { ActivityLogs, type LogChannel } from "./ActivityLogs";
import { isAdministrator } from "./AdminSettings";
import "./activity-page.css";

/** The shell's event monitor: the central activity log with filters. */
export function ActivityPage() {
  const { live, mode, snapshot } = useShell();
  const activity = useFeature("activity");
  const { t } = useI18n();
  const topbarHost = useAppTopbarHost();
  const [query, setQuery] = useState("");
  const [source, setSource] = useState<"audit" | LogChannel>("audit");
  const admin = isAdministrator(snapshot?.user?.role);
  const channel = !admin && (source === "system" || source === "containers") ? "audit" : source;
  const channels: ("audit" | LogChannel)[] = admin
    ? ["audit", "system", "containers", "apps", "operations"]
    : ["audit", "apps", "operations"];
  const [controlsHost, setControlsHost] = useState<HTMLDivElement | null>(null);
  const [belowControlsHost, setBelowControlsHost] = useState<HTMLDivElement | null>(null);
  const topbarWidth = useElementWidth(topbarHost);
  const compactTitlebar = mode !== "mobile" && topbarHost !== null && topbarWidth > 0;
  const controlsInTitlebar = !compactTitlebar || topbarWidth >= 900;
  const searchInTitlebar = !compactTitlebar || topbarWidth >= 600;
  const searchLabel = channel === "audit" ? t("activity.search") : t("activityLogs.searchLogs");
  const searchField = <RumahlSearchField
    aria-label={searchLabel}
    placeholder={searchLabel}
    clearLabel={t("settings.clearSearch")}
    value={query}
    onValueChange={setQuery}
  />;
  const topbar = <div className={`activity-topbar${topbarHost ? "" : " activity-topbar--inline"}`}>
    <div className="activity-topbar__brand">
      <span className="activity-topbar__mark" aria-hidden="true"><AppIcon app={{ id: "activity", title: t("nav.activity"), system: true }} /></span>
      <strong>{t("nav.activity")}</strong>
    </div>
    {searchInTitlebar ? <div className="activity-topbar__search">{searchField}</div> : null}
    {channel === "audit" && controlsInTitlebar ? <div className="activity-topbar__controls" ref={setControlsHost} /> : null}
    <ShellLink className={buttonClass("secondary", "sm", "activity-topbar__link")} to="/app/tasks"><AppIcon app={{ id: "tasks", title: t("tasks.title"), system: true }} />{t("tasks.title")}</ShellLink>
  </div>;
  const toolsBelow = topbarHost !== null && mode !== "mobile" && (!searchInTitlebar || (channel === "audit" && !controlsInTitlebar));
  return <>
    {topbarHost ? createPortal(topbar, topbarHost) : null}
    <section className="activity-page" aria-label={t("emergency.activityHeading")}>
      {mode === "mobile" ? <MobileNavBar title={t("nav.activity")} /> : null}
      {!topbarHost ? topbar : null}
      {toolsBelow ? <div className="activity-tools">
        {!searchInTitlebar ? <div className="activity-tools__search">{searchField}</div> : null}
        {channel === "audit" && !controlsInTitlebar ? <div className="activity-tools__controls" ref={setBelowControlsHost} /> : null}
      </div> : null}
      {featureReady(activity) && live ? <div className={`activity-channel${mode === "mobile" ? " activity-channel--picker" : ""}`}>
        {mode === "mobile"
          ? <RumahlSelect label={t("activityLogs.sources")} value={channel}
              onChange={(value) => { setSource(value as "audit" | LogChannel); setQuery(""); }}
              options={channels.map((value) => ({ value, label: t(`activityLogs.${value}`) }))} />
          : <RumahlButtonGroup<"audit" | LogChannel> label={t("activityLogs.sources")} size="sm" value={channel}
              onChange={(value) => { setSource(value); setQuery(""); }}
              options={channels.map((value) => ({ value, label: t(`activityLogs.${value}`) }))} />}
      </div> : null}
      {!featureReady(activity) ? <p className="event-monitor__empty">{t("features.demoUnavailable")}</p>
        : !live ? <p className="event-monitor__empty">{t("recovery.unavailable")}</p>
        : channel === "audit"
          ? <EventMonitor systemActions={admin} request={live.request} query={query} onQueryChange={setQuery} titlebarHost={mode === "mobile" ? null : controlsInTitlebar ? controlsHost : belowControlsHost} />
          : <>
            {mode === "mobile" ? <div className="activity-channel activity-channel--search">{searchField}</div> : null}
            <ActivityLogs key={channel} request={live.request} channel={channel} query={query} />
          </>}
    </section>
  </>;
}
