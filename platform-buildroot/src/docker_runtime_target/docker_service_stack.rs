use super::*;

use crate::runtime_provider::SharedServiceBinding;
use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, UdpSocket};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, chown};
use std::path::Path;
use std::thread;
use std::time::Instant;

use rumahl_core::{
    ContainerCapability, ContainerEnvironmentValue, ContainerNetwork, ContainerPortProtocol,
    ContainerService, ContainerUser, RuntimeEntrypointId,
};

const SERVICE_SECRET_DIRECTORY: &str = ".rumahl-secrets";
const SERVICE_SECRET_BYTES: usize = 32;
/// Capabilities needed by ordinary container entrypoints to chown their data
/// volume and drop privileges to the image user. The container still drops all
/// other capabilities, runs with no-new-privileges and has no host devices.
const BASE_CONTAINER_CAPABILITIES: &[&str] = &[
    "CHOWN",
    "DAC_OVERRIDE",
    "FOWNER",
    "SETUID",
    "SETGID",
    "KILL",
];
const HERMES_APP_ID: &str = "com.nousresearch.hermes.server";

impl<R> DockerRuntimeTarget<R>
where
    R: DockerImageResolver,
{
    pub(super) fn prepare_stack(
        &self,
        spec: &RuntimeInstallationSpec,
        progress: &RuntimeProgressReporter,
    ) -> Result<RuntimeControlTargetOutcome, DockerRuntimeTargetError<R::Error>> {
        let (fingerprint, sources) = super::spec_fingerprint_and_sources::<R::Error>(spec)?;
        let installation_id = spec.identity().installation_id();
        progress(2, "Preparing app runtime");
        if let Some(name) = self.matching_stack(spec, &fingerprint)? {
            if !name.is_empty() {
                self.apply_stack_memory_limits(spec)?;
                progress(100, "App runtime is already prepared");
                return Ok(RuntimeControlTargetOutcome::Accepted {
                    state: self.stack_state(installation_id)?,
                    changed: false,
                });
            }
            // Managed containers for this installation are stale: an OS or
            // app update changed the runtime specification, or a legacy
            // single container must become the current service stack. The
            // persistent volumes live under /apps, so recreating containers
            // keeps all app data while migrating the runtime in place.
            progress(3, "Replacing outdated app runtime");
            self.stop_managed(installation_id)?;
            if !self.remove_outdated_managed(installation_id)? {
                return Ok(RuntimeControlTargetOutcome::Conflict);
            }
        }

        let shared_ids = shared_service_ids(spec);
        let services: Vec<&ContainerService> = spec
            .runtime()
            .services()
            .iter()
            .filter(|service| !shared_ids.contains(service.id().as_str()))
            .collect();
        if services.is_empty() || services.len() != sources.len() {
            return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
        }

        // Validate and create every service volume before Docker sees a
        // container. A path outside the app root aborts the whole stack.
        progress(4, "Preparing app storage");
        let mut mounts = HashMap::new();
        let mut volume_paths = HashMap::new();
        for &service in &services {
            let (service_mounts, paths) = self.service_mounts(spec, service)?;
            mounts.insert(service.id().as_str().to_owned(), service_mounts);
            volume_paths.insert(service.id().as_str().to_owned(), paths);
        }

        let any_bridge = services
            .iter()
            .any(|service| service.network() == ContainerNetwork::Bridge);
        let (network, network_created) = if any_bridge {
            self.ensure_network(installation_id, spec.network_egress())?
        } else {
            (String::new(), false)
        };
        let (namespace, namespace_created) = self.ensure_namespace(installation_id)?;
        let channel_mount = self.channel_mount()?;

        let mut created = Vec::new();
        let service_count = services.len().max(1) as u16;
        let outcome = (|| {
            for (index, (service, source)) in
                services.iter().copied().zip(sources.iter()).enumerate()
            {
                let slot = index as u16;
                let pull_start = 8 + slot * 62 / service_count;
                let pull_span = 62 / service_count;
                let upstream = progress.clone();
                let mapped: RuntimeProgressReporter = Arc::new(move |percent, detail| {
                    upstream(
                        (pull_start + (u16::from(percent) * pull_span / 100)) as u8,
                        detail,
                    );
                });
                let image = self
                    .image_resolver
                    .resolve_image_with_progress(spec, *source, &mapped)
                    .map_err(DockerRuntimeTargetError::ImageResolution)?;
                self.adjust_volume_permissions(
                    service,
                    volume_paths
                        .get(service.id().as_str())
                        .map(Vec::as_slice)
                        .unwrap_or(&[]),
                    image.as_str(),
                )?;
                progress(
                    72 + slot as u8 * 8 / service_count as u8,
                    "Creating app container",
                );
                let name = stack_container_name(installation_id, service);
                let mut arguments = self.service_create_arguments(
                    spec,
                    service,
                    &name,
                    &fingerprint,
                    &image,
                    &network,
                    &namespace,
                    channel_mount.as_deref(),
                    mounts
                        .get(service.id().as_str())
                        .expect("every service has a mount list"),
                )?;
                if let Some(command) = self.service_command(service) {
                    arguments.extend(command);
                }
                self.run_checked("container create", &arguments)?;
                created.push(name);
            }
            Ok(())
        })();

        if let Err(error) = outcome {
            for name in created.into_iter().rev() {
                let _ = self.run_checked("container remove", ["container", "rm", name.as_str()]);
            }
            if network_created {
                let _ = self.run_checked("network removal", ["network", "rm", network.as_str()]);
            }
            if namespace_created {
                let _ = remove_namespace_if_empty::<R::Error>(&namespace);
            }
            return Err(error);
        }
        progress(96, "App runtime prepared");

        Ok(RuntimeControlTargetOutcome::Accepted {
            state: AppRuntimeInstallationState::Prepared,
            changed: true,
        })
    }

    fn apply_stack_memory_limits(
        &self,
        spec: &RuntimeInstallationSpec,
    ) -> Result<(), DockerRuntimeTargetError<R::Error>> {
        let installation_id = spec.identity().installation_id();
        let shared_ids = shared_service_ids(spec);
        for service in spec
            .runtime()
            .services()
            .iter()
            .filter(|service| !shared_ids.contains(service.id().as_str()))
        {
            let name = stack_container_name(installation_id, service);
            self.set_container_memory_limit(&name, stack_service_memory_limit(spec, service))?;
        }
        Ok(())
    }

    pub(super) fn ensure_stack_mounts(
        &self,
        spec: &RuntimeInstallationSpec,
    ) -> Result<(), DockerRuntimeTargetError<R::Error>> {
        let _ = self.channel_mount()?;
        let shared_ids = shared_service_ids(spec);
        for service in spec
            .runtime()
            .services()
            .iter()
            .filter(|service| !shared_ids.contains(service.id().as_str()))
        {
            let (_, paths) = self.service_mounts(spec, service)?;
            self.adjust_volume_permissions(service, &paths, service.image().as_str())?;
        }
        Ok(())
    }

    /// Connects each shared provider container to the consumer's private app
    /// network with the consumer service id as DNS alias (`database`, `cache`).
    fn ensure_shared_service_connections(
        &self,
        spec: &RuntimeInstallationSpec,
        network: &str,
    ) -> Result<(), DockerRuntimeTargetError<R::Error>> {
        let mut providers: HashMap<String, (InstallationId, Vec<String>)> = HashMap::new();
        for binding in spec.shared_services() {
            let name = provider_container_name(binding);
            let entry = providers
                .entry(name)
                .or_insert_with(|| (binding.provider_installation_id(), Vec::new()));
            let alias = binding.service_id().as_str().to_owned();
            if !entry.1.contains(&alias) {
                entry.1.push(alias);
            }
        }
        for (provider_name, (provider_installation, mut aliases)) in providers {
            aliases.sort();
            match self.container_state_by_name(&provider_name, &provider_installation) {
                Ok(AppRuntimeInstallationState::Active) => {}
                _ => {
                    return Err(DockerRuntimeTargetError::SharedServiceUnavailable(format!(
                        "shared service container '{provider_name}' is not running"
                    )));
                }
            }
            let format = "{{json .NetworkSettings.Networks}}";
            let raw = self.run_checked(
                "container inspect",
                [
                    "container",
                    "inspect",
                    "--format",
                    format,
                    provider_name.as_str(),
                ],
            )?;
            let networks: serde_json::Value = serde_json::from_str(&raw)
                .map_err(|_| DockerRuntimeTargetError::InvalidOutput("container inspect"))?;
            let current = networks
                .get(network)
                .and_then(|value| value.get("Aliases"))
                .and_then(|value| value.as_array());
            let connected = current.is_some();
            let aliases_present = current.is_some_and(|current| {
                aliases.iter().all(|alias| {
                    current
                        .iter()
                        .any(|value| value.as_str() == Some(alias.as_str()))
                })
            });
            if connected && aliases_present {
                continue;
            }
            if connected {
                self.run_checked(
                    "network disconnect",
                    ["network", "disconnect", network, provider_name.as_str()],
                )?;
            }
            let mut arguments = vec!["network".to_owned(), "connect".to_owned()];
            for alias in &aliases {
                arguments.push("--alias".to_owned());
                arguments.push(alias.clone());
            }
            arguments.push(network.to_owned());
            arguments.push(provider_name);
            self.run_checked("network connect", &arguments)?;
        }
        Ok(())
    }

    fn disconnect_shared_containers(
        &self,
        network: &str,
    ) -> Result<(), DockerRuntimeTargetError<R::Error>> {
        let Ok(output) = self.run_checked(
            "network containers",
            [
                "network",
                "inspect",
                "--format",
                "{{range .Containers}}{{.Name}}\n{{end}}",
                network,
            ],
        ) else {
            return Ok(());
        };
        for name in output.lines().filter(|name| !name.is_empty()) {
            if !name.starts_with(CONTAINER_NAME_PREFIX) {
                continue;
            }
            if self
                .inspect_label(name, MANAGED_LABEL)
                .is_ok_and(|managed| managed == "true")
            {
                let _ = self.run_checked(
                    "network disconnect",
                    ["network", "disconnect", network, name],
                );
            }
        }
        Ok(())
    }

    fn resolved_service_environment(
        &self,
        spec: &RuntimeInstallationSpec,
        service: &ContainerService,
    ) -> Result<HashMap<String, String>, DockerRuntimeTargetError<R::Error>> {
        let mut environment = HashMap::new();
        for entry in service.environment() {
            let value = match entry.value() {
                ContainerEnvironmentValue::Plain(value) => value.clone(),
                ContainerEnvironmentValue::Secret(secret) => self.service_secret(spec, secret)?,
            };
            environment.insert(entry.name().as_str().to_owned(), value);
        }
        Ok(environment)
    }

    fn provider_environment(
        &self,
        provider_name: &str,
    ) -> Result<HashMap<String, String>, DockerRuntimeTargetError<R::Error>> {
        let output = self.run_checked(
            "container environment inspection",
            [
                "container",
                "inspect",
                "--format",
                "{{range .Config.Env}}{{println .}}{{end}}",
                provider_name,
            ],
        )?;
        let mut environment = HashMap::new();
        for line in output.lines() {
            if let Some((name, value)) = line.split_once('=') {
                environment.insert(name.to_owned(), value.to_owned());
            }
        }
        Ok(environment)
    }

    fn provision_shared_databases(
        &self,
        spec: &RuntimeInstallationSpec,
    ) -> Result<(), DockerRuntimeTargetError<R::Error>> {
        for binding in spec.shared_services() {
            let Some(service) = spec.runtime().service(binding.service_id()) else {
                return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
            };
            let Some(kind) = service.service_kind() else {
                continue;
            };
            let provider_name = provider_container_name(binding);
            match kind.as_str() {
                "postgresql" | "postgres" => {
                    self.provision_postgres_shared(spec, service, &provider_name)?;
                }
                "mariadb" | "mysql" => {
                    self.provision_mysql_shared(spec, service, &provider_name)?;
                }
                "redis" | "valkey" | "mongodb" | "mongo" => {}
                _ => {}
            }
        }
        Ok(())
    }

    fn provision_postgres_shared(
        &self,
        spec: &RuntimeInstallationSpec,
        service: &ContainerService,
        provider_name: &str,
    ) -> Result<(), DockerRuntimeTargetError<R::Error>> {
        let provider = self.provider_environment(provider_name)?;
        let consumer = self.resolved_service_environment(spec, service)?;
        let user = consumer
            .get("POSTGRES_USER")
            .or_else(|| consumer.get("DB_USERNAME"))
            .cloned()
            .ok_or_else(|| {
                DockerRuntimeTargetError::SharedServiceUnavailable(
                    "shared PostgreSQL service requires POSTGRES_USER".to_owned(),
                )
            })?;
        let password = consumer
            .get("POSTGRES_PASSWORD")
            .or_else(|| consumer.get("DB_PASSWORD"))
            .cloned()
            .ok_or_else(|| {
                DockerRuntimeTargetError::SharedServiceUnavailable(
                    "shared PostgreSQL service requires POSTGRES_PASSWORD".to_owned(),
                )
            })?;
        let database = consumer
            .get("POSTGRES_DB")
            .or_else(|| consumer.get("POSTGRES_DATABASE"))
            .or_else(|| consumer.get("DB_DATABASE_NAME"))
            .cloned()
            .ok_or_else(|| {
                DockerRuntimeTargetError::SharedServiceUnavailable(
                    "shared PostgreSQL service requires POSTGRES_DB".to_owned(),
                )
            })?;
        validate_database_credential("PostgreSQL role", &user).map_err(|detail| {
            DockerRuntimeTargetError::SharedServiceUnavailable(detail.to_owned())
        })?;
        validate_database_credential("PostgreSQL database", &database).map_err(|detail| {
            DockerRuntimeTargetError::SharedServiceUnavailable(detail.to_owned())
        })?;
        let admin_user = provider
            .get("POSTGRES_USER")
            .cloned()
            .unwrap_or_else(|| "postgres".to_owned());
        let admin_password = provider.get("POSTGRES_PASSWORD").cloned();
        let environment: Vec<(&str, &str)> = admin_password
            .as_deref()
            .map(|password| vec![("PGPASSWORD", password)])
            .unwrap_or_default();
        let query = |sql: &str| -> Result<String, DockerRuntimeTargetError<R::Error>> {
            let mut arguments = vec!["exec".to_owned()];
            if admin_password.is_some() {
                arguments.extend(["-e".to_owned(), "PGPASSWORD".to_owned()]);
            }
            arguments.extend([
                provider_name.to_owned(),
                "psql".to_owned(),
                "-v".to_owned(),
                "ON_ERROR_STOP=1".to_owned(),
                "-U".to_owned(),
                admin_user.clone(),
                "-d".to_owned(),
                "postgres".to_owned(),
                "-tAc".to_owned(),
                sql.to_owned(),
            ]);
            self.run_checked_with_env("shared service provisioning", &arguments, &environment)
        };
        let role_ident = sql_identifier(&user);
        let role_literal = sql_literal(&user);
        let database_ident = sql_identifier(&database);
        let database_literal = sql_literal(&database);
        let password_literal = sql_literal(&password);
        let role_exists = query(&format!(
            "SELECT 1 FROM pg_roles WHERE rolname = {role_literal}"
        ))? == "1";
        if role_exists {
            query(&format!(
                "ALTER ROLE {role_ident} WITH LOGIN PASSWORD {password_literal}"
            ))?;
        } else {
            query(&format!(
                "CREATE ROLE {role_ident} WITH LOGIN PASSWORD {password_literal}"
            ))?;
        }
        let database_exists = query(&format!(
            "SELECT 1 FROM pg_database WHERE datname = {database_literal}"
        ))? == "1";
        if database_exists {
            query(&format!(
                "ALTER DATABASE {database_ident} OWNER TO {role_ident}"
            ))?;
        } else {
            query(&format!(
                "CREATE DATABASE {database_ident} OWNER {role_ident}"
            ))?;
        }
        query(&format!(
            "GRANT ALL PRIVILEGES ON DATABASE {database_ident} TO {role_ident}"
        ))?;
        Ok(())
    }

    fn provision_mysql_shared(
        &self,
        spec: &RuntimeInstallationSpec,
        service: &ContainerService,
        provider_name: &str,
    ) -> Result<(), DockerRuntimeTargetError<R::Error>> {
        let provider = self.provider_environment(provider_name)?;
        let consumer = self.resolved_service_environment(spec, service)?;
        let user = consumer
            .get("MARIADB_USER")
            .or_else(|| consumer.get("MYSQL_USER"))
            .cloned()
            .ok_or_else(|| {
                DockerRuntimeTargetError::SharedServiceUnavailable(
                    "shared MySQL service requires MARIADB_USER or MYSQL_USER".to_owned(),
                )
            })?;
        let password = consumer
            .get("MARIADB_PASSWORD")
            .or_else(|| consumer.get("MYSQL_PASSWORD"))
            .cloned()
            .ok_or_else(|| {
                DockerRuntimeTargetError::SharedServiceUnavailable(
                    "shared MySQL service requires MARIADB_PASSWORD or MYSQL_PASSWORD".to_owned(),
                )
            })?;
        let database = consumer
            .get("MARIADB_DATABASE")
            .or_else(|| consumer.get("MYSQL_DATABASE"))
            .cloned()
            .ok_or_else(|| {
                DockerRuntimeTargetError::SharedServiceUnavailable(
                    "shared MySQL service requires MARIADB_DATABASE or MYSQL_DATABASE".to_owned(),
                )
            })?;
        validate_database_credential("MySQL user", &user).map_err(|detail| {
            DockerRuntimeTargetError::SharedServiceUnavailable(detail.to_owned())
        })?;
        validate_database_credential("MySQL database", &database).map_err(|detail| {
            DockerRuntimeTargetError::SharedServiceUnavailable(detail.to_owned())
        })?;
        let root_password = provider
            .get("MARIADB_ROOT_PASSWORD")
            .or_else(|| provider.get("MYSQL_ROOT_PASSWORD"))
            .cloned();
        let environment: Vec<(&str, &str)> = root_password
            .as_deref()
            .map(|password| vec![("MYSQL_PWD", password)])
            .unwrap_or_default();
        let database_ident = mysql_identifier(&database);
        let user_literal = sql_literal(&user);
        let password_literal = sql_literal(&password);
        let sql = format!(
            "CREATE DATABASE IF NOT EXISTS {database_ident}; CREATE USER IF NOT EXISTS {user_literal}@'%' IDENTIFIED BY {password_literal}; ALTER USER {user_literal}@'%' IDENTIFIED BY {password_literal}; GRANT ALL PRIVILEGES ON {database_ident}.* TO {user_literal}@'%'; FLUSH PRIVILEGES;"
        );
        let mut last_error = None;
        for client in ["mariadb", "mysql"] {
            let mut arguments = vec!["exec".to_owned()];
            if root_password.is_some() {
                arguments.extend(["-e".to_owned(), "MYSQL_PWD".to_owned()]);
            }
            arguments.extend([
                provider_name.to_owned(),
                client.to_owned(),
                "-uroot".to_owned(),
                "--batch".to_owned(),
                "--skip-column-names".to_owned(),
                "-e".to_owned(),
                sql.clone(),
            ]);
            match self.run_checked_with_env("shared service provisioning", &arguments, &environment)
            {
                Ok(_) => {
                    last_error = None;
                    break;
                }
                Err(error @ DockerRuntimeTargetError::CommandFailed { .. }) => {
                    last_error = Some(error);
                }
                Err(error) => return Err(error),
            }
        }
        if let Some(error) = last_error {
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn activate_stack(
        &self,
        spec: &RuntimeInstallationSpec,
        progress: &RuntimeProgressReporter,
    ) -> Result<RuntimeControlTargetOutcome, DockerRuntimeTargetError<R::Error>> {
        let (fingerprint, _) = super::spec_fingerprint_and_sources::<R::Error>(spec)?;
        let installation_id = spec.identity().installation_id();
        let Some(name) = self.matching_stack(spec, &fingerprint)? else {
            return Ok(RuntimeControlTargetOutcome::Rejected);
        };
        if name.is_empty() {
            return Ok(RuntimeControlTargetOutcome::Conflict);
        }
        self.apply_stack_memory_limits(spec)?;
        if self.stack_state(installation_id)? == AppRuntimeInstallationState::Active {
            progress(100, "App is already running");
            return Ok(RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Active,
                changed: false,
            });
        }
        progress(5, "Starting app containers");
        self.ensure_stack_mounts(spec)?;
        let shared_ids = shared_service_ids(spec);
        let effective = spec
            .runtime()
            .services()
            .iter()
            .filter(|service| !shared_ids.contains(service.id().as_str()))
            .collect::<Vec<_>>();
        let network = self.config.network_name(installation_id);
        if !spec.shared_services().is_empty() {
            progress(6, "Connecting shared services");
            self.ensure_shared_service_connections(spec, &network)?;
            self.provision_shared_databases(spec)?;
        }

        let order = stack_start_order(&effective, &shared_ids)
            .ok_or(DockerRuntimeTargetError::InvalidRuntimeSpec)?;
        let count = order.len().max(1) as u8;
        for (index, service) in order.iter().enumerate() {
            let name = stack_container_name(installation_id, service);
            progress(
                8 + (index as u8 * 24 / count),
                &format!("Starting {} of {} app containers", index + 1, count),
            );
            self.run_checked("container start", ["container", "start", name.as_str()])?;
        }
        if self.stack_state(installation_id)? != AppRuntimeInstallationState::Active {
            return Ok(RuntimeControlTargetOutcome::Rejected);
        }
        if let Err(error) = self.wait_for_stack_endpoint(spec, &network, progress) {
            let _ = self.stop_managed(installation_id);
            return Err(error);
        }
        Ok(RuntimeControlTargetOutcome::Accepted {
            state: AppRuntimeInstallationState::Active,
            changed: true,
        })
    }

    pub(super) fn stack_state(
        &self,
        installation_id: &InstallationId,
    ) -> Result<AppRuntimeInstallationState, DockerRuntimeTargetError<R::Error>> {
        let names = self.managed_containers(installation_id)?;
        if names.is_empty() {
            return Ok(AppRuntimeInstallationState::Absent);
        }
        let mut active = 0;
        for name in &names {
            if self.container_state_by_name(name, installation_id)?
                == AppRuntimeInstallationState::Active
            {
                active += 1;
            }
        }
        if active == names.len() {
            Ok(AppRuntimeInstallationState::Active)
        } else {
            Ok(AppRuntimeInstallationState::Prepared)
        }
    }

    pub(super) fn stop_managed(
        &self,
        installation_id: &InstallationId,
    ) -> Result<bool, DockerRuntimeTargetError<R::Error>> {
        let names = self.managed_containers(installation_id)?;
        let mut changed = false;
        let timeout = self.config.stop_timeout_seconds.to_string();
        for name in names.iter().rev() {
            let state = self.container_state_by_name(name, installation_id)?;
            if state != AppRuntimeInstallationState::Active {
                continue;
            }
            self.run_checked(
                "container stop",
                [
                    "container",
                    "stop",
                    "--time",
                    timeout.as_str(),
                    name.as_str(),
                ],
            )?;
            changed = true;
        }
        Ok(changed)
    }

    pub(super) fn remove_managed(
        &self,
        installation_id: &InstallationId,
    ) -> Result<bool, DockerRuntimeTargetError<R::Error>> {
        self.remove_managed_inner(installation_id, true)
    }

    /// Removes stale containers before a runtime specification migration.
    /// Unlike uninstall, the resolved images stay local so recreating the
    /// containers never depends on a registry pull or network access.
    pub(super) fn remove_outdated_managed(
        &self,
        installation_id: &InstallationId,
    ) -> Result<bool, DockerRuntimeTargetError<R::Error>> {
        self.remove_managed_inner(installation_id, false)
    }

    fn remove_managed_inner(
        &self,
        installation_id: &InstallationId,
        remove_images: bool,
    ) -> Result<bool, DockerRuntimeTargetError<R::Error>> {
        let names = self.managed_containers(installation_id)?;
        if names.is_empty() {
            let network = self.config.network_name(installation_id);
            let _ = self.disconnect_shared_containers(&network);

            let _ = self.run_checked("network removal", ["network", "rm", network.as_str()]);
            remove_namespace_if_empty::<R::Error>(
                &self.config.runtime_root.join(installation_id.to_string()),
            )?;
            return Ok(false);
        }
        if self.stack_state(installation_id)? == AppRuntimeInstallationState::Active {
            return Ok(false);
        }

        let mut images = HashSet::new();
        for name in &names {
            if remove_images && let Ok(image) = self.inspect_label(name, IMAGE_LABEL) {
                images.insert(image);
            }
            self.run_checked("container remove", ["container", "rm", name.as_str()])?;
        }
        let network = self.config.network_name(installation_id);
        let _ = self.disconnect_shared_containers(&network);
        let _ = self.run_checked("network removal", ["network", "rm", network.as_str()]);
        if remove_images {
            for image in images {
                let filter = format!("label={IMAGE_LABEL}={image}");
                if let Ok(users) = self.run_checked(
                    "image usage lookup",
                    [
                        "container",
                        "ls",
                        "--all",
                        "--quiet",
                        "--filter",
                        filter.as_str(),
                    ],
                ) && users.trim().is_empty()
                {
                    let _ = self.run_checked("image removal", ["image", "rm", image.as_str()]);
                }
            }
        }
        remove_namespace_if_empty::<R::Error>(
            &self.config.runtime_root.join(installation_id.to_string()),
        )?;
        Ok(true)
    }

    pub(super) fn managed_endpoint(
        &self,
        installation_id: &InstallationId,
    ) -> Result<Option<RuntimeEndpointAddress>, DockerRuntimeTargetError<R::Error>> {
        let names = self.managed_containers(installation_id)?;
        let mut endpoint = None;
        for name in names {
            let port = match self.inspect_label(&name, ENDPOINT_PORT_LABEL) {
                Ok(value) if value.is_empty() || value == "<no value>" => continue,
                Ok(value) => value
                    .parse::<u16>()
                    .ok()
                    .filter(|port| *port > 0)
                    .ok_or(DockerRuntimeTargetError::InvalidOutput("endpoint port"))?,
                Err(DockerRuntimeTargetError::CommandFailed { .. }) => continue,
                Err(error) => return Err(error),
            };
            if endpoint.replace((name, port)).is_some() {
                return Err(DockerRuntimeTargetError::ServiceEndpointAmbiguous);
            }
        }
        let Some((name, port)) = endpoint else {
            return Ok(None);
        };
        let network = self.config.network_name(installation_id);
        let Some(host) = self.container_ip_by_name(&name, &network)? else {
            return Ok(None);
        };
        RuntimeEndpointAddress::new(host, port)
            .map(Some)
            .map_err(|_| DockerRuntimeTargetError::InvalidOutput("container endpoint"))
    }

    pub(super) fn managed_containers(
        &self,
        installation_id: &InstallationId,
    ) -> Result<Vec<String>, DockerRuntimeTargetError<R::Error>> {
        let managed = format!("label={MANAGED_LABEL}=true");
        let installation = format!("label={INSTALLATION_LABEL}={installation_id}");
        let instance = format!("label={INSTANCE_LABEL}={}", self.config.supervisor_instance);
        let output = self.run_checked(
            "container lookup",
            [
                "container",
                "ls",
                "--all",
                "--filter",
                managed.as_str(),
                "--filter",
                installation.as_str(),
                "--filter",
                instance.as_str(),
                "--format",
                "{{.Names}}",
            ],
        )?;
        let mut names = output
            .lines()
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        names.sort();
        for name in &names {
            if !self.container_is_owned(name, installation_id)? {
                return Err(DockerRuntimeTargetError::InvalidOutput(
                    "container ownership",
                ));
            }
        }
        Ok(names)
    }

    fn matching_stack(
        &self,
        spec: &RuntimeInstallationSpec,
        fingerprint: &str,
    ) -> Result<Option<String>, DockerRuntimeTargetError<R::Error>> {
        let installation_id = spec.identity().installation_id();
        let shared_ids = shared_service_ids(spec);
        let effective = spec
            .runtime()
            .services()
            .iter()
            .filter(|service| !shared_ids.contains(service.id().as_str()))
            .collect::<Vec<_>>();
        let mut present = 0;
        let mut matched = None;
        for service in effective.iter() {
            let Some(name) = self.find_service_container(installation_id, service.id())? else {
                continue;
            };
            present += 1;
            let configured_image = self.run_checked(
                "container image inspection",
                [
                    "container",
                    "inspect",
                    "--format",
                    "{{.Image}}",
                    name.as_str(),
                ],
            )?;
            if !self.container_is_owned(&name, installation_id)?
                || !super::fingerprint_matches(
                    &self.inspect_label(&name, SPEC_LABEL)?,
                    spec,
                    fingerprint,
                )
                || self.inspect_label(&name, IMAGE_LABEL)? != configured_image
            {
                return Ok(Some(String::new()));
            }
            matched = Some(name);
        }
        let managed = self.managed_containers(installation_id)?;
        if present == 0 {
            // A legacy single-artifact container for the same installation
            // cannot be upgraded to a service stack in place. Surface a
            // conflict instead of leaving an orphan behind.
            if managed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(String::new()))
            }
        } else if present != effective.len() || managed.len() != effective.len() {
            Ok(Some(String::new()))
        } else {
            Ok(matched)
        }
    }

    fn find_service_container(
        &self,
        installation_id: &InstallationId,
        service: &RuntimeEntrypointId,
    ) -> Result<Option<String>, DockerRuntimeTargetError<R::Error>> {
        let installation = format!("label={INSTALLATION_LABEL}={installation_id}");
        let service = format!("label={SERVICE_LABEL}={service}");
        let output = self.run_checked(
            "container lookup",
            [
                "container",
                "ls",
                "--all",
                "--filter",
                installation.as_str(),
                "--filter",
                service.as_str(),
                "--format",
                "{{.Names}}",
            ],
        )?;
        match output
            .lines()
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>()
            .as_slice()
        {
            [] => Ok(None),
            [name] => Ok(Some((*name).to_owned())),
            _ => Err(DockerRuntimeTargetError::InvalidOutput("container lookup")),
        }
    }

    fn container_state_by_name(
        &self,
        name: &str,
        installation_id: &InstallationId,
    ) -> Result<AppRuntimeInstallationState, DockerRuntimeTargetError<R::Error>> {
        if !self.container_is_owned(name, installation_id)? {
            return Err(DockerRuntimeTargetError::InvalidOutput(
                "container ownership",
            ));
        }
        let state = self.run_checked(
            "container state",
            [
                "container",
                "inspect",
                "--format",
                "{{.State.Status}}",
                name,
            ],
        )?;
        match state.as_str() {
            "running" | "paused" | "restarting" => Ok(AppRuntimeInstallationState::Active),
            "created" | "exited" => Ok(AppRuntimeInstallationState::Prepared),
            _ => Err(DockerRuntimeTargetError::InvalidOutput("container state")),
        }
    }

    fn container_ip_by_name(
        &self,
        name: &str,
        network: &str,
    ) -> Result<Option<Ipv4Addr>, DockerRuntimeTargetError<R::Error>> {
        let format = format!("{{{{(index .NetworkSettings.Networks \"{network}\").IPAddress}}}}");
        let output = self.run_checked(
            "container address inspection",
            ["container", "inspect", "--format", format.as_str(), name],
        )?;
        let output = output.trim();
        if output.is_empty() {
            return Ok(None);
        }
        output
            .parse::<Ipv4Addr>()
            .map(Some)
            .map_err(|_| DockerRuntimeTargetError::InvalidOutput("container address inspection"))
    }

    fn wait_for_stack_endpoint(
        &self,
        spec: &RuntimeInstallationSpec,
        network: &str,
        progress: &RuntimeProgressReporter,
    ) -> Result<(), DockerRuntimeTargetError<R::Error>> {
        let Some((_, http)) = spec.runtime().container_http_endpoint() else {
            progress(100, "App runtime is ready");
            return Ok(());
        };
        let Some(service) = spec.runtime().entrypoints().iter().find_map(|entrypoint| {
            let endpoint = entrypoint.target().endpoint()?;
            if endpoint.http().is_some() {
                endpoint.service().and_then(|id| spec.runtime().service(id))
            } else {
                None
            }
        }) else {
            return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
        };
        let name = stack_container_name(spec.identity().installation_id(), service);
        let port = http.port();
        let started = Instant::now();
        let deadline = started + self.config.endpoint_readiness_timeout;
        let total = self
            .config
            .endpoint_readiness_timeout
            .as_secs_f64()
            .max(1.0);
        let mut last_report = started
            .checked_sub(Duration::from_secs(2))
            .unwrap_or(started);
        let mut last_detail;
        let mut last_state_check = started;
        let mut host = None;
        loop {
            if host.is_none() {
                host = self.container_ip_by_name(&name, network)?;
            }
            let (failure, public_detail) = match host {
                Some(address) => match probe_endpoint(address, port, http.health_path()) {
                    Ok(()) => {
                        progress(100, "App is responding");
                        return Ok(());
                    }
                    Err(detail) => (
                        super::friendly_endpoint_failure(&detail).to_owned(),
                        "Waiting for the app to respond",
                    ),
                },
                None => (
                    "the app container did not get a network address".to_owned(),
                    "Waiting for the app to start",
                ),
            };
            last_detail = failure;
            if last_state_check.elapsed() >= Duration::from_secs(3) {
                if !self.container_is_owned(&name, spec.identity().installation_id())? {
                    return Err(DockerRuntimeTargetError::InvalidOutput(
                        "container ownership",
                    ));
                }
                let status = self.readiness_status(&name)?;
                let word = status.split('|').next().unwrap_or("");
                if !matches!(word, "running" | "paused" | "created") {
                    let detail = self.endpoint_failure_detail(
                        spec.identity().installation_id(),
                        &name,
                        &format!("the app container stopped before it was ready ({status})"),
                    );
                    return Err(DockerRuntimeTargetError::EndpointNotReady(detail));
                }
                // A restart can replace the address we probed.
                host = None;
                last_state_check = Instant::now();
            }
            if last_report.elapsed() >= Duration::from_secs(1) {
                let elapsed = started.elapsed().as_secs_f64();
                let percent = 45 + ((elapsed / total).min(1.0) * 50.0).round() as u8;
                progress(percent.min(95), public_detail);
                last_report = Instant::now();
            }
            if Instant::now() >= deadline {
                let target_detail = match host {
                    Some(address) => format!("{last_detail} (target {address}:{port})"),
                    None => last_detail.clone(),
                };
                let detail = self.endpoint_failure_detail(
                    spec.identity().installation_id(),
                    &name,
                    &target_detail,
                );
                return Err(DockerRuntimeTargetError::EndpointNotReady(detail));
            }
            thread::sleep(READINESS_INTERVAL);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn service_create_arguments(
        &self,
        spec: &RuntimeInstallationSpec,
        service: &ContainerService,
        name: &str,
        fingerprint: &str,
        image: &DockerImageReference,
        network: &str,
        namespace: &Path,
        channel_mount: Option<&str>,
        mounts: &[String],
    ) -> Result<Vec<String>, DockerRuntimeTargetError<R::Error>> {
        let installation_id = spec.identity().installation_id();
        let image_id = self.run_checked(
            "image inspection",
            ["image", "inspect", "--format", "{{.Id}}", image.as_str()],
        )?;
        if DockerImageReference::parse(image_id.clone()).is_err() {
            return Err(DockerRuntimeTargetError::InvalidOutput("image inspection"));
        }

        let mut arguments: Vec<String> = vec![
            "container".to_owned(),
            "create".to_owned(),
            managed_log_args()[0].to_owned(),
            managed_log_args()[1].to_owned(),
            "--name".to_owned(),
            name.to_owned(),
            "--label".to_owned(),
            format!("{MANAGED_LABEL}=true"),
            "--label".to_owned(),
            format!("{INSTALLATION_LABEL}={installation_id}"),
            "--label".to_owned(),
            format!("{INSTANCE_LABEL}={}", self.config.supervisor_instance),
            "--label".to_owned(),
            format!("{SPEC_LABEL}={fingerprint}"),
            "--label".to_owned(),
            format!("{IMAGE_LABEL}={image_id}"),
            "--label".to_owned(),
            format!("{SERVICE_LABEL}={}", service.id()),
            "--cap-drop".to_owned(),
            "ALL".to_owned(),
            "--security-opt".to_owned(),
            "no-new-privileges=true".to_owned(),
            "--pids-limit".to_owned(),
            "512".to_owned(),
            "--stop-timeout".to_owned(),
            self.config.stop_timeout_seconds.to_string(),
            "--tmpfs".to_owned(),
            "/tmp:rw,noexec,nosuid,nodev,size=64m,mode=1777".to_owned(),
        ];
        super::append_memory_arguments(&mut arguments, stack_service_memory_limit(spec, service));
        if service.read_only_rootfs() {
            arguments.push("--read-only".to_owned());
        }

        match service.network() {
            ContainerNetwork::Bridge => {
                arguments.push("--network".to_owned());
                arguments.push(network.to_owned());
                arguments.push("--network-alias".to_owned());
                arguments.push(service.id().as_str().to_owned());
            }
            ContainerNetwork::Host => {
                arguments.push("--network".to_owned());
                arguments.push("host".to_owned());
            }
        }
        arguments.push("--label".to_owned());
        arguments.push(format!("{NETWORK_LABEL}={network}"));

        if spec.always_on() {
            arguments.push("--restart".to_owned());
            arguments.push("unless-stopped".to_owned());
        }
        match service.user() {
            ContainerUser::Platform => {
                let uid = self
                    .config
                    .app_user
                    .ok_or(DockerRuntimeTargetError::InvalidRuntimeSpec)?;
                arguments.push("--user".to_owned());
                arguments.push(format!("{uid}:{uid}"));
            }
            ContainerUser::Image => {}
        }

        for entry in service.environment() {
            if spec
                .environment()
                .iter()
                .any(|(name, _)| name == entry.name().as_str())
            {
                continue;
            }
            let value = match entry.value() {
                ContainerEnvironmentValue::Plain(value) => value.clone(),
                ContainerEnvironmentValue::Secret(secret) => self.service_secret(spec, secret)?,
            };
            arguments.push("--env".to_owned());
            arguments.push(format!("{}={value}", entry.name().as_str()));
        }
        for (name, value) in spec.environment() {
            arguments.push("--env".to_owned());
            arguments.push(format!("{name}={value}"));
        }
        if spec.identity().app_id().as_str() == HERMES_APP_ID {
            // The signed Hermes package predates the dashboard environment.
            // Start the web dashboard and authenticate the platform proxy with
            // the per-installation session token injected by nginx.
            let token = hermes_dashboard_session_token(spec.identity().installation_id());
            for (name, value) in [
                ("HERMES_DASHBOARD", "1".to_owned()),
                ("HERMES_DASHBOARD_HOST", "0.0.0.0".to_owned()),
                ("HERMES_DASHBOARD_PORT", "9119".to_owned()),
                ("HERMES_DASHBOARD_SESSION_TOKEN", token),
            ] {
                if service
                    .environment()
                    .iter()
                    .any(|entry| entry.name().as_str() == name)
                {
                    continue;
                }
                arguments.push("--env".to_owned());
                arguments.push(format!("{name}={value}"));
            }
        }
        for mount in mounts {
            arguments.push("--mount".to_owned());
            arguments.push(mount.clone());
        }
        if let Some(channel_mount) = channel_mount {
            arguments.push("--mount".to_owned());
            arguments.push(channel_mount.to_owned());
        }
        for port in service.ports() {
            if host_port_reserved_by_os(port.host())
                || !host_port_available(port.host(), port.protocol())
            {
                // A port already owned by the OS (for example the shell on 80
                // or 443, even before nginx has bound it during boot) must not
                // make the whole app unstartable. The app's web endpoint
                // remains reachable through its private network and the OS app
                // proxy; only the colliding host publication is skipped.
                eprintln!(
                    "rumahl runtime: skipping host port {} for app {} because it is already in use",
                    port.host(),
                    spec.identity().app_id()
                );
                continue;
            }
            arguments.push("--publish".to_owned());
            arguments.push(format!(
                "{}:{}/{}",
                port.host(),
                port.container(),
                port.protocol().as_str()
            ));
        }
        let mut added_capabilities: Vec<&str> = Vec::new();
        for capability in BASE_CONTAINER_CAPABILITIES {
            added_capabilities.push(capability);
            arguments.push("--cap-add".to_owned());
            arguments.push((*capability).to_owned());
        }
        for capability in service.capabilities() {
            let name = capability.as_str();
            if added_capabilities.contains(&name) {
                continue;
            }
            added_capabilities.push(name);
            arguments.push("--cap-add".to_owned());
            arguments.push(name.to_owned());
        }
        // The current signed first-party Home Assistant package predates
        // capability declarations, but its DHCP watcher needs an AF_PACKET raw
        // socket. Grant just NET_RAW in its isolated app network until the
        // signed catalog requests it explicitly.
        if spec.identity().app_id().as_str() == "io.home-assistant.app"
            && !service.has_capability(ContainerCapability::NetRaw)
        {
            arguments.push("--cap-add".to_owned());
            arguments.push(ContainerCapability::NetRaw.as_str().to_owned());
        }
        for device in service.devices() {
            arguments.push("--device".to_owned());
            arguments.push(format!("{}:{}", device.as_path(), device.as_path()));
        }
        for sysctl in service.sysctls() {
            arguments.push("--sysctl".to_owned());
            arguments.push(format!("{}={}", sysctl.name(), sysctl.value()));
        }
        let mount = format!(
            "type=bind,src={},dst={SECRET_MOUNT_PATH},readonly,bind-propagation=rprivate",
            namespace.join(SECRET_DIRECTORY).display()
        );
        arguments.push("--mount".to_owned());
        arguments.push(mount);
        if let Some(port) = self.endpoint_port(spec, service) {
            arguments.push("--label".to_owned());
            arguments.push(format!("{ENDPOINT_PORT_LABEL}={port}"));
        }
        arguments.push(image.as_str().to_owned());
        Ok(arguments)
    }

    fn endpoint_port(
        &self,
        spec: &RuntimeInstallationSpec,
        service: &ContainerService,
    ) -> Option<u16> {
        spec.runtime().entrypoints().iter().find_map(|entrypoint| {
            let endpoint = entrypoint.target().endpoint()?;
            if endpoint.service() != Some(service.id()) {
                return None;
            }
            endpoint.http().map(|http| http.port())
        })
    }

    fn service_command(&self, service: &ContainerService) -> Option<Vec<String>> {
        if service.command().is_empty() {
            None
        } else {
            Some(service.command().to_vec())
        }
    }

    #[allow(clippy::type_complexity)]
    fn service_mounts(
        &self,
        spec: &RuntimeInstallationSpec,
        service: &ContainerService,
    ) -> Result<(Vec<String>, Vec<(PathBuf, bool)>), DockerRuntimeTargetError<R::Error>> {
        if service.volumes().is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let apps_root = self
            .config
            .apps_root
            .as_ref()
            .ok_or(DockerRuntimeTargetError::InvalidRuntimeSpec)?;
        let root = apps_root
            .canonicalize()
            .map_err(|_| DockerRuntimeTargetError::InvalidRuntimeSpec)?;
        let app_root = root.join(spec.identity().app_id().as_str());
        fs::create_dir_all(&app_root).map_err(DockerRuntimeTargetError::ServiceStorage)?;
        let metadata =
            fs::symlink_metadata(&app_root).map_err(DockerRuntimeTargetError::ServiceStorage)?;
        if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
            return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
        }
        let app_root = app_root
            .canonicalize()
            .map_err(|_| DockerRuntimeTargetError::InvalidRuntimeSpec)?;
        if !app_root.starts_with(&root) {
            return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
        }

        let mut mounts = Vec::with_capacity(service.volumes().len());
        let mut paths = Vec::with_capacity(service.volumes().len());
        for volume in service.volumes() {
            let path = app_root.join(volume.name().as_str());
            let existed = path.exists();
            fs::create_dir_all(&path).map_err(DockerRuntimeTargetError::ServiceStorage)?;
            let metadata =
                fs::symlink_metadata(&path).map_err(DockerRuntimeTargetError::ServiceStorage)?;
            if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
                return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
            }
            let path = path
                .canonicalize()
                .map_err(|_| DockerRuntimeTargetError::InvalidRuntimeSpec)?;
            if !path.starts_with(&app_root) {
                return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
            }
            paths.push((path.clone(), existed));
            let display = path.to_string_lossy();
            if display.contains(',') || display.contains('\n') {
                return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
            }
            mounts.push(format!(
                "type=bind,src={display},dst={}{},bind-propagation=rprivate",
                volume.path().as_str(),
                if volume.read_only() { ",readonly" } else { "" }
            ));
        }
        Ok((mounts, paths))
    }

    fn adjust_volume_permissions(
        &self,
        service: &ContainerService,
        paths: &[(PathBuf, bool)],
        image: &str,
    ) -> Result<(), DockerRuntimeTargetError<R::Error>> {
        if paths.is_empty() {
            return Ok(());
        }
        let image_user = self.run_checked(
            "image user inspection",
            ["image", "inspect", "--format", "{{.Config.User}}", image],
        )?;
        let root_image = image_user.is_empty()
            || image_user == "root"
            || image_user == "0"
            || image_user == "0:0";
        let numeric_user = if root_image {
            None
        } else {
            let (user, group) = image_user
                .split_once(':')
                .unwrap_or((image_user.as_str(), image_user.as_str()));
            match (user.parse::<u32>(), group.parse::<u32>()) {
                (Ok(uid), Ok(gid)) => Some((uid, gid)),
                _ => None,
            }
        };
        for (path, existed) in paths {
            let metadata =
                fs::symlink_metadata(path).map_err(DockerRuntimeTargetError::ServiceStorage)?;
            if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
                return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
            }
            match service.user() {
                ContainerUser::Platform => {
                    let uid = self
                        .config
                        .app_user
                        .ok_or(DockerRuntimeTargetError::InvalidRuntimeSpec)?;
                    chown(path, Some(uid), Some(uid))
                        .map_err(DockerRuntimeTargetError::ServiceStorage)?;
                    if !*existed {
                        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
                            .map_err(DockerRuntimeTargetError::ServiceStorage)?;
                    }
                }
                ContainerUser::Image if root_image => {
                    // Root entrypoints (including Hermes, PostgreSQL and the
                    // Immich stack) need to chown their data directories, but
                    // data mounts must not stay world-writable: some apps
                    // refuse to start that way. New directories are 0755;
                    // old 0777 directories from earlier releases are tightened.
                    let mode = metadata.permissions().mode() & 0o7777;
                    let next = if *existed {
                        (mode & !0o022) | 0o700
                    } else {
                        0o755
                    };
                    fs::set_permissions(path, fs::Permissions::from_mode(next))
                        .map_err(DockerRuntimeTargetError::ServiceStorage)?;
                }
                ContainerUser::Image => {
                    if let Some((uid, gid)) = numeric_user {
                        chown(path, Some(uid), Some(gid))
                            .map_err(DockerRuntimeTargetError::ServiceStorage)?;
                        if !*existed {
                            fs::set_permissions(path, fs::Permissions::from_mode(0o755))
                                .map_err(DockerRuntimeTargetError::ServiceStorage)?;
                        }
                    } else if !*existed {
                        fs::set_permissions(path, fs::Permissions::from_mode(0o777))
                            .map_err(DockerRuntimeTargetError::ServiceStorage)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn service_secret(
        &self,
        spec: &RuntimeInstallationSpec,
        name: &RuntimeEntrypointId,
    ) -> Result<String, DockerRuntimeTargetError<R::Error>> {
        let apps_root = self
            .config
            .apps_root
            .as_ref()
            .ok_or(DockerRuntimeTargetError::InvalidRuntimeSpec)?;
        let directory = apps_root
            .join(spec.identity().app_id().as_str())
            .join(SERVICE_SECRET_DIRECTORY);
        fs::create_dir_all(&directory).map_err(DockerRuntimeTargetError::ServiceStorage)?;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
            .map_err(DockerRuntimeTargetError::ServiceStorage)?;
        let path = directory.join(name.as_str());
        match fs::symlink_metadata(&path) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
                    return Err(DockerRuntimeTargetError::ServiceSecretInvalid);
                }
                let bytes = fs::read(&path).map_err(DockerRuntimeTargetError::ServiceStorage)?;
                return secret_from_bytes(&bytes);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(DockerRuntimeTargetError::ServiceStorage(error)),
        }
        let value = generate_secret();
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(mut file) => {
                file.write_all(value.as_bytes())
                    .map_err(DockerRuntimeTargetError::ServiceStorage)?;
                file.sync_all()
                    .map_err(DockerRuntimeTargetError::ServiceStorage)?;
                Ok(value)
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let bytes = fs::read(&path).map_err(DockerRuntimeTargetError::ServiceStorage)?;
                secret_from_bytes(&bytes)
            }
            Err(error) => Err(DockerRuntimeTargetError::ServiceStorage(error)),
        }
    }
}

