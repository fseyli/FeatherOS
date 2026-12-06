//! Migration Center — read-only scanner for CasaOS, ZimaOS, Umbrel, TrueNAS
//! SCALE, Portainer, Dockge, plain Docker Compose and Feather export bundles.
//!
//! Scans an existing server directory or mounted disk read-only and produces a
//! full compatibility report before anything is copied or imported.

use std::{fs, path::Path};

use serde::{Deserialize, Serialize};

use crate::CoreError;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationAppItem {
    pub name: String,
    pub compose_path: String,
    pub compose_yaml: String,
    /// `"compatible"`, `"partial"`, or `"manual"`
    pub compatibility: String,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationPlan {
    pub platform: String,
    pub source_root: String,
    pub dry_run: bool,
    pub apps: Vec<MigrationAppItem>,
    pub data_dirs: Vec<String>,
    pub ready_count: usize,
    pub manual_count: usize,
    pub warnings: Vec<String>,
    /// Samba shares found in the bundle's smb.conf (name, folder, read-only).
    #[serde(default)]
    pub shares: Vec<(String, String, bool)>,
}

/// Shares from an smb.conf: every section with a `path`, except the built-ins.
pub fn parse_smb_shares(text: &str) -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    let mut cur: Option<(String, Option<String>, bool)> = None;
    let flush = |c: Option<(String, Option<String>, bool)>, out: &mut Vec<(String, String, bool)>| {
        if let Some((name, Some(path), ro)) = c
            && !matches!(name.to_ascii_lowercase().as_str(), "global" | "homes" | "printers" | "print$")
        {
            out.push((name, path, ro));
        }
    };
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('#') || l.starts_with(';') || l.is_empty() {
            continue;
        }
        if l.starts_with('[') && l.ends_with(']') {
            flush(cur.take(), &mut out);
            cur = Some((l[1..l.len() - 1].trim().to_string(), None, false));
        } else if let (Some(c), Some((k, v))) = (cur.as_mut(), l.split_once('=')) {
            match k.trim().to_ascii_lowercase().as_str() {
                "path" => c.1 = Some(v.trim().to_string()),
                "read only" => c.2 = matches!(v.trim().to_ascii_lowercase().as_str(), "yes" | "true" | "1"),
                "writable" | "writeable" | "write ok" => c.2 = !matches!(v.trim().to_ascii_lowercase().as_str(), "yes" | "true" | "1"),
                _ => {}
            }
        }
    }
    flush(cur, &mut out);
    out
}

