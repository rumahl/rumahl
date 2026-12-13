# Severe-weather warnings

Weather warnings are an operating-system function, not an app feature. The OS
owns the warning model, validation, expiry, the active-warning cache, the warning
log, notifications and every pixel of the warning surface. A weather-warning app
is only a **source** that registers with the OS and publishes bounded records.

The data model follows the NINA warning widget from the prototype: `id`,
`headline`, `description`, `severity`, `level`, `region`, `event`, `sender`,
`effective`, `expires`, `area`, plus `test` for diagnostics. The four levels are
`info`, `warning`, `critical` and `emergency`.

## Capability

An installed app declares:

```json
{ "id": "com.rumahl.os.warnings" }
```

A missing warning capability is always denied. The warning `emergency` level is
warning data only; it does **not** use the app-notification emergency capability
or the emergency notification path. The shell bridge checks the app's
manifest-declared capabilities first; the HTTP layer checks the same capability
again against the current installation and launch grants. An app can only
publish or clear warnings for its own source id.

The source id is derived from the app's catalog id; an app cannot choose another
source. Uninstalling an app clears its active warnings and deletes its source
registration.

## Bridge interface

### Register

```js
parent.postMessage({
  bridge: "rumahl.bridge.v1",
  kind: "request",
  id: "w1",
  method: "os.warnings.register"
}, "*");
```

Response:

```json
{
  "source": {
    "id": "com.example.weather",
    "name": "Weather",
    "registeredAt": 1760000000000
  }
}
```

Registration is idempotent. Publishing also refreshes the registration, so an
app does not have to call `register` after a restart.

### Publish or update

Stable warning ids make republishing an update:

```js
parent.postMessage({
  bridge: "rumahl.bridge.v1",
  kind: "request",
  id: "w2",
  method: "os.warnings.publish",
  params: {
    warnings: [{
      id: "dwd-storm-2026-11",
      level: "warning",
      headline: "Severe storm",
      description: "Gusts up to 120 km/h.",
      region: "Berlin",
      event: "STORM",
      severity: "Severe",
      sender: "DWD",
      instruction: "Secure loose objects.",
      area: "Berlin",
      effective: 1760000000000,
      expires: 1760003600000
    }]
  }
}, "*");
```

Limits:

- 1–8 warnings per call.
- warning id: 1–64 characters from `A-Z a-z 0-9 . _ : -`.
- headline: 1–160 characters.
- description: 2048 characters of flowing text; line breaks are preserved in the
  details dropdown and fullscreen view. instruction: 1024, area: 512.
- region/event/sender: 120, severity: 64.
- `expires` is a future epoch-millisecond value: at most seven days away for a
  normal warning, one hour for a test warning.
- at most 16 active warnings per source and 64 overall.
- control characters are rejected; descriptions may contain newlines.

Response:

```json
{ "accepted": 1 }
```

### Test warning

`os.warnings.test` uses the same schema and forces `test: true`. Test warnings
are clearly marked in the topbar segment and panel. They still require the normal
warnings capability.

```js
parent.postMessage({
  bridge: "rumahl.bridge.v1",
  kind: "request",
  id: "w3",
  method: "os.warnings.test",
  params: {
    warnings: [{
      id: "connectivity-test",
      level: "critical",
      headline: "Test warning",
      expires: Date.now() + 60_000
    }]
  }
}, "*");
```

### Clear

```js
parent.postMessage({
  bridge: "rumahl.bridge.v1",
  kind: "request",
  id: "w4",
  method: "os.warnings.clear",
  params: { ids: ["dwd-storm-2026-11"] }
}, "*");
```

Omit `ids` to clear every active warning of the calling app. Clearing another
source's warning is impossible because the server uses the calling app's id.

## Server routes

| Route | Auth | Purpose |
| --- | --- | --- |
| `GET /api/v1/shell/warnings` | session | Active warning set, source metadata and revision |
| `POST /api/v1/shell/warnings/register` | session + origin + app capability | Idempotent source registration |
| `POST /api/v1/shell/warnings/publish` | session + origin + app capability | Publish/update 1–8 warnings |
| `POST /api/v1/shell/warnings/clear` | session + origin + app capability | Clear one, several or all owned warnings |
| `POST /api/v1/shell/warnings/test` | session + origin + developer mode | Native OS test warning |

All mutating routes require `Origin` to be the configured shell origin and
`Content-Type: application/json`. Responses are `private, no-store`.

Warnings are OS-wide, so a change publishes a `warnings_changed` shell event to
every connected client. The App refreshes the warning API immediately; a
60-second poll and focus refresh cover reconnects.

## Native presentation

- The right top-bar island itself becomes the warning container: it takes the
  severity colour, keeps every normal control in place, and gains the warning
  icon, level/eyebrow and headline at its left edge. There is no nested warning
  card or pill. The island widens with the message; source/validity are in its
  tooltip. It is the only OS notification type that occupies the top bar.
- Details opens an anchored dropdown below the right top bar island. It lists
  every active warning with its source, event, region, validity, full flowing
  description (`description`, pre-wrapped) and recommended action
  (`instruction`). There is no modal backdrop; clicking outside or Escape
  closes it.
- Every warning has a manual `Fullscreen` action. Automatic fullscreen is
  reserved for genuinely extreme warnings: non-test `emergency` level, a
  provider `severity` of `Extreme`/`Extraordinary`, or a `critical` tornado,
  tsunami or comparable life-threatening event. The fullscreen view shows the
  large headline, the complete flowing text, recommended action,
  source/region/area and validity.
- Critical and emergency warnings make the right topbar island blink gently;
  info and warning levels stay static. The fullscreen
  takeover only happens after 45 seconds without pointer, keyboard, touch or
  wheel interaction. Dismissing it keeps the warning and its blinking topbar
  active; after another idle period it appears again. This continues until the
  warning is cleared (Entwarnung) or expires.
- Warning updates arrive through the `warnings_changed` event (plus the 60 s
  fallback poll). An open fullscreen view is updated in place, so an extended
  tornado warning keeps its fullscreen copy current; a cleared warning closes
  the view immediately.
- A weather warning never raises a toast and never uses the emergency
  notification path. The topbar segment is the only live notification surface;
  Details opens the panel. The `emergency` level is only warning data (matching
  NINA), not an app emergency notification.
- The warning banner, panel, icons and motion belong to the shell. Apps cannot
  style or render them.

## Storage and log

`SqliteWeatherWarnings` stores three tables in `platform.sqlite`:

- `weather_warning_source` — registered app source and display name.
- `weather_warning` — active cache with the full JSON payload and indexed expiry.
- `weather_warning_log` — started/ended periods, action, level, headline, test
  flag and the payload attributes. Updates close the previous period and open a
  new one; expiry and clearing close it too.

Expired warnings are filtered on read and purged on the next mutation. The
platform state backup already includes `platform.sqlite`.

## Developer testing

In developer OS mode the shell console can publish a native OS test warning:

```js
window.__rumahlDebug.testWarning("critical")
// Extreme test scenario for the idle fullscreen path:
window.__rumahlDebug.testWarning("emergency", { extreme: true })
```

Test warnings never auto-open fullscreen by level alone. Mark one with
`{ extreme: true }` to exercise the tornado/extreme path; otherwise use the
manual `Fullscreen` action in the details dropdown.

The test warning is visible to every account, so guided and advanced modes are
denied. The helper returns `true` on success and `false` on failure; failures are
logged and shown as a native error toast. For an app integration test, install
an app that declares `com.rumahl.os.warnings` and call `os.warnings.test` from
its frame.
