import { useEffect, useState } from "react";
import type { RefObject } from "react";
import type { ShellWindow } from "../shell-state";
import type { StreamWindowInfo } from "../stream-client";

interface FrameStats {
  width: number;
  height: number;
  cssWidth: number;
  cssHeight: number;
  readyState: number;
  frames: number;
  dropped: number;
  fps: number;
}

interface Quality {
  bitrate: number;
  framerate: number;
  encoder: string;
}

type DebugTab = "overview" | "quality" | "windows";

const ENCODERS = ["h264enc", "h265enc", "vp8enc", "vp9enc", "av1enc", "jpeg"] as const;
const FRAMERATES = [15, 24, 30, 60] as const;

const displayId = (display: number): string =>
  display === 0 ? "primary" : `display${display + 1}`;

/** The engine client's stored settings for this display, where it has any. */
function readStoredQuality(frameRef: RefObject<HTMLIFrameElement | null>, display: number): Partial<Quality> {
  const storage = frameRef.current?.contentWindow?.localStorage;
  if (!storage) return {};
  const suffix = display === 0 ? "" : `_display${display + 1}`;
  const read = (name: string): string | null => {
    const wanted = `${name}${suffix}`;
    for (let i = 0; i < storage.length; i += 1) {
      const key = storage.key(i);
      if (key && key.endsWith(wanted)) {
        const value = storage.getItem(key);
        if (value !== null) return value;
      }
    }
    return null;
  };
  const bitrate = Number(read("video_bitrate"));
  const framerate = Number(read("framerate"));
  const encoder = read("encoder");
  return {
    ...(Number.isFinite(bitrate) && bitrate > 0 ? { bitrate } : {}),
    ...(Number.isFinite(framerate) && framerate > 0 ? { framerate } : {}),
    ...(encoder ? { encoder } : {})
  };
}

/**
 * Developer-mode streaming diagnostics. Opened with Ctrl+Alt+Shift+D while a
 * stream is focused, and only when the device switch in Settings → System is
 * on. It reports what the browser decodes and lets the owner tune the live
 * encoder without leaving the window.
 */
