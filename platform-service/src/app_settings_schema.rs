//! Effective app setting declarations for the shell.
//!
//! Most declarations come from the signed package manifest. Official store
//! packages historically shipped without a settings schema, so rumahl OS adds
//! a conservative built-in schema per known app: typed toggles, text fields,
//! selects and secrets for the options users actually configure. Package
//! declarations always take precedence by key.

use rumahl_core::{
    AppManifest, AppSettingDeclaration, AppSettingDefault, AppSettingKey, AppSettingKind,
    AppSettingOption, ContainerEnvironmentName, RuntimeKind,
};

/// Returns the manifest declarations plus built-in defaults for known apps.
pub fn effective_settings(manifest: &AppManifest) -> Vec<AppSettingDeclaration> {
    let mut settings = manifest.settings().to_vec();
    let app_id = manifest.app_id().as_str();
    let is_container = manifest.runtime().kind() == RuntimeKind::Container;
    let mut builtins = if is_container {
        builtin_container_settings(app_id, manifest)
    } else {
        Vec::new()
    };
    let mut seen: std::collections::HashSet<String> = settings
        .iter()
        .map(|setting| setting.key().as_str().to_owned())
        .collect();
    // Do not add a second setting that maps to the same environment variable.
    let mut mapped_envs: std::collections::HashSet<String> = settings
        .iter()
        .filter_map(|setting| setting.environment().map(|env| env.as_str().to_owned()))
        .collect();
    for setting in builtins.drain(..) {
        let key = setting.key().as_str().to_owned();
        let env = setting.environment().map(|env| env.as_str().to_owned());
        if seen.contains(&key) || env.as_ref().is_some_and(|env| mapped_envs.contains(env)) {
            continue;
        }
        seen.insert(key);
        if let Some(env) = env {
            mapped_envs.insert(env);
        }
        settings.push(setting);
    }
    settings
}

fn declaration(
    key: &str,
    title: &str,
    description: &str,
    kind: AppSettingKind,
    environment: Option<&str>,
    default: Option<AppSettingDefault>,
) -> AppSettingDeclaration {
    let key = AppSettingKey::parse(key).expect("built-in setting key is valid");
    let mut setting = AppSettingDeclaration::new(key, title, kind)
        .expect("built-in setting title is valid")
        .with_description(description)
        .expect("built-in setting description is valid");
    if let Some(environment) = environment {
        let environment = ContainerEnvironmentName::parse(environment)
            .expect("built-in environment name is valid");
        setting = setting.with_environment(environment);
    }
    if let Some(default) = default {
        setting = setting
            .with_default(default)
            .expect("built-in setting default matches its kind");
    }
    setting
}

fn text(
    key: &str,
    title: &str,
    description: &str,
    env: Option<&str>,
    default: Option<&str>,
) -> AppSettingDeclaration {
    declaration(
        key,
        title,
        description,
        AppSettingKind::Text,
        env,
        default.map(|value| AppSettingDefault::Text(value.to_owned())),
    )
}

fn secret(key: &str, title: &str, description: &str, env: Option<&str>) -> AppSettingDeclaration {
    declaration(key, title, description, AppSettingKind::Secret, env, None)
}

fn toggle(
    key: &str,
    title: &str,
    description: &str,
    env: Option<&str>,
    default: bool,
) -> AppSettingDeclaration {
    declaration(
        key,
        title,
        description,
        AppSettingKind::Boolean,
        env,
        Some(AppSettingDefault::Boolean(default)),
    )
}

fn select(
    key: &str,
    title: &str,
    description: &str,
    env: Option<&str>,
    options: &[(&str, &str)],
    default: &str,
) -> AppSettingDeclaration {
    let options = options
        .iter()
        .map(|(value, label)| {
            AppSettingOption::new(*value, *label).expect("built-in option is valid")
        })
        .collect();
    declaration(
        key,
        title,
        description,
        AppSettingKind::Select { options },
        env,
        Some(AppSettingDefault::Select(default.to_owned())),
    )
}

fn timezone_setting() -> AppSettingDeclaration {
    text(
        "timezone",
        "Time zone",
        "IANA time zone used by the app for logs and schedules, for example Europe/Berlin or UTC.",
        Some("TZ"),
        Some("UTC"),
    )
}

