import { useEffect, useRef, useState } from "react";
import { useTheme } from "@rumahl/ui";
import { Button } from "../components/Button";
import { CheckIcon } from "../icons";
import { SettingsHeading } from "../components/SettingsHeading";
import { ExplorerDialog, PICKER_MEDIA_EXTENSIONS } from "../apps/files/ExplorerDialog";
import type { Item } from "../apps/files/types";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import { useThemeTuning } from "../preferences/theme-tuning";
import {
  CUSTOM_WALLPAPER,
  WALLPAPER_PRESETS,
  addCustomWallpaper,
  customWallpaperValue,
  ensureCustomWallpaperVariants,
  isCustomWallpaperValue,
  isWallpaperVideoName,
  loadCustomWallpaperVideo,
  readCustomWallpaper,
  readCustomWallpapers,
  removeCustomWallpaper,
  removeCustomWallpaperAssets,
  removeCustomWallpaperVideo,
  resolveWallpaper,
  saveCustomWallpaperOriginal,
  saveCustomWallpaperVideo,
  wallpaperTargetLongEdge,
  type CustomWallpaper,
  type WallpaperPreset,
} from "../wallpapers";

function setBackground(element: HTMLElement | null, value: string): void {
  if (!element) return;
  element.style.setProperty("--wallpaper-preview", value === "none" ? "none" : value);
}

function WallpaperPreview({ background, label, videoSrc }: {
  background: string;
  label: string;
  videoSrc?: string | null;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => { setBackground(ref.current, background); }, [background]);
  return <div ref={ref} className="wallpaper-preview" role="img" aria-label={label}>
    <div className="wallpaper-preview__screen">
      {videoSrc ? <video className="wallpaper-preview__video" src={videoSrc} autoPlay muted loop playsInline /> : null}
      <div className="wallpaper-preview__topbar"><i /><i /><i /></div>
      <div className="wallpaper-preview__icons" aria-hidden="true"><span /><span /><span /></div>
      <div className="wallpaper-preview__window" aria-hidden="true">
        <div className="wallpaper-preview__window-bar"><i /><i /><i /></div>
        <div className="wallpaper-preview__window-body">
          <strong />
          <span />
          <span />
          <span />
        </div>
      </div>
      <div className="wallpaper-preview__dock" aria-hidden="true"><i /><i /><i /><i /></div>
    </div>
  </div>;
}

function resolvePreview(preset: WallpaperPreset): string {
  const resolved = resolveWallpaper(preset.value);
  return resolved === "none" ? "linear-gradient(135deg, color-mix(in srgb, var(--rumahl-ui-color-canvas-background) 88%, #fff), var(--rumahl-ui-color-canvas-background))" : resolved;
}

function WallpaperTile({ preset, label, selected, onSelect, previewOverride }: {
  preset: WallpaperPreset;
  label: string;
  selected: boolean;
  onSelect: () => void;
  previewOverride?: string | undefined;
}) {
  const ref = useRef<HTMLSpanElement>(null);
  const preview = previewOverride ?? resolvePreview(preset);
  useEffect(() => { setBackground(ref.current, preview); }, [preview]);
  return <button type="button" className="wallpaper-tile" data-selected={selected || undefined} aria-pressed={selected} onClick={onSelect}>
    <span ref={ref} className={`wallpaper-tile__thumb wallpaper-tile__thumb--${preset.kind}`} aria-hidden="true" />
    <span className="wallpaper-tile__label">
      <span>{label}</span>
      {selected ? <span className="wallpaper-tile__check" aria-hidden="true"><CheckIcon /></span> : null}
    </span>
  </button>;
}

async function averageTone(bitmap: ImageBitmap): Promise<string | null> {
  try {
    const canvas = document.createElement("canvas");
    canvas.width = 8;
    canvas.height = 8;
    const context = canvas.getContext("2d");
    if (!context) return null;
    context.drawImage(bitmap, 0, 0, 8, 8);
    const pixels = context.getImageData(0, 0, 8, 8).data;
    let red = 0, green = 0, blue = 0, count = 0;
    for (let index = 0; index < pixels.length; index += 4) {
      red += pixels[index] ?? 0;
      green += pixels[index + 1] ?? 0;
      blue += pixels[index + 2] ?? 0;
      count += 1;
    }
    if (!count) return null;
    const hex = (value: number) => Math.round(value / count).toString(16).padStart(2, "0");
    return `#${hex(red)}${hex(green)}${hex(blue)}`;
  } catch {
    return null;
  }
}

