//! Local channel between `ferrybeam run` and one-shot commands.
//!
//! The running process listens on `127.0.0.1:<random port>` and writes the
//! port and a random 256-bit token to `<data_dir>/cli-daemon.json`, readable
//! only by the current user. A client sends one JSON line
//! `{"token","command","sync_timeout"}`; the server checks the token
//! (constant time) and answers with JSON lines ([`Reply`]), the last one
//! being `ok` or `err`. Requests with a wrong token get
//! `{"type":"err","error":{"code":"unauthorized",…}}` and the connection is
//! closed without running anything. If the client disconnects, the command
//! running for it is aborted.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

use crate::cli::Command;
use crate::output::{exit, CliError, Output};

/// Name of the discovery file inside the data directory.
pub const DAEMON_FILE: &str = "cli-daemon.json";
/// Upper bound of one request line (text messages are at most 1 MiB).
const MAX_REQUEST: usize = 4 << 20;

/// Contents of the discovery file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DaemonInfo {
    /// Loopback port.
    pub port: u16,
    /// Hex token clients must present.
    pub token: String,
    /// Process id of the running process (informational).
    pub pid: u32,
}

/// One request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    /// Token from the discovery file.
    pub token: String,
    /// Command to run.
    pub command: Command,
    /// `--sync-timeout` of the client.
    pub sync_timeout: u64,
}

/// One reply line.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Reply {
    /// Intermediate result line for stdout (`json` is printed with `--json`).
    Out {
        /// Human text.
        human: String,
        /// JSON line, if any.
        json: Option<Value>,
    },
    /// Progress line for stderr (human mode only).
    Progress {
        /// Human text.
        human: String,
    },
    /// Final success.
    Ok {
        /// Result.
        output: Output,
    },
    /// Final failure.
    Err {
        /// Error.
        error: CliError,
    },
}

/// Boxed future returned by a [`Handler`].
pub type BoxFuture = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;
/// Executes an authenticated request, sending replies (ending with `Ok` or
/// `Err`) to the channel.
pub type Handler = Arc<dyn Fn(Request, mpsc::UnboundedSender<Reply>) -> BoxFuture + Send + Sync>;

