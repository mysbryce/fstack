//! A Windows job: a set of processes that holds every process those start, even once the one between them has ended,
//! which `taskkill /T` cannot follow. Elsewhere it holds nothing.

use tokio::process::Child;

#[derive(Debug)]
pub struct Job {
    #[cfg(windows)]
    handle: Option<std::os::windows::io::OwnedHandle>,
}

#[cfg(windows)]
mod sys {
    use super::{Child, Job, windowless};
    use std::collections::{HashMap, HashSet};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JobObjectBasicProcessIdList,
        QueryInformationJobObject, TerminateJobObject,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess,
        WaitForSingleObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible};
    use windows::core::{BOOL, PCWSTR};

    /// The most processes one look at a job reads.
    const MOST: usize = 4096;

    /// `JOBOBJECT_BASIC_PROCESS_ID_LIST` with room for `MOST`.
    #[repr(C)]
    struct Ids {
        assigned: u32,
        listed: u32,
        ids: [usize; MOST],
    }

    impl Job {
        pub fn new() -> Job {
            // With no limits. Closing the job ends nothing: what a program leaves running on purpose stays. And no program may
            // leave it: Git Bash starts everything outside a job that allows that.
            let made = unsafe { CreateJobObjectW(None, PCWSTR::null()) };
            Job {
                handle: made.ok().map(|h| unsafe { OwnedHandle::from_raw_handle(h.0) }),
            }
        }

        fn raw(&self) -> Option<HANDLE> {
            self.handle.as_ref().map(|h| HANDLE(h.as_raw_handle()))
        }

        /// Call it right after the start: only what the child starts from then on is in the job.
        pub fn add(&self, child: &Child) {
            if let (Some(job), Some(process)) = (self.raw(), child.raw_handle()) {
                // It fails for a child that has ended already, which leaves nothing to hold.
                let _ = unsafe { AssignProcessToJobObject(job, HANDLE(process)) };
            }
        }

        /// Ends every process in the job. False when there is no job to end.
        pub fn kill(&self) -> bool {
            self.raw().is_some_and(|h| unsafe { TerminateJobObject(h, 1) }.is_ok())
        }

        fn pids(&self) -> Vec<u32> {
            let Some(job) = self.raw() else { return vec![] };
            let mut list = Box::new(Ids {
                assigned: 0,
                listed: 0,
                ids: [0; MOST],
            });
            // With more than `MOST` it fails, and has filled the list.
            let _ = unsafe {
                QueryInformationJobObject(
                    Some(job),
                    JobObjectBasicProcessIdList,
                    (&raw mut *list).cast(),
                    size_of::<Ids>() as u32,
                    None,
                )
            };
            list.ids[..(list.listed as usize).min(MOST)]
                .iter()
                .map(|id| *id as u32)
                .collect()
        }

        /// Ends the processes in the job that show no window, such as a dev server. A browser or an editor stays, with
        /// what it runs.
        pub fn kill_windowless(&self) {
            // Again for what one of them started meanwhile.
            for _ in 0..3 {
                let doomed = windowless(&self.pids(), &parents(), &windowed());
                if doomed.is_empty() {
                    return;
                }
                doomed.into_iter().for_each(|pid| self.end(pid));
            }
        }

        fn end(&self, pid: u32) {
            let rights = PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
            let Ok(process) = (unsafe { OpenProcess(rights, false, pid) }) else {
                return;
            };
            let _close = unsafe { OwnedHandle::from_raw_handle(process.0) };
            // Its number may have gone to another process since the list was read.
            let mut ours = BOOL::default();
            let known = unsafe { IsProcessInJob(process, self.raw(), &mut ours) };
            if known.is_ok() && ours.as_bool() && unsafe { TerminateProcess(process, 1) }.is_ok() {
                unsafe { WaitForSingleObject(process, 1000) };
            }
        }
    }

    /// Each process's parent.
    fn parents() -> HashMap<u32, u32> {
        let mut found = HashMap::new();
        let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
            return found;
        };
        let _close = unsafe { OwnedHandle::from_raw_handle(snapshot.0) };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = unsafe { Process32FirstW(snapshot, &mut entry) };
        while more.is_ok() {
            found.insert(entry.th32ProcessID, entry.th32ParentProcessID);
            more = unsafe { Process32NextW(snapshot, &mut entry) };
        }
        found
    }

    /// The processes that show a window.
    fn windowed() -> HashSet<u32> {
        unsafe extern "system" fn see(window: HWND, found: LPARAM) -> BOOL {
            // SAFETY: `found` is the set below, which outlives the call that walks the windows.
            let found = unsafe { &mut *(found.0 as *mut HashSet<u32>) };
            if unsafe { IsWindowVisible(window) }.as_bool() {
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
                found.insert(pid);
            }
            true.into()
        }
        let mut found = HashSet::new();
        let _ = unsafe { EnumWindows(Some(see), LPARAM(&raw mut found as isize)) };
        found
    }
}

#[cfg(not(windows))]
impl Job {
    pub fn new() -> Job {
        Job {}
    }

    pub fn add(&self, _: &Child) {}

    pub fn kill(&self) -> bool {
        false
    }

    pub fn kill_windowless(&self) {}
}

impl Default for Job {
    fn default() -> Job {
        Job::new()
    }
}

/// Those of `pids` that show no window and were not started, at any remove, by one of `pids` that does.
#[cfg(any(windows, test))]
fn windowless(
    pids: &[u32],
    parents: &std::collections::HashMap<u32, u32>,
    windowed: &std::collections::HashSet<u32>,
) -> Vec<u32> {
    let shown = |pid: u32| {
        // As many steps as there are processes: a reused number can close a loop.
        std::iter::successors(Some(pid), |pid| parents.get(pid).copied())
            .take_while(|pid| pids.contains(pid))
            .take(pids.len())
            .any(|pid| windowed.contains(&pid))
    };
    pids.iter().copied().filter(|pid| !shown(*pid)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_with_a_window_stays_with_what_it_runs() {
        // 2 is a shell gone since; 3 its server; 4 a browser with a window, 5 and 6 its helpers; 1 the app itself.
        let parents = [(3, 2), (4, 2), (5, 4), (6, 5), (1, 0)].into();
        assert_eq!(windowless(&[3, 4, 5, 6], &parents, &[1, 4].into()), [3]);
        // Started by a process outside the job that has a window: that one says nothing about it.
        assert_eq!(windowless(&[7], &[(7, 1)].into(), &[1].into()), [7]);
        assert_eq!(windowless(&[8, 9], &[(8, 9), (9, 8)].into(), &[].into()), [8, 9]);
    }
}
