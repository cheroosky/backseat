//! Builds the command line that keeps a command away from the desktop.

use crate::cli::Options;

/// Everything `wrap` needs to know about the system it runs on.
pub struct System {
    /// Folders with the sockets of the desktop. Only ones that exist, since
    /// bubblewrap can not cover a folder that is not there.
    pub hide: Vec<String>,
    /// CPUs this process may use, from `Cpus_allowed_list`.
    pub cpus: Vec<usize>,
    pub has_gpu: bool,
}

/// Ways to reach the screen, the sound server or the login session.
const HIDDEN_VARIABLES: &[&str] = &[
    "DISPLAY",
    "XAUTHORITY",
    "WAYLAND_DISPLAY",
    "WAYLAND_SOCKET",
    "DBUS_SESSION_BUS_ADDRESS",
    "PULSE_SERVER",
    "PIPEWIRE_REMOTE",
];

/// Reads a CPU list such as `0-3,8`.
pub fn parse_cpus(list: &str) -> Vec<usize> {
    list.trim()
        .split(',')
        .filter_map(|part| {
            let (first, last) = part.split_once('-').unwrap_or((part, part));
            Some(first.parse().ok()?..=last.parse().ok()?)
        })
        .flatten()
        .collect()
}

/// The full command line. With a scope name, the command runs in its own
/// systemd scope, which is what makes it possible to freeze it.
pub fn wrap(options: &Options, system: &System, scope: Option<&str>) -> Vec<String> {
    let mut line: Vec<String> = Vec::new();
    let mut add = |parts: &[&str]| line.extend(parts.iter().map(|p| p.to_string()));

    if let Some(scope) = scope {
        add(&["systemd-run", "--user", "--scope", "--quiet", "--collect"]);
        add(&["--unit", scope, "--"]);
    }

    add(&["nice", "-n", "19", "ionice", "-c", "3"]);
    let cpus: Vec<String> = system
        .cpus
        .iter()
        .take(options.cores)
        .map(|cpu| cpu.to_string())
        .collect();
    if !cpus.is_empty() {
        add(&["taskset", "-c", &cpus.join(",")]);
    }

    // die-with-parent also works on a frozen command, so stopping backseat
    // never leaves one behind
    add(&["bwrap", "--die-with-parent", "--dev-bind", "/", "/"]);
    add(&["--dev", "/dev", "--proc", "/proc"]);
    if options.gpu && system.has_gpu {
        add(&["--dev-bind", "/dev/dri", "/dev/dri"]);
    }
    for folder in &system.hide {
        add(&["--tmpfs", folder]);
    }
    add(&["--unshare-pid", "--unshare-ipc"]);
    if !options.network {
        add(&["--unshare-net"]);
    }
    for name in HIDDEN_VARIABLES {
        add(&["--unsetenv", name]);
    }
    add(&["--"]);

    if let Some(size) = &options.screen {
        add(&[
            "env",
            "GDK_BACKEND=x11",
            "QT_QPA_PLATFORM=xcb",
            "SDL_VIDEODRIVER=x11",
        ]);
        add(&[
            "xvfb-run",
            "-a",
            "-s",
            &format!("-screen 0 {size}x24"),
            "--",
        ]);
    }
    line.extend(options.command.iter().cloned());
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system() -> System {
        System {
            hide: vec!["/run/user/1000".into()],
            cpus: vec![4, 5, 6, 7],
            has_gpu: true,
        }
    }

    fn line(change: impl Fn(&mut Options), scope: Option<&str>) -> String {
        let mut options = Options {
            command: vec!["make".into(), "a b".into()],
            ..Options::default()
        };
        change(&mut options);
        wrap(&options, &system(), scope).join("|")
    }

    #[test]
    fn reads_cpu_lists() {
        assert_eq!(parse_cpus("0-3,8,10-11\n"), [0, 1, 2, 3, 8, 10, 11]);
        assert_eq!(parse_cpus("5"), [5]);
        assert!(parse_cpus("nonsense").is_empty());
    }

    #[test]
    fn only_uses_cpus_we_are_allowed_to_use() {
        assert!(line(|_| {}, None).contains("taskset|-c|4,5|"));
        assert!(line(|o| o.cores = 99, None).contains("taskset|-c|4,5,6,7|"));
    }

    #[test]
    fn keeps_the_command_intact_and_last() {
        assert!(line(|_| {}, None).ends_with("|--|make|a b"));
    }

    #[test]
    fn hides_the_desktop_unless_asked() {
        let plain = line(|_| {}, None);
        assert!(plain.contains("--tmpfs|/run/user/1000|"));
        assert!(plain.contains("--unsetenv|WAYLAND_DISPLAY|"));
        assert!(!plain.contains("/dev/dri") && !plain.contains("--unshare-net"));
        assert!(line(|o| o.gpu = true, None).contains("/dev/dri"));
        assert!(line(|o| o.network = false, None).contains("--unshare-net"));
    }

    #[test]
    fn scope_comes_first_so_everything_is_frozen() {
        assert!(line(|_| {}, Some("x.scope")).starts_with("systemd-run|--user|--scope|"));
    }
}
