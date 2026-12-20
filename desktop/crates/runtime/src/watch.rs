//! Telling a quiet CLI that works from one that waits or hangs (server/runtime/watch.ts): its process tree, the CPU the
//! tree uses and the last thing it printed.

use fstack_core::HealthState;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::Instant;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[derive(Debug, Clone, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub cmd: String,
    /// CPU seconds used, counted from the first read.
    pub cpu: f64,
}

/// No output for this long starts the checks.
pub const QUIET_MS: u64 = 45_000;
/// No output and no CPU for this long counts as possibly stuck.
pub const STALL_MS: u64 = 4 * 60_000;
/// Less than this share of one core is treated as idle.
const IDLE_CPU: f64 = 0.02;

// Prompts a CLI prints when it wants a person: nobody can answer them in a non-interactive run.
static PROMPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\(y/n\)|\[y/n\]|\[Y/n\]|\[y/N\]|press (enter|any key|return)|continue\?|proceed\?|password:|passphrase|sign in|log ?in to|authenticate|device code|open (this|the following) (url|link)|waiting for (input|approval|confirmation)|approve\?",
    )
    .expect("a fixed pattern")
});

/// The last of the latest three lines that looks like a prompt: older lines are output the CLI has moved past.
pub fn prompt_hint(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.trim_end().lines().collect();
    let last = lines[lines.len().saturating_sub(3)..]
        .iter()
        .rfind(|l| PROMPT.is_match(l))?;
    Some(last.trim().chars().take(160).collect())
}

pub struct Reading<'a> {
    pub now: u64,
    pub last_output_at: u64,
    pub cpu_share: Option<f64>,
    pub text: &'a str,
}

pub fn classify(i: &Reading) -> Option<HealthState> {
    let quiet = i.now.saturating_sub(i.last_output_at);
    if quiet < QUIET_MS {
        return None;
    }
    // A process that uses CPU is working, whatever it printed before.
    if i.cpu_share.is_some_and(|c| c >= IDLE_CPU) {
        return Some(HealthState::Busy);
    }
    if prompt_hint(i.text).is_some() {
        return Some(HealthState::Waiting);
    }
    // Without a CPU reading, silence alone is not enough to call it stuck.
    if i.cpu_share.is_some() && quiet >= STALL_MS {
        return Some(HealthState::Stalled);
    }
    Some(HealthState::Quiet)
}

/// `root` and every process below it, parents first.
pub fn tree(procs: &[Proc], root: u32) -> Vec<Proc> {
    let mut kids: HashMap<u32, Vec<&Proc>> = HashMap::new();
    for p in procs.iter().filter(|p| p.pid != p.ppid) {
        kids.entry(p.ppid).or_default().push(p);
    }
    let (mut out, mut seen) = (vec![], HashSet::new());
    let mut visit = vec![root];
    while let Some(pid) = visit.pop() {
        if !seen.insert(pid) {
            continue;
        }
        out.extend(procs.iter().find(|p| p.pid == pid).cloned());
        // Pushed backwards so the first child is visited first, as a recursive walk would.
        visit.extend(kids.get(&pid).into_iter().flatten().rev().map(|k| k.pid));
    }
    out
}

/// CPU cores used between two readings of the same tree. A process born in between counts from zero.
pub fn cpu_share(before: &HashMap<u32, f64>, after: &[Proc], ms: u64) -> f64 {
    if ms == 0 {
        return 0.0;
    }
    let used: f64 = after
        .iter()
        .map(|p| (p.cpu - before.get(&p.pid).copied().unwrap_or(0.0)).max(0.0))
        .sum();
    used / (ms as f64 / 1000.0)
}

/// Reads the machine's processes. sysinfo gives each one's CPU use since the previous read, not the time it has used, so
/// the use is summed per process here to get the seconds `cpu_share` compares. The first read of a process counts from zero.
pub struct Sampler {
    system: System,
    used: HashMap<u32, f64>,
    at: Option<Instant>,
}

impl Sampler {
    pub fn new() -> Self {
        Self {
            system: System::new(),
            used: HashMap::new(),
            at: None,
        }
    }

