//! Parsing `lsblk -J` and `smartctl -j` output into Feather's shared disk model.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Partition {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub fstype: Option<String>,
    pub label: Option<String>,
    pub uuid: Option<String>,
    pub mountpoint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Disk {
    pub name: String,
    pub path: String,
    /// Stable `/dev/disk/by-id/…` path, preferred for pools and installation plans.
    pub by_id: Option<String>,
    pub size: u64,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub transport: Option<String>,
    /// hdd, ssd, nvme or usb.
    pub kind: String,
    pub removable: bool,
    /// system, zfs, mounted, formatted or free.
    pub usage: String,
    /// ZFS pool the disk belongs to, when known.
    pub pool: Option<String>,
    pub partitions: Vec<Partition>,
    pub smart: Option<SmartSummary>,
}

fn text(v: &Value, key: &str) -> Option<String> {
    match v.get(key)? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn number(v: &Value, key: &str) -> u64 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

/// lsblk prints booleans as `true`/`false` (new) or `"1"`/`"0"` (old).
fn flag(v: &Value, key: &str) -> bool {
    match v.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s == "1" || s == "true",
        Some(Value::Number(n)) => n.as_u64() == Some(1),
        _ => false,
    }
}

fn mountpoint(v: &Value) -> Option<String> {
    text(v, "mountpoint").or_else(|| {
        v.get("mountpoints")?
            .as_array()?
            .iter()
            .find_map(|m| m.as_str().filter(|s| !s.is_empty()).map(str::to_owned))
    })
}

/// Collect a device and all of its descendants (partitions, LVM, crypt…).
fn flatten<'a>(device: &'a Value, out: &mut Vec<&'a Value>) {
    out.push(device);
    if let Some(children) = device.get("children").and_then(Value::as_array) {
        for child in children {
            flatten(child, out);
        }
    }
}

/// Whole disks from `lsblk -J -b -o NAME,PATH,SIZE,TYPE,FSTYPE,MOUNTPOINT,UUID,MODEL,SERIAL,ROTA,TRAN,RM,LABEL[,ID-LINK]`.
pub fn parse_lsblk(json: &str) -> Result<Vec<Disk>, String> {
    let root: Value = serde_json::from_str(json).map_err(|e| format!("cannot parse lsblk output: {e}"))?;
    let devices = root
        .get("blockdevices")
        .and_then(Value::as_array)
        .ok_or("lsblk output has no blockdevices")?;

    let mut disks = Vec::new();
    for dev in devices {
        if text(dev, "type").as_deref() != Some("disk") {
            continue;
        }
        let name = text(dev, "name").unwrap_or_default();
        // Skip RAM disks, loop and optical devices.
        if name.starts_with("zram") || name.starts_with("ram") || name.starts_with("loop") {
            continue;
        }
        let mut all = Vec::new();
        flatten(dev, &mut all);
        let partitions: Vec<Partition> = all
            .iter()
            .skip(1)
            .map(|p| Partition {
                name: text(p, "name").unwrap_or_default(),
                path: text(p, "path").unwrap_or_default(),
                size: number(p, "size"),
                fstype: text(p, "fstype"),
                label: text(p, "label"),
                uuid: text(p, "uuid"),
                mountpoint: mountpoint(p),
            })
            .collect();

        let mounts: Vec<String> = all.iter().filter_map(|d| mountpoint(d)).collect();
        let zfs_member = all.iter().find(|d| text(d, "fstype").as_deref() == Some("zfs_member"));
        let system = mounts
            .iter()
            .any(|m| m == "/" || m == "/boot" || m.starts_with("/boot/") || m == "[SWAP]" || m == "/usr" || m == "/var");
        let usage = if system {
            "system"
        } else if zfs_member.is_some() {
            "zfs"
        } else if !mounts.is_empty() {
            "mounted"
        } else if all.iter().any(|d| text(d, "fstype").is_some()) {
            "formatted"
        } else {
            "free"
        };

        let transport = text(dev, "tran");
        let kind = match transport.as_deref() {
            Some("nvme") => "nvme",
            Some("usb") => "usb",
            _ if name.starts_with("nvme") => "nvme",
            _ if flag(dev, "rota") => "hdd",
            _ => "ssd",
        };

        disks.push(Disk {
            path: text(dev, "path").unwrap_or_else(|| format!("/dev/{name}")),
            by_id: text(dev, "id-link").map(|id| format!("/dev/disk/by-id/{id}")),
            size: number(dev, "size"),
            model: text(dev, "model"),
            serial: text(dev, "serial"),
            removable: flag(dev, "rm"),
            pool: zfs_member.and_then(|d| text(d, "label")),
            transport,
            kind: kind.to_owned(),
            usage: usage.to_owned(),
            partitions,
            smart: None,
            name,
        });
    }
    Ok(disks)
}

