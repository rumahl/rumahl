use super::*;

use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::net::Ipv4Addr;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::thread;
use std::time::Instant;

use rumahl_core::{
    AppVersion, ContainerEnvironmentName, ContainerEnvironmentValue, ContainerNetwork,
    ContainerService, ContainerSharing, ContainerSharingEnv, ContainerUser, RuntimeDescriptor,
    RuntimeEntrypointId,
};
use sha2::{Digest, Sha256};

const SERVICE_SECRET_DIRECTORY: &str = ".rumahl-secrets";
const SERVICE_SECRET_BYTES: usize = 32;
const SERVICE_KIND_LABEL: &str = "com.rumahl.service-kind";
const SERVICE_PROVIDER_LABEL: &str = "com.rumahl.service-provider";
const SERVICE_ISOLATION_LABEL: &str = "com.rumahl.service-isolation";
const SERVICE_VERSION_LABEL: &str = "com.rumahl.service-version";
const SHARED_PROVIDER_LABEL: &str = "com.rumahl.shared-provider";
const SHARED_SERVICE_LABEL: &str = "com.rumahl.shared-service";
const POSTGRES_PORT: u16 = 5432;
const VALKEY_PORT: u16 = 6379;

#[derive(Debug, Clone)]
struct SharedProvider {
    container: String,
    installation: String,
    kind: String,
    isolation: String,
    version: Option<AppVersion>,
}

#[derive(Debug, Clone)]
struct PostgresAdmin {
    user: String,
    database: String,
    password: String,
}

#[derive(Debug, Clone)]
struct SharedServiceBinding {
    consumer_service: RuntimeEntrypointId,
    provider: SharedProvider,
    env: HashMap<String, String>,
    database: Option<String>,
    user: Option<String>,
    password: Option<String>,
    admin: Option<PostgresAdmin>,
}

