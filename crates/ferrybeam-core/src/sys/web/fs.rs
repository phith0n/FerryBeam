//! Files and directories in a browser: the origin private file system
//! (OPFS), reached through a table in memory.
//!
//! The browser's file system answers nothing at once: every call on a
//! directory is a promise. The core needs names, metadata and directories
//! at once, so this module keeps them itself:
//!
//! * [`mount`] walks the real directory tree once and builds the **table**:
//!   every directory and file with its size and modification time.
//! * Every later change (create, rename, remove, write a small file) updates
//!   the table at once and is put on a **queue**, which a background task
//!   applies to the real tree, in order. The real tree has the same names
//!   and folders as the table, so the host can hand a file to the user as
//!   it is.
//! * **Opening** a file waits until the queue has applied everything that
//!   was queued before, then takes the file's synchronous access handle.
//!   Reads and writes on it are synchronous. A file has one access handle
//!   at a time; everybody who has it open shares it, each with a position
//!   of their own.
//! * A queued change to a file somebody still has open waits until it is
//!   closed (the browser refuses to rename or remove a file with an access
//!   handle).
//!
//! Nothing but this module writes below the mounted directory, so the
//! table is right for as long as the worker lives. If the worker dies with
//! changes still queued, the next [`mount`] sees the tree as it really is:
//! the last renames or removals did not happen. [`settle`] waits for the
//! queue; the core calls it before it records in its database that a file
//! is in place.
//!
//! Modification times are the browser's (milliseconds) for files found by
//! [`mount`], and this module's clock for what changed since. They serve
//! for "has not changed for a while" only. Whether a file is still the one
//! the core recorded is answered by [`change_stamp`], which is constant
//! here: nobody else can write these files.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, VecDeque},
    ffi::OsString,
    future::Future,
    io::{self, SeekFrom},
    path::{Component, Path, PathBuf},
    pin::Pin,
    rc::Rc,
    task::{ready, Context, Poll},
    time::Duration,
};

use js_sys::{Reflect, Uint8Array};
use send_wrapper::SendWrapper;
use tokio::{
    io::{AsyncRead, AsyncSeek, AsyncWrite, ReadBuf},
    sync::{watch, Notify, OnceCell},
};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    FileSystemDirectoryHandle, FileSystemFileHandle, FileSystemGetDirectoryOptions,
    FileSystemGetFileOptions, FileSystemHandle, FileSystemHandleKind, FileSystemReadWriteOptions,
    FileSystemRemoveOptions, FileSystemSyncAccessHandle,
};

use crate::sys::{
    task::{breathe, poll_slice},
    time::{self, wall_now, SystemTime, UNIX_EPOCH},
};

/// Files up to this size that lie in the mounted directory or in a folder
/// directly in it are kept in memory, so [`read`] can answer at once (the
/// identity key in the data directory is one). Files further down, where
/// received and sent files are, are not read at [`mount`].
const SMALL_FILE: u64 = 64 * 1024;
/// How long a queued change waits for a file that is still open.
const CLOSE_WAIT: Duration = Duration::from_secs(5);
const COPY_CHUNK: usize = 1024 * 1024;

// ------------------------------------------------------------------ types

/// What [`metadata`] reports about a file or directory.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Metadata {
    dir: bool,
    len: u64,
    modified: SystemTime,
}

impl Metadata {
    pub(crate) fn is_file(&self) -> bool {
        !self.dir
    }
    pub(crate) fn is_dir(&self) -> bool {
        self.dir
    }
    pub(crate) fn len(&self) -> u64 {
        self.len
    }
    pub(crate) fn modified(&self) -> io::Result<SystemTime> {
        Ok(self.modified)
    }
}

/// The kind of a [`DirEntry`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct FileType {
    dir: bool,
}

impl FileType {
    pub(crate) fn is_file(&self) -> bool {
        !self.dir
    }
    pub(crate) fn is_dir(&self) -> bool {
        self.dir
    }
    pub(crate) fn is_symlink(&self) -> bool {
        false
    }
}

/// An entry of [`read_dir`].
#[derive(Clone, Debug)]
pub(crate) struct DirEntry {
    path: PathBuf,
    meta: Metadata,
}

impl DirEntry {
    pub(crate) fn path(&self) -> PathBuf {
        self.path.clone()
    }
    pub(crate) fn file_name(&self) -> OsString {
        self.path
            .file_name()
            .map(OsString::from)
            .unwrap_or_default()
    }
    pub(crate) fn file_type(&self) -> io::Result<FileType> {
        Ok(FileType { dir: self.meta.dir })
    }
    pub(crate) fn metadata(&self) -> io::Result<Metadata> {
        Ok(self.meta)
    }
}

/// A value that differs whenever the content of a file may differ from
/// what it was when the value was last taken. Constant here: only this
/// module writes the files, and the core compares the size as well.
pub(crate) fn change_stamp(_meta: &Metadata) -> i64 {
    0
}

// ------------------------------------------------------------------ table

#[derive(Clone, Copy, Debug)]
enum Node {
    Dir { modified: SystemTime },
    File { len: u64, modified: SystemTime },
}

impl Node {
    fn meta(&self) -> Metadata {
        match *self {
            Node::Dir { modified } => Metadata {
                dir: true,
                len: 0,
                modified,
            },
            Node::File { len, modified } => Metadata {
                dir: false,
                len,
                modified,
            },
        }
    }
}

/// A change to apply to the real tree.
#[derive(Debug)]
enum Op {
    Mkdir(String),
    Create(String),
    Remove {
        path: String,
        recursive: bool,
    },
    Move {
        from: String,
        to: String,
        replace: bool,
    },
    Write {
        path: String,
        data: Vec<u8>,
        truncate: bool,
    },
}

