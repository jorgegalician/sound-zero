//! Local Unix domain socket (`0600`, zero network ports — Invariant I9) for `szctl` remote control.
//! Threading: a background listener thread accepts connections and hands each one to a short-lived,
//! capped handler thread that ONLY reads/writes socket frames and passes requests over an `mpsc`
//! channel; the Main thread drains and executes all mutations (single writer — Invariant I6).

use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const IO_TIMEOUT: Duration = Duration::from_secs(2);
const REPLY_TIMEOUT: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(20);
const MAX_CONCURRENT_CLIENTS: usize = 4;

pub(crate) struct ControlRequest {
    pub raw_json: String,
    pub reply: Sender<String>,
}

/// Owner-only (`0600`) Unix domain socket control server drained on the Main thread.
pub struct ControlServer {
    path: PathBuf,
    shutdown: Arc<AtomicBool>,
    rx: Receiver<ControlRequest>,
    thread: Option<JoinHandle<()>>,
}

impl core::fmt::Debug for ControlServer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ControlServer")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// Binds the socket inside a fresh `0700` directory, tightens it to `0600`, then atomically
/// renames it onto `path`: the socket is never reachable at a permissive mode (no bind/chmod race).
fn bind_private(path: &Path) -> std::io::Result<UnixListener> {
    static NEXT_STAGING: AtomicUsize = AtomicUsize::new(0);
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let nonce = NEXT_STAGING.fetch_add(1, Ordering::Relaxed);
    let staging = parent.join(format!(".szctl-{}-{nonce}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&staging)?;
    let staged_sock = staging.join("s");
    let bound = UnixListener::bind(&staged_sock).and_then(|l| {
        fs::set_permissions(&staged_sock, fs::Permissions::from_mode(0o600))?;
        fs::rename(&staged_sock, path)?;
        Ok(l)
    });
    let _ = fs::remove_file(&staged_sock);
    let _ = fs::remove_dir(&staging);
    bound
}

fn serve_client(
    mut stream: UnixStream,
    tx: &Sender<ControlRequest>,
    shutdown: &AtomicBool,
) -> Option<()> {
    // BSD `accept()` inherits `O_NONBLOCK` from the listener; timeouts only apply to blocking fds.
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(IO_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(IO_TIMEOUT)).ok()?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).ok()?;
    if line.trim().is_empty() {
        return None;
    }
    let (reply_tx, reply_rx) = mpsc::channel::<String>();
    tx.send(ControlRequest {
        raw_json: line,
        reply: reply_tx,
    })
    .ok()?;
    let deadline = Instant::now() + REPLY_TIMEOUT;
    let response = loop {
        match reply_rx.recv_timeout(POLL) {
            Ok(r) => break r,
            Err(RecvTimeoutError::Timeout)
                if Instant::now() < deadline && !shutdown.load(Ordering::Relaxed) => {}
            Err(_) => {
                break r#"{"ok":false,"error":"main thread did not respond in time"}"#.to_owned();
            }
        }
    };
    writeln!(stream, "{response}").ok()?;
    stream.flush().ok()
}

impl ControlServer {
    /// Starts the server. Fails with `AddrInUse` (leaving the socket untouched) when another live
    /// instance already answers on `path`; a stale socket file from a crashed run is replaced.
    pub fn start_at(path: PathBuf) -> std::io::Result<Self> {
        if UnixStream::connect(&path).is_ok() {
            return Err(std::io::Error::new(
                ErrorKind::AddrInUse,
                "another Sound Zero instance owns control.sock",
            ));
        }
        let listener = bind_private(&path)?;
        listener.set_nonblocking(true)?;

        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_bg = Arc::clone(&shutdown);
        let (tx, rx) = mpsc::channel::<ControlRequest>();
        let active = Arc::new(AtomicUsize::new(0));

        let thread = thread::spawn(move || {
            while !shutdown_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        if active.fetch_add(1, Ordering::AcqRel) >= MAX_CONCURRENT_CLIENTS {
                            active.fetch_sub(1, Ordering::AcqRel);
                            continue;
                        }
                        let (tx, shutdown, slot) =
                            (tx.clone(), Arc::clone(&shutdown_bg), Arc::clone(&active));
                        let spawned = thread::Builder::new()
                            .name("sz-control-client".to_owned())
                            .spawn(move || {
                                let _ = serve_client(stream, &tx, &shutdown);
                                slot.fetch_sub(1, Ordering::AcqRel);
                            });
                        if spawned.is_err() {
                            active.fetch_sub(1, Ordering::AcqRel);
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => thread::sleep(POLL),
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            path,
            shutdown,
            rx,
            thread: Some(thread),
        })
    }

    pub(crate) fn try_recv(&self) -> Option<ControlRequest> {
        self.rx.try_recv().ok()
    }

    /// Drains all pending requests using `handler`, returning how many were handled.
    pub fn drain_with<F: FnMut(&str) -> String>(&self, mut handler: F) -> usize {
        let mut count = 0;
        while let Some(req) = self.try_recv() {
            let reply = handler(&req.raw_json);
            let _ = req.reply.send(reply);
            count += 1;
        }
        count
    }
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        // Dropping queued requests disconnects their reply channels so handlers exit immediately.
        while self.rx.try_recv().is_ok() {}
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        let _ = fs::remove_file(&self.path);
    }
}
