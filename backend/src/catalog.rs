//! App Store catalog ingestion.
//!
//! Two open template formats are understood:
//!
//! * **CasaOS / ZimaOS** — `Apps/<App>/docker-compose.yml` with an `x-casaos`
//!   block (title, tagline, category, icon, `port_map`, …).
//! * **Runtipi** — `apps/<id>/config.json` + `apps/<id>/docker-compose.yml`,
//!   with optional `metadata/description.md` and `metadata/logo.jpg`.
//!
//! Catalogs are downloaded as zip archives (e.g. a GitHub branch archive) or
//! read from a local directory.

use std::{
    fs::File,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::compose;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FormField {
    pub label: String,
    pub env: String,
    /// text, password, email, number, url, fqdn, ip, boolean or random.
    pub kind: String,
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CatalogApp {
    pub app_id: String,
    pub format: &'static str,
    pub title: String,
    pub tagline: String,
    pub description: String,
    pub category: String,
    pub icon: Option<String>,
    /// Icon inside the extracted catalog, relative to its root.
    pub icon_file: Option<String>,
    pub author: Option<String>,
    pub version: Option<String>,
    pub port: Option<u16>,
    pub scheme: Option<String>,
    pub path: Option<String>,
    pub architectures: Vec<String>,
    pub form_fields: Vec<FormField>,
    pub compose: String,
    /// Screenshot image URLs (CasaOS `screenshot_link`).
    pub screenshots: Vec<String>,
}

#[derive(Debug, Default)]
pub struct ScanResult {
    pub apps: Vec<CatalogApp>,
    pub skipped: Vec<String>,
    pub format: Option<&'static str>,
}

const MAX_DEPTH: usize = 4;

/// Find every app in an extracted catalog.
pub fn scan(root: &Path) -> ScanResult {
    let mut result = ScanResult::default();
    let mut found_casaos = false;
    let mut found_runtipi = false;
    let mut stack = vec![(root.to_path_buf(), 0usize)];

    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut subdirs: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
            .map(|e| e.path())
            .collect();
        subdirs.sort();

        let name = dir.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if name == "apps" && dir != root {
            for app_dir in &subdirs {
                if app_dir.join("docker-compose.yml").is_file()
                    && compose_has_casaos(&app_dir.join("docker-compose.yml"))
                {
                    found_casaos = true;
                    match parse_casaos(app_dir) {
                        Ok(app) => result.apps.push(app),
                        Err(err) => result.skipped.push(format!("{}: {err}", app_dir.display())),
                    }
                } else if app_dir.join("config.json").is_file() {
                    found_runtipi = true;
                    match parse_runtipi(root, app_dir) {
                        Ok(Some(app)) => result.apps.push(app),
                        Ok(None) => {}
                        Err(err) => result.skipped.push(format!("{}: {err}", app_dir.display())),
                    }
                }
            }
            continue;
        }
        if depth < MAX_DEPTH {
            stack.extend(subdirs.into_iter().map(|d| (d, depth + 1)));
        }
    }

    result.format = match (found_casaos, found_runtipi) {
        (true, true) => Some("mixed"),
        (true, false) => Some("casaos"),
        (false, true) => Some("runtipi"),
        (false, false) => None,
    };
    // Ids must be unique within a catalog; keep the first occurrence.
    let mut seen = std::collections::HashSet::new();
    result.apps.retain(|a| seen.insert(a.app_id.clone()));
    result.apps.sort_by_key(|a| a.title.to_lowercase());
    result
}

fn compose_has_casaos(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .map(|t| t.contains("x-casaos"))
        .unwrap_or(false)
}

/// Lowercase, `[a-z0-9_-]`, usable as a compose project name.
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if matches!(c, '-' | '_' | ' ' | '.') && !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_owned();
    out.chars().take(63).collect()
}

