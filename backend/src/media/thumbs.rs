//! Thumbnail and preview generation.
//!
//! Each item gets two cached JPEGs: a 360 px "thumb" for grids and a 1440 px
//! "preview" for the viewer. Decoders, in order of preference:
//! - `vipsthumbnail` (libvips) for photos when installed: shrink-on-load keeps
//!   memory low and it reads HEIC, AVIF, TIFF and camera RAW through libheif
//!   and libraw;
//! - the `image` crate in-process for JPEG, PNG, WebP, GIF, BMP and TIFF;
//! - FFmpeg for video frames and as a last resort for other images.

use std::{
    fs,
    io::{BufWriter, Cursor},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use image::{DynamicImage, ImageDecoder, ImageReader, Limits, codecs::jpeg::JpegEncoder, imageops::FilterType, metadata::Orientation};

use super::tools::Tools;

pub const THUMB: u32 = 360;
pub const PREVIEW: u32 = 1440;
const QUALITY: u8 = 82;
const TOOL_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    Thumb,
    Preview,
    /// The unedited preview of an edited photo, for the editor.
    Base,
}

impl Size {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "thumb" => Some(Self::Thumb),
            "preview" => Some(Self::Preview),
            "base" => Some(Self::Base),
            _ => None,
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::Thumb => "t",
            Self::Preview => "p",
            Self::Base => "b",
        }
    }
}

/// `<cache>/<id % 256>/<id>-<version>-<t|p>.jpg`
pub fn path(cache: &Path, id: i64, version: i64, size: Size) -> PathBuf {
    cache.join(format!("{:02x}", id.rem_euclid(256))).join(format!("{id}-{version}-{}.jpg", size.suffix()))
}

/// Where the two outputs for one item go.
pub struct Target {
    pub thumb: PathBuf,
    pub preview: PathBuf,
}

impl Target {
    pub fn new(cache: &Path, id: i64, version: i64) -> Self {
        Self { thumb: path(cache, id, version, Size::Thumb), preview: path(cache, id, version, Size::Preview) }
    }
}

fn limits() -> Limits {
    let mut limits = Limits::default();
    // Bound decoder memory so a huge panorama cannot exhaust a small server.
    limits.max_alloc = Some(512 * 1024 * 1024);
    limits.max_image_width = Some(40_000);
    limits.max_image_height = Some(40_000);
    limits
}

/// Decodes an image in-process and applies its EXIF orientation.
pub fn decode(reader: ImageReader<impl std::io::BufRead + std::io::Seek>) -> Result<DynamicImage, String> {
    let mut reader = reader.with_guessed_format().map_err(|e| e.to_string())?;
    reader.limits(limits());
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    img.apply_orientation(orientation);
    Ok(img)
}

fn scaled(img: &DynamicImage, max: u32) -> DynamicImage {
    let (w, h) = (img.width(), img.height());
    if w <= max && h <= max {
        return img.clone();
    }
    // Box-filter most of the way down, then finish with Lanczos for sharpness.
    let rough = if w.max(h) > max * 3 { img.thumbnail(max * 2, max * 2) } else { img.clone() };
    rough.resize(max, max, FilterType::Lanczos3)
}

