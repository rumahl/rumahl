import type { RefObject } from "react";

/** Message the patched engine client posts when the developer shortcut fires. */
const MESSAGE = "rumahl:stream-debug";

interface DebugInput {
  detach_context?: () => void;
  attach_context?: () => void;
  _handleKeyDown?: (event: KeyboardEvent) => void;
  __rumahlDebugPatched?: boolean;
}

/**
 * Bind Ctrl+Alt+Shift+D inside the engine page as well as on the shell window.
 *
 * The engine client owns the iframe's keydown listeners and stops the event
 * before it reaches the shell, so the developer shortcut is installed into the
 * client's own keyboard context: the input listeners are detached, the handler
 * is wrapped, and the listeners are attached again. The wrapper posts to the
 * parent and leaves every other key to the engine. Restored when the switch or
 * developer mode turns off.
 */
export function bindStreamDebugShortcut(
  frameRef: RefObject<HTMLIFrameElement | null>,
  onToggle: () => void
): () => void {
  const frame = frameRef.current;
  if (!frame) return () => {};

  let restore: (() => void) | null = null;
  let retry: number | null = null;
  const bind = () => {
    if (restore) return;
    let win: (Window & { webrtcInput?: DebugInput }) | null = null;
    let input: DebugInput | undefined;
    try {
      win = frame.contentWindow as (Window & { webrtcInput?: DebugInput }) | null;
      // The engine page can still be a cross-origin frame while it boots or
      // after a transport swap. Property access then throws SecurityError; the
      // developer shortcut is optional and must never break the stream.
      input = win?.webrtcInput;
    } catch {
      retry = null;
      return;
    }
    if (!win || !input || typeof input._handleKeyDown !== "function" || input.__rumahlDebugPatched) {
      // The engine page initializes its input after authentication; poll until
      // it exists or the stream is torn down.
      if (retry === null) {
        retry = window.setTimeout(() => { retry = null; bind(); }, 250);
      }
      return;
    }
    retry = null;
    const original = input._handleKeyDown;
    try { input.detach_context?.(); } catch { /* already detached */ }
    input._handleKeyDown = function handleDebugShortcut(this: DebugInput, event: KeyboardEvent) {
      if (event.ctrlKey && event.altKey && event.shiftKey && event.code === "KeyD") {
        event.preventDefault();
        event.stopPropagation();
        try {
          win.parent.postMessage({ type: MESSAGE }, win.location.origin);
        } catch {
          // A cross-origin engine frame cannot use the shell's debug bridge.
        }
        return;
      }
      original.call(this, event);
    };
    input.__rumahlDebugPatched = true;
    try { input.attach_context?.(); } catch { /* no context to attach */ }
    restore = () => {
      if (!input.__rumahlDebugPatched) return;
      try { input.detach_context?.(); } catch { /* already gone */ }
      input._handleKeyDown = original;
      input.__rumahlDebugPatched = false;
      try { input.attach_context?.(); } catch { /* frame is gone */ }
    };
  };

  bind();
  frame.addEventListener("load", bind);

  const onMessage = (event: MessageEvent) => {
    // The wrapper is created in the shell realm, so a post it makes is sourced
    // from the shell window even though it carries the iframe's origin; a
    // message from the engine page itself is sourced from the frame.
    if (event.source !== frame.contentWindow && event.source !== window) return;
    if (event.origin !== window.location.origin) return;
    if ((event.data as { type?: unknown } | null)?.type !== MESSAGE) return;
    event.stopImmediatePropagation();
    onToggle();
  };
  window.addEventListener("message", onMessage);

  return () => {
    window.removeEventListener("message", onMessage);
    frame.removeEventListener("load", bind);
    if (retry !== null) window.clearTimeout(retry);
    restore?.();
    restore = null;
  };
}