/// Read-only scan of a CasaOS / ZimaOS / Docker Compose directory tree.
/// Never modifies or copies any source files.
pub fn scan_migration_source(root: &Path, platform: &str) -> Result<MigrationPlan, CoreError> {
    if !matches!(platform, "casaos" | "zimaos" | "compose" | "umbrel" | "truenas" | "portainer" | "dockge" | "bundle" | "auto") {
        return Err(CoreError::bad("platform must be casaos, zimaos, umbrel, truenas, portainer, dockge, compose, bundle or auto"));
    }
    if !root.exists() || !root.is_dir() {
        return Err(CoreError::bad(format!("source directory `{}` does not exist", root.display())));
    }

    let mut apps = Vec::new();
    let mut data_dirs = Vec::new();
    let mut warnings = Vec::new();

    // Common CasaOS/ZimaOS layouts: `<root>/AppData/<app>` and `<root>/var/lib/casaos/apps/<app>/docker-compose.yml`
    // or `<root>/<app>/docker-compose.yml`.
    let candidate_roots = [
        root.to_path_buf(),
        root.join("AppData"),
        root.join("DATA").join("AppData"),
        root.join("var").join("lib").join("casaos").join("apps"),
        // Feather export bundle (feather-export.sh): compose/<project>/
        root.join("compose"),
        // Umbrel: ~/umbrel/app-data/<app>/docker-compose.yml
        root.join("app-data"),
        root.join("umbrel").join("app-data"),
        root.join("home").join("umbrel").join("umbrel").join("app-data"),
        // Portainer stacks: /data/compose/<id>/docker-compose.yml
        root.join("data").join("compose"),
        // Dockge: /opt/stacks/<name>/compose.yaml
        root.join("opt").join("stacks"),
        root.join("stacks"),
    ];

    let mut seen_names = std::collections::HashSet::new();
    for base in candidate_roots {
        let Ok(entries) = fs::read_dir(&base) else { continue };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with('.') {
                continue;
            }
            let compose_file = ["docker-compose.yml", "docker-compose.yaml", "compose.yml", "compose.yaml"]
                .iter()
                .map(|f| dir.join(f))
                .find(|p| p.is_file());

            if let Some(cf) = compose_file {
                if !seen_names.insert(name.clone()) {
                    continue;
                }
                match fs::read_to_string(&cf) {
                    Ok(yaml) => {
                        let mut notes = Vec::new();
                        let mut compatibility = "compatible".to_owned();
                        if yaml.contains("privileged: true") {
                            notes.push("Uses privileged mode — review in Feather App Permission Sheet".into());
                            compatibility = "partial".into();
                        }
                        if yaml.contains(":80:") || yaml.contains("\"80:") || yaml.contains(":443:") {
                            notes.push("Publishes port 80/443 — compatible because Feather keeps 80/443 free".into());
                        }
                        if yaml.contains("8080:") || yaml.contains("8443:") {
                            notes.push("Conflicts with Feather management port 8080/8443 — remap port before starting".into());
                            compatibility = "manual".into();
                        }
                        if yaml.contains("x-casaos") {
                            notes.push("CasaOS/ZimaOS x-casaos metadata detected and natively supported by Feather".into());
                        }
                        apps.push(MigrationAppItem {
                            name,
                            compose_path: cf.to_string_lossy().into_owned(),
                            compose_yaml: yaml,
                            compatibility,
                            notes,
                        });
                    }
                    Err(e) => warnings.push(format!("Could not read {}: {e}", cf.display())),
                }
            } else if base.file_name().and_then(|n| n.to_str()) == Some("AppData") {
                data_dirs.push(dir.to_string_lossy().into_owned());
            }
        }
    }

    // TrueNAS SCALE (24.10+): .ix-apps/app_configs/<app>/versions/<v>/templates/rendered/docker-compose.yaml
    for ix in [root.join("mnt").join(".ix-apps").join("app_configs"), root.join(".ix-apps").join("app_configs"), root.join("app_configs")] {
        let Ok(entries) = fs::read_dir(&ix) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let Ok(versions) = fs::read_dir(entry.path().join("versions")) else { continue };
            let mut vs: Vec<_> = versions.flatten().map(|v| v.path()).collect();
            vs.sort();
            let Some(latest) = vs.last() else { continue };
            let cf = latest.join("templates").join("rendered").join("docker-compose.yaml");
            if let Ok(yaml) = fs::read_to_string(&cf)
                && seen_names.insert(name.clone())
            {
                let (compatibility, notes) = assess(&yaml);
                let mut notes = notes;
                notes.push("TrueNAS app: its ix-volumes paths are kept; copy them to /DATA/AppData and adjust if the pool isn't mounted".into());
                apps.push(MigrationAppItem { name, compose_path: cf.to_string_lossy().into_owned(), compose_yaml: yaml, compatibility, notes });
            }
        }
    }

    // Containers started without Compose (Unraid, Synology, `docker run`): the
    // export bundle keeps their `docker inspect`; turn each into a compose file.
    for dir in [root.join("standalone"), root.join("inspect").join("standalone")] {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(text) = fs::read_to_string(&p) else { continue };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
                warnings.push(format!("{} isn't valid docker inspect output", p.display()));
                continue;
            };
            let inspect = if v.is_array() { v[0].clone() } else { v };
            let name = inspect["Name"].as_str().unwrap_or("app").trim_start_matches('/').to_ascii_lowercase();
            if !seen_names.insert(name.clone()) {
                continue;
            }
            let yaml = compose_from_inspect(&inspect);
            let (compatibility, mut notes) = assess(&yaml);
            notes.push("Made from a container that wasn't started with Compose; check it before starting".into());
            apps.push(MigrationAppItem { name, compose_path: p.to_string_lossy().into_owned(), compose_yaml: yaml, compatibility, notes });
        }
    }

    apps.sort_by(|a, b| a.name.cmp(&b.name));
    let ready_count = apps.iter().filter(|a| a.compatibility != "manual").count();
    let manual_count = apps.iter().filter(|a| a.compatibility == "manual").count();

    if apps.is_empty() {
        warnings.push("No docker-compose.yml files found under this path. Check that you selected the AppData or CasaOS apps directory.".into());
    }

    let shares = [root.join("shares").join("smb.conf"), root.join("etc").join("samba").join("smb.conf")]
        .iter()
        .find_map(|p| fs::read_to_string(p).ok())
        .map(|t| parse_smb_shares(&t))
        .unwrap_or_default();

    Ok(MigrationPlan {
        shares,
        platform: platform.to_owned(),
        source_root: root.to_string_lossy().into_owned(),
        dry_run: true,
        apps,
        data_dirs,
        ready_count,
        manual_count,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_casaos_tree_dry_run_and_flags_port_conflicts() {
        let root = std::env::temp_dir().join(format!("feather-mig-test-{}", std::process::id()));
        let app1 = root.join("AppData").join("jellyfin");
        let app2 = root.join("AppData").join("conflictapp");
        fs::create_dir_all(&app1).unwrap();
        fs::create_dir_all(&app2).unwrap();
        fs::write(
            app1.join("docker-compose.yml"),
            "services:\n  jellyfin:\n    image: jellyfin/jellyfin:latest\n    ports: ['8096:8096']\nx-casaos:\n  main: jellyfin\n",
        )
        .unwrap();
        fs::write(
            app2.join("docker-compose.yml"),
            "services:\n  web:\n    image: nginx:alpine\n    ports: ['8080:80']\n",
        )
        .unwrap();

        let plan = scan_migration_source(&root, "casaos").unwrap();
        let _ = fs::remove_dir_all(&root);

        assert!(plan.dry_run);
        assert_eq!(plan.apps.len(), 2);
        assert_eq!(plan.ready_count, 1);
        assert_eq!(plan.manual_count, 1);
        assert_eq!(plan.apps.iter().find(|a| a.name == "jellyfin").unwrap().compatibility, "compatible");
        assert_eq!(plan.apps.iter().find(|a| a.name == "conflictapp").unwrap().compatibility, "manual");
    }
}

/// Compatibility notes for one compose file.
fn assess(yaml: &str) -> (String, Vec<String>) {
    let mut notes = Vec::new();
    let mut compatibility = "compatible".to_owned();
    if yaml.contains("privileged: true") {
        notes.push("Uses privileged mode — review in Feather App Permission Sheet".into());
        compatibility = "partial".into();
    }
    if yaml.contains("8080:") || yaml.contains("8443:") {
        notes.push("Conflicts with Feather management port 8080/8443 — remap port before starting".into());
        compatibility = "manual".into();
    }
    (compatibility, notes)
}

fn yaml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A docker-compose.yml for one container, from its `docker inspect` output:
/// image, restart policy, ports, volumes and binds, devices, environment,
/// network mode, capabilities, labels-free. Deterministic and readable.
pub fn compose_from_inspect(i: &serde_json::Value) -> String {
    let name = i["Name"].as_str().unwrap_or("app").trim_start_matches('/');
    let cfg = &i["Config"];
    let host = &i["HostConfig"];
    let mut out = format!("services:\n  {name}:\n    image: {}\n    container_name: {name}\n", yaml_str(cfg["Image"].as_str().unwrap_or("")));
    let restart = host["RestartPolicy"]["Name"].as_str().unwrap_or("");
    out.push_str(&format!("    restart: {}\n", if restart.is_empty() || restart == "no" { "unless-stopped" } else { restart }));
    let net = host["NetworkMode"].as_str().unwrap_or("");
    if net == "host" {
        out.push_str("    network_mode: host\n");
    }
    if host["Privileged"].as_bool() == Some(true) {
        out.push_str("    privileged: true\n");
    }
    // Ports (skip duplicates from IPv4/IPv6 bindings).
    if net != "host"
        && let Some(ports) = host["PortBindings"].as_object()
    {
        let mut list = std::collections::BTreeSet::new();
        for (container, binds) in ports {
            for b in binds.as_array().cloned().unwrap_or_default() {
                let hp = b["HostPort"].as_str().unwrap_or("");
                if hp.is_empty() {
                    continue;
                }
                let (cport, proto) = container.split_once('/').unwrap_or((container.as_str(), "tcp"));
                list.insert(if proto == "tcp" { format!("{hp}:{cport}") } else { format!("{hp}:{cport}/{proto}") });
            }
        }
        if !list.is_empty() {
            out.push_str("    ports:\n");
            for p in list {
                out.push_str(&format!("      - {}\n", yaml_str(&p)));
            }
        }
    }
    // Binds and named volumes.
    let mut named = Vec::new();
    if let Some(mounts) = i["Mounts"].as_array().filter(|m| !m.is_empty()) {
        out.push_str("    volumes:\n");
        for m in mounts {
            let dst = m["Destination"].as_str().unwrap_or("");
            let ro = if m["RW"].as_bool() == Some(false) { ":ro" } else { "" };
            match m["Type"].as_str() {
                Some("volume") => {
                    let v = m["Name"].as_str().unwrap_or("");
                    named.push(v.to_string());
                    out.push_str(&format!("      - {}\n", yaml_str(&format!("{v}:{dst}{ro}"))));
                }
                _ => out.push_str(&format!("      - {}\n", yaml_str(&format!("{}:{dst}{ro}", m["Source"].as_str().unwrap_or(""))))),
            }
        }
    }
    if let Some(devs) = host["Devices"].as_array().filter(|d| !d.is_empty()) {
        out.push_str("    devices:\n");
        for d in devs {
            out.push_str(&format!("      - {}\n", yaml_str(&format!("{}:{}", d["PathOnHost"].as_str().unwrap_or(""), d["PathInContainer"].as_str().unwrap_or("")))));
        }
    }
    if let Some(caps) = host["CapAdd"].as_array().filter(|c| !c.is_empty()) {
        out.push_str("    cap_add:\n");
        for c in caps {
            out.push_str(&format!("      - {}\n", c.as_str().unwrap_or("")));
        }
    }
    if let Some(env) = cfg["Env"].as_array().filter(|e| !e.is_empty()) {
        out.push_str("    environment:\n");
        for e in env {
            out.push_str(&format!("      - {}\n", yaml_str(e.as_str().unwrap_or(""))));
        }
    }
    if !named.is_empty() {
        out.push_str("volumes:\n");
        for v in named {
            out.push_str(&format!("  {}:\n    external: true\n", yaml_str(&v)));
        }
    }
    out
}

#[cfg(test)]
mod inspect_tests {
    use super::compose_from_inspect;

    #[test]
    fn converts_a_docker_run_container() {
        let i: serde_json::Value = serde_json::from_str(r#"{
            "Name": "/jellyfin",
            "Config": { "Image": "jellyfin/jellyfin:10.10", "Env": ["TZ=Europe/Paris"] },
            "HostConfig": {
                "RestartPolicy": { "Name": "always" }, "NetworkMode": "bridge",
                "PortBindings": { "8096/tcp": [{ "HostPort": "8096" }, { "HostIp": "::", "HostPort": "8096" }], "1900/udp": [{ "HostPort": "1900" }] },
                "Devices": [{ "PathOnHost": "/dev/dri", "PathInContainer": "/dev/dri" }]
            },
            "Mounts": [
                { "Type": "bind", "Source": "/DATA/Media", "Destination": "/media", "RW": false },
                { "Type": "volume", "Name": "jf-config", "Destination": "/config", "RW": true }
            ]
        }"#).unwrap();
        let y = compose_from_inspect(&i);
        assert!(y.contains("image: \"jellyfin/jellyfin:10.10\""));
        assert!(y.contains("restart: always"));
        assert!(y.contains("- \"8096:8096\""));
        assert_eq!(y.matches("8096:8096").count(), 1);
        assert!(y.contains("- \"1900:1900/udp\""));
        assert!(y.contains("- \"/DATA/Media:/media:ro\""));
        assert!(y.contains("- \"jf-config:/config\""));
        assert!(y.contains("- \"/dev/dri:/dev/dri\""));
        assert!(y.contains("- \"TZ=Europe/Paris\""));
        assert!(y.contains("external: true"));
    }
}

#[cfg(test)]
mod smb_tests {
    #[test]
    fn parses_shares() {
        let t = "[global]
 workgroup = WORKGROUP
[Media]
 path = /DATA/Media
 read only = yes
[homes]
 path = /home
[Photos]
 path=/mnt/user/Photos
 writable = yes
";
        let s = super::parse_smb_shares(t);
        assert_eq!(s, vec![("Media".into(), "/DATA/Media".into(), true), ("Photos".into(), "/mnt/user/Photos".into(), false)]);
    }
}