fn tailscale_settings() -> Vec<AppSettingDeclaration> {
    vec![
        secret(
            "auth_key",
            "Auth key",
            "Tailscale auth key used to sign this device into your tailnet. It is stored encrypted and never shown again. You can also sign in through the link in the live log.",
            Some("TS_AUTHKEY"),
        ),
        text(
            "hostname",
            "Device name",
            "Name this device should use in your tailnet. Leave empty to use the Tailscale default.",
            Some("TS_HOSTNAME"),
            None,
        ),
        toggle(
            "accept_dns",
            "Accept DNS",
            "Use the DNS settings and MagicDNS names configured for your tailnet.",
            Some("TS_ACCEPT_DNS"),
            true,
        ),
        toggle(
            "accept_routes",
            "Accept routes",
            "Accept subnet routes advertised by other devices in your tailnet.",
            None,
            false,
        ),
        toggle(
            "advertise_connector",
            "Advertise as an app connector",
            "Offer this device as a Tailscale app connector for domain-based routing.",
            None,
            false,
        ),
        toggle(
            "advertise_exit_node",
            "Advertise as an exit node",
            "Allow other devices in your tailnet to route their internet traffic through this device.",
            None,
            false,
        ),
        text(
            "advertise_routes",
            "Advertise subnet routes",
            "Comma-separated subnets this device should make reachable, for example 192.168.1.0/24.",
            Some("TS_ROUTES"),
            None,
        ),
        text(
            "advertise_tags",
            "Advertise tags",
            "Comma-separated tags applied to this device, for example tag:server,tag:home.",
            None,
            None,
        ),
        text(
            "exit_node",
            "Use exit node",
            "Tailscale IP, MagicDNS name or auto:any of another node to route internet traffic through. LAN access stays enabled.",
            None,
            None,
        ),
        toggle(
            "log_suppression",
            "Log suppression",
            "Keep container logs concise once Tailscale has emitted its startup lines.",
            None,
            true,
        ),
        toggle(
            "log_upload",
            "Upload logs",
            "Allow Tailscale client log uploads. When off, tailscaled runs with --no-logs-no-support.",
            None,
            false,
        ),
        text(
            "login_server",
            "Login server",
            "Control server used for login. Leave empty for the default Tailscale control plane or enter your Headscale URL.",
            None,
            None,
        ),
        toggle(
            "snat_subnet_routes",
            "Source NAT for subnet routes",
            "Apply source NAT to traffic forwarded to advertised subnet routes.",
            None,
            true,
        ),
        toggle(
            "stateful_filtering",
            "Stateful filtering",
            "Enable Tailscale's stateful packet filtering for subnet and exit-node traffic.",
            None,
            false,
        ),
        toggle(
            "userspace_networking",
            "Userspace networking",
            "Run without a TUN device. Leave off so VPN routes and subnet access work through the host network.",
            Some("TS_USERSPACE"),
            false,
        ),
        toggle(
            "auth_once",
            "Only sign in once",
            "Keep the existing node identity and skip a new login when the container starts again.",
            Some("TS_AUTH_ONCE"),
            false,
        ),
        text(
            "extra_args",
            "Extra arguments",
            "Additional flags passed to tailscale up. Use this only for options not covered above.",
            None,
            None,
        ),
        toggle(
            "enable_metrics",
            "Local metrics",
            "Expose client metrics on the container's local address for diagnostics.",
            Some("TS_ENABLE_METRICS"),
            false,
        ),
    ]
}

