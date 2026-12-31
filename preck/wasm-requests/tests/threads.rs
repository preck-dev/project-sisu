// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The limit on the threads of a compiler on Windows (issue #2124), held by the service that
//! starts the compilers. On Linux the compiler's filter refuses every new thread.
//!
//! This program is also the compiler that the service starts, under the compiler's lockdown: it
//! starts as many threads as the first byte of the "module" says, says so, and stays. So it
//! stands for a compiler that was taken over and keeps its threads.

fn main() {
    #[cfg(windows)]
    windows::main();
}

#[cfg(windows)]
mod windows {
    use std::thread;
    use std::time::Duration;

    use preck_process::{CONTENT_PROCESS_ARGUMENT, enter};
    use preck_wasm_compiler::{Reply, Task};
    use preck_wasm_requests::{CompilerChannels, CompilerRequest, service};
    use servo_base::generic_channel::{self, GenericSender, TryReceiveError};

    /// How long a compiler with too many threads may take to be ended.
    const PATIENCE: Duration = Duration::from_secs(60);

    pub(super) fn main() {
        let mut arguments = std::env::args().skip(1);
        if arguments.next().as_deref() == Some(CONTENT_PROCESS_ARGUMENT) {
            compiler(arguments.next().expect("a token"));
        }
        let program = std::env::current_exe().expect("this program's path");
        let requests = service::start(service::Setup::new(program)).expect("the service starts");
        a_compiler_with_a_few_threads_stays(&requests);
        a_compiler_with_too_many_threads_is_ended(&requests);
        println!("threads: a compiler over its limit of threads is ended: ok");
    }

    fn compiler(token: String) -> ! {
        let task: Task = enter(token).unwrap().started().unwrap();
        let threads = task.from_requester.recv().unwrap()[0];
        for _ in 0..threads {
            thread::spawn(|| {
                loop {
                    thread::park();
                }
            });
        }
        task.to_requester
            .send(Reply::Invalid("started".to_owned()))
            .unwrap();
        loop {
            thread::park();
        }
    }

    /// A compiler that was asked for and told to start `threads` threads.
    fn compiler_with(
        requests: &GenericSender<CompilerRequest>,
        number: u64,
        threads: u8,
    ) -> CompilerChannels {
        let (reply, channels) = generic_channel::channel().unwrap();
        requests
            .send(CompilerRequest::Start {
                requester: 1,
                share: 1,
                number,
                reply,
            })
            .unwrap();
        let channels: CompilerChannels = channels.recv().unwrap().expect("a compiler");
        channels.0.send(vec![threads]).unwrap();
        channels
    }

    fn a_compiler_with_a_few_threads_stays(requests: &GenericSender<CompilerRequest>) {
        let (_to, from) = compiler_with(requests, 1, 4);
        assert!(matches!(from.recv(), Ok(Reply::Invalid(_))));
        // Time for some twenty looks of the service.
        assert!(
            matches!(
                from.try_recv_timeout(Duration::from_secs(2)),
                Err(TryReceiveError::Empty)
            ),
            "a compiler under its limit of threads was ended"
        );
        requests
            .send(CompilerRequest::Stop {
                requester: 1,
                number: 1,
            })
            .unwrap();
    }

    fn a_compiler_with_too_many_threads_is_ended(requests: &GenericSender<CompilerRequest>) {
        let (_to, from) = compiler_with(requests, 2, 64);
        // What it says may or may not come before it is ended; the end of the channel must.
        loop {
            match from.try_recv_timeout(PATIENCE) {
                Ok(_) => {},
                Err(TryReceiveError::Empty) => panic!("a compiler with 64 threads was not ended"),
                Err(TryReceiveError::ReceiveError(_)) => break,
            }
        }
    }
}
