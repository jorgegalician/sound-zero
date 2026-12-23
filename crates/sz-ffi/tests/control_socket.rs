//! `control.sock` lifecycle: single-instance probing, stale-socket replacement, blocking client
//! I/O on accepted streams, no head-of-line blocking, and non-stalling shutdown.

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use sz_ffi::control_server::ControlServer;

const REQUEST: &str = r#"{"op":"status"}"#;

fn unique_sock(tag: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("sz-{tag}-{nonce}.sock"))
}

/// Sends one request and returns the server's reply, which echoes it.
fn roundtrip(path: &Path, server: &ControlServer) -> Result<String, String> {
    let client_path = path.to_path_buf();
    let client = std::thread::spawn(move || -> Result<String, String> {
        let mut s = UnixStream::connect(&client_path).map_err(|e| e.to_string())?;
        s.set_read_timeout(Some(Duration::from_secs(3)))
            .map_err(|e| e.to_string())?;
        writeln!(s, "{REQUEST}").map_err(|e| e.to_string())?;
        let mut line = String::new();
        BufReader::new(s)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        Ok(line)
    });
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && server.drain_with(str::to_owned) == 0 {
        std::thread::sleep(Duration::from_millis(10));
    }
    client.join().map_err(|_| "client panicked".to_owned())?
}

#[test]
fn the_socket_is_owner_only_i9() -> Result<(), String> {
    let path = unique_sock("mode");
    let _server = ControlServer::start_at(path.clone()).map_err(|e| e.to_string())?;
    let mode = std::fs::metadata(&path).map_err(|e| e.to_string())?.mode();
    assert_eq!(mode & 0o777, 0o600);
    Ok(())
}

#[test]
fn second_instance_refuses_to_steal_a_live_socket() -> Result<(), String> {
    let path = unique_sock("live");
    let first = ControlServer::start_at(path.clone()).map_err(|e| e.to_string())?;
    let second = ControlServer::start_at(path.clone());
    assert_eq!(
        second.map(|_| ()).map_err(|e| e.kind()),
        Err(ErrorKind::AddrInUse)
    );
    assert!(roundtrip(&path, &first)?.contains(REQUEST));
    drop(first);
    assert!(!path.exists());
    Ok(())
}

#[test]
fn stale_socket_file_from_a_crashed_run_is_replaced() -> Result<(), String> {
    let path = unique_sock("stale");
    drop(UnixListener::bind(&path).map_err(|e| e.to_string())?);
    assert!(path.exists(), "stale socket file must exist before restart");
    let server = ControlServer::start_at(path.clone()).map_err(|e| e.to_string())?;
    assert!(roundtrip(&path, &server)?.contains(REQUEST));
    Ok(())
}

#[test]
fn idle_client_does_not_block_others_and_drop_does_not_stall() -> Result<(), String> {
    let path = unique_sock("hol");
    let server = ControlServer::start_at(path.clone()).map_err(|e| e.to_string())?;
    // A connected-but-silent client must not starve a real request (head-of-line blocking).
    let _idle = UnixStream::connect(&path).map_err(|e| e.to_string())?;
    let started = Instant::now();
    assert!(roundtrip(&path, &server)?.contains(REQUEST));
    assert!(started.elapsed() < Duration::from_secs(1));

    // A request the Main thread never answers must not hold up shutdown for the reply timeout.
    let mut pending = UnixStream::connect(&path).map_err(|e| e.to_string())?;
    writeln!(pending, "{REQUEST}").map_err(|e| e.to_string())?;
    std::thread::sleep(Duration::from_millis(100));
    let dropping = Instant::now();
    drop(server);
    assert!(
        dropping.elapsed() < Duration::from_millis(500),
        "ControlServer::drop stalled for {:?}",
        dropping.elapsed()
    );
    Ok(())
}
