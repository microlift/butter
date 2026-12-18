//! What the system says about processes, and signalling them without hitting
//! a stranger that reused a pid. Linux reads `/proc`; macOS asks libproc.

use std::collections::HashMap;
use std::io;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux::pids;
#[cfg(target_os = "linux")]
pub use linux::{cmdline, send, stat, terminal, uses_terminal};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos::pids;
#[cfg(target_os = "macos")]
pub use macos::{cmdline, send, stat, terminal, uses_terminal};

/// A process, told apart from any later one with the same pid by when it
/// started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Id {
    pub pid: i32,
    /// When it started, in a unit that depends on the system. Only ever
    /// compared with another start time read on the same machine.
    pub start: u64,
}

/// What Butter needs to know about a process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stat {
    pub pid: i32,
    pub comm: String,
    pub state: char,
    pub ppid: i32,
    pub start: u64,
}

impl Stat {
    pub fn id(&self) -> Id {
        Id {
            pid: self.pid,
            start: self.start,
        }
    }
}

/// Whether `id` is still the process it was.
pub fn is_alive(id: Id) -> bool {
    stat(id.pid).is_some_and(|s| s.start == id.start && s.state != 'Z')
}

/// Every process this user can see, by pid.
pub fn table() -> HashMap<i32, Stat> {
    pids()
        .into_iter()
        .filter_map(stat)
        .map(|s| (s.pid, s))
        .collect()
}

/// The living descendants of `root` with their depth below it (children
/// are 1), each followed by its own descendants.
pub fn descendants(table: &HashMap<i32, Stat>, root: i32) -> Vec<(Stat, usize)> {
    let mut children: HashMap<i32, Vec<&Stat>> = HashMap::new();
    for stat in table.values() {
        children.entry(stat.ppid).or_default().push(stat);
    }
    for list in children.values_mut() {
        // Newest first, so the stack below pops the oldest first.
        list.sort_by_key(|s| std::cmp::Reverse((s.start, s.pid)));
    }
    let mut found = Vec::new();
    let mut stack: Vec<(&Stat, usize)> = children
        .get(&root)
        .into_iter()
        .flatten()
        .map(|s| (*s, 1))
        .collect();
    while let Some((stat, depth)) = stack.pop() {
        if stat.state != 'Z' {
            found.push((stat.clone(), depth));
        }
        for child in children.get(&stat.pid).into_iter().flatten() {
            stack.push((child, depth + 1));
        }
    }
    found
}

/// Check that `id` is still alive, then signal it, accepting the small race
/// between the two. Used where the system cannot pin a process first.
fn check_and_kill(id: Id, signal: i32) -> io::Result<()> {
    if !is_alive(id) {
        return Err(io::Error::from_raw_os_error(libc::ESRCH));
    }
    // SAFETY: plain syscall.
    match unsafe { libc::kill(id.pid, signal) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

pub fn state_label(state: char) -> &'static str {
    match state {
        'R' => "Running",
        'S' | 'I' => "Sleeping",
        'D' => "Waiting",
        'T' => "Stopped",
        't' => "Being Traced",
        'Z' | 'X' => "Exited",
        _ => "Unknown",
    }
}

/// Signals offered in the interface, in sections: number, name, description.
pub const SIGNALS: &[&[(i32, &str, &str)]] = &[
    &[
        (libc::SIGTERM, "SIGTERM", "Terminate"),
        (libc::SIGINT, "SIGINT", "Interrupt"),
        (libc::SIGHUP, "SIGHUP", "Hang Up"),
        (libc::SIGQUIT, "SIGQUIT", "Quit"),
    ],
    &[
        (libc::SIGSTOP, "SIGSTOP", "Pause"),
        (libc::SIGCONT, "SIGCONT", "Continue"),
    ],
    &[
        (libc::SIGUSR1, "SIGUSR1", "User Signal 1"),
        (libc::SIGUSR2, "SIGUSR2", "User Signal 2"),
    ],
    &[(libc::SIGKILL, "SIGKILL", "Kill")],
];

pub fn signal_name(signal: i32) -> String {
    SIGNALS
        .iter()
        .flat_map(|section| section.iter())
        .find(|(n, _, _)| *n == signal)
        .map(|(_, name, _)| name.to_string())
        .unwrap_or_else(|| format!("signal {signal}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_this_process() {
        let me = stat(std::process::id() as i32).unwrap();
        assert!(is_alive(me.id()));
        assert!(!is_alive(Id {
            start: me.start + 1,
            ..me.id()
        }));
        assert!(!cmdline(me.pid).is_empty());
    }

    #[test]
    fn finds_descendants_and_signals_safely() {
        let mut child = std::process::Command::new("sh")
            .args(["-c", "sh -c 'sleep 30; true' & wait"])
            .spawn()
            .unwrap();
        let root = child.id() as i32;
        let mut found = Vec::new();
        for _ in 0..100 {
            found = descendants(&table(), root);
            if found.len() >= 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!((found[0].0.ppid, found[0].1), (root, 1), "parents first");
        let (sleeper, depth) = &found[1];
        assert_eq!((sleeper.ppid, *depth), (found[0].0.pid, 2));

        // A stale start time must not reach the process.
        let stale = Id {
            start: sleeper.start + 1,
            ..sleeper.id()
        };
        assert!(send(stale, libc::SIGKILL).is_err());
        assert!(is_alive(sleeper.id()));

        send(sleeper.id(), libc::SIGKILL).unwrap();
        assert!(
            child.wait().unwrap().success(),
            "the outer shell's wait returns"
        );
    }
}
