//! HLS streaming for videos browsers cannot play directly.
//!
//! The playlist lists every 6-second segment of the whole video up front
//! (video on demand), so players can seek anywhere. FFmpeg makes segments on
//! demand: asking for one far from where it is working restarts it there.
//! Key frames are forced every 6 s so segments line up exactly. A proven
//! hardware encoder is used when available. Idle sessions are cleaned up.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    time::{Duration, Instant},
};

use rand_core::{OsRng, RngCore};
use tokio::process::{Child, Command};

use super::hw::{self, Api};

pub const SEGMENT: f64 = 6.0;
const IDLE: Duration = Duration::from_secs(90);

#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    pub audio: usize,
    /// Output height (e.g. 1080, 720, 480); 0 keeps the source size up to 2160.
    pub height: u32,
    /// Index among the file's subtitle streams to burn in (picture subtitles).
    pub burn: Option<usize>,
}

pub struct Session {
    pub user: i64,
    pub source: PathBuf,
    pub dir: PathBuf,
    pub duration: f64,
    pub params: Params,
    pub hw: Option<Api>,
    child: Option<Child>,
    /// Segment FFmpeg started from.
    start: u64,
    last: Instant,
    _slot: Option<tokio::sync::OwnedSemaphorePermit>,
}

#[derive(Default)]
pub struct Sessions(Mutex<HashMap<String, Session>>);

fn id() -> String {
    let mut raw = [0u8; 12];
    OsRng.fill_bytes(&mut raw);
    hex::encode(raw)
}

pub fn segment_count(duration: f64) -> u64 {
    (duration / SEGMENT).ceil().max(1.0) as u64
}

/// The VOD playlist: every segment of the video, with its length.
pub fn playlist(duration: f64) -> String {
    let n = segment_count(duration);
    let mut out = format!("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{}\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n", SEGMENT as u64);
    for i in 0..n {
        let len = if i + 1 == n { duration - i as f64 * SEGMENT } else { SEGMENT };
        out.push_str(&format!("#EXTINF:{:.3},\n{i}.ts\n", len.max(0.1)));
    }
    out.push_str("#EXT-X-ENDLIST\n");
    out
}

impl Sessions {
    pub fn create(&self, base: &Path, user: i64, source: PathBuf, duration: f64, params: Params, hw: Option<Api>) -> std::io::Result<String> {
        let id = id();
        let dir = base.join(&id);
        std::fs::create_dir_all(&dir)?;
        let session = Session { user, source, dir, duration, params, hw, child: None, start: 0, last: Instant::now(), _slot: None };
        self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), session);
        Ok(id)
    }

    pub fn duration(&self, id: &str, user: i64) -> Option<f64> {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let s = map.get_mut(id).filter(|s| s.user == user)?;
        s.last = Instant::now();
        Some(s.duration)
    }

    pub fn stop(&self, id: &str, user: i64) {
        let removed = {
            let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if map.get(id).is_some_and(|s| s.user == user) { map.remove(id) } else { None }
        };
        if let Some(mut s) = removed {
            if let Some(c) = s.child.as_mut() {
                let _ = c.start_kill();
            }
            let _ = std::fs::remove_dir_all(&s.dir);
        }
    }

    /// Stops sessions nobody asked for in a while.
    pub fn reap(&self) {
        let stale: Vec<Session> = {
            let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
            let ids: Vec<String> = map.iter().filter(|(_, s)| s.last.elapsed() > IDLE).map(|(k, _)| k.clone()).collect();
            ids.into_iter().filter_map(|k| map.remove(&k)).collect()
        };
        for mut s in stale {
            if let Some(c) = s.child.as_mut() {
                let _ = c.start_kill();
            }
            let _ = std::fs::remove_dir_all(&s.dir);
        }
    }

    /// Returns the path of segment `n` once it exists, (re)starting FFmpeg
    /// when the segment is not on its way.
    pub async fn segment(&self, id: &str, user: i64, n: u64, slots: &std::sync::Arc<tokio::sync::Semaphore>) -> Result<PathBuf, String> {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let (file, restart) = {
                let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
                let s = map.get_mut(id).filter(|s| s.user == user).ok_or("this stream has ended")?;
                s.last = Instant::now();
                if n >= segment_count(s.duration) {
                    return Err("past the end of the video".into());
                }
                let file = s.dir.join(format!("{n}.ts"));
                if file.exists() {
                    return Ok(file);
                }
                let running = s.child.as_mut().is_some_and(|c| c.try_wait().ok().flatten().is_none());
                // Close ahead of FFmpeg: wait. Behind it or far ahead: restart there.
                let produced = std::fs::read_dir(&s.dir).map(|d| d.count() as u64).unwrap_or(0);
                let near = running && n >= s.start && n <= s.start + produced + 4;
                (file, !near)
            };
            if restart {
                self.start_at(id, user, n, slots)?;
            }
            if file.exists() {
                return Ok(file);
            }
            if Instant::now() > deadline {
                return Err("the server is taking too long to convert this video".into());
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }

    fn start_at(&self, id: &str, user: i64, n: u64, slots: &std::sync::Arc<tokio::sync::Semaphore>) -> Result<(), String> {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let s = map.get_mut(id).filter(|s| s.user == user).ok_or("this stream has ended")?;
        if let Some(c) = s.child.as_mut() {
            let _ = c.start_kill();
        }
        if s._slot.is_none() {
            s._slot = Some(slots.clone().try_acquire_owned().map_err(|_| "all conversion slots are busy; try again shortly")?);
        }
        let mut cmd = command(&s.source, &s.dir, n, &s.params, s.hw);
        let child = cmd.spawn().map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { "FFmpeg is not installed".to_owned() } else { e.to_string() })?;
        s.child = Some(child);
        s.start = n;
        Ok(())
    }
}