/// The access handle of one real file and everybody who shares it.
struct Slot {
    /// Where the file was when the handle was taken.
    path: String,
    handle: OnceCell<FileSystemSyncAccessHandle>,
    users: Cell<usize>,
    len: Cell<u64>,
    /// The table has moved on (the file was removed or renamed there); the
    /// queue waits for this handle to close.
    lingering: Cell<bool>,
}

struct Vfs {
    root: FileSystemDirectoryHandle,
    nodes: RefCell<BTreeMap<String, Node>>,
    small: RefCell<HashMap<String, Vec<u8>>>,
    queue: RefCell<VecDeque<Op>>,
    queued: Cell<u64>,
    applied: watch::Sender<u64>,
    work: Notify,
    open: RefCell<HashMap<String, Rc<Slot>>>,
    lingering: RefCell<Vec<Rc<Slot>>>,
    closed: Notify,
    dirs: RefCell<HashMap<String, FileSystemDirectoryHandle>>,
}

thread_local! {
    static VFS: RefCell<Option<Rc<Vfs>>> = const { RefCell::new(None) };
}

fn vfs() -> io::Result<Rc<Vfs>> {
    VFS.with(|v| v.borrow().clone())
        .ok_or_else(|| io::Error::other("the file system is not mounted"))
}

fn not_found(key: &str) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, format!("no such file: {key}"))
}

fn exists_already(key: &str) -> io::Error {
    io::Error::new(io::ErrorKind::AlreadyExists, format!("exists: {key}"))
}

/// The absolute, normalised form of a path: `/a/b`, `/` for the mounted
/// directory itself. `.` and `..` are resolved by name.
fn key(path: &Path) -> io::Result<String> {
    let mut parts: Vec<&str> = Vec::new();
    for component in path.components() {
        match component {
            Component::RootDir | Component::CurDir => {}
            Component::ParentDir => {
                parts.pop();
            }
            Component::Normal(name) => parts.push(name.to_str().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "path is not valid Unicode")
            })?),
            Component::Prefix(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "unsupported path",
                ))
            }
        }
    }
    Ok(format!("/{}", parts.join("/")))
}

fn parent(key: &str) -> &str {
    match key.rfind('/') {
        Some(0) | None => "/",
        Some(i) => &key[..i],
    }
}

fn name(key: &str) -> &str {
    key.rsplit('/').next().unwrap_or(key)
}

/// `key` itself or something below it.
fn within(path: &str, key: &str) -> bool {
    path == key || (path.starts_with(key) && path[key.len()..].starts_with('/')) || key == "/"
}

impl Vfs {
    fn node(&self, key: &str) -> Option<Node> {
        if key == "/" {
            return Some(Node::Dir {
                modified: UNIX_EPOCH,
            });
        }
        self.nodes.borrow().get(key).copied()
    }

