//! The host's log file: a size-capped writer that keeps one previous file,
//! and a reader for the end of the log (see [`crate::logfile`]).

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use crate::logfile::{LOG_FILE, MAX_LOG_BYTES};

/// Appends lines to `<dir>/ferrybeam.log`. When the file would grow past
/// `max_bytes` it becomes `ferrybeam.log.1` (replacing the previous one)
/// and a new file is started. Write errors are ignored: the log must never
/// break the application.
#[derive(Debug)]
pub struct LogFile {
    path: PathBuf,
    file: Option<File>,
    size: u64,
    max_bytes: u64,
}

impl LogFile {
    /// Opens (creating `dir` if needed) for appending, with [`MAX_LOG_BYTES`].
    pub fn open(dir: &Path) -> io::Result<Self> {
        Self::with_limit(dir, MAX_LOG_BYTES)
    }

    /// Like [`LogFile::open`] with another size limit (tests).
    pub fn with_limit(dir: &Path, max_bytes: u64) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(LOG_FILE);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let size = file.metadata()?.len();
        Ok(Self {
            path,
            file: Some(file),
            size,
            max_bytes,
        })
    }

    /// Appends `line` and a newline.
    pub fn write_line(&mut self, line: &str) {
        let len = line.len() as u64 + 1;
        if self.size > 0 && self.size + len > self.max_bytes {
            self.rotate();
        }
        let Some(file) = self.file.as_mut() else {
            return;
        };
        let mut buf = Vec::with_capacity(line.len() + 1);
        buf.extend_from_slice(line.as_bytes());
        buf.push(b'\n');
        if file.write_all(&buf).is_ok() {
            self.size += len;
        }
    }

    fn rotate(&mut self) {
        // Closed first: Windows does not rename a file that is open.
        self.file = None;
        let _ = fs::rename(&self.path, previous(&self.path));
        self.file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&self.path)
            .ok();
        self.size = 0;
    }
}

fn previous(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".1");
    PathBuf::from(name)
}

/// The last `max_bytes` (at most) of the log in `dir`, previous file first,
/// starting at a line boundary. Empty when there is no log.
pub fn read_tail(dir: &Path, max_bytes: u64) -> String {
    let current = dir.join(LOG_FILE);
    let mut out = Vec::new();
    let current_len = fs::metadata(&current).map_or(0, |m| m.len());
    if current_len < max_bytes {
        tail(&previous(&current), max_bytes - current_len, &mut out);
    }
    tail(&current, max_bytes, &mut out);
    let mut start = 0;
    if out.len() as u64 >= max_bytes || current_len >= max_bytes {
        // The first line was probably cut.
        if let Some(nl) = out.iter().position(|c| *c == b'\n') {
            start = nl + 1;
        }
    }
    String::from_utf8_lossy(&out[start..]).into_owned()
}

fn tail(path: &Path, max_bytes: u64, out: &mut Vec<u8>) {
    let Ok(mut f) = File::open(path) else {
        return;
    };
    let len = f.metadata().map_or(0, |m| m.len());
    let from = len.saturating_sub(max_bytes);
    if f.seek(SeekFrom::Start(from)).is_ok() {
        let _ = f.take(max_bytes).read_to_end(out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_keeps_one_previous_file() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("logs");
        let mut log = LogFile::with_limit(&logs, 100).unwrap();
        // 16 bytes per line: 6 lines fit, the 7th starts a new file.
        for i in 0..14 {
            log.write_line(&format!("line {i:02} ......."));
        }
        let read = |name: &str| fs::read_to_string(logs.join(name)).unwrap();
        assert_eq!(read(LOG_FILE), "line 12 .......\nline 13 .......\n");
        assert_eq!(read("ferrybeam.log.1").lines().count(), 6);
        assert!(read("ferrybeam.log.1").starts_with("line 06"));
        assert_eq!(fs::read_dir(&logs).unwrap().count(), 2);

        // Reopening continues the size count.
        drop(log);
        let mut log = LogFile::with_limit(&logs, 100).unwrap();
        for i in 14..18 {
            log.write_line(&format!("line {i:02} ......."));
        }
        assert_eq!(read(LOG_FILE).lines().count(), 6);
        log.write_line("line 18 .......");
        assert_eq!(read(LOG_FILE), "line 18 .......\n");
        assert!(read("ferrybeam.log.1").starts_with("line 12"));

        // The tail spans both files, oldest first, whole lines only.
        let all = read_tail(&logs, 1000);
        assert!(all.starts_with("line 12") && all.ends_with("line 18 .......\n"));
        assert_eq!(all.lines().count(), 7);
        // 40 bytes: 24 of the previous file, cut to whole lines.
        assert_eq!(read_tail(&logs, 40), "line 17 .......\nline 18 .......\n");
        assert_eq!(read_tail(&dir.path().join("none"), 1000), "");
    }
}
