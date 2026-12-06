//! Non-destructive photo edits. A recipe is stored per item; previews are
//! rendered with it and "Export copy" writes a new JPEG next to the original.
//! The browser editor (frontend/src/apps/gallery/edit.ts) uses the same
//! formulas so what you see is what you export.

use image::{DynamicImage, Rgb, RgbImage, imageops};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Crop {
    /// Fractions (0–1) of the image after rotation and straightening.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Recipe {
    /// Quarter turns clockwise: 0, 90, 180 or 270.
    pub rotate: u16,
    /// Fine rotation in degrees, −45 to 45.
    pub straighten: f32,
    pub flip_h: bool,
    pub flip_v: bool,
    pub crop: Option<Crop>,
    /// Stops, −2 to 2.
    pub exposure: f32,
    /// The rest are −1 to 1.
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub saturation: f32,
    pub temperature: f32,
    pub tint: f32,
    pub grayscale: bool,
}

impl Recipe {
    pub fn validate(&self) -> Result<(), String> {
        let unit = |v: f32| v.is_finite() && (-1.0..=1.0).contains(&v);
        if !matches!(self.rotate, 0 | 90 | 180 | 270) {
            return Err("rotation must be 0, 90, 180 or 270 degrees".into());
        }
        if !(self.straighten.is_finite() && (-45.0..=45.0).contains(&self.straighten)) {
            return Err("straightening must be between −45 and 45 degrees".into());
        }
        if !(self.exposure.is_finite() && (-2.0..=2.0).contains(&self.exposure)) {
            return Err("exposure must be between −2 and 2".into());
        }
        if ![self.contrast, self.highlights, self.shadows, self.saturation, self.temperature, self.tint].into_iter().all(unit) {
            return Err("adjustments must be between −1 and 1".into());
        }
        if let Some(c) = self.crop {
            let ok = [c.x, c.y, c.w, c.h].iter().all(|v| v.is_finite()) && c.x >= 0.0 && c.y >= 0.0 && c.w >= 0.02 && c.h >= 0.02 && c.x + c.w <= 1.0001 && c.y + c.h <= 1.0001;
            if !ok {
                return Err("the crop must lie inside the photo".into());
            }
        }
        Ok(())
    }

    pub fn is_identity(&self) -> bool {
        *self == Recipe::default()
    }

    fn has_tone(&self) -> bool {
        self.exposure != 0.0 || self.contrast != 0.0 || self.highlights != 0.0 || self.shadows != 0.0 || self.saturation != 0.0 || self.temperature != 0.0 || self.tint != 0.0 || self.grayscale
    }
}

/// Zoom needed so a rotated image still fills its frame without corners.
pub fn straighten_scale(w: f32, h: f32, degrees: f32) -> f32 {
    let t = degrees.abs().to_radians();
    let ratio = w.max(h) / w.min(h).max(1.0);
    t.cos() + ratio * t.sin()
}

fn straighten(img: &RgbImage, degrees: f32) -> RgbImage {
    let (w, h) = img.dimensions();
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let scale = straighten_scale(w as f32, h as f32, degrees);
    let (sin, cos) = (-degrees.to_radians()).sin_cos();
    let mut out = RgbImage::new(w, h);
    for (x, y, px) in out.enumerate_pixels_mut() {
        // Inverse map: output pixel → source position.
        let dx = (x as f32 + 0.5 - cx) / scale;
        let dy = (y as f32 + 0.5 - cy) / scale;
        let sx = cos * dx - sin * dy + cx - 0.5;
        let sy = sin * dx + cos * dy + cy - 0.5;
        *px = bilinear(img, sx, sy);
    }
    out
}