    fn require_dir(&self, key: &str) -> io::Result<()> {
        match self.node(key) {
            Some(Node::Dir { .. }) => Ok(()),
            Some(Node::File { .. }) => Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("not a directory: {key}"),
            )),
            None => Err(not_found(key)),
        }
    }

    /// Keys below `key`, parents before their children.
    fn below(&self, key: &str) -> Vec<(String, Node)> {
        let prefix = if key == "/" {
            "/".to_string()
        } else {
            format!("{key}/")
        };
        self.nodes
            .borrow()
            .range(prefix.clone()..)
            .take_while(|(k, _)| k.starts_with(&prefix))
            .map(|(k, n)| (k.clone(), *n))
            .collect()
    }

    fn push(&self, op: Op) {
        self.queue.borrow_mut().push_back(op);
        self.queued.set(self.queued.get() + 1);
        self.work.notify_one();
    }

    /// Whoever has `key` open keeps the real file; the table no longer
    /// knows it under that name.
    fn detach(&self, key: &str) {
        if let Some(slot) = self.open.borrow_mut().remove(key) {
            slot.lingering.set(true);
            self.lingering.borrow_mut().push(slot);
        }
    }

    fn detach_below(&self, key: &str) {
        let keys: Vec<String> = self
            .open
            .borrow()
            .keys()
            .filter(|k| within(k, key))
            .cloned()
            .collect();
        for k in keys {
            self.detach(&k);
        }
    }

    /// Waits until everything queued so far is applied to the real tree.
    async fn applied_so_far(&self) {
        let target = self.queued.get();
        let mut applied = self.applied.subscribe();
        let _ = applied.wait_for(|n| *n >= target).await;
    }

    // ------------------------------------------------------ real tree

    async fn dir_handle(
        &self,
        key: &str,
        create: bool,
    ) -> Result<FileSystemDirectoryHandle, JsValue> {
        if key == "/" {
            return Ok(self.root.clone());
        }
        if let Some(dir) = self.dirs.borrow().get(key) {
            return Ok(dir.clone());
        }
        let mut dir = self.root.clone();
        let options = FileSystemGetDirectoryOptions::new();
        options.set_create(create);
        for part in key.split('/').filter(|p| !p.is_empty()) {
            dir = JsFuture::from(dir.get_directory_handle_with_options(part, &options))
                .await?
                .unchecked_into();
        }
        self.dirs.borrow_mut().insert(key.to_string(), dir.clone());
        Ok(dir)
    }

    async fn file_handle(&self, key: &str, create: bool) -> Result<FileSystemFileHandle, JsValue> {
        let dir = self.dir_handle(parent(key), create).await?;
        let options = FileSystemGetFileOptions::new();
        options.set_create(create);
        Ok(
            JsFuture::from(dir.get_file_handle_with_options(name(key), &options))
                .await?
                .unchecked_into(),
        )
    }

    async fn access_handle(&self, key: &str) -> Result<FileSystemSyncAccessHandle, JsValue> {
        // The table says the file is there, so it is made to be.
        let file = self.file_handle(key, true).await?;
        Ok(JsFuture::from(file.create_sync_access_handle())
            .await?
            .unchecked_into())
    }

    /// Takes (or shares) the access handle of the real file at `key`.
    async fn acquire(self: &Rc<Self>, key: &str) -> io::Result<Rc<Slot>> {
        let slot = self
            .open
            .borrow_mut()
            .entry(key.to_string())
            .or_insert_with(|| {
                Rc::new(Slot {
                    path: key.to_string(),
                    handle: OnceCell::new(),
                    users: Cell::new(0),
                    len: Cell::new(0),
                    lingering: Cell::new(false),
                })
            })
            .clone();
        slot.users.set(slot.users.get() + 1);
        let taken = slot
            .handle
            .get_or_try_init(|| async {
                let handle = self.access_handle(key).await?;
                slot.len.set(handle.get_size()? as u64);
                Ok::<_, JsValue>(handle)
            })
            .await
            .map(|_| ())
            .map_err(js_error);
        match taken {
            Ok(()) => Ok(slot),
            Err(e) => {
                self.release(&slot);
                Err(e)
            }
        }
    }

    fn release(&self, slot: &Rc<Slot>) {
        slot.users.set(slot.users.get().saturating_sub(1));
        if slot.users.get() > 0 {
            return;
        }
        if let Some(handle) = slot.handle.get() {
            let _ = handle.flush();
            handle.close();
        }
        if slot.lingering.get() {
            self.lingering.borrow_mut().retain(|s| !Rc::ptr_eq(s, slot));
        } else {
            let mut open = self.open.borrow_mut();
            if open.get(&slot.path).is_some_and(|s| Rc::ptr_eq(s, slot)) {
                open.remove(&slot.path);
            }
        }
        self.closed.notify_one();
    }

    // ---------------------------------------------------------- queue

    /// Waits (not for ever) until nobody has open a real file `op` renames
    /// or removes.
    async fn wait_closed(&self, op: &Op) {
        let blocks = |slot: &Slot| match op {
            Op::Mkdir(_) => false,
            Op::Create(path) | Op::Write { path, .. } => slot.path == *path,
            Op::Remove { path, .. } => within(&slot.path, path),
            Op::Move { from, to, .. } => slot.path == *from || slot.path == *to,
        };
        let deadline = time::Instant::now() + CLOSE_WAIT;
        while self.lingering.borrow().iter().any(|s| blocks(s)) {
            if time::timeout_at(deadline, self.closed.notified())
                .await
                .is_err()
            {
                tracing::warn!("a file is still open after {CLOSE_WAIT:?}; going on: {op:?}");
                return;
            }
        }
    }

    async fn apply(self: &Rc<Self>, op: &Op) -> Result<(), JsValue> {
        match op {
            Op::Mkdir(path) => {
                self.dir_handle(path, true).await?;
            }
            Op::Create(path) => {
                self.file_handle(path, true).await?;
            }
            Op::Remove { path, recursive } => {
                self.dirs.borrow_mut().clear();
                let Ok(dir) = self.dir_handle(parent(path), false).await else {
                    // Gone with its folder.
                    return Ok(());
                };
                let options = FileSystemRemoveOptions::new();
                options.set_recursive(*recursive);
                let removed =
                    JsFuture::from(dir.remove_entry_with_options(name(path), &options)).await;
                match removed {
                    Err(e) if error_name(&e) != "NotFoundError" => return Err(e),
                    _ => {}
                }
            }
            Op::Move { from, to, replace } => {
                let target = self.dir_handle(parent(to), true).await?;
                if *replace {
                    let _ = JsFuture::from(target.remove_entry(name(to))).await;
                }
                let file = self.file_handle(from, false).await?;
                if let Err(e) = move_entry(&file, &target, name(to)).await {
                    // No `move()` in this browser (or it refused): copy.
                    tracing::debug!("moving {from} by copying: {e:?}");
                    self.copy_real(from, to).await?;
                    let source = self.dir_handle(parent(from), false).await?;
                    JsFuture::from(source.remove_entry(name(from))).await?;
                }
            }
            Op::Write {
                path,
                data,
                truncate,
            } => {
                let slot = self
                    .acquire(path)
                    .await
                    .map_err(|e| JsValue::from_str(&e.to_string()))?;
                let written = (|| {
                    let Some(handle) = slot.handle.get() else {
                        return Ok(());
                    };
                    if *truncate {
                        handle.truncate_with_f64(0.0)?;
                        slot.len.set(0);
                    }
                    write_all_at(handle, data, 0)?;
                    slot.len.set(slot.len.get().max(data.len() as u64));
                    handle.flush()
                })();
                self.release(&slot);
                written?;
            }
        }
        Ok(())
    }

    async fn copy_real(&self, from: &str, to: &str) -> Result<(), JsValue> {
        let source = self.access_handle(from).await?;
        let target = match self.access_handle(to).await {
            Ok(t) => t,
            Err(e) => {
                source.close();
                return Err(e);
            }
        };
        let copied = async {
            target.truncate_with_f64(0.0)?;
            let mut buf = vec![0u8; COPY_CHUNK];
            let mut at = 0u64;
            loop {
                let n = read_at(&source, &mut buf, at)?;
                if n == 0 {
                    break;
                }
                write_all_at(&target, &buf[..n], at)?;
                at += n as u64;
                breathe().await;
            }
            target.flush()
        }
        .await;
        source.close();
        target.close();
        copied
    }
}

/// Applies the queue to the real tree, in order, for as long as the worker
/// lives.
async fn run(vfs: Rc<Vfs>) {
    loop {
        let op = vfs.queue.borrow_mut().pop_front();
        let Some(op) = op else {
            vfs.work.notified().await;
            continue;
        };
        vfs.wait_closed(&op).await;
        if let Err(e) = vfs.apply(&op).await {
            tracing::warn!("a change to the browser's file system failed: {op:?}: {e:?}");
        }
        vfs.applied.send_modify(|n| *n += 1);
    }
}

