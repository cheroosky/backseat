//! Finds running games by looking at /proc.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Programs that are games, or only run while a game does.
const KNOWN: &[&str] = &["sober", "umu-run"];

/// Parts of Wine and Proton that stay around without a game.
const WINE_HELPERS: &[&str] = &[
    "conhost.exe",
    "explorer.exe",
    "iexplore.exe",
    "plugplay.exe",
    "rpcss.exe",
    "services.exe",
    "start.exe",
    "steam.exe",
    "svchost.exe",
    "tabtip.exe",
    "wineboot.exe",
    "winedevice.exe",
    "xalia.exe",
];

pub struct Finder {
    proc: PathBuf,
    games: Vec<String>,
    ignore: Vec<String>,
    own_scope: Option<String>,
}

impl Finder {
    pub fn new(games: &[String], ignore: &[String]) -> Self {
        let lower = |names: &[String]| names.iter().map(|n| n.to_lowercase()).collect();
        Finder {
            proc: "/proc".into(),
            games: lower(games),
            ignore: lower(ignore),
            own_scope: None,
        }
    }

    /// Leaves out everything in this systemd scope. Without this, a command
    /// that starts Wine itself would be frozen by its own process, for good.
    pub fn without_scope(mut self, scope: &str) -> Self {
        self.own_scope = Some(scope.to_string());
        self
    }

    #[cfg(test)]
    fn at(mut self, proc: &Path) -> Self {
        self.proc = proc.into();
        self
    }

    /// Names of the games that are running, without duplicates.
    pub fn running(&self) -> BTreeSet<String> {
        let Ok(entries) = fs::read_dir(&self.proc) else {
            return BTreeSet::new();
        };
        entries
            .flatten()
            .filter(|e| {
                let name = e.file_name();
                name.as_encoded_bytes().iter().all(u8::is_ascii_digit)
            })
            .filter_map(|e| self.check(&e.path()))
            .collect()
    }

    fn check(&self, process: &Path) -> Option<String> {
        // Processes come and go while we look, so a failed read is normal
        let raw = fs::read(process.join("cmdline")).ok()?;
        let mut args: Vec<String> = raw
            .split(|b| *b == 0)
            .map(|arg| String::from_utf8_lossy(arg).into_owned())
            .collect();
        // Sober restarts itself this way, and then only comm has its name
        if args[0] == "/proc/self/exe" {
            let comm = fs::read_to_string(process.join("comm")).ok()?;
            args[0] = comm.trim_end().to_string();
        }
        let game = self.identify(&args)?;
        if self.is_own(process) {
            return None;
        }
        Some(game)
    }

    fn is_own(&self, process: &Path) -> bool {
        let Some(scope) = &self.own_scope else {
            return false;
        };
        fs::read_to_string(process.join("cgroup"))
            .is_ok_and(|text| text.lines().any(|l| l.split('/').any(|part| part == scope)))
    }

    fn identify(&self, args: &[String]) -> Option<String> {
        let program = file_name(args.first()?);
        if program.is_empty() || self.ignore.contains(&program) {
            return None;
        }

        // Steam starts every game as: reaper SteamLaunch AppId=570 -- ...
        if program == "reaper" && args.get(1).is_some_and(|a| a == "SteamLaunch") {
            let id = args.iter().find_map(|a| a.strip_prefix("AppId="))?;
            let name = format!("steam:{id}");
            return (!self.ignore.contains(&name)).then_some(name);
        }

        // Scripts show up as: python3 /usr/bin/umu-run game.exe
        let script = args
            .get(1)
            .filter(|_| is_interpreter(&program))
            .map(|a| file_name(a));
        for name in std::iter::once(&program).chain(script.as_ref()) {
            if self.ignore.contains(name) {
                return None;
            }
            if self.games.contains(name) || KNOWN.contains(&name.as_str()) {
                return Some(name.clone());
            }
        }

        let windows_program = program.ends_with(".exe")
            && !WINE_HELPERS.contains(&program.as_str())
            && !args[0].to_lowercase().starts_with("c:\\windows\\");
        windows_program.then_some(program)
    }
}