fn write_jpeg(img: &DynamicImage, out: &Path) -> Result<(), String> {
    if let Some(dir) = out.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = out.with_extension("jpg.part");
    let rgb = img.to_rgb8();
    {
        let file = fs::File::create(&tmp).map_err(|e| e.to_string())?;
        let mut writer = BufWriter::new(file);
        JpegEncoder::new_with_quality(&mut writer, QUALITY).encode_image(&rgb).map_err(|e| e.to_string())?;
    }
    fs::rename(&tmp, out).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Writes one JPEG (no resizing).
pub fn write_jpeg_public(img: &DynamicImage, out: &Path) -> Result<(), String> {
    write_jpeg(img, out)
}

/// Writes both sizes from an already decoded image.
pub fn from_image(img: &DynamicImage, target: &Target) -> Result<(), String> {
    let preview = scaled(img, PREVIEW);
    write_jpeg(&preview, &target.preview)?;
    write_jpeg(&scaled(&preview, THUMB), &target.thumb)
}

/// Builds the thumb from a preview JPEG another tool already wrote.
fn thumb_from_preview(target: &Target) -> Result<(), String> {
    let img = decode(ImageReader::open(&target.preview).map_err(|e| e.to_string())?)?;
    write_jpeg(&scaled(&img, THUMB), &target.thumb)
}

/// Runs a tool with a deadline. Media worker threads run at low CPU and I/O
/// priority, and the child inherits that.
fn run(mut cmd: Command) -> Result<(), String> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| format!("{name} could not start: {e}"))?;
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            if status.success() {
                return Ok(());
            }
            let mut err = String::new();
            if let Some(mut stderr) = child.stderr.take() {
                use std::io::Read;
                let _ = stderr.by_ref().take(2048).read_to_string(&mut err);
            }
            let detail = err.lines().find(|l| !l.trim().is_empty()).unwrap_or("no details").trim().to_owned();
            return Err(format!("{name} failed: {detail}"));
        }
        if started.elapsed() > TOOL_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{name} took longer than {} seconds", TOOL_TIMEOUT.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn vips_preview(src: &Path, target: &Target) -> Result<(), String> {
    if let Some(dir) = target.preview.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = target.preview.with_extension("part.jpg");
    let mut cmd = Command::new("vipsthumbnail");
    cmd.arg(src)
        .args(["--size", &format!("{PREVIEW}x{PREVIEW}>"), "--export-profile", "srgb", "-o"])
        .arg(format!("{}[Q={QUALITY},strip]", tmp.display()));
    let result = run(cmd).and_then(|()| fs::rename(&tmp, &target.preview).map_err(|e| e.to_string()));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn ffmpeg_frame(src: &Path, seek: Option<f64>, target: &Target) -> Result<(), String> {
    if let Some(dir) = target.preview.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = target.preview.with_extension("part.jpg");
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-protocol_whitelist", "file"]);
    if let Some(at) = seek {
        cmd.args(["-ss", &format!("{at:.2}")]);
    }
    cmd.arg("-i")
        .arg(src)
        .args(["-map", "0:v:0", "-frames:v", "1", "-vf", &format!("thumbnail=40,scale='min({PREVIEW},iw)':'min({PREVIEW},ih)':force_original_aspect_ratio=decrease"), "-q:v", "3", "-f", "image2"])
        .arg(&tmp);
    let result = run(cmd).and_then(|()| fs::rename(&tmp, &target.preview).map_err(|e| e.to_string()));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Formats the `image` crate decodes here.
fn native(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "tif" | "tiff")
}

/// Photo: libvips, then in-process, then FFmpeg.
pub fn photo(tools: &Tools, src: &Path, target: &Target) -> Result<(), String> {
    let mut errors = Vec::new();
    if tools.vips {
        match vips_preview(src, target).and_then(|()| thumb_from_preview(target)) {
            Ok(()) => return Ok(()),
            Err(e) => errors.push(e),
        }
    }
    if native(src) {
        match ImageReader::open(src).map_err(|e| e.to_string()).and_then(decode).and_then(|img| from_image(&img, target)) {
            Ok(()) => return Ok(()),
            Err(e) => errors.push(e),
        }
    }
    if tools.ffmpeg {
        match ffmpeg_frame(src, None, target).and_then(|()| thumb_from_preview(target)) {
            Ok(()) => return Ok(()),
            Err(e) => errors.push(e),
        }
    }
    if errors.is_empty() {
        return Err("no decoder for this format on this server (install libvips-tools for HEIC, AVIF and RAW)".into());
    }
    Err(errors.join("; "))
}

/// Video: a representative frame about a tenth of the way in.
pub fn video(tools: &Tools, src: &Path, duration: Option<f64>, target: &Target) -> Result<(), String> {
    if !tools.ffmpeg {
        return Err("FFmpeg is not installed, so video thumbnails cannot be made".into());
    }
    let seek = duration.map(|d| (d * 0.1).clamp(0.0, 30.0)).filter(|s| *s >= 1.0);
    ffmpeg_frame(src, seek, target)
        .or_else(|first| if seek.is_some() { ffmpeg_frame(src, None, target) } else { Err(first) })
        .and_then(|()| thumb_from_preview(target))
}

/// Artwork from bytes, such as an embedded album cover.
pub fn from_bytes(bytes: &[u8], target: &Target) -> Result<(), String> {
    let img = decode(ImageReader::new(Cursor::new(bytes)))?;
    from_image(&img, target)
}
