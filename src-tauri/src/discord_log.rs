use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(250);

/// `%APPDATA%` folders of the stable, PTB and Canary clients.
const CLIENT_DIRS: [&str; 3] = ["discord", "discordptb", "discordcanary"];

/// Follows `renderer_js.log` of every Discord client from the moment it is created.
pub struct LogReader {
    files: Vec<LogFile>,
}

struct LogFile {
    path: PathBuf,
    pos: u64,
    /// Bytes after the last line break. Kept undecoded, because a read can end in the
    /// middle of a multi-byte character.
    pending: Vec<u8>,
}

impl LogReader {
    /// Starts at the current end of each log; create it *before* the event to watch for.
    pub fn from_end() -> Self {
        let base = PathBuf::from(std::env::var("APPDATA").unwrap_or_else(|_| ".".into()));
        Self::at_end_of(CLIENT_DIRS.map(|dir| base.join(dir).join("logs").join("renderer_js.log")))
    }

    fn at_end_of(paths: impl IntoIterator<Item = PathBuf>) -> Self {
        let files = paths
            .into_iter()
            .map(|path| LogFile {
                pos: std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
                path,
                pending: Vec::new(),
            })
            .collect();
        Self { files }
    }

    /// Lines completed since the last call.
    fn read_lines(&mut self) -> Vec<String> {
        self.files.iter_mut().flat_map(LogFile::read_lines).collect()
    }
}

impl LogFile {
    fn read_lines(&mut self) -> Vec<String> {
        let Ok(mut file) = File::open(&self.path) else {
            return Vec::new();
        };
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        if len < self.pos {
            // Log was rotated.
            self.pos = 0;
            self.pending.clear();
        }
        if file.seek(SeekFrom::Start(self.pos)).is_err() {
            return Vec::new();
        }
        let mut buf = Vec::new();
        let Ok(read) = file.read_to_end(&mut buf) else {
            return Vec::new();
        };
        self.pos += read as u64;
        self.pending.extend_from_slice(&buf);

        let Some(end) = self.pending.iter().rposition(|&b| b == b'\n') else {
            return Vec::new();
        };
        let complete: Vec<u8> = self.pending.drain(..=end).collect();
        String::from_utf8_lossy(&complete).lines().map(str::to_owned).collect()
    }
}

/// What identifies one dummy in the log (spec §7).
pub struct Target {
    /// Full exe path, lowercase with forward slashes (Discord's `newPrimaryKey` form).
    path: String,
    /// `for game <DiscordID>` from the heartbeat line.
    heartbeat: String,
}

impl Target {
    pub fn new(exe: &std::path::Path, discord_id: &str) -> Self {
        Self {
            path: exe.to_string_lossy().to_lowercase().replace('\\', "/"),
            heartbeat: format!("for game {discord_id}"),
        }
    }
}

/// Blocks until every target shows up in the log, or until `grace` has passed since
/// the first `Running Games Changed` (non-primary games never log their path), or
/// until `timeout`. Returns whether Discord reacted at all.
pub fn wait_for_detection(mut log: LogReader, targets: &[Target], timeout: Duration, grace: Duration) -> bool {
    let started = Instant::now();
    let mut detected = vec![false; targets.len()];
    let mut changed_at: Option<Instant> = None;

    loop {
        for line in log.read_lines() {
            let line = line.to_lowercase();
            if changed_at.is_none() && line.contains("running games changed") {
                changed_at = Some(Instant::now());
            }
            for (i, target) in targets.iter().enumerate() {
                if !detected[i] && (line.contains(&target.path) || line.contains(&target.heartbeat)) {
                    detected[i] = true;
                }
            }
        }

        if detected.iter().all(|d| *d) {
            return true;
        }
        if changed_at.is_some_and(|t| t.elapsed() >= grace) {
            return true;
        }
        if started.elapsed() >= timeout {
            return changed_at.is_some() || detected.iter().any(|d| *d);
        }
        thread::sleep(POLL_INTERVAL);
    }
}

