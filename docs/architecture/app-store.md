# App store and sources

Status: native Store shell app, source management and signed-package install
path. The store is deliberately source-agnostic apart from naming the canonical
official host; it does not rank or certify sources.

## Native app

`StoreApp` is a trusted first-party React app in the shell, not a sandboxed
installed app. It is available as `/app/store` and can be opened from the app
grid, the app catalogue and Settings → Store sources. It never trusts source
metadata as executable content.

## Storefront

The Store is a first-party app with `customTopbar: true` and a preferred initial
window size of 1200×760. The old 1040×720 default is treated as superseded for
saved Store positions; explicit user resizes remain untouched. Its native
titlebar hosts the Store brand, global search and refresh; window controls,
dragging and double-click-to-maximize remain owned by the shell. In fullscreen, where the titlebar is hidden, the search and refresh
actions move into a compact in-content toolbar.

The app follows the native Settings window metrics rather than the standalone
prototype scale: a 238px sidenav, 39px navigation rows, 35px/45px content
padding, a 38–48px editorial page title and 12px body copy. Search fields,
filter chips and buttons use the Settings control scale (36px height, 12px
label, 14px inline padding); compact app-card actions also use 36px so no store
control is smaller than its Settings counterpart. The page uses the native
window glass with a subtle panel tint and no custom gradient. The sidenav and content
are two independent panes: the sidenav stays fixed while the content column owns
its scroll position, matching Settings and other two-pane OS apps. Editorial
content is capped at 1320px and centred when the window is wider, so maximized
windows do not stretch the cover, cards or chart into unusable sizes. On wide
windows the card/row type scale also steps up (The Edit lead 17px/12.5px,
compact 13.5px/11px, chart 12px/10.5px, registry 12.5px/10.5px) instead of
leaving 11px copy inside 400px cards; 10.5px is the metadata floor in these
compact rows.

Discover follows the public storefront composition from store.rumahl.com and
renders it with native RUI controls:

- The page head is the storefront headline with the category chips beneath it.
- The spotlight is a screenshot-led carousel with one app per slide: icon,
  category, title, summary, install/open, details and count, dots and previous/
  next controls. Slides prefer the source's editorial featured order and fall
  back to featured flags and downloads.
- "Ready to install" is a three-column row of compact app rows with a View
  action and an "All installable apps" link.
- A horizontal preview rail shows screenshot-led cards for further apps.
- Collections use the source's editorial collections (title, summary,
  category, artwork) with four app icons each; sources without collections get
  one card per top category instead.
- "Popular picks" and "New arrivals" use the editorial popular/recent order with
  a download-ranked fallback for popular and an omitted section when no recent
  order exists.
- Themes are shown as preview cards from the source's optional theme metadata.
  Theme management stays native: the section action opens
  Settings → Display → Themes; the Store does not install themes.
- The editorial band closes the page with the source's feature copy and a
  screenshot of one of its referenced apps.

All sections degrade independently when a source does not provide editorial or
theme metadata, so community sources still render a complete catalogue. The
sidenav, window chrome, install path and search remain native and unchanged.

Recommendation data stays source-owned: featured flags, ratings, downloads,
categories, icons and screenshots are optional metadata. The Store never
invents a weekly ranking, verified-publisher badge, account requirement or
network permission. A package with no declared permissions is shown as
"None declared", not as a security claim. The official-store label only names
the canonical host; it is not a publisher or safety badge.

The native sidenav contains Discover, All apps and Installed Apps, followed by every
enabled source with its live status and app count, and Manage sources. All apps
uses a screenshot-led catalogue grid with contextual category chips: a wide
banner, icon/title/install row, two-line summary and rating/download/category
metadata, with no outer card shell. The catalogue is two columns at the native
window width and three columns when the content pane is wide. Search switches
to a denser result list. Installed Apps is an in-Store library of installed
applications. Its cards are the same list card as the catalogue but always
offer **View**, which opens the app detail page; the detail page is where
**Open** appears. System services are omitted. Narrow OS windows
replace the sidenav and titlebar search with the bottom island; Discover stacks
the spotlight copy over its artwork, and the row, collection and theme grids
collapse to one column. The detail page stacks its hero, preview, support facts
and source panel without hiding the install action. The content column remains
the scroll owner at every width.

