//! Captures warnings and errors from iroh (and friends) so the app can show
//! them, and forwards everything at INFO and above to the `log` crate, which
//! flutter_rust_bridge routes to logcat on Android and stdout elsewhere.

use std::{
    collections::VecDeque,
    fmt::Write as _,
    sync::{Mutex, Once, OnceLock},
};

use tracing::{field::Visit, Event, Level, Subscriber};
use tracing_subscriber::{layer::Context, prelude::*, Layer};

const MAX_LINES: usize = 200;

fn buffer() -> &'static Mutex<VecDeque<String>> {
    static BUFFER: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
    BUFFER.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_LINES)))
}

/// Warnings and errors seen so far, oldest first.
#[allow(dead_code)]
pub(crate) fn captured() -> Vec<String> {
    buffer().lock().map(|b| b.iter().cloned().collect()).unwrap_or_default()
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
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let level = *meta.level();
        if level > Level::INFO {
            return;
        }
        let mut visitor = MessageVisitor(String::new());
        event.record(&mut visitor);
        let line = format!("{} {}: {}", level, meta.target(), visitor.0);
        match level {
            Level::ERROR => log::error!(target: "iroh", "{line}"),
            Level::WARN => log::warn!(target: "iroh", "{line}"),
            _ => log::info!(target: "iroh", "{line}"),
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
