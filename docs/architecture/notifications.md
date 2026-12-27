# Native notifications and app notifications

The toast stack is the native display surface for notifications. Shell events,
installed apps and later notification-center history all use the same toast
store and visual component. Severe-weather warnings are the one exception: they
use the OS-owned warning container in the right top bar and never create a toast.

## Installed app bridge

An app with `com.rumahl.os.notification` may call `os.notification`:

```js
parent.postMessage({
  bridge: "rumahl.bridge.v1",
  kind: "request",
  id: "n1",
  method: "os.notification",
  params: {
    title: "Saved",
    message: "Your changes were written.",
    description: "All files are safe.",
    variant: "success",
    image: "https://example.test/preview.png",
    meta: "now",
    progress: 0.5,
    duration: 5000,
    buttons: [
      { id: "undo", label: "Undo" },
      { id: "later", label: "Later" }
    ]
  }
}, "*");
```

Rules:

- The installed app's own icon is always shown in the leading slot; the
  notification image is its own full-width container above the message.
- The app title is used as metadata when the notification does not provide
  `meta`.
- `message` is required and bounded. `title`, `description`, `image`, `meta`,
  `progress`, `duration` and up to two buttons are optional.
- Image URLs are limited to `https:` or `data:image/` and 2048 bytes.
- Action buttons are metadata only. Clicking one sends a bridge event back to
  the source app:

```js
{
  topic: "os.notification.action",
  payload: { notificationId, actionId: "undo" }
}
```

- Notifications are native shell toasts. The app never renders the toast or
  receives shell styles.

## Emergency notifications

Urgent notifications set `emergency: true` and require the separate manifest
capability `com.rumahl.os.emergency` (in addition to the notification
capability). They cannot be downgraded by an app that only has the normal
notification permission.

Emergency notifications stay in the native toast stack, like every other
notification. They are persistent, use `role="alert"`, a static red left rail,
red-tinted surface, an `EMERGENCY` eyebrow and the app icon. The top bar is not
replaced by emergency content.

This is the data contract a later notification center can persist and replay;
the toast remains the live display element.

## Manual testing

In the shell console:

```js
// rich app-style notification with app icon, image and action
window.rumahlToast.appNotification()

// persistent emergency toast with the debug app icon
window.rumahlToast.emergency("Emergency test", {
  description: "This stays until dismissed.",
  source: { appId: "com.rumahl.debug", appTitle: "rumahl Debug" }
})

// equivalent debug shortcuts
window.__rumahlDebug.appNotification()
window.__rumahlDebug.emergency()
```

`appNotification()` is only a test helper. Real apps send the same payload
through the bridge.

## Visual structure

App notifications keep the app icon in the leading slot in every state: dot,
simple card, image card, action footer and emergency. The icon has a status badge
for success, warning, error or loading.

- The app title is the eyebrow line; `meta` sits on the right.
- `message` is the primary body line and `description` is a secondary muted line.
- An image is its own full-width rounded container above the message inside the
  card; it never replaces the app icon and never sits next to the copy as a
  second unexplained thumbnail.
- App action buttons live in a separated footer with the close control. Plain
  shell toasts keep their compact inline actions.
- Emergency notifications use the same card with a static red left rail,
  red-tinted surface and `EMERGENCY` eyebrow. They stay until dismissed and use
  `role="alert"`.

Severe-weather warnings are a separate OS surface. See
[`weather-warnings.md`](./weather-warnings.md) for the source registration
interface and the native warning banner, panel and toast.

## Weather warnings

Weather-warning apps do not use `os.notification` for warnings. They register as
an OS warning source with `com.rumahl.os.warnings` and publish through
`os.warnings.*`; the OS owns the warning banner, panel and any resulting toast.
Weather warnings are **not** emergency notifications: even the data level
`emergency` never activates the emergency top-bar container. See
[`weather-warnings.md`](./weather-warnings.md).
