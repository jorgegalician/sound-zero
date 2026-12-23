//! Local Unix domain socket (`0600`, zero network ports — Invariant I9) for `szctl` remote control.
//! Threading: a background listener thread accepts connections and hands each one to a short-lived,
//! capped handler thread that ONLY reads/writes socket frames and passes requests over an `mpsc`
//! channel; the Main thread drains and executes all mutations (single writer — Invariant I6).

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const IO_TIMEOUT: Duration = Duration::from_secs(2);
const REPLY_TIMEOUT: Duration = Duration::from_secs(3);
/// How often a handler waiting for Main's reply checks for shutdown.
const POLL: Duration = Duration::from_millis(20);
const MAX_CONCURRENT_CLIENTS: usize = 4;
const MAX_REQUEST_BYTES: u64 = 64 * 1024;
const LOCK_EX_NB: i32 = 2 | 4; // LOCK_EX (2) | LOCK_NB (4) on macOS/BSD

unsafe extern "C" {
    fn geteuid() -> u32;
    fn getpeereid(fd: i32, euid: *mut u32, egid: *mut u32) -> i32;
    fn flock(fd: i32, operation: i32) -> i32;
    fn poll(fds: *mut PollFd, count: u32, timeout_ms: i32) -> i32;
}

/// `struct pollfd`.
#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

/// Sleeps until a client connects (`true`) or the other end of `stop` is dropped (`false`).
fn wait_for_client(listener: &UnixListener, stop: &UnixStream) -> bool {
    const POLLIN: i16 = 1;
    let mut fds = [listener.as_raw_fd(), stop.as_raw_fd()].map(|fd| PollFd {
        fd,
        events: POLLIN,
        revents: 0,
    });
    loop {
        let ready = unsafe { poll(fds.as_mut_ptr(), 2, -1) };
        if ready < 0 && std::io::Error::last_os_error().kind() == ErrorKind::Interrupted {
            continue;
        }
        let [_, stop] = &fds;
        return ready > 0 && stop.revents == 0;
    }
}

pub(crate) struct ControlRequest {
    pub raw_json: String,
    pub reply: Sender<String>,
}

/// Owner-only (`0600`) Unix domain socket control server drained on the Main thread.
pub struct ControlServer {
    path: PathBuf,
    _lock_file: Option<File>,
    shutdown: Arc<AtomicBool>,
    /// Dropping this end wakes the listener thread, which then exits.
    stop: Option<UnixStream>,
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

fn peer_is_same_user(stream: &UnixStream) -> bool {
    let mut peer_user: u32 = u32::MAX;
    let mut peer_group: u32 = u32::MAX;
    let rc = unsafe { getpeereid(stream.as_raw_fd(), &raw mut peer_user, &raw mut peer_group) };
    rc == 0 && peer_user == unsafe { geteuid() }
}

pub(crate) fn acquire_startup_lock(sock_path: &Path) -> std::io::Result<File> {
    let parent = sock_path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut lock_os = sock_path.as_os_str().to_os_string();
    lock_os.push(".lock");
    let lock_path = PathBuf::from(lock_os);
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .open(&lock_path)?;
    if unsafe { flock(file.as_raw_fd(), LOCK_EX_NB) } != 0 {
        return Err(std::io::Error::new(
            ErrorKind::AddrInUse,
            "another Sound Zero instance holds control.sock.lock",
        ));
    }
    Ok(file)
}

fn serve_client(
    mut stream: UnixStream,
    tx: &Sender<ControlRequest>,
    shutdown: &AtomicBool,
) -> Option<()> {
    if !peer_is_same_user(&stream) {
        return None;
    }
    // BSD `accept()` inherits `O_NONBLOCK` from the listener; timeouts only apply to blocking fds.
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(IO_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(IO_TIMEOUT)).ok()?;
    let mut line = String::new();
    let mut capped = BufReader::new(&stream).take(MAX_REQUEST_BYTES + 1);
    let n = capped.read_line(&mut line).ok()?;
    if n == 0 || line.trim().is_empty() {
        return None;
    }
    if u64::try_from(line.len()).unwrap_or(u64::MAX) > MAX_REQUEST_BYTES || !line.ends_with('\n') {
        let _ = writeln!(
            stream,
            r#"{{"ok":false,"error":"request too large or unterminated"}}"#
        );
        let _ = stream.flush();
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
    /// Starts the server. Acquires an exclusive `flock` startup guard and fails with `AddrInUse`
    /// when another live instance already owns `path`; a stale socket from a crash is replaced.
    pub fn start_at(path: PathBuf) -> std::io::Result<Self> {
        let lock_file = acquire_startup_lock(&path)?;
        Self::start_locked(path, Some(lock_file))
    }

    /// Starts the server when the caller already holds `acquire_startup_lock(&path)`.
    pub(crate) fn start_locked(path: PathBuf, lock_file: Option<File>) -> std::io::Result<Self> {
        if UnixStream::connect(&path).is_ok() {
            return Err(std::io::Error::new(
                ErrorKind::AddrInUse,
                "another Sound Zero instance owns control.sock",
            ));
        }
        let listener = bind_private(&path)?;
        listener.set_nonblocking(true)?;
        let (stop, stopped) = UnixStream::pair()?;

        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_bg = Arc::clone(&shutdown);
        let (tx, rx) = mpsc::channel::<ControlRequest>();
        let active = Arc::new(AtomicUsize::new(0));

        let thread = thread::spawn(move || {
            while wait_for_client(&listener, &stopped) {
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
                    // The client gave up between the wait and the accept.
                    Err(e)
                        if matches!(
                            e.kind(),
                            ErrorKind::WouldBlock
                                | ErrorKind::Interrupted
                                | ErrorKind::ConnectionAborted
                        ) => {}
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            path,
            _lock_file: lock_file,
            shutdown,
            stop: Some(stop),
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
        self.stop = None;
        // Dropping queued requests disconnects their reply channels so handlers exit immediately.
        while self.rx.try_recv().is_ok() {}
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        let _ = fs::remove_file(&self.path);
    }
}
