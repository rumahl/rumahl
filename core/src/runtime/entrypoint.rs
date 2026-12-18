use super::{
    ContainerHttpEndpoint, NativeArtifact, PackagePath, RuntimeEndpointId, RuntimeEntrypointId,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeEntrypointKind {
    WebAsset,
    ContainerArtifact,
    Endpoint,
    NativeArtifact,
}

/// A named container endpoint. The name is the stable identity used by OIDC
/// declarations and the supervisor; the optional HTTP metadata makes the
/// endpoint reachable as an app surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerEndpoint {
    id: RuntimeEndpointId,
    service: Option<RuntimeEntrypointId>,
    http: Option<ContainerHttpEndpoint>,
}

impl ContainerEndpoint {
    pub fn new(id: RuntimeEndpointId) -> Self {
        Self {
            id,
            service: None,
            http: None,
        }
    }

    pub fn with_http(mut self, http: ContainerHttpEndpoint) -> Self {
        self.http = Some(http);
        self
    }

    pub fn with_service(mut self, service: RuntimeEntrypointId) -> Self {
        self.service = Some(service);
        self
    }

    pub fn id(&self) -> &RuntimeEndpointId {
        &self.id
    }

    /// The container service this endpoint belongs to. `None` is the legacy
    /// single-artifact form.
    pub fn service(&self) -> Option<&RuntimeEntrypointId> {
        self.service.as_ref()
    }

