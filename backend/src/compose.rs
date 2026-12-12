//! Docker Compose document handling: variable interpolation, validation,
//! published-port extraction, app metadata (`x-feather` / `x-casaos`) and the
//! adjustments needed to run Runtipi templates outside Runtipi.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use yaml_serde::{Mapping, Value};

/// Top-level extension Feather writes with an app's display metadata. Docker
/// Compose ignores `x-` keys, so the compose file stays the single source of truth.
pub const FEATHER_KEY: &str = "x-feather";
const CASAOS_KEY: &str = "x-casaos";

// ---------------------------------------------------------------------------
// Parsing and interpolation
// ---------------------------------------------------------------------------

pub fn parse(text: &str) -> Result<Value, String> {
    let value: Value = yaml_serde::from_str(text).map_err(|err| format!("YAML error: {err}"))?;
    if !value.is_mapping() {
        return Err("the compose file must be a YAML mapping with a `services` key".into());
    }
    Ok(value)
}

pub fn to_yaml(value: &Value) -> Result<String, String> {
    yaml_serde::to_string(value).map_err(|err| format!("cannot serialise compose file: {err}"))
}

/// Compose-style variable interpolation: `$VAR`, `${VAR}`, `${VAR:-default}`,
/// `${VAR-default}`, `${VAR:?err}` (treated as empty) and `$$` for a literal `$`.
pub fn interpolate(input: &str, vars: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c != '$' {
            out.push(c);
            i += 1;
            continue;
        }
        match chars.get(i + 1) {
            Some('$') => {
                out.push('$');
                i += 2;
            }
            Some('{') => {
                let Some(close) = chars[i + 2..].iter().position(|&c| c == '}') else {
                    out.extend(&chars[i..]);
                    break;
                };
                let body: String = chars[i + 2..i + 2 + close].iter().collect();
                out.push_str(&resolve(&body, vars));
                i += close + 3;
            }
            Some(next) if next.is_ascii_alphabetic() || *next == '_' => {
                let start = i + 1;
                let mut end = start;
                while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '_') {
                    end += 1;
                }
                let name: String = chars[start..end].iter().collect();
                out.push_str(vars.get(&name).map(String::as_str).unwrap_or(""));
                i = end;
            }
            _ => {
                out.push('$');
                i += 1;
            }
        }
    }
    out
}

fn resolve(body: &str, vars: &HashMap<String, String>) -> String {
    // The operator is whatever follows the variable name.
    let name_len = body
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(body.len());
    let (name, rest) = body.split_at(name_len);
    let value = vars.get(name);
    let (op, arg) = if let Some(arg) = rest.strip_prefix(':') {
        (arg.chars().next(), (true, arg.get(1..).unwrap_or("")))
    } else {
        (rest.chars().next(), (false, rest.get(1..).unwrap_or("")))
    };
    let (strict_empty, arg) = arg;
    let set = match value {
        Some(v) => !(strict_empty && v.is_empty()),
        None => false,
    };
    match op {
        Some('-') if set => value.cloned().unwrap_or_default(),
        Some('-') => interpolate(arg, vars),
        Some('+') if set => interpolate(arg, vars),
        Some('+') => String::new(),
        _ => value.cloned().unwrap_or_default(),
    }
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn services(doc: &Value) -> Option<&Mapping> {
    doc.get("services").and_then(Value::as_mapping)
}

// ---------------------------------------------------------------------------
// Ports
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostPort {
    pub service: String,
    pub port: u16,
    pub protocol: String,
}

/// Host ports published by every service, after interpolation.
pub fn host_ports(doc: &Value, vars: &HashMap<String, String>) -> Result<Vec<HostPort>, String> {
    let mut result = Vec::new();
    let Some(services) = services(doc) else {
        return Ok(result);
    };
    for (name, service) in services {
        let name = scalar(name).unwrap_or_default();
        let Some(ports) = service.get("ports").and_then(Value::as_sequence) else {
            continue;
        };
        for entry in ports {
            let parsed = match entry {
                Value::Mapping(map) => parse_long_port(map, vars),
                other => match scalar(other) {
                    Some(text) => parse_short_port(&interpolate(&text, vars)),
                    None => Err("unsupported port entry".into()),
                },
            }
            .map_err(|err| format!("service `{name}`: {err}"))?;
            for (port, protocol) in parsed {
                result.push(HostPort {
                    service: name.clone(),
                    port,
                    protocol,
                });
            }
        }
    }
    Ok(result)
}

fn parse_port_range(text: &str) -> Result<Vec<u16>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let (start, end) = match text.split_once('-') {
        Some((a, b)) => (a, b),
        None => (text, text),
    };
    let start: u16 = start.trim().parse().map_err(|_| format!("invalid port `{text}`"))?;
    let end: u16 = end.trim().parse().map_err(|_| format!("invalid port `{text}`"))?;
    if start == 0 || end < start || end - start > 1000 {
        return Err(format!("invalid port range `{text}`"));
    }
    Ok((start..=end).collect())
}

