# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Two audiences carry equal weight in design decisions:

- **Household members** use a shared rumahl device for everyday tasks: signing
  in to their own account, launching apps, managing personal files, and
  adjusting appearance and device settings. They should not need to understand
  the platform's permission or runtime model.
- **Operators and administrators** (Owner, Administrator, Manager) install and
  manage apps, review permissions and grants, create accounts, manage sessions,
  and read the audit log. They need transparent system state and safe, explicit
  control.

App developers are a secondary workflow audience: they build, sign, and install
packages through the development path, but they are not the primary shell user.

## Product Purpose

rumahl OS is a local-first operating system and application platform for the
home. It runs self-hosted applications while accounts, app permissions,
storage, and system operations stay under the control of the local device.

Success for the current milestone is one coherent end-to-end path: an app is
built and signed, installed on the device, appears in the catalog, and can be
used by a household member under the platform's permission model.

## Positioning

Applications operate through platform capabilities rather than direct host
access, and first-party and third-party apps use the same platform contracts.
The combination — local accounts with a built-in OpenID Provider, a signed app
installation path, per-app isolation, and a platform that owns permission,
resource, and audit decisions — is the mechanism a neighboring product could
not truthfully copy.

## Operating Context

- A shared home device, currently a QEMU x86-64 Buildroot image that boots the
  browser-based shell over HTTPS. The shell is a web application served from the
  device.
- Multiple local accounts on one device, with explicit account selection and
  desktop sessions. Account roles: Standard, Manager, Administrator, Owner.
- A desktop with windows, dock, launcher, app catalog, and shell surfaces, plus
  a mobile launcher mode. Installed apps run in isolated app hosts rather than
  in the shell realm.
- A native Store with source management, signed packages, install/open actions,
  and per-app settings. Store sources are deliberately source-agnostic.
- Personal files per account, with per-file and per-account storage limits.
  Downloads never execute inside the shell.
- Local sign-in and OIDC work without Internet access; a future cloud identity
  stays optional.
- Development runs the real platform, SQLite accounts, and the React shell
  behind one HTTPS origin at `https://localhost:8443`. A separate `.rumahl-dev`
  state directory keeps development data away from an installed system.

## Capabilities and Constraints

Confirmed:

- Local accounts, sessions, roles, account status, recovery metadata, and an
  audit log.
- A built-in OpenID Connect provider for installed apps. Nextcloud is an
  interoperability target, not a special identity authority.
- Signed app packages, store sources, an app catalog, install/open, per-app
  settings, and permission declarations.
- Installed app runtimes: web, native, and container. Apps are isolated; the
  platform service never talks to Docker directly.
- Device-, browser-profile-, and account-scoped shell preferences with explicit
  precedence.
- German and English UI locales.

Binding constraints:

- Apps receive no direct access to privileged host functions.
- Missing permissions always result in denial. A restart or broken session must
  not grant additional rights.
- A permission request is not a permission grant; a capability is not a
  contribution.
- Every relevant operation has an identity before privileged work runs.
- Resources are logical references, not host paths.
- First-party apps use the same platform contracts as third-party apps.
- Privileged OS operations are performed by isolated services.
- The platform is under active development and is not intended for production
  use.

Open: the production hardware target, signed-update/A/B boot verification, TPM
provisioning, and installer media are not settled. Do not present them as
available.

## Brand Commitments

- The product is **rumahl OS**; the name is set lowercase as "rumahl".
- The rumahl wordmark, the "r" logomark, and the brand green are protected
  marks. The visual identity and trade dress of the shell are part of the
  brand.
- Forks must rename the product and remove rumahl branding. Truthful references
  such as "based on rumahl OS" are allowed.
- Voice: calm, factual, and concise. Prefer plain system language over
  marketing tone; do not invent claims, rankings, or endorsements.
- UI copy exists in German and English and should stay equivalent.

## Evidence on Hand

- Product and architecture documentation: `README.md`, `ARCHITECTURE.md`,
  `docs/architecture/`, `design-qa.md`.
- Working shell surfaces: Files, Pets, Store, Settings, the desktop, the
  launcher, and the administration views.
- A development install path: `scripts/dev-install-app.sh`,
  `pnpm --dir frontend dev:app`, package signing, and an installed-app host.
- Playwright and visual QA evidence referenced from `design-qa.md`; theme
  contrast is covered by tests at WCAG AA.
- No real customer testimonials, case studies, press, production deployments,
  or benchmark claims. Do not fabricate them.

## Product Principles

1. **Local-first by default.** The device and its accounts remain authoritative;
   cloud identity is optional and never required for local sign-in.
2. **Capabilities, not host access.** Every app asks the platform; the platform
   decides and enforces.
3. **One contract for every app.** First-party apps earn no shortcuts around the
   same boundaries third-party apps follow.
4. **Everyday clarity, operator control.** A household member should never need
   the permission model to use an app; an operator should always be able to see
   and change it.
5. **Fail closed.** Uncertainty, missing permission, or a broken session resolves
   to denial, never to a silent grant.

## Accessibility & Inclusion

- Theme and accent contrast is tested against WCAG AA.
- The shell supports keyboard operation for windows and the command palette,
  and a reduced-motion / animations-off preference.
- German and English locales are maintained together; user-facing copy should
  not assume technical vocabulary.