function wallpaperId(): string {
  const random = typeof crypto !== "undefined" && "randomUUID" in crypto
    ? crypto.randomUUID()
    : `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
  return random.replace(/[^A-Za-z0-9._-]/g, "").slice(0, 128);
}

function imageSignature(bytes: Uint8Array): boolean {
  const signature = String.fromCharCode(...bytes);
  return signature.startsWith("\x89PNG\r\n\x1a\n")
    || signature.startsWith("\xff\xd8\xff")
    || (signature.startsWith("RIFF") && signature.endsWith("WEBP"));
}

async function transcodeWallpaper(blob: Blob): Promise<{ image: string; tone: string | null }> {
  const head = new Uint8Array(await blob.slice(0, 12).arrayBuffer());
  if (!imageSignature(head)) throw new Error("invalid");
  const bitmap = await createImageBitmap(blob);
  try {
    // The gallery stores only a lightweight preview. The untouched original is
    // kept separately and the OS builds full-resolution copies in the background.
    const previewLongEdge = 960;
    const scale = Math.min(1, previewLongEdge / Math.max(bitmap.width, bitmap.height));
    const width = Math.max(1, Math.round(bitmap.width * scale));
    const height = Math.max(1, Math.round(bitmap.height * scale));
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext("2d");
    if (!context) throw new Error("invalid");
    context.fillStyle = "#0b1115";
    context.fillRect(0, 0, width, height);
    context.drawImage(bitmap, 0, 0, width, height);
    const image = canvas.toDataURL("image/jpeg", 0.78);
    if (image.length > 4_400_000) throw new Error("too-large");
    const tone = await averageTone(bitmap);
    return { image, tone };
  } finally {
    bitmap.close();
  }
}

const MAX_VIDEO_BYTES = 250 * 1024 * 1024;

function videoTone(canvas: HTMLCanvasElement): string | null {
  try {
    const context = canvas.getContext("2d");
    if (!context) return null;
    const pixels = context.getImageData(0, 0, canvas.width, canvas.height).data;
    let red = 0, green = 0, blue = 0, count = 0;
    for (let index = 0; index < pixels.length; index += 4) {
      red += pixels[index] ?? 0;
      green += pixels[index + 1] ?? 0;
      blue += pixels[index + 2] ?? 0;
      count += 1;
    }
    if (!count) return null;
    const hex = (value: number) => Math.round(value / count).toString(16).padStart(2, "0");
    return `#${hex(red)}${hex(green)}${hex(blue)}`;
  } catch {
    return null;
  }
}

async function transcodeVideoWallpaper(blob: Blob): Promise<{ image: string; tone: string | null }> {
  if (blob.size > MAX_VIDEO_BYTES) throw new Error("too-large");
  const url = URL.createObjectURL(blob);
  const video = document.createElement("video");
  video.muted = true;
  video.playsInline = true;
  video.preload = "auto";
  video.src = url;
  video.style.cssText = "position:fixed;left:-10000px;top:-10000px;width:2px;height:2px;opacity:0;pointer-events:none";
  document.body.appendChild(video);
  try {
    await new Promise<void>((resolve, reject) => {
      let settled = false;
      const timer = window.setTimeout(() => finish(new Error("invalid")), 15_000);
      const finish = (error?: Error) => {
        if (settled) return;
        settled = true;
        window.clearTimeout(timer);
        if (error) reject(error);
        else resolve();
      };
      video.addEventListener("loadeddata", () => finish(), { once: true });
      video.addEventListener("error", () => finish(new Error("invalid")), { once: true });
      video.load();
    });
    if (!video.videoWidth || !video.videoHeight) throw new Error("invalid");
    const maxWidth = 960;
    const maxHeight = 540;
    const scale = Math.min(1, maxWidth / video.videoWidth, maxHeight / video.videoHeight);
    const width = Math.max(1, Math.round(video.videoWidth * scale));
    const height = Math.max(1, Math.round(video.videoHeight * scale));
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext("2d");
    if (!context) throw new Error("invalid");
    context.fillStyle = "#0b1115";
    context.fillRect(0, 0, width, height);
    context.drawImage(video, 0, 0, width, height);
    const image = canvas.toDataURL("image/jpeg", 0.78);
    if (image.length > 900_000) throw new Error("invalid");
    const toneCanvas = document.createElement("canvas");
    toneCanvas.width = 8;
    toneCanvas.height = 8;
    toneCanvas.getContext("2d")?.drawImage(video, 0, 0, 8, 8);
    return { image, tone: videoTone(toneCanvas) };
  } finally {
    video.remove();
    URL.revokeObjectURL(url);
  }
}