Application detail is a page inside the Store rather than a metadata modal. A
compact back bar returns to the previous scroll position. The banner uses the
first screenshot as a blurred backdrop; the app icon sits at the far left, the
title/developer/category in the middle, and the install/open action at the right.
Summary, rating, downloads and version sit in a separate glance strip below the
banner rather than crowding the header. The developer name is a button that
opens a developer page: a matching blurred banner, the publisher name, app/source
counts and every matching app from the enabled sources. A developer page opened
from an app returns to that app; apps opened from the developer page return there.
A "What this app really needs" panel summarizes runtime, declared
permissions and source provenance in plain language, links through to the
permission and package detail sections, and explicitly notes when internet,
offline and account requirements are not declared by the source. These are
descriptive facts, not badges that imply more than the metadata says. Below it are a large preview with a "local by design" note, the
product summary, source-declared permissions, a "More from this source" list and
a sticky install/source-package panel. The signed-package verification note
remains visible beside the install action.

Recommendation titles, summaries, icons, screenshots, categories, ratings,
downloads, featured flags and permissions come from optional source metadata.
Missing or failed media falls back to the theme's monogram gradient. Source
errors remain visible, every configured source stays reachable in the sidenav,
and source settings remain available even when no index loads. Installation stays
on the signed-package path and is disabled when the install feature is unavailable.

## Sources

A source is an HTTPS URL to a JSON index. Sources are device-local settings and
can be added, disabled or removed in **Settings → Store sources**. The shell
does not fetch arbitrary source origins directly: its CSP is
`connect-src 'self'`, so source and package documents are retrieved through the
authenticated same-origin bridge:

```text
GET /api/v1/shell/store/fetch?url=https%3A%2F%2Fstore.example%2Findex.json
```

The bridge accepts HTTPS only, rejects embedded credentials and fragments, does
not follow redirects, applies a 15 second timeout and limits a document to
32 MiB. Source authors should serve JSON.

### Official and community stores

The Store labels a source as the **official store** only when its configured
index URL uses the canonical HTTPS host `store.rumahl.com` with no port and no
credentials. Every other source is labelled a **community store**. The label is
derived from the device-local source URL, never from the source's display name
or from index metadata, so a community source cannot claim the label for
itself.

The label appears in Settings → Store sources, the sources overview, the source
browser and app detail pages. Settings offers a one-click "Add official store"
action with the canonical index URL. Sources are still added explicitly; the
shell never adds one on its own. A community store uses exactly the same fetch
bridge, certificate policy and signed-package verification as the official
store. The label describes provenance, not safety.

### Index format

```json
{
  "storeVersion": 1,
  "name": "Example Store",
  "apps": [
    {
      "id": "com.example.notes",
      "title": "Notes",
      "version": "1.0.0",
      "summary": "A local-first notes app.",
      "publisher": "Example",
      "packageUrl": "https://store.example/packages/notes.package.json",
      "category": "Productivity",
      "rating": 4.8,
      "downloads": 18400,
      "featured": true,
      "permissions": ["Read personal files", "Show notifications"],
      "iconUrl": "https://store.example/media/notes-icon.png",
      "screenshots": ["https://store.example/media/notes-screen.png"]
    }
  ]
}
```

`packageUrl` may be relative to the index URL. It must resolve to HTTPS. App IDs
must be valid rumahl app IDs. The shell only displays source metadata; it never
executes source JavaScript or styles.

Optional metadata drives the storefront's editorial layout:

- `category` or `categories` (up to six strings) fill the category filter and
  the category tags on cards and detail pages.
- `rating` is a number from 0 to 5; `downloads` is a non-negative integer.
- `featured: true` is preferred for the cover carousel and The Edit. The chart
  and registry remain download/rating-driven so they do not become a second
  featured shelf.
- `permissions` is an optional list of human-readable permissions declared by
  the source. The detail page shows it as source metadata; the signed package
  manifest remains authoritative.
- `themes` is an optional list of theme entries (`id`, `title`, optional
  `version` and `packageUrl`, `summary`, `modes`, `categories`, `iconUrl`,
  `screenshots`, `featured`). The Store shows them as preview cards on Discover;
  installing and switching themes stays in Settings → Display → Themes.
  Settings → Updates checks installed theme versions against enabled sources and
  installs newer `packageUrl` theme JSON packages.
- `editorial` is an optional object with `featured`, `popular` and `recent`
  app-id lists, a `feature` object (`eyebrow`, `title`, `summary`, `cta`,
  `target`, `appIds`) and up to six `collections` (`id`, `title`, `summary`,
  `category`, `image`). It drives the Discover order and the editorial band.
  Unknown app ids are ignored. Both fields are optional; without them Discover
  falls back to featured flags, downloads and categories.
