//! Movies and TV shows without online services: titles, years, seasons and
//! episodes from file and folder names, details from Kodi/Jellyfin-style
//! `.nfo` files, artwork from images next to the files, minimum ages from
//! content ratings, and intro detection by matching audio fingerprints.

use std::{fs, path::Path};

#[derive(Debug, Default, Clone, PartialEq)]
pub struct ShowInfo {
    /// Show folder relative to the library ('' for the library's top level).
    pub folder: String,
    pub title: String,
    pub year: Option<i64>,
    pub plot: Option<String>,
    pub genres: Vec<String>,
    pub content_rating: Option<String>,
    pub poster: Option<String>,
    pub backdrop: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct VideoMeta {
    pub kind: &'static str,
    pub title: String,
    pub sort_title: String,
    pub year: Option<i64>,
    pub plot: Option<String>,
    pub tagline: Option<String>,
    pub genres: Vec<String>,
    pub content_rating: Option<String>,
    pub min_age: Option<i64>,
    pub director: Option<String>,
    pub cast: Vec<String>,
    pub studio: Option<String>,
    pub collection: Option<String>,
    pub show: Option<ShowInfo>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub episode_end: Option<i64>,
    pub poster: Option<String>,
    pub backdrop: Option<String>,
}

const JUNK: &[&str] = &[
    "2160p", "1080p", "1080i", "720p", "576p", "480p", "4k", "uhd", "hdr", "hdr10", "dv", "bluray", "blu-ray", "bdrip", "brrip", "web-dl", "webdl", "webrip", "web",
    "hdtv", "dvdrip", "dvd", "remux", "x264", "x265", "h264", "h265", "hevc", "avc", "xvid", "aac", "ac3", "dts", "atmos", "truehd", "10bit", "proper", "repack",
    "extended", "unrated", "imax", "multi", "subbed", "dubbed",
];

fn words_of(stem: &str) -> String {
    // Dots and underscores separate words in scene-style names.
    let spaced = if !stem.contains(' ') { stem.replace(['.', '_'], " ") } else { stem.replace('_', " ") };
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_year(s: &str) -> Option<i64> {
    let s = s.trim_matches(|c: char| c == '(' || c == ')' || c == '[' || c == ']');
    (s.len() == 4 && s.chars().all(|c| c.is_ascii_digit())).then(|| s.parse().ok()).flatten().filter(|y| (1900..=2099).contains(y))
}

/// "The.Matrix.1999.1080p.BluRay" → ("The Matrix", 1999).
pub fn movie_name(stem: &str) -> (String, Option<i64>) {
    let words: Vec<String> = words_of(stem).split(' ').map(str::to_owned).collect();
    let clean = |w: &str| w.to_lowercase().trim_matches(|c: char| c == '[' || c == ']' || c == '(' || c == ')').to_owned();
    // Words up to the first quality tag or bracketed release info.
    let end = words.iter().position(|w| JUNK.contains(&clean(w).as_str()) || (w.starts_with('[') && is_year(w).is_none())).unwrap_or(words.len());
    let head = &words[..end];
    // A bracketed year wins ("Blade Runner 2049 (2017)"); otherwise the last
    // year-like word that is not the first word ("1917" alone is a title).
    let pick = head.iter().enumerate().skip(1).find(|(_, w)| w.starts_with('(') && is_year(w).is_some()).or_else(|| head.iter().enumerate().skip(1).rev().find(|(_, w)| is_year(w).is_some()));
    let (title_words, year) = match pick {
        Some((i, w)) => (&head[..i], is_year(w)),
        None => (head, None),
    };
    let mut t = title_words.join(" ").trim_matches(|c: char| c == '-' || c == ' ').to_owned();
    if t.is_empty() {
        t = words.join(" ");
    }
    (t, year)
}

/// Finds `S01E02`, `S01E02-E03`, `s1e2` or `1x02`. Returns (season, episode,
/// last episode, byte index where the marker starts).
pub fn episode_marker(name: &str) -> Option<(i64, i64, Option<i64>, usize)> {
    let lower = name.to_lowercase();
    let b = lower.as_bytes();
    let digits = |from: usize, max: usize| -> (i64, usize) {
        let mut end = from;
        while end < b.len() && end - from < max && b[end].is_ascii_digit() {
            end += 1;
        }
        (lower[from..end].parse().unwrap_or(-1), end)
    };
    for i in 0..b.len() {
        let boundary = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        if !boundary {
            continue;
        }
        if b[i] == b's' && i + 1 < b.len() && b[i + 1].is_ascii_digit() {
            let (s, after_s) = digits(i + 1, 2);
            if s >= 0 && after_s < b.len() && b[after_s] == b'e' {
                let (e, after_e) = digits(after_s + 1, 3);
                if e >= 0 && after_e > after_s + 1 {
                    let mut last = None;
                    let mut j = after_e;
                    if j < b.len() && b[j] == b'-' {
                        j += 1;
                    }
                    if j < b.len() && b[j] == b'e' {
                        let (e2, end2) = digits(j + 1, 3);
                        if e2 > e && end2 > j + 1 {
                            last = Some(e2);
                        }
                    }
                    return Some((s, e, last, i));
                }
            }
        }
        if b[i].is_ascii_digit() {
            let (s, after_s) = digits(i, 2);
            if after_s < b.len() && b[after_s] == b'x' {
                let (e, after_e) = digits(after_s + 1, 3);
                let ends = after_e >= b.len() || !b[after_e].is_ascii_alphanumeric();
                if s >= 0 && e >= 0 && after_e - (after_s + 1) >= 2 && ends {
                    return Some((s, e, None, i));
                }
            }
        }
    }
    None
}

fn season_folder(name: &str) -> Option<i64> {
    let l = name.to_lowercase();
    if l == "specials" || l == "extras" {
        return Some(0);
    }
    let rest = l.strip_prefix("season").or_else(|| l.strip_prefix("staffel")).or_else(|| l.strip_prefix("saison")).or_else(|| l.strip_prefix('s'))?;
    let n = rest.trim_matches(|c: char| c == ' ' || c == '.' || c == '_' || c == '-');
    (!n.is_empty() && n.len() <= 3 && n.chars().all(|c| c.is_ascii_digit())).then(|| n.parse().ok()).flatten()
}

fn clean_folder_title(name: &str) -> (String, Option<i64>) {
    movie_name(name)
}

/// Text of the first `<tag>…</tag>` (CDATA and the common entities decoded).
fn tag(xml: &str, name: &str) -> Option<String> {
    tags(xml, name).into_iter().next()
}

fn tags(xml: &str, name: &str) -> Vec<String> {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find(&open) {
        let after = &rest[start + open.len()..];
        // Exact tag name, then optional attributes.
        if !after.starts_with('>') && !after.starts_with(' ') {
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else { break };
        let body = &after[gt + 1..];
        let Some(end) = body.find(&close) else { break };
        let raw = body[..end].trim();
        let text = raw.strip_prefix("<![CDATA[").and_then(|t| t.strip_suffix("]]>")).unwrap_or(raw);
        let text = text.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#39;", "'");
        if !text.is_empty() && !text.contains('<') {
            out.push(text.chars().take(4000).collect());
        }
        rest = &body[end + close.len()..];
    }
    out
}

fn read_nfo(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 2 * 1024 * 1024 {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    text.contains('<').then_some(text)
}

/// Minimum age for common content ratings ("PG-13" → 13, "TV-MA" → 17, "FSK 12" → 12).
pub fn min_age(rating: &str) -> Option<i64> {
    let r = rating.trim().to_uppercase();
    let r = r.strip_prefix("RATED ").unwrap_or(&r).to_owned();
    let last = r.rsplit([':', ' ']).next().unwrap_or(&r).trim().to_owned();
    let known = match last.as_str() {
        "G" | "TV-Y" | "TV-G" | "U" | "E" | "ALL" | "0" => Some(0),
        "TV-Y7" | "TV-Y7-FV" => Some(7),
        "PG" | "TV-PG" => Some(8),
        "PG-13" | "12A" => Some(13),
        "TV-14" => Some(14),
        "R" | "TV-MA" => Some(17),
        "NC-17" | "X" | "XXX" => Some(18),
        _ => None,
    };
    known.or_else(|| {
        let digits: String = last.chars().filter(char::is_ascii_digit).collect();
        digits.parse::<i64>().ok().filter(|n| (0..=21).contains(n))
    })
}

fn image(dir: &Path, names: &[String]) -> Option<String> {
    for n in names {
        for ext in ["jpg", "jpeg", "png", "webp"] {
            let p = dir.join(format!("{n}.{ext}"));
            if fs::symlink_metadata(&p).is_ok_and(|m| m.is_file() && m.len() <= 24 * 1024 * 1024) {
                return Some(p.file_name()?.to_string_lossy().into_owned());
            }
        }
    }
    None
}

fn rel(parent: &str, file: Option<String>) -> Option<String> {
    file.map(|f| if parent.is_empty() { f } else { format!("{parent}/{f}") })
}

/// Reads everything known about one video. `library` is the library folder
/// on disk and `relative` the video's path inside it.
pub fn analyse(library: &Path, relative: &str) -> VideoMeta {
    let path = library.join(relative);
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let parent_rel = relative.rsplit_once('/').map(|(p, _)| p.to_owned()).unwrap_or_default();
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_else(|| library.to_path_buf());
    let parts: Vec<&str> = parent_rel.split('/').filter(|p| !p.is_empty()).collect();

    let marker = episode_marker(&stem);
    let folder_season = parts.last().and_then(|p| season_folder(p));
    if let Some((season, episode, last, at)) = marker {
        // Show folder: above a "Season N" folder, else the parent folder.
        let (show_folder, show_name_from_path) = match (folder_season, parts.len()) {
            (Some(_), n) if n >= 2 => (parts[..n - 1].join("/"), Some(parts[n - 2].to_owned())),
            (Some(_), _) => (String::new(), None),
            (None, 0) => (String::new(), None),
            (None, n) => (parts.join("/"), Some(parts[n - 1].to_owned())),
        };
        let show_dir = if show_folder.is_empty() { library.to_path_buf() } else { library.join(&show_folder) };
        let prefix = words_of(&stem[..at]).trim_matches(|c: char| c == '-' || c == ' ').to_owned();
        let mut show = ShowInfo { folder: show_folder.clone(), ..ShowInfo::default() };
        let (title, year) = match &show_name_from_path {
            Some(name) => clean_folder_title(name),
            None => movie_name(&prefix),
        };
        show.title = if title.is_empty() { "Unknown show".into() } else { title };
        show.year = year;
        if let Some(xml) = read_nfo(&show_dir.join("tvshow.nfo")) {
            show.title = tag(&xml, "title").unwrap_or(show.title);
            show.year = tag(&xml, "year").and_then(|y| y.parse().ok()).or(show.year);
            show.plot = tag(&xml, "plot");
            show.genres = tags(&xml, "genre");
            show.content_rating = tag(&xml, "mpaa");
        }
        show.poster = rel(&show_folder, image(&show_dir, &["poster".into(), "folder".into(), "cover".into()]));
        show.backdrop = rel(&show_folder, image(&show_dir, &["fanart".into(), "backdrop".into(), "background".into()]));
        // Episode title: text after the marker, or the .nfo.
        let after = words_of(&stem[at..]).split_once(' ').map(|(_, t)| t.trim_start_matches(['-', ' ']).to_owned()).unwrap_or_default();
        let (ep_title, _) = movie_name(&after);
        let mut meta = VideoMeta {
            kind: "episode",
            title: if ep_title.is_empty() { format!("Episode {episode}") } else { ep_title },
            season: Some(season),
            episode: Some(episode),
            episode_end: last,
            content_rating: show.content_rating.clone(),
            genres: show.genres.clone(),
            year: show.year,
            ..VideoMeta::default()
        };
        if let Some(xml) = read_nfo(&dir.join(format!("{stem}.nfo"))) {
            meta.title = tag(&xml, "title").unwrap_or(meta.title);
            meta.plot = tag(&xml, "plot");
            meta.season = tag(&xml, "season").and_then(|s| s.parse().ok()).or(meta.season);
            meta.episode = tag(&xml, "episode").and_then(|s| s.parse().ok()).or(meta.episode);
            meta.director = tag(&xml, "director");
            meta.year = tag(&xml, "aired").or_else(|| tag(&xml, "premiered")).and_then(|d| d.get(..4).and_then(|y| y.parse().ok())).or(meta.year);
        }
        meta.poster = rel(&parent_rel, image(&dir, &[format!("{stem}-thumb"), stem.clone()]));
        meta.sort_title = format!("{} {:04} {:04}", show.title.to_lowercase(), meta.season.unwrap_or(0), meta.episode.unwrap_or(0));
        meta.min_age = meta.content_rating.as_deref().and_then(min_age);
        meta.show = Some(show);
        return meta;
    }

    let (mut title, mut year) = movie_name(&stem);
    // "Title (2019)/movie.mkv": a generic file name takes the folder's name.
    if matches!(title.to_lowercase().as_str(), "movie" | "film" | "video") && let Some(folder) = parts.last() {
        (title, year) = movie_name(folder);
    }
    let mut meta = VideoMeta { kind: "movie", title, year, ..VideoMeta::default() };
    let nfo = read_nfo(&dir.join(format!("{stem}.nfo"))).or_else(|| read_nfo(&dir.join("movie.nfo")));
    if let Some(xml) = nfo {
        meta.title = tag(&xml, "title").unwrap_or(meta.title);
        meta.year = tag(&xml, "year").and_then(|y| y.parse().ok()).or_else(|| tag(&xml, "premiered").and_then(|d| d.get(..4).and_then(|y| y.parse().ok()))).or(meta.year);
        meta.plot = tag(&xml, "plot").or_else(|| tag(&xml, "outline"));
        meta.tagline = tag(&xml, "tagline");
        meta.genres = tags(&xml, "genre");
        meta.content_rating = tag(&xml, "mpaa");
        meta.director = tag(&xml, "director");
        meta.studio = tag(&xml, "studio");
        // <set><name>X</name></set> or the older <set>X</set>.
        meta.collection = xml.find("<set").and_then(|s| tag(&xml[s..], "name")).or_else(|| tag(&xml, "set"));
        let actors = xml.split("<actor").skip(1).filter_map(|a| tag(a, "name")).take(20).collect();
        meta.cast = actors;
        if let Some(sort) = tag(&xml, "sorttitle") {
            meta.sort_title = sort.to_lowercase();
        }
    }
    if meta.sort_title.is_empty() {
        let t = meta.title.to_lowercase();
        meta.sort_title = t.strip_prefix("the ").or_else(|| t.strip_prefix("a ")).unwrap_or(&t).to_owned();
    }
    // Folder images only belong to this movie when it has its own folder.
    let own_folder = !parts.is_empty();
    let mut poster_names = vec![format!("{stem}-poster"), stem.clone()];
    let mut backdrop_names = vec![format!("{stem}-fanart"), format!("{stem}-backdrop")];
    if own_folder {
        poster_names.extend(["poster".into(), "folder".into(), "cover".into()]);
        backdrop_names.extend(["fanart".into(), "backdrop".into(), "background".into()]);
    }
    meta.poster = rel(&parent_rel, image(&dir, &poster_names));
    meta.backdrop = rel(&parent_rel, image(&dir, &backdrop_names));
    meta.min_age = meta.content_rating.as_deref().and_then(min_age);
    meta
}

/// Seconds per Chromaprint item (4096 / 3 samples at 11,025 Hz).
pub const FP_STEP: f64 = 4096.0 / 3.0 / 11025.0;

/// Finds the longest stretch two episodes share near their start, such as an
/// opening theme. Fingerprints are raw Chromaprint values. Returns the
/// (start, end) in seconds within each episode, or `None` below `min_secs`.
#[allow(clippy::needless_range_loop)]
pub fn shared_segment(a: &[u32], b: &[u32], min_secs: f64) -> Option<((f64, f64), (f64, f64))> {
    const MAX_BITS: u32 = 6;
    let min_items = (min_secs / FP_STEP) as usize;
    let mut best: Option<(usize, usize, usize)> = None; // (start in a, start in b, length)
    let max_shift = a.len().max(b.len()) as isize;
    for shift in -max_shift..=max_shift {
        // Compare a[i] with b[i + shift].
        let (mut run, mut gap) = (0usize, 0usize);
        let mut run_start = 0usize;
        let from = 0isize.max(-shift) as usize;
        let to = (a.len() as isize).min(b.len() as isize - shift).max(0) as usize;
        for i in from..to {
            let j = (i as isize + shift) as usize;
            if (a[i] ^ b[j]).count_ones() <= MAX_BITS {
                if run == 0 {
                    run_start = i;
                }
                run += 1 + gap;
                gap = 0;
            } else if run > 0 {
                // Tolerate short glitches (about half a second).
                gap += 1;
                if gap > 4 {
                    if best.is_none_or(|(_, _, l)| run > l) {
                        best = Some((run_start, (run_start as isize + shift) as usize, run));
                    }
                    run = 0;
                    gap = 0;
                }
            }
        }
        if run > 0 && best.is_none_or(|(_, _, l)| run > l) {
            best = Some((run_start, (run_start as isize + shift) as usize, run));
        }
    }
    let (sa, sb, len) = best?;
    if len < min_items {
        return None;
    }
    let secs = |i: usize| i as f64 * FP_STEP;
    Some(((secs(sa), secs(sa + len)), (secs(sb), secs(sb + len))))
}

/// Parses raw Chromaprint output (little-endian u32 values).
pub fn parse_fingerprint(bytes: &[u8]) -> Vec<u32> {
    bytes.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_files() {
        assert_eq!(movie_name("The.Matrix.1999.1080p.BluRay.x264"), ("The Matrix".into(), Some(1999)));
        assert_eq!(movie_name("Blade Runner 2049 (2017) [2160p]"), ("Blade Runner 2049".into(), Some(2017)));
        assert_eq!(movie_name("1917"), ("1917".into(), None));
        assert_eq!(movie_name("Amélie_2001_DVDRip"), ("Amélie".into(), Some(2001)));
        assert_eq!(episode_marker("Show.Name.S02E05.720p"), Some((2, 5, None, 10)));
        assert_eq!(episode_marker("show - s1e12-e13 - Finale"), Some((1, 12, Some(13), 7)));
        assert_eq!(episode_marker("Show 3x07 Title"), Some((3, 7, None, 5)));
        assert_eq!(episode_marker("Mission 1x Impossible"), None);
        assert_eq!(episode_marker("Blade Runner 2049"), None);
        assert_eq!(min_age("PG-13"), Some(13));
        assert_eq!(min_age("Rated R"), Some(17));
        assert_eq!(min_age("DE:FSK 12"), Some(12));
        assert_eq!(min_age("TV-MA"), Some(17));
        assert_eq!(min_age("Not Rated"), None);
    }

    #[test]
    fn folders_nfo_and_artwork() {
        let root = std::env::temp_dir().join(format!("feather-video-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("Dark Waters (2021)/Season 1")).unwrap();
        fs::create_dir_all(root.join("Arrival (2016)")).unwrap();
        fs::write(root.join("Dark Waters (2021)/tvshow.nfo"), "<tvshow><title>Dark Waters</title><genre>Drama</genre><genre>Mystery</genre><mpaa>TV-14</mpaa></tvshow>").unwrap();
        fs::write(root.join("Dark Waters (2021)/poster.jpg"), b"x").unwrap();
        fs::write(root.join("Dark Waters (2021)/Season 1/Dark.Waters.S01E02.The.Lighthouse.mkv"), b"x").unwrap();
        fs::write(root.join("Arrival (2016)/movie.mkv"), b"x").unwrap();
        fs::write(root.join("Arrival (2016)/fanart.jpg"), b"x").unwrap();
        fs::write(
            root.join("Arrival (2016)/movie.nfo"),
            "<movie><title>Arrival</title><year>2016</year><plot><![CDATA[A linguist &amp; first contact.]]></plot><genre>Sci-Fi</genre>\
             <mpaa>Rated PG-13</mpaa><set><name>Villeneuve</name></set><actor><name>Amy Adams</name></actor><actor><name>Jeremy Renner</name></actor></movie>",
        )
        .unwrap();
        let ep = analyse(&root, "Dark Waters (2021)/Season 1/Dark.Waters.S01E02.The.Lighthouse.mkv");
        assert_eq!((ep.kind, ep.season, ep.episode), ("episode", Some(1), Some(2)));
        assert_eq!(ep.title, "The Lighthouse");
        let show = ep.show.unwrap();
        assert_eq!((show.folder.as_str(), show.title.as_str(), show.year), ("Dark Waters (2021)", "Dark Waters", Some(2021)));
        assert_eq!(show.genres, ["Drama", "Mystery"]);
        assert_eq!(show.poster.as_deref(), Some("Dark Waters (2021)/poster.jpg"));
        assert_eq!(ep.min_age, Some(14));
        let movie = analyse(&root, "Arrival (2016)/movie.mkv");
        assert_eq!((movie.kind, movie.title.as_str(), movie.year), ("movie", "Arrival", Some(2016)));
        assert_eq!(movie.plot.as_deref(), Some("A linguist & first contact."));
        assert_eq!(movie.collection.as_deref(), Some("Villeneuve"));
        assert_eq!(movie.cast, ["Amy Adams", "Jeremy Renner"]);
        assert_eq!(movie.backdrop.as_deref(), Some("Arrival (2016)/fanart.jpg"));
        assert_eq!(movie.min_age, Some(13));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn intro_matching_finds_the_shared_theme() {
        // Deterministic pseudo-random "audio" so unrelated parts never match.
        let mut seed = 0x1234_5678u32;
        let mut noise = |n: usize| -> Vec<u32> {
            (0..n)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    seed
                })
                .collect()
        };
        let theme = noise(400); // about 50 seconds
        let mut a = noise(240); // theme starts ~30 s into episode A
        a.extend(&theme);
        a.extend(noise(800));
        let mut b = noise(40); // and ~5 s into episode B
        b.extend(theme.iter().map(|v| v ^ 0b101)); // slightly different encode
        b.extend(noise(900));
        let ((a0, a1), (b0, b1)) = shared_segment(&a, &b, 15.0).unwrap();
        assert!((a0 - 240.0 * FP_STEP).abs() < 0.5 && (a1 - 640.0 * FP_STEP).abs() < 0.5, "{a0} {a1}");
        assert!((b0 - 40.0 * FP_STEP).abs() < 0.5 && (b1 - 440.0 * FP_STEP).abs() < 0.5, "{b0} {b1}");
        assert!(shared_segment(&noise(500), &noise(500), 15.0).is_none());
    }
}