    pub fn http(&self) -> Option<&ContainerHttpEndpoint> {
        self.http.as_ref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeEntrypointTarget {
    WebAsset(PackagePath),
    ContainerArtifact(PackagePath),
    Endpoint(ContainerEndpoint),
    NativeArtifact(NativeArtifact),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeEntrypoint {
    id: RuntimeEntrypointId,
    target: RuntimeEntrypointTarget,
}

impl RuntimeEntrypoint {
    pub fn web_asset(id: RuntimeEntrypointId, path: PackagePath) -> Self {
        Self {
            id,
            target: RuntimeEntrypointTarget::WebAsset(path),
        }
    }

    pub fn container_artifact(id: RuntimeEntrypointId, artifact: PackagePath) -> Self {
        Self {
            id,
            target: RuntimeEntrypointTarget::ContainerArtifact(artifact),
        }
    }

    /// A named endpoint without HTTP metadata. Kept for declarations that only
    /// need a stable OIDC callback target.
    pub fn endpoint(id: RuntimeEntrypointId, endpoint: RuntimeEndpointId) -> Self {
        Self {
            id,
            target: RuntimeEntrypointTarget::Endpoint(ContainerEndpoint::new(endpoint)),
        }
    }

    /// A named service endpoint without HTTP metadata.
    pub fn service_endpoint(
        id: RuntimeEntrypointId,
        service: RuntimeEntrypointId,
        endpoint: RuntimeEndpointId,
    ) -> Self {
        Self {
            id,
            target: RuntimeEntrypointTarget::Endpoint(
                ContainerEndpoint::new(endpoint).with_service(service),
            ),
        }
    }

    /// A container HTTP endpoint the app host may proxy.
    pub fn container_endpoint(
        id: RuntimeEntrypointId,
        endpoint: RuntimeEndpointId,
        http: ContainerHttpEndpoint,
    ) -> Self {
        Self {
            id,
            target: RuntimeEntrypointTarget::Endpoint(
                ContainerEndpoint::new(endpoint).with_http(http),
            ),
        }
    }

    /// A container HTTP endpoint bound to one service in a container stack.
    pub fn container_endpoint_for_service(
        id: RuntimeEntrypointId,
        service: RuntimeEntrypointId,
        endpoint: RuntimeEndpointId,
        http: ContainerHttpEndpoint,
    ) -> Self {
        Self {
            id,
            target: RuntimeEntrypointTarget::Endpoint(
                ContainerEndpoint::new(endpoint)
                    .with_service(service)
                    .with_http(http),
            ),
        }
    }

    pub fn native_artifact(id: RuntimeEntrypointId, artifact: impl Into<NativeArtifact>) -> Self {
        Self {
            id,
            target: RuntimeEntrypointTarget::NativeArtifact(artifact.into()),
        }
    }

    pub fn id(&self) -> &RuntimeEntrypointId {
        &self.id
    }

    pub fn target(&self) -> &RuntimeEntrypointTarget {
        &self.target
    }

    pub fn kind(&self) -> RuntimeEntrypointKind {
        self.target.kind()
    }
}

impl RuntimeEntrypointTarget {
    pub fn kind(&self) -> RuntimeEntrypointKind {
        match self {
            Self::WebAsset(_) => RuntimeEntrypointKind::WebAsset,
            Self::ContainerArtifact(_) => RuntimeEntrypointKind::ContainerArtifact,
            Self::Endpoint(_) => RuntimeEntrypointKind::Endpoint,
            Self::NativeArtifact(_) => RuntimeEntrypointKind::NativeArtifact,
        }
    }

    pub fn package_path(&self) -> Option<&PackagePath> {
        match self {
            Self::WebAsset(path) | Self::ContainerArtifact(path) => Some(path),
            Self::NativeArtifact(artifact) => Some(artifact.path()),
            Self::Endpoint(_) => None,
        }
    }

    pub fn endpoint(&self) -> Option<&ContainerEndpoint> {
        match self {
            Self::Endpoint(endpoint) => Some(endpoint),
            Self::WebAsset(_) | Self::ContainerArtifact(_) | Self::NativeArtifact(_) => None,
        }
    }

    pub fn endpoint_id(&self) -> Option<&RuntimeEndpointId> {
        self.endpoint().map(ContainerEndpoint::id)
    }

    pub fn http_endpoint(&self) -> Option<&ContainerHttpEndpoint> {
        self.endpoint().and_then(ContainerEndpoint::http)
    }

    pub fn native_artifact(&self) -> Option<&NativeArtifact> {
        match self {
            Self::NativeArtifact(artifact) => Some(artifact),
            Self::WebAsset(_) | Self::ContainerArtifact(_) | Self::Endpoint(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_web_asset_entrypoint() {
        let entrypoint = RuntimeEntrypoint::web_asset(
            RuntimeEntrypointId::parse("main").unwrap(),
            PackagePath::parse("frontend/index.html").unwrap(),
        );

        assert_eq!(entrypoint.id().as_str(), "main");
        assert_eq!(entrypoint.kind(), RuntimeEntrypointKind::WebAsset);
        assert_eq!(
            entrypoint.target().package_path().unwrap().as_str(),
            "frontend/index.html"
        );
    }

    #[test]
    fn creates_container_targets() {
        let service = RuntimeEntrypoint::container_artifact(
            RuntimeEntrypointId::parse("service").unwrap(),
            PackagePath::parse("runtime/server.oci").unwrap(),
        );

        let main = RuntimeEntrypoint::endpoint(
            RuntimeEntrypointId::parse("main").unwrap(),
            RuntimeEndpointId::parse("web").unwrap(),
        );

        assert_eq!(service.kind(), RuntimeEntrypointKind::ContainerArtifact);
        assert_eq!(main.kind(), RuntimeEntrypointKind::Endpoint);
        assert_eq!(main.target().endpoint_id().unwrap().as_str(), "web");
        assert!(main.target().http_endpoint().is_none());
    }

    #[test]
    fn carries_a_native_artifact() {
        let artifact = NativeArtifact::new(
            PackagePath::parse("runtime/app").unwrap(),
            "x86_64-unknown-linux-gnu",
        )
        .unwrap();
        let entrypoint = RuntimeEntrypoint::native_artifact(
            RuntimeEntrypointId::parse("main").unwrap(),
            artifact,
        );
        assert_eq!(entrypoint.kind(), RuntimeEntrypointKind::NativeArtifact);
        assert_eq!(
            entrypoint
                .target()
                .native_artifact()
                .unwrap()
                .path()
                .as_str(),
            "runtime/app"
        );
    }

    #[test]
    fn carries_the_http_surface_of_a_container_endpoint() {
        let main = RuntimeEntrypoint::container_endpoint(
            RuntimeEntrypointId::parse("main").unwrap(),
            RuntimeEndpointId::parse("web").unwrap(),
            ContainerHttpEndpoint::http(8080, "/", None).unwrap(),
        );

        let http = main.target().http_endpoint().unwrap();
        assert_eq!(http.port(), 8080);
        assert_eq!(http.path(), "/");
    }
}
