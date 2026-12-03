# Security policy

## Reporting a vulnerability

Report security issues privately through
<https://www.rumahl.com/security>. Do not open a public issue or pull request
for a vulnerability.

Include the affected component (OS image, platform service, shell, store, app
package or signing/trust path), the version or build ID, reproduction steps and
the impact. Remove passwords, tokens, private keys and personal data from logs.

## Supported versions

The latest release image is supported. Development branches, local builds and
older images may contain known issues and do not receive security backports.

## Scope

- The rumahl OS image, platform services and shell.
- The store, catalog and trust/signature verification.
- App packages and the bridge permission checks.
- The catalog and release automation in `rumahl/apps`.

The security contact is also the private route for a publisher-key compromise
or a suspected catalog rollback.

## Disclosure

We coordinate the fix and disclosure with the reporter. Please leave reasonable
time for a release before publishing details.
