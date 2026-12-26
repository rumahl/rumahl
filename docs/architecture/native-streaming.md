# Native streamed apps

The Display Engine implementation lives in the separate
[`rumahl/streaming-engine`](https://github.com/rumahl/streaming-engine) repository,
and the rumahl Linux Runtime Engine guest stack (runtime image, guest compositor
and window bridge) lives in
[`rumahl/linux-runtime`](https://github.com/rumahl/linux-runtime). This document
and the [guest window protocol](guest-window-protocol.md) are the integration
contract owned by this repository: the OS-side supervisor, gateway, shell stream
surface and window protocol handshake. Engine sources, guest compositor sources
and their build patches do not belong in this monorepo.

Status: proposed integration. Implemented so far: the signed package preference
contract, install/update resolution of `requiredSystemCapabilities`, removal
guards for the last provider of a required capability, the catalog's stream
presentation, the tagged web-or-stream launch result, the strict Rust
`StreamSessionSpec`, the development session supervisor, a Docker-VM adapter
that runs the app and engine in a container, and the native stream surface. The
surface hides the stock engine dashboard with a same-origin style, keeps the
engine canvas and input layer, and owns the window. There is no persistent
stream bar: the Shell owns the OS titlebar and its controls; a guest may draw
its own tab strip inside the stream, below that bar. Only a
connection problem adds a compact band at the bottom of the stream with the
reason and a reconnect action. The engine follows the OS window size, so the remote compositor and
the app reflow; the Shell must leave the canvas transform to the engine so
pointer coordinates stay exact. One engine session is reused per installation;
a second window for the same session is refused by the Shell instead of
superseding the primary client, while different installations each keep their
own session, so several streamed apps (for example Chrome and a demo) run at the
same time. A launch renewal passes the previous stream session id, which the
supervisor reuses instead of starting a duplicate. A private guest bridge carries typed host
intents (for example "open the native Files app") and window gestures from the
session into the Shell. A patched guest compositor (sway) reports
`move_started`/`resize_started`/`window_closed`/`focus_changed` and the window
inventory for every client, including whether the client draws its own window
controls (`csd`). A streamed primary window keeps the Shell titlebar: the host owns the OS drag and
control surface. The app's own tab strip, if any, remains inside the stream below
it; an app without one simply has the Shell titlebar. All windows use the same
three controls:

- minimize,
- a window-state button that opens a native two-icon menu, side by side,
  offering what the window can become next: Maximize and Fullscreen while
  floating, Restore and Fullscreen while maximized, Restore and Exit fullscreen
  in fullscreen,
- close.

Dragging the Shell titlebar moves the OS window, double-clicking it toggles
maximize/restore, and a frameless
stream window exposes resize handles on every edge and corner. Windows are
fully contained in the visible desktop: a titlebar can never leave the browser
window or become unreachable. A floating window may slide under the OS top bar
until a strip of its own titlebar remains visible. While the top bar is hidden
in immersive mode the window may use that strip; as soon as the bar reveals and
would cover the titlebar, the Shell pulls the window back below it. The guest
compositor reports a double-click on any window's top strip as
`toggle_maximize`, so this works for apps that draw their own chrome too.

The engine is a single system service (`com.rumahl.streaming`) installed once
for the device; every compatible app starts its own isolated session against
it, so several streamed apps run at the same time without sharing a display,
input channel or credential.

Closing the app through its own UI, a shortcut or a crash is host-visible: the
guest launcher reports `session_closed` over the private bridge when the app
command exits, and the supervisor watches the engine process as well. Either
signal makes the supervisor report `window_closed` for the session's main
toplevel and stop the engine after a short grace, instead of letting the
display engine restart the dead app. The Shell then closes the OS window.
Minimize, maximize and fullscreen requests from the app (including its own
server-side/client-side controls) are forwarded as state events.

Settings lists the shared system components as apps: the rumahl Display Engine
has its own management page (version, enabled state, logs, runtime and uninstall),
and every app that declares the streaming capability shows a "rumahl Display Engine"
row with its dependency state and a link to the engine. The desktop, launcher
and Start menu do not list services. Dock and taskbar items expose a
running app's windows on hover, right click and touch long press; the same card
brings a window forward or closes it. For a streamed app the card also lists the
guest's own toplevels (`/streams/{id}/windows`), and selecting one sends a host
`focus` action through the bridge while closing one sends `close`, so a browser
with several windows behaves like a multi-window app without opening a second
stream client.

A streamed app with more than one toplevel gets a real OS window per window,
not a guest desktop inside one stream. The guest compositor pre-creates a pool
of headless outputs at startup (`RUMAHL_DISPLAY_COUNT`, default 9, capped at
32) and the layout assigns one app toplevel to each output, filling it. The pool
must exist before the engine enumerates the host outputs; outputs added after
that never receive a capture. Selkies captures HEADLESS-N as `displayN`; the
rumahl fork accepts `display2` through `displayN` and gives each its own
capture, WebSocket, input and video pipeline. The primary Shell renderer
watches the window inventory; when a non-dialog window appears on a guest
display it opens a companion OS window at `/app/<id>?display=N`, which connects
the same session with `#displayN`. Each window moves, resizes and types
independently, and the dock groups all of them under one app icon with a window
count. The layout continuously fills each window's output; the host owns
move/resize, so the OS window and stream stay 1:1. Closing the companion sends a
`close` action for its guest window; closing one of several windows does not end
the session.

Adding a window does not interrupt the streams already shown. The rumahl
Display Engine (the Selkies fork used by rumahl OS) removed the one-secondary
takeover: a new display never stops another display's
capture, and a reconnect only replaces the client for its own display. When the
layout changes, existing captures follow the new rectangles live rather than
restarting. The engine still has to expose the output before a `displayN` client
can attach; the companion page retries instead of failing the app.

The guest's minimize/maximize/fullscreen requests map to the OS window, and
primary-window tracking keeps transient dialogs from closing or minimizing the
stream. A transient or standalone first-boot dialog keeps the size the app asked
for in the guest; the bridge marks it (`dialog`, detected from the parent
relationship or a missing app id) and reports its geometry, and the Shell sizes
the OS window to the dialog's right and bottom edge, restoring the previous
rectangle when focus returns to the main toplevel. This covers Chrome's terms,
metrics and default-browser prompts without clipping or letterboxing them. The Shell cannot remove a client's own controls from its surface; a
client that draws its own topbar (Chrome) keeps that design and its three
controls. Still open:
the store-side engine entry, per-app container target resolution from the signed
artifact, session revocation on close/logout, production isolation, and a
headless renderer that does not run app HTML in the Shell origin.

The engine is installed as a signed **system service** that provides
`com.rumahl.streaming.v1` in `providedCapabilities`. System packages use the
separate system trust store, may use the native runtime, and are accepted only
through the Store's system-install path by an administrator. See
[System apps and services](system-apps.md). Because installed apps and their
capability registry live in the device-level platform snapshot, one
installation serves every account; the engine is not installed per user or per
dependent app. An app whose signed manifest has `streamPresentation` fails its
install or update while no installed package provides that capability, and the
last provider cannot be removed while a dependent remains installed.

## Installation and ownership

The rumahl Store installs the native rumahl Display Engine once per device as an
optional system capability (`com.rumahl.streaming.v1`). It is not a library
each package installs or updates on its own. If the engine is missing or
incompatible, the Shell can explain what is missing and offer the Store entry;
it never silently installs the engine. Removing it must account for active
sessions and existing dependents. Ordinary web apps remain unchanged.

Starting a streamed app is separate from installing the Engine. The OS
authorizes and resolves the installed app and its entrypoint, then creates a
private capture and input context for that session. A shared install is not a
shared desktop, display, input channel, socket, credential or app data mount.

## Signed app preferences

The optional package field is part of the signed manifest:

```json
{
  "streamPresentation": {
    "appEntrypoint": "desktop",
    "preferredSize": { "width": 1280, "height": 720 },
    "preferredFrameRate": 30
  }
}
```

This example shows the field inside the `app` object. The entrypoint must
reference a `container-artifact` already declared by the same container app.
Only the entrypoint is required. Size and FPS are preferences, not grants.
Resolve them against device limits and user overrides in the OS. Use the
compositor/window to resolve size; engine v1 does not accept width or height
in its supervisor JSON. Transport, codec, socket, executable, environment
and all permission decisions are outside the app package contract.

Text and image clipboard sync is enabled for the rumahl Linux runtime so copy
and paste work between the host and streamed apps. File transfers, microphone,
camera and printing stay off; audio is separately controlled by the OS. Any
future opt-ins must be explicit, scoped to the installation and user, and
enforced server-side. Preferences must never silently open a capability.

## One launch path, two presentations

Keep the existing authenticated Shell app-catalog and launch authority. Extend
the launch result with a tagged web-or-stream presentation, rather than a URL
that lets an iframe choose the backend. The feature starts with one disposable
canary app. The runtime supervisor registers the ready engine endpoint in
`RegisteredStreamProvider`; the Shell receives only opaque session metadata.

Use a RUI window owned by the Shell, with a video/canvas surface, connection
state, focus-aware input, fit/fullscreen and reconnect. Extract a headless client
from the current engine's existing TypeScript WebSocket core under
`web/selkies-web-core/` rather than serving the engine front end or app HTML in the Shell origin. Closing or blurring the window
releases held keys; any lock or exclusive input requires an explicit user action.
The Shell owns window sizing and theme. No iframe gets Shell authority.

If one installed app needs to open a streamed app, it sends a typed request
through the existing host bridge. The host checks the requesting installation
and target's grant, applies consent as appropriate, and opens an OS-owned
window. The initiating app receives no credentials, stream URL, video, audio
or input handle. This is separate from any future embedding capability.

## Transport and lifecycle

Start with WSS via the existing `platform-web` stream gateway and a private
Unix socket to the engine. Authorize through the OS identity and exact origin;
use the short-lived HttpOnly browser grant already supported by the gateway.
Keep the engine control endpoint private to the supervisor. Secrets never
belong in browser URLs, renderer config, app storage or logs. A remote
rumahl Connect path must independently prove WebSocket upgrade and correct
canonical host/origin before it is advertised as supported.

The engine also serves WebRTC beside WebSockets, and the gateway proxies only
the three extra paths that need it: the engine's `/api/status` inventory, the
`/api/webrtc/signaling` socket, and the session's `/api/turn` configuration. Each Shell asks the engine at runtime which
transports are ready and starts the page on WebRTC when both are available;
ICE host candidates come from the engine's own interfaces (LAN, Tailscale,
and any other address the host has), never from an address list in rumahl OS.
A page whose media path fails falls back to WebSockets for that tab through the
engine's `transportAdvice` message, without switching the transport for other
devices on the account. The engine treats the gateway's authenticated socket
principal as the page's credential: the gateway presents the engine session
token on the private socket, so the browser never receives it and the WebRTC
hello does not need a second copy. Containers used for development must be on the host
network so the engine can advertise a reachable interface rather than Docker's
bridge address. The production supervisor gives each engine session its own
coTURN on a free UDP port, discovers the advertised host address and passes the
resulting short-lived credentials to the engine, or uses an operator-provided
`RUMAHL_STREAM_TURN_HOST/PORT/USER/PASS`. A session with no relay gets no
public fallback; the page then falls back to WebSockets. The transport choice
itself stays automatic.

Bind the active stream to user, login, installation, entrypoint and engine
generation. Start one bounded worker in an isolated runtime, with a fixed
trusted engine binary, an explicit environment and private displays and
credential mounts. Stop and revoke on logout, app close, policy changes or
engine exit; close existing relays as part of revocation, not merely when the
next grant expires. Set startup, idle and shutdown bounds and clean up socket,
display and credentials. Scope capacity and reconnection without allowing
unbounded workers.

The app sees the rumahl OS path system, not the container's own distribution.
Its home is `/home/rumahl` and the standard home directories (`Desktop`,
`Documents`, `Downloads`, `Music`, `Pictures`, `Videos`) are the OS account's
directories, bind-mounted into the session. A browser download therefore lands
in the OS home, not in the container layer, and survives the session. The
container presents itself as rumahl OS (account, `/etc/os-release`, hostname),
so the base distribution is not part of the product surface. The VM adapter
takes the host home from `RUMAHL_STREAM_HOST_HOME` (default
`~/rumahl-vm/home` on the container host); production points it at the
account's real home. The browser owns its download location in Chrome's own
settings; the profile keeps that choice across sessions and the standard home
folders are mounted so downloads land in the OS home. The Files app exposes
the same home through `RUMAHL_HOME_ROOT`.

The session runtime is disposable; the installation's **state directory** is
not. It holds the app's profile and data (for a browser: history, logins,
bookmarks and its last session) and is mounted into the worker for one
installation only. Shutdown sends `SIGTERM` and waits for the app to persist
before the runtime and display are torn down; removing the container or
session must never mean deleting the state directory. A reinstall or explicit
user reset is the only operation that clears it.