/// `FileSystemHandle.move(directory, name)`.
async fn move_entry(
    file: &FileSystemFileHandle,
    to: &FileSystemDirectoryHandle,
    name: &str,
) -> Result<(), JsValue> {
    let function: js_sys::Function = Reflect::get(file, &JsValue::from_str("move"))?
        .dyn_into()
        .map_err(|_| JsValue::from_str("no move()"))?;
    let promise: js_sys::Promise = function
        .call2(file, to, &JsValue::from_str(name))?
        .dyn_into()?;
    JsFuture::from(promise).await?;
    Ok(())
}

fn read_at(handle: &FileSystemSyncAccessHandle, buf: &mut [u8], at: u64) -> Result<usize, JsValue> {
    let options = FileSystemReadWriteOptions::new();
    options.set_at(at as f64);
    Ok(handle.read_with_u8_array_and_options(buf, &options)? as usize)
}

fn write_all_at(
    handle: &FileSystemSyncAccessHandle,
    mut buf: &[u8],
    mut at: u64,
) -> Result<(), JsValue> {
    let options = FileSystemReadWriteOptions::new();
    while !buf.is_empty() {
        options.set_at(at as f64);
        let n = handle.write_with_u8_array_and_options(buf, &options)? as usize;
        if n == 0 {
            return Err(JsValue::from_str("the file system wrote nothing"));
        }
        buf = &buf[n..];
        at += n as u64;
    }
    Ok(())
}

fn error_name(e: &JsValue) -> String {
    Reflect::get(e, &JsValue::from_str("name"))
        .ok()
        .and_then(|n| n.as_string())
        .unwrap_or_default()
}

fn js_error(e: JsValue) -> io::Error {
    let name = error_name(&e);
    let message = Reflect::get(&e, &JsValue::from_str("message"))
        .ok()
        .and_then(|m| m.as_string())
        .or_else(|| e.as_string())
        .unwrap_or_else(|| format!("{e:?}"));
    let kind = match name.as_str() {
        "NotFoundError" => io::ErrorKind::NotFound,
        "QuotaExceededError" => io::ErrorKind::QuotaExceeded,
        "NoModificationAllowedError" | "InvalidStateError" => io::ErrorKind::ResourceBusy,
        "TypeMismatchError" => io::ErrorKind::InvalidInput,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, format!("{name}: {message}"))
}

/// A future that holds JavaScript values, for callers whose own futures
/// must be `Send`. It never leaves the worker's thread.
fn on_thread<F: Future>(future: F) -> impl Future<Output = F::Output> + Send {
    SendWrapper::new(future)
}

// ------------------------------------------------------------------ mount

/// Makes `root` (a directory of the origin private file system) the file
/// system of this worker, as `/`: reads its whole tree into the table and
/// starts the task that applies later changes to it. Awaited once, before
/// anything else in this module is used.
pub(crate) async fn mount(root: FileSystemDirectoryHandle) -> io::Result<()> {
    if VFS.with(|v| v.borrow().is_some()) {
        return Err(io::Error::other("the file system is mounted already"));
    }
    let mut nodes = BTreeMap::new();
    let mut small = HashMap::new();
    let mut pending = vec![(root.clone(), String::new())];
    while let Some((dir, prefix)) = pending.pop() {
        let entries = dir.values();
        loop {
            let step = JsFuture::from(entries.next().map_err(js_error)?)
                .await
                .map_err(js_error)?;
            let done = Reflect::get(&step, &JsValue::from_str("done"))
                .map(|d| d.is_truthy())
                .unwrap_or(true);
            if done {
                break;
            }
            let handle: FileSystemHandle = Reflect::get(&step, &JsValue::from_str("value"))
                .map_err(js_error)?
                .unchecked_into();
            let key = format!("{prefix}/{}", handle.name());
            if handle.kind() == FileSystemHandleKind::Directory {
                // Folders have no time of their own here. One found empty
                // at start is a leftover; "long ago" lets the core clear it.
                nodes.insert(
                    key.clone(),
                    Node::Dir {
                        modified: UNIX_EPOCH,
                    },
                );
                pending.push((handle.unchecked_into(), key));
                continue;
            }
            let file: web_sys::File =
                JsFuture::from(handle.unchecked_ref::<FileSystemFileHandle>().get_file())
                    .await
                    .map_err(js_error)?
                    .unchecked_into();
            let len = file.size() as u64;
            let modified = UNIX_EPOCH + Duration::from_millis(file.last_modified().max(0.0) as u64);
            if prefix.matches('/').count() <= 1 && len <= SMALL_FILE {
                let bytes = JsFuture::from(file.array_buffer())
                    .await
                    .map_err(js_error)?;
                small.insert(key.clone(), Uint8Array::new(&bytes).to_vec());
            }
            nodes.insert(key, Node::File { len, modified });
        }
    }
    let vfs = Rc::new(Vfs {
        root,
        nodes: RefCell::new(nodes),
        small: RefCell::new(small),
        queue: RefCell::new(VecDeque::new()),
        queued: Cell::new(0),
        applied: watch::channel(0).0,
        work: Notify::new(),
        open: RefCell::new(HashMap::new()),
        lingering: RefCell::new(Vec::new()),
        closed: Notify::new(),
        dirs: RefCell::new(HashMap::new()),
    });
    VFS.with(|v| *v.borrow_mut() = Some(vfs.clone()));
    wasm_bindgen_futures::spawn_local(run(vfs));
    Ok(())
}

/// Waits until every change made so far is applied to the real tree. The
/// core awaits this before it records that a file is in place.
pub(crate) fn settle() -> impl Future<Output = ()> + Send {
    on_thread(async {
        if let Ok(vfs) = vfs() {
            vfs.applied_so_far().await;
        }
    })
}

/// The real file behind `path`, once every queued change is applied (for
/// the host: `getFile()`).
pub(crate) async fn real_file(path: &Path) -> io::Result<FileSystemFileHandle> {
    let vfs = vfs()?;
    let key = key(path)?;
    vfs.applied_so_far().await;
    match vfs.node(&key) {
        Some(Node::File { .. }) => {}
        _ => return Err(not_found(&key)),
    }
    vfs.file_handle(&key, false).await.map_err(js_error)
}

