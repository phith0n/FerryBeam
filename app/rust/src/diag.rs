//! Routes `tracing` output of the core and iroh to the `log` crate (which
//! flutter_rust_bridge sends to logcat on Android and stdout elsewhere), and
//! optionally to a file, filtered by simple `target=level` directives.
//!
//! The default is `info` for everything plus the core's
//! `QUIET_LOG_DIRECTIVES` (silences mDNS warnings that repeat several times a
//! second without a network). Extra directives such as `iroh=debug` can be
//! added at start-up (`--log=` launch option) to diagnose path selection.

use std::{
    collections::VecDeque,
    fmt::Write as _,
    fs::File,
    io::Write as _,
    sync::{Mutex, Once, OnceLock, RwLock},
    time::{SystemTime, UNIX_EPOCH},
};

use tracing::{field::Visit, subscriber::Interest, Event, Level, Metadata, Subscriber};
use tracing_subscriber::{layer::Context, prelude::*, Layer};

const MAX_LINES: usize = 200;

fn buffer() -> &'static Mutex<VecDeque<String>> {
    static BUFFER: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
    BUFFER.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_LINES)))
}

/// `(target prefix, most verbose level shown)`; longest prefix wins.
fn directives() -> &'static RwLock<Vec<(String, Level)>> {
    static DIRECTIVES: OnceLock<RwLock<Vec<(String, Level)>>> = OnceLock::new();
    DIRECTIVES.get_or_init(|| RwLock::new(parse(ferrybeam_core::QUIET_LOG_DIRECTIVES)))
}

fn file_sink() -> &'static Mutex<Option<File>> {
    static FILE: Mutex<Option<File>> = Mutex::new(None);
    &FILE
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
/// them) and opens `file` for appending.
pub(crate) fn configure(extra: Option<&str>, file: Option<&str>) {
    let mut list = parse(ferrybeam_core::QUIET_LOG_DIRECTIVES);
    if let Some(extra) = extra {
        list.extend(parse(extra));
    }
    if let Ok(mut d) = directives().write() {
        *d = list;
    }
    if let Some(path) = file {
        if let Ok(f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            if let Ok(mut sink) = file_sink().lock() {
                *sink = Some(f);
            }
        }
    }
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

/// Warnings and errors seen so far, oldest first.
#[allow(dead_code)]
pub(crate) fn captured() -> Vec<String> {
    buffer()
        .lock()
        .map(|b| b.iter().cloned().collect())
        .unwrap_or_default()
}

#[allow(dead_code)]
pub(crate) fn note(line: impl Into<String>) {
    let line = line.into();
    log::info!(target: "ferrybeam", "{line}");
    push(line);
}

fn push(line: String) {
    if let Ok(mut b) = buffer().lock() {
        if b.len() == MAX_LINES {
            b.pop_front();
        }
        b.push_back(line);
    }
}

struct Capture;

struct MessageVisitor(String);

impl Visit for MessageVisitor {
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
        let line = format!("{} {}: {}", level, meta.target(), visitor.0);
        match level {
            Level::ERROR => log::error!(target: "iroh", "{line}"),
            Level::WARN => log::warn!(target: "iroh", "{line}"),
            _ => log::info!(target: "iroh", "{line}"),
        }
        if let Ok(mut sink) = file_sink().lock() {
            if let Some(f) = sink.as_mut() {
                let ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0);
                let _ = writeln!(f, "{ms} {line}");
            }
        }
        if level <= Level::WARN {
            push(line);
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
