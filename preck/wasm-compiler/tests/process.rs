// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The compiler process, started as the first process starts it (issue #1990).

#![cfg(all(
    feature = "compile",
    any(
        windows,
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )
    )
))]

#[path = "../../js/tests/wasm_common/builder.rs"]
#[allow(dead_code)]
mod builder;
mod shapes;

use std::sync::Arc;
use std::time::{Duration, Instant};

use ipc_channel::ipc;
use preck_process::{ChildKind, ChildProcess, CompilerLockdown, Confinement, Launcher};
use preck_wasm_compiler::{Reply, Task, config, load};
use wasmtime::Engine;

/// Starts a compiler with `lockdown` and returns it with the requester's ends.
fn start(
    lockdown: CompilerLockdown,
) -> (
    ChildProcess,
    ipc::IpcSender<Vec<u8>>,
    ipc::IpcReceiver<Reply>,
) {
    let (bytes, from_requester) = ipc::channel().unwrap();
    let (to_requester, reply) = ipc::channel().unwrap();
    let process = Launcher::new()
        .program(Some(env!("CARGO_BIN_EXE_preck-wasm-compiler").into()))
        .lockdown(Some(Arc::new(lockdown)))
        .spawn(
            ChildKind::Compiler,
            Confinement::LockedDown,
            Task {
                from_requester,
                to_requester,
            },
        )
        .unwrap();
    (process, bytes, reply)
}

fn leb(mut number: u32, into: &mut Vec<u8>) {
    loop {
        let byte = (number & 0x7f) as u8;
        number >>= 7;
        into.push(byte | if number == 0 { 0 } else { 0x80 });
        if number == 0 {
            return;
        }
    }
}

/// A module of `functions` functions, each of which adds `additions` numbers.
fn module(functions: u32, additions: u32) -> Vec<u8> {
    let mut body = vec![0, 0x41, 0];
    for _ in 0..additions {
        body.extend([0x41, 1, 0x6a]);
    }
    body.extend([0x1a, 0x0b]);
    let mut types = Vec::new();
    leb(functions, &mut types);
    types.resize(types.len() + functions as usize, 0);
    let mut code = Vec::new();
    leb(functions, &mut code);
    for _ in 0..functions {
        leb(body.len() as u32, &mut code);
        code.extend(&body);
    }
    let mut module = b"\0asm\x01\0\0\0\x01\x04\x01\x60\0\0".to_vec();
    for (id, section) in [(3, types), (10, code)] {
        module.push(id);
        leb(section.len() as u32, &mut module);
        module.extend(section);
    }
    module
}

#[test]
fn a_module_is_compiled_and_loaded() {
    let (mut process, bytes, reply) = start(CompilerLockdown::new());
    let module = module(2, 10);
    bytes.send(module.clone()).unwrap();
    let Reply::Compiled { of, artifact } = reply.recv().unwrap() else {
        panic!("not compiled");
    };
    load(&Engine::new(&config()).unwrap(), &module, of, &artifact).unwrap();
    process.kill();
}

