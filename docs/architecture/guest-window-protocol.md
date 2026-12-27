# Guest window protocol

Status: prototype implemented for window gestures and host intents. The
supervisor listens on the private bridge socket, authenticates `hello` with the
session token, and exposes pending window events and intents to the Shell. The
patched guest compositor reports move/resize/close for Wayland and X11 clients;
the Shell hides its titlebar for guest-chrome sessions and moves/resizes the OS
window. The compositor also reports minimize, maximize and fullscreen requests;
the Shell maps them to the OS window and keeps the guest surface as-is. The
`windows` snapshot carries each toplevel's `csd` flag; the Shell hides its own
titlebar only for clients that draw their own controls, so there is one titlebar
per window. Primary window tracking ensures a transient dialog does not close or
minimize the stream. Per-window capture remains open. The contract must work for every application, independent of toolkit,
decoration style or display backend.

## Why a protocol

The Shell can draw a titlebar around a stream, but then the streamed application
has a second titlebar underneath it. The alternative is to let the guest window's
own topbar be the only topbar and have rumahl OS adopt its behaviour: dragging it
moves the OS window, its minimize/maximize/close change the OS window, and an
application launch that belongs to the host (Files, Store, Settings) opens the
native rumahl app instead of a guest copy.

A pixel overlay cannot decide this. On a browser the topbar contains tabs,
address fields and buttons next to a drag region, and the split changes with the
content. On a toolkit with client-side decorations the drag region is only known
to the client and the compositor, not to the stream. Forcing one app onto X11 or
a kiosk flag is not a foundation either: it covers one toolkit and breaks the
next.

Every toplevel, whatever its toolkit, passes through the guest compositor and its
window manager. That is the only app-agnostic integration point. The compositor
exports a small, typed protocol; the Shell consumes it; an engine without the
protocol keeps the current shell-owned chrome.

## Capability and transport

- Capability: `com.rumahl.streaming.windows.v1`.
- The guest side is a session agent started inside the session runtime. It is the
  only process allowed to open the bridge.
- Transport: a private Unix socket created by the supervisor for the session and
  forwarded into the worker. The browser never sees the socket, a token or a
  guest path.
- Authentication: one random token per session, passed to the agent through the
  runtime environment and never logged. The supervisor rejects a second agent.
- Framing: newline-delimited JSON with a strict schema and a size bound; unknown
  fields are ignored, unknown message types are a protocol error.
- Version: the first message is `hello` with `version`, `capabilities`,
  `display` (`width`, `height`, `scale`) and the agent build id.

## Messages

### Guest to host

```json
{ "type": "windows", "windows": [
  { "id": "w1", "title": "Files", "appId": "org.gnome.Nautilus",
    "csd": true, "x": 0, "y": 0, "width": 1024, "height": 700,
    "floating": true, "dialog": false, "display": 0,
    "state": { "focused": true, "minimized": false, "maximized": true,
               "fullscreen": false } }
] }
```

Sent on connect, on any window added/removed/renamed, on any state change and
when the settled geometry of the focused toplevel changes. The guest also polls
its own window list a few times per second and emits a `focus_changed` when the
focused window's geometry changes, so the host sees a dialog's final size even
when the compositor settles it after the map event. Sizes and positions are in
guest display pixels. `display` is the guest output index the window lives on; a streamed app with
two windows uses display 0 for the primary window and 1 for the companion
window. The host filters window events by display so each OS window only reacts
to its own guest window.

`dialog` marks a transient toplevel (a parent
relationship, or a standalone first-boot window without an app id); the host
sizes the OS window to such a dialog instead of treating it as the main window.
The list is bounded (64 windows, 256 byte titles); the order is the guest
stacking order, topmost first.

The host can address one toplevel with a `window-action` request (`focus` or
`close`); the supervisor writes the same `{"type":"focus","id":"w2"}` /
`{"type":"close","id":"w2"}` messages the bridge already accepts. The Shell uses
this for streaming apps that open several guest windows: its dock window card
lists those toplevels, brings the selected one forward and can close it without
ending the stream.

```json
{ "type": "move_started", "id": "w1", "axis": "both" }
{ "type": "move_ended", "id": "w1", "cancelled": false }
{ "type": "resize_started", "id": "w1", "edges": "se" }
{ "type": "resize_ended", "id": "w1", "cancelled": false }
```

`move_started` is emitted when the compositor would begin an interactive move,
whether the gesture came from server-side decorations, a client-side titlebar
calling `xdg_toplevel.move`, or the X11 `_NET_WM_MOVERESIZE` message. The
compositor does not move the guest window for that gesture; the host owns it.

```json
{ "type": "focus_changed", "id": "w1" }
{ "type": "window_closed", "id": "w1" }
{ "type": "window_menu", "id": "w1", "x": 0.94, "y": 0.03 }
{ "type": "toggle_maximize", "id": "w1" }
```