/// `[ip:]host:container[/proto]` — returns the host side only.
fn parse_short_port(text: &str) -> Result<Vec<(u16, String)>, String> {
    let (spec, protocol) = match text.rsplit_once('/') {
        Some((spec, proto)) => (spec, proto.to_ascii_lowercase()),
        None => (text, "tcp".to_owned()),
    };
    // Strip a bracketed IPv6 bind address first.
    let spec = match spec.strip_prefix('[') {
        Some(rest) => rest.split_once("]:").map(|(_, r)| r).ok_or("invalid IPv6 binding")?,
        None => spec,
    };
    let parts: Vec<&str> = spec.split(':').collect();
    let host = match parts.len() {
        1 => return Ok(Vec::new()),
        2 => parts[0],
        3 => parts[1],
        _ => return Err(format!("invalid port mapping `{text}`")),
    };
    // The container side must be a valid port too.
    parse_port_range(parts[parts.len() - 1])?;
    Ok(parse_port_range(host)?
        .into_iter()
        .map(|p| (p, protocol.clone()))
        .collect())
}

fn parse_long_port(map: &Mapping, vars: &HashMap<String, String>) -> Result<Vec<(u16, String)>, String> {
    let protocol = map
        .get("protocol")
        .and_then(scalar)
        .unwrap_or_else(|| "tcp".into());
    match map.get("published").and_then(scalar) {
        Some(published) => Ok(parse_port_range(&interpolate(&published, vars))?
            .into_iter()
            .map(|p| (p, protocol.clone()))
            .collect()),
        None => Ok(Vec::new()),
    }
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

pub struct ValidationContext<'a> {
    /// Ports the daemon listens on, which apps may not publish.
    pub reserved_ports: &'a [u16],
    /// Host paths bind mounts are expected to live under.
    pub data_roots: &'a [String],
    pub vars: &'a HashMap<String, String>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Validation {
    pub valid: bool,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub services: Vec<String>,
}

pub fn validate(text: &str, ctx: &ValidationContext) -> Validation {
    let mut report = Validation::default();
    let doc = match parse(text) {
        Ok(doc) => doc,
        Err(err) => {
            report.errors.push(err);
            return report;
        }
    };

    match services(&doc) {
        None => report.errors.push("the compose file has no `services`".into()),
        Some(map) if map.is_empty() => report.errors.push("`services` is empty".into()),
        Some(map) => {
            for (name, service) in map {
                let name = scalar(name).unwrap_or_default();
                report.services.push(name.clone());
                check_service(&name, service, ctx, &mut report);
            }
        }
    }

    match host_ports(&doc, ctx.vars) {
        Ok(ports) => {
            let mut seen: HashMap<(u16, String), String> = HashMap::new();
            for p in ports {
                if ctx.reserved_ports.contains(&p.port) {
                    report.errors.push(format!(
                        "service `{}` publishes port {}, which Feather OS uses for its own interface",
                        p.service, p.port
                    ));
                }
                if let Some(other) = seen.insert((p.port, p.protocol.clone()), p.service.clone()) {
                    report.errors.push(format!(
                        "port {}/{} is published by both `{}` and `{}`",
                        p.port, p.protocol, other, p.service
                    ));
                }
            }
        }
        Err(err) => report.errors.push(err),
    }

    report.valid = report.errors.is_empty();
    report
}

