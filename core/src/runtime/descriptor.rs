use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt;

use super::{
    ContainerCapability, ContainerNetwork, ContainerPortProtocol, ContainerService,
    ContainerServiceError, ContainerUser, RuntimeEntrypoint, RuntimeEntrypointId,
    RuntimeEntrypointKind, RuntimeKind,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeDescriptor {
    kind: RuntimeKind,
    entrypoints: Vec<RuntimeEntrypoint>,
    services: Vec<ContainerService>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeDescriptorError {
    DuplicateEntrypoint,
    IncompatibleEntrypoint {
        runtime: RuntimeKind,
        entrypoint: RuntimeEntrypointKind,
    },
    DuplicateService,
    InvalidService(ContainerServiceError),
    TooManyServices,
    ServiceDependencyMissing(RuntimeEntrypointId),
    ServiceDependencyCycle,
    DuplicateHostPort(u16, ContainerPortProtocol),
    ServiceEntrypointMissing(RuntimeEntrypointId),
    ServiceEntrypointUnknown(RuntimeEntrypointId),
    ServiceEntrypointOnHostNetwork(RuntimeEntrypointId),
    PrivilegedEndpointWithoutCapability(RuntimeEntrypointId),
    MissingService,
    EntrypointWithoutService(RuntimeEntrypointId),
    ServiceWithLegacyArtifact,
}

impl RuntimeDescriptor {
    pub fn new(kind: RuntimeKind) -> Self {
        Self {
            kind,
            entrypoints: Vec::new(),
            services: Vec::new(),
        }
    }

    pub fn web() -> Self {
        Self::new(RuntimeKind::Web)
    }

    pub fn container() -> Self {
        Self::new(RuntimeKind::Container)
    }

    pub fn native() -> Self {
        Self::new(RuntimeKind::Native)
    }

    pub fn upstream() -> Self {
        Self::new(RuntimeKind::Upstream)
    }

    pub fn kind(&self) -> RuntimeKind {
        self.kind
    }

    pub fn add_entrypoint(
        &mut self,
        entrypoint: RuntimeEntrypoint,
    ) -> Result<(), RuntimeDescriptorError> {
        if !self.accepts(entrypoint.kind()) {
            return Err(RuntimeDescriptorError::IncompatibleEntrypoint {
                runtime: self.kind,
                entrypoint: entrypoint.kind(),
            });
        }
        if self
            .entrypoints
            .iter()
            .any(|existing| existing.id() == entrypoint.id())
        {
            return Err(RuntimeDescriptorError::DuplicateEntrypoint);
        }
        self.entrypoints.push(entrypoint);
        Ok(())
    }

    pub fn add_service(&mut self, service: ContainerService) -> Result<(), RuntimeDescriptorError> {
        if self.kind != RuntimeKind::Container {
            return Err(RuntimeDescriptorError::IncompatibleEntrypoint {
                runtime: self.kind,
                entrypoint: RuntimeEntrypointKind::Endpoint,
            });
        }
        if self.services.len() >= super::container_service::MAX_SERVICES {
            return Err(RuntimeDescriptorError::TooManyServices);
        }
        if self
            .services
            .iter()
            .any(|existing| existing.id() == service.id())
        {
            return Err(RuntimeDescriptorError::DuplicateService);
        }
        service
            .validate()
            .map_err(RuntimeDescriptorError::InvalidService)?;
        self.services.push(service);
        Ok(())
    }

    /// Validates cross-service constraints. Call after all services and
    /// entrypoints have been added; `AppManifest::new` does so automatically.
    pub fn validate_services(&self) -> Result<(), RuntimeDescriptorError> {
        if self.kind != RuntimeKind::Container {
            if !self.services.is_empty() {
                return Err(RuntimeDescriptorError::IncompatibleEntrypoint {
                    runtime: self.kind,
                    entrypoint: RuntimeEntrypointKind::Endpoint,
                });
            }
            return Ok(());
        }

        if self.services.is_empty() {
            for entrypoint in &self.entrypoints {
                if let Some(service) = entrypoint
                    .target()
                    .endpoint()
                    .and_then(|endpoint| endpoint.service())
                {
                    return Err(RuntimeDescriptorError::EntrypointWithoutService(
                        service.clone(),
                    ));
                }
                if let Some(http) = entrypoint.target().http_endpoint()
                    && http.port() < 1024
                {
                    return Err(RuntimeDescriptorError::PrivilegedEndpointWithoutCapability(
                        entrypoint.id().clone(),
                    ));
                }
            }
            return Ok(());
        }

        let services: HashMap<&str, &ContainerService> = self
            .services
            .iter()
            .map(|service| (service.id().as_str(), service))
            .collect();

        for service in &self.services {
            for dependency in service.depends_on() {
                if !services.contains_key(dependency.as_str()) {
                    return Err(RuntimeDescriptorError::ServiceDependencyMissing(
                        dependency.clone(),
                    ));
                }
            }
        }
        self.validate_dependency_cycles()?;

        let mut host_ports = HashSet::new();
        for service in &self.services {
            for port in service.ports() {
                if !host_ports.insert((port.host(), port.protocol())) {
                    return Err(RuntimeDescriptorError::DuplicateHostPort(
                        port.host(),
                        port.protocol(),
                    ));
                }
            }
        }

        for entrypoint in &self.entrypoints {
            if entrypoint.kind() == RuntimeEntrypointKind::ContainerArtifact {
                return Err(RuntimeDescriptorError::ServiceWithLegacyArtifact);
            }
            let Some(endpoint) = entrypoint.target().endpoint() else {
                continue;
            };
            let Some(service_id) = endpoint.service() else {
                return Err(RuntimeDescriptorError::ServiceEntrypointMissing(
                    entrypoint.id().clone(),
                ));
            };
            let Some(service) = services.get(service_id.as_str()) else {
                return Err(RuntimeDescriptorError::ServiceEntrypointUnknown(
                    service_id.clone(),
                ));
            };
            if service.network() == ContainerNetwork::Host {
                return Err(RuntimeDescriptorError::ServiceEntrypointOnHostNetwork(
                    service_id.clone(),
                ));
            }
            if let Some(http) = endpoint.http()
                && http.port() < 1024
                && service.user() != ContainerUser::Image
                && !service.has_capability(ContainerCapability::NetBindService)
            {
                return Err(RuntimeDescriptorError::PrivilegedEndpointWithoutCapability(
                    entrypoint.id().clone(),
                ));
            }
        }

        Ok(())
    }

    fn validate_dependency_cycles(&self) -> Result<(), RuntimeDescriptorError> {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Mark {
            Visiting,
            Done,
        }

        fn visit<'a>(
            id: &'a str,
            services: &HashMap<&'a str, &'a ContainerService>,
            marks: &mut HashMap<&'a str, Mark>,
        ) -> Result<(), RuntimeDescriptorError> {
            match marks.get(id) {
                Some(Mark::Done) => return Ok(()),
                Some(Mark::Visiting) => return Err(RuntimeDescriptorError::ServiceDependencyCycle),
                None => {}
            }
            marks.insert(id, Mark::Visiting);
            let service = services
                .get(id)
                .ok_or(RuntimeDescriptorError::MissingService)?;
            for dependency in service.depends_on() {
                visit(dependency.as_str(), services, marks)?;
            }
            marks.insert(id, Mark::Done);
            Ok(())
        }

        let services: HashMap<&str, &ContainerService> = self
            .services
            .iter()
            .map(|service| (service.id().as_str(), service))
            .collect();
        let mut marks = HashMap::new();
        for service in &self.services {
            visit(service.id().as_str(), &services, &mut marks)?;
        }
        Ok(())
    }

    pub fn entrypoint(&self, id: &RuntimeEntrypointId) -> Option<&RuntimeEntrypoint> {
        self.entrypoints
            .iter()
            .find(|entrypoint| entrypoint.id() == id)
    }

    pub fn entrypoints(&self) -> &[RuntimeEntrypoint] {
        &self.entrypoints
    }

    pub fn services(&self) -> &[ContainerService] {
        &self.services
    }

    pub fn service(&self, id: &RuntimeEntrypointId) -> Option<&ContainerService> {
        self.services.iter().find(|service| service.id() == id)
    }

    pub fn has_services(&self) -> bool {
        !self.services.is_empty()
    }

    /// The single HTTP endpoint the app host may proxy, if the app declares
    /// one. The validator rejects more than one.
    pub fn container_http_endpoint(
        &self,
    ) -> Option<(&RuntimeEntrypointId, &super::ContainerHttpEndpoint)> {
        self.entrypoints.iter().find_map(|entrypoint| {
            entrypoint
                .target()
                .http_endpoint()
                .map(|http| (entrypoint.id(), http))
        })
    }

    fn accepts(&self, entrypoint: RuntimeEntrypointKind) -> bool {
        matches!(
            (self.kind, entrypoint),
            (RuntimeKind::Web, RuntimeEntrypointKind::WebAsset)
                | (RuntimeKind::Native, RuntimeEntrypointKind::NativeArtifact)
                | (
                    RuntimeKind::Container,
                    RuntimeEntrypointKind::ContainerArtifact | RuntimeEntrypointKind::Endpoint
                )
        )
    }
}

impl fmt::Display for RuntimeDescriptorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateEntrypoint => {
                write!(formatter, "runtime entrypoint id is already declared")
            }
            Self::IncompatibleEntrypoint {
                runtime,
                entrypoint,
            } => {
                write!(
                    formatter,
                    "runtime entrypoint kind '{entrypoint:?}' is incompatible with runtime '{runtime:?}'"
                )
            }
            Self::DuplicateService => {
                write!(formatter, "container service id is already declared")
            }
            Self::InvalidService(error) => {
                write!(formatter, "container service is invalid: {error}")
            }
            Self::TooManyServices => write!(
                formatter,
                "container runtime declares more than {} services",
                super::container_service::MAX_SERVICES
            ),
            Self::ServiceDependencyMissing(id) => {
                write!(
                    formatter,
                    "container service '{id}' depends on an unknown service"
                )
            }
            Self::ServiceDependencyCycle => {
                write!(formatter, "container service dependencies contain a cycle")
            }
            Self::DuplicateHostPort(port, protocol) => write!(
                formatter,
                "host port {port}/{} is published by more than one service",
                protocol.as_str()
            ),
            Self::ServiceEntrypointMissing(id) => write!(
                formatter,
                "container endpoint '{id}' does not name a service"
            ),
            Self::ServiceEntrypointUnknown(id) => write!(
                formatter,
                "container endpoint references unknown service '{id}'"
            ),
            Self::ServiceEntrypointOnHostNetwork(id) => write!(
                formatter,
                "container endpoint references service '{id}' with host networking"
            ),
            Self::PrivilegedEndpointWithoutCapability(id) => write!(
                formatter,
                "container endpoint '{id}' uses a privileged port without NET_BIND_SERVICE or the image user"
            ),
            Self::MissingService => write!(formatter, "container service is missing"),
            Self::EntrypointWithoutService(id) => write!(
                formatter,
                "container endpoint references service '{id}' but the runtime declares no services"
            ),
            Self::ServiceWithLegacyArtifact => write!(
                formatter,
                "container runtime mixes services with a legacy container-artifact entrypoint"
            ),
        }
    }
}