    /// Every process on the machine with the CPU seconds it has used since the first read. It takes a moment, so run it
    /// off the async threads.
    pub fn list(&mut self) -> Vec<Proc> {
        let what = ProcessRefreshKind::new().with_cpu().with_cmd(UpdateKind::Always);
        self.system.refresh_processes_specifics(ProcessesToUpdate::All, what);
        let seconds = self
            .at
            .replace(Instant::now())
            .map_or(0.0, |t| t.elapsed().as_secs_f64());
        let procs: Vec<Proc> = self
            .system
            .processes()
            .values()
            .map(|p| {
                let pid = p.pid().as_u32();
                // cpu_usage is a percentage of one core.
                let used = self.used.entry(pid).or_insert(0.0);
                *used += f64::from(p.cpu_usage()) / 100.0 * seconds;
                let cmd: Vec<_> = p.cmd().iter().map(|a| a.to_string_lossy()).collect();
                Proc {
                    pid,
                    ppid: p.parent().map_or(0, |p| p.as_u32()),
                    name: p.name().to_string_lossy().into_owned(),
                    cmd: cmd.join(" ").chars().take(300).collect(),
                    cpu: *used,
                }
            })
            .collect();
        // Gone processes: their pid may come back as another one.
        self.used.retain(|pid, _| procs.iter().any(|p| p.pid == *pid));
        procs
    }
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, ppid: u32, cpu: f64) -> Proc {
        Proc {
            pid,
            ppid,
            name: format!("p{pid}"),
            cmd: String::new(),
            cpu,
        }
    }

    fn pids(procs: Vec<Proc>) -> Vec<u32> {
        procs.iter().map(|p| p.pid).collect()
    }

    #[test]
    fn finds_a_clis_whole_process_tree() {
        let procs = [
            p(1, 0, 0.0),
            p(10, 1, 0.0),
            p(11, 10, 0.0),
            p(12, 11, 0.0),
            p(13, 10, 0.0),
            p(20, 1, 0.0),
            p(30, 30, 0.0),
        ];
        assert_eq!(pids(tree(&procs, 10)), [10, 11, 12, 13]);
        assert_eq!(pids(tree(&procs, 99)), Vec::<u32>::new());
        assert_eq!(pids(tree(&procs, 30)), [30]);
    }

    #[test]
    fn measures_cpu_across_the_tree_counting_new_processes_from_zero() {
        let before = HashMap::from([(10, 1.0), (11, 2.0)]);
        // 10 used 0.5 s, 11 exited, 12 is new and used 1 s, over 3 s: half a core.
        assert_eq!(cpu_share(&before, &[p(10, 0, 1.5), p(12, 10, 1.0)], 3000), 0.5);
        assert_eq!(cpu_share(&before, &[], 0), 0.0);
    }

    #[test]
    fn tells_working_waiting_and_stuck_apart() {
        use HealthState::*;
        let now = 10_000_000;
        let read = |quiet: u64, cpu_share: Option<f64>, text| {
            classify(&Reading {
                now,
                last_output_at: now - quiet,
                cpu_share,
                text,
            })
        };
        assert_eq!(read(QUIET_MS - 1, Some(0.0), ""), None);
        assert_eq!(read(QUIET_MS, None, ""), Some(Quiet));
        assert_eq!(read(QUIET_MS, Some(0.5), ""), Some(Busy));
        assert_eq!(read(QUIET_MS, Some(0.0), "Overwrite file? (y/n)"), Some(Waiting));
        assert_eq!(read(STALL_MS - 1, Some(0.0), ""), Some(Quiet));
        assert_eq!(read(STALL_MS, Some(0.0), ""), Some(Stalled));
        assert_eq!(read(STALL_MS, Some(0.3), ""), Some(Busy));
        // Without a CPU reading, silence alone does not count as stuck.
        assert_eq!(read(STALL_MS, None, ""), Some(Quiet));
        // CPU use means work, even after a line that reads like a prompt.
        assert_eq!(read(QUIET_MS, Some(0.5), "Overwrite file? (y/n)"), Some(Busy));
    }

    #[test]
    fn spots_prompts_nobody_can_answer() {
        assert_eq!(
            prompt_hint("loading\nPress Enter to continue\n").as_deref(),
            Some("Press Enter to continue")
        );
        let url = "To sign in, open the following URL: https://x";
        assert_eq!(prompt_hint(url).as_deref(), Some(url));
        assert_eq!(prompt_hint("compiled 3 files\nall tests passed"), None);
        // A test named after a login, printed before more output, is not a prompt.
        assert_eq!(prompt_hint("✓ signs in with a password\n✓ a\n✓ b\n✓ c\n"), None);
    }

    #[test]
    fn lists_this_process_with_its_cpu_time() {
        let me = std::process::id();
        let mut sampler = Sampler::new();
        sampler.list();
        let all = sampler.list();
        let mine = all.iter().find(|p| p.pid == me).expect("this process is listed");
        assert!(mine.cpu >= 0.0 && !mine.name.is_empty());
        assert!(tree(&all, me).iter().any(|p| p.pid == me));
    }
}