#[cfg(target_os = "linux")]
#[test]
fn a_compiler_is_not_dumpable_and_has_its_limits() {
    let (mut process, _bytes, _reply) = start(
        CompilerLockdown::new()
            .max_memory(1 << 29)
            .max_cpu_seconds(7),
    );
    use std::fs;

    let file = |name: &str| format!("/proc/{}/{name}", process.pid());
    let limits = fs::read_to_string(file("limits")).unwrap();
    let limit = |name: &str| {
        let line = limits.lines().find(|line| line.starts_with(name)).unwrap();
        line[name.len()..]
            .split_whitespace()
            .take(2)
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(limit("Max data size"), ["536870912", "536870912"]);
    assert_eq!(limit("Max cpu time"), ["7", "7"]);
    assert_eq!(limit("Max core file size"), ["0", "0"]);
    // Not dumpable: its memory is not to be opened by the user that started it.
    // SAFETY: `geteuid` takes no arguments.
    if unsafe { libc::geteuid() } != 0 {
        assert!(fs::File::options().write(true).open(file("mem")).is_err());
    }
    let oom = fs::read_to_string(file("oom_score_adj")).unwrap();
    assert_eq!(oom.trim(), "1000");
    process.kill();
}

/// The limit on threads (issue #2124) must not end an honest compiler. On Linux there is one
/// thread; on Windows the system starts some of its own, which are printed here.
#[test]
fn a_compiler_stays_within_its_limit_of_threads() {
    let (mut process, bytes, reply) = start(CompilerLockdown::new());
    let limit = process.thread_limit().expect("a limit of threads");
    assert_eq!(
        limit,
        if cfg!(windows) { 16 } else { 1 },
        "the stated limit"
    );
    bytes.send(module(20, 20_000)).unwrap();
    let mut most = 0;
    loop {
        most = most.max(process.threads().unwrap_or(0));
        match reply.try_recv_timeout(Duration::from_millis(5)) {
            Ok(Reply::Compiled { .. }) => break,
            Err(ipc_channel::TryRecvError::Empty) => {},
            other => panic!("not compiled: {:?}", other.map(|_| "another reply")),
        }
    }
    process.kill();
    println!("the most threads of a compiler that was seen: {most}, of at most {limit}");
    assert!((1..=limit).contains(&most), "{most} threads");
}

#[test]
fn a_compile_over_the_memory_limit_ends_the_compiler() {
    let (_process, bytes, reply) = start(CompilerLockdown::new().max_memory(32 << 20));
    bytes.send(module(1, 1_000_000)).unwrap();
    assert!(reply.recv().is_err());
}

#[test]
fn a_compile_over_the_time_limit_ends_the_compiler() {
    let (_process, bytes, reply) = start(CompilerLockdown::new().max_cpu_seconds(1));
    let asked = Instant::now();
    bytes.send(module(150, 100_000)).unwrap();
    assert!(reply.recv().is_err(), "compiled in {:?}", asked.elapsed());
}

#[test]
fn a_compiler_is_not_started_without_its_lockdown() {
    let (_bytes, from_requester) = ipc::channel().unwrap();
    let (to_requester, _reply) = ipc::channel::<Reply>().unwrap();
    let started = Launcher::new()
        .program(Some(env!("CARGO_BIN_EXE_preck-wasm-compiler").into()))
        .spawn(
            ChildKind::Compiler,
            Confinement::Open,
            Task {
                from_requester,
                to_requester,
            },
        );
    assert!(started.is_err());
}

/// Every shape ends within the limits that the browser's compilers have: compiled, or the
/// compiler is gone. Run it in a release build:
/// `cargo test --release -p preck-wasm-compiler --features compile -- --ignored --nocapture`
#[test]
#[ignore = "takes minutes"]
fn every_shape_ends_within_the_limits() {
    let engine = Engine::new(&config()).unwrap();
    for what in shapes::SHAPES {
        let module = shapes::shape(what);
        let (mut process, bytes, reply) = start(CompilerLockdown::new());
        let asked = Instant::now();
        bytes.send(module.clone()).unwrap();
        let outcome = match reply.try_recv_timeout(Duration::from_secs(180)) {
            Ok(Reply::Compiled { of, artifact }) => {
                let size = artifact.len() >> 10;
                match load(&engine, &module, of, &artifact) {
                    Ok(_) => format!("compiled, {size} KiB of code"),
                    Err(error) => panic!("{what}: {error}"),
                }
            },
            Ok(Reply::Invalid(message)) => panic!("{what}: {message}"),
            // Also code over the size limit, which the compiler does not send.
            Err(ipc_channel::TryRecvError::IpcError(_)) => "ended at a limit".to_owned(),
            Err(ipc_channel::TryRecvError::Empty) => panic!("{what}: not ended after 180 s"),
        };
        println!("{what}: {:?}, {outcome}", asked.elapsed());
        process.kill();
    }
}

/// The time of a compile in the asking process, as it was before issue #1990, and in a compiler
/// process, for the first start and after it. Run it in a release build, as the test above.
#[test]
#[ignore = "a measurement"]
fn times_before_and_after() {
    let engine = Engine::new(&config()).unwrap();
    // The first start comes first: nothing of the compiler's program is in memory yet, as far
    // as this program can tell.
    for (what, module) in [
        ("a small module, first start", module(2, 10)),
        ("a small module", module(2, 10)),
        ("a large module", module(100, 40_000)),
    ] {
        let asked = Instant::now();
        let (mut process, bytes, reply) = start(CompilerLockdown::new());
        let started = asked.elapsed();
        bytes.send(module.clone()).unwrap();
        let Reply::Compiled { of, artifact } = reply.recv().unwrap() else {
            panic!("{what}: not compiled");
        };
        load(&engine, &module, of, &artifact).unwrap();
        let after = asked.elapsed();
        process.kill();

        let asked = Instant::now();
        engine.precompile_module(&module).unwrap();
        println!(
            "{what} ({} KiB): in this process {:?}; in a compiler process {after:?}, of which \
             the start {started:?}",
            module.len() >> 10,
            asked.elapsed()
        );
    }
}