fn bilinear(img: &RgbImage, x: f32, y: f32) -> Rgb<u8> {
    let (w, h) = img.dimensions();
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x.floor() as u32, y.floor() as u32);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let p = |xx, yy| img.get_pixel(xx, yy).0;
    let (a, b, c, d) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
    let mut out = [0u8; 3];
    for i in 0..3 {
        let top = f32::from(a[i]) * (1.0 - fx) + f32::from(b[i]) * fx;
        let bottom = f32::from(c[i]) * (1.0 - fx) + f32::from(d[i]) * fx;
        out[i] = (top * (1.0 - fy) + bottom * fy).round() as u8;
    }
    Rgb(out)
}

/// The per-pixel tone curve, values 0–1. Mirrored in the browser editor.
pub fn tone(recipe: &Recipe, rgb: [f32; 3]) -> [f32; 3] {
    let [mut r, mut g, mut b] = rgb;
    let gain = 2f32.powf(recipe.exposure);
    r *= gain * (1.0 + 0.15 * recipe.temperature);
    g *= gain * (1.0 - 0.15 * recipe.tint);
    b *= gain * (1.0 - 0.15 * recipe.temperature);
    let lum = |r: f32, g: f32, b: f32| (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
    let l = lum(r, g, b);
    let lift = 0.25 * recipe.shadows * (1.0 - l).powi(2) + 0.25 * recipe.highlights * l.powi(2);
    r += lift;
    g += lift;
    b += lift;
    let k = 1.0 + recipe.contrast;
    r = (r - 0.5) * k + 0.5;
    g = (g - 0.5) * k + 0.5;
    b = (b - 0.5) * k + 0.5;
    let l = lum(r, g, b);
    if recipe.grayscale {
        return [l, l, l];
    }
    let s = 1.0 + recipe.saturation;
    [(l + (r - l) * s).clamp(0.0, 1.0), (l + (g - l) * s).clamp(0.0, 1.0), (l + (b - l) * s).clamp(0.0, 1.0)]
}

/// Applies a recipe. Geometry first (rotate, flip, straighten, crop), then tone.
pub fn apply(img: &DynamicImage, recipe: &Recipe) -> DynamicImage {
    if recipe.is_identity() {
        return img.clone();
    }
    let mut out = match recipe.rotate {
        90 => img.rotate90(),
        180 => img.rotate180(),
        270 => img.rotate270(),
        _ => img.clone(),
    }
    .to_rgb8();
    if recipe.flip_h {
        imageops::flip_horizontal_in_place(&mut out);
    }
    if recipe.flip_v {
        imageops::flip_vertical_in_place(&mut out);
    }
    if recipe.straighten.abs() > 0.01 {
        out = straighten(&out, recipe.straighten);
    }
    if let Some(c) = recipe.crop {
        let (w, h) = out.dimensions();
        let x = ((c.x * w as f32).round() as u32).min(w - 1);
        let y = ((c.y * h as f32).round() as u32).min(h - 1);
        let cw = ((c.w * w as f32).round() as u32).clamp(1, w - x);
        let ch = ((c.h * h as f32).round() as u32).clamp(1, h - y);
        out = imageops::crop_imm(&out, x, y, cw, ch).to_image();
    }
    if recipe.has_tone() {
        // A 256-entry table per channel would not capture saturation, so map pixels directly.
        for px in out.pixels_mut() {
            let [r, g, b] = px.0;
            let mapped = tone(recipe, [f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0]);
            px.0 = mapped.map(|v| (v * 255.0).round() as u8);
        }
    }
    DynamicImage::ImageRgb8(out)
}

/// Sets EXIF orientation to 1 ("upright") inside a raw TIFF/EXIF block, so an
/// exported copy that is already rotated keeps the original's other metadata.
pub fn reset_orientation(tiff: &mut [u8]) {
    if tiff.len() < 8 {
        return;
    }
    let le = &tiff[..2] == b"II";
    let u16_at = |b: &[u8], i: usize| if le { u16::from_le_bytes([b[i], b[i + 1]]) } else { u16::from_be_bytes([b[i], b[i + 1]]) };
    let u32_at = |b: &[u8], i: usize| if le { u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) } else { u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) };
    let ifd = u32_at(tiff, 4) as usize;
    if ifd + 2 > tiff.len() {
        return;
    }
    let count = u16_at(tiff, ifd) as usize;
    for n in 0..count {
        let e = ifd + 2 + n * 12;
        if e + 12 > tiff.len() {
            return;
        }
        if u16_at(tiff, e) == 0x0112 {
            let one = if le { 1u16.to_le_bytes() } else { 1u16.to_be_bytes() };
            tiff[e + 8] = one[0];
            tiff[e + 9] = one[1];
            return;
        }
    }
}

