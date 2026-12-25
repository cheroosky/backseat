//! Runs the real program. Needs bubblewrap, and a systemd login session for
//! the freezing test, which is skipped without one.

use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};
use std::{fs, thread};

fn backseat() -> Command {
    Command::new(env!("CARGO_BIN_EXE_backseat"))
}

fn sh(script: &str, options: &[&str]) -> Output {
    backseat()
        .args(["--no-pause"])
        .args(options)
        .args(["--", "sh", "-c", script])
        .env("WAYLAND_DISPLAY", "wayland-0")
        .env("DISPLAY", ":0")
        .output()
        .unwrap()
}

fn text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("backseat-it-{}-{name}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn passes_on_output_and_exit_code() {
    let output = sh("echo hi; exit 7", &[]);
    assert_eq!(text(&output), "hi", "{output:?}");
    assert_eq!(output.status.code(), Some(7));
}

#[test]
fn cannot_reach_the_desktop() {
    let output = sh(
        "echo \"[$DISPLAY$WAYLAND_DISPLAY]\" $(ls -A /run/user/$(id -u) | wc -l) $(ls /dev/dri 2>/dev/null | wc -l) $(nice) $(nproc)",
        &["--cores", "1"],
    );
    assert_eq!(text(&output), "[] 0 0 19 1", "{output:?}");
}

#[test]
fn no_net_leaves_only_loopback() {
    let output = sh(
        "tail -n +3 /proc/net/dev | cut -d: -f1 | tr -d ' '",
        &["--no-net"],
    );
    assert_eq!(text(&output), "lo", "{output:?}");
}

#[test]
fn own_mistakes_exit_with_125() {
    let output = backseat().arg("--nope").output().unwrap();
    assert_eq!(output.status.code(), Some(125));
}

fn wait_until(what: &str, mut check: impl FnMut() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "timed out: {what}"
        );
        thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn freezes_while_a_game_runs_and_goes_on_after() {
    let session = Command::new("systemd-run")
        .args(["--user", "--scope", "--quiet", "true"])
        .stderr(Stdio::null())
        .status();
    if !session.is_ok_and(|s| s.success()) {
        assert!(
            std::env::var_os("BACKSEAT_NEED_SESSION").is_none(),
            "there is no systemd login session"
        );
        eprintln!("skipped, there is no systemd login session");
        return;
    }

    let folder = Folder::new("freeze");
    let ticks = folder.0.join("ticks");
    let count = || fs::read(&ticks).map_or(0, |t| t.len());
    let game = format!("fakegame{}", std::process::id());
    let game_path = folder.0.join(&game);
    // A real game may be running on the machine of whoever runs this test
    let mut command = backseat();
    for other in
        String::from_utf8_lossy(&backseat().arg("--games").output().unwrap().stdout).lines()
    {
        command.args(["--ignore", other]);
    }
    let _job = Running(
        command
            .args(["--resume-after", "1", "--game", &game, "--", "sh", "-c"])
            .arg("while :; do printf x >> \"$0\"; sleep 0.05; done")
            .arg(&ticks)
            .spawn()
            .unwrap(),
    );
    wait_until("the command starts", || count() > 5);

    fs::write(&game_path, "#!/bin/sh\nwhile :; do sleep 0.1; done\n").unwrap();
    let playing = Running(Command::new("sh").arg(&game_path).spawn().unwrap());
    wait_until("the command freezes", || {
        let before = count();
        thread::sleep(Duration::from_millis(500));
        count() == before
    });
    let frozen_at = count();
    thread::sleep(Duration::from_secs(2));
    assert_eq!(count(), frozen_at, "still running during the game");

    drop(playing);
    wait_until("the command goes on", || count() > frozen_at + 5);

    // Stopping backseat while frozen must not leave the command behind
    let _playing = Running(Command::new("sh").arg(&game_path).spawn().unwrap());
    wait_until("the command freezes again", || {
        let before = count();
        thread::sleep(Duration::from_millis(500));
        count() == before
    });
    drop(_job);
    let marker = ticks.to_string_lossy().into_owned();
    wait_until("the frozen command is gone", || {
        !fs::read_dir("/proc").unwrap().flatten().any(|e| {
            fs::read(e.path().join("cmdline"))
                .is_ok_and(|c| String::from_utf8_lossy(&c).contains(&marker))
        })
    });
}