fn is_interpreter(program: &str) -> bool {
    ["python", "bash", "sh"].iter().any(|i| {
        program
            .strip_prefix(i)
            .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit() || c == '.'))
    })
}

/// Last part of a Linux or Windows path, in lower case.
fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeProc(PathBuf);

    impl FakeProc {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("backseat-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("self")).unwrap();
            FakeProc(dir)
        }

        fn add(&self, pid: u32, args: &[&str], cgroup: &str) -> &Self {
            let dir = self.0.join(pid.to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("cmdline"), args.join("\0") + "\0").unwrap();
            fs::write(dir.join("cgroup"), format!("0::{cgroup}\n")).unwrap();
            self
        }

        fn find(&self, games: &[&str], ignore: &[&str]) -> Vec<String> {
            let own = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
            Finder::new(&own(games), &own(ignore))
                .without_scope("backseat-1.scope")
                .at(&self.0)
                .running()
                .into_iter()
                .collect()
        }
    }

    impl Drop for FakeProc {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn finds_steam_wine_and_script_launched_games() {
        let proc = FakeProc::new("kinds");
        proc.add(
            10,
            &[
                "/home/me/.steam/reaper",
                "SteamLaunch",
                "AppId=570",
                "--",
                "dota",
            ],
            "/a",
        )
        .add(11, &["C:\\Games\\Some Game\\Game.exe", "-dx12"], "/a")
        .add(12, &["/usr/bin/python3.14", "/usr/bin/umu-run", "x"], "/a")
        .add(13, &["/app/bin/sober"], "/a");
        assert_eq!(
            proc.find(&[], &[]),
            ["game.exe", "sober", "steam:570", "umu-run"]
        );
    }

    #[test]
    fn finds_a_game_that_restarted_itself() {
        let proc = FakeProc::new("restarted");
        for (pid, name) in [(10, "sober\n"), (11, "steam\n")] {
            proc.add(pid, &["/proc/self/exe", "--"], "/a");
            fs::write(proc.0.join(pid.to_string()).join("comm"), name).unwrap();
        }
        assert_eq!(proc.find(&[], &[]), ["sober"]);
    }

    #[test]
    fn leaves_ordinary_programs_alone() {
        let proc = FakeProc::new("ordinary");
        proc.add(10, &["/usr/bin/steam"], "/a")
            .add(11, &["C:\\windows\\system32\\services.exe"], "/a")
            .add(12, &["C:\\windows\\system32\\something.exe"], "/a")
            .add(13, &["Z:\\proton\\steam.exe"], "/a")
            .add(14, &["vim", "/usr/bin/umu-run"], "/a")
            .add(15, &["grep", "SteamLaunch", "AppId=570"], "/a")
            .add(16, &[""], "/a");
        assert!(proc.find(&[], &[]).is_empty());
    }

    #[test]
    fn a_command_does_not_freeze_itself() {
        let proc = FakeProc::new("own");
        proc.add(10, &["Z:\\test.exe"], "/user.slice/backseat-1.scope")
            .add(
                11,
                &["Z:\\deeper.exe"],
                "/user.slice/backseat-1.scope/child",
            )
            .add(12, &["Z:\\other.exe"], "/user.slice/backseat-12.scope");
        assert_eq!(proc.find(&[], &[]), ["other.exe"]);
    }

    #[test]
    fn names_can_be_added_and_ignored() {
        let proc = FakeProc::new("names");
        proc.add(10, &["/usr/bin/Celeste"], "/a")
            .add(11, &["C:\\Apps\\Notepad++.exe"], "/a")
            .add(12, &["reaper", "SteamLaunch", "AppId=431960"], "/a");
        assert_eq!(
            proc.find(&["celeste"], &["NOTEPAD++.exe", "steam:431960"]),
            ["celeste"]
        );
    }
}