fn read_limited(path: &Path, limit: u64) -> Result<String, String> {
    let mut text = String::new();
    File::open(path)
        .map_err(|e| e.to_string())?
        .take(limit)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    Ok(text)
}

fn parse_casaos(dir: &Path) -> Result<CatalogApp, String> {
    let text = read_limited(&dir.join("docker-compose.yml"), 256 * 1024)?;
    let doc = compose::parse(&text)?;
    let casa = doc.get("x-casaos").ok_or("no x-casaos block")?;
    let folder = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let meta = compose::app_meta(&doc);
    let text_of = |key: &str| casa.get(key).and_then(compose::localized);

    let app_id = slug(&folder);
    if app_id.is_empty() {
        return Err("app folder name is empty".into());
    }
    Ok(CatalogApp {
        title: meta.title.clone().unwrap_or_else(|| folder.clone()),
        tagline: meta.tagline.clone().unwrap_or_default(),
        description: text_of("description").unwrap_or_default(),
        category: meta.category.clone().unwrap_or_else(|| "Other".into()),
        icon: meta.icon.clone(),
        icon_file: None,
        author: text_of("developer").or_else(|| text_of("author")),
        version: None,
        port: meta.port,
        scheme: meta.scheme.clone(),
        path: meta.path.clone(),
        architectures: casa
            .get("architectures")
            .and_then(|a| a.as_sequence())
            .map(|seq| seq.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
            .unwrap_or_default(),
        form_fields: Vec::new(),
        screenshots: casa
            .get("screenshot_link")
            .and_then(|a| a.as_sequence())
            .map(|seq| {
                seq.iter()
                    .filter_map(|v| v.as_str().map(str::trim))
                    .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
                    .take(12)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        compose: text,
        format: "casaos",
        app_id,
    })
}

fn json_str(value: &Json, key: &str) -> Option<String> {
    value.get(key).and_then(Json::as_str).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

fn title_case(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// `Ok(None)` for apps the catalog marks as unavailable or deprecated.
fn parse_runtipi(root: &Path, dir: &Path) -> Result<Option<CatalogApp>, String> {
    let config: Json = serde_json::from_str(&read_limited(&dir.join("config.json"), 128 * 1024)?)
        .map_err(|e| format!("invalid config.json: {e}"))?;
    if config.get("available").and_then(Json::as_bool) == Some(false)
        || config.get("deprecated").and_then(Json::as_bool) == Some(true)
    {
        return Ok(None);
    }
    let compose_path = dir.join("docker-compose.yml");
    if !compose_path.is_file() {
        return Err("only the dynamic docker-compose.json is provided, which is not supported".into());
    }
    let compose_text = read_limited(&compose_path, 256 * 1024)?;
    compose::parse(&compose_text)?;

    let folder = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let app_id = slug(&json_str(&config, "id").unwrap_or(folder));
    let description = std::fs::read_to_string(dir.join("metadata/description.md"))
        .ok()
        .map(|d| d.trim().to_owned())
        .filter(|d| !d.is_empty())
        .or_else(|| json_str(&config, "description"))
        .unwrap_or_default();
    let icon_file = ["metadata/logo.jpg", "metadata/logo.png", "metadata/logo.svg"]
        .iter()
        .map(|p| dir.join(p))
        .find(|p| p.is_file())
        .and_then(|p| p.strip_prefix(root).ok().map(|r| r.to_string_lossy().replace('\\', "/")));

    let form_fields = config
        .get("form_fields")
        .and_then(Json::as_array)
        .map(|fields| {
            fields
                .iter()
                .filter_map(|f| {
                    let env = json_str(f, "env_variable")?;
                    Some(FormField {
                        label: json_str(f, "label").unwrap_or_else(|| env.clone()),
                        kind: json_str(f, "type").unwrap_or_else(|| "text".into()),
                        required: f.get("required").and_then(Json::as_bool).unwrap_or(false),
                        default: f.get("default").and_then(|d| match d {
                            Json::String(s) => Some(s.clone()),
                            Json::Number(n) => Some(n.to_string()),
                            Json::Bool(b) => Some(b.to_string()),
                            _ => None,
                        }),
                        hint: json_str(f, "hint"),
                        min: f.get("min").and_then(Json::as_u64).map(|n| n as u32),
                        max: f.get("max").and_then(Json::as_u64).map(|n| n as u32),
                        env,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    Ok(Some(CatalogApp {
        title: json_str(&config, "name").unwrap_or_else(|| app_id.clone()),
        tagline: json_str(&config, "short_desc").unwrap_or_default(),
        description,
        category: config
            .get("categories")
            .and_then(Json::as_array)
            .and_then(|c| c.first())
            .and_then(Json::as_str)
            .map(title_case)
            .unwrap_or_else(|| "Other".into()),
        icon: None,
        icon_file,
        author: json_str(&config, "author"),
        version: json_str(&config, "version"),
        port: config.get("port").and_then(Json::as_u64).and_then(|p| u16::try_from(p).ok()),
        scheme: Some(if config.get("https").and_then(Json::as_bool) == Some(true) { "https" } else { "http" }.into()),
        path: json_str(&config, "url_suffix"),
        architectures: config
            .get("supported_architectures")
            .and_then(Json::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
            .unwrap_or_default(),
        form_fields,
        screenshots: Vec::new(),
        compose: compose_text,
        format: "runtipi",
        app_id,
    }))
}

// ---------------------------------------------------------------------------
// Zip extraction
// ---------------------------------------------------------------------------

/// File types needed from a catalog; everything else in the archive is skipped.
const WANTED_EXTENSIONS: [&str; 9] = ["yml", "yaml", "json", "md", "png", "jpg", "jpeg", "svg", "webp"];
const MAX_ENTRY_BYTES: u64 = 8 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 512 * 1024 * 1024;

/// Extract a catalog archive into `dest`, refusing path traversal, links and
/// oversized content.
pub fn extract_zip(archive: &Path, dest: &Path) -> Result<usize, String> {
    let file = File::open(archive).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("not a valid zip archive: {e}"))?;
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;

    let mut total = 0u64;
    let mut written = 0usize;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|e| e.to_string())?;
        if entry.is_dir() || entry.is_symlink() {
            continue;
        }
        let Some(relative) = entry.enclosed_name() else { continue };
        if relative.components().any(|c| !matches!(c, Component::Normal(_))) {
            continue;
        }
        let wanted = relative
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| WANTED_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()));
        if !wanted || entry.size() > MAX_ENTRY_BYTES {
            continue;
        }
        total += entry.size();
        if total > MAX_TOTAL_BYTES {
            return Err("the catalog archive is too large".into());
        }
        feather_core::durable::reserve(dest,entry.size()).map_err(|e|e.to_string())?;
        let target = dest.join(&relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out = File::create(&target).map_err(|e| e.to_string())?;
        let mut limited = (&mut entry).take(MAX_ENTRY_BYTES);
        std::io::copy(&mut limited, &mut out).map_err(|e| e.to_string())?;
        out.flush().map_err(|e| e.to_string())?;
        written += 1;
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("feather-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Home Assistant"), "home-assistant");
        assert_eq!(slug("  Jellyfin!! "), "jellyfin");
        assert_eq!(slug("AdGuard.Home"), "adguard-home");
    }

    #[test]
    fn scans_both_formats() {
        let root = tempdir("scan");
        let casa = root.join("CasaOS-AppStore-main/Apps/Jellyfin");
        std::fs::create_dir_all(&casa).unwrap();
        std::fs::write(
            casa.join("docker-compose.yml"),
            "name: jellyfin\nservices:\n  jellyfin:\n    image: jellyfin/jellyfin\n    ports: ['8096:8096']\nx-casaos:\n  title: {en_us: Jellyfin}\n  tagline: {en_us: Media server}\n  description: {en_us: Stream your library.}\n  category: Media\n  icon: https://x/icon.png\n  port_map: '8096'\n  developer: Jellyfin\n  architectures: [amd64, arm64]\n  screenshot_link: ['https://x/1.png', 'https://x/2.png', 'javascript:x']\n",
        )
        .unwrap();

        let tipi = root.join("runtipi-appstore-master/apps/adguard");
        std::fs::create_dir_all(tipi.join("metadata")).unwrap();
        std::fs::write(
            tipi.join("config.json"),
            r#"{"name":"AdGuard Home","id":"adguard","available":true,"port":8104,"categories":["network"],"short_desc":"Ad blocking","author":"AdGuard","version":"0.107","form_fields":[{"type":"random","label":"Secret","env_variable":"ADGUARD_SECRET","min":32,"required":true}],"supported_architectures":["amd64"]}"#,
        )
        .unwrap();
        std::fs::write(tipi.join("docker-compose.yml"), "services:\n  adguard:\n    image: adguard/adguardhome\n    ports: ['${APP_PORT}:80']\n    networks: [tipi_main_network]\n").unwrap();
        std::fs::write(tipi.join("metadata/logo.jpg"), b"jpg").unwrap();
        std::fs::write(tipi.join("metadata/description.md"), "Network-wide ads blocking.").unwrap();

        let gone = root.join("runtipi-appstore-master/apps/oldapp");
        std::fs::create_dir_all(&gone).unwrap();
        std::fs::write(gone.join("config.json"), r#"{"name":"Old","id":"oldapp","available":false}"#).unwrap();

        let result = scan(&root);
        assert_eq!(result.format, Some("mixed"));
        assert_eq!(result.apps.len(), 2, "{:?}", result.skipped);

        let adguard = &result.apps[0];
        assert_eq!(adguard.title, "AdGuard Home");
        assert_eq!(adguard.format, "runtipi");
        assert_eq!(adguard.category, "Network");
        assert_eq!(adguard.port, Some(8104));
        assert_eq!(adguard.description, "Network-wide ads blocking.");
        assert_eq!(adguard.icon_file.as_deref(), Some("runtipi-appstore-master/apps/adguard/metadata/logo.jpg"));
        assert_eq!(adguard.form_fields[0].kind, "random");

        let jellyfin = &result.apps[1];
        assert_eq!(jellyfin.app_id, "jellyfin");
        assert_eq!(jellyfin.format, "casaos");
        assert_eq!(jellyfin.tagline, "Media server");
        assert_eq!(jellyfin.screenshots, vec!["https://x/1.png".to_owned(), "https://x/2.png".to_owned()]);
        assert_eq!(jellyfin.port, Some(8096));
        assert_eq!(jellyfin.author.as_deref(), Some("Jellyfin"));
        assert_eq!(jellyfin.architectures, vec!["amd64", "arm64"]);

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn zip_extraction_skips_unwanted_and_unsafe_entries() {
        let root = tempdir("zip");
        let archive = root.join("catalog.zip");
        {
            let mut writer = zip::ZipWriter::new(File::create(&archive).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            writer.start_file("store/Apps/App/docker-compose.yml", options).unwrap();
            writer.write_all(b"services: {}").unwrap();
            writer.start_file("store/README.exe", options).unwrap();
            writer.write_all(b"MZ").unwrap();
            writer.start_file("../escape.yml", options).unwrap();
            writer.write_all(b"x").unwrap();
            writer.finish().unwrap();
        }
        let dest = root.join("out");
        assert_eq!(extract_zip(&archive, &dest).unwrap(), 1);
        assert!(dest.join("store/Apps/App/docker-compose.yml").is_file());
        assert!(!dest.join("store/README.exe").exists());
        assert!(!root.join("escape.yml").exists());
        std::fs::remove_dir_all(&root).ok();
    }
}
