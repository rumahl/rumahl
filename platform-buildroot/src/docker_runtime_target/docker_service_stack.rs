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
    ContainerEnvironmentValue, ContainerNetwork, ContainerService, ContainerUser,
    RuntimeEntrypointId,
};

const SERVICE_SECRET_DIRECTORY: &str = ".rumahl-secrets";
const SERVICE_SECRET_BYTES: usize = 32;

impl<R> DockerRuntimeTarget<R>
where
    R: DockerImageResolver,
{
    pub(super) fn prepare_stack(
        &self,
        spec: &RuntimeInstallationSpec,
    ) -> Result<RuntimeControlTargetOutcome, DockerRuntimeTargetError<R::Error>> {
        let (fingerprint, sources) = super::spec_fingerprint_and_sources::<R::Error>(spec)?;
        let installation_id = spec.identity().installation_id();
        if let Some(name) = self.matching_stack(spec, &fingerprint)? {
            if name.is_empty() {
                return Ok(RuntimeControlTargetOutcome::Conflict);
            }
            return Ok(RuntimeControlTargetOutcome::Accepted {
                state: self.stack_state(installation_id)?,
                changed: false,
            });
        }

        let services = spec.runtime().services();
        if services.len() != sources.len() {
            return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
        }

        // Validate and create every service volume before Docker sees a
        // container. A path outside the app root aborts the whole stack.
        let mut mounts = HashMap::new();
        for service in services {
            mounts.insert(
                service.id().as_str().to_owned(),
                self.service_mounts(spec, service)?,
            );
        }

        let any_bridge = services
            .iter()
            .any(|service| service.network() == ContainerNetwork::Bridge);
        let (network, network_created) = if any_bridge {
            self.ensure_network(installation_id, spec.network())?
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
                    .resolve_image(spec, *source)
                    .map_err(DockerRuntimeTargetError::ImageResolution)?;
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

        Ok(RuntimeControlTargetOutcome::Accepted {
            state: AppRuntimeInstallationState::Prepared,
            changed: true,
        })
    }

    pub(super) fn activate_stack(
        &self,
        spec: &RuntimeInstallationSpec,
    ) -> Result<RuntimeControlTargetOutcome, DockerRuntimeTargetError<R::Error>> {
        let (fingerprint, _) = super::spec_fingerprint_and_sources::<R::Error>(spec)?;
        let installation_id = spec.identity().installation_id();
        let Some(name) = self.matching_stack(spec, &fingerprint)? else {
            return Ok(RuntimeControlTargetOutcome::Rejected);
        };
        if name.is_empty() {
            return Ok(RuntimeControlTargetOutcome::Conflict);
        }
        if self.stack_state(installation_id)? == AppRuntimeInstallationState::Active {
            return Ok(RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Active,
                changed: false,
            });
        }

        let order = stack_start_order(spec.runtime().services())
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

        for entry in service.environment() {
            let value = match entry.value() {
                ContainerEnvironmentValue::Plain(value) => value.clone(),
                ContainerEnvironmentValue::Secret(secret) => self.service_secret(spec, secret)?,
            };
            arguments.push("--env".to_owned());
            arguments.push(format!("{}={value}", entry.name().as_str()));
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