fn check_service(name: &str, service: &Value, ctx: &ValidationContext, report: &mut Validation) {
    let Some(map) = service.as_mapping() else {
        report.errors.push(format!("service `{name}` must be a mapping"));
        return;
    };
    if map.get("image").is_none() && map.get("build").is_none() {
        report.errors.push(format!("service `{name}` needs an `image` or `build`"));
    }
    if map.get("privileged").and_then(Value::as_bool) == Some(true) {
        report.warnings.push(format!("service `{name}` runs privileged, with full access to the host"));
    }
    if map.get("network_mode").and_then(scalar).as_deref() == Some("host") {
        report.warnings.push(format!(
            "service `{name}` uses host networking; its ports are not isolated"
        ));
    }
    for source in bind_sources(map, ctx.vars) {
        if source == "/var/run/docker.sock" || source == "/run/docker.sock" {
            report.warnings.push(format!(
                "service `{name}` mounts the Docker socket, which grants root control of the server"
            ));
            continue;
        }
        let harmless = ["/etc/localtime", "/etc/timezone", "/dev/"]
            .iter()
            .any(|prefix| source.starts_with(prefix));
        let relative = source.starts_with("./") || source.starts_with("../") || source == ".";
        let in_data = ctx
            .data_roots
            .iter()
            .any(|root| source == *root || source.starts_with(&format!("{}/", root.trim_end_matches('/'))));
        if !(harmless || relative || in_data) {
            report.warnings.push(format!(
                "service `{name}` mounts `{source}` from outside /DATA"
            ));
        }
    }
}

/// Fields affecting exposure, image selection and persistent data in the draft.
pub fn upgrade_fields(text: &str, vars: &HashMap<String,String>) -> Result<std::collections::BTreeMap<String,String>, String> {
    let doc = parse(text)?;
    let mut fields = std::collections::BTreeMap::new();
    let services = services(&doc).ok_or("Missing services")?;
    for (key, service) in services {
        let name = scalar(key).ok_or("Invalid service name")?;
        for field in ["image","ports","volumes","privileged","cap_add","cap_drop","devices","security_opt","network_mode","pid","ipc","user","read_only"] {
            if let Some(value) = service.get(field) {
                let rendered = yaml_serde::to_string(value).map_err(|e| e.to_string())?;
                fields.insert(format!("{name} / {field}"),interpolate(rendered.trim(),vars));
            }
        }
    }
    Ok(fields)
}

/// Host paths of bind mounts (named volumes are skipped).
pub fn host_paths(doc: &Value, vars: &HashMap<String,String>) -> Vec<String> {
    services(doc).into_iter().flat_map(|map| map.values())
        .filter_map(Value::as_mapping).flat_map(|svc|bind_sources(svc,vars)).collect()
}

fn bind_sources(service: &Mapping, vars: &HashMap<String, String>) -> Vec<String> {
    let Some(volumes) = service.get("volumes").and_then(Value::as_sequence) else {
        return Vec::new();
    };
    volumes
        .iter()
        .filter_map(|entry| match entry {
            Value::Mapping(map) => {
                let kind = map.get("type").and_then(scalar).unwrap_or_default();
                (kind == "bind").then(|| map.get("source").and_then(scalar)).flatten()
            }
            other => scalar(other).and_then(|text| {
                let text = interpolate(&text, vars);
                let source = text.split(':').next().unwrap_or_default().to_owned();
                let is_path = source.starts_with('/') || source.starts_with('.') || source.starts_with('~');
                is_path.then_some(source)
            }),
        })
        .map(|s| interpolate(&s, vars))
        .collect()
}

// ---------------------------------------------------------------------------
// App metadata
// ---------------------------------------------------------------------------

/// Display metadata for an installed app, read from `x-feather` or a CasaOS
/// template's `x-casaos` block.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AppMeta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tagline: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Host port the web UI listens on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main_service: Option<String>,
    /// Catalog the app was installed from (`<source id>`), and its id there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
}