impl Error for RuntimeDescriptorError {}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::{
        ContainerEnvironment, ContainerEnvironmentValue, ContainerImageReference, ContainerPath,
        ContainerPort, ContainerVolume, PackagePath, RuntimeEndpointId,
    };

    fn service(id: &str) -> ContainerService {
        ContainerService::new(
            RuntimeEntrypointId::parse(id).unwrap(),
            ContainerImageReference::parse(format!(
                "ghcr.io/rumahl/{id}@sha256:{}",
                "a".repeat(64)
            ))
            .unwrap(),
        )
    }

    #[test]
    fn creates_web_runtime_descriptor() {
        assert_eq!(RuntimeDescriptor::web().kind(), RuntimeKind::Web);
    }

    #[test]
    fn creates_container_runtime_descriptor() {
        assert_eq!(
            RuntimeDescriptor::container().kind(),
            RuntimeKind::Container
        );
    }

    #[test]
    fn creates_native_runtime_descriptor() {
        assert_eq!(RuntimeDescriptor::native().kind(), RuntimeKind::Native);
    }

    #[test]
    fn web_runtime_accepts_package_asset_entrypoint() {
        let mut runtime = RuntimeDescriptor::web();

        let id = RuntimeEntrypointId::parse("main").unwrap();

        runtime
            .add_entrypoint(RuntimeEntrypoint::web_asset(
                id.clone(),
                PackagePath::parse("frontend/index.html").unwrap(),
            ))
            .unwrap();

        assert_eq!(runtime.entrypoints().len(), 1);
        assert_eq!(runtime.entrypoint(&id).unwrap().id(), &id);
    }

    #[test]
    fn container_runtime_accepts_artifact_and_endpoint_entrypoints() {
        let mut runtime = RuntimeDescriptor::container();

        runtime
            .add_entrypoint(RuntimeEntrypoint::container_artifact(
                RuntimeEntrypointId::parse("service").unwrap(),
                PackagePath::parse("runtime/server.oci").unwrap(),
            ))
            .unwrap();

        runtime
            .add_entrypoint(RuntimeEntrypoint::endpoint(
                RuntimeEntrypointId::parse("main").unwrap(),
                RuntimeEndpointId::parse("web").unwrap(),
            ))
            .unwrap();

        assert_eq!(runtime.entrypoints().len(), 2);
        runtime.validate_services().unwrap();
    }

    #[test]
    fn rejects_entrypoint_incompatible_with_runtime() {
        let mut runtime = RuntimeDescriptor::web();

        let result = runtime.add_entrypoint(RuntimeEntrypoint::container_artifact(
            RuntimeEntrypointId::parse("service").unwrap(),
            PackagePath::parse("runtime/server.oci").unwrap(),
        ));

        assert_eq!(
            result.unwrap_err(),
            RuntimeDescriptorError::IncompatibleEntrypoint {
                runtime: RuntimeKind::Web,
                entrypoint: RuntimeEntrypointKind::ContainerArtifact,
            }
        );
    }

    #[test]
    fn native_runtime_accepts_only_a_native_artifact() {
        use crate::NativeArtifact;
        let mut runtime = RuntimeDescriptor::native();
        runtime
            .add_entrypoint(RuntimeEntrypoint::native_artifact(
                RuntimeEntrypointId::parse("main").unwrap(),
                NativeArtifact::new(
                    PackagePath::parse("runtime/app").unwrap(),
                    "x86_64-unknown-linux-gnu",
                )
                .unwrap(),
            ))
            .unwrap();
        assert_eq!(runtime.entrypoints().len(), 1);
    }

    #[test]
    fn native_runtime_rejects_unmodeled_entrypoint() {
        let mut runtime = RuntimeDescriptor::native();

        let result = runtime.add_entrypoint(RuntimeEntrypoint::web_asset(
            RuntimeEntrypointId::parse("main").unwrap(),
            PackagePath::parse("frontend/index.html").unwrap(),
        ));

        assert_eq!(
            result.unwrap_err(),
            RuntimeDescriptorError::IncompatibleEntrypoint {
                runtime: RuntimeKind::Native,
                entrypoint: RuntimeEntrypointKind::WebAsset,
            }
        );
    }

    #[test]
    fn rejects_duplicate_entrypoint_id() {
        let mut runtime = RuntimeDescriptor::container();

        let id = RuntimeEntrypointId::parse("main").unwrap();

        runtime
            .add_entrypoint(RuntimeEntrypoint::endpoint(
                id.clone(),
                RuntimeEndpointId::parse("web").unwrap(),
            ))
            .unwrap();

        let result = runtime.add_entrypoint(RuntimeEntrypoint::container_artifact(
            id,
            PackagePath::parse("runtime/server.oci").unwrap(),
        ));

        assert_eq!(
            result.unwrap_err(),
            RuntimeDescriptorError::DuplicateEntrypoint
        );
    }

    #[test]
    fn adds_services_and_accepts_a_service_endpoint() {
        let mut runtime = RuntimeDescriptor::container();
        runtime.add_service(service("server")).unwrap();
        runtime
            .add_entrypoint(RuntimeEntrypoint::container_endpoint_for_service(
                RuntimeEntrypointId::parse("main").unwrap(),
                RuntimeEntrypointId::parse("server").unwrap(),
                RuntimeEndpointId::parse("web").unwrap(),
                crate::ContainerHttpEndpoint::http(8080, "/", None).unwrap(),
            ))
            .unwrap();
        runtime.validate_services().unwrap();
        let (_, http) = runtime.container_http_endpoint().unwrap();
        assert_eq!(http.port(), 8080);
    }

    #[test]
    fn validates_dependencies_ports_and_privileged_endpoints() {
        let mut database = service("database");
        database = database.with_ports(vec![
            ContainerPort::new(5432, 5432, ContainerPortProtocol::Tcp).unwrap(),
        ]);
        let mut server = service("server")
            .with_dependencies(vec![RuntimeEntrypointId::parse("database").unwrap()]);
        server = server.with_environment(vec![
            ContainerEnvironment::new(
                "DB_PASSWORD",
                ContainerEnvironmentValue::Secret(
                    RuntimeEntrypointId::parse("db-password").unwrap(),
                ),
            )
            .unwrap(),
        ]);

        let mut runtime = RuntimeDescriptor::container();
        runtime.add_service(database).unwrap();
        runtime.add_service(server).unwrap();
        runtime
            .add_entrypoint(RuntimeEntrypoint::container_endpoint_for_service(
                RuntimeEntrypointId::parse("main").unwrap(),
                RuntimeEntrypointId::parse("server").unwrap(),
                RuntimeEndpointId::parse("web").unwrap(),
                crate::ContainerHttpEndpoint::http(80, "/", None).unwrap(),
            ))
            .unwrap();
        assert!(matches!(
            runtime.validate_services(),
            Err(RuntimeDescriptorError::PrivilegedEndpointWithoutCapability(
                _
            ))
        ));
    }

    #[test]
    fn rejects_dependency_cycles_and_duplicate_host_ports() {
        let mut first =
            service("first").with_dependencies(vec![RuntimeEntrypointId::parse("second").unwrap()]);
        first = first.with_ports(vec![
            ContainerPort::new(80, 8080, ContainerPortProtocol::Tcp).unwrap(),
        ]);
        let mut second =
            service("second").with_dependencies(vec![RuntimeEntrypointId::parse("first").unwrap()]);
        second = second.with_ports(vec![
            ContainerPort::new(80, 8080, ContainerPortProtocol::Tcp).unwrap(),
        ]);
        let mut runtime = RuntimeDescriptor::container();
        runtime.add_service(first).unwrap();
        runtime.add_service(second).unwrap();
        assert!(matches!(
            runtime.validate_services(),
            Err(RuntimeDescriptorError::ServiceDependencyCycle)
        ));
    }

    #[test]
    fn accepts_volume_and_environment_helpers() {
        let volume = ContainerVolume::new(
            RuntimeEntrypointId::parse("data").unwrap(),
            ContainerPath::parse("/data").unwrap(),
            false,
        );
        let service = service("server").with_volumes(vec![volume]);
        service.validate().unwrap();
    }
}