impl<R> DockerRuntimeTarget<R>
where
    R: DockerImageResolver,
{
    pub(super) fn prepare_stack(
        &self,
        spec: &RuntimeInstallationSpec,
    ) -> Result<RuntimeControlTargetOutcome, DockerRuntimeTargetError<R::Error>> {
        let (effective_spec, shared) = self.effective_spec(spec)?;
        let (fingerprint, sources) =
            super::spec_fingerprint_and_sources::<R::Error>(&effective_spec)?;
        let installation_id = effective_spec.identity().installation_id();
        if let Some(name) = self.matching_stack(&effective_spec, &fingerprint)? {
            if name.is_empty() {
                return Ok(RuntimeControlTargetOutcome::Conflict);
            }
            self.ensure_shared_bindings(&effective_spec, &shared)?;
            return Ok(RuntimeControlTargetOutcome::Accepted {
                state: self.stack_state(installation_id)?,
                changed: false,
            });
        }

        let services = effective_spec.runtime().services();
        if services.len() != sources.len() {
            return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
        }

        // Validate and create every service volume before Docker sees a
        // container. A path outside the app root aborts the whole stack.
        let mut mounts = HashMap::new();
        for service in services {
            mounts.insert(
                service.id().as_str().to_owned(),
                self.service_mounts(&effective_spec, service)?,
            );
        }

        let any_bridge = services
            .iter()
            .any(|service| service.network() == ContainerNetwork::Bridge);
        let (network, network_created) = if any_bridge {
            self.ensure_network(installation_id, effective_spec.network())?
        } else {
            (String::new(), false)
        };
        let (namespace, namespace_created) = self.ensure_namespace(installation_id)?;
        let channel_mount = self.channel_mount()?;

        let mut created = Vec::new();
        let outcome = (|| {
            for (service, source) in services.iter().zip(sources.iter()) {
                let image = self
                    .image_resolver
                    .resolve_image(&effective_spec, *source)
                    .map_err(DockerRuntimeTargetError::ImageResolution)?;
                let name = stack_container_name(installation_id, service);
                let mut arguments = self.service_create_arguments(
                    &effective_spec,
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
                    &shared,
                )?;
                if let Some(command) = self.service_command(service) {
                    arguments.extend(command);
                }
                self.run_checked("container create", &arguments)?;
                created.push(name);
            }
            self.ensure_shared_bindings(&effective_spec, &shared)?;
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

        Ok(RuntimeControlTargetOutcome::Accepted {
            state: AppRuntimeInstallationState::Prepared,
            changed: true,
        })
    }

    pub(super) fn activate_stack(
        &self,
        spec: &RuntimeInstallationSpec,
    ) -> Result<RuntimeControlTargetOutcome, DockerRuntimeTargetError<R::Error>> {
        let (effective_spec, shared) = self.effective_spec(spec)?;
        let (fingerprint, _) = super::spec_fingerprint_and_sources::<R::Error>(&effective_spec)?;
        let installation_id = effective_spec.identity().installation_id();
        let Some(name) = self.matching_stack(&effective_spec, &fingerprint)? else {
            return Ok(RuntimeControlTargetOutcome::Rejected);
        };
        if name.is_empty() {
            return Ok(RuntimeControlTargetOutcome::Conflict);
        }
        if self.stack_state(installation_id)? == AppRuntimeInstallationState::Active {
            self.ensure_shared_bindings(&effective_spec, &shared)?;
            return Ok(RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Active,
                changed: false,
            });
        }

        self.ensure_shared_bindings(&effective_spec, &shared)?;
        let order = stack_start_order(effective_spec.runtime().services())
            .ok_or(DockerRuntimeTargetError::InvalidRuntimeSpec)?;
        for service in order {
            let name = stack_container_name(installation_id, service);
            self.run_checked("container start", ["container", "start", name.as_str()])?;
        }
        if self.stack_state(installation_id)? != AppRuntimeInstallationState::Active {
            return Ok(RuntimeControlTargetOutcome::Rejected);
        }
        let network = self.config.network_name(installation_id);
        if let Err(error) = self.wait_for_stack_endpoint(spec, &network) {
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
        let names = self.managed_containers(installation_id)?;
        if names.is_empty() {
            let network = self.config.network_name(installation_id);
            let _ = self.run_checked("network removal", ["network", "rm", network.as_str()]);
            remove_namespace_if_empty::<R::Error>(
                &self.config.runtime_root.join(installation_id.to_string()),
            )?;
            return Ok(false);
        }
        let providers = self.provider_containers_in_use(installation_id)?;
        if self.shared_provider_is_used(&providers)? {
            return Err(DockerRuntimeTargetError::SharedServiceInUse);
        }
        if self.stack_state(installation_id)? == AppRuntimeInstallationState::Active {
            return Ok(false);
        }

        let mut images = HashSet::new();
        for name in &names {
            if let Ok(image) = self.inspect_label(name, IMAGE_LABEL) {
                images.insert(image);
            }
            self.run_checked("container remove", ["container", "rm", name.as_str()])?;
        }
        let network = self.config.network_name(installation_id);
        let _ = self.run_checked("network removal", ["network", "rm", network.as_str()]);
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

    fn managed_containers(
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
        let mut present = 0;
        let mut matched = None;
        for service in spec.runtime().services() {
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
                || self.inspect_label(&name, SPEC_LABEL)? != fingerprint
                || self.inspect_label(&name, IMAGE_LABEL)? != configured_image
            {
                return Ok(Some(String::new()));
            }
            matched = Some(name);
        }
        if present == 0 {
            // A legacy single-artifact container for the same installation
            // cannot be upgraded to a service stack in place. Surface a
            // conflict instead of leaving an orphan behind.
            if self.managed_containers(installation_id)?.is_empty() {
                Ok(None)
            } else {
                Ok(Some(String::new()))
            }
        } else if present != spec.runtime().services().len() {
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
    ) -> Result<(), DockerRuntimeTargetError<R::Error>> {
        let Some((_, http)) = spec.runtime().container_http_endpoint() else {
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
        let deadline = Instant::now() + self.config.endpoint_readiness_timeout;
        loop {
            if let Some(host) = self.container_ip_by_name(&name, network)?
                && endpoint_answers(host, port, http.health_path())
            {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(DockerRuntimeTargetError::EndpointNotReady);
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
        shared: &[SharedServiceBinding],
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
            "--memory".to_owned(),
            "2g".to_owned(),
            "--stop-timeout".to_owned(),
            self.config.stop_timeout_seconds.to_string(),
            "--tmpfs".to_owned(),
            "/tmp:rw,noexec,nosuid,nodev,size=64m,mode=1777".to_owned(),
        ];
        if let Some(kind) = service.service_kind() {
            arguments.push("--label".to_owned());
            arguments.push(format!("{SERVICE_KIND_LABEL}={}", kind.as_str()));
            if let Some(provider) = spec
                .service_provider()
                .filter(|provider| provider.kind() == kind)
            {
                arguments.push("--label".to_owned());
                arguments.push(format!("{SERVICE_PROVIDER_LABEL}={}", kind.as_str()));
                arguments.push("--label".to_owned());
                arguments.push(format!(
                    "{SERVICE_ISOLATION_LABEL}={}",
                    provider.isolation().as_str()
                ));
                arguments.push("--label".to_owned());
                arguments.push(format!("{SERVICE_VERSION_LABEL}={}", spec.version()));
            }
        }
        if !shared.is_empty() {
            let providers = shared
                .iter()
                .map(|binding| binding.provider.container.as_str())
                .collect::<Vec<_>>()
                .join(",");
            let services = shared
                .iter()
                .map(|binding| binding.consumer_service.as_str())
                .collect::<Vec<_>>()
                .join(",");
            arguments.push("--label".to_owned());
            arguments.push(format!("{SHARED_PROVIDER_LABEL}={providers}"));
            arguments.push("--label".to_owned());
            arguments.push(format!("{SHARED_SERVICE_LABEL}={services}"));
        }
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
        arguments.push("--label".to_owned());
        arguments.push(format!("{NETWORK_MODE_LABEL}={}", spec.network().as_str()));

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

        let shared_env: HashMap<&str, &str> = shared
            .iter()
            .flat_map(|binding| {
                binding
                    .env
                    .iter()
                    .map(|(name, value)| (name.as_str(), value.as_str()))
            })
            .collect();
        let mut applied_env = HashSet::new();
        for entry in service.environment() {
            let name = entry.name().as_str();
            let value = match shared_env.get(name) {
                Some(value) => (*value).to_owned(),
                None => match entry.value() {
                    ContainerEnvironmentValue::Plain(value) => value.clone(),
                    ContainerEnvironmentValue::Secret(secret) => {
                        self.service_secret(spec, secret)?
                    }
                },
            };
            applied_env.insert(name.to_owned());
            arguments.push("--env".to_owned());
            arguments.push(format!("{name}={value}"));
        }
        for (name, value) in &shared_env {
            if !applied_env.contains(*name) {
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
            arguments.push("--publish".to_owned());
            // Published ports stay on the loopback interface. LAN access is
            // the authenticated nginx app host; a published port must not
            // become an unauthenticated hole past the inbound firewall.
            arguments.push(format!(
                "127.0.0.1:{}:{}/{}",
                port.host(),
                port.container(),
                port.protocol().as_str()
            ));
        }
        for capability in service.capabilities() {
            arguments.push("--cap-add".to_owned());
            arguments.push(capability.as_str().to_owned());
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

    fn service_mounts(
        &self,
        spec: &RuntimeInstallationSpec,
        service: &ContainerService,
    ) -> Result<Vec<String>, DockerRuntimeTargetError<R::Error>> {
        if service.volumes().is_empty() {
            return Ok(Vec::new());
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
            // Service images may run as an arbitrary image user. A newly
            // created volume is writable by the container user; an existing
            // volume keeps whatever permissions the app itself chose (for
            // example PostgreSQL's 0700 data directory).
            if !existed {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o777))
                    .map_err(DockerRuntimeTargetError::ServiceStorage)?;
            }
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
        Ok(mounts)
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

fn stack_container_name(installation_id: &InstallationId, service: &ContainerService) -> String {
    format!(
        "{CONTAINER_NAME_PREFIX}{installation_id}-{}",
        service.id().as_str()
    )
}

fn stack_start_order(services: &[ContainerService]) -> Option<Vec<&ContainerService>> {
    fn visit<'a>(
        service: &'a ContainerService,
        services: &HashMap<&'a str, &'a ContainerService>,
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
            visit(*services.get(dependency.as_str())?, services, marks, order)?;
        }
        marks.insert(service.id().as_str(), true);
        order.push(service);
        Some(())
    }

    let by_id: HashMap<&str, &ContainerService> = services
        .iter()
        .map(|service| (service.id().as_str(), service))
        .collect();
    let mut marks = HashMap::new();
    let mut order = Vec::with_capacity(services.len());
    for service in services {
        visit(service, &by_id, &mut marks, &mut order)?;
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

impl<R> DockerRuntimeTarget<R>
where
    R: DockerImageResolver,
{
    /// Removes services that are provided by another installed app and
    /// returns the effective spec plus the bindings the supervisor must wire.
    fn effective_spec(
        &self,
        spec: &RuntimeInstallationSpec,
    ) -> Result<
        (RuntimeInstallationSpec, Vec<SharedServiceBinding>),
        DockerRuntimeTargetError<R::Error>,
    > {
        if spec.service_provider().is_some() {
            return Ok((spec.clone(), Vec::new()));
        }
        let services = spec.runtime().services();
        if services.is_empty() {
            return Ok((spec.clone(), Vec::new()));
        }
        let share_services = match self.existing_shared_mode(spec.identity().installation_id())? {
            Some(existing) => existing,
            None => spec.share_services(),
        };
        if !share_services {
            return Ok((spec.clone(), Vec::new()));
        }

        let mut shared_ids = HashSet::new();
        let mut bindings = Vec::new();
        for service in services {
            let Some(kind) = service.service_kind() else {
                continue;
            };
            if service.sharing() == ContainerSharing::Unsupported {
                continue;
            }
            let Some(provider) = self.find_shared_provider(kind.as_str(), service)? else {
                continue;
            };
            let Some(binding) = self.shared_binding(spec, service, provider)? else {
                continue;
            };
            shared_ids.insert(service.id().clone());
            bindings.push(binding);
        }
        if bindings.is_empty() {
            return Ok((spec.clone(), Vec::new()));
        }

        let mut runtime = RuntimeDescriptor::new(spec.runtime().kind());
        for service in services {
            if shared_ids.contains(service.id()) {
                continue;
            }
            let dependencies = service
                .depends_on()
                .iter()
                .filter(|dependency| !shared_ids.contains(*dependency))
                .cloned()
                .collect();
            runtime
                .add_service(service.clone().with_dependencies(dependencies))
                .map_err(|_| DockerRuntimeTargetError::InvalidRuntimeSpec)?;
        }
        for entrypoint in spec.runtime().entrypoints() {
            runtime
                .add_entrypoint(entrypoint.clone())
                .map_err(|_| DockerRuntimeTargetError::InvalidRuntimeSpec)?;
        }
        runtime
            .validate_services()
            .map_err(|_| DockerRuntimeTargetError::InvalidRuntimeSpec)?;
        Ok((spec.clone().with_runtime(runtime), bindings))
    }

    /// Keeps an existing installation in the mode it was installed with, so an
    /// update cannot silently move a private stack onto a shared provider or
    /// the other way round.
    fn existing_shared_mode(
        &self,
        installation_id: &InstallationId,
    ) -> Result<Option<bool>, DockerRuntimeTargetError<R::Error>> {
        let names = self.managed_containers(installation_id)?;
        if names.is_empty() {
            return Ok(None);
        }
        for name in names {
            let label = self.inspect_label(&name, SHARED_PROVIDER_LABEL)?;
            if !label.is_empty() && label != "<no value>" {
                return Ok(Some(true));
            }
        }
        Ok(Some(false))
    }

    fn find_shared_provider(
        &self,
        kind: &str,
        service: &ContainerService,
    ) -> Result<Option<SharedProvider>, DockerRuntimeTargetError<R::Error>> {
        let filter = format!("label={SERVICE_PROVIDER_LABEL}={kind}");
        let instance = format!("label={INSTANCE_LABEL}={}", self.config.supervisor_instance);
        let output = self.run_checked(
            "shared provider lookup",
            [
                "container",
                "ls",
                "--all",
                "--filter",
                filter.as_str(),
                "--filter",
                instance.as_str(),
                "--format",
                "{{.Names}}",
            ],
        )?;
        let mut names: Vec<&str> = output.lines().filter(|name| !name.is_empty()).collect();
        names.sort();
        let expected_isolation = match kind {
            "postgresql" | "mariadb" | "mysql" => "database",
            "valkey" | "redis" | "memcached" => "keyspace",
            _ => return Ok(None),
        };
        let mut running: Option<SharedProvider> = None;
        let mut stopped: Option<SharedProvider> = None;
        for name in names {
            let isolation = self.inspect_label(name, SERVICE_ISOLATION_LABEL)?;
            if isolation != expected_isolation {
                continue;
            }
            let installation = self.inspect_label(name, INSTALLATION_LABEL)?;
            if installation.is_empty() || installation == "<no value>" {
                continue;
            }
            let version = match self.inspect_label(name, SERVICE_VERSION_LABEL)? {
                value if value.is_empty() || value == "<no value>" => None,
                value => AppVersion::parse(&value).ok(),
            };
            if let Some(fixed) = service.fixed_version() {
                if version.as_ref() != Some(fixed) {
                    continue;
                }
            } else if let Some(minimum) = service.min_version() {
                if version.as_ref().map_or(true, |value| value < minimum) {
                    continue;
                }
            }
            let provider = SharedProvider {
                container: name.to_owned(),
                installation,
                kind: kind.to_owned(),
                isolation,
                version,
            };
            let slot = if self.container_status(name)?.as_deref() == Some("running") {
                &mut running
            } else {
                &mut stopped
            };
            if slot
                .as_ref()
                .map_or(true, |current| current.version < provider.version)
            {
                *slot = Some(provider);
            }
        }
        Ok(running.or(stopped))
    }

    fn shared_binding(
        &self,
        spec: &RuntimeInstallationSpec,
        service: &ContainerService,
        provider: SharedProvider,
    ) -> Result<Option<SharedServiceBinding>, DockerRuntimeTargetError<R::Error>> {
        let local_services: Vec<&ContainerService> = spec
            .runtime()
            .services()
            .iter()
            .filter(|candidate| candidate.id() != service.id())
            .collect();
        let explicit = service.sharing_env();
        let host = env_name(
            explicit.and_then(ContainerSharingEnv::host),
            &local_services,
            &[
                "DB_HOSTNAME",
                "POSTGRES_SERVER",
                "DB_HOST",
                "POSTGRES_HOST",
                "REDIS_HOSTNAME",
                "REDIS_HOST",
                "REDIS_SERVER",
                "CACHE_HOST",
            ],
        );
        let port = env_name(
            explicit.and_then(ContainerSharingEnv::port),
            &local_services,
            &["DB_PORT", "POSTGRES_PORT", "REDIS_PORT", "CACHE_PORT"],
        );
        let database = env_name(
            explicit.and_then(ContainerSharingEnv::database),
            &local_services,
            &[
                "DB_DATABASE_NAME",
                "POSTGRES_DB",
                "DB_DATABASE",
                "DB_NAME",
                "REDIS_DBINDEX",
                "REDIS_DB",
                "VALKEY_DB",
                "CACHE_DB",
            ],
        );
        let user = env_name(
            explicit.and_then(ContainerSharingEnv::user),
            &local_services,
            &["DB_USERNAME", "POSTGRES_USER", "DB_USER"],
        );
        let password = env_name(
            explicit.and_then(ContainerSharingEnv::password),
            &local_services,
            &["DB_PASSWORD", "POSTGRES_PASSWORD"],
        );
        match (provider.kind.as_str(), provider.isolation.as_str()) {
            ("postgresql" | "mariadb" | "mysql", "database") => {
                let (Some(host), Some(database), Some(user), Some(password)) =
                    (host, database, user, password)
                else {
                    return Ok(None);
                };
                let Some(admin) = self.postgres_admin(&provider.container)? else {
                    return Ok(None);
                };
                let (db, user_value, password_value) = shared_credentials(&provider, spec, service);
                let mut env = HashMap::new();
                env.insert(host, service.id().as_str().to_owned());
                if let Some(port) = port {
                    env.insert(port, POSTGRES_PORT.to_string());
                }
                env.insert(database, db.clone());
                env.insert(user, user_value.clone());
                env.insert(password, password_value.clone());
                Ok(Some(SharedServiceBinding {
                    consumer_service: service.id().clone(),
                    provider,
                    env,
                    database: Some(db),
                    user: Some(user_value),
                    password: Some(password_value),
                    admin: Some(admin),
                }))
            }
            ("valkey" | "redis" | "memcached", "keyspace") => {
                let redis_url = redis_url_env(&local_services);
                if host.is_none() && database.is_none() && redis_url.is_none() {
                    return Ok(None);
                }
                let digest = shared_digest(&provider, spec, service);
                let index = (u8::from_str_radix(&digest[..2], 16).unwrap_or(0) % 15) + 1;
                let alias = service.id().as_str();
                let mut env = HashMap::new();
                if let Some(host) = host {
                    env.insert(host, alias.to_owned());
                }
                if let Some(port) = port {
                    env.insert(port, VALKEY_PORT.to_string());
                }
                if let Some(database) = database {
                    env.insert(database, index.to_string());
                } else if env.contains_key("REDIS_HOSTNAME")
                    || env.keys().any(|name| name.starts_with("REDIS_"))
                {
                    env.insert("REDIS_DBINDEX".to_owned(), index.to_string());
                }
                if let Some((name, value)) = redis_url {
                    env.insert(name, rewrite_redis_url(&value, alias, index));
                }
                Ok(Some(SharedServiceBinding {
                    consumer_service: service.id().clone(),
                    provider,
                    env,
                    database: Some(index.to_string()),
                    user: None,
                    password: None,
                    admin: None,
                }))
            }
            _ => Ok(None),
        }
    }

    fn postgres_admin(
        &self,
        container: &str,
    ) -> Result<Option<PostgresAdmin>, DockerRuntimeTargetError<R::Error>> {
        let env = self.container_environment(container)?;
        let user = env.get("POSTGRES_USER").or_else(|| env.get("PGUSER"));
        let database = env.get("POSTGRES_DB").or_else(|| env.get("PGDATABASE"));
        let password = env
            .get("POSTGRES_PASSWORD")
            .or_else(|| env.get("PGPASSWORD"));
        Ok(match (user, database, password) {
            (Some(user), Some(database), Some(password)) => Some(PostgresAdmin {
                user: user.clone(),
                database: database.clone(),
                password: password.clone(),
            }),
            _ => None,
        })
    }

    fn container_environment(
        &self,
        container: &str,
    ) -> Result<HashMap<String, String>, DockerRuntimeTargetError<R::Error>> {
        let output = self.run_checked(
            "container environment",
            [
                "container",
                "inspect",
                "--format",
                "{{json .Config.Env}}",
                container,
            ],
        )?;
        let values: Vec<String> = serde_json::from_str(&output)
            .map_err(|_| DockerRuntimeTargetError::InvalidOutput("container environment"))?;
        let mut environment = HashMap::new();
        for value in values {
            if let Some((name, value)) = value.split_once('=') {
                environment.insert(name.to_owned(), value.to_owned());
            }
        }
        Ok(environment)
    }

    fn container_status(
        &self,
        container: &str,
    ) -> Result<Option<String>, DockerRuntimeTargetError<R::Error>> {
        let status = self.run_checked(
            "container state",
            [
                "container",
                "inspect",
                "--format",
                "{{.State.Status}}",
                container,
            ],
        )?;
        Ok((!status.is_empty() && status != "<no value>").then_some(status))
    }

    fn ensure_shared_bindings(
        &self,
        spec: &RuntimeInstallationSpec,
        bindings: &[SharedServiceBinding],
    ) -> Result<(), DockerRuntimeTargetError<R::Error>> {
        if bindings.is_empty() {
            return Ok(());
        }
        let network = self.config.network_name(spec.identity().installation_id());
        for binding in bindings {
            self.ensure_provider_running(&binding.provider)?;
            self.attach_provider(&network, binding)?;
            if binding.provider.kind == "postgresql" {
                self.provision_postgres(binding)?;
            }
        }
        Ok(())
    }

    fn ensure_provider_running(
        &self,
        provider: &SharedProvider,
    ) -> Result<(), DockerRuntimeTargetError<R::Error>> {
        match self.container_status(&provider.container)?.as_deref() {
            Some("running") => Ok(()),
            _ => {
                self.run_checked(
                    "shared provider start",
                    ["container", "start", provider.container.as_str()],
                )?;
                Ok(())
            }
        }
    }

    fn attach_provider(
        &self,
        network: &str,
        binding: &SharedServiceBinding,
    ) -> Result<(), DockerRuntimeTargetError<R::Error>> {
        let output = self.run_checked(
            "shared provider network inspection",
            [
                "container",
                "inspect",
                "--format",
                "{{json .NetworkSettings.Networks}}",
                binding.provider.container.as_str(),
            ],
        )?;
        let networks: HashMap<String, serde_json::Value> = serde_json::from_str(&output)
            .map_err(|_| DockerRuntimeTargetError::InvalidOutput("shared provider network"))?;
        if networks.contains_key(network) {
            return Ok(());
        }
        self.run_checked(
            "shared provider network connect",
            [
                "network",
                "connect",
                "--alias",
                binding.consumer_service.as_str(),
                network,
                binding.provider.container.as_str(),
            ],
        )?;
        Ok(())
    }

    fn provision_postgres(
        &self,
        binding: &SharedServiceBinding,
    ) -> Result<(), DockerRuntimeTargetError<R::Error>> {
        let Some(admin) = binding.admin.as_ref() else {
            return Err(DockerRuntimeTargetError::SharedServiceProvisioning);
        };
        let Some(database) = binding.database.as_ref() else {
            return Err(DockerRuntimeTargetError::SharedServiceProvisioning);
        };
        let Some(user) = binding.user.as_ref() else {
            return Err(DockerRuntimeTargetError::SharedServiceProvisioning);
        };
        let Some(password) = binding.password.as_ref() else {
            return Err(DockerRuntimeTargetError::SharedServiceProvisioning);
        };
        for _ in 0..60 {
            if self
                .pg_exec(&binding.provider.container, admin, "SELECT 1")
                .is_ok()
            {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(250));
        }

        let role_query = format!("SELECT 1 FROM pg_roles WHERE rolname = '{user}'");
        let role_exists = self.pg_exec(&binding.provider.container, admin, &role_query)?;
        let role_sql = if role_exists.trim().is_empty() {
            format!(r#"CREATE ROLE "{user}" LOGIN PASSWORD '{password}'"#)
        } else {
            format!(r#"ALTER ROLE "{user}" WITH PASSWORD '{password}'"#)
        };
        self.pg_exec(&binding.provider.container, admin, &role_sql)?;

        let database_query = format!("SELECT 1 FROM pg_database WHERE datname = '{database}'");
        let database_exists = self.pg_exec(&binding.provider.container, admin, &database_query)?;
        if database_exists.trim().is_empty() {
            let database_sql = format!(r#"CREATE DATABASE "{database}" OWNER "{user}""#);
            self.pg_exec(&binding.provider.container, admin, &database_sql)?;
        }
        Ok(())
    }

    fn pg_exec(
        &self,
        container: &str,
        admin: &PostgresAdmin,
        sql: &str,
    ) -> Result<String, DockerRuntimeTargetError<R::Error>> {
        let arguments = |binary: &str| {
            vec![
                "container".to_owned(),
                "exec".to_owned(),
                "-e".to_owned(),
                format!("PGPASSWORD={}", admin.password),
                container.to_owned(),
                binary.to_owned(),
                "--no-psqlrc".to_owned(),
                "--tuples-only".to_owned(),
                "--no-align".to_owned(),
                "-U".to_owned(),
                admin.user.clone(),
                "-d".to_owned(),
                admin.database.clone(),
                "-c".to_owned(),
                sql.to_owned(),
            ]
        };
        match self.run_checked("shared database query", arguments("psql")) {
            Ok(output) => Ok(output),
            Err(_) => self.run_checked("shared database query", arguments("/usr/local/bin/psql")),
        }
    }

    fn provider_containers_in_use(
        &self,
        installation_id: &InstallationId,
    ) -> Result<Vec<String>, DockerRuntimeTargetError<R::Error>> {
        let names = self.managed_containers(installation_id)?;
        let mut providers = Vec::new();
        for name in names {
            let label = self.inspect_label(&name, SERVICE_PROVIDER_LABEL)?;
            if !label.is_empty() && label != "<no value>" {
                providers.push(name);
            }
        }
        Ok(providers)
    }

    fn shared_provider_is_used(
        &self,
        providers: &[String],
    ) -> Result<bool, DockerRuntimeTargetError<R::Error>> {
        if providers.is_empty() {
            return Ok(false);
        }
        let filter = format!("label={SHARED_PROVIDER_LABEL}");
        let output = self.run_checked(
            "shared provider usage",
            [
                "container",
                "ls",
                "--all",
                "--filter",
                filter.as_str(),
                "--format",
                "{{.Names}}",
            ],
        )?;
        for name in output.lines().filter(|name| !name.is_empty()) {
            let used = self.inspect_label(name, SHARED_PROVIDER_LABEL)?;
            if used
                .split(',')
                .any(|entry| providers.iter().any(|provider| provider == entry))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

fn redis_url_env(services: &[&ContainerService]) -> Option<(String, String)> {
    for service in services {
        for entry in service.environment() {
            if let ContainerEnvironmentValue::Plain(value) = entry.value()
                && (value.starts_with("redis://") || value.starts_with("rediss://"))
            {
                return Some((entry.name().as_str().to_owned(), value.clone()));
            }
        }
    }
    None
}

fn rewrite_redis_url(value: &str, alias: &str, index: u8) -> String {
    let (scheme, rest) = match value.strip_prefix("rediss://") {
        Some(rest) => ("rediss", rest),
        None => ("redis", value.strip_prefix("redis://").unwrap_or(value)),
    };
    let authority = rest
        .split_once('/')
        .map_or(rest, |(authority, _)| authority);
    let port = authority
        .rsplit_once(':')
        .map(|(_, port)| port)
        .filter(|port| !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()))
        .unwrap_or("6379");
    format!("{scheme}://{alias}:{port}/{index}")
}

fn env_name(
    explicit: Option<&ContainerEnvironmentName>,
    services: &[&ContainerService],
    candidates: &[&str],
) -> Option<String> {
    if let Some(name) = explicit {
        return Some(name.as_str().to_owned());
    }
    candidates.iter().find_map(|candidate| {
        services
            .iter()
            .any(|service| {
                service
                    .environment()
                    .iter()
                    .any(|entry| entry.name().as_str() == *candidate)
            })
            .then(|| (*candidate).to_owned())
    })
}

fn shared_digest(
    provider: &SharedProvider,
    spec: &RuntimeInstallationSpec,
    service: &ContainerService,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"rumahl-shared-service");
    hasher.update(provider.installation.as_bytes());
    hasher.update(spec.identity().installation_id().to_string().as_bytes());
    hasher.update(provider.kind.as_bytes());
    hasher.update(service.id().as_str().as_bytes());
    super::hex(&hasher.finalize())
}

fn shared_credentials(
    provider: &SharedProvider,
    spec: &RuntimeInstallationSpec,
    service: &ContainerService,
) -> (String, String, String) {
    let digest = shared_digest(provider, spec, service);
    (
        format!("app_{}", &digest[..16]),
        format!("u_{}", &digest[16..32]),
        digest[32..64].to_owned(),
    )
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

    fn sharing_spec() -> RuntimeInstallationSpec {
        let image =
            ContainerImageReference::parse(format!("ghcr.io/rumahl/app@sha256:{}", "a".repeat(64)))
                .unwrap();
        let database_image = ContainerImageReference::parse(format!(
            "docker.io/library/postgres@sha256:{}",
            "b".repeat(64)
        ))
        .unwrap();
        let app = ContainerService::new(RuntimeEntrypointId::parse("app").unwrap(), image)
            .with_environment(vec![
                ContainerEnvironment::new(
                    "DB_HOSTNAME",
                    ContainerEnvironmentValue::Plain("database".to_owned()),
                )
                .unwrap(),
                ContainerEnvironment::new(
                    "DB_DATABASE_NAME",
                    ContainerEnvironmentValue::Plain("app".to_owned()),
                )
                .unwrap(),
                ContainerEnvironment::new(
                    "DB_USERNAME",
                    ContainerEnvironmentValue::Plain("app".to_owned()),
                )
                .unwrap(),
                ContainerEnvironment::new(
                    "DB_PASSWORD",
                    ContainerEnvironmentValue::Secret(
                        RuntimeEntrypointId::parse("db-password").unwrap(),
                    ),
                )
                .unwrap(),
            ])
            .with_dependencies(vec![RuntimeEntrypointId::parse("database").unwrap()])
            .with_user(ContainerUser::Image);
        let database = ContainerService::new(
            RuntimeEntrypointId::parse("database").unwrap(),
            database_image,
        )
        .with_service_kind(RuntimeEntrypointId::parse("postgresql").unwrap())
        .with_sharing(ContainerSharing::Optional)
        .with_user(ContainerUser::Image);
        let mut runtime = RuntimeDescriptor::container();
        runtime.add_service(app).unwrap();
        runtime.add_service(database).unwrap();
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
                AppId::parse("app.mealie").unwrap(),
                InstallationId::new(),
                PublisherId::parse("com.rumahl").unwrap(),
            ),
            AppVersion::new(1, 0, 0),
            runtime,
        )
        .with_network_egress(true)
        .with_always_on(true)
        .with_shared_services(true)
        .with_service_provider(None)
    }

    #[test]
    fn rewrites_a_redis_url_to_an_isolated_keyspace() {
        assert_eq!(
            rewrite_redis_url("redis://cache:6379", "cache", 3),
            "redis://cache:6379/3"
        );
        assert_eq!(
            rewrite_redis_url("rediss://cache:6380/0", "cache", 5),
            "rediss://cache:6380/5"
        );
        assert_eq!(
            rewrite_redis_url("redis://cache", "cache", 2),
            "redis://cache:6379/2"
        );
    }

    #[test]
    fn reuses_a_shared_postgres_provider_and_skips_the_private_database() {
        let uid = current_uid();
        if uid == 0 {
            return;
        }
        let root = unique_test_root('h');
        let apps_root = root.join("apps");
        fs::create_dir(&apps_root).unwrap();
        fs::set_permissions(&apps_root, fs::Permissions::from_mode(0o700)).unwrap();
        let executable = root.join("docker");
        let log = root.join("args.log");
        let provider_installation = InstallationId::new();
        let script = format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> {log}
case "$1 $2" in
  'container ls')
    case "$*" in
      *service-provider=postgresql*) echo rumahl-app-provider-postgres ;;
      *) exit 0 ;;
    esac ;;
  'container inspect')
    case "$*" in
      *service-isolation*) echo database ;;
      *com.rumahl.installation*) echo {provider} ;;
      *State.Status*) echo running ;;
      *Config.Env*) echo '["POSTGRES_USER=rumahl","POSTGRES_PASSWORD=adminpass","POSTGRES_DB=rumahl"]' ;;
      *NetworkSettings.Networks*) echo '{{}}' ;;
      *) echo '<no value>' ;;
    esac ;;
  'container exec')
    case "$*" in
      *'SELECT 1 FROM pg_roles'*|*'SELECT 1 FROM pg_database'*) echo '' ;;
      *'SELECT 1'*) echo 1 ;;
      *) exit 0 ;;
    esac ;;
  'image inspect') echo 'sha256:{image}' ;;
  *) exit 0 ;;
