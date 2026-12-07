//! A session's MCP server becomes the build installed under it (issue #52), without the client
//! losing a request or noticing anything but a changed tool list.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Mutex};
use std::time::Duration;

/// One at a time: a child forked by one test could hold the other's new build open for writing
/// for an instant, and Linux refuses to run a file open for writing.
static ONE: Mutex<()> = Mutex::new(());

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dispatch-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Put a copy of the built binary at `to` the way an update does: written beside it, renamed over.
fn install(to: &Path) {
    let next = to.with_extension("next");
    std::fs::copy(env!("CARGO_BIN_EXE_dispatch"), &next).unwrap();
    std::fs::rename(&next, to).unwrap();
}

#[test]
fn a_running_server_becomes_the_build_installed_under_it() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("mcp-switch");
    let bin = dir.join("dispatch");
    install(&bin);
    let mut child = Command::new(&bin)
        .arg("mcp")
        .env("DISPATCH_HOME", dir.join("home"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if tx.send(serde_json::from_str::<serde_json::Value>(&line).unwrap()).is_err() {
                break;
            }
        }
    });
    let next = || rx.recv_timeout(Duration::from_secs(20)).expect("an answer");

    writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2025-06-18"}}}}"#).unwrap();
    assert_eq!(next()["id"], 1);
    writeln!(stdin, r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#).unwrap();
    writeln!(stdin, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list"}}"#).unwrap();
    assert_eq!(next()["id"], 2);

    // a new build arrives; the next two requests come in one write
    std::thread::sleep(Duration::from_millis(20));
    install(&bin);
    stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ping\"}\n{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"ping\"}\n").unwrap();
    stdin.flush().unwrap();
    let told = next();
    assert_eq!(told["method"], "notifications/tools/list_changed", "{told}");
    assert_eq!(next()["id"], 3);
    assert_eq!(next()["id"], 4);

    // the same process, now running the new file; no further switch without a further update
    assert_eq!(child.id(), pid);
    writeln!(stdin, r#"{{"jsonrpc":"2.0","id":5,"method":"ping"}}"#).unwrap();
    assert_eq!(next()["id"], 5);
    drop(stdin);
    assert!(child.wait().unwrap().success());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_build_that_does_not_run_is_not_switched_to() {
    use std::os::unix::fs::PermissionsExt;
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("mcp-broken");
    let bin = dir.join("dispatch");
    install(&bin);
    let mut child = Command::new(&bin)
        .arg("mcp")
        .env("DISPATCH_HOME", dir.join("home"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();

    // half an update: something is at the path, and it does not run
    let next = bin.with_extension("next");
    std::fs::write(&next, b"#!/bin/sh\nexit 3\n").unwrap();
    std::fs::set_permissions(&next, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::rename(&next, &bin).unwrap();
    writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"ping"}}"#).unwrap();
    out.read_line(&mut line).unwrap();
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["id"], 1, "the old build answers: {line}");
    drop(stdin);
    assert!(child.wait().unwrap().success());
    let _ = std::fs::remove_dir_all(&dir);
}
