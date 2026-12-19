//! Background tasks and blocking sections on the worker's one thread.
//!
//! Tasks are promises (`wasm-bindgen-futures`). There is no other thread to
//! send blocking work to, so a blocking section is a task like any other
//! and must give way to the event loop itself: a short one runs in one go,
//! a long one reaches [`breathe`] after each piece of work.

use std::{
    cell::{Cell, RefCell},
    future::Future,
    io,
    task::{Context, Poll, Waker},
};

use n0_future::task::JoinHandle;
use wasm_bindgen::{closure::Closure, JsCast, JsValue};

/// Where a node runs its background tasks: the worker's event loop.
#[derive(Clone, Debug)]
pub(crate) struct Spawner;

impl Spawner {
    /// The event loop of the worker.
    pub(crate) fn current() -> Option<Self> {
        Some(Self)
    }

    /// The same event loop: there is no runtime to own.
    pub(crate) fn shared() -> io::Result<Self> {
        Ok(Self)
    }

    /// Starts a background task.
    pub(crate) fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        n0_future::task::spawn(future)
    }

    /// Runs a short blocking section (signature checks, database work; no
    /// file is opened) as a task of its own, in one go.
    pub(crate) fn spawn_blocking<F, R>(&self, section: F) -> JoinHandle<R>
    where
        F: FnOnce() -> R + Send + 'static,
        R: Send + 'static,
    {
        n0_future::task::spawn(async move { section() })
    }

    /// Runs a long blocking section that reads or writes files as a task.
    /// It occupies the thread between the points it awaits (opening a file,
    /// [`breathe`]).
    pub(crate) fn spawn_blocking_io<F>(&self, section: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        n0_future::task::spawn(section)
    }
}

/// How long tasks may keep the thread before the event loop gets a turn
/// (timers, network and messages from the page are served there).
const SLICE_MS: f64 = 12.0;

struct Slices {
    /// `Date.now()` when the event loop last had its turn.
    started: Cell<f64>,
    posted: Cell<bool>,
    waiting: RefCell<Vec<Waker>>,
    /// `None` if the browser has no `MessageChannel`: then nothing gives way.
    port: Option<web_sys::MessagePort>,
}

thread_local! {
    static SLICES: Slices = {
        // A message to oneself is delivered by the event loop after the
        // work it already has, without the minimum delay of a timer.
        let port = web_sys::MessageChannel::new().ok().map(|channel| {
            let turn = Closure::<dyn FnMut(JsValue)>::new(|_| {
                SLICES.with(|s| {
                    s.posted.set(false);
                    s.started.set(js_sys::Date::now());
                    for waker in s.waiting.borrow_mut().drain(..) {
                        waker.wake();
                    }
                });
            });
            channel
                .port1()
                .set_onmessage(Some(turn.as_ref().unchecked_ref()));
            // Lives as long as the worker.
            turn.forget();
            channel.port2()
        });
        Slices {
            started: Cell::new(js_sys::Date::now()),
            posted: Cell::new(false),
            waiting: RefCell::new(Vec::new()),
            port,
        }
    };
}

/// Ready while the tasks have not kept the thread for longer than a slice.
/// After that: pending until the event loop has had its turn.
///
/// Called before every piece of work that never waits by itself (reading
/// or writing a file), so loops over such work cannot starve the event
/// loop.
pub(crate) fn poll_slice(cx: &mut Context<'_>) -> Poll<()> {
    SLICES.with(|s| {
        if js_sys::Date::now() - s.started.get() < SLICE_MS {
            return Poll::Ready(());
        }
        let Some(port) = &s.port else {
            return Poll::Ready(());
        };
        s.waiting.borrow_mut().push(cx.waker().clone());
        if !s.posted.replace(true) && port.post_message(&JsValue::UNDEFINED).is_err() {
            // Cannot give way: go on rather than hang.
            s.posted.set(false);
            s.started.set(js_sys::Date::now());
            s.waiting.borrow_mut().pop();
            return Poll::Ready(());
        }
        Poll::Pending
    })
}

/// A point in a long blocking section at which other tasks and the event
/// loop may run. Reached once per piece of work; gives way when the tasks
/// have kept the thread for a slice.
pub(crate) async fn breathe() {
    std::future::poll_fn(poll_slice).await
}
