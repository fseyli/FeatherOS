//! Which external media tools this server has. Checked once at startup and
//! again on request from the media health page.

use std::process::{Command, Stdio};

use serde::Serialize;

#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tools {
    /// `vipsthumbnail` (libvips-tools): HEIC, AVIF, TIFF and RAW previews.
    pub vips: bool,
    pub ffmpeg: bool,
    pub ffprobe: bool,
}

fn present(bin: &str, arg: &str) -> bool {
    Command::new(bin)
        .arg(arg)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

impl Tools {
    pub fn detect() -> Self {
        Self { vips: present("vipsthumbnail", "--version"), ffmpeg: present("ffmpeg", "-version"), ffprobe: present("ffprobe", "-version") }
    }
}