fn builtin_container_settings(app_id: &str, manifest: &AppManifest) -> Vec<AppSettingDeclaration> {
    if app_id == "com.tailscale.server" {
        return tailscale_settings();
    }
    let mut settings = Vec::new();
    // Service providers are plumbing for other apps; only expose user-facing
    // options on ordinary container applications.
    if manifest.service_provider().is_some() {
        return settings;
    }
    settings.push(timezone_setting());
    match app_id {
        "com.nextcloud.server" => settings.extend([
            text(
                "admin_user",
                "Admin username",
                "Initial administrator username created on first start.",
                Some("NEXTCLOUD_ADMIN_USER"),
                Some("admin"),
            ),
            secret(
                "admin_password",
                "Admin password",
                "Initial administrator password created on first start. Leave empty to keep the generated secret.",
                Some("NEXTCLOUD_ADMIN_PASSWORD"),
            ),
            text(
                "trusted_domains",
                "Trusted domains",
                "Space-separated domains Nextcloud accepts. * allows every host name.",
                Some("NEXTCLOUD_TRUSTED_DOMAINS"),
                Some("*"),
            ),
            text(
                "php_memory_limit",
                "PHP memory limit",
                "Maximum memory a Nextcloud PHP request may use, for example 512M or 1G.",
                Some("PHP_MEMORY_LIMIT"),
                Some("512M"),
            ),
        ]),
        "com.nginxproxymanager.server" => settings.push(toggle(
            "disable_ipv6",
            "Disable IPv6",
            "Disable IPv6 support inside Nginx Proxy Manager when your network does not provide it.",
            Some("DISABLE_IPV6"),
            false,
        )),
        "com.ollama.server" => settings.extend([
            text(
                "keep_alive",
                "Keep models loaded",
                "How long a model stays in memory after its last request, for example 5m, 1h or -1 to keep it forever.",
                Some("OLLAMA_KEEP_ALIVE"),
                Some("5m"),
            ),
            text(
                "num_parallel",
                "Parallel requests",
                "Number of requests Ollama processes in parallel per model.",
                Some("OLLAMA_NUM_PARALLEL"),
                Some("1"),
            ),
        ]),
        "com.openwebui.app" => settings.extend([
            text(
                "webui_name",
                "Interface name",
                "Name shown in the browser title and header of Open WebUI.",
                Some("WEBUI_NAME"),
                Some("Open WebUI"),
            ),
            toggle(
                "enable_signup",
                "Allow sign-ups",
                "Allow new users to create an account in Open WebUI.",
                Some("ENABLE_SIGNUP"),
                false,
            ),
        ]),
        "com.paperless-ngx.server" => settings.extend([
            text(
                "ocr_language",
                "OCR language",
                "Tesseract language pack used for scanned documents, for example eng, deu or eng+deu.",
                Some("PAPERLESS_OCR_LANGUAGE"),
                Some("eng"),
            ),
            text(
                "task_workers",
                "Task workers",
                "Number of background workers Paperless uses for consuming and OCR.",
                Some("PAPERLESS_TASK_WORKERS"),
                Some("1"),
            ),
        ]),
        "io.mealie.server" => settings.extend([
            text(
                "base_url",
                "Base URL",
                "Address users open Mealie on, used for links and redirects.",
                Some("BASE_URL"),
                Some("http://localhost:9000"),
            ),
            toggle(
                "allow_signup",
                "Allow sign-ups",
                "Allow new users to register in Mealie.",
                Some("ALLOW_SIGNUP"),
                false,
            ),
        ]),
        "link.linkding.server" => settings.extend([
            toggle(
                "disable_background_tasks",
                "Disable background tasks",
                "Skip link prefetching and background maintenance tasks.",
                Some("LD_DISABLE_BACKGROUND_TASKS"),
                false,
            ),
            toggle(
                "disable_url_validation",
                "Disable URL validation",
                "Allow saving links without checking that the target is reachable.",
                Some("LD_DISABLE_URL_VALIDATION"),
                false,
            ),
        ]),
        "net.pi-hole.server" => settings.extend([
            text(
                "dns_upstreams",
                "Upstream DNS servers",
                "Semicolon-separated upstream DNS servers Pi-hole forwards to, for example 1.1.1.1;8.8.8.8.",
                Some("FTLCONF_dns_upstreams"),
                Some("1.1.1.1;8.8.8.8"),
            ),
            select(
                "dns_listening_mode",
                "DNS listening mode",
                "Which interfaces Pi-hole DNS answers on.",
                Some("FTLCONF_dns_listeningMode"),
                &[
                    ("all", "All interfaces"),
                    ("local", "Local subnet only"),
                    ("bind", "Selected interfaces"),
                    ("none", "None"),
                ],
                "all",
            ),
        ]),
        "org.freshrss.server" => settings.push(text(
            "cron_minute",
            "Cron minute",
            "Minutes when feeds refresh, in cron syntax, for example 1,31.",
            Some("CRON_MIN"),
            Some("1,31"),
        )),
        "org.jellyfin.server" => settings.push(text(
            "published_server_url",
            "Published server URL",
            "Public URL Jellyfin advertises to clients behind a reverse proxy or on a custom port.",
            Some("JELLYFIN_PublishedServerUrl"),
            None,
        )),
        _ => {}
    }
    settings
}
