mod cli;
mod freezer;
mod games;
mod seal;

use std::os::unix::fs::MetadataExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, ExitCode, ExitStatus};
use std::time::{Duration, Instant};
use std::{fs, thread};

use cli::{Action, Options};
use freezer::{Decider, Freezer};
use games::Finder;
use seal::System;

const TICK: Duration = Duration::from_millis(100);
const LOOK_FOR_GAMES: Duration = Duration::from_secs(1);

fn main() -> ExitCode {
    let result = match cli::parse(std::env::args().skip(1)) {
        Ok(Action::Help) => {
            print!("{}", cli::HELP);
            Ok(0)
        }
        Ok(Action::Version) => {
            println!("backseat {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        Ok(Action::Games(options)) => {
            for game in Finder::new(&options.games, &options.ignore).running() {
                println!("{game}");
            }
            Ok(0)
        }
        Ok(Action::Run(options)) => run(&options),
        Err(error) => Err(error),
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("backseat: {error}");
            ExitCode::from(125)
        }
    }
}

fn run(options: &Options) -> Result<u8, String> {
    let mut needed = vec!["nice", "ionice", "taskset", "bwrap"];
    if options.pause {
        needed.push("systemd-run");
    }
    if options.screen.is_some() {
        needed.push("xvfb-run");
    }
    let missing: Vec<_> = needed.into_iter().filter(|p| !installed(p)).collect();
    if !missing.is_empty() {
        // Running it unprotected would be worse than not running it
        return Err(format!("please install: {}", missing.join(", ")));
    }

    let scope = format!("backseat-{}.scope", std::process::id());
    let finder = Finder::new(&options.games, &options.ignore).without_scope(&scope);
    let say = |text: String| {
        if !options.quiet {
            eprintln!("backseat: {text}");
        }
    };

    // Do not even start while a game is running
    let mut decider = Decider::new(options.resume_after);
    let started = Instant::now();
    if options.pause {
        let mut told = false;
        loop {
            let playing = finder.running();
            if !decider.update(started.elapsed().as_secs(), !playing.is_empty()) {
                break;
            }
            if !told {
                say(format!("waiting for {} to close", list(&playing)));
                told = true;
            }
            thread::sleep(LOOK_FOR_GAMES);
        }
    }

    let line = seal::wrap(options, &system()?, options.pause.then_some(scope.as_str()));
    let mut child = Command::new(&line[0])
        .args(&line[1..])
        .spawn()
        .map_err(|e| format!("could not start {}: {e}", line[0]))?;

    let mut freezer = None;
    let mut frozen = false;
    let mut looked = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return Ok(exit_code(status));
        }
        if options.pause && looked.elapsed() >= LOOK_FOR_GAMES {
            looked = Instant::now();
            if freezer.is_none() {
                freezer = Freezer::find(child.id(), &scope);
            }
            let playing = finder.running();
            let freeze = decider.update(started.elapsed().as_secs(), !playing.is_empty());
            if let (Some(freezer), true) = (&freezer, freeze != frozen) {
                match freezer.set(freeze) {
                    Ok(()) => {
                        frozen = freeze;
                        say(if freeze {
                            format!("frozen, {} is running", list(&playing))
                        } else {
                            "no game running, going on".into()
                        });
                    }
                    // The command may have ended just now, the next round tells
                    Err(e) if child.try_wait().ok().flatten().is_none() => {
                        say(format!("could not freeze or resume: {e}"));
                    }
                    Err(_) => {}
                }
            }
        }
        thread::sleep(TICK);
    }
}

fn list(games: &std::collections::BTreeSet<String>) -> String {
    games.iter().cloned().collect::<Vec<_>>().join(", ")
}

fn system() -> Result<System, String> {
    let read = |path: &str| fs::read_to_string(path).map_err(|e| format!("{path}: {e}"));
    let status = read("/proc/self/status")?;
    let cpus = status
        .lines()
        .find_map(|l| l.strip_prefix("Cpus_allowed_list:"))
        .map(seal::parse_cpus)
        .unwrap_or_default();
    let uid = fs::metadata("/proc/self").map_err(|e| e.to_string())?.uid();
    let hide = [format!("/run/user/{uid}"), "/tmp/.X11-unix".into()]
        .into_iter()
        .filter(|folder| Path::new(folder).is_dir())
        .collect();
    Ok(System {
        hide,
        cpus,
        has_gpu: Path::new("/dev/dri").exists(),
    })
}

fn installed(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

/// Same as a shell: the code of the command, or 128 plus the signal.
fn exit_code(status: ExitStatus) -> u8 {
    let code = status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0));
    code as u8
}