/// Text from a CasaOS localised field (`{ en_us: "…" }`) or a plain string.
pub fn localized(value: &Value) -> Option<String> {
    match value {
        Value::Mapping(map) => ["en_us", "en_US", "en", "en_gb"]
            .iter()
            .find_map(|key| map.get(*key).and_then(scalar))
            .or_else(|| map.values().find_map(scalar)),
        other => scalar(other),
    }
    .map(|s| s.trim().to_owned())
    .filter(|s| !s.is_empty())
}

pub fn app_meta(doc: &Value) -> AppMeta {
    if let Some(feather) = doc.get(FEATHER_KEY) {
        if let Ok(meta) = yaml_serde::from_value::<AppMeta>(feather.clone()) {
            return meta;
        }
    }
    let Some(casa) = doc.get(CASAOS_KEY) else {
        return AppMeta::default();
    };
    AppMeta {
        title: casa.get("title").and_then(localized),
        icon: casa.get("icon").and_then(scalar),
        tagline: casa.get("tagline").and_then(localized),
        category: casa.get("category").and_then(scalar),
        port: casa
            .get("port_map")
            .and_then(scalar)
            .and_then(|p| p.trim().parse().ok()),
        scheme: casa.get("scheme").and_then(scalar),
        path: casa.get("index").and_then(scalar),
        main_service: casa.get("main").and_then(scalar),
        source: None,
        app_id: None,
    }
}

pub fn set_feather_meta(doc: &mut Value, meta: &AppMeta) -> Result<(), String> {
    let value = yaml_serde::to_value(meta).map_err(|e| e.to_string())?;
    if let Some(map) = doc.as_mapping_mut() {
        map.insert(Value::String(FEATHER_KEY.into()), value);
    }
    Ok(())
}

/// Templates often hard-code `container_name`, which makes a second copy of the
/// app collide with the first. Name containers after the stack instead:
/// `<stack>` for single-service apps, `<stack>-<service>` otherwise.
pub fn scope_container_names(doc: &mut Value, stack: &str) {
    let Some(services) = doc.get_mut("services").and_then(Value::as_mapping_mut) else {
        return;
    };
    let single = services.len() == 1;
    for (name, service) in services.iter_mut() {
        let service_name = scalar(name).unwrap_or_default();
        if let Some(map) = service.as_mapping_mut() {
            if map.contains_key("container_name") {
                let scoped = if single { stack.to_owned() } else { format!("{stack}-{service_name}") };
                map.insert(Value::String("container_name".into()), Value::String(scoped));
            }
        }
    }
}

/// Runtipi templates attach every service to Runtipi's external
/// `tipi_main_network` and its Traefik proxy. Outside Runtipi that network does
/// not exist, so drop it and fall back to the project's default network.
pub fn strip_runtipi_network(doc: &mut Value) {
    const NETWORK: &str = "tipi_main_network";
    if let Some(services) = doc.get_mut("services").and_then(Value::as_mapping_mut) {
        for (_, service) in services.iter_mut() {
            let Some(map) = service.as_mapping_mut() else { continue };
            let mut remove = false;
            if let Some(networks) = map.get_mut("networks") {
                match networks {
                    Value::Sequence(seq) => {
                        seq.retain(|n| scalar(n).as_deref() != Some(NETWORK));
                        remove = seq.is_empty();
                    }
                    Value::Mapping(nets) => {
                        nets.remove(NETWORK);
                        remove = nets.is_empty();
                    }
                    _ => {}
                }
            }
            if remove {
                map.remove("networks");
            }
        }
    }
    if let Some(root) = doc.as_mapping_mut() {
        let mut empty = false;
        if let Some(Value::Mapping(nets)) = root.get_mut("networks") {
            nets.remove(NETWORK);
            empty = nets.is_empty();
        }
        if empty {
            root.remove("networks");
        }
    }
}