fn hermes_dashboard_session_token(installation_id: &InstallationId) -> String {
    let digest = Sha256::digest(format!(
        "rumahl-hermes-dashboard-session-token-v1:{installation_id}"
    ));
    super::hex(&digest)
}

fn stack_container_name(installation_id: &InstallationId, service: &ContainerService) -> String {
    format!(
        "{CONTAINER_NAME_PREFIX}{installation_id}-{}",
        service.id().as_str()
    )
}

fn provider_container_name(binding: &SharedServiceBinding) -> String {
    format!(
        "{CONTAINER_NAME_PREFIX}{}-{}",
        binding.provider_installation_id(),
        binding.provider_service_id().as_str()
    )
}

fn shared_service_ids(spec: &RuntimeInstallationSpec) -> HashSet<&str> {
    spec.shared_services()
        .iter()
        .map(|binding| binding.service_id().as_str())
        .collect()
}

fn validate_database_credential(label: &str, value: &str) -> Result<(), &'static str> {
    if value.is_empty()
        || value.len() > 63
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        return Err(match label {
            "PostgreSQL role" => "PostgreSQL role contains unsupported characters",
            "PostgreSQL database" => "PostgreSQL database contains unsupported characters",
            "MySQL user" => "MySQL user contains unsupported characters",
            _ => "MySQL database contains unsupported characters",
        });
    }
    Ok(())
}