The gateway currently prefixes engine requests with
`/api/v1/shell/streams/{id}`; the adapter from streaming-engine PR #1 does
not configure that base path. Reconcile this explicitly via a fixed session
prefix or gateway routing translation; it must not be a package field.
The adapter PR targets the older Python server and conflicts with the current
Rust-based engine tree. Port the contract to a pinned current revision rather
than making the old branch the production dependency. Also validate the Store
catalog and signing tooling before shipping the field in a public package.
Wire a real supervisor before turning on the currently disabled production
provider. Do not expose the legacy same-origin iframe to arbitrary app HTML.

## Guest-owned window chrome

Streams keep the guest's own window bar. The Shell hides its titlebar; the app's
tab strip or titlebar remains the drag handle. Because pointer focus lives
inside the stream iframe, the host cannot follow that drag with its own pointer
listeners. The guest compositor therefore swallows the toplevel move and sends
the seat cursor deltas as `move_delta` bridge events; the host applies them to
the OS window. On button release the bridge sends `move_ended`. The guest window
stays at its output origin, so nothing shifts inside the stream and the host
window follows 1:1.

The same bridge carries `resize_started`/`resize_ended`, focus and state
changes. The Shell's titlebar is not shown over a guest-chrome window and no
invisible grab strip is needed; the guest bar is the only bar.