/// Returns the EXIF APP1 payload (starting at the TIFF header) of a JPEG.
pub fn jpeg_exif(jpeg: &[u8]) -> Option<Vec<u8>> {
    segments(jpeg).find(|(marker, data)| *marker == 0xE1 && data.starts_with(b"Exif\0\0")).map(|(_, d)| d[6..].to_vec())
}

/// Iterates JPEG marker segments up to the start of scan: (marker, payload).
pub fn segments(jpeg: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut i = 2usize;
    let valid = jpeg.len() > 4 && jpeg[0] == 0xFF && jpeg[1] == 0xD8;
    std::iter::from_fn(move || {
        if !valid || i + 4 > jpeg.len() || jpeg[i] != 0xFF {
            return None;
        }
        let marker = jpeg[i + 1];
        if marker == 0xDA || marker == 0xD9 {
            return None;
        }
        let len = u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]) as usize;
        if len < 2 || i + 2 + len > jpeg.len() {
            return None;
        }
        let data = &jpeg[i + 4..i + 2 + len];
        i += 2 + len;
        Some((marker, data))
    })
}

/// Copy of a JPEG without APP1 segments (EXIF and XMP, which hold GPS).
pub fn strip_jpeg_metadata(jpeg: &[u8]) -> Option<Vec<u8>> {
    if jpeg.len() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return None;
    }
    let mut out = vec![0xFF, 0xD8];
    let mut i = 2usize;
    while i + 4 <= jpeg.len() && jpeg[i] == 0xFF {
        let marker = jpeg[i + 1];
        if marker == 0xDA {
            break;
        }
        let len = u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]) as usize;
        if len < 2 || i + 2 + len > jpeg.len() {
            return None;
        }
        if marker != 0xE1 {
            out.extend_from_slice(&jpeg[i..i + 2 + len]);
        }
        i += 2 + len;
    }
    out.extend_from_slice(&jpeg[i..]);
    Some(out)
}

/// Inserts an EXIF block (TIFF bytes) into a JPEG right after SOI.
pub fn insert_exif(jpeg: Vec<u8>, tiff: &[u8]) -> Vec<u8> {
    if tiff.len() + 8 > u16::MAX as usize || jpeg.len() < 2 {
        return jpeg;
    }
    let mut out = Vec::with_capacity(jpeg.len() + tiff.len() + 10);
    out.extend_from_slice(&jpeg[..2]);
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&((tiff.len() + 8) as u16).to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(tiff);
    out.extend_from_slice(&jpeg[2..]);
    out
}

/// 64-bit difference hash: 9×8 grayscale, one bit per horizontal gradient.
pub fn dhash(img: &DynamicImage) -> i64 {
    let small = img.resize_exact(9, 8, imageops::FilterType::Triangle).to_luma8();
    let mut hash = 0u64;
    for y in 0..8 {
        for x in 0..8 {
            hash <<= 1;
            if small.get_pixel(x, y).0[0] < small.get_pixel(x + 1, y).0[0] {
                hash |= 1;
            }
        }
    }
    hash as i64
}

