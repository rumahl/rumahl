# App store and sources

Status: native Store shell app, source management and signed-package install
path. The store is deliberately source-agnostic.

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

The app follows native Settings metrics rather than the standalone prototype
scale: a 238px sidenav, 39px navigation rows, 30–38px content padding, a
38–54px editorial heading and 12px body copy. Search fields, filter chips and
buttons use the Settings control scale. The sidenav and content are two
independent panes: the sidenav stays fixed while the content column owns its
scroll position. Editorial content is capped at 1320px and centred when the
window is wider. The shared hero uses a 280–340px landscape banner, the featured
row keeps five columns down to 840px and then steps to three, two and one; the
collection row uses three cards until 660px.

Discover is one editorial composition shared with the web storefront:

- The large hero renders the catalog's shared `editorial.hero` (eyebrow, title,
  summary, CTA and landscape artwork). The CTA scrolls to Featured Apps, opens
  All apps, or selects a category. A source without editorial falls back to the
  lead app's screenshot and summary.
- Featured Apps is a five-column icon/title/summary grid. It follows
  `editorial.featured`, then source `featured` flags and the ranked catalog.
  Cards open the app page; install/open stays on the detail and search surfaces.
- Popular now and New arrivals are rank rows ordered by `editorial.popular` and
  `editorial.recent`, with the catalog as a fallback.
- The tinted editorial band uses `editorial.feature` and its app icon set.
- Curated Collections is a three-card row using `editorial.collections` and their
  shared artwork. Each card selects its category. A source without editorial
  gets collections derived from its top categories.
- A trust footer closes the page. Empty sections are omitted.
- The hero, cards and collections read only RUI/Ground tokens. No RWDS green is
  hard-coded; custom themes (light, dark, glass or solid) change the surface and
  accent roles without changing the hierarchy.

The native sidenav contains Discover, a Categories section (All apps plus the
top categories and All categories when needed), My apps, and Sources. All apps
uses the compact catalogue grid with contextual category chips. Search switches
to a denser result list. My apps is an in-Store library of installed
applications with open actions. Narrow OS windows replace the sidenav and
titlebar search with the bottom island; the editorial hero and product panels
stack, and the featured row steps down to two and one columns.

Application detail is a page inside the Store rather than a metadata modal. A
compact back bar returns to the previous scroll position. The identity header is
a full-width surface with the app icon, category/version, title, publisher,
summary, metadata and install/open actions. Below it, a large screenshot gallery
is the first content block; every image opens the Store-scoped lightbox. About,
release notes, permissions, developer and source panels fill the main column; the
sticky aside holds install/open, source/package facts and the signed-package
note. The developer name opens a developer page that returns to the app, and apps
opened from the developer page return there. On narrow windows the identity and
aside stack without hiding the install action. The structure follows the
identity → screenshots → product details → related apps rhythm of a modern
self-hosted app catalogue, while every surface and control is native RUI.

Recommendation data stays source-owned: featured flags, ratings, downloads,
categories, icons and screenshots are optional metadata. The Store never
invents a weekly ranking, verified-publisher badge, account requirement or
network permission. A package with no declared permissions is shown as
"None declared", not as a security claim.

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

### Index format

