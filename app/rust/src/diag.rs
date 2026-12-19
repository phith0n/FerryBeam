//! Routes `tracing` output of the core and iroh to the `log` crate (which
//! flutter_rust_bridge sends to logcat on Android and stdout elsewhere) and
//! to the persistent log `<data_dir>/logs/ferrybeam.log` (rotated at 2 MB,
//! one previous file kept; see `ferrybeam_core::logfile`). Always on, in
//! every build: "连接诊断" in the advanced settings shows it.
//!
//! Every line is masked (`logfile::mask`: public addresses, ids) before it
//! goes anywhere; an identical warning is written at most once an hour. The filter is `info` for everything plus the core's
//! `QUIET_LOG_DIRECTIVES`; extra `target=level` directives such as
//! `iroh=debug` can be added at start-up (`--log=` launch option).

use std::{
    collections::HashMap,
    fmt::Write as _,
    path::{Path, PathBuf},
    sync::{Mutex, Once, OnceLock, RwLock},
    time::{Duration, Instant, SystemTime},
};

use ferrybeam_core::logfile::{self, LogFile};
use tracing::{field::Visit, subscriber::Interest, Event, Level, Metadata, Subscriber};
use tracing_subscriber::{layer::Context, prelude::*, Layer};

/// `(target prefix, most verbose level shown)`; longest prefix wins.
fn directives() -> &'static RwLock<Vec<(String, Level)>> {
    static DIRECTIVES: OnceLock<RwLock<Vec<(String, Level)>>> = OnceLock::new();
    DIRECTIVES.get_or_init(|| RwLock::new(parse(ferrybeam_core::QUIET_LOG_DIRECTIVES)))
}

/// The open log file and its folder.
fn sink() -> &'static Mutex<Option<(PathBuf, LogFile)>> {
    static SINK: Mutex<Option<(PathBuf, LogFile)>> = Mutex::new(None);
    &SINK
}

fn parse(spec: &str) -> Vec<(String, Level)> {
    spec.split(',')
        .filter_map(|d| {
            let (target, level) = d.trim().split_once('=')?;
            Some((target.trim().to_string(), level.trim().parse().ok()?))
        })
        .collect()
}

/// Adds `extra` directives (after the quiet defaults, so they can override
/// them) and writes the log to `<data_dir>/logs/`.
pub(crate) fn configure(extra: Option<&str>, data_dir: &str) {
    let mut list = parse(ferrybeam_core::QUIET_LOG_DIRECTIVES);
    if let Some(extra) = extra {
        list.extend(parse(extra));
    }
    if let Ok(mut d) = directives().write() {
        *d = list;
    }
    let dir = Path::new(data_dir).join(logfile::LOG_DIR);
    if let Ok(mut sink) = sink().lock() {
        if sink.as_ref().is_some_and(|(d, _)| *d == dir) {
            return;
        }
        *sink = LogFile::open(&dir).ok().map(|f| (dir, f));
    }
}

/// The last `max_bytes` of the log (both files), oldest line first.
pub(crate) fn read_log(max_bytes: u64) -> String {
    let dir = sink()
        .lock()
        .ok()
        .and_then(|s| s.as_ref().map(|(dir, _)| dir.clone()));
    dir.map(|d| logfile::read_tail(&d, max_bytes))
        .unwrap_or_default()
}

fn allowed(meta: &Metadata<'_>) -> bool {
    let target = meta.target();
    let max = directives()
        .read()
        .ok()
        .and_then(|d| {
            d.iter()
                .filter(|(prefix, _)| target.starts_with(prefix.as_str()))
                .max_by_key(|(prefix, _)| prefix.len())
                .map(|(_, level)| *level)
        })
        .unwrap_or(Level::INFO);
    *meta.level() <= max
}

/// Identical warnings are written at most once an hour: some repeat every
/// few seconds (iroh's NAT report: "IPv4 address detected by QAD varies by
/// destination", about 40 KB an hour on its own).
fn repeated(line: &str) -> bool {
    const AGAIN_AFTER: Duration = Duration::from_secs(3600);
    static SEEN: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);
    let Ok(mut seen) = SEEN.lock() else {
        return false;
    };
    let seen = seen.get_or_insert_with(HashMap::new);
    let now = Instant::now();
    if seen
        .get(line)
        .is_some_and(|t| now.duration_since(*t) < AGAIN_AFTER)
    {
        return true;
    }
    if seen.len() >= 256 {
        seen.clear();
    }
    seen.insert(line.to_string(), now);
    false
}

struct Capture;

struct MessageVisitor(String);

impl Visit for MessageVisitor {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.0.push_str(value);
        } else {
            let _ = write!(self.0, " {}={value}", field.name());
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.0, "{value:?}");
        } else {
            let _ = write!(self.0, " {}={value:?}", field.name());
        }
    }
}

impl<S: Subscriber> Layer<S> for Capture {
    // Directives can change after a callsite was first seen, so never cache.
    fn register_callsite(&self, _meta: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, meta: &Metadata<'_>, _ctx: Context<'_, S>) -> bool {
        allowed(meta)
    }

    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let level = *meta.level();
        let mut visitor = MessageVisitor(String::new());
        event.record(&mut visitor);
        let line = logfile::mask(&format!(
            "{:<5} {}: {}",
            level.as_str(),
            meta.target(),
            visitor.0
        ));
        if level <= Level::WARN && repeated(&line) {
            return;
        }
        match level {
            Level::ERROR => log::error!(target: "iroh", "{line}"),
            Level::WARN => log::warn!(target: "iroh", "{line}"),
            _ => log::info!(target: "iroh", "{line}"),
        }
        if let Ok(mut sink) = sink().lock() {
            if let Some((_, file)) = sink.as_mut() {
                file.write_line(&format!("{} {line}", logfile::timestamp(SystemTime::now())));
            }
        }
    }
}

pub(crate) fn install() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // `try_init` fails only if another subscriber is already global; in
        // that case there is nothing for us to capture and that is fine.
        let _ = tracing_subscriber::registry().with(Capture).try_init();
    });
}
