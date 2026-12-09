//! Local Unix domain socket (`0600`, zero network ports — Invariant I9) for `szctl` remote control.
//! Threading: background listener thread ONLY reads/writes socket frames and passes requests over
//! an `mpsc` channel; the Main thread drains and executes all mutations (single writer — Invariant I6).

use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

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

impl ControlServer {
    pub fn start_at(path: PathBuf) -> std::io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let _ = fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
        listener.set_nonblocking(true)?;

        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_bg = Arc::clone(&shutdown);
        let (tx, rx) = mpsc::channel::<ControlRequest>();

        let thread = thread::spawn(move || {
            while !shutdown_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        let mut line = String::new();
                        let read_ok = {
                            let mut reader = BufReader::new(&stream);
                            reader.read_line(&mut line).is_ok()
                        };
                        if !read_ok || line.trim().is_empty() {
                            continue;
                        }
                        let (reply_tx, reply_rx) = mpsc::channel::<String>();
                        if tx
                            .send(ControlRequest {
                                raw_json: line,
                                reply: reply_tx,
                            })
                            .is_err()
                        {
                            break;
                        }
                        let response = reply_rx
                            .recv_timeout(Duration::from_secs(3))
                            .unwrap_or_else(|_| {
                                r#"{"ok":false,"error":"main thread did not respond in time"}"#
                                    .to_owned()
                            });
                        let _ = writeln!(stream, "{response}");
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(20));
                    }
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
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        let _ = fs::remove_file(&self.path);
    }
}