/// New random 256-bit hex token.
pub fn new_token() -> std::io::Result<String> {
    let mut b = [0u8; 32];
    getrandom::getrandom(&mut b).map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn token_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Binds the loopback listener.
pub async fn bind() -> std::io::Result<TcpListener> {
    TcpListener::bind(("127.0.0.1", 0)).await
}

/// Accept loop. Runs until the task is dropped / aborted.
pub async fn serve(listener: TcpListener, token: String, handler: Handler) {
    let token = Arc::new(token);
    loop {
        let Ok((stream, peer)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        if !peer.ip().is_loopback() {
            continue;
        }
        let token = token.clone();
        let handler = handler.clone();
        tokio::spawn(async move {
            let _ = serve_one(stream, &token, handler).await;
        });
    }
}

async fn write_reply(w: &mut (impl AsyncWriteExt + Unpin), r: &Reply) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(r).map_err(std::io::Error::other)?;
    line.push(b'\n');
    w.write_all(&line).await?;
    w.flush().await
}

async fn serve_one(stream: TcpStream, token: &str, handler: Handler) -> std::io::Result<()> {
    let _ = stream.set_nodelay(true);
    let (rd, mut wr) = stream.into_split();
    let mut rd = BufReader::new(rd);
    let mut line = Vec::new();
    let read = tokio::time::timeout(
        Duration::from_secs(10),
        (&mut rd)
            .take(MAX_REQUEST as u64)
            .read_until(b'\n', &mut line),
    )
    .await;
    if !matches!(read, Ok(Ok(n)) if n > 0) {
        return Ok(());
    }
    let req: Request = match serde_json::from_slice(&line) {
        Ok(r) => r,
        Err(e) => {
            // Do not reveal anything beyond "bad request"; check the token
            // first if it can be found.
            let v: Option<Value> = serde_json::from_slice(&line).ok();
            let tok_ok = v
                .as_ref()
                .and_then(|v| v.get("token"))
                .and_then(|t| t.as_str())
                .is_some_and(|t| token_eq(t, token));
            let error = if tok_ok {
                CliError::new(
                    "channel",
                    format!("常驻进程无法理解该请求（版本不一致？）：{e}"),
                    exit::CHANNEL,
                )
            } else {
                unauthorized()
            };
            return write_reply(&mut wr, &Reply::Err { error }).await;
        }
    };
    if !token_eq(&req.token, token) {
        return write_reply(
            &mut wr,
            &Reply::Err {
                error: unauthorized(),
            },
        )
        .await;
    }
    let (tx, mut rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(handler(req, tx));
    let abort = task.abort_handle();
    let mut probe = [0u8; 64];
    loop {
        tokio::select! {
            r = rx.recv() => match r {
                Some(reply) => {
                    let last = matches!(reply, Reply::Ok { .. } | Reply::Err { .. });
                    if write_reply(&mut wr, &reply).await.is_err() {
                        abort.abort();
                        break;
                    }
                    if last { break; }
                }
                None => break,
            },
            n = rd.read(&mut probe) => {
                if matches!(n, Ok(0) | Err(_)) {
                    // Client went away: stop whatever it was waiting for.
                    abort.abort();
                    break;
                }
            }
        }
    }
    let _ = wr.shutdown().await;
    Ok(())
}

fn unauthorized() -> CliError {
    CliError::new(
        "unauthorized",
        "本机通道拒绝了请求：令牌不正确",
        exit::CHANNEL,
    )
}

/// Error type of [`call`].
#[derive(Debug)]
pub enum CallError {
    /// Could not connect at all (no process listening): treat the discovery
    /// file as stale.
    Unreachable(std::io::Error),
    /// Connected, but the conversation failed.
    Broken(String),
}

/// Sends one request and feeds every reply to `on_reply`. Returns the final
/// reply.
pub async fn call(
    port: u16,
    req: &Request,
    mut on_reply: impl FnMut(&Reply),
) -> Result<Reply, CallError> {
    let stream = tokio::time::timeout(
        Duration::from_secs(3),
        TcpStream::connect(("127.0.0.1", port)),
    )
    .await
    .map_err(|_| CallError::Unreachable(std::io::ErrorKind::TimedOut.into()))?
    .map_err(CallError::Unreachable)?;
    let _ = stream.set_nodelay(true);
    let (rd, mut wr) = stream.into_split();
    let mut line = serde_json::to_vec(req).map_err(|e| CallError::Broken(e.to_string()))?;
    line.push(b'\n');
    wr.write_all(&line)
        .await
        .map_err(|e| CallError::Broken(e.to_string()))?;
    let mut lines = BufReader::new(rd).lines();
    loop {
        let l = lines
            .next_line()
            .await
            .map_err(|e| CallError::Broken(e.to_string()))?
            .ok_or_else(|| CallError::Broken("常驻进程提前关闭了连接".into()))?;
        let reply: Reply = serde_json::from_str(&l)
            .map_err(|e| CallError::Broken(format!("无法解析回复：{e}")))?;
        on_reply(&reply);
        if matches!(reply, Reply::Ok { .. } | Reply::Err { .. }) {
            return Ok(reply);
        }
    }
}

/// Path of the discovery file.
pub fn daemon_file(data_dir: &Path) -> PathBuf {
    data_dir.join(DAEMON_FILE)
}

/// Reads the discovery file, if any.
pub fn read_daemon_file(data_dir: &Path) -> Option<DaemonInfo> {
    let bytes = std::fs::read(daemon_file(data_dir)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Writes the discovery file with owner-only permissions (atomically via a
/// temporary file whose permissions are restricted before the token is
/// written).
pub fn write_daemon_file(data_dir: &Path, info: &DaemonInfo) -> std::io::Result<()> {
    let tmp = data_dir.join(format!("{DAEMON_FILE}.tmp"));
    let _ = std::fs::remove_file(&tmp);
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let file = opts.open(&tmp)?;
        drop(file);
    }
    restrict_permissions(&tmp)?;
    let body = serde_json::to_vec(info).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, daemon_file(data_dir))
}

/// Removes the discovery file if it still describes `token`.
pub fn remove_daemon_file(data_dir: &Path, token: &str) {
    if let Some(info) = read_daemon_file(data_dir) {
        if info.token == token {
            let _ = std::fs::remove_file(daemon_file(data_dir));
        }
    }
}

#[cfg(windows)]
fn restrict_permissions(path: &Path) -> std::io::Result<()> {
    // Remove inherited ACEs and grant only the current user full control.
    let user = std::env::var("USERNAME").map_err(std::io::Error::other)?;
    let domain = std::env::var("USERDOMAIN").ok();
    let principal = match domain {
        Some(d) if !d.is_empty() => format!("{d}\\{user}"),
        _ => user,
    };
    let status = std::process::Command::new("icacls")
        .arg(path)
        .arg("/inheritance:r")
        .arg("/grant:r")
        .arg(format!("{principal}:F"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "icacls failed to restrict {}",
            path.display()
        )))
    }
}

#[cfg(not(windows))]
fn restrict_permissions(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn echo_handler(counter: Arc<AtomicUsize>) -> Handler {
        Arc::new(move |req: Request, tx: mpsc::UnboundedSender<Reply>| {
            let counter = counter.clone();
            Box::pin(async move {
                counter.fetch_add(1, Ordering::SeqCst);
                let _ = tx.send(Reply::Progress {
                    human: "working".into(),
                });
                let _ = tx.send(Reply::Ok {
                    output: Output::new(serde_json::to_value(&req.command).unwrap(), "done"),
                });
            })
        })
    }

    async fn start(counter: Arc<AtomicUsize>) -> (u16, String, tokio::task::JoinHandle<()>) {
        let listener = bind().await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let token = new_token().unwrap();
        let task = tokio::spawn(serve(listener, token.clone(), echo_handler(counter)));
        (port, token, task)
    }

    #[tokio::test]
    async fn correct_token_is_served() {
        let counter = Arc::new(AtomicUsize::new(0));
        let (port, token, task) = start(counter.clone()).await;
        let mut seen = Vec::new();
        let req = Request {
            token,
            command: Command::Info,
            sync_timeout: 5,
        };
        let last = call(port, &req, |r| seen.push(r.clone())).await.unwrap();
        assert_eq!(seen.len(), 2);
        match last {
            Reply::Ok { output } => assert_eq!(output.data["cmd"], "info"),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(counter.load(Ordering::SeqCst), 1);
        task.abort();
    }

    #[tokio::test]
    async fn wrong_token_is_rejected_without_running() {
        let counter = Arc::new(AtomicUsize::new(0));
        let (port, token, task) = start(counter.clone()).await;
        let mut bad = token.clone();
        bad.replace_range(0..1, if token.starts_with('0') { "1" } else { "0" });
        for t in [bad, String::new(), "x".repeat(64), format!("{token}0")] {
            let req = Request {
                token: t,
                command: Command::Stop,
                sync_timeout: 5,
            };
            match call(port, &req, |_| {}).await.unwrap() {
                Reply::Err { error } => {
                    assert_eq!(error.code, "unauthorized");
                    assert_eq!(error.exit, exit::CHANNEL);
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(counter.load(Ordering::SeqCst), 0);
        task.abort();
    }

    #[tokio::test]
    async fn garbage_is_rejected() {
        let counter = Arc::new(AtomicUsize::new(0));
        let (port, _token, task) = start(counter.clone()).await;
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(b"{\"token\":\"nope\",\"command\":{\"cmd\":\"bogus\"}}\n")
            .await
            .unwrap();
        let mut buf = String::new();
        s.read_to_string(&mut buf).await.unwrap();
        let r: Reply = serde_json::from_str(buf.trim()).unwrap();
        assert!(matches!(r, Reply::Err { error } if error.code == "unauthorized"));
        assert_eq!(counter.load(Ordering::SeqCst), 0);
        task.abort();
    }

    #[test]
    fn discovery_file_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let info = DaemonInfo {
            port: 4242,
            token: new_token().unwrap(),
            pid: 7,
        };
        write_daemon_file(dir.path(), &info).unwrap();
        assert_eq!(read_daemon_file(dir.path()), Some(info.clone()));
        remove_daemon_file(dir.path(), "other");
        assert!(read_daemon_file(dir.path()).is_some());
        remove_daemon_file(dir.path(), &info.token);
        assert!(read_daemon_file(dir.path()).is_none());
    }

    #[test]
    fn token_compare() {
        assert!(token_eq("abc", "abc"));
        assert!(!token_eq("abc", "abd"));
        assert!(!token_eq("abc", "abcd"));
        assert_eq!(new_token().unwrap().len(), 64);
    }
}
