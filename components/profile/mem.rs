/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Memory profiling functions.

use std::borrow::ToOwned;
use std::collections::HashMap;
use std::fs::File;
use std::thread;
use std::time::{Duration, Instant};

use log::{debug, warn};
use profile_traits::mem::{
    MemoryReport, MemoryReportResult, ProfilerChan, ProfilerMsg, Report, Reporter, ReporterRequest,
    ReportsChan,
};
use servo_base::generic_channel::{self, GenericCallback, GenericReceiver};

use crate::system_reporter;

const LOG_FILE_VAR: &str = "UNTRACKED_LOG_FILE";

/// How long, in all, the profiler waits for the reporters to answer a request for a report. A
/// reporter that belongs to a content process that is stuck, or taken over, would otherwise stop
/// every report of the browser, for good. A reporter answers within milliseconds when it is well.
const REPORT_DEADLINE: Duration = Duration::from_secs(5);

pub struct Profiler {
    /// The port through which messages are received.
    pub port: GenericReceiver<ProfilerMsg>,

    /// Registered memory reporters.
    reporters: HashMap<String, Reporter>,
}

impl Profiler {
    pub fn create() -> ProfilerChan {
        let (chan, port) = generic_channel::channel().unwrap();

        if servo_allocator::is_tracking_unmeasured() && std::env::var(LOG_FILE_VAR).is_err() {
            eprintln!("Allocation tracking is enabled but {LOG_FILE_VAR} is unset.");
            servo_allocator::disable_unmeasured_tracking();
        }

        // Always spawn the memory profiler. If there is no timer thread it won't receive regular
        // `Print` events, but it will still receive the other events.
        thread::Builder::new()
            .name("MemoryProfiler".to_owned())
            .spawn(move || {
                let mut mem_profiler = Profiler::new(port);
                mem_profiler.start();
            })
            .expect("Thread spawning failed");

        let mem_profiler_chan = ProfilerChan(chan);

        // Register the system memory reporter, which will run on its own thread. It never needs to
        // be unregistered, because as long as the memory profiler is running the system memory
        // reporter can make measurements.
        let callback = GenericCallback::new(|message| {
            // It carries a sender, so it cannot arrive when the descriptor table is full.
            let request: ReporterRequest = match message {
                Ok(request) => request,
                Err(error) => {
                    return warn!("A request for a memory report did not arrive: {error}");
                },
            };
            system_reporter::collect_reports(request)
        })
        .expect("Could not create system reporter callback");
        mem_profiler_chan.send(ProfilerMsg::RegisterReporter(
            "system-main".to_owned(),
            Reporter(callback),
        ));

        mem_profiler_chan
    }

    pub fn new(port: GenericReceiver<ProfilerMsg>) -> Profiler {
        Profiler {
            port,
            reporters: HashMap::new(),
        }
    }

    pub fn start(&mut self) {
        while let Ok(msg) = self.port.recv() {
            if !self.handle_msg(msg) {
                break;
            }
        }
    }

    fn handle_msg(&mut self, msg: ProfilerMsg) -> bool {
        match msg {
            ProfilerMsg::RegisterReporter(name, reporter) => {
                debug!("Registering memory reporter: {}", name);
                // Panic if it has already been registered.
                let name_clone = name.clone();
                match self.reporters.insert(name, reporter) {
                    None => true,
                    Some(_) => panic!("RegisterReporter: '{}' name is already in use", name_clone),
                }
            },

            ProfilerMsg::UnregisterReporter(name) => {
                debug!("Unregistering memory reporter: {}", name);
                // A name that is not known is not an error. The constellation unregisters the
                // reporter of every child process that ends, but a child registers its reporter
                // itself and only some kinds of child do (a script event loop does, a worker does
                // not), and one that ended before it got that far did not either. A panic here
                // would end this thread, and with it all memory reporting.
                if self.reporters.remove(&name).is_none() {
                    debug!("No memory reporter named '{}' to unregister", name);
                }
                true
            },

            ProfilerMsg::Report(sender) => {
                let main_pid = std::process::id();

                let reports = self.collect_reports();
                // Turn the pid -> reports map into a vector and add the
                // hint to find the main process.
                let results: Vec<MemoryReport> = reports
                    .into_iter()
                    .map(|(pid, reports)| MemoryReport {
                        pid,
                        reports,
                        is_main_process: pid == main_pid,
                    })
                    .collect();
                let _ = sender.send(MemoryReportResult { results });

                if let Ok(value) = std::env::var(LOG_FILE_VAR) {
                    match File::create(&value) {
                        Ok(file) => {
                            servo_allocator::dump_unmeasured(file);
                        },
                        Err(error) => {
                            log::error!("Error creating log file: {error:?}");
                        },
                    }
                }
                true
            },
            ProfilerMsg::Exit => false,
        }
    }

    /// Returns a map of pid -> reports.
    ///
    /// A reporter may belong to a content process, which can have ended, or can have stopped
    /// answering: neither stops the profiler. A reporter that cannot be sent to is taken out. The
    /// others are asked all at once, and each gets what is left of one deadline for its answer;
    /// one that does not answer is left out of this report.
    fn collect_reports(&mut self) -> HashMap<u32, Vec<Report>> {
        let mut result = HashMap::new();

        let mut waiting = Vec::with_capacity(self.reporters.len());
        let mut gone = Vec::new();
        for (name, reporter) in &self.reporters {
            let Some((chan, port)) = generic_channel::channel() else {
                warn!("No channel to ask the memory reporter '{name}' on");
                continue;
            };
            if reporter.collect_reports(ReportsChan(chan)) {
                waiting.push((name.as_str(), port));
            } else {
                gone.push(name.clone());
            }
        }

        let deadline = Instant::now() + REPORT_DEADLINE;
        for (name, port) in waiting {
            let left = deadline.saturating_duration_since(Instant::now());
            match port.try_recv_timeout(left) {
                Ok(mut reports) => {
                    result
                        .entry(reports.pid)
                        .or_insert(vec![])
                        .append(&mut reports.reports);
                },
                Err(_) => warn!("The memory reporter '{name}' did not answer"),
            }
        }

        for name in gone {
            warn!("The memory reporter '{name}' is gone; taking it out");
            self.reporters.remove(&name);
        }
        result
    }
}
