import type { ComponentType } from "react";

export type IconComponent = ComponentType<{ className?: string }>;

export function HeartIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d="M12 20.2S4.8 15.8 4.8 10.4A4.1 4.1 0 0 1 12 7.5a4.1 4.1 0 0 1 7.2 2.9c0 5.4-7.2 9.8-7.2 9.8Z" fill="currentColor" />
    </svg>
  );
}

export function SparkIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d="M12 3.5 14 9.5 20.5 12 14 14.5 12 20.5 10 14.5 3.5 12 10 9.5Z" fill="currentColor" />
    </svg>
  );
}

export function CookieIcon({ className = "" }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <circle cx="12" cy="12" r="8.2" fill="#d9aa72" />
      <circle cx="9" cy="9" r="1.3" fill="#6b4425" />
      <circle cx="14.5" cy="8" r="1" fill="#6b4425" />
      <circle cx="16" cy="13" r="1.4" fill="#6b4425" />
      <circle cx="10.5" cy="15.5" r="1" fill="#6b4425" />
    </svg>
  );
}

export function MoonIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d="M20 14.5A8.5 8.5 0 1 1 9.5 4 6.6 6.6 0 0 0 20 14.5Z" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />
    </svg>
  );
}

export function MusicIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d="M9 18V6l10-2v11" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />
      <ellipse cx="6.5" cy="18" rx="2.5" ry="2" fill="currentColor" />
      <ellipse cx="16.5" cy="15" rx="2.5" ry="2" fill="currentColor" />
    </svg>
  );
}

export function TalkIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d="M4 5.5h16v10H9l-5 4v-4Z" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />
      <path d="M8 9h8M8 12h5" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
    </svg>
  );
}

export function BubbleIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <circle cx="8" cy="10" r="4.2" fill="none" stroke="currentColor" strokeWidth="1.7" />
      <circle cx="15.5" cy="8" r="3.2" fill="none" stroke="currentColor" strokeWidth="1.7" />
      <circle cx="16" cy="15.5" r="4.6" fill="none" stroke="currentColor" strokeWidth="1.7" />
    </svg>
  );
}

export function PawIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <ellipse cx="12" cy="15.5" rx="5.2" ry="4.4" fill="currentColor" />
      <ellipse cx="5.6" cy="10.5" rx="2.2" ry="2.8" fill="currentColor" />
      <ellipse cx="9.4" cy="7.2" rx="2" ry="2.7" fill="currentColor" />
      <ellipse cx="14.6" cy="7.2" rx="2" ry="2.7" fill="currentColor" />
      <ellipse cx="18.4" cy="10.5" rx="2.2" ry="2.8" fill="currentColor" />
    </svg>
  );
}

export function OrbitIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <g fill="none" stroke="currentColor" strokeWidth="1.8">
        <circle cx="12" cy="12" r="3.1" />
        <ellipse cx="12" cy="12" rx="9" ry="4.2" transform="rotate(-28 12 12)" />
      </g>
    </svg>
  );
}

export function StretchIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d="M12 3v18M3 12h18M5.5 5.5l2.6 2.6M18.5 5.5l-2.6 2.6M5.5 18.5l2.6-2.6M18.5 18.5l-2.6-2.6" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
    </svg>
  );
}

export function SingIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d="M8 18V7l9-2v10" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />
      <ellipse cx="5.5" cy="18" rx="2.6" ry="2" fill="currentColor" />
      <ellipse cx="14.5" cy="15" rx="2.6" ry="2" fill="currentColor" />
      <path d="M20 7h2M20 11h2" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
    </svg>
  );
}

export function EyeIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d="M2.5 12S6 6.5 12 6.5 21.5 12 21.5 12 18 17.5 12 17.5 2.5 12 2.5 12Z" fill="none" stroke="currentColor" strokeWidth="1.8" />
      <circle cx="12" cy="12" r="3" fill="currentColor" />
    </svg>
  );
}

export function LotusIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d="M12 20c-4.5 0-8-2.5-9-6 3-.4 5.3.5 6.8 1.7C9 12 9.6 8.6 12 5c2.4 3.6 3 7 2.2 10.7C15.7 14.5 18 13.6 21 14c-1 3.5-4.5 6-9 6Z" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinejoin="round" />
    </svg>
  );
}

export function BoltIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d="M13.5 2.5 5 13h5.5L10 21.5 19 10h-5.5Z" fill="currentColor" />
    </svg>
  );
}

export function WaveIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d="M4 12c2-5 4-5 6 0s4 5 6 0 2.5-4 4-2" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" />
    </svg>
  );
}

export function PulseIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d="M2.5 12h4l2-5 3.5 11 2.5-7 2 1h5" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

export function QuietIcon({ quiet }: { quiet: boolean }) {
  return quiet ? (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d="M5 9v6h4l5 4V5L9 9Z" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />
      <path d="m18 9 4 6M22 9l-4 6" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" />
    </svg>
  ) : (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d="M5 9v6h4l5 4V5L9 9Z" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />
      <path d="M17 9.5a4 4 0 0 1 0 5M19.5 7a7.5 7.5 0 0 1 0 10" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" />
    </svg>
  );
}

export function EditIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d="m5 19 3.8-.8L19 8a2.1 2.1 0 0 0-3-3L5.8 15.2Z" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />
      <path d="m13.5 6.5 4 4" fill="none" stroke="currentColor" strokeWidth="1.8" />
    </svg>
  );
}