// ------------------------------------------- names, metadata, directories

/// Metadata of `path`.
pub(crate) fn metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    let key = key(path.as_ref())?;
    vfs()?
        .node(&key)
        .map(|n| n.meta())
        .ok_or_else(|| not_found(&key))
}

/// Metadata of `path` (there are no symbolic links here).
pub(crate) fn symlink_metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    metadata(path)
}

/// [`metadata`]; it never waits here.
pub(crate) async fn metadata_async(path: impl AsRef<Path>) -> io::Result<Metadata> {
    metadata(path)
}

/// Whether `path` is a regular file.
pub(crate) fn is_file(path: impl AsRef<Path>) -> bool {
    metadata(path).is_ok_and(|m| m.is_file())
}

/// Whether `path` is a directory.
pub(crate) fn is_dir(path: impl AsRef<Path>) -> bool {
    metadata(path).is_ok_and(|m| m.is_dir())
}

/// The entries of a directory.
pub(crate) fn read_dir(
    path: impl AsRef<Path>,
) -> io::Result<std::vec::IntoIter<io::Result<DirEntry>>> {
    let key = key(path.as_ref())?;
    let vfs = vfs()?;
    vfs.require_dir(&key)?;
    let skip = if key == "/" { 1 } else { key.len() + 1 };
    let entries: Vec<io::Result<DirEntry>> = vfs
        .below(&key)
        .into_iter()
        .filter(|(k, _)| !k[skip..].contains('/'))
        .map(|(k, n)| {
            Ok(DirEntry {
                path: PathBuf::from(k),
                meta: n.meta(),
            })
        })
        .collect();
    Ok(entries.into_iter())
}

/// Creates one directory; its parent must exist.
pub(crate) fn create_dir(path: impl AsRef<Path>) -> io::Result<()> {
    let key = key(path.as_ref())?;
    let vfs = vfs()?;
    if vfs.node(&key).is_some() {
        return Err(exists_already(&key));
    }
    vfs.require_dir(parent(&key))?;
    vfs.nodes.borrow_mut().insert(
        key.clone(),
        Node::Dir {
            modified: wall_now(),
        },
    );
    vfs.push(Op::Mkdir(key));
    Ok(())
}

/// Creates a directory and its missing parents.
pub(crate) fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    let key = key(path.as_ref())?;
    let vfs = vfs()?;
    let mut current = String::new();
    let mut created = false;
    for part in key.split('/').filter(|p| !p.is_empty()) {
        current.push('/');
        current.push_str(part);
        match vfs.node(&current) {
            Some(Node::Dir { .. }) => {}
            Some(Node::File { .. }) => {
                return Err(io::Error::new(
                    io::ErrorKind::NotADirectory,
                    format!("not a directory: {current}"),
                ))
            }
            None => {
                vfs.nodes.borrow_mut().insert(
                    current.clone(),
                    Node::Dir {
                        modified: wall_now(),
                    },
                );
                created = true;
            }
        }
    }
    if created {
        // Creates the missing parents as well.
        vfs.push(Op::Mkdir(key));
    }
    Ok(())
}

/// [`create_dir_all`]: the origin private file system is private already.
pub(crate) fn create_private_dir(dir: &Path) -> io::Result<()> {
    create_dir_all(dir)
}

/// Removes a file.
pub(crate) fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    let key = key(path.as_ref())?;
    let vfs = vfs()?;
    match vfs.node(&key) {
        Some(Node::File { .. }) => {}
        Some(Node::Dir { .. }) => {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                format!("is a directory: {key}"),
            ))
        }
        None => return Err(not_found(&key)),
    }
    vfs.nodes.borrow_mut().remove(&key);
    vfs.small.borrow_mut().remove(&key);
    vfs.detach(&key);
    vfs.push(Op::Remove {
        path: key,
        recursive: false,
    });
    Ok(())
}

/// Removes an empty directory.
pub(crate) fn remove_dir(path: impl AsRef<Path>) -> io::Result<()> {
    let key = key(path.as_ref())?;
    let vfs = vfs()?;
    if key == "/" {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the mounted directory stays",
        ));
    }
    vfs.require_dir(&key)?;
    if !vfs.below(&key).is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::DirectoryNotEmpty,
            format!("not empty: {key}"),
        ));
    }
    vfs.nodes.borrow_mut().remove(&key);
    vfs.push(Op::Remove {
        path: key,
        recursive: false,
    });
    Ok(())
}

/// Removes a directory and everything in it.
pub(crate) fn remove_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    let key = key(path.as_ref())?;
    let vfs = vfs()?;
    if key == "/" {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the mounted directory stays",
        ));
    }
    vfs.require_dir(&key)?;
    for (k, _) in vfs.below(&key) {
        vfs.nodes.borrow_mut().remove(&k);
        vfs.small.borrow_mut().remove(&k);
    }
    vfs.nodes.borrow_mut().remove(&key);
    vfs.detach_below(&key);
    vfs.push(Op::Remove {
        path: key,
        recursive: true,
    });
    Ok(())
}

