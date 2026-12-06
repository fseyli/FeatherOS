//! Metadata extraction: EXIF and QuickTime/Matroska tracks through `nom-exif`,
//! music tags through `lofty`. Everything here is synchronous and runs on the
//! low-priority media worker threads.

use std::{fs, path::Path};

use lofty::{
    file::{AudioFile, TaggedFileExt},
    picture::PictureType,
    tag::{Accessor, ItemKey, Tag},
};
use nom_exif::{EntryValue, Exif, ExifIter, ExifTag, GPSInfo, MediaParser, MediaSource, TrackInfo, TrackInfoTag};

/// Photo and video facts shown in the Gallery info panel and used for sorting,
/// grouping and search.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Visual {
    /// Wall-clock capture time, encoded as if it were UTC.
    pub taken_at: Option<i64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// EXIF orientation 1–8; 1 when absent.
    pub orientation: u16,
    pub duration: Option<f64>,
    pub make: Option<String>,
    pub model: Option<String>,
    pub lens: Option<String>,
    pub iso: Option<u32>,
    pub f_number: Option<f64>,
    pub exposure: Option<String>,
    pub focal_length: Option<f64>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
}

impl Visual {
    /// Width and height as displayed, after EXIF rotation.
    pub fn display_size(&self) -> (Option<u32>, Option<u32>) {
        if (5..=8).contains(&self.orientation) { (self.height, self.width) } else { (self.width, self.height) }
    }
}

fn text(v: Option<&EntryValue>) -> Option<String> {
    let s = v?.as_str()?.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    (!s.is_empty() && s.len() <= 200).then(|| s.to_owned())
}

fn float(v: Option<&EntryValue>) -> Option<f64> {
    let v = v?;
    let f = v
        .as_urational()
        .map(|r| r.as_float())
        .or_else(|| v.as_irational().map(|r| r.as_float()))
        .or_else(|| v.as_u32().map(f64::from))
        .or_else(|| v.as_u16().map(f64::from))?;
    (f.is_finite() && f > 0.0).then_some(f)
}

fn wall_clock(v: Option<&EntryValue>) -> Option<i64> {
    let (naive, _) = v?.as_time_components()?;
    let secs = naive.and_utc().timestamp();
    // Reject the zeroed and far-future dates some cameras write.
    (86_400..=4_102_444_800).contains(&secs).then_some(secs)
}

fn gps(info: &GPSInfo) -> Option<(f64, f64)> {
    let deg = |l: &nom_exif::LatLng| l.0.as_float() + l.1.as_float() / 60.0 + l.2.as_float() / 3600.0;
    let mut lat = deg(&info.latitude);
    let mut lon = deg(&info.longitude);
    if matches!(info.latitude_ref, 'S' | 's') {
        lat = -lat;
    }
    if matches!(info.longitude_ref, 'W' | 'w') {
        lon = -lon;
    }
    // 0,0 is what many devices write when they had no fix.
    let valid = lat.is_finite() && lon.is_finite() && lat.abs() <= 90.0 && lon.abs() <= 180.0 && (lat.abs() > 1e-6 || lon.abs() > 1e-6);
    valid.then_some((lat, lon))
}