fn sql_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn sql_identifier(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

fn mysql_identifier(value: &str) -> String {
    format!("`{}`", value.replace('`', "``"))
}

fn stack_start_order<'a>(
    services: &[&'a ContainerService],
    external: &HashSet<&str>,
) -> Option<Vec<&'a ContainerService>> {
    fn visit<'a>(
        service: &'a ContainerService,
        services: &HashMap<&'a str, &'a ContainerService>,
        external: &HashSet<&str>,
        marks: &mut HashMap<&'a str, bool>,
        order: &mut Vec<&'a ContainerService>,
    ) -> Option<()> {
        match marks.get(service.id().as_str()) {
            Some(true) => return Some(()),
            Some(false) => return None,
            None => {}
        }
        marks.insert(service.id().as_str(), false);
        for dependency in service.depends_on() {
            if external.contains(dependency.as_str()) {
                continue;
            }
            visit(
                *services.get(dependency.as_str())?,
                services,
                external,
                marks,
                order,
            )?;
        }
        marks.insert(service.id().as_str(), true);
        order.push(service);
        Some(())
    }

    let by_id: HashMap<&str, &ContainerService> = services
        .iter()
        .map(|service| (service.id().as_str(), *service))
        .collect();
    let mut marks = HashMap::new();
    let mut order = Vec::with_capacity(services.len());
    for &service in services {
        visit(service, &by_id, external, &mut marks, &mut order)?;
    }
    Some(order)
}