/// Renames a file or directory. A file replaces an existing file; a
/// directory needs a free name.
pub(crate) fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    let (from, to) = (key(from.as_ref())?, key(to.as_ref())?);
    let vfs = vfs()?;
    let node = vfs.node(&from).ok_or_else(|| not_found(&from))?;
    if from == to {
        return Ok(());
    }
    if from == "/" || within(&to, &from) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "cannot move a directory into itself",
        ));
    }
    vfs.require_dir(parent(&to))?;
    let target = vfs.node(&to);
    match (node, target) {
        (Node::File { .. }, Some(Node::Dir { .. })) => {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                format!("is a directory: {to}"),
            ))
        }
        (Node::Dir { .. }, Some(_)) => return Err(exists_already(&to)),
        _ => {}
    }
    let move_file = |old: &str, new: &str, node: Node, replace: bool| {
        vfs.detach(old);
        vfs.detach(new);
        let mut nodes = vfs.nodes.borrow_mut();
        nodes.remove(old);
        nodes.insert(new.to_string(), node);
        drop(nodes);
        let mut small = vfs.small.borrow_mut();
        small.remove(new);
        if let Some(bytes) = small.remove(old) {
            small.insert(new.to_string(), bytes);
        }
        drop(small);
        vfs.push(Op::Move {
            from: old.to_string(),
            to: new.to_string(),
            replace,
        });
    };
    match node {
        Node::File { .. } => move_file(&from, &to, node, target.is_some()),
        Node::Dir { .. } => {
            // Folder by folder and file by file: not every browser can move
            // a folder.
            let below = vfs.below(&from);
            vfs.nodes.borrow_mut().remove(&from);
            vfs.nodes.borrow_mut().insert(to.clone(), node);
            vfs.push(Op::Mkdir(to.clone()));
            for (old, child) in below {
                let new = format!("{to}{}", &old[from.len()..]);
                match child {
                    Node::Dir { .. } => {
                        let mut nodes = vfs.nodes.borrow_mut();
                        nodes.remove(&old);
                        nodes.insert(new.clone(), child);
                        drop(nodes);
                        vfs.push(Op::Mkdir(new));
                    }
                    Node::File { .. } => move_file(&old, &new, child, false),
                }
            }
            vfs.push(Op::Remove {
                path: from,
                recursive: true,
            });
        }
    }
    Ok(())
}

/// The normalised form of an existing path.
pub(crate) fn canonicalize(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    let key = key(path.as_ref())?;
    match vfs()?.node(&key) {
        Some(_) => Ok(PathBuf::from(key)),
        None => Err(not_found(&key)),
    }
}

/// The absolute form of a path, which need not exist. A relative path is
/// taken from the mounted directory.
pub(crate) fn absolute(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    key(path.as_ref()).map(PathBuf::from)
}

/// Claims a name: creates a new, empty file, failing with `AlreadyExists`
/// when anything has that name.
pub(crate) fn create_new(path: impl AsRef<Path>) -> io::Result<()> {
    let key = key(path.as_ref())?;
    let vfs = vfs()?;
    if vfs.node(&key).is_some() {
        return Err(exists_already(&key));
    }
    vfs.require_dir(parent(&key))?;
    vfs.nodes.borrow_mut().insert(
        key.clone(),
        Node::File {
            len: 0,
            modified: wall_now(),
        },
    );
    vfs.push(Op::Create(key));
    Ok(())
}

/// [`create_new`]: every file here is private to the origin.
pub(crate) fn create_private(path: &Path) -> io::Result<()> {
    create_new(path)
}

/// Nothing to restrict: the origin private file system is not reachable by
/// other sites or programs.
pub(crate) fn restrict_permissions(_path: &Path) -> io::Result<()> {
    Ok(())
}

// ------------------------------------------------------ whole small files

/// The whole content of a small file. Answered from memory, which holds
/// the small files at the top of the mounted directory (see [`SMALL_FILE`])
/// and whatever [`write`] or [`write_synced`] wrote since.
pub(crate) fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    let key = key(path.as_ref())?;
    let vfs = vfs()?;
    if let Some(bytes) = vfs.small.borrow().get(&key) {
        return Ok(bytes.clone());
    }
    match vfs.node(&key) {
        Some(Node::File { .. }) => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("not kept in memory: {key}"),
        )),
        Some(Node::Dir { .. }) => Err(io::Error::new(
            io::ErrorKind::IsADirectory,
            format!("is a directory: {key}"),
        )),
        None => Err(not_found(&key)),
    }
}

/// Replaces the content of a small file, creating it if needed.
pub(crate) fn write(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> io::Result<()> {
    let key = key(path.as_ref())?;
    let vfs = vfs()?;
    put(&vfs, key, contents.as_ref().to_vec(), true)
}

/// Writes `parts`, one after the other, at the start of an existing file.
/// Durable once the queue has applied it (see [`settle`]).
pub(crate) fn write_synced(path: &Path, parts: &[&[u8]]) -> io::Result<()> {
    let key = key(path)?;
    let vfs = vfs()?;
    match vfs.node(&key) {
        Some(Node::File { .. }) => {}
        _ => return Err(not_found(&key)),
    }
    put(&vfs, key, parts.concat(), false)
}

fn put(vfs: &Vfs, key: String, data: Vec<u8>, truncate: bool) -> io::Result<()> {
    let old = match vfs.node(&key) {
        Some(Node::File { len, .. }) => Some(len),
        Some(Node::Dir { .. }) => {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                format!("is a directory: {key}"),
            ))
        }
        None => {
            vfs.require_dir(parent(&key))?;
            None
        }
    };
    // What the file holds afterwards, when that is known and small.
    let whole = match old {
        _ if truncate => Some(data.clone()),
        None | Some(0) => Some(data.clone()),
        Some(len) if len as usize <= data.len() => Some(data.clone()),
        Some(_) => vfs.small.borrow().get(&key).map(|before| {
            let mut whole = data.clone();
            whole.extend_from_slice(&before[data.len().min(before.len())..]);
            whole
        }),
    };
    let len = match (&whole, old) {
        (Some(whole), _) => whole.len() as u64,
        (None, Some(old)) => old.max(data.len() as u64),
        (None, None) => data.len() as u64,
    };
    match whole {
        Some(whole) if whole.len() as u64 <= SMALL_FILE => {
            vfs.small.borrow_mut().insert(key.clone(), whole);
        }
        _ => {
            vfs.small.borrow_mut().remove(&key);
        }
    }
    vfs.nodes.borrow_mut().insert(
        key.clone(),
        Node::File {
            len,
            modified: wall_now(),
        },
    );
    if let Some(slot) = vfs.open.borrow().get(&key) {
        slot.len.set(len);
    }
    vfs.push(Op::Write {
        path: key,
        data,
        truncate,
    });
    Ok(())
}

