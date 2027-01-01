use std::collections::HashMap;
use std::io::Read;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use pet_win32::audio::MediaTrackInfo;

const LRCLIB_USER_AGENT: &str = "NoctisDesktopPet/1.2 (+https://github.com/NaufalSaputraa/Noctis)";
const MAX_LRCLIB_BYTES: u64 = 256 * 1024;
const MAX_CACHE_ENTRIES: usize = 32;
const MAX_BUBBLE_CHARS: usize = 54;

#[derive(Debug, Clone, PartialEq)]
pub struct LrcLine {
    pub time_secs: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LyricDisplay {
    None,
    SyncedLine(String),
    TrackBanner(String),
}

enum LyricsEntry {
    Loading,
    Synced(Vec<LrcLine>),
    Fallback(String),
}

pub struct LyricsManager {
    cache: HashMap<String, LyricsEntry>,
    order: Vec<String>,
    tx: mpsc::Sender<(String, LyricsEntry)>,
    rx: mpsc::Receiver<(String, LyricsEntry)>,
}

impl Default for LyricsManager {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            cache: HashMap::new(),
            order: Vec::new(),
            tx,
            rx,
        }
    }
}

impl LyricsManager {
    pub fn poll_and_lookup(&mut self, track: &MediaTrackInfo, pos_secs: f64) -> LyricDisplay {
        while let Ok((key, entry)) = self.rx.try_recv() {
            self.insert_cache(key, entry);
        }

        let (title, artist) = clean_track_query(&track.title, &track.artist);
        if title.is_empty() {
            return LyricDisplay::None;
        }
        let key = format!(
            "{}::{}",
            artist.to_ascii_lowercase(),
            title.to_ascii_lowercase()
        );

        if let Some(entry) = self.cache.get(&key) {
            return match entry {
                LyricsEntry::Loading => LyricDisplay::None,
                LyricsEntry::Synced(lines) => match active_lyric_line(lines, pos_secs) {
                    Some(text) => LyricDisplay::SyncedLine(text.to_string()),
                    None => LyricDisplay::None,
                },
                LyricsEntry::Fallback(banner) => LyricDisplay::TrackBanner(banner.clone()),
            };
        }

        self.insert_cache(key.clone(), LyricsEntry::Loading);

        let tx = self.tx.clone();
        let album = track.album.trim().to_string();
        let duration_secs = track.duration_secs;
        let _ = thread::Builder::new()
            .name("pet-lyrics-fetch".to_string())
            .spawn(move || {
                let entry = fetch_lyrics_entry(&title, &artist, &album, duration_secs);
                let _ = tx.send((key, entry));
            });

        LyricDisplay::None
    }

    fn insert_cache(&mut self, key: String, entry: LyricsEntry) {
        if !self.cache.contains_key(&key) {
            if self.order.len() >= MAX_CACHE_ENTRIES {
                if let Some(oldest) = self.order.first().cloned() {
                    self.order.remove(0);
                    self.cache.remove(&oldest);
                }
            }
            self.order.push(key.clone());
        }
        self.cache.insert(key, entry);
    }
}

pub fn clean_track_query(title: &str, artist: &str) -> (String, String) {
    let mut clean_artist = artist.trim().to_string();
    if let Some(stripped) = clean_artist.strip_suffix(" - Topic") {
        clean_artist = stripped.trim().to_string();
    }

    let mut clean_title = strip_noise_brackets(title.trim());

    if clean_artist.is_empty() {
        if let Some((left, right)) = clean_title.split_once(" - ") {
            let a = left.trim();
            let t = right.trim();
            if !a.is_empty() && !t.is_empty() {
                clean_artist = a.to_string();
                clean_title = t.to_string();
            }
        }
    }

    (clean_title, clean_artist)
}

