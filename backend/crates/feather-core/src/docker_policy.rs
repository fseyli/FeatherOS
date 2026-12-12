//! Cross-platform policy engine for `feather-agent`'s Docker socket proxy.
//!
//! Lives in `feather-core` so every endpoint and container-create safety rule
//! is unit-tested on both Windows and Linux builds.

use serde_json::Value;

/// Validate an HTTP request line forwarded to `/var/run/docker.sock`.
pub fn allow_docker_request(method: &str, raw_path: &str) -> Result<(), &'static str> {
    let path = raw_path.split('?').next().unwrap_or(raw_path);
    // Strip optional Docker API version prefix, e.g. `/v1.47/containers/json` -> `/containers/json`.
    let norm = if let Some(rest) = path.strip_prefix("/v") {
        if let Some(slash) = rest.find('/') {
            &rest[slash..]
        } else {
            path
        }
    } else {
        path
    };

    // Explicitly deny cluster/plugin/secret takeover endpoints.
    for blocked in [
        "/swarm",
        "/nodes",
        "/services",
        "/tasks",
        "/secrets",
        "/configs",
        "/plugins",
        "/session",
        "/grpc",
    ] {
        if norm == blocked || norm.starts_with(&format!("{blocked}/")) {
            return Err("endpoint blocked by Feather Docker proxy policy");
        }
    }

    let allowed = match (method, norm) {
        ("GET", p) if p.starts_with("/distribution/") && p.ends_with("/json") => true,
        ("HEAD","/_ping") => true,
        ("GET", "/_ping" | "/version" | "/info" | "/events" | "/system/df") => true,
        ("GET" | "POST" | "DELETE", p)
            if p.starts_with("/containers")
                || p.starts_with("/images")
                || p.starts_with("/volumes")
                || p.starts_with("/networks")
                || p.starts_with("/exec") =>
        {
            true
        }
        _ => false,
    };

    if allowed {
        Ok(())
    } else {
        Err("method or path not permitted by Feather Docker proxy policy")
    }
}

/// Inspect a `POST .../containers/create` JSON body to block dangerous host root mounts (`/` or `/etc/shadow`).
pub fn inspect_container_create_body(body: &[u8]) -> Result<(), &'static str> {
    let Ok(val) = serde_json::from_slice::<Value>(body) else {
        return Ok(());
    };
    let Some(host_cfg) = val.get("HostConfig") else {
        return Ok(());
    };
    if let Some(binds) = host_cfg.get("Binds").and_then(Value::as_array) {
        for b in binds.iter().filter_map(Value::as_str) {
            let src = b.split(':').next().unwrap_or("").trim();
            if is_forbidden_host_bind(src) {
                return Err("bind-mounting the host root or system credential files is blocked by Feather Docker proxy policy");
            }
        }
    }
    if let Some(mounts) = host_cfg.get("Mounts").and_then(Value::as_array) {
        for m in mounts {
            if m.get("Type").and_then(Value::as_str) == Some("bind")
                && let Some(src) = m.get("Source").and_then(Value::as_str)
                && is_forbidden_host_bind(src.trim())
            {
                return Err("bind-mounting the host root or system credential files is blocked by Feather Docker proxy policy");
            }
        }
    }
    Ok(())
}

fn is_forbidden_host_bind(src: &str) -> bool {
    matches!(
        src,
        "/" | "/etc" | "/etc/shadow" | "/etc/passwd" | "/boot" | "/root" | "/var/lib/featheros" | "/var/lib/feather-agent"
    ) || src.starts_with("/var/lib/feather-agent/")
        || src.starts_with("/var/lib/featheros/jwt")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_standard_container_ops_and_blocks_swarm_plugins() {
        assert!(allow_docker_request("GET", "/v1.47/containers/json?all=1").is_ok());
        assert!(allow_docker_request("POST", "/v1.47/containers/abc/restart").is_ok());
        assert!(allow_docker_request("GET", "/_ping").is_ok());
        assert!(allow_docker_request("POST", "/v1.47/images/create?fromImage=nginx").is_ok());

        assert!(allow_docker_request("POST", "/v1.47/swarm/init").is_err());
        assert!(allow_docker_request("POST", "/plugins/pull").is_err());
        assert!(allow_docker_request("GET", "/v1.47/secrets").is_err());
        assert!(allow_docker_request("PUT", "/containers/abc/archive").is_err());
    }

    #[test]
    fn blocks_host_root_and_agent_state_bind_mounts() {
        let safe = br#"{"Image":"nginx","HostConfig":{"Binds":["/DATA/AppData/web:/data"]}}"#;
        assert!(inspect_container_create_body(safe).is_ok());

        let evil_root = br#"{"Image":"alpine","HostConfig":{"Binds":["/:/host"]}}"#;
        assert!(inspect_container_create_body(evil_root).is_err());

        let evil_agent = br#"{"Image":"alpine","HostConfig":{"Mounts":[{"Type":"bind","Source":"/var/lib/feather-agent/backup-keys","Target":"/keys"}]}}"#;
        assert!(inspect_container_create_body(evil_agent).is_err());
    }
}