fn from_exif(exif: &Exif) -> Visual {
    let get = |t| exif.get(t);
    let exposure = get(ExifTag::ExposureTime).and_then(|v| v.as_urational()).and_then(|r| {
        let (n, d) = (r.0, r.1);
        if n == 0 || d == 0 {
            None
        } else if n >= d {
            Some(format!("{}s", (n as f64 / d as f64 * 10.0).round() / 10.0))
        } else {
            Some(format!("1/{}", (d as f64 / n as f64).round() as u64))
        }
    });
    let width = get(ExifTag::ExifImageWidth).or(get(ExifTag::ImageWidth)).and_then(|v| v.as_u32().or(v.as_u16().map(u32::from)));
    let height = get(ExifTag::ExifImageHeight).or(get(ExifTag::ImageHeight)).and_then(|v| v.as_u32().or(v.as_u16().map(u32::from)));
    let (lat, lon) = exif.get_gps_info().ok().flatten().as_ref().and_then(gps).unzip();
    Visual {
        taken_at: wall_clock(get(ExifTag::DateTimeOriginal)).or_else(|| wall_clock(get(ExifTag::CreateDate))).or_else(|| wall_clock(get(ExifTag::ModifyDate))),
        width: width.filter(|w| *w > 0),
        height: height.filter(|h| *h > 0),
        orientation: get(ExifTag::Orientation).and_then(EntryValue::as_u16).filter(|o| (1..=8).contains(o)).unwrap_or(1),
        duration: None,
        make: text(get(ExifTag::Make)),
        model: text(get(ExifTag::Model)),
        lens: text(get(ExifTag::LensModel)),
        iso: get(ExifTag::ISOSpeedRatings).and_then(|v| v.as_u32().or(v.as_u16().map(u32::from))).filter(|i| *i > 0),
        f_number: float(get(ExifTag::FNumber)),
        exposure,
        focal_length: float(get(ExifTag::FocalLength)),
        lat,
        lon,
    }
}

fn from_track(info: &TrackInfo) -> Visual {
    let get = |t| info.get(t);
    let num = |v: Option<&EntryValue>| match v? {
        EntryValue::U32(n) => Some(*n),
        EntryValue::U64(n) => u32::try_from(*n).ok(),
        EntryValue::U16(n) => Some(u32::from(*n)),
        _ => None,
    };
    let duration = match get(TrackInfoTag::DurationMs) {
        Some(EntryValue::U64(ms)) => Some(*ms as f64 / 1000.0),
        Some(EntryValue::U32(ms)) => Some(f64::from(*ms) / 1000.0),
        _ => None,
    };
    let (lat, lon) = info.get_gps_info().and_then(gps).unzip();
    Visual {
        // QuickTime creation dates are UTC instants; keep them as they are.
        taken_at: get(TrackInfoTag::CreateDate).and_then(EntryValue::as_time_components).map(|(t, _)| t.and_utc().timestamp()).filter(|s| (86_400..=4_102_444_800).contains(s)),
        width: num(get(TrackInfoTag::ImageWidth)).filter(|w| *w > 0),
        height: num(get(TrackInfoTag::ImageHeight)).filter(|h| *h > 0),
        orientation: 1,
        duration: duration.filter(|d| d.is_finite() && *d > 0.0),
        make: text(get(TrackInfoTag::Make)),
        model: text(get(TrackInfoTag::Model)),
        lat,
        lon,
        ..Visual::default()
    }
}