// ------------------------------------------------------------ file bytes

/// How a [`File`] is opened.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct OpenOptions {
    write: bool,
    create: bool,
    create_new: bool,
    truncate: bool,
}

impl OpenOptions {
    pub(crate) fn new() -> Self {
        Self::default()
    }
    /// Every file can be read here.
    pub(crate) fn read(&mut self, _read: bool) -> &mut Self {
        self
    }
    pub(crate) fn write(&mut self, write: bool) -> &mut Self {
        self.write = write;
        self
    }
    pub(crate) fn create(&mut self, create: bool) -> &mut Self {
        self.create = create;
        self
    }
    pub(crate) fn create_new(&mut self, create_new: bool) -> &mut Self {
        self.create_new = create_new;
        self
    }
    pub(crate) fn truncate(&mut self, truncate: bool) -> &mut Self {
        self.truncate = truncate;
        self
    }

    /// Opens `path`: waits for the queued changes, then takes (or shares)
    /// the file's access handle.
    pub(crate) fn open(
        &self,
        path: impl AsRef<Path>,
    ) -> impl Future<Output = io::Result<File>> + Send {
        let options = *self;
        let key = key(path.as_ref());
        on_thread(async move {
            let key = key?;
            let vfs = vfs()?;
            match vfs.node(&key) {
                Some(Node::Dir { .. }) => {
                    return Err(io::Error::new(
                        io::ErrorKind::IsADirectory,
                        format!("is a directory: {key}"),
                    ))
                }
                Some(Node::File { .. }) if options.create_new => return Err(exists_already(&key)),
                Some(Node::File { .. }) => {}
                None if options.write && (options.create || options.create_new) => {
                    vfs.require_dir(parent(&key))?;
                    vfs.nodes.borrow_mut().insert(
                        key.clone(),
                        Node::File {
                            len: 0,
                            modified: wall_now(),
                        },
                    );
                    vfs.push(Op::Create(key.clone()));
                }
                None => return Err(not_found(&key)),
            }
            vfs.applied_so_far().await;
            // It may have gone while this waited.
            if !matches!(vfs.node(&key), Some(Node::File { .. })) {
                return Err(not_found(&key));
            }
            let slot = vfs.acquire(&key).await?;
            let mut file = File {
                shared: SendWrapper::new(Shared { vfs, slot }),
                at: 0,
            };
            if options.write && options.truncate {
                file.truncate(0)?;
            }
            Ok(file)
        })
    }
}

struct Shared {
    vfs: Rc<Vfs>,
    slot: Rc<Slot>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.vfs.release(&self.slot);
    }
}

/// A file whose bytes an async task reads or writes. Reads and writes
/// complete at once; they give way to the event loop when the tasks have
/// kept the thread for a while, so a loop over them cannot freeze the
/// worker.
pub(crate) struct File {
    shared: SendWrapper<Shared>,
    at: u64,
}

impl std::fmt::Debug for File {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("File")
            .field("path", &self.shared.slot.path)
            .finish()
    }
}

impl File {
    /// Opens a file for reading.
    pub(crate) fn open(path: impl AsRef<Path>) -> impl Future<Output = io::Result<File>> + Send {
        OpenOptions::new().open(path)
    }

    fn handle(&self) -> io::Result<&FileSystemSyncAccessHandle> {
        self.shared
            .slot
            .handle
            .get()
            .ok_or_else(|| io::Error::other("the file is not open"))
    }

    /// The table follows what is written through the handle, unless the
    /// name has been given to something else meanwhile.
    fn note(&self, len: u64) {
        let slot = &self.shared.slot;
        slot.len.set(len);
        if slot.lingering.get() {
            return;
        }
        if let Some(Node::File { len: l, modified }) =
            self.shared.vfs.nodes.borrow_mut().get_mut(&slot.path)
        {
            *l = len;
            *modified = wall_now();
        }
        self.shared.vfs.small.borrow_mut().remove(&slot.path);
    }

    fn read_now(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = read_at(self.handle()?, buf, self.at).map_err(js_error)?;
        self.at += n as u64;
        Ok(n)
    }

    fn write_now(&mut self, buf: &[u8]) -> io::Result<usize> {
        write_all_at(self.handle()?, buf, self.at).map_err(js_error)?;
        self.at += buf.len() as u64;
        self.note(self.shared.slot.len.get().max(self.at));
        Ok(buf.len())
    }

    fn truncate(&mut self, len: u64) -> io::Result<()> {
        self.handle()?
            .truncate_with_f64(len as f64)
            .map_err(js_error)?;
        self.note(len);
        Ok(())
    }

    fn flush_now(&self) -> io::Result<()> {
        self.handle()?.flush().map_err(js_error)
    }

    fn seek_now(&mut self, to: SeekFrom) -> io::Result<u64> {
        let (base, offset) = match to {
            SeekFrom::Start(n) => (n as i128, 0),
            SeekFrom::Current(n) => (self.at as i128, n as i128),
            SeekFrom::End(n) => (self.shared.slot.len.get() as i128, n as i128),
        };
        let at = u64::try_from(base + offset)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "seek before the start"))?;
        self.at = at;
        Ok(at)
    }

    fn meta_now(&self) -> Metadata {
        let slot = &self.shared.slot;
        let modified = match self.shared.vfs.node(&slot.path) {
            Some(Node::File { modified, .. }) if !slot.lingering.get() => modified,
            _ => wall_now(),
        };
        Metadata {
            dir: false,
            len: slot.len.get(),
            modified,
        }
    }

    /// Size and modification time of the open file.
    pub(crate) async fn metadata(&self) -> io::Result<Metadata> {
        Ok(self.meta_now())
    }

    /// Cuts the file to `len` bytes (or extends it with zeros).
    pub(crate) async fn set_len(&self, len: u64) -> io::Result<()> {
        self.handle()?
            .truncate_with_f64(len as f64)
            .map_err(js_error)?;
        self.note(len);
        Ok(())
    }

    /// Makes what was written durable.
    pub(crate) async fn sync_all(&self) -> io::Result<()> {
        self.flush_now()
    }
}