- `iconUrl` and `screenshots` must use the same origin as the index. They are
  fetched through `GET /api/v1/shell/store/image?url=…`, because the shell CSP
  only permits same-origin images. Only PNG, JPEG, WebP, GIF and AVIF are
  proxied, up to 8 MiB each. Invalid optional metadata is ignored; required
  fields fail the index.
- `requires` names the Store apps and reserved system capabilities a listing
  uses at runtime. Each entry may carry `appId`, `capability`, `role`
  (`runtime`, `service` or `component`) and `minVersion`. The Store resolves an
  app id within the same source first, then across enabled sources, and renders
  the result as requirement cards. Unknown requirements stay visible by id.
  This is discovery metadata only: the signed package manifest and the
  installer's capability resolution remain authoritative.
- `dependencies` is the plain-text form used by the public storefront's
  technical details. The example catalog generator emits it next to `requires`
  so a listing can be published to both surfaces without duplicating prose.

- `versionHistory` keeps every signed release with `version`, notes,
  `publishedAt`, `packageUrl`, `releaseNotesUrl`, `line`, `channel`, optional
  `security` and advisory metadata. The detail page shows the current release,
  a collapsible notes block and a searchable/filterable dialog for the full
  history. `releaseLines` adds maintained channels (`id`, `label`, `channel`,
  `version`, `status`, `maintained`, `recommended`, `until`, `packageUrl` and
  optional security data); the Store shows them when more than one line or a
  non-stable channel is maintained.
- `services` lists the containers a container app installs (`id`, pinned
  `image`, `kind`, `shareable`, `minVersion`, `fixedVersion`, `dependsOn`). The
  detail page renders them as "What it installs" cards and the list card shows
  the container count, matching the public storefront.
- `systemRequirements`, `supportedArchitectures`, `dependencies` and
  `integrations` feed the technical-details section, matching the public
  storefront fields.

- `ai: true` marks an app whose code and content were created entirely with AI.
  The Store shows a compact **AI** badge on cards and app details and lists the
  status explicitly in the metadata and App details sections. Native first-party
  apps can carry the same provenance through the shell's trusted metadata map
  (Pets is marked as fully AI-created).
- `infoBox` is an optional developer-authored callout for the app detail page:
  `{ "title": "Beta note", "body": "Markdown text", "tone": "info" }`. `title`
  and `tone` (`info` or `warning`) are optional; the body is bounded and
  rendered as safe Markdown. A plain string is accepted as the body. The Store
  renders it above the About section as a clearly attributed note from the
  developer. The legacy alias `developerInfo` is also accepted.
- `developer`, `maintainer`, `license` and `distribution` separate the software
  author from the package maintainer and state where the software comes from.
  `distribution` is optional descriptive metadata:

  ```json
  {
    "type": "upstream",
    "redistribution": false,
    "source": "https://dl.google.com/linux/chrome/deb/",
    "package": "google-chrome-stable",
    "terms": "https://www.google.com/chrome/terms/"
  }
  ```

  `type` is `bundled`, `upstream` or `external`. `bundled` means the source
  ships the package itself; `upstream` means the platform must obtain it from
  the vendor at install time; `external` only points at the vendor's own
  download page. `redistribution` records whether the source may redistribute
  the package. The Store shows the vendor origin and terms before an install.
  Index metadata is never executable and never authorizes a download: the
  signed package manifest and the platform's vendor-signature policy remain
  authoritative. The built-in Linux Runtime catalog is only the empty-state
  fallback; once a real source is configured, its signed Chrome and Edge
  packages install through the upstream rootfs flow. The first-party Linux
  Runtime listing is the shared platform component those browsers require.

The signed `package.json` may carry the same `distribution` object inside its
`app`. That copy is authoritative: the importer validates the type, HTTPS
source/terms/key URLs, vendor package name, key fingerprint and relative
executable path, and rejects `upstream` and `external` packages with a
structured `upstream-distribution-pending` error until the device has a vendor
download/verification policy. A store index can therefore advertise the
provenance, but it cannot turn an unsigned URL into an install path. `bundled`
packages continue through the normal signature and artifact checks.

