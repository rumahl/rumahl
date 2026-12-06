# App resource operations

Status: durable operation state machine, SQLite journal, restart-safe install,
update and uninstall execution, resumable install/update compensation,
authenticated Buildroot runtime-provider channel, a replaceable hardened Docker
target, an independently restarted runtime-supervisor process with
installation-bound runtime-secret materialization, and signed package
verification/import behind the image resolver implemented. Static web and container packages update in
place; native updates remain unsupported because native runtimes have no import
path.

## Purpose

Installing, updating, or uninstalling an app crosses persistence boundaries:

- the platform snapshot;
- optional app databases;
- a prepared and activated runtime instance;
- an optional OIDC client and runtime-secret delivery.

These resources cannot share one database transaction. rumahl therefore uses
a durable operation journal. The journal does not claim that independent
providers are atomically committed. It records enough progress to determine
whether an interrupted operation must continue forward, reconcile an
ambiguous step, or compensate already applied steps.

## Plans

`AppOperation::for_app` derives the resource plan only from validated app
declarations. The current install order is:

```text
optional app databases
prepare runtime instance and secret namespace
optional OIDC client
activate runtime instance
platform snapshot
```

Every app receives the two runtime steps. An app that declares neither optional
feature is still prepared and activated before its platform snapshot is
published. Database use never creates an OIDC step, and OIDC use never creates
a database step. The platform snapshot is always last, so live durable platform
state cannot advertise resources whose provider step has not completed.

Uninstall uses its own safe order: stop the runtime, revoke and remove runtime
secrets, remove the prepared runtime, retain databases, then persist the
removed snapshot. Install compensation naturally performs the equivalent work
in reverse install order.

The same journal model supports install, update, and uninstall operations.
Execution policy remains operation-specific: an install or update can
compensate on a terminal provider failure, while a security-sensitive uninstall
normally continues forward until data access is retained and credentials are
revoked.

## Updates

An update keeps the installation identity, grants and private data. It is
accepted only when the new manifest:

- declares the same app id and publisher id;
- has a strictly newer `major.minor.patch` version;
- keeps the same runtime kind;
- leaves the database declarations and the OIDC client declaration unchanged.

The update plan follows the install order. The runtime step first deactivates
and removes the previous runtime, then prepares the new one. The database step
copies the active application databases aside before it verifies the new
bindings. After activation, the runner probes the runtime provider's health.
The platform snapshot stays the final step.

A health failure, or an explicit `compensate_update`, reverses the touched
steps in plan order: deactivate the new runtime, remove it, restore the previous
runtime, restore the database backup, and keep the previous live platform
state. Recovery replays an interrupted update forward and an interrupted
update compensation in reverse; the previous app remains in the durable
snapshot until the new snapshot commits.

Static web and container packages are imported through `install_or_update`.
When the catalog already installed the app id, the importer replaces the
installation-scoped web asset tree atomically after the update commits.
Container images are staged under the installation and the **app version**, so
the update prepare waits for the new version's image; a failed or rolled-back
update resolves the previous version's image from its own directory. Native
updates remain rejected because native runtimes have no import path.

Existing developer installations that still use the old flat
`<installation>/image-reference` layout need one reinstall; the resolver no
longer guesses which app version an unversioned reference belongs to.

## Crash-visible states

Every resource step is one of:

```text
pending
applying
applied
compensation-pending
compensating
compensated
```

The journal stores `applying` before invoking a provider and `applied` after
the provider confirms success. A crash in between is deliberately ambiguous;
startup reconciliation must inspect the provider and complete the same
idempotent action instead of guessing that it failed.

Compensation is recorded in reverse plan order. A step that was never touched
remains `pending`, while an applied or ambiguous step becomes
`compensation-pending`. Completion is allowed only after no compensation work
remains.

Operations have the phases `applying`, `committed`, `compensating`, and
`compensated`. Only committed and compensated operations are terminal.

## Concurrency and persistence

Every state transition increments an operation revision. The
`AppOperationRepository` contract requires an optimistic compare-and-swap
against the immediately preceding revision. A stale process therefore cannot
overwrite recovery progress made by another process.

`SqliteAppOperationRepository` persists an operation, its validated target app,
and all ordered resource steps in one `IMMEDIATE` SQLite transaction with WAL
and `synchronous=FULL`. Persisting the target is essential: before the final
platform snapshot exists, an `InstallationId` alone cannot reconstruct the
manifest and derived registries after a process restart. Existing journals are
migrated with a nullable target column and an expanded runtime-resource
constraint. The runner rejects incomplete legacy plans that lack the runtime
preparation/activation boundary instead of delivering secrets to a namespace
that may not exist.

The repository lists incomplete operations in stable start order for startup
recovery. Stored targets, identifiers, and states are parsed back through the
core constructors; invalid or unknown data fails closed.

## Operation runner

For install, `rumahl-app-operations::AppOperationRunner`:

1. create the journal entry before the first external side effect;
2. persist `applying` before and `applied` after each participant call;
3. invoke the implemented idempotent SQLite database reconciliation and
   prepare an isolated runtime without starting app code;
4. run secret-safe OIDC registration recovery and deliver a confidential OIDC
   secret through an idempotent privileged runtime channel;
5. activate the prepared runtime only after secret delivery succeeds;
6. store the platform snapshot as the final resource step;
7. commit the journal and only then publish cloned in-memory `PlatformState`.

If a provider or delivery attempt fails, the operation remains in its durable
`applying` state. Startup recovery reconstructs the staged installation from
the journal target and replays the ambiguous participant. Runtime delivery is
keyed by operation, installation, and client identity, so the same recovered
secret is acknowledged while a changed value must fail closed.

The SQLite integration test interrupts the first secret delivery, drops every
repository, reopens the journal, database provider, OIDC repository, snapshot
repository, and encrypted secret store, then completes the same installation
with the same client identity and secret digest.

For uninstall, the runner stages removal from platform state and grants, then:

1. deactivates the runtime so app code can no longer consume credentials;
2. removes runtime OIDC material, revokes the active client, and deletes the
   encrypted client secret;
3. removes the prepared runtime and its namespace;
4. moves app databases to retained, inaccessible storage;
5. stores the removed platform snapshot;
6. commits the journal before publishing the staged state and grants.

An interrupted uninstall always resumes forward. Its provider actions are
idempotent, including retained databases and already-removed credentials. The
SQLite integration test injects a failure during runtime-secret removal,
reopens every repository, and verifies that the same uninstall commits.

Install failures remain `applying` until the caller either retries them or
explicitly classifies them as terminal through `compensate_install`. That
transition is durable. Compensation replays the touched resources in reverse
order, stores each compensation transition, and publishes removed state only
after the operation reaches `compensated`. Startup recovery also resumes an
interrupted compensation.

## Remaining integration

- a native runtime import path and versioned native artifact handoff;
- migration of pre-versioning flat container image references (reinstall is
  the current documented path);
- database schema migration policy for manifests that change database
  declarations (updates currently require unchanged declarations);
- the higher-level policy that classifies an install or update failure as
  retryable or terminal before invoking compensation;
- audit events without secrets, credentials, or database queries.

Provider-specific credentials, filesystem paths, and connection types remain
outside this operation model.