/// The FFmpeg command that writes segments `n…` into `dir`.
pub fn command(source: &Path, dir: &Path, n: u64, p: &Params, hw: Option<Api>) -> Command {
    let at = n as f64 * SEGMENT;
    // Burning in picture subtitles needs software overlay.
    let hw = if p.burn.is_some() { None } else { hw };
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]);
    if let Some(api) = hw {
        cmd.args(hw::input_args(api));
    }
    cmd.args(["-ss", &format!("{at:.3}"), "-i"]).arg(source);
    let height = if p.height == 0 { 2160 } else { p.height };
    let scale = format!("scale=-2:'min({height},ih)'");
    match p.burn {
        Some(sub) => {
            cmd.args(["-filter_complex", &format!("[0:v:0][0:s:{sub}]overlay,{scale},format=yuv420p[v]"), "-map", "[v]"]);
            cmd.args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "22"]);
        }
        None => {
            cmd.args(["-map", "0:v:0"]);
            match hw {
                Some(api) => {
                    cmd.args(hw::encode_args(api, &scale));
                }
                None => {
                    cmd.args(["-vf", &format!("{scale},format=yuv420p"), "-c:v", "libx264", "-preset", "veryfast", "-crf", "22"]);
                }
            }
        }
    }
    cmd.args(["-map", &format!("0:a:{}?", p.audio), "-c:a", "aac", "-b:a", "192k", "-ac", "2"]);
    cmd.args(["-force_key_frames", &format!("expr:gte(t,n_forced*{SEGMENT})"), "-sc_threshold", "0"]);
    cmd.args(["-f", "hls", "-hls_time", &format!("{SEGMENT}"), "-hls_playlist_type", "event", "-hls_segment_type", "mpegts", "-hls_flags", "temp_file"])
        .args(["-start_number", &n.to_string(), "-output_ts_offset", &format!("{at:.3}"), "-hls_segment_filename"])
        .arg(dir.join("%d.ts"))
        .arg(dir.join("ffmpeg.m3u8"));
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_covers_the_whole_video() {
        let p = playlist(20.0);
        assert!(p.contains("#EXT-X-PLAYLIST-TYPE:VOD"));
        assert_eq!(p.matches(".ts").count(), 4);
        assert!(p.contains("#EXTINF:2.000,\n3.ts"));
        assert!(p.ends_with("#EXT-X-ENDLIST\n"));
        let cmd = command(Path::new("/m/a.mkv"), Path::new("/tmp/s"), 10, &Params { audio: 1, height: 720, burn: None }, None);
        let args: Vec<String> = cmd.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let joined = args.join(" ");
        assert!(joined.contains("-ss 60.000 -i /m/a.mkv"), "{joined}");
        assert!(joined.contains("-map 0:a:1?") && joined.contains("-start_number 10") && joined.contains("-output_ts_offset 60.000"), "{joined}");
        assert!(joined.contains("scale=-2:'min(720,ih)'"), "{joined}");
    }
}