fn generate_secret() -> String {
    let mut bytes = [0_u8; SERVICE_SECRET_BYTES];
    let mut file = fs::File::open("/dev/urandom").expect("urandom is available");
    file.read_exact(&mut bytes).expect("urandom is readable");
    super::hex(&bytes)
}

fn secret_from_bytes<E>(bytes: &[u8]) -> Result<String, DockerRuntimeTargetError<E>>
where
    E: Error + Send + Sync + 'static,
{
    let value = std::str::from_utf8(bytes)
        .map_err(|_| DockerRuntimeTargetError::ServiceSecretInvalid)?
        .trim();
    if value.len() < 32 || value.len() > 128 || !value.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(DockerRuntimeTargetError::ServiceSecretInvalid);
    }
    Ok(value.to_owned())
}

/// Host ports owned by the OS shell. They must never be published by an app,
/// even if nginx has not bound them yet during early boot.
fn host_port_reserved_by_os(port: u16) -> bool {
    matches!(port, 80 | 443)
}

fn host_port_available(port: u16, protocol: ContainerPortProtocol) -> bool {
    let in_use = |error: &std::io::Error| error.kind() == std::io::ErrorKind::AddrInUse;
    match protocol {
        ContainerPortProtocol::Tcp => {
            match TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)) {
                Ok(listener) => drop(listener),
                Err(error) if in_use(&error) => return false,
                Err(_) => {}
            }
            match TcpListener::bind((std::net::Ipv6Addr::UNSPECIFIED, port)) {
                Ok(listener) => drop(listener),
                Err(error) if in_use(&error) => return false,
                Err(_) => {}
            }
        }
        ContainerPortProtocol::Udp => {
            match UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)) {
                Ok(socket) => drop(socket),
                Err(error) if in_use(&error) => return false,
                Err(_) => {}
            }
            match UdpSocket::bind((std::net::Ipv6Addr::UNSPECIFIED, port)) {
                Ok(socket) => drop(socket),
                Err(error) if in_use(&error) => return false,
                Err(_) => {}
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::test_support::unique_test_root;
    use rumahl_core::{
        AppId, AppIdentity, AppVersion, ContainerCapability, ContainerDevice, ContainerEnvironment,
        ContainerEnvironmentValue, ContainerHttpEndpoint, ContainerImageReference, ContainerPath,
        ContainerPort, ContainerPortProtocol, ContainerSysctl, ContainerVolume, InstallationId,
        PublisherId, RuntimeDescriptor, RuntimeEndpointId, RuntimeEntrypoint,
    };

    struct FixedResolver(DockerImageReference);

    impl DockerImageResolver for FixedResolver {
        type Error = Infallible;

        fn resolve_image(
            &self,
            _spec: &RuntimeInstallationSpec,
            _source: ContainerImageSource<'_>,
        ) -> Result<DockerImageReference, Self::Error> {
            Ok(self.0.clone())
        }
    }

    fn current_uid() -> u32 {
        // SAFETY: `geteuid` has no preconditions.
        unsafe { libc::geteuid() }
    }

    fn stack_spec() -> RuntimeInstallationSpec {
        let image = ContainerImageReference::parse(format!(
            "ghcr.io/rumahl/stack@sha256:{}",
            "a".repeat(64)
        ))
        .unwrap();
        let service = ContainerService::new(RuntimeEntrypointId::parse("app").unwrap(), image)
            .with_environment(vec![
                ContainerEnvironment::new(
                    "DB_PASSWORD",
                    ContainerEnvironmentValue::Secret(
                        RuntimeEntrypointId::parse("db-password").unwrap(),
                    ),
                )
                .unwrap(),
            ])
            .with_volumes(vec![ContainerVolume::new(
                RuntimeEntrypointId::parse("data").unwrap(),
                ContainerPath::parse("/data").unwrap(),
                false,
            )])
            .with_ports(vec![
                ContainerPort::new(8080, 18080, ContainerPortProtocol::Tcp).unwrap(),
            ])
            .with_capabilities(vec![ContainerCapability::NetBindService])
            .with_devices(vec![ContainerDevice::NetTun])
            .with_sysctls(vec![ContainerSysctl::Ipv4Forward(true)]);
        let mut runtime = RuntimeDescriptor::container();
        runtime.add_service(service).unwrap();
        runtime
            .add_entrypoint(RuntimeEntrypoint::container_endpoint_for_service(
                RuntimeEntrypointId::parse("main").unwrap(),
                RuntimeEntrypointId::parse("app").unwrap(),
                RuntimeEndpointId::parse("web").unwrap(),
                ContainerHttpEndpoint::http(8080, "/", None).unwrap(),
            ))
            .unwrap();
        RuntimeInstallationSpec::new(
            AppIdentity::new(
                AppId::parse("app.stack").unwrap(),
                InstallationId::new(),
                PublisherId::parse("com.rumahl").unwrap(),
            ),
            AppVersion::new(1, 0, 0),
            runtime,
        )
        .with_network_egress(true)
        .with_always_on(true)
    }

    #[test]
    fn host_port_probe_detects_occupied_ports() {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(!host_port_available(port, ContainerPortProtocol::Tcp));
        drop(listener);
        assert!(host_port_available(port, ContainerPortProtocol::Tcp));
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let port = socket.local_addr().unwrap().port();
        assert!(!host_port_available(port, ContainerPortProtocol::Udp));
        drop(socket);
        assert!(host_port_available(port, ContainerPortProtocol::Udp));
        assert!(host_port_reserved_by_os(80));
        assert!(host_port_reserved_by_os(443));
        assert!(!host_port_reserved_by_os(8080));
    }

    #[test]
    fn skips_occupied_host_ports_without_blocking_container_creation() {
        let uid = current_uid();
        if uid == 0 {
            return;
        }
        let occupied = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let occupied_port = occupied.local_addr().unwrap().port();
        let reserved = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let free_port = reserved.local_addr().unwrap().port();
        drop(reserved);

        let root = unique_test_root('p');
        let apps_root = root.join("apps");
        fs::create_dir(&apps_root).unwrap();
        fs::set_permissions(&apps_root, fs::Permissions::from_mode(0o700)).unwrap();
        let executable = root.join("docker");
        let log = root.join("args.log");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\ncase \"$1 $2\" in\n  'container ls') exit 0 ;;\n  'network ls') exit 0 ;;\n  'network create') exit 0 ;;\n  'image inspect')\n    case \"$*\" in\n      *'Config.User'*) echo '' ;;\n      *) echo 'sha256:{}' ;;\n    esac ;;\n  'container create') exit 0 ;;\n  *) exit 0 ;;\nesac\n",
            log.display(),
            "c".repeat(64)
        );
        fs::write(&executable, script).unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let config = DockerRuntimeTargetConfig::new(&executable, &root, "rumahl-apps", "system")
            .unwrap()
            .with_app_storage(&apps_root, uid)
            .unwrap();
        let target = DockerRuntimeTarget::new(
            config,
            FixedResolver(
                DockerImageReference::parse(format!("sha256:{}", "b".repeat(64))).unwrap(),
            ),
        );
        let image = ContainerImageReference::parse(format!(
            "ghcr.io/rumahl/stack@sha256:{}",
            "a".repeat(64)
        ))
        .unwrap();
        let service = ContainerService::new(RuntimeEntrypointId::parse("app").unwrap(), image)
            .with_ports(vec![
                ContainerPort::new(8080, occupied_port, ContainerPortProtocol::Tcp).unwrap(),
                ContainerPort::new(8081, free_port, ContainerPortProtocol::Tcp).unwrap(),
            ]);
        let mut runtime = RuntimeDescriptor::container();
        runtime.add_service(service).unwrap();
        runtime
            .add_entrypoint(RuntimeEntrypoint::container_endpoint_for_service(
                RuntimeEntrypointId::parse("main").unwrap(),
                RuntimeEntrypointId::parse("app").unwrap(),
                RuntimeEndpointId::parse("web").unwrap(),
                ContainerHttpEndpoint::http(8080, "/", None).unwrap(),
            ))
            .unwrap();
        let spec = RuntimeInstallationSpec::new(
            AppIdentity::new(
                AppId::parse("app.stack").unwrap(),
                InstallationId::new(),
                PublisherId::parse("com.rumahl").unwrap(),
            ),
            AppVersion::new(1, 0, 0),
            runtime,
        );
        let progress: RuntimeProgressReporter = Arc::new(|_, _| {});
        let outcome = target.prepare_stack(&spec, &progress).unwrap();
        assert_eq!(
            outcome,
            RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Prepared,
                changed: true,
            }
        );
        let logged = fs::read_to_string(&log).unwrap();
        assert!(!logged.contains(&format!("--publish {occupied_port}:8080/tcp")));
        assert!(logged.contains(&format!("--publish {free_port}:8081/tcp")));
        assert!(logged.contains("container create"));
        drop(occupied);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn prepares_a_service_stack_with_ports_capabilities_and_volumes() {
        let uid = current_uid();
        if uid == 0 {
            return;
        }
        let root = unique_test_root('s');
        let apps_root = root.join("apps");
        fs::create_dir(&apps_root).unwrap();
        fs::set_permissions(&apps_root, fs::Permissions::from_mode(0o700)).unwrap();
        let executable = root.join("docker");
        let log = root.join("args.log");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\ncase \"$1 $2\" in\n  'container ls') exit 0 ;;\n  'network ls') exit 0 ;;\n  'network create') exit 0 ;;\n  'image inspect')\n    case \"$*\" in\n      *'Config.User'*) echo '' ;;\n      *) echo 'sha256:{}' ;;\n    esac ;;\n  'container create') exit 0 ;;\n  *) exit 0 ;;\nesac\n",
            log.display(),
            "c".repeat(64)
        );
        fs::write(&executable, script).unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let config = DockerRuntimeTargetConfig::new(&executable, &root, "rumahl-apps", "system")
            .unwrap()
            .with_app_storage(&apps_root, uid)
            .unwrap();
        let target = DockerRuntimeTarget::new(
            config,
            FixedResolver(
                DockerImageReference::parse(format!("sha256:{}", "b".repeat(64))).unwrap(),
            ),
        );
        let spec = stack_spec().with_environment_overrides(vec![(
            "TS_AUTHKEY".to_owned(),
            "tskey-auth-example".to_owned(),
        )]);
        let progress: RuntimeProgressReporter = Arc::new(|_, _| {});
        let outcome = target.prepare_stack(&spec, &progress).unwrap();
        assert_eq!(
            outcome,
            RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Prepared,
                changed: true,
            }
        );
        let logged = fs::read_to_string(&log).unwrap();
        assert!(logged.contains("--network-alias app"));
        assert!(logged.contains("--publish 18080:8080/tcp"));
        assert!(logged.contains("--cap-add NET_BIND_SERVICE"));
        assert!(logged.contains("--cap-add CHOWN"));
        assert!(logged.contains("--cap-drop ALL"));
        let volume_dir = apps_root.join("app.stack").join("data");
        assert_eq!(
            std::fs::metadata(volume_dir).unwrap().permissions().mode() & 0o022,
            0
        );
        assert!(logged.contains("--device /dev/net/tun:/dev/net/tun"));
        assert!(logged.contains("--sysctl net.ipv4.ip_forward=1"));
        assert!(logged.contains("--env DB_PASSWORD="));
        assert!(logged.contains("--env TS_AUTHKEY=tskey-auth-example"));
        assert!(logged.contains("dst=/data"));
        assert!(logged.contains(&format!("--user {uid}:{uid}")));
        assert!(logged.contains("--label com.rumahl.service=app"));
        // Without an explicit app budget, each stack service keeps the
        // backward-compatible 2 GiB cgroup limit and allows 2 GiB swap.
        assert!(logged.contains("--memory 2147483648"));
        assert!(logged.contains("--memory-swap 4294967296"));
        // App containers are the preferred host OOM victims, not OS services.
        assert!(logged.contains("--oom-score-adj 500"));
        // A shared app budget is split across its service containers.
        let limited = spec.clone().with_memory_limit(3 * 1024 * 1024 * 1024);
        let limit = stack_service_memory_limit(&limited, &limited.runtime().services()[0]);
        assert_eq!(limit, 3 * 1024 * 1024 * 1024);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn shared_services_are_substituted_by_the_provider_container() {
        let uid = current_uid();
        if uid == 0 {
            return;
        }
        let root = unique_test_root('s');
        let apps_root = root.join("apps");
        fs::create_dir(&apps_root).unwrap();
        fs::set_permissions(&apps_root, fs::Permissions::from_mode(0o700)).unwrap();
        let executable = root.join("docker");
        let log = root.join("args.log");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\ncase \"$1 $2\" in\n  'container ls') exit 0 ;;\n  'network ls') exit 0 ;;\n  'network create') exit 0 ;;\n  'image inspect')\n    case \"$*\" in\n      *'Config.User'*) echo '' ;;\n      *) echo 'sha256:{}' ;;\n    esac ;;\n  *) exit 0 ;;\nesac\n",
            log.display(),
            "c".repeat(64)
        );
        fs::write(&executable, script).unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let config = DockerRuntimeTargetConfig::new(&executable, &root, "rumahl-apps", "system")
            .unwrap()
            .with_app_storage(&apps_root, uid)
            .unwrap();
        let target = DockerRuntimeTarget::new(
            config,
            FixedResolver(
                DockerImageReference::parse(format!("sha256:{}", "b".repeat(64))).unwrap(),
            ),
        );
        let cache = ContainerService::new(
            RuntimeEntrypointId::parse("cache").unwrap(),
            ContainerImageReference::parse(format!(
                "docker.io/valkey/valkey@sha256:{}",
                "d".repeat(64)
            ))
            .unwrap(),
        )
        .with_service_kind(Some(RuntimeEntrypointId::parse("valkey").unwrap()))
        .with_volumes(vec![ContainerVolume::new(
            RuntimeEntrypointId::parse("cache-data").unwrap(),
            ContainerPath::parse("/data").unwrap(),
            false,
        )]);
        let mut runtime = RuntimeDescriptor::container();
        runtime
            .add_service(stack_spec().runtime().services()[0].clone())
            .unwrap();
        runtime.add_service(cache).unwrap();
        let provider_installation = InstallationId::new();
        let spec = RuntimeInstallationSpec::new(
            AppIdentity::new(
                AppId::parse("app.stack").unwrap(),
                InstallationId::new(),
                PublisherId::parse("com.rumahl").unwrap(),
            ),
            AppVersion::new(1, 0, 0),
            runtime,
        )
        .with_shared_services(vec![SharedServiceBinding::new(
            RuntimeEntrypointId::parse("cache").unwrap(),
            provider_installation,
            RuntimeEntrypointId::parse("cache").unwrap(),
        )]);
        let progress: RuntimeProgressReporter = Arc::new(|_, _| {});
        target.prepare_stack(&spec, &progress).unwrap();
        let logged = fs::read_to_string(&log).unwrap();
        assert!(logged.contains("--label com.rumahl.service=app"));
        assert!(!logged.contains("--label com.rumahl.service=cache"));
        assert!(!apps_root.join("app.stack").join("cache-data").exists());
        assert!(logged.contains("--label com.rumahl.service=app"));
        let shared_ids = shared_service_ids(&spec);
        let order = stack_start_order(
            &spec
                .runtime()
                .services()
                .iter()
                .filter(|service| !shared_ids.contains(service.id().as_str()))
                .collect::<Vec<_>>(),
            &shared_ids,
        )
        .unwrap();
        assert_eq!(order.len(), 1);
        assert_eq!(order[0].id().as_str(), "app");
        assert!(
            provider_container_name(spec.shared_services().first().unwrap())
                .starts_with("rumahl-app-")
        );
        fs::remove_dir_all(root).unwrap();
    }
}
