//! Process-tree CPU/RAM sampling for a PTY shell and its descendants.

use std::collections::{HashMap, VecDeque};

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate};

use crate::tab_analytics::ResourceSnapshot;

/// Samples CPU/RAM usage of a process subtree. Holds a persistent
/// [`sysinfo::System`] because CPU usage is computed as a delta between
/// successive refreshes, so the same instance must live across samples.
pub struct ResourceSampler {
    sys: sysinfo::System,
}

impl ResourceSampler {
    pub fn new() -> Self {
        Self {
            sys: sysinfo::System::new(),
        }
    }

    /// Refreshes process state and sums CPU%/RAM over the subtree rooted at
    /// `root_pid` (the PTY shell process and all descendants).
    ///
    /// CPU is expressed as a percentage that may exceed 100 across multiple
    /// cores. Memory is in bytes. Returns [`ResourceSnapshot::default`] if the
    /// root process is no longer present.
    pub fn sample(&mut self, root_pid: u32) -> ResourceSnapshot {
        // Mirror `system/info.rs`: refresh all processes with CPU + memory so
        // we can walk the full tree and so CPU deltas are accurate.
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true, /* remove_dead_processes */
            ProcessRefreshKind::nothing().with_memory().with_cpu(),
        );

        let root = Pid::from_u32(root_pid);
        let processes = self.sys.processes();
        if !processes.contains_key(&root) {
            return ResourceSnapshot::default();
        }

        // Build a parent -> children map so we can walk the subtree.
        let mut children: HashMap<Pid, Vec<Pid>> = HashMap::new();
        for (pid, process) in processes {
            if let Some(parent) = process.parent() {
                children.entry(parent).or_default().push(*pid);
            }
        }

        // BFS from the root, including the root itself, summing resources.
        let mut snapshot = ResourceSnapshot::default();
        let mut queue = VecDeque::from([root]);
        while let Some(pid) = queue.pop_front() {
            let Some(process) = processes.get(&pid) else {
                continue;
            };
            snapshot.cpu_percent += process.cpu_usage();
            snapshot.memory_bytes += process.memory();
            snapshot.process_count += 1;

            if let Some(child_pids) = children.get(&pid) {
                queue.extend(child_pids.iter().copied());
            }
        }

        snapshot
    }
}

impl Default for ResourceSampler {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_process_is_present_in_its_own_subtree() {
        let mut sampler = ResourceSampler::new();
        let current_pid = std::process::id();
        let snapshot = sampler.sample(current_pid);

        // The current process must appear in its own subtree.
        assert!(
            snapshot.process_count >= 1,
            "expected at least the root process, got {count}",
            count = snapshot.process_count
        );
        assert!(
            snapshot.memory_bytes > 0,
            "current process should use memory"
        );
    }

    #[test]
    fn missing_root_returns_default() {
        let mut sampler = ResourceSampler::new();
        // A PID that is extremely unlikely to exist.
        let snapshot = sampler.sample(u32::MAX);
        assert_eq!(snapshot.process_count, 0);
        assert_eq!(snapshot.memory_bytes, 0);
    }
}