fn strip_noise_brackets(input: &str) -> String {
    let mut out = input.to_string();
    for pat in [
        "(Official Video)",
        "(Official Music Video)",
        "(Official Audio)",
        "(Official Lyric Video)",
        "(Lyrics)",
        "(Lyric Video)",
        "(Visualizer)",
        "(Audio)",
        "[MV]",
        "[Official MV]",
        "[Official Video]",
        "[Official Music Video]",
        "[Lyrics]",
        "[Audio]",
    ] {
        out = remove_case_insensitive(&out, pat);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn remove_case_insensitive(haystack: &str, needle: &str) -> String {
    let lower_h = haystack.to_ascii_lowercase();
    let lower_n = needle.to_ascii_lowercase();
    if let Some(pos) = lower_h.find(&lower_n) {
        let mut res = String::with_capacity(haystack.len());
        res.push_str(&haystack[..pos]);
        res.push_str(&haystack[pos + needle.len()..]);
        res
    } else {
        haystack.to_string()
    }
}

pub fn parse_lrc(raw: &str) -> Vec<LrcLine> {
    let mut out = Vec::new();
    for raw_line in raw.lines() {
        let mut rest = raw_line.trim();
        let mut times = Vec::new();
        while rest.starts_with('[') {
            let Some(close) = rest.find(']') else {
                break;
            };
            let tag = &rest[1..close];
            if let Some(secs) = parse_lrc_timestamp(tag) {
                times.push(secs);
                rest = rest[close + 1..].trim_start();
            } else {
                // Non-timestamp metadata tag (e.g. [ar:], [ti:], [al:]).
                times.clear();
                break;
            }
        }
        if times.is_empty() {
            continue;
        }
        let text = rest.trim().to_string();
        for t in times {
            out.push(LrcLine {
                time_secs: t,
                text: text.clone(),
            });
        }
    }
    out.sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
    out
}

fn parse_lrc_timestamp(tag: &str) -> Option<f64> {
    let (mm_str, ss_str) = tag.split_once(':')?;
    let mins: f64 = mm_str.trim().parse().ok()?;
    let secs: f64 = ss_str.trim().parse().ok()?;
    if !(0.0..600.0).contains(&mins) || !(0.0..60.0).contains(&secs) {
        return None;
    }
    Some(mins * 60.0 + secs)
}

pub fn active_lyric_line(lines: &[LrcLine], pos_secs: f64) -> Option<&str> {
    let target = pos_secs + 0.15;
    let idx = lines.partition_point(|l| l.time_secs <= target);
    let line = idx.checked_sub(1).and_then(|i| lines.get(i))?;
    if line.text.trim().is_empty() {
        None
    } else {
        Some(line.text.trim())
    }
}

pub fn format_lyric_bubble(text: &str) -> String {
    let trimmed = text.trim();
    let mut chars = trimmed.chars();
    let prefix: String = chars.by_ref().take(MAX_BUBBLE_CHARS).collect();
    if chars.next().is_some() {
        format!("♪ {}…", prefix.trim_end())
    } else {
        format!("♪ {prefix}")
    }
}

fn make_fallback_banner(title: &str, artist: &str) -> String {
    if artist.is_empty() {
        title.to_string()
    } else {
        format!("{title} — {artist}")
    }
}

fn fetch_lyrics_entry(title: &str, artist: &str, album: &str, duration_secs: f64) -> LyricsEntry {
    let fallback = LyricsEntry::Fallback(make_fallback_banner(title, artist));
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(5))
        .build();

    if let Some(lines) = fetch_lrclib_get(&agent, title, artist, album, duration_secs) {
        return LyricsEntry::Synced(lines);
    }
    if let Some(lines) = fetch_lrclib_search(&agent, title, artist) {
        return LyricsEntry::Synced(lines);
    }
    fallback
}

fn fetch_lrclib_get(
    agent: &ureq::Agent,
    title: &str,
    artist: &str,
    album: &str,
    duration_secs: f64,
) -> Option<Vec<LrcLine>> {
    let mut req = agent
        .get("https://lrclib.net/api/get")
        .set("User-Agent", LRCLIB_USER_AGENT)
        .query("track_name", title)
        .query("artist_name", artist);
    if !album.is_empty() {
        req = req.query("album_name", album);
    }
    if duration_secs > 1.0 && duration_secs.is_finite() {
        req = req.query("duration", &format!("{}", duration_secs.round() as i64));
    }
    let json = read_json_bounded(req.call().ok()?)?;
    let synced = json.get("syncedLyrics")?.as_str()?;
    let lines = parse_lrc(synced);
    (!lines.is_empty()).then_some(lines)
}

fn fetch_lrclib_search(agent: &ureq::Agent, title: &str, artist: &str) -> Option<Vec<LrcLine>> {
    let q = if artist.is_empty() {
        title.to_string()
    } else {
        format!("{artist} {title}")
    };
    let resp = agent
        .get("https://lrclib.net/api/search")
        .set("User-Agent", LRCLIB_USER_AGENT)
        .query("q", &q)
        .call()
        .ok()?;
    let json = read_json_bounded(resp)?;
    let arr = json.as_array()?;
    for item in arr {
        if let Some(synced) = item.get("syncedLyrics").and_then(|v| v.as_str()) {
            let lines = parse_lrc(synced);
            if !lines.is_empty() {
                return Some(lines);
            }
        }
    }
    None
}

fn read_json_bounded(resp: ureq::Response) -> Option<serde_json::Value> {
    if resp.status() != 200 {
        return None;
    }
    let mut buf = Vec::new();
    resp.into_reader()
        .take(MAX_LRCLIB_BYTES)
        .read_to_end(&mut buf)
        .ok()?;
    serde_json::from_slice(&buf).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_lrc_handles_standard_and_multi_timestamps() {
        let raw = "\
[ar:IVE]
[ti:LOVE DIVE]
[00:10.50]Ooh yeah
[00:15.00][00:45.25]Narcissistic, my god I love it
[00:20.00]
";
        let lines = parse_lrc(raw);
        assert_eq!(lines.len(), 4);
        assert!((lines[0].time_secs - 10.5).abs() < 0.01);
        assert_eq!(lines[0].text, "Ooh yeah");
        assert!((lines[1].time_secs - 15.0).abs() < 0.01);
        assert_eq!(lines[1].text, "Narcissistic, my god I love it");
        assert!((lines[2].time_secs - 20.0).abs() < 0.01);
        assert_eq!(lines[2].text, "");
        assert!((lines[3].time_secs - 45.25).abs() < 0.01);
    }

    #[test]
    fn active_lyric_line_tracks_playback_position() {
        let lines = parse_lrc("[00:10.00]First\n[00:14.00]\n[00:18.00]Second\n");
        assert_eq!(active_lyric_line(&lines, 5.0), None);
        assert_eq!(active_lyric_line(&lines, 10.0), Some("First"));
        assert_eq!(active_lyric_line(&lines, 12.5), Some("First"));
        assert_eq!(active_lyric_line(&lines, 14.5), None);
        assert_eq!(active_lyric_line(&lines, 17.9), Some("Second"));
    }

    #[test]
    fn clean_track_query_strips_youtube_suffixes_and_splits_artist_title() {
        let (t, a) = clean_track_query("IVE - LOVE DIVE (Official Music Video) [MV]", "");
        assert_eq!(a, "IVE");
        assert_eq!(t, "LOVE DIVE");

        let (t2, a2) = clean_track_query("After LIKE (Official Audio)", "IVE - Topic");
        assert_eq!(a2, "IVE");
        assert_eq!(t2, "After LIKE");
    }
}