// ---------------------------------------------------------------------------
// App Permission Sheet, Resource Limits & Digest Pinning (M7)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PermissionItem {
    pub service: String,
    /// `"high"`, `"medium"`, or `"low"`
    pub risk: String,
    pub kind: String,
    pub label: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ServiceSecuritySummary {
    pub service: String,
    pub image: Option<String>,
    pub digest_pinned: bool,
    pub mem_limit: Option<String>,
    pub cpus: Option<String>,
    pub privileged: bool,
    pub host_network: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PermissionSheet {
    /// `"low"`, `"medium"`, or `"high"`
    pub risk_level: String,
    pub all_digests_pinned: bool,
    pub services: Vec<ServiceSecuritySummary>,
    pub permissions: Vec<PermissionItem>,
}

/// Derive a phone-style App Permission Sheet directly from a Compose file.
pub fn analyze_permissions(
    text: &str,
    vars: &HashMap<String, String>,
    data_roots: &[String],
) -> Result<PermissionSheet, String> {
    let doc = parse(text)?;
    let Some(svcs) = services(&doc) else {
        return Err("compose file has no `services`".into());
    };
    let mut permissions = Vec::new();
    let mut summaries = Vec::new();
    let mut high = false;
    let mut medium = false;

    for (k, val) in svcs {
        let sname = scalar(k).unwrap_or_default();
        let Some(map) = val.as_mapping() else { continue };

        let image = map.get("image").and_then(scalar).map(|img| interpolate(&img, vars));
        let digest_pinned = image
            .as_deref()
            .is_some_and(|i| i.contains("@sha256:") && i.split("@sha256:").nth(1).is_some_and(|h| h.len() == 64));

        let privileged = map.get("privileged").and_then(Value::as_bool) == Some(true);
        let host_network = map.get("network_mode").and_then(scalar).as_deref() == Some("host");
        let host_pid = map.get("pid").and_then(scalar).as_deref() == Some("host");
        let host_ipc = map.get("ipc").and_then(scalar).as_deref() == Some("host");

        let mem_limit = map
            .get("mem_limit")
            .and_then(scalar)
            .or_else(|| {
                map.get("deploy")
                    .and_then(|d| d.get("resources"))
                    .and_then(|r| r.get("limits"))
                    .and_then(|l| l.get("memory"))
                    .and_then(scalar)
            });
        let cpus = map
            .get("cpus")
            .and_then(scalar)
            .or_else(|| {
                map.get("deploy")
                    .and_then(|d| d.get("resources"))
                    .and_then(|r| r.get("limits"))
                    .and_then(|l| l.get("cpus"))
                    .and_then(scalar)
            });

        if privileged {
            high = true;
            permissions.push(PermissionItem {
                service: sname.clone(),
                risk: "high".into(),
                kind: "privileged".into(),
                label: "Full host privileges".into(),
                detail: "Container runs in privileged mode with unrestricted host kernel/device access.".into(),
            });
        }
        if host_network {
            medium = true;
            permissions.push(PermissionItem {
                service: sname.clone(),
                risk: "medium".into(),
                kind: "network".into(),
                label: "Host networking".into(),
                detail: "Shares the host network stack without container port isolation.".into(),
            });
        }
        if host_pid || host_ipc {
            high = true;
            permissions.push(PermissionItem {
                service: sname.clone(),
                risk: "high".into(),
                kind: "namespace".into(),
                label: "Host PID/IPC namespace".into(),
                detail: "Can inspect host processes or shared memory.".into(),
            });
        }
        if let Some(caps) = map.get("cap_add").and_then(Value::as_sequence) {
            let names: Vec<String> = caps.iter().filter_map(scalar).collect();
            if !names.is_empty() {
                let risky = names.iter().any(|c| matches!(c.as_str(), "SYS_ADMIN" | "NET_ADMIN" | "ALL"));
                if risky {
                    high = true;
                } else {
                    medium = true;
                }
                permissions.push(PermissionItem {
                    service: sname.clone(),
                    risk: if risky { "high" } else { "medium" }.into(),
                    kind: "capabilities".into(),
                    label: "Linux capabilities".into(),
                    detail: names.join(", "),
                });
            }
        }
        if let Some(devs) = map.get("devices").and_then(Value::as_sequence) {
            let list: Vec<String> = devs.iter().filter_map(scalar).collect();
            if !list.is_empty() {
                medium = true;
                permissions.push(PermissionItem {
                    service: sname.clone(),
                    risk: "medium".into(),
                    kind: "devices".into(),
                    label: "Hardware device passthrough".into(),
                    detail: list.join(", "),
                });
            }
        }
        for source in bind_sources(map, vars) {
            if source == "/var/run/docker.sock" || source == "/run/docker.sock" {
                high = true;
                permissions.push(PermissionItem {
                    service: sname.clone(),
                    risk: "high".into(),
                    kind: "docker_socket".into(),
                    label: "Docker socket control".into(),
                    detail: format!("Mounts `{source}` — effectively root access over all containers."),
                });
                continue;
            }
            let harmless = ["/etc/localtime", "/etc/timezone"].iter().any(|p| source.starts_with(p));
            let relative = source.starts_with("./") || source.starts_with("../") || source == ".";
            let in_data = data_roots
                .iter()
                .any(|root| source == *root || source.starts_with(&format!("{}/", root.trim_end_matches('/'))));
            if !(harmless || relative || in_data) {
                medium = true;
                permissions.push(PermissionItem {
                    service: sname.clone(),
                    risk: "medium".into(),
                    kind: "host_path".into(),
                    label: "Host folder outside /DATA".into(),
                    detail: source,
                });
            }
        }

        summaries.push(ServiceSecuritySummary {
            service: sname,
            image,
            digest_pinned,
            mem_limit,
            cpus,
            privileged,
            host_network,
        });
    }

    let all_digests_pinned = !summaries.is_empty() && summaries.iter().all(|s| s.digest_pinned);
    let risk_level = if high { "high" } else if medium { "medium" } else { "low" }.into();
    Ok(PermissionSheet {
        risk_level,
        all_digests_pinned,
        services: summaries,
        permissions,
    })
}

/// Update `mem_limit` and `cpus` on a service inside a Compose YAML document.
pub fn apply_resource_limits(
    text: &str,
    service_name: &str,
    mem_limit: Option<&str>,
    cpus: Option<f64>,
) -> Result<String, String> {
    let mut doc = parse(text)?;
    let svcs = doc
        .get_mut("services")
        .and_then(Value::as_mapping_mut)
        .ok_or_else(|| "compose file has no `services`".to_owned())?;
    let svc = svcs
        .get_mut(Value::String(service_name.to_owned()))
        .and_then(Value::as_mapping_mut)
        .ok_or_else(|| format!("service `{service_name}` not found"))?;

    if let Some(mem) = mem_limit {
        let trimmed = mem.trim();
        if trimmed.is_empty() {
            svc.remove(Value::String("mem_limit".into()));
        } else {
            let ok = trimmed.len() <= 16
                && trimmed
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, 'k' | 'K' | 'm' | 'M' | 'g' | 'G' | 'b' | 'B'));
            if !ok || !trimmed.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                return Err("memory limit must look like 512m or 2g".into());
            }
            svc.insert(Value::String("mem_limit".into()), Value::String(trimmed.to_owned()));
        }
    }
    if let Some(c) = cpus {
        if c <= 0.0 {
            svc.remove(Value::String("cpus".into()));
        } else if c > 256.0 || !c.is_finite() {
            return Err("CPU limit must be between 0.1 and 256".into());
        } else {
            svc.insert(Value::String("cpus".into()), Value::String(format!("{c:.2}")));
        }
    }
    to_yaml(&doc)
}

