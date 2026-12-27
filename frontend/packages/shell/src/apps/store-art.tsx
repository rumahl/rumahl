const TONES = ["blue", "violet", "coral", "amber", "teal", "pink"] as const;

export type CategoryTone = (typeof TONES)[number];

export function categoryTone(category = ""): CategoryTone {
  const value = category.toLocaleLowerCase();
  if (/media|music|video|photo/.test(value)) return "coral";
  if (/automation|home|sync|backup/.test(value)) return "teal";
  if (/security|privacy|network/.test(value)) return "blue";
  if (/productiv|creative|design|file/.test(value)) return "pink";
  if (/utilit|tool|finance/.test(value)) return "amber";
  if (/\bai\b|develop/.test(value)) return "violet";
  if (/system|service|platform/.test(value)) return "blue";
  const count = Array.from(value).reduce((total, character) => total + character.charCodeAt(0), 0);
  return TONES[count % TONES.length]!;
}

const glyphProps = {
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.7,
  strokeLinecap: "round" as const,
  strokeLinejoin: "round" as const
};

function glyph(category: string) {
  const value = category.toLocaleLowerCase();
  if (value.includes("all") || value.includes("app")) return <><rect x="3" y="3" width="7" height="7" rx="1.5" /><rect x="14" y="3" width="7" height="7" rx="1.5" /><rect x="3" y="14" width="7" height="7" rx="1.5" /><rect x="14" y="14" width="7" height="7" rx="1.5" /></>;
  if (/\bai\b/.test(value)) return <><path d="M11 3.5 13 9l5.5 2-5.5 2-2 5.5-2-5.5-5.5-2L9 9Z" /><path d="M18 6h4m-2-2v4M18 18h4m-2-2v4" /></>;
  if (value.includes("network")) return <><rect x="9" y="3" width="6" height="5" rx="1" /><rect x="3" y="16" width="6" height="5" rx="1" /><rect x="15" y="16" width="6" height="5" rx="1" /><path d="M12 8v4M6 16v-4h12v4" /></>;
  if (value.includes("home") || value.includes("automation")) return <><path d="M4 11.5 12 5l8 6.5" /><path d="M6 10.5V20h12v-9.5" /><path d="M10 20v-5h4v5" /></>;
  if (value.includes("media") || value.includes("video") || value.includes("music")) return <><circle cx="12" cy="12" r="8.5" /><path d="m10 8.8 5 3.2-5 3.2Z" /></>;
  if (value.includes("file") || value.includes("data") || value.includes("cloud")) return <><path d="M3.5 7.5h6l2-2h9v13h-17Z" /><path d="M3.5 9.5h17" /></>;
  if (value.includes("sync") || value.includes("backup")) return <><path d="M4.5 10a7.5 7.5 0 0 1 13-3.6L20 9" /><path d="M20 4v5h-5" /><path d="M19.5 14a7.5 7.5 0 0 1-13 3.6L4 15" /><path d="M4 20v-5h5" /></>;
  if (value.includes("product") || value.includes("work")) return <><path d="M8 6.5h12" /><path d="M8 12h12" /><path d="M8 17.5h12" /><path d="M4 6.5h.01M4 12h.01M4 17.5h.01" /></>;
  if (value.includes("util") || value.includes("tool")) return <><path d="M4 7h16M4 12h16M4 17h16" /><circle cx="8" cy="7" r="2" /><circle cx="15" cy="12" r="2" /><circle cx="10" cy="17" r="2" /></>;
  if (value.includes("system") || value.includes("platform")) return <><circle cx="12" cy="12" r="3.2" /><path d="M12 3v2.5M12 18.5V21M3 12h2.5M18.5 12H21M5.6 5.6l1.8 1.8M16.6 16.6l1.8 1.8M18.4 5.6l-1.8 1.8M7.4 16.6l-1.8 1.8" /></>;
  if (value.includes("secur") || value.includes("privacy")) return <><path d="M12 3.5 19 6v6c0 4.4-3 7.5-7 8.5-4-1-7-4.1-7-8.5V6Z" /><path d="m9 12 2 2 4-4" /></>;
  if (value.includes("design") || value.includes("creative")) return <><path d="m4 20 4-1 10-10-3-3L5 16Z" /><path d="m13 6 3 3" /><path d="m4 20 1-4" /></>;
  if (value.includes("educ") || value.includes("book")) return <><path d="M4 5.5h6a2 2 0 0 1 2 2V20a2 2 0 0 0-2-2H4Z" /><path d="M20 5.5h-6a2 2 0 0 0-2 2V20a2 2 0 0 1 2-2h6Z" /></>;
  if (value.includes("finance") || value.includes("budget")) return <><path d="M4 19V9M10 19V5M16 19v-7M22 19H2" /></>;
  if (value.includes("health") || value.includes("fit")) return <><path d="M12 20s-7-4-7-9a4 4 0 0 1 7-2 4 4 0 0 1 7 2c0 5-7 9-7 9Z" /><path d="M8 12h2l1-2 2 4 1-2h2" /></>;
  if (value.includes("lifestyle") || value.includes("life")) return <><path d="M12 20s-7-4-7-9a4 4 0 0 1 7-2 4 4 0 0 1 7 2c0 5-7 9-7 9Z" /></>;
  if (value.includes("game")) return <><rect x="3.5" y="8" width="17" height="10" rx="4" /><path d="M8 11v4M6 13h4M15 12h.01M18 15h.01" /></>;
  return <><circle cx="12" cy="12" r="8.5" /><path d="M12 8v4l2.5 2.5" /></>;
}

export function CategoryGlyph({ category, size = 18 }: { category: string; size?: number }) {
  return <svg viewBox="0 0 24 24" width={size} height={size} aria-hidden="true" {...glyphProps}>{glyph(category)}</svg>;
}