export function StreamDebug({ frameRef, session, display, connection, frameUrl, windows, shellWindow, onReconnect, onClose }: {
  frameRef: RefObject<HTMLIFrameElement | null>;
  session: string;
  display: number;
  connection: string;
  frameUrl: string | null;
  windows: readonly StreamWindowInfo[];
  shellWindow: ShellWindow | undefined;
  onReconnect: () => void;
  onClose: () => void;
}) {
  const [tab, setTab] = useState<DebugTab>("overview");
  const [stats, setStats] = useState<FrameStats | null>(null);
  const [quality, setQuality] = useState<Quality>({ bitrate: 8000, framerate: 30, encoder: "h264enc" });
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    setQuality((current) => ({ ...current, ...readStoredQuality(frameRef, display) }));
  }, [frameRef, display, frameUrl]);

  useEffect(() => {
    let stopped = false;
    let lastFrames = 0;
    let lastAt = performance.now();
    const tick = () => {
      const video = frameRef.current?.contentDocument?.querySelector<HTMLVideoElement>("video");
      if (!video) { setStats(null); return; }
      const playback = typeof video.getVideoPlaybackQuality === "function" ? video.getVideoPlaybackQuality() : null;
      const frames = Math.round(playback?.totalVideoFrames ?? 0);
      const now = performance.now();
      const elapsed = now - lastAt;
      const fps = lastFrames > 0 && frames >= lastFrames && elapsed > 0 ? ((frames - lastFrames) * 1000) / elapsed : 0;
      lastFrames = frames;
      lastAt = now;
      if (stopped) return;
      const rect = video.getBoundingClientRect();
      setStats({
        width: video.videoWidth,
        height: video.videoHeight,
        cssWidth: Math.round(rect.width),
        cssHeight: Math.round(rect.height),
        readyState: video.readyState,
        frames,
        dropped: Math.round(playback?.droppedVideoFrames ?? 0),
        fps: Math.round(fps * 10) / 10
      });
    };
    tick();
    const timer = window.setInterval(tick, 700);
    return () => { stopped = true; window.clearInterval(timer); };
  }, [frameRef]);

  const applyQuality = (next: Quality = quality) => {
    const content = frameRef.current?.contentWindow as (Window & {
      selkiesTransport?: WebSocket;
      webrtcInput?: { send?: (message: string) => void };
    }) | null;
    const payload = `SETTINGS,${JSON.stringify({
      displayId: displayId(display),
      video_bitrate: Math.round(next.bitrate),
      framerate: next.framerate,
      encoder: next.encoder
    })}`;
    const socket = content?.selkiesTransport;
    if (socket?.readyState === WebSocket.OPEN) {
      socket.send(payload);
    } else if (typeof content?.webrtcInput?.send === "function") {
      // WebRTC carries control on its ordered input data channel.
      content.webrtcInput.send(payload);
    } else {
      setNotice("Stream is not connected.");
      return;
    }
    setNotice(`Applied ${Math.round(next.bitrate)} kbps · ${next.framerate} fps · ${next.encoder}.`);
  };

  const resetQuality = () => {
    const next = { bitrate: 8000, framerate: 30, encoder: "h264enc" };
    setQuality(next);
    applyQuality(next);
  };

  const copy = () => {
    const report = {
      session,
      display,
      displayId: displayId(display),
      connection,
      frameUrl,
      quality,
      frame: stats,
      shellWindow: shellWindow ? {
        id: shellWindow.id,
        title: shellWindow.title,
        placement: shellWindow.placement ?? "floating",
        frameless: shellWindow.frameless ?? false,
        rect: shellWindow.rect,
        streamId: shellWindow.streamId
      } : null,
      guestWindows: windows
    };
    void navigator.clipboard?.writeText(JSON.stringify(report, null, 2)).catch(() => undefined);
  };

  const live = connection === "live";
  const transport = (() => {
    try {
      const content = frameRef.current?.contentWindow as (Window & {
        selkiesTransport?: WebSocket;
        webrtcInput?: unknown;
      }) | null;
      if (!content) return "—";
      if (content.selkiesTransport?.readyState === WebSocket.OPEN) return "WebSockets";
      if (content.webrtcInput) return "WebRTC";
      return "—";
    } catch {
      return "—";
    }
  })();

  return <section className="stream-debug" aria-label="Streaming engine diagnostics">
    <header className="stream-debug__header">
      <span className={live ? "stream-debug__dot is-live" : "stream-debug__dot"} aria-hidden="true" />
      <div className="stream-debug__identity">
        <strong>rumahl Display Engine</strong>
        <span>{session.slice(0, 8)} · {displayId(display)}</span>
      </div>
      <button type="button" className="stream-debug__close" onClick={onClose} aria-label="Close diagnostics">×</button>
    </header>

    <nav className="stream-debug__tabs" aria-label="Diagnostics sections">
      {(["overview", "quality", "windows"] as const).map((item) => <button
        key={item}
        type="button"
        className={tab === item ? "stream-debug__tab is-active" : "stream-debug__tab"}
        aria-current={tab === item ? "page" : undefined}
        onClick={() => setTab(item)}
      >{item === "overview" ? "Overview" : item === "quality" ? "Quality" : "Windows"}</button>)}
    </nav>

    <div className="stream-debug__body">
      {tab === "overview" ? <section className="stream-debug__section" aria-label="Stream overview">
        <div className="stream-debug__grid">
          <div className="stream-debug__metric"><span>Transport</span><strong>{transport} · {connection}</strong></div>
          <div className="stream-debug__metric"><span>Display</span><strong>{displayId(display)}</strong></div>
          <div className="stream-debug__metric"><span>Video</span><strong>{stats ? `${stats.width}×${stats.height}` : "—"}</strong></div>
          <div className="stream-debug__metric"><span>Surface</span><strong>{stats ? `${stats.cssWidth}×${stats.cssHeight} CSS` : "—"}</strong></div>
          <div className="stream-debug__metric"><span>Rate</span><strong>{stats ? `${stats.fps} fps` : "—"}</strong></div>
          <div className="stream-debug__metric"><span>Frames</span><strong>{stats ? `${stats.frames} · ${stats.dropped} dropped` : "—"}</strong></div>
        </div>
        <dl className="stream-debug__details">
          <dt>Session</dt><dd>{session}</dd>
          <dt>Frame</dt><dd>{frameUrl ?? "—"}</dd>
          <dt>Window</dt><dd>{shellWindow ? `${shellWindow.placement ?? "floating"}${shellWindow.frameless ? " · frameless" : ""}${shellWindow.rect ? ` · ${shellWindow.rect.width}×${shellWindow.rect.height}` : ""}` : "—"}</dd>
          <dt>Decode</dt><dd>{stats ? `readyState ${stats.readyState}` : "no video element"}</dd>
        </dl>
        <p className="stream-debug__hint">The engine adapts the video rate to the path automatically. The Quality tab sets the ceiling it may use.</p>
      </section> : null}

      {tab === "quality" ? <section className="stream-debug__section" aria-label="Stream quality">
        <label className="stream-debug__field">
          <span>Bitrate ceiling <b>{Math.round(quality.bitrate)} kbps</b></span>
          <input
            type="range"
            min={1000}
            max={20000}
            step={500}
            value={quality.bitrate}
            onChange={(event) => {
              const bitrate = Number(event.currentTarget.value);
              setQuality((current) => ({ ...current, bitrate }));
            }}
          />
        </label>
        <div className="stream-debug__field-row">
          <label className="stream-debug__field">
            <span>Framerate</span>
            <select value={quality.framerate} onChange={(event) => {
              const framerate = Number(event.currentTarget.value);
              setQuality((current) => ({ ...current, framerate }));
            }}>
              {FRAMERATES.map((rate) => <option key={rate} value={rate}>{rate} fps</option>)}
            </select>
          </label>
          <label className="stream-debug__field">
            <span>Encoder</span>
            <select value={quality.encoder} onChange={(event) => {
              const encoder = event.currentTarget.value;
              setQuality((current) => ({ ...current, encoder }));
            }}>
              {(transport === "WebRTC" ? ENCODERS.filter((encoder) => encoder !== "jpeg") : ENCODERS)
                .map((encoder) => <option key={encoder} value={encoder}>{encoder}</option>)}
            </select>
          </label>
        </div>
        <div className="stream-debug__actions">
          <button type="button" className="is-primary" onClick={() => applyQuality()}>Apply quality</button>
          <button type="button" onClick={resetQuality}>Reset</button>
        </div>
        {notice ? <p className="stream-debug__notice" role="status">{notice}</p> : null}
        <p className="stream-debug__hint">Changes apply to this display immediately. The engine keeps adapting below the ceiling when the path slows down.</p>
      </section> : null}

      {tab === "windows" ? <section className="stream-debug__section" aria-label="Guest windows">
        <table className="stream-debug__table">
          <thead><tr><th>id</th><th>title</th><th>display</th><th>size</th><th>chrome</th></tr></thead>
          <tbody>
            {windows.length === 0 ? <tr><td colSpan={5}>no guest windows reported</td></tr> : windows.map((window) => <tr key={window.id}>
              <td>{window.id}</td>
              <td title={window.title}>{window.title}</td>
              <td>{window.display}</td>
              <td>{window.width}×{window.height}</td>
              <td>{window.csd ? "client" : "host"}</td>
            </tr>)}
          </tbody>
        </table>
      </section> : null}
    </div>

    <footer className="stream-debug__footer">
      <button type="button" onClick={onReconnect}>Reconnect</button>
      <button type="button" onClick={copy}>Copy report</button>
    </footer>
  </section>;
}