/// Reads EXIF (photos) or container metadata (videos). Files without
/// metadata produce a default `Visual`; only I/O failures are errors.
pub fn read_visual(path: &Path) -> std::io::Result<Visual> {
    let mut visual = Visual { orientation: 1, ..Visual::default() };
    let parsed = MediaSource::file_path(path).ok().and_then(|ms| {
        let mut parser = MediaParser::new();
        if ms.has_exif() {
            let iter: ExifIter = parser.parse(ms).ok()?;
            Some(from_exif(&iter.into()))
        } else if ms.has_track() {
            let info: TrackInfo = parser.parse(ms).ok()?;
            Some(from_track(&info))
        } else {
            None
        }
    });
    if let Some(found) = parsed {
        visual = found;
    }
    // Header-only size for formats without EXIF dimensions (PNG, WebP, GIF…).
    if (visual.width.is_none() || visual.height.is_none())
        && let Ok((w, h)) = image::image_dimensions(path)
    {
        visual.width = Some(w);
        visual.height = Some(h);
    }
    fs::metadata(path)?;
    Ok(visual)
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Audio {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    pub year: Option<u32>,
    pub genre: Option<String>,
    pub duration: Option<f64>,
    pub bitrate: Option<u32>,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u8>,
    pub channels: Option<u8>,
    pub rg_track_gain: Option<f64>,
    pub rg_album_gain: Option<f64>,
    pub lyrics: Option<String>,
}

fn clean(s: Option<std::borrow::Cow<'_, str>>, max: usize) -> Option<String> {
    let s = s?;
    let s = s.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    (!s.is_empty()).then(|| s.chars().take(max).collect())
}

/// Parses "-6.5 dB" style ReplayGain values.
fn gain(tag: &Tag, key: &ItemKey) -> Option<f64> {
    let raw = tag.get_string(key)?;
    let n: f64 = raw.trim().trim_end_matches(|c: char| c.is_alphabetic() || c.is_whitespace()).trim().parse().ok()?;
    (n.is_finite() && n.abs() <= 64.0).then_some(n)
}

/// Reads tags and stream properties, plus the front cover bytes if embedded.
pub fn read_audio(path: &Path) -> Result<(Audio, Option<Vec<u8>>), String> {
    let file = lofty::read_from_path(path).map_err(|e| format!("could not read audio tags: {e}"))?;
    let props = file.properties();
    let secs = props.duration().as_secs_f64();
    let mut audio = Audio {
        duration: (secs > 0.0).then_some(secs),
        bitrate: props.audio_bitrate().filter(|b| *b > 0),
        sample_rate: props.sample_rate().filter(|r| *r > 0),
        bit_depth: props.bit_depth(),
        channels: props.channels(),
        ..Audio::default()
    };
    let mut cover = None;
    if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
        audio.title = clean(tag.title(), 300);
        audio.artist = clean(tag.artist(), 300);
        audio.album = clean(tag.album(), 300);
        audio.genre = clean(tag.genre(), 120);
        audio.album_artist = clean(tag.get_string(&ItemKey::AlbumArtist).map(Into::into), 300);
        audio.track_no = tag.track().filter(|n| (1..=9999).contains(n));
        audio.disc_no = tag.disk().filter(|n| (1..=999).contains(n));
        audio.year = tag.year().filter(|y| (1000..=2999).contains(y));
        audio.rg_track_gain = gain(tag, &ItemKey::ReplayGainTrackGain);
        audio.rg_album_gain = gain(tag, &ItemKey::ReplayGainAlbumGain);
        audio.lyrics = clean(tag.get_string(&ItemKey::Lyrics).map(Into::into), 64 * 1024);
        let pictures = tag.pictures();
        cover = pictures
            .iter()
            .find(|p| p.pic_type() == PictureType::CoverFront)
            .or_else(|| pictures.first())
            .map(|p| p.data().to_vec())
            .filter(|d| !d.is_empty() && d.len() <= 24 * 1024 * 1024);
    }
    Ok((audio, cover))
}

/// Folder artwork next to a track or movie, as written by most rippers and media managers.
pub fn folder_artwork(media: &Path, names: &[&str]) -> Option<std::path::PathBuf> {
    let dir = media.parent()?;
    for name in names {
        for ext in ["jpg", "jpeg", "png", "webp"] {
            let candidate = dir.join(format!("{name}.{ext}"));
            let Ok(meta) = fs::symlink_metadata(&candidate) else { continue };
            if meta.is_file() && meta.len() <= 24 * 1024 * 1024 {
                return Some(candidate);
            }
        }
    }
    None
}

/// Cheap content identity for move and rename detection: size plus BLAKE3 of
/// the first and last 64 KiB. Reads at most 128 KiB per file.
pub fn fingerprint(path: &Path) -> std::io::Result<String> {
    use std::io::{Read, Seek, SeekFrom};
    const CHUNK: u64 = 64 * 1024;
    let mut file = fs::File::open(path)?;
    let len = file.metadata()?.len();
    let mut hasher = blake3::Hasher::new();
    hasher.update(&len.to_le_bytes());
    let mut buf = Vec::with_capacity(CHUNK as usize);
    file.by_ref().take(CHUNK).read_to_end(&mut buf)?;
    hasher.update(&buf);
    if len > CHUNK * 2 {
        buf.clear();
        file.seek(SeekFrom::Start(len - CHUNK))?;
        file.take(CHUNK).read_to_end(&mut buf)?;
        hasher.update(&buf);
    }
    Ok(hasher.finalize().to_hex()[..32].to_owned())
}
