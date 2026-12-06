//! Hardware video encoding: finds encoders FFmpeg was built with, then proves
//! each one works by encoding a short test clip. Only proven encoders are used.

use std::{path::Path, process::Stdio, time::Duration};

use serde::Serialize;
use tokio::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Api {
    Vaapi,
    Qsv,
    Nvenc,
}

impl Api {
    pub fn key(self) -> &'static str {
        match self {
            Self::Vaapi => "vaapi",
            Self::Qsv => "qsv",
            Self::Nvenc => "nvenc",
        }
    }

    fn encoder(self) -> &'static str {
        match self {
            Self::Vaapi => "h264_vaapi",
            Self::Qsv => "h264_qsv",
            Self::Nvenc => "h264_nvenc",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Encoder {
    pub api: Api,
    pub name: &'static str,
    pub works: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// `/dev/dri/renderD*` nodes.
    pub devices: Vec<String>,
    pub encoders: Vec<Encoder>,
    pub checked_at: i64,
}

impl Report {
    /// The encoder to use for a preference (`auto`, `off`, or an API name).
    pub fn pick(&self, preference: &str) -> Option<Api> {
        if preference == "off" {
            return None;
        }
        let working = self.encoders.iter().filter(|e| e.works);
        if preference == "auto" {
            // Prefer the vendor-neutral path.
            for api in [Api::Vaapi, Api::Qsv, Api::Nvenc] {
                if working.clone().any(|e| e.api == api) {
                    return Some(api);
                }
            }
            return None;
        }
        working.map(|e| e.api).find(|a| a.key() == preference)
    }
}

pub fn render_device() -> Option<String> {
    let mut nodes: Vec<String> =
        std::fs::read_dir("/dev/dri").ok()?.flatten().map(|e| e.path().display().to_string()).filter(|p| p.contains("renderD")).collect();
    nodes.sort();
    nodes.into_iter().next()
}

/// FFmpeg arguments placed before `-i` (device setup).
pub fn input_args(api: Api) -> Vec<String> {
    match api {
        Api::Vaapi => vec!["-vaapi_device".into(), render_device().unwrap_or_else(|| "/dev/dri/renderD128".into())],
        Api::Qsv => vec!["-init_hw_device".into(), "qsv=hw".into(), "-filter_hw_device".into(), "hw".into()],
        Api::Nvenc => Vec::new(),
    }
}

/// Video filter and encoder arguments. `scale` is a software scale filter
/// such as `scale='min(1920,iw)':-2`; frames are uploaded after scaling.
pub fn encode_args(api: Api, scale: &str) -> Vec<String> {
    match api {
        Api::Vaapi => vec!["-vf".into(), format!("{scale},format=nv12,hwupload"), "-c:v".into(), "h264_vaapi".into(), "-qp".into(), "24".into()],
        Api::Qsv => vec!["-vf".into(), format!("{scale},format=nv12,hwupload=extra_hw_frames=64,format=qsv"), "-c:v".into(), "h264_qsv".into(), "-global_quality".into(), "25".into()],
        Api::Nvenc => vec!["-vf".into(), format!("{scale},format=yuv420p"), "-c:v".into(), "h264_nvenc".into(), "-preset".into(), "p4".into(), "-cq".into(), "24".into()],
    }
}

async fn ffmpeg_lists(api: Api) -> bool {
    let Ok(out) = Command::new("ffmpeg").args(["-hide_banner", "-encoders"]).stdin(Stdio::null()).stderr(Stdio::null()).output().await else {
        return false;
    };
    String::from_utf8_lossy(&out.stdout).lines().any(|l| l.split_whitespace().nth(1) == Some(api.encoder()))
}

async fn try_encode(api: Api) -> Result<(), String> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    cmd.args(input_args(api));
    cmd.args(["-f", "lavfi", "-i", "testsrc2=size=320x240:rate=25:duration=0.4"]);
    cmd.args(encode_args(api, "scale=320:240"));
    cmd.args(["-frames:v", "8", "-f", "null", "-"]);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(20), cmd.output()).await.map_err(|_| "the test encode timed out".to_owned())?.map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    Err(err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("the test encode failed").chars().take(240).collect())
}

pub async fn detect() -> Report {
    let device = render_device();
    let mut encoders = Vec::new();
    for api in [Api::Vaapi, Api::Qsv, Api::Nvenc] {
        // VA-API and QSV need a render node; NVENC talks to the NVIDIA driver.
        let needs_dri = matches!(api, Api::Vaapi | Api::Qsv);
        if needs_dri && device.is_none() {
            continue;
        }
        if api == Api::Nvenc && !Path::new("/dev/nvidiactl").exists() {
            continue;
        }
        if !ffmpeg_lists(api).await {
            continue;
        }
        let result = try_encode(api).await;
        encoders.push(Encoder { api, name: api.encoder(), works: result.is_ok(), error: result.err() });
    }
    Report { devices: device.into_iter().collect(), encoders, checked_at: crate::db::now() }
}