`window_menu` reports a click on a client-drawn or host-drawn window-state
control: `x` and `y` are normalized to the streamed display, so the host opens
its native state menu at that control instead of the guest drawing a second
menu. The host owns the menu; the guest keeps and streams the button. `toggle_maximize` is a double-click
on a window's top strip and toggles the OS window between maximized and
floating, so the guest's own titlebar behaves like a native one.

### Host to guest

```json
{ "type": "focus", "id": "w1" }
{ "type": "raise", "id": "w1" }
{ "type": "minimize", "id": "w1" }
{ "type": "maximize", "id": "w1", "value": true }
{ "type": "fullscreen", "id": "w1", "value": true }
{ "type": "close", "id": "w1" }
{ "type": "display", "width": 1280, "height": 720, "scale": 1.0 }
```

The host sends only actions the user could perform on the OS window. The guest
applies them through its normal window manager paths so application state and
protocols (maximized hints, fullscreen, close requests) stay correct.

### Drag and drop

Dragging a rumahl Files entry onto a stream is a native drag-and-drop gesture,
not an implicit share. The Shell starts a temporary drop staged through the
guest file mirror, then sends the normalized pointer position to the guest
compositor. The compositor creates a `wl_data_source` offering `text/uri-list`
and delivers real enter, motion, drop and cancel events to the application under
the pointer, including its negotiated drop action. The application's accept or
reject decision and action are reported back before any persistent grant is
published in rumahl OS.

Host to guest:

```json
{ "type": "drag_begin", "token": "…", "path": "/home/rumahl/Files/report.pdf",
  "directory": false, "display": 0, "x": 0.5, "y": 0.5,
  "actions": "copyMove" }
{ "type": "drag_move", "token": "…", "x": 0.52, "y": 0.54 }
{ "type": "drag_drop", "token": "…" }
{ "type": "drag_cancel", "token": "…" }
```

Guest to host:

```json
{ "type": "drag_state", "token": "…", "accepted": true, "action": "copy" }
{ "type": "drag_result", "token": "…", "accepted": true, "action": "copy" }
```

If the target rejects the drag, or the gesture is cancelled, the temporary
grant and guest mirror are removed and no share appears in rumahl OS. An
accepted drop keeps the grant that backs the opened file.

### Intents

An application launch that belongs to the host is a typed intent, not a shell
command:

```json
{ "type": "intent", "intent": "open", "app": "files", "path": "/user/demo/report.pdf" }
{ "type": "intent", "intent": "open", "app": "store", "route": "/app/com.example" }
{ "type": "intent", "intent": "open", "app": "settings", "page": "display" }
```

The supervisor forwards the intent to the platform with the session identity.
Unknown apps, paths outside the installation's shared state mount, or a
capability the requesting session does not hold are rejected. The guest never
receives a host path it did not already own.

## Move and resize state machine

1. The guest emits `move_started` before it would take the pointer.
2. The host starts moving the OS window. It owns the gesture: subsequent pointer
   motion moves the window, and the guest receives no move events for it.
3. On button release the host stops and sends `move_ended` to the guest, which
   clears its pending gesture without moving the window.
4. If the host loses the pointer (window closed, focus lost, Escape), it sends
   `move_ended` with `cancelled: true`; the guest leaves the window where it was.
5. Resize follows the same sequence with the requested edges. The host resizes
   the OS window; the engine's display follows because it already tracks the
   window size.

If the agent disconnects, the host keeps the current OS window state and falls
back to shell-owned chrome. A reconnect restarts with a full `windows` snapshot;
the host does not replay a gesture.

## Guest requirements

The container OS is ours end to end:

- one compositor/window manager we build and version, with the protocol
  extension compiled in or loaded as a plugin;
- decorations themed from the rumahl design tokens, or client-side decorations
  left intact; the protocol does not require one or the other;
- a session agent that owns the socket and translates compositor events;
- desktop entries and the start menu routed through intents for host-owned apps;
- a per-installation state mount as the only shared path namespace.

The engine is used for capture and input only. Where the engine's built-in
compositor cannot be extended, point it at our external compositor
(`--wayland-host-display`) and keep the protocol between that compositor and the
session agent.

## Fallback and failure behaviour

- No capability or no agent: current shell-owned titlebar, current stream.
- Agent crash: the OS window stays usable; guest-owned chrome falls back to shell
  chrome until the agent reconnects.
- Protocol error or oversized message: drop the bridge, log a sanitized event,
  never expose guest data to another session.
- Session end: close the bridge before the runtime and display are removed; a
  late intent from a closed session is rejected.

## Test matrix

- Wayland client with server-side decorations (for example a GTK app under the
  guest window manager).
- Wayland client with client-side decorations (Chromium/Chrome).
- X11 client under Xwayland.
- A window that is maximized, then unmaximized, then closed from its own topbar.
- Two windows in one app: separate entries in `windows`, focus and close by id.
- The same app from two installations: distinct sessions, no shared socket or
  intent authority.
- Move interrupted by focus loss and by session close.
- An intent for the Files app with a path inside and outside the state mount.