The upstream flow uses the signed distribution as a data-only contract: the
platform adds the vendor apt repository with the pinned signing key, downloads
the named package through apt (so the vendor's signed repository metadata is
verified), extracts the `.deb` into a per-installation rootfs under the stream
supervisor's state, and starts the declared executable through the generic
Linux Runtime. The manifest never supplies a shell command or Dockerfile; only
the repository, package, key URL, key fingerprint and relative executable path
are data. The rootfs installer is
`scripts/upstream-rootfs.sh` and runs on the platform host; the VM adapter
mirrors the prepared rootfs into the engine container for development. A
production host can mount the same directory directly.

The image bridge uses the same authentication, certificate trust and redirect
policy as the JSON bridge. Cross-origin artwork is deliberately rejected so a
source cannot load images from an untrusted host behind the user's back.

### Certificate trust

The fetch bridge uses the normal web PKI. If a source presents an untrusted
certificate, the bridge performs a short TLS probe and answers with `428
Precondition Required` and a JSON body containing the host and the SHA-256
fingerprint of the leaf certificate. The Store explains the risk and asks the
user to trust it or cancel. A confirmed certificate is pinned per OS account and
host in `$RUMAHL_STATE_DIR/app-store-trust.json`; package URLs on the same host
use the same decision. If the certificate changes, the next fetch asks again.
Only the leaf fingerprint is pinned; TLS handshake signatures are still
verified. System-trusted certificates never trigger the prompt.

### Package document

A source package document is a JSON envelope carrying the same files as a
signed rumahl package directory:

```json
{
  "packageVersion": 1,
  "files": [
    { "path": "package.json", "content": "<base64>" },
    { "path": "package.sig.json", "content": "<base64>" },
    { "path": "frontend/index.html", "content": "<base64>" }
  ]
}
```

The shell validates the envelope, then sends the files through the existing
authenticated `POST /api/v1/shell/apps/import` endpoint. The Rust importer
verifies the detached Ed25519 signature and every payload digest against the
installed trust store, publishes the assets and executes the normal install
journal. A store cannot bypass package signatures or install permissions.

## Publishing a first-party listing

A first-party app is publication-ready when all of the following are true:

- The signed package manifest names the developer, runtime, lifecycle and any
  stream presentation or capabilities. The package is signed by a trust root
  the Store accepts; system packages use the separate `com.rumahl` publisher.
- The catalog entry carries the same identity and metadata as other apps:
  title, version, summary, description, release notes, categories, developer,
  maintainer, license, runtime, lifecycle, icon, screenshots and a compatible
  `packageUrl`.
- Artwork uses the same-origin raster formats the image bridge accepts (PNG,
  JPEG, WebP, GIF or AVIF). SVG is acceptable only for built-in Vite assets,
  not for remote catalog media.
- `requires` lists every app or reserved capability used at runtime, and
  `dependencies` carries the matching plain-text names for the public
  storefront. The provider listings themselves must be present in an enabled
  source so the cards can resolve.
- Vendor-distributed software declares `distribution` with
  `redistribution: false`, the vendor repository, package, key fingerprint,
  terms and relative executable. rumahl does not republish the vendor binary.

Catalog builders (in the Store or catalog repositories) validate that the
catalog and app directory stay in sync, sign every package, copy raster media
and emit the public catalog fields.

The production signing key is deliberately not in this repository. Local
development uses generated development and system trust keys under
`.rumahl-dev/keys`, which are gitignored. Publishing to `store.rumahl.com`
requires the production `com.rumahl` private key (or a deliberate trust-root
rotation); a local key can never impersonate the public catalog.

## Required apps and runtime components

A listing may show what it needs before installation. The Store renders the
`requires` array as compact cards with the provider's icon, role and summary;
selecting a card opens that provider's detail page when it is present in an
enabled source. The app list card also shows a small requirement count, in the
same place the container catalogue shows its container count.

The first-party Linux Runtime listings use this chain:

- Google Chrome, Microsoft Edge, Brave and Chromium require
  `com.rumahl.linux-runtime` as their `runtime`.
- `com.rumahl.linux-runtime` requires `com.rumahl.streaming` (capability
  `com.rumahl.streaming.v1`) as its `service`.
- The rumahl Display Engine is a shared system service and has no further app
  requirements.

The browser packages themselves still go through the upstream rootfs installer.
The Linux Runtime listing is the shared platform component that prepares the
per-installation rootfs; it is not a separate container image per browser.

## System component dependencies