## Host control of the guest OS

"Guest-owned chrome" only works when the container OS is ours end to end. The
image should carry:

- a defined compositor and window manager with a stable decoration/titlebar
  policy, themed to the rumahl design tokens;
- the session agent that speaks the window protocol above and is the only
  process allowed to answer it;
- intent shims for actions that belong to the host. The file manager and the
  start menu call the host instead of launching a local application, so
  "Explorer" opens the rumahl OS Files app, "Store" opens the rumahl Store, and
  so on.

An intent is typed and small: `{ "type": "open", "app": "files", "path": "..." }`
or `{ "type": "open", "app": "store", "route": "..." }`. The host resolves it
through the normal app launcher and capability checks; the guest never receives
a host path it did not already hold. The per-installation state mount is the
shared namespace for paths that must exist on both sides; a guest path outside
it is rejected rather than silently mapped.

The first useful slice is a single-window app with guest-owned chrome: hide the
Shell titlebar, forward `xdg_toplevel.move` and the state changes, and leave
multi-window/per-window capture to the bridge described below. The wire contract
is defined in [Guest window protocol](guest-window-protocol.md).

An engine stream carries one composited display, not the app's window tree. The
display and the OS window are 1:1: the engine follows the browser size, the guest
output takes that size, and the guest layout fills it, so the stream is never
letterboxed inside its own window. Resizing, maximizing and fullscreen all just
resize that one display. An app-owned dialog is the one reverse case handled
today: it keeps its own size and the Shell grows the OS window to fit it. The
guest bridge maps toplevels to outputs, so the one-window-per-output layout is
the stream v1 path; capturing a toplevel independently of its output remains a
fallback for an app that cannot be arranged that way.

