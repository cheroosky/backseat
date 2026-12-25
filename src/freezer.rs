//! Freezes a systemd scope through its cgroup.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub struct Freezer {
    switch: PathBuf,
}

impl Freezer {
    /// Finds the cgroup of a process, but only once it has moved to `scope`.
    /// Before that it is still in the cgroup of the terminal, and freezing
    /// that one would freeze the terminal.
    pub fn find(pid: u32, scope: &str) -> Option<Self> {
        let text = fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
        let dir = scope_dir(&text, scope)?;
        let switch = Path::new("/sys/fs/cgroup").join(dir).join("cgroup.freeze");
        switch.exists().then_some(Freezer { switch })
    }

    pub fn set(&self, frozen: bool) -> io::Result<()> {
        fs::write(&self.switch, if frozen { "1" } else { "0" })
    }
}

/// Path of the scope below /sys/fs/cgroup, from the text of /proc/PID/cgroup.
fn scope_dir(text: &str, scope: &str) -> Option<PathBuf> {
    let path = text.lines().find_map(|line| line.strip_prefix("0::/"))?;
    let end = path.split('/').position(|part| part == scope)?;
    Some(path.split('/').take(end + 1).collect())
}

/// Decides when to freeze. A game that shows up freezes at once, going on
/// takes a while so loading screens and launchers do not cause flapping.
pub struct Decider {
    resume_after: u64,
    last_seen: Option<u64>,
}

impl Decider {
    pub fn new(resume_after: u64) -> Self {
        Decider {
            resume_after,
            last_seen: None,
        }
    }

    /// Whether the command should be frozen at this time, in seconds.
    pub fn update(&mut self, now: u64, playing: bool) -> bool {
        if playing {
            self.last_seen = Some(now);
        } else if self
            .last_seen
            .is_some_and(|seen| now.saturating_sub(seen) >= self.resume_after)
        {
            self.last_seen = None;
        }
        self.last_seen.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_picks_a_cgroup_outside_the_scope() {
        let terminal = "0::/user.slice/app-konsole.scope/tab.scope\n";
        assert_eq!(scope_dir(terminal, "backseat-7.scope"), None);
        assert_eq!(scope_dir("", "backseat-7.scope"), None);
    }

    #[test]
    fn freezes_the_whole_scope_even_from_a_child_cgroup() {
        let text = "1:name=x:/old\n0::/user.slice/backseat-7.scope/child\n";
        assert_eq!(
            scope_dir(text, "backseat-7.scope").unwrap(),
            Path::new("user.slice/backseat-7.scope")
        );
    }

    #[test]
    fn waits_before_going_on() {
        let mut decider = Decider::new(5);
        assert!(!decider.update(0, false));
        assert!(decider.update(1, true));
        assert!(decider.update(4, false));
        assert!(decider.update(5, true), "game came back");
        assert!(decider.update(9, false));
        assert!(!decider.update(10, false));
        assert!(!decider.update(11, false));
    }
}