A streamed app depends on the reserved capability `com.rumahl.streaming.v1`.
The package manifest may pin a minimum engine version in
`streamPresentation.minEngineVersion`. The installer resolves every required
system capability against the installed providers and checks the provider
version; when none is present or the provider is too old the import fails closed
with a structured `system-component-required` response (capability, component
app id, minimum version). The Store turns that response into an "additional
component required" dialog and offers `Install & Continue`: it installs the
provider through the normal system-app flow (including the system warning) and
retries the original install. System components may be installed in several versions side by side; the
Store's version list installs another version as a separate installation and
the capability resolver picks a provider that satisfies the dependent's minimum
version. A non-system app keeps the normal one-installation update model. The
component is shared by every compatible app. Settings lists installed system
services (including the rumahl Display Engine) as app entries with their own
management page, while the desktop and launcher keep services out of the app
grid. An app's Settings page shows the engine dependency and links to the engine
service.

Uninstall has the reverse check. `GET /api/v1/shell/apps/{id}/dependents` lists
the installed apps that require a capability only this app provides. The
Settings and Store uninstall dialogs show that list and call the uninstall with
`cascade: true`; the provider removes the dependents first and then the system
component, stopping their stream sessions first.

## Security boundaries

- Store sources are untrusted catalog/package providers.
- The Store app never runs source code; it renders bounded text metadata, uses
  same-origin-proxied media and falls back to generated monogram tiles when media
  is missing or fails.
- All package signatures and payloads are verified server-side before install.
- Store installs are allowed in Guided mode because they are explicit first-party
  actions from an index the user configured and every package is signature
  verified. Manual package-folder imports remain restricted to Advanced and
  Developer modes.
- The fetch bridge is authenticated and same-origin; it does not forward shell
  cookies to the source.
- Adding a source is an explicit user action. A source URL can still target a
  host reachable by the device, so only add sources you trust.

## Follow-up work

- server-side source allowlisting / reputation and private-network policy;
- source signing or transparency metadata for the index itself;
- source-aware app catalog updates;
- cached/signed source metadata for offline browsing.

## Store list actions

Catalogue and Installed Apps cards always open the app detail page and show
**View**. **Open** lives on the detail page next to uninstall, so every app has a
single, consistent navigation path before launch. System apps and services keep
their launch restrictions on the detail page.

## Product gallery and richer metadata

Discover also includes up to three category preview rails, each with up to six
apps and navigation into the full category. These are derived from source data.
The product header displays the actual publisher directly below the app name.
Apps by the same publisher (within the same source) are grouped in the detail
page; other source apps remain a separate section.

Indexes may optionally provide plain-text `description` (up to 12,000 characters)
and `releaseNotes` (up to 6,000 characters). The detail page falls back to summary
and omits release notes when absent. Text is rendered as text, never HTML.

Screenshot previews open a Store-scoped lightbox rather than an OS-level dialog.
It portals into the owning shell window and covers that window only, including its
titlebar, while the rest of the desktop remains untouched. The dark stage keeps
the screenshot's aspect ratio, with previous/next controls, arrow-key navigation,
thumbnails, fit/native-size zoom, a failed-image state and Escape to close. The
window's content and titlebar become inert, Tab cycles inside the viewer, and
focus returns to the opening control. All image URLs still pass through the
existing same-origin metadata validation and store image proxy.

## Store navigation

The prototype at https://store.rumahl.com/ informed the separation of browsing,
installed apps and package origins, not the visual styling. The current shell
keeps its own source-based model: Discover, All apps, Categories, Installed
Apps, and Source overview. The overview explains enabled catalogs versus local installation
and lists enabled, failed and disabled sources. The prototype's separate registry,
themes and update services are not implied by this catalog interface.

Category overview includes every category present in enabled catalogs; Discover
limits its featured category rail separately. Catalog searches retain the current
source/category scope, with removable filter chips. Library search stays within
installed apps, including when no source is configured. Catalog-backed library
entries provide details as well as Open.

The titlebar search is a ranked live preview over the enabled catalogs. It shows
up to six app entries with icon, title, summary and System/Installed badges, is
keyboard navigable, and only opens the full result page on Enter or "View all
results". Typing in the preview never changes the underlying Store page by
itself; the search page remains the full, source/category-scoped result view.
The public storefront uses the same interaction backed by `/api/search`.

Product pages retain their parent selection, query and return scroll position.
Their back action names that context. Section jumps use per-instance IDs so two
Store windows do not share anchor destinations. A source action opens the actual
catalog that supplies the selected package.