impl AsyncRead for File {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        ready!(poll_slice(cx));
        let n = self.read_now(buf.initialize_unfilled())?;
        buf.advance(n);
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for File {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        ready!(poll_slice(cx));
        Poll::Ready(self.write_now(buf))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(self.flush_now())
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(self.flush_now())
    }
}

impl AsyncSeek for File {
    fn start_seek(mut self: Pin<&mut Self>, position: SeekFrom) -> io::Result<()> {
        self.seek_now(position).map(|_| ())
    }

    fn poll_complete(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<u64>> {
        Poll::Ready(Ok(self.at))
    }
}

/// A file whose bytes a blocking section reads or writes (`std::io::Read`,
/// `Write`, `Seek`). The section gives way itself, at its "breathe" points.
#[derive(Debug)]
pub(crate) struct BlockingFile(File);

impl BlockingFile {
    /// Makes what was written durable.
    pub(crate) fn sync_all(&self) -> io::Result<()> {
        self.0.flush_now()
    }
}

impl io::Read for BlockingFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read_now(buf)
    }
}

impl io::Write for BlockingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write_now(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush_now()
    }
}

impl io::Seek for BlockingFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.0.seek_now(to)
    }
}

/// Opens a file for reading in a blocking section.
pub(crate) fn open_blocking(
    path: impl AsRef<Path>,
) -> impl Future<Output = io::Result<BlockingFile>> + Send {
    let opening = File::open(path);
    async move { opening.await.map(BlockingFile) }
}

/// Creates a new file for writing in a blocking section, failing with
/// `AlreadyExists` when anything has that name.
pub(crate) fn create_new_blocking(
    path: impl AsRef<Path>,
) -> impl Future<Output = io::Result<BlockingFile>> + Send {
    let opening = OpenOptions::new().write(true).create_new(true).open(path);
    async move { opening.await.map(BlockingFile) }
}

/// Copies everything left in `from` to `to` in a blocking section; returns
/// the number of bytes copied.
pub(crate) async fn copy_blocking(
    from: &mut BlockingFile,
    to: &mut BlockingFile,
) -> io::Result<u64> {
    let mut buf = vec![0u8; COPY_CHUNK];
    let mut copied = 0u64;
    loop {
        let n = from.0.read_now(&mut buf)?;
        if n == 0 {
            return Ok(copied);
        }
        to.0.write_now(&buf[..n])?;
        copied += n as u64;
        breathe().await;
    }
}

// ------------------------------------------------------------------ locks

/// The lock on a data directory. Nothing here: the host holds a Web Lock
/// for as long as its worker runs a node, which keeps a second worker (a
/// second tab) from starting one.
#[derive(Debug)]
pub(crate) struct LockFile;

/// Why [`LockFile::try_acquire`] failed (it does not, here).
#[derive(Debug)]
#[allow(dead_code)]
pub(crate) enum LockError {
    /// Somebody else holds the lock.
    Held,
    /// The lock file could not be opened or created.
    Open(io::Error),
    /// The system could not lock the file.
    Lock(io::Error),
}

impl LockFile {
    /// Always succeeds (see [`LockFile`]).
    pub(crate) fn try_acquire(_path: &Path) -> Result<Self, LockError> {
        Ok(Self)
    }
}

// -------------------------------------------------------------- self-test

/// Compares the table below `path` with the real tree, after the queue has
/// been applied: one line per difference (none when they agree).
#[cfg(feature = "web-self-test")]
pub(crate) async fn audit(path: &Path) -> io::Result<Vec<String>> {
    let vfs = vfs()?;
    let top = key(path)?;
    vfs.applied_so_far().await;
    let mut real: BTreeMap<String, Option<u64>> = BTreeMap::new();
    let mut pending = vec![(
        vfs.dir_handle(&top, false).await.map_err(js_error)?,
        top.clone(),
    )];
    while let Some((dir, prefix)) = pending.pop() {
        let entries = dir.values();
        loop {
            let step = JsFuture::from(entries.next().map_err(js_error)?)
                .await
                .map_err(js_error)?;
            if Reflect::get(&step, &JsValue::from_str("done"))
                .map(|d| d.is_truthy())
                .unwrap_or(true)
            {
                break;
            }
            let handle: FileSystemHandle = Reflect::get(&step, &JsValue::from_str("value"))
                .map_err(js_error)?
                .unchecked_into();
            let key = format!("{}/{}", prefix.trim_end_matches('/'), handle.name());
            if handle.kind() == FileSystemHandleKind::Directory {
                real.insert(key.clone(), None);
                pending.push((handle.unchecked_into(), key));
            } else {
                let file: web_sys::File =
                    JsFuture::from(handle.unchecked_ref::<FileSystemFileHandle>().get_file())
                        .await
                        .map_err(js_error)?
                        .unchecked_into();
                real.insert(key, Some(file.size() as u64));
            }
        }
    }
    let table: BTreeMap<String, Option<u64>> = vfs
        .below(&top)
        .into_iter()
        .map(|(k, n)| match n {
            Node::Dir { .. } => (k, None),
            Node::File { len, .. } => (k, Some(len)),
        })
        .collect();
    let mut differences = Vec::new();
    for (k, v) in &table {
        match real.get(k) {
            None => differences.push(format!("only in the table: {k}")),
            Some(r) if r != v => differences.push(format!("{k}: table {v:?}, real {r:?}")),
            _ => {}
        }
    }
    for k in real.keys().filter(|k| !table.contains_key(*k)) {
        differences.push(format!("only in the real tree: {k}"));
    }
    Ok(differences)
}
