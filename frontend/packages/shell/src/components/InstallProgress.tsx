import { useEffect, useRef, useState, type ReactNode } from "react";
import { RumahlProgress } from "@rumahl/ui/components";
import { useI18n } from "../i18n";

export function transferRemaining(samples: readonly { at: number; bytes: number }[], total: number, now: number): number | undefined {
  const first = samples[0];
  const last = samples.at(-1);
  if (!first || !last || last.bytes >= total || now - last.at > 5000 ||
      last.at - first.at < 1000 || last.bytes <= first.bytes) return undefined;
  return (total - last.bytes) * (last.at - first.at) / (last.bytes - first.bytes) / 1000;
}

export function InstallProgress({ title, detail, value, max, step, steps, phaseKey = title, phaseStartedAt, expectedSeconds }: {
  title: string;
  detail?: ReactNode | undefined;
  value?: number;
  max?: number;
  step?: number;
  steps?: number;
  phaseKey?: string;
  phaseStartedAt?: number;
  expectedSeconds?: number;
}) {
  const { t, locale } = useI18n();
  const [now, setNow] = useState(Date.now);
  const started = useRef(Date.now());
  const samples = useRef<{ at: number; bytes: number }[]>([]);
  useEffect(() => {
    started.current = Date.now();
    samples.current = [];
    setNow(started.current);
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [phaseKey, max]);
  useEffect(() => {
    if (value === undefined) return;
    const at = Date.now();
    const previous = samples.current.at(-1);
    if (previous?.bytes === value) return;
    const recent = previous && value >= previous.bytes
      ? samples.current.filter((sample) => at - sample.at <= 12000)
      : [];
    samples.current = [...recent, { at, bytes: value }];
    setNow(at);
  }, [value, phaseKey, max]);

  const elapsed = Math.max(0, (now - (phaseStartedAt ?? started.current)) / 1000);
  const remaining = max && value !== undefined ? transferRemaining(samples.current, max, now)
    : expectedSeconds !== undefined && expectedSeconds > elapsed ? expectedSeconds - elapsed : undefined;
  const duration = (seconds: number) => {
    return new Intl.NumberFormat(locale, {
      style: "unit", unit: seconds >= 60 ? "minute" : "second", unitDisplay: "short",
    }).format(seconds >= 60 ? Math.ceil(seconds / 60) : Math.max(1, Math.ceil(seconds)));
  };
  const percent = max && value !== undefined
    ? Math.min(value < max ? 99 : 100, Math.floor(value * 100 / max))
    : step && steps ? (step - 1) * 100 / steps : undefined;
  return <div className="shell-install-progress">
    <RumahlProgress label={title} size="sm" {...(percent === undefined ? {} : { value: percent })}
      {...(value === undefined && step && steps
        ? { valueText: t("install.step", { step, total: steps }) } : {})} />
    <div className="shell-install-progress__details">
      {detail ? <span>{detail}</span> : null}
      {value !== undefined && step && steps ? <span>{t("install.step", { step, total: steps })}</span> : null}
      <span>{remaining !== undefined ? t("install.remaining", { time: duration(remaining) })
        : elapsed >= 5 ? t("install.elapsed", { time: duration(elapsed) })
        : t("install.estimating")}</span>
    </div>
  </div>;
}
