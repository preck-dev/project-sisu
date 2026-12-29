/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A watch over a load that may never return (issue #1656).
//!
//! A heavy check asks the engine for a page over WebDriver and waits. If the page stands, the
//! call does not come back before the smoke run as a whole is ended, and the check never says
//! what it saw. A second thread therefore looks at the load while it runs: when nothing changes
//! for a while it says what stands, and at the limit it says it again and ends the engine, so
//! that the call returns and the check can report.

use std::collections::BTreeMap;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};
use std::{fs, thread};

/// How long a watched load may take.
#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    /// How often the load is looked at.
    pub step: Duration,
    /// How long nothing may change before it is said what stands. The load goes on.
    pub stall: Duration,
    /// How long the load may take in all. The engine is ended then.
    pub limit: Duration,
}

/// Runs `load` on this thread and watches it from another one.
///
/// `progress` says how far the load has come, and `detail` what the engine is doing. Each time
/// `progress` has stayed the same for `bounds.stall`, both are given to `say`, once until
/// something changes. After `bounds.limit` both are given to `say` and `end` is called, which
/// must make `load` return. Returns what `load` returned, and whether `end` was called.
pub fn watched<T>(
    bounds: Bounds,
    progress: impl Fn() -> String + Send,
    detail: impl Fn() -> String + Send,
    say: impl Fn(String) + Send,
    end: impl FnOnce() + Send,
    load: impl FnOnce() -> T,
) -> (T, bool) {
    let (done, wait) = mpsc::channel::<()>();
    thread::scope(|scope| {
        let watch = scope.spawn(move || {
            let began = Instant::now();
            let mut last = progress();
            let mut since = began;
            let mut said = false;
            // Nothing is ever sent: the channel closes when `load` has returned.
            while wait.recv_timeout(bounds.step) == Err(RecvTimeoutError::Timeout) {
                let now = progress();
                if now != last {
                    last = now;
                    since = Instant::now();
                    said = false;
                }
                let seconds = began.elapsed().as_secs();
                if began.elapsed() >= bounds.limit {
                    say(format!(
                        "after {seconds} s the page has not finished, and the engine is ended: \
                         {last}\n{}",
                        detail()
                    ));
                    end();
                    return true;
                }
                if !said && since.elapsed() >= bounds.stall {
                    say(format!(
                        "after {seconds} s, nothing new for {} s: {last}\n{}",
                        since.elapsed().as_secs(),
                        detail()
                    ));
                    said = true;
                }
            }
            false
        });
        let loaded = load();
        drop(done);
        let ended = watch.join().unwrap_or(false);
        (loaded, ended)
    })
}

/// The threads of the processes `pids`, one line for each kind: how many threads of a name are
/// in which state and wait where, and the processor time they have had. Threads whose names
/// differ only in digits are of one kind.
pub fn threads_of(pids: &[u32]) -> String {
    let mut lines = Vec::new();
    for pid in pids {
        let mut kinds: BTreeMap<(String, String, String), (usize, u64)> = BTreeMap::new();
        let Ok(tasks) = fs::read_dir(format!("/proc/{pid}/task")) else {
            lines.push(format!("        process {pid}: gone"));
            continue;
        };
        for task in tasks.flatten() {
            let read = |file: &str| fs::read_to_string(task.path().join(file)).unwrap_or_default();
            let Some((state, ticks)) = state_and_ticks(&read("stat")) else {
                continue;
            };
            let name = read("comm")
                .trim()
                .replace(|letter: char| letter.is_ascii_digit(), "");
            let kind = kinds.entry((name, state, read("wchan"))).or_default();
            kind.0 += 1;
            kind.1 += ticks;
        }
        lines.push(format!("        process {pid}:"));
        for ((name, state, waits), (count, ticks)) in kinds {
            lines.push(format!(
                "          {count} x {name}: state {state}, waits in {waits}, {ticks} ticks"
            ));
        }
    }
    lines.join("\n")
}

/// The state letter and the processor time (user and system, in clock ticks) from the text of
/// `/proc/<pid>/task/<thread>/stat`. The name in it may itself hold brackets and spaces.
fn state_and_ticks(stat: &str) -> Option<(String, u64)> {
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    let user: u64 = fields.get(11)?.parse().ok()?;
    let system: u64 = fields.get(12)?.parse().ok()?;
    Some(((*fields.first()?).to_owned(), user + system))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    const STEP: Duration = Duration::from_millis(5);

    fn bounds(stall: u64, limit: u64) -> Bounds {
        Bounds {
            step: STEP,
            stall: Duration::from_millis(stall),
            limit: Duration::from_millis(limit),
        }
    }

    #[test]
    fn a_load_that_never_returns_is_told_of_and_ended() {
        let said = Mutex::new(Vec::new());
        let (release, held) = mpsc::channel::<()>();
        let (returned, ended) = watched(
            bounds(50, 300),
            || "3 open".to_owned(),
            || "the threads".to_owned(),
            |line| said.lock().unwrap().push(line),
            move || release.send(()).unwrap(),
            // Returns `Ok` only if `end` was called; else an error after 10 s or when it is dropped.
            || held.recv_timeout(Duration::from_secs(10)),
        );
        assert_eq!(returned, Ok(()));
        assert!(ended);
        let said = said.into_inner().unwrap();
        // Once for the stall, once at the limit.
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[0].contains("nothing new for"), "{}", said[0]);
        assert!(said[1].contains("the engine is ended"), "{}", said[1]);
        for line in &said {
            assert!(line.contains("3 open\nthe threads"), "{line}");
        }
    }

    #[test]
    fn a_load_that_goes_on_is_not_told_of_as_standing() {
        let looks = AtomicUsize::new(0);
        let said = Mutex::new(Vec::new());
        let (returned, ended) = watched(
            bounds(200, 10_000),
            || looks.fetch_add(1, Ordering::SeqCst).to_string(),
            String::new,
            |line| said.lock().unwrap().push(line),
            || {},
            || {
                thread::sleep(Duration::from_millis(500));
                7
            },
        );
        assert_eq!((returned, ended), (7, false));
        assert!(said.into_inner().unwrap().is_empty());
    }

    #[test]
    fn the_state_and_the_time_of_a_thread_are_read_behind_its_name() {
        let stat = "12 (a) name) S 1 12 12 0 -1 4194560 100 0 0 0 30 12 0 0 20 0";
        assert_eq!(state_and_ticks(stat), Some(("S".to_owned(), 42)));
        assert_eq!(state_and_ticks("12 (short) S 1"), None);
    }
}