/// Pin service `image` references to `@sha256:<64-hex>` digests using `digests` (keyed by service name or image name).
pub fn pin_image_digests(text: &str, digests: &HashMap<String, String>) -> Result<(String, usize), String> {
    let mut doc = parse(text)?;
    let svcs = doc
        .get_mut("services")
        .and_then(Value::as_mapping_mut)
        .ok_or_else(|| "compose file has no `services`".to_owned())?;
    let mut updated = 0usize;

    for (k, val) in svcs.iter_mut() {
        let sname = scalar(k).unwrap_or_default();
        let Some(map) = val.as_mapping_mut() else { continue };
        let Some(img) = map.get("image").and_then(scalar) else { continue };
        let digest = digests.get(&sname).or_else(|| digests.get(&img));
        let Some(raw_digest) = digest else { continue };
        let hex_part = raw_digest.strip_prefix("sha256:").unwrap_or(raw_digest);
        if hex_part.len() != 64 || !hex_part.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("invalid sha256 digest for `{sname}`"));
        }
        let base_img = img.split('@').next().unwrap_or(&img);
        let pinned = format!("{base_img}@sha256:{}", hex_part.to_ascii_lowercase());
        if pinned != img {
            map.insert(Value::String("image".into()), Value::String(pinned));
            updated += 1;
        }
    }
    Ok((to_yaml(&doc)?, updated))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn interpolation() {
        let v = vars(&[("AppID", "jellyfin"), ("PORT", "8096"), ("EMPTY", "")]);
        assert_eq!(interpolate("/DATA/AppData/$AppID/config", &v), "/DATA/AppData/jellyfin/config");
        assert_eq!(interpolate("${PORT}:8096", &v), "8096:8096");
        assert_eq!(interpolate("${MISSING:-80}", &v), "80");
        assert_eq!(interpolate("${EMPTY:-x}", &v), "x");
        assert_eq!(interpolate("${EMPTY-x}", &v), "");
        assert_eq!(interpolate("${PORT:+on}", &v), "on");
        assert_eq!(interpolate("cost $$5", &v), "cost $5");
        assert_eq!(interpolate("${MISSING}", &v), "");
    }

    #[test]
    fn short_port_syntax() {
        assert_eq!(parse_short_port("80").unwrap(), vec![]);
        assert_eq!(parse_short_port("8080:80").unwrap(), vec![(8080, "tcp".into())]);
        assert_eq!(parse_short_port("127.0.0.1:53:53/udp").unwrap(), vec![(53, "udp".into())]);
        assert_eq!(parse_short_port("[::1]:9000:9000").unwrap(), vec![(9000, "tcp".into())]);
        assert_eq!(parse_short_port("7000-7001:7000-7001").unwrap().len(), 2);
        assert!(parse_short_port("abc:80").is_err());
    }

    const SAMPLE: &str = r#"