// ---------------------------------------------------------------------------
// SMART
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SmartSummary {
    /// good, warning, failing, standby or unknown.
    pub health: String,
    pub passed: Option<bool>,
    pub temperature: Option<i64>,
    pub power_on_hours: Option<u64>,
    /// Percentage of rated endurance used (SSD/NVMe).
    pub wear_percent: Option<u64>,
    pub reallocated_sectors: Option<u64>,
    pub pending_sectors: Option<u64>,
    pub firmware: Option<String>,
    pub rotation_rpm: Option<u64>,
    pub messages: Vec<String>,
}

fn ata_attribute(json: &Value, id: u64) -> Option<&Value> {
    json.pointer("/ata_smart_attributes/table")?
        .as_array()?
        .iter()
        .find(|a| a.get("id").and_then(Value::as_u64) == Some(id))
}

fn ata_raw(json: &Value, id: u64) -> Option<u64> {
    ata_attribute(json, id)?.pointer("/raw/value")?.as_u64()
}

fn ata_normalized(json: &Value, id: u64) -> Option<u64> {
    ata_attribute(json, id)?.get("value")?.as_u64()
}

/// Summarise `smartctl -j -a -n standby` output.
pub fn parse_smart(json: &str) -> Option<SmartSummary> {
    let v: Value = serde_json::from_str(json).ok()?;
    if v.pointer("/power_mode")
        .and_then(Value::as_str)
        .is_some_and(|m| m.eq_ignore_ascii_case("standby"))
        || v.pointer("/smartctl/messages")
            .and_then(Value::as_array)
            .is_some_and(|m| m.iter().any(|x| x.get("string").and_then(Value::as_str).is_some_and(|s| s.contains("STANDBY"))))
    {
        return Some(SmartSummary {
            health: "standby".into(),
            passed: None,
            temperature: None,
            power_on_hours: None,
            wear_percent: None,
            reallocated_sectors: None,
            pending_sectors: None,
            firmware: v.get("firmware_version").and_then(Value::as_str).map(str::to_owned),
            rotation_rpm: None,
            messages: vec!["The disk is spun down; it was not woken up to read SMART data.".into()],
        });
    }

    let passed = v.pointer("/smart_status/passed").and_then(Value::as_bool);
    let temperature = v.pointer("/temperature/current").and_then(Value::as_i64);
    let power_on_hours = v.pointer("/power_on_time/hours").and_then(Value::as_u64);
    let wear_percent = v
        .pointer("/nvme_smart_health_information_log/percentage_used")
        .and_then(Value::as_u64)
        .or_else(|| {
            // SSD life attributes count down from 100.
            [177, 231, 233, 202]
                .iter()
                .find_map(|id| ata_normalized(&v, *id))
                .map(|left| 100u64.saturating_sub(left.min(100)))
        });
    let reallocated_sectors = ata_raw(&v, 5);
    let pending_sectors = ata_raw(&v, 197);
    let nvme_media_errors = v.pointer("/nvme_smart_health_information_log/media_errors").and_then(Value::as_u64);

    let mut messages = Vec::new();
    if passed == Some(false) {
        messages.push("The drive reports that its self-assessment FAILED. Back up and replace it.".into());
    }
    if let Some(n) = reallocated_sectors.filter(|n| *n > 0) {
        messages.push(format!("{n} reallocated sectors"));
    }
    if let Some(n) = pending_sectors.filter(|n| *n > 0) {
        messages.push(format!("{n} sectors waiting to be reallocated"));
    }
    if let Some(n) = nvme_media_errors.filter(|n| *n > 0) {
        messages.push(format!("{n} media errors"));
    }
    if let Some(w) = wear_percent.filter(|w| *w >= 90) {
        messages.push(format!("{w}% of rated endurance used"));
    }
    if let Some(t) = temperature.filter(|t| *t >= 60) {
        messages.push(format!("running hot at {t}°C"));
    }

    let health = match passed {
        Some(false) => "failing",
        None if temperature.is_none() && power_on_hours.is_none() => "unknown",
        _ if !messages.is_empty() => "warning",
        _ => "good",
    };

    Some(SmartSummary {
        health: health.into(),
        passed,
        temperature,
        power_on_hours,
        wear_percent,
        reallocated_sectors,
        pending_sectors,
        firmware: v.get("firmware_version").and_then(Value::as_str).map(str::to_owned),
        rotation_rpm: v.get("rotation_rate").and_then(Value::as_u64).filter(|r| *r > 0),
        messages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LSBLK: &str = r#"{"blockdevices":[
      {"name":"sda","path":"/dev/sda","size":4000787030016,"type":"disk","fstype":null,"mountpoint":null,"uuid":null,"model":"WDC WD40EFPX","serial":"WD-1","rota":true,"tran":"sata","rm":false,"label":null,"id-link":"ata-WDC_WD40EFPX_WD-1",
        "children":[{"name":"sda1","path":"/dev/sda1","size":4000776716288,"type":"part","fstype":"zfs_member","mountpoint":null,"uuid":"123","model":null,"serial":null,"rota":true,"tran":null,"rm":false,"label":"tank"}]},
      {"name":"sdb","path":"/dev/sdb","size":"4000787030016","type":"disk","fstype":null,"mountpoint":null,"uuid":null,"model":"WDC WD40EFPX","serial":"WD-2","rota":"1","tran":"sata","rm":"0","label":null},
      {"name":"nvme0n1","path":"/dev/nvme0n1","size":1000204886016,"type":"disk","model":"Samsung 990 PRO","serial":"S6","rota":false,"tran":"nvme","rm":false,
        "children":[
          {"name":"nvme0n1p1","path":"/dev/nvme0n1p1","size":536870912,"type":"part","fstype":"vfat","mountpoints":["/boot/efi"]},
          {"name":"nvme0n1p2","path":"/dev/nvme0n1p2","size":999667269632,"type":"part","fstype":"ext4","mountpoint":"/"}]},
      {"name":"sdc","path":"/dev/sdc","size":2000398934016,"type":"disk","model":"T7","serial":"X","rota":false,"tran":"usb","rm":true,
        "children":[{"name":"sdc1","path":"/dev/sdc1","size":2000397885440,"type":"part","fstype":"exfat","mountpoint":"/media/usb","label":"T7"}]},
      {"name":"zram0","path":"/dev/zram0","size":1,"type":"disk"},
      {"name":"sr0","path":"/dev/sr0","size":1073741312,"type":"rom"}
    ]}"#;

    #[test]
    fn classifies_disks() {
        let disks = parse_lsblk(LSBLK).unwrap();
        assert_eq!(disks.len(), 4);
        let sda = &disks[0];
        assert_eq!((sda.kind.as_str(), sda.usage.as_str(), sda.pool.as_deref()), ("hdd", "zfs", Some("tank")));
        assert_eq!(sda.by_id.as_deref(), Some("/dev/disk/by-id/ata-WDC_WD40EFPX_WD-1"));
        let sdb = &disks[1];
        assert_eq!((sdb.kind.as_str(), sdb.usage.as_str(), sdb.size), ("hdd", "free", 4000787030016));
        let nvme = &disks[2];
        assert_eq!((nvme.kind.as_str(), nvme.usage.as_str()), ("nvme", "system"));
        assert_eq!(nvme.partitions[0].mountpoint.as_deref(), Some("/boot/efi"));
        let usb = &disks[3];
        assert_eq!((usb.kind.as_str(), usb.usage.as_str(), usb.removable), ("usb", "mounted", true));
    }

    #[test]
    fn smart_ata_and_nvme() {
        let ata = r#"{"smart_status":{"passed":true},"temperature":{"current":36},"power_on_time":{"hours":10500},
          "rotation_rate":5400,"firmware_version":"81.00A81",
          "ata_smart_attributes":{"table":[{"id":5,"value":200,"raw":{"value":8}},{"id":197,"value":200,"raw":{"value":0}}]}}"#;
        let s = parse_smart(ata).unwrap();
        assert_eq!(s.health, "warning");
        assert_eq!(s.reallocated_sectors, Some(8));
        assert_eq!(s.rotation_rpm, Some(5400));

        let nvme = r#"{"smart_status":{"passed":true},"temperature":{"current":41},"power_on_time":{"hours":900},
          "nvme_smart_health_information_log":{"percentage_used":3,"media_errors":0}}"#;
        let s = parse_smart(nvme).unwrap();
        assert_eq!((s.health.as_str(), s.wear_percent), ("good", Some(3)));

        let ssd = r#"{"smart_status":{"passed":true},"temperature":{"current":30},"power_on_time":{"hours":1},
          "ata_smart_attributes":{"table":[{"id":177,"value":96,"raw":{"value":40}}]}}"#;
        assert_eq!(parse_smart(ssd).unwrap().wear_percent, Some(4));

        let failing = r#"{"smart_status":{"passed":false},"temperature":{"current":30}}"#;
        assert_eq!(parse_smart(failing).unwrap().health, "failing");

        let standby = r#"{"smartctl":{"messages":[{"string":"Device is in STANDBY mode, exit(2)"}]}}"#;
        assert_eq!(parse_smart(standby).unwrap().health, "standby");
        assert!(parse_smart("not json").is_none());
    }
}