/// Detection state shown in the list (spec §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Detection {
    /// Discord has not reacted yet, or reacted without identifying the game.
    Pending,
    /// The dummy's path or Discord ID appeared in the log.
    Detected,
    /// No `Running Games Changed` within `NOT_DETECTED_AFTER` of starting.
    NotDetected,
}

const NOT_DETECTED_AFTER: Duration = Duration::from_secs(15);

struct Track {
    target: Target,
    started: Instant,
    changed: bool,
    detection: Detection,
}

struct TrackerState {
    log: LogReader,
    tracks: std::collections::HashMap<String, Track>,
}

/// Follows `renderer_js.log` for the whole session. The log format is not a public
/// contract: if nothing matches, games simply stay `Pending` and starting/stopping is
/// unaffected.
pub struct DetectionTracker {
    state: std::sync::Mutex<TrackerState>,
}

impl DetectionTracker {
    pub fn new() -> Self {
        Self {
            state: std::sync::Mutex::new(TrackerState {
                log: LogReader::from_end(),
                tracks: Default::default(),
            }),
        }
    }

    pub fn track(&self, id: &str, exe: &std::path::Path) {
        let mut state = self.state.lock().unwrap();
        state.tracks.insert(
            id.to_owned(),
            Track {
                target: Target::new(exe, id),
                started: Instant::now(),
                changed: false,
                detection: Detection::Pending,
            },
        );
    }

    pub fn untrack(&self, id: &str) {
        self.state.lock().unwrap().tracks.remove(id);
    }

    pub fn detection(&self, id: &str) -> Detection {
        self.state
            .lock()
            .unwrap()
            .tracks
            .get(id)
            .map_or(Detection::Pending, |t| t.detection)
    }

    /// Discord (re)started and will detect everything again.
    pub fn reset_all(&self) {
        let mut state = self.state.lock().unwrap();
        for track in state.tracks.values_mut() {
            track.started = Instant::now();
            track.changed = false;
            track.detection = Detection::Pending;
        }
    }

    pub fn poll(&self) {
        let mut guard = self.state.lock().unwrap();
        let state = &mut *guard;
        let lines = state.log.read_lines();
        for line in lines {
            let line = line.to_lowercase();
            let changed = line.contains("running games changed");
            for track in state.tracks.values_mut() {
                if line.contains(&track.target.path) || line.contains(&track.target.heartbeat) {
                    track.detection = Detection::Detected;
                } else if changed && track.started.elapsed() <= NOT_DETECTED_AFTER {
                    // Attribute the change only to games started just before it.
                    track.changed = true;
                    if track.detection == Detection::NotDetected {
                        track.detection = Detection::Pending;
                    }
                }
            }
        }
        for track in state.tracks.values_mut() {
            if track.detection == Detection::Pending && !track.changed && track.started.elapsed() > NOT_DETECTED_AFTER {
                track.detection = Detection::NotDetected;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn append(path: &std::path::Path, bytes: &[u8]) {
        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
        file.write_all(bytes).unwrap();
    }

    #[test]
    fn reads_new_lines_from_every_client() {
        let dir = std::env::temp_dir().join(format!("dip-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (stable, ptb) = (dir.join("stable.log"), dir.join("ptb.log"));
        append(&stable, b"old line\n");

        let mut log = LogReader::at_end_of([stable.clone(), ptb.clone()]);
        assert!(log.read_lines().is_empty());

        // A line split in the middle of a character arrives whole.
        let line = "c:/ゲーム/a.exe\n".as_bytes();
        append(&stable, &line[..5]);
        assert!(log.read_lines().is_empty());
        append(&stable, &line[5..]);
        append(&ptb, b"from ptb\r\n");
        assert_eq!(log.read_lines(), ["c:/ゲーム/a.exe", "from ptb"]);

        // Rotation: the file starts over.
        std::fs::write(&stable, b"new\n").unwrap();
        assert_eq!(log.read_lines(), ["new"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