```json
{
  "storeVersion": 1,
  "name": "Example Store",
  "editorial": {
    "hero": {
      "eyebrow": "Featured",
      "title": "A quieter home",
      "summary": "Apps for your home and your work.",
      "cta": "Explore the collection",
      "target": "featured",
      "image": "https://store.example/editorial/hero.webp"
    },
    "featured": ["com.example.notes"],
    "collections": [{
      "id": "home",
      "title": "A better home server",
      "summary": "Core apps for a capable, private home.",
      "category": "All Apps",
      "image": "https://store.example/editorial/collection.webp"
    }]
  },
  "apps": [
    {
      "id": "com.example.notes",
      "title": "Notes",
      "version": "1.0.0",
      "summary": "A local-first notes app.",
      "publisher": "Example",
      "packageUrl": "https://store.example/packages/notes.package.json",
      "sourceUrl": "https://github.com/example/notes",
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

The public web storefront may also publish `showcase` and
`showcaseEditorial`: real projects shown as example listings. They are separate
from `apps`, are labelled in the web UI and are ignored by the OS installer. The
native Store never installs or lists them. The default public source still
contains only the signed `apps` array.

Optional metadata drives the storefront's editorial layout:

- `category` or `categories` (up to six strings) fill the category filter and
  the category tags on cards and detail pages.
- `rating` is a number from 0 to 5; `downloads` is a non-negative integer.
- `featured: true` is the fallback ordering when a source does not provide
  shared editorial content.
- `editorial` is the optional shared discovery block: one hero, ordered
  featured/popular/recent app lists, an optional feature band and up to six
  collections. The web storefront and the native Store consume the same block;
  a source may omit it.
- `sourceUrl` is an optional HTTPS link to the app's source repository. The
  detail page shows it beside the package and publisher facts.
- `permissions` is an optional list of human-readable permissions declared by
  the source. The detail page shows it as source metadata; the signed package
  manifest remains authoritative.
- `iconUrl` and `screenshots` must use the same origin as the index. They are
  fetched through `GET /api/v1/shell/store/image?url=…`, because the shell CSP
  only permits same-origin images. Only PNG, JPEG, WebP, GIF and AVIF are
  proxied, up to 8 MiB each. Invalid optional metadata is ignored; required
  fields fail the index.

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

### Signed preview and install consent

`POST /api/v1/shell/apps/preview` performs the same origin, session, OS-mode and
install-policy checks as import, stages the envelope in a private directory,
verifies the detached signature and every payload digest, and returns a bounded
description derived only from the signed manifest: app id, title, version,
publisher, signing key, manifest SHA-256, runtime, lifecycle, permissions,
settings, file count/size, container artifact/endpoint facts and native
artifact/ABI facts. It does not
install, publish assets, import an image or write app state. The response also
carries a CSPRNG token bound to the user, browser session, runtime and exact
manifest digest; tokens expire after five minutes and are single-use.

The Store calls preview before every install. Web packages continue without an
extra consent step. Container and native packages require the token on
`POST /api/v1/shell/apps/import`: the server re-verifies the uploaded bytes,
compares the manifest digest and consumes the token before installing. Missing,
expired, reused or mismatched consent returns `409` with
`{"error":"preview-required"}`; a package changed after preview therefore
cannot be installed under the old decision. Native packages preview as
installable only when the validator accepts the single signed artifact and its
ABI matches the host; the device trust policy is still enforced at install.

The container consent dialog shows the signed facts and runtime-specific warnings:
per-install isolated network, whether the manifest declares egress
(`com.rumahl.os.network`), local bridge reachability, image not independently
signed, always-on lifecycle, missing health check, and settings not delivered
into the container. Native warnings state the sandbox, headless lifecycle and
network mode. Store index metadata (including `fullAccess`) is never the basis
for the warning; only the verified manifest is.

### Container and native packages

A container package either embeds a Docker/OCI archive (`docker save`) as a
`container-artifact`, or declares one or more `runtime.services` with
digest-pinned registry images. Embedded images are imported into the local
daemon; registry images are pulled by the supervisor at install time and
verified by their immutable `sha256:` digest. Registry credentials are not
supported; catalog images are public. The signed manifest may declare one HTTP
endpoint (`port`, `path`, `health`) and, for a service, the service id that owns
it; the app host proxy and readiness contract are described in `app-hosting.md`.
Embedded packages larger than the HTTP import body (32 MiB) or the store package
document (44 MiB) must be installed locally through Advanced import; the
container image archive itself is capped at 64 MiB. Registry packages are a few
kilobytes because the images stay in their registry.

Multi-service packages declare `runtime.services`, per-service environment,
persistent volumes, published host ports, a small capability/device allowlist,
and optional host networking. `secret` environment entries are generated once
per installation and shared by services that reference the same name. The
consent preview is derived from the signed manifest, so it shows the services,
images, ports and capabilities before anything is pulled.

A service entry can name a stable `serviceKind` and set `sharing` to
`optional` (default) or `unsupported`. A standalone service package adds the
signed `app.service` provider block with a `kind` and a `database` or `keyspace`
isolation mode. When the user allows shared services, the supervisor finds a
running provider of the same kind, removes the consumer's private service from
its stack, connects the provider to the consumer network under the consumer's
service id, and injects per-app credentials. PostgreSQL gets a deterministic
database and role; cache providers get a deterministic keyspace index. Apps
that ship a fork or need a custom image declare `unsupported` and keep their
private service. An existing installation keeps the mode it was installed
with, so updates do not silently move an app between private and shared.

Native packages carry one signed `native-artifact` (path plus target ABI).
The validator accepts them; the preview reports the artifact path, size,
SHA-256 and ABI, and flags a foreign ABI as uninstallable. The device policies
`rumahl.apps.native_enabled` (default off) and `rumahl.apps.native_publishers`
(default none) stay default-deny. With both gates open, the platform stages the
executable through the supervisor's native artifact socket and the runtime
starts it in a bubblewrap sandbox. Without either gate the importer records
`NativeTrustDenied` or `NativePublisherNotAllowed` before touching app state.
Native apps are headless: their tile opens the management page, where Start,
Stop and Restart control the sandboxed process.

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

## Local example store

`scripts/dev-example-store.sh` builds and signs twenty example apps, writes the
index/package documents and starts a local HTTPS server. If Playwright is
available it also captures an icon and screenshot for every app so the media
bridge and editorial layout can be tested; otherwise the store falls back to
generated monogram artwork. Its certificate is self-signed, so the Store shows
the certificate prompt once. The signing key is added to the development trust
store used by the app importer.

## Follow-up work

- server-side source allowlisting / reputation and private-network policy;
- source signing or transparency metadata for the index itself;
- update/uninstall flows and a source-aware app catalog;
- cached/signed source metadata for offline browsing;
- an explicit `fullAccess` trust decision derived from the signed manifest, not
  from untrusted store index metadata;
- certification review and a supported update/support promise;
- stopping already-running native processes when their publisher is revoked.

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

The public store at https://store.rumahl.com/ provides the storefront and the
catalog/communication API at `/api/catalog`. App and theme packages are downloaded and updated from
github.com/rumahl/apps; the storefront/API implementation is a separate repository.
The web storefront uses RWDS; the native Store uses RUI. Both consume the same
catalog and the same optional `editorial` block, so the hero, featured apps,
rank rows, feature band and collections stay identical without sharing a visual
component implementation.

On a fresh profile the native Store starts with the public catalog source, so
the public App Store is available without adding a source by hand. The source
remains removable; it is a default, not a permission bypass.

The web storefront hands installation off to the local OS. Its action reads
`Get it on rumahl OS` until the browser has a saved device origin, then `Install`.
With a saved origin it shows a redirect modal and continues automatically.
Apps navigate to `/app/store?app=<id>`; themes open
`/settings/display/themes`. The Store opens the matching detail page after the
catalog loads. App pages name the publisher and the account that submitted the
listing, and the publisher name links to a page with every app from that
publisher. This deep link only selects an existing catalog entry: it never
installs automatically and it never adds a store source from the URL. The
shell keeps its source-based model: Discover, Categories, My apps, and Source
overview. The overview explains enabled catalogs versus local installation and
lists enabled, failed and disabled sources. Apps and themes share the same
public catalog.

Category overview includes every category present in enabled catalogs as rich
collection cards. Catalog searches retain the current source/category scope,
with removable filter chips. Library search stays within installed apps,
including when no source is configured. Catalog-backed library entries provide
details as well as Open.

Product pages retain their parent selection, query and return scroll position.
Their back action names that context. Section jumps use per-instance IDs so two
Store windows do not share anchor destinations. A source action opens the actual
catalog that supplies the selected package.