/// Finds the MP4 embedded at the end of a Google/Samsung motion photo JPEG.
/// Returns the byte offset where the video starts.
pub fn motion_offset(bytes: &[u8]) -> Option<u64> {
    let head = &bytes[..bytes.len().min(256 * 1024)];
    let marked = [&b"MotionPhoto"[..], b"MicroVideo", b"MotionPhoto_Data"].iter().any(|m| head.windows(m.len()).any(|w| w == *m));
    if !marked {
        return None;
    }
    // The video starts with an ISO-BMFF `ftyp` box after the JPEG data.
    let start = bytes.windows(2).position(|w| w == [0xFF, 0xD9]).unwrap_or(0);
    let found = bytes[start..].windows(4).position(|w| w == b"ftyp")?;
    let box_start = (start + found).checked_sub(4)?;
    (box_start > 1024).then_some(box_start as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_fn(40, 20, |x, y| Rgb([(x * 6) as u8, (y * 12) as u8, 100])))
    }

    #[test]
    fn geometry_and_tone() {
        let img = sample();
        let turned = apply(&img, &Recipe { rotate: 90, ..Recipe::default() });
        assert_eq!((turned.width(), turned.height()), (20, 40));
        let cropped = apply(&img, &Recipe { crop: Some(Crop { x: 0.5, y: 0.0, w: 0.5, h: 0.5 }), ..Recipe::default() });
        assert_eq!((cropped.width(), cropped.height()), (20, 10));
        assert_eq!(cropped.to_rgb8().get_pixel(0, 0).0[0], 120);
        let gray = apply(&img, &Recipe { grayscale: true, ..Recipe::default() }).to_rgb8();
        let p = gray.get_pixel(10, 10).0;
        assert!(p[0] == p[1] && p[1] == p[2]);
        let brighter = apply(&img, &Recipe { exposure: 1.0, ..Recipe::default() }).to_rgb8();
        assert!(brighter.get_pixel(5, 5).0[2] > 190);
        let straight = apply(&img, &Recipe { straighten: 10.0, ..Recipe::default() });
        assert_eq!((straight.width(), straight.height()), (40, 20));
        assert!(Recipe { exposure: 3.0, ..Recipe::default() }.validate().is_err());
        assert!(Recipe { crop: Some(Crop { x: 0.6, y: 0.0, w: 0.6, h: 1.0 }), ..Recipe::default() }.validate().is_err());
        let same = tone(&Recipe::default(), [0.2, 0.4, 0.6]);
        assert!(same.iter().zip([0.2, 0.4, 0.6]).all(|(a, b)| (a - b).abs() < 1e-5), "{same:?}");
    }

    #[test]
    fn dhash_matches_resized_copies() {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(300, 200, |x, y| Rgb([((x * y) % 255) as u8, (x % 255) as u8, (y % 255) as u8])));
        let a = dhash(&img);
        let b = dhash(&img.resize(150, 100, imageops::FilterType::Lanczos3));
        let other = dhash(&img.rotate180());
        assert!((a ^ b).count_ones() <= 4, "resized copy differs by {}", (a ^ b).count_ones());
        assert!((a ^ other).count_ones() > 10);
    }

    #[test]
    fn jpeg_metadata_strip_and_motion_offset() {
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x0C];
        jpeg.extend_from_slice(b"Exif\0\0II*\0");
        jpeg.extend_from_slice(&[0xFF, 0xDB, 0x00, 0x03, 0x01, 0xFF, 0xDA, 0x00, 0x02, 0x11, 0xFF, 0xD9]);
        let stripped = strip_jpeg_metadata(&jpeg).unwrap();
        assert!(!stripped.windows(4).any(|w| w == b"Exif"));
        assert!(stripped.ends_with(&[0xFF, 0xD9]));
        assert_eq!(jpeg_exif(&jpeg).unwrap(), b"II*\0");

        let mut motion = b"\xFF\xD8 MotionPhoto=\"1\" ".to_vec();
        motion.resize(4000, 0);
        motion.extend_from_slice(&[0xFF, 0xD9]);
        let video_at = motion.len();
        motion.extend_from_slice(&[0, 0, 0, 0x18]);
        motion.extend_from_slice(b"ftypmp42");
        assert_eq!(motion_offset(&motion), Some(video_at as u64));
        assert_eq!(motion_offset(b"\xFF\xD8 plain jpeg \xFF\xD9"), None);
    }
}