esac
"#,
            log = log.display(),
            provider = provider_installation,
            image = "c".repeat(64),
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
                DockerImageReference::parse(format!("sha256:{}", "d".repeat(64))).unwrap(),
            ),
        );
        let spec = sharing_spec();
        let outcome = target.prepare_stack(&spec).unwrap();
        assert_eq!(
            outcome,
            RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Prepared,
                changed: true,
            }
        );
        let logged = fs::read_to_string(&log).unwrap();
        assert_eq!(logged.matches("container create").count(), 1);
        assert!(!logged.contains("docker.io/library/postgres"));
        assert!(logged.contains("network connect --alias database"));
        assert!(logged.contains("--env DB_HOSTNAME=database"));
        assert!(logged.contains("--env DB_DATABASE_NAME=app_"));
        assert!(logged.contains("--env DB_USERNAME=u_"));
        assert!(!logged.contains("DB_PASSWORD=db-password"));
        assert!(logged.contains("CREATE ROLE"));
        assert!(logged.contains("CREATE DATABASE"));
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
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\ncase \"$1 $2\" in\n  'container ls') exit 0 ;;\n  'network ls') exit 0 ;;\n  'network create') exit 0 ;;\n  'image inspect') echo 'sha256:{}' ;;\n  'container create') exit 0 ;;\n  *) exit 0 ;;\nesac\n",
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
        let spec = stack_spec();
        let outcome = target.prepare_stack(&spec).unwrap();
        assert_eq!(
            outcome,
            RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Prepared,
                changed: true,
            }
        );
        let logged = fs::read_to_string(&log).unwrap();
        assert!(logged.contains("--network-alias app"));
        assert!(logged.contains("--publish 127.0.0.1:18080:8080/tcp"));
        assert!(logged.contains("--cap-add NET_BIND_SERVICE"));
        assert!(logged.contains("--device /dev/net/tun:/dev/net/tun"));
        assert!(logged.contains("--sysctl net.ipv4.ip_forward=1"));
        assert!(logged.contains("--env DB_PASSWORD="));
        assert!(logged.contains("dst=/data"));
        assert!(logged.contains(&format!("--user {uid}:{uid}")));
        assert!(logged.contains("--label com.rumahl.service=app"));
        fs::remove_dir_all(root).unwrap();
    }
}