name: jellyfin
services:
  jellyfin:
    image: lscr.io/linuxserver/jellyfin:latest
    ports:
      - "8096:8096"
      - target: 7359
        published: "7359"
        protocol: udp
    volumes:
      - /DATA/AppData/$AppID/config:/config
      - /DATA/Media:/media
      - /srv/other:/other
      - cache:/cache
x-casaos:
  title:
    en_us: Jellyfin
  tagline:
    en_us: Stream your media
  category: Media
  icon: https://cdn.example/jellyfin.png
  port_map: "8096"
  scheme: http
  index: /
  main: jellyfin
volumes:
  cache: {}
"#;

    fn ctx<'a>(v: &'a HashMap<String, String>, roots: &'a [String]) -> ValidationContext<'a> {
        ValidationContext { reserved_ports: &[8080, 8443], data_roots: roots, vars: v }
    }

    #[test]
    fn validates_and_warns() {
        let v = vars(&[("AppID", "jellyfin")]);
        let roots = vec!["/DATA".to_string()];
        let report = validate(SAMPLE, &ctx(&v, &roots));
        assert!(report.valid, "{:?}", report.errors);
        assert_eq!(report.services, vec!["jellyfin"]);
        assert_eq!(report.warnings.len(), 1);
        assert!(report.warnings[0].contains("/srv/other"));
    }

    #[test]
    fn rejects_reserved_and_duplicate_ports() {
        let v = HashMap::new();
        let roots = vec!["/DATA".to_string()];
        let text = "services:\n  a:\n    image: x\n    ports: ['8080:80']\n  b:\n    image: y\n    ports: ['9000:1', '9000:2']\n  c:\n    ports: ['1:1']\n";
        let report = validate(text, &ctx(&v, &roots));
        assert!(!report.valid);
        assert!(report.errors.iter().any(|e| e.contains("8080")));
        assert!(report.errors.iter().any(|e| e.contains("9000/tcp")));
        assert!(report.errors.iter().any(|e| e.contains("`c` needs an `image`")));
        assert!(!validate("services: {}", &ctx(&v, &roots)).valid);
        assert!(!validate("- just a list", &ctx(&v, &roots)).valid);
    }

    #[test]
    fn host_ports_from_both_syntaxes() {
        let doc = parse(SAMPLE).unwrap();
        let ports = host_ports(&doc, &HashMap::new()).unwrap();
        let list: Vec<_> = ports.iter().map(|p| (p.port, p.protocol.as_str())).collect();
        assert_eq!(list, vec![(8096, "tcp"), (7359, "udp")]);
    }

    #[test]
    fn casaos_meta_and_feather_override() {
        let mut doc = parse(SAMPLE).unwrap();
        let meta = app_meta(&doc);
        assert_eq!(meta.title.as_deref(), Some("Jellyfin"));
        assert_eq!(meta.port, Some(8096));
        assert_eq!(meta.category.as_deref(), Some("Media"));
        let custom = AppMeta { title: Some("Movies".into()), port: Some(9000), ..Default::default() };
        set_feather_meta(&mut doc, &custom).unwrap();
        let reparsed = parse(&to_yaml(&doc).unwrap()).unwrap();
        assert_eq!(app_meta(&reparsed), custom);
    }

    #[test]
    fn container_names_follow_the_stack() {
        let mut one = parse("services:\n  app:\n    image: x\n    container_name: jellyfin\n").unwrap();
        scope_container_names(&mut one, "movies");
        assert_eq!(one["services"]["app"]["container_name"].as_str(), Some("movies"));
        let mut two = parse("services:\n  app:\n    image: x\n    container_name: a\n  db:\n    image: y\n").unwrap();
        scope_container_names(&mut two, "wiki");
        assert_eq!(two["services"]["app"]["container_name"].as_str(), Some("wiki-app"));
        assert!(two["services"]["db"].get("container_name").is_none());
    }

    #[test]
    fn runtipi_network_is_removed() {
        let text = "services:\n  app:\n    image: x\n    networks:\n      - tipi_main_network\n  db:\n    image: y\n    networks: [tipi_main_network, internal]\nnetworks:\n  tipi_main_network:\n    external: true\n  internal: {}\n";
        let mut doc = parse(text).unwrap();
        strip_runtipi_network(&mut doc);
        assert!(doc["services"]["app"].get("networks").is_none());
        assert_eq!(doc["services"]["db"]["networks"].as_sequence().unwrap().len(), 1);
        assert!(doc["networks"].get("tipi_main_network").is_none());
        assert!(doc["networks"].get("internal").is_some());
    }

    #[test]
    fn permission_sheet_limits_and_digest_pinning() {
        let yaml = "\
services:
  web:
    image: nginx:1.27
    privileged: true
    network_mode: host
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock
      - /DATA/AppData/web:/data
";
        let roots = vec!["/DATA".to_string()];
        let sheet = analyze_permissions(yaml, &HashMap::new(), &roots).unwrap();
        assert_eq!(sheet.risk_level, "high");
        assert!(!sheet.all_digests_pinned);
        assert!(sheet.permissions.iter().any(|p| p.kind == "privileged"));
        assert!(sheet.permissions.iter().any(|p| p.kind == "docker_socket"));
        assert!(sheet.permissions.iter().any(|p| p.kind == "network"));

        let limited = apply_resource_limits(yaml, "web", Some("1g"), Some(1.5)).unwrap();
        let sheet2 = analyze_permissions(&limited, &HashMap::new(), &roots).unwrap();
        assert_eq!(sheet2.services[0].mem_limit.as_deref(), Some("1g"));
        assert_eq!(sheet2.services[0].cpus.as_deref(), Some("1.50"));

        let mut digests = HashMap::new();
        digests.insert("web".into(), "sha256:".to_owned() + &"a".repeat(64));
        let (pinned_yaml, count) = pin_image_digests(&limited, &digests).unwrap();
        assert_eq!(count, 1);
        let sheet3 = analyze_permissions(&pinned_yaml, &HashMap::new(), &roots).unwrap();
        assert!(sheet3.all_digests_pinned);
    }
}