A first bridge should be a separate, optional engine capability
(`com.rumahl.streaming.windows.v1`) so an engine without it still streams:

1. **Inventory.** The container compositor exposes its toplevels through
   `wlr-foreign-toplevel-management` (Wayland) or EWMH (X11): stable window id,
   title, app id, size, state. The supervisor forwards the list to the OS; the
   OS never sees a socket, token or compositor handle.
2. **Actions.** The OS sends typed focus, move, resize, minimize, maximize,
   fullscreen and close requests for one window id. The bridge applies them in
   the container and returns the resulting state.
3. **Capture.** Capture per toplevel rather than per display, using
   `ext-image-copy-capture`/`wlr-screencopy` for Wayland or XComposite for X11.
   Each OS window then owns one stream and one input context. A display-wide
   stream can remain as a fallback.
4. **Policy.** Opening an OS window per toplevel is a user choice, not automatic:
   apps with transient dialogs, menus and tool windows must keep those attached
   to their parent, and a session with dozens of windows must not create dozens
   of streams. Map dialogs to child windows or overlays, and cap concurrent
   captures per session.

The inventory/action half is a useful first milestone on its own (a window list
and working native window controls) and can share the existing session and
grant model. Selkies already exposes such an inventory and action surface
(Pelorus: windows, their controls and click targets under `/api/pelorus`); the
supervisor can translate it into the OS contract behind the capability gate
without touching the capture path. Per-toplevel capture is a larger engine
change and needs its own capacity and revocation rules. Streaming every window
separately also breaks the current one-primary-client assumption, so the engine
must allow several readers of the same session or one reader per window.

## Exit criteria for the canary

1. Base OS remains healthy without the engine, and a single Store install
   serves two independent app sessions.
2. One signed test app launches with its desired profile; two users, two
   logins and two apps cannot inherit each other's sessions.
3. Wrong origin, no OS session, expired grant and an unrelated installation
   are denied. Logout and app close disconnect existing streams and reclaim
   worker resources.
4. Pointer and keyboard input are limited to the focused RUI window.
   Clipboard, files, camera and microphone are off by default; no engine
   credential is visible in the browser or logs.
5. Native UI survives a connection interruption and resource exhaustion
   without opening a second session or disrupting the normal Shell. Check
   direct HTTPS and Connect separately on a real test build.