/** Wallpaper picker with a live desktop preview, bundled presets and a saved custom gallery. */
export function WallpaperSettings() {
  const { t } = useI18n();
  const { live } = useShell();
  const { tokens } = useTheme();
  const { tuning, setToken } = useThemeTuning();
  const [gallery, setGallery] = useState<CustomWallpaper[]>([]);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [previewVideoUrl, setPreviewVideoUrl] = useState<string | null>(null);
  const [ready, setReady] = useState(false);

  useEffect(() => { setReady(true); }, []);
  useEffect(() => {
    const sync = () => setGallery(readCustomWallpapers());
    sync();
    window.addEventListener("rumahl:wallpaper-custom", sync);
    return () => window.removeEventListener("rumahl:wallpaper-custom", sync);
  }, []);

  const raw = ready ? tuning.tokens["texture.wallpaper"] ?? "" : "";
  const matchedPreset = WALLPAPER_PRESETS.find((preset) =>
    preset.value === raw || resolveWallpaper(preset.value) === tokens["texture.wallpaper"]);
  const activeCustom = isCustomWallpaperValue(raw)
    ? gallery.find((entry) => entry.id === (raw === CUSTOM_WALLPAPER ? gallery[0]?.id : raw.slice("custom:".length)))
      ?? readCustomWallpaper(raw)
    : null;
  const selected = activeCustom
    ? customWallpaperValue(activeCustom.id)
    : matchedPreset?.value ?? "";
  const background = activeCustom
    ? `url("${activeCustom.image}")`
    : selected === "none"
      ? "none"
      : matchedPreset
        ? resolveWallpaper(matchedPreset.value)
        : resolveWallpaper(raw ?? tokens["texture.wallpaper"] ?? "default");

  useEffect(() => {
    let cancelled = false;
    let url: string | null = null;
    setPreviewVideoUrl(null);
    if (!activeCustom || activeCustom.kind !== "video") return;
    void loadCustomWallpaperVideo(activeCustom.id).then((blob) => {
      if (cancelled || !blob) return;
      url = URL.createObjectURL(blob);
      setPreviewVideoUrl(url);
    }).catch(() => undefined);
    return () => {
      cancelled = true;
      if (url) URL.revokeObjectURL(url);
    };
  }, [activeCustom?.id, activeCustom?.kind]);

  const apply = (value: string) => {
    setError(null);
    setToken("texture.wallpaper", value);
  };

  const chooseFromFiles = async (item: Item) => {
    if (busy || !live || item.directory) return;
    setBusy(true);
    setError(null);
    try {
      const response = await live.request(`/api/v1/files/content?id=${encodeURIComponent(item.key)}`, {
        credentials: "same-origin",
        cache: "no-store",
      });
      if (!response.ok) {
        setError(t("files.unavailable"));
        return;
      }
      const blob = await response.blob();
      const video = blob.type.startsWith("video/") || isWallpaperVideoName(item.name);
      const converted = video ? await transcodeVideoWallpaper(blob) : await transcodeWallpaper(blob);
      const entry: CustomWallpaper = {
        id: wallpaperId(),
        name: item.name.replace(/\.[^.]+$/, "") || item.name,
        image: converted.image,
        tone: converted.tone,
        kind: video ? "video" : "image",
      };
      if (video) await saveCustomWallpaperVideo(entry.id, blob);
      else await saveCustomWallpaperOriginal(entry.id, blob);
      try {
        const next = addCustomWallpaper(entry);
        setGallery(next);
      } catch (failure) {
        if (video) void removeCustomWallpaperVideo(entry.id).catch(() => undefined);
        else void removeCustomWallpaperAssets(entry.id).catch(() => undefined);
        throw failure;
      }
      setToken("texture.wallpaper", customWallpaperValue(entry.id));
      if (!video) {
        void ensureCustomWallpaperVariants(
          entry.id,
          wallpaperTargetLongEdge(window.innerWidth, window.innerHeight, window.devicePixelRatio)
        ).catch(() => undefined);
      }
      setPickerOpen(false);
    } catch (failure) {
      const reason = failure instanceof Error ? failure.message : "";
      setError(reason === "storage"
        ? t("wallpaper.storageFull")
        : reason === "too-large"
          ? t("wallpaper.videoTooLarge")
          : t("wallpaper.invalid"));
    } finally {
      setBusy(false);
    }
  };

  const removeCustom = (entry: CustomWallpaper) => {
    if (busy) return;
    const activeId = activeCustom?.id;
    const next = removeCustomWallpaper(entry.id);
    setGallery(next);
    setError(null);
    if (activeId === entry.id) setToken("texture.wallpaper", "default");
  };

  return <section className="display-settings wallpaper-settings">
    <SettingsHeading title={t("wallpaper.title")} help={t("wallpaper.help")} back="/settings/display" />

    <WallpaperPreview background={background} label={t("wallpaper.preview")} videoSrc={previewVideoUrl} />

    <h3 className="section-title">{t("wallpaper.presets")}</h3>
    <div className="wallpaper-grid">
      {WALLPAPER_PRESETS.map((preset) => <WallpaperTile
        key={preset.id}
        preset={preset}
        label={t(preset.labelKey as Parameters<typeof t>[0])}
        selected={selected === preset.value}
        onSelect={() => apply(preset.value)}
      />)}
    </div>

    <div className="wallpaper-section-head">
      <div>
        <h3 className="section-title">{t("wallpaper.custom")}</h3>
        <p className="settings-section-help">{t("wallpaper.customHelp")}</p>
      </div>
      <Button size="sm" variant="primary" disabled={!live || busy} loading={busy && !pickerOpen}
        onClick={() => { setError(null); setPickerOpen(true); }}>
        {t("wallpaper.chooseFromFiles")}
      </Button>
    </div>
    {gallery.length > 0
      ? <div className="wallpaper-grid wallpaper-grid--custom">
          {gallery.map((entry) => <div className="wallpaper-custom-item" key={entry.id}>
            <WallpaperTile
              preset={{ id: entry.id, value: customWallpaperValue(entry.id), labelKey: "wallpaper.customTitle", kind: entry.kind }}
              label={entry.name}
              previewOverride={`url("${entry.image}")`}
              selected={activeCustom?.id === entry.id}
              onSelect={() => apply(customWallpaperValue(entry.id))}
            />
            <button type="button" className="wallpaper-custom-remove" disabled={busy}
              aria-label={t("wallpaper.removeNamed", { name: entry.name })}
              onClick={() => removeCustom(entry)}>
              {t("wallpaper.remove")}
            </button>
          </div>)}
        </div>
      : <div className="settings-group">
          <div className="setting">
            <div className="copy">
              <strong>{t("wallpaper.noCustom")}</strong>
              <p>{t("wallpaper.noCustomHelp")}</p>
            </div>
          </div>
        </div>}
    {error && !pickerOpen ? <p className="wallpaper-error" role="alert">{error}</p> : null}

    {pickerOpen ? <ExplorerDialog
      mode="open"
      application={t("wallpaper.title")}
      title={t("wallpaper.chooseFromFiles")}
      description={t("wallpaper.chooseFromFilesHelp")}
      filter={{ label: t("files.filter.media"), extensions: PICKER_MEDIA_EXTENSIONS }}
      allowVideo
      busy={busy}
      error={error ?? undefined}
      pictureUpload={(_file, upload) => { void upload(); }}
      onClose={() => { if (!busy) { setPickerOpen(false); setError(null); } }}
      onOpen={(item) => void chooseFromFiles(item)}
    /> : null}
  </section>;
}
