// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Nothing in a content process maps executable memory.
//!
//! The plan (`docs/design/boa-swap.md`, section 3) runs JavaScript on Boa and WebAssembly on
//! Wasmtime's interpreter, Pulley, so that a content process never needs to create machine code.
//! This test keeps that true. It is the probe `docs/design/boa-swap/probe/src/bin/nojit.rs`, kept
//! as a test.
//!
//! On Linux the ban is `prctl(PR_SET_MDWE, PR_MDWE_REFUSE_EXEC_GAIN)`, available from kernel 6.3:
//! from then on the kernel refuses to map memory that is both writable and executable, and
//! refuses to make existing memory executable. Inside a process that has applied the ban, the
//! test checks that
//!
//! 1. the kernel accepted the ban, and refuses both ways of getting new machine code;
//! 2. Boa runs JavaScript;
//! 3. Wasmtime compiles a module to Pulley bytecode and interprets it;
//! 4. JavaScript calls Wasm and Wasm calls back into JavaScript;
//! 5. Wasmtime's compiler for the machine's own code, Cranelift, is refused.
//!
//! The ban cannot be lifted, so it must not reach the test runner. The test
//! `no_new_machine_code` therefore starts this same test program again as a child process, with
//! the one test `child_checks` selected, and reads what the child reports. `child_checks` does
//! nothing unless the parent has asked for it.
//!
//! The test is skipped, with a message on standard error, on a system that is not Linux and on a
//! Linux kernel older than 6.3. Run it with `-- --nocapture` to see the message.

#![cfg(feature = "boa")]

#[cfg(all(not(feature = "spidermonkey"), target_pointer_width = "64"))]
mod wasm_common;

/// The variable with which the parent test asks `child_checks` to run.
const CHILD_VARIABLE: &str = "PRECK_NO_NEW_MACHINE_CODE_CHILD";

/// The line the child prints last, when every check passed. Without it the parent fails the
/// test, so a child that ran no checks (a renamed test, a filter that matched nothing) is caught.
#[cfg(target_os = "linux")]
const SUCCESS_LINE: &str = "no-new-machine-code: all checks passed";

/// The parent: starts the child, which applies the ban, and reads what it says.
#[test]
fn no_new_machine_code() {
    #[cfg(not(target_os = "linux"))]
    {
        eprintln!("skipped: the ban on new machine code (PR_SET_MDWE) exists only on Linux");
    }
    #[cfg(target_os = "linux")]
    {
        match linux::kernel_release() {
            Some((major, minor)) if (major, minor) >= (6, 3) => {},
            Some((major, minor)) => {
                eprintln!(
                    "skipped: the kernel is {major}.{minor}; PR_SET_MDWE needs Linux 6.3 or newer"
                );
                return;
            },
            None => {
                eprintln!(
                    "skipped: could not read the kernel version, so PR_SET_MDWE is not assumed"
                );
                return;
            },
        }

        let program = std::env::current_exe().expect("the path of this test program");
        let output = std::process::Command::new(program)
            .args([
                "--exact",
                "child_checks",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD_VARIABLE, "1")
            .output()
            .expect("start the child process");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && stdout.lines().any(|line| line == SUCCESS_LINE),
            "the child process did not pass every check ({}).\n--- its output ---\n{stdout}\n--- its errors ---\n{stderr}",
            output.status,
        );
        println!("{stdout}");
    }
}

/// The child: applies the ban to itself, then runs the checks. Ignored, so that a plain test run
/// never applies the ban to the runner; the parent selects it with `--ignored`.
#[test]
#[ignore = "runs only as the child process of no_new_machine_code"]
fn child_checks() {
    if std::env::var_os(CHILD_VARIABLE).is_none() {
        eprintln!(
            "skipped: this test applies a ban that cannot be lifted; it is run by no_new_machine_code"
        );
        return;
    }
    #[cfg(target_os = "linux")]
    linux::run_checks();
}

#[cfg(target_os = "linux")]
mod linux {
    use std::cell::RefCell;

    use boa_engine::{
        Context, JsArgs, JsNativeError, JsObject, JsResult, JsString, JsValue, NativeFunction,
        Source,
    };
    use wasmtime::{Caller, Config, Engine, Linker, Module, Store, TypedFunc};

    const PR_SET_MDWE: libc::c_int = 65;
    const PR_GET_MDWE: libc::c_int = 66;
    const PR_MDWE_REFUSE_EXEC_GAIN: libc::c_ulong = 1;

    /// The module of the probe, as bytes, so that the test needs no text-format parser:
    ///
    /// ```wat
    /// (module
    ///   (import "env" "js_double" (func $js_double (param i32) (result i32)))
    ///   (func $fib (export "fib") (param i32) (result i32)
    ///     (if (result i32) (i32.lt_s (local.get 0) (i32.const 2))
    ///       (then (local.get 0))
    ///       (else (i32.add (call $fib (i32.sub (local.get 0) (i32.const 1)))
    ///                      (call $fib (i32.sub (local.get 0) (i32.const 2)))))))
    ///   (func (export "double_then_add") (param i32 i32) (result i32)
    ///     (i32.add (call $js_double (local.get 0)) (local.get 1))))
    /// ```
    #[rustfmt::skip]
    const WASM: &[u8] = &[
        // Header: magic and version 1.
        0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
        // Types: (i32) -> i32, and (i32, i32) -> i32.
        0x01, 0x0c, 0x02, 0x60, 0x01, 0x7f, 0x01, 0x7f, 0x60, 0x02, 0x7f, 0x7f, 0x01, 0x7f,
        // Imports: env.js_double, of the first type. It is function 0.
        0x02, 0x11, 0x01, 0x03, b'e', b'n', b'v',
        0x09, b'j', b's', b'_', b'd', b'o', b'u', b'b', b'l', b'e', 0x00, 0x00,
        // Functions: fib (function 1) of the first type, double_then_add (function 2) of the second.
        0x03, 0x03, 0x02, 0x00, 0x01,
        // Exports: fib and double_then_add.
        0x07, 0x19, 0x02,
        0x03, b'f', b'i', b'b', 0x00, 0x01,
        0x0f, b'd', b'o', b'u', b'b', b'l', b'e', b'_', b't', b'h', b'e', b'n', b'_', b'a', b'd', b'd',
        0x00, 0x02,
        // Code.
        0x0a, 0x28, 0x02,
        // fib: if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
        0x1c, 0x00,
        0x20, 0x00, 0x41, 0x02, 0x48, 0x04, 0x7f,
        0x20, 0x00,
        0x05,
        0x20, 0x00, 0x41, 0x01, 0x6b, 0x10, 0x01,
        0x20, 0x00, 0x41, 0x02, 0x6b, 0x10, 0x01,
        0x6a, 0x0b, 0x0b,
        // double_then_add: js_double(a) + b
        0x09, 0x00, 0x20, 0x00, 0x10, 0x00, 0x20, 0x01, 0x6a, 0x0b,
    ];

    /// What Wasm's host functions can reach.
    struct Host {
        /// The JavaScript context of the call in progress. Null outside a call.
        context: *mut Context,
        /// The JavaScript function behind the import `env.js_double`.
        js_double: Option<JsObject>,
    }

    struct Wasm {
        store: Store<Host>,
        fib: TypedFunc<i32, i32>,
        double_then_add: TypedFunc<(i32, i32), i32>,
    }

    thread_local! {
        static INSTANCE: RefCell<Option<Wasm>> = const { RefCell::new(None) };
    }

    struct Report {
        failures: usize,
        count: usize,
    }

    impl Report {
        fn check(&mut self, name: &str, ok: bool) {
            self.count += 1;
            if !ok {
                self.failures += 1;
            }
            println!(
                "{} {:2}. {name}",
                if ok { "PASS" } else { "FAIL" },
                self.count
            );
        }
    }

    /// The kernel's major and minor version, from `uname`: `6.8.0-1017-azure` is `(6, 8)`.
    pub fn kernel_release() -> Option<(u32, u32)> {
        let mut name: libc::utsname = unsafe { std::mem::zeroed() };
        if unsafe { libc::uname(&mut name) } != 0 {
            return None;
        }
        let release: Vec<u8> = name
            .release
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8)
            .collect();
        parse_release(&String::from_utf8_lossy(&release))
    }

    fn parse_release(release: &str) -> Option<(u32, u32)> {
        let mut numbers = release
            .split(|c: char| !c.is_ascii_digit())
            .filter(|part| !part.is_empty());
        let major = numbers.next()?.parse().ok()?;
        let minor = numbers.next()?.parse().ok()?;
        Some((major, minor))
    }

    /// Tries to obtain executable memory the two ways a JIT compiler does: a mapping that is
    /// writable and executable, and a written mapping that is then made executable.
    fn can_make_code() -> (bool, bool) {
        unsafe {
            let len = 4096;
            let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;
            let rwx = libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
                flags,
                -1,
                0,
            );
            let rwx_ok = rwx != libc::MAP_FAILED;
            if rwx_ok {
                libc::munmap(rwx, len);
            }
            let rw = libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                flags,
                -1,
                0,
            );
            assert_ne!(rw, libc::MAP_FAILED);
            let flip_ok = libc::mprotect(rw, len, libc::PROT_READ | libc::PROT_EXEC) == 0;
            libc::munmap(rw, len);
            (rwx_ok, flip_ok)
        }
    }

    /// Compiles the module for `target` (`None` is the machine's own code) and instantiates it.
    fn build_wasm(target: Option<&str>) -> wasmtime::Result<Wasm> {
        let mut config = Config::new();
        if let Some(target) = target {
            config.target(target)?;
        }
        let engine = Engine::new(&config)?;
        let module = Module::new(&engine, WASM)?;
        let mut linker = Linker::<Host>::new(&engine);
        linker.func_wrap(
            "env",
            "js_double",
            |caller: Caller<'_, Host>, x: i32| -> wasmtime::Result<i32> {
                let host = caller.data();
                let function = host
                    .js_double
                    .clone()
                    .ok_or_else(|| wasmtime::format_err!("js_double is not set"))?;
                // The JavaScript call that entered Wasm lent us its context.
                let context = unsafe { host.context.as_mut() }
                    .ok_or_else(|| wasmtime::format_err!("no JavaScript call in progress"))?;
                let result = function
                    .call(&JsValue::undefined(), &[JsValue::from(x)], context)
                    .map_err(|error| wasmtime::format_err!("js_double threw: {error}"))?;
                result
                    .to_i32(context)
                    .map_err(|error| wasmtime::format_err!("js_double: not a number: {error}"))
            },
        )?;
        let mut store = Store::new(
            &engine,
            Host {
                context: std::ptr::null_mut(),
                js_double: None,
            },
        );
        let instance = linker.instantiate(&mut store, &module)?;
        let fib = instance.get_typed_func::<i32, i32>(&mut store, "fib")?;
        let double_then_add =
            instance.get_typed_func::<(i32, i32), i32>(&mut store, "double_then_add")?;
        Ok(Wasm {
            store,
            fib,
            double_then_add,
        })
    }

    /// `wasmDoubleThenAdd(a, b)`: JavaScript calls Wasm, which calls back into JavaScript.
    fn wasm_double_then_add(
        _: &JsValue,
        args: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        let a = args.get_or_undefined(0).to_i32(context)?;
        let b = args.get_or_undefined(1).to_i32(context)?;
        let mut wasm = INSTANCE
            .with(|w| w.borrow_mut().take())
            .ok_or_else(|| JsNativeError::error().with_message("Wasm is not set up"))?;
        if wasm.store.data().js_double.is_none() {
            let function = context
                .global_object()
                .get(JsString::from("double"), context)?;
            wasm.store.data_mut().js_double = function.as_object();
        }
        wasm.store.data_mut().context = std::ptr::from_mut(context);
        let result = wasm.double_then_add.call(&mut wasm.store, (a, b));
        wasm.store.data_mut().context = std::ptr::null_mut();
        INSTANCE.with(|w| *w.borrow_mut() = Some(wasm));
        match result {
            Ok(value) => Ok(JsValue::from(value)),
            Err(error) => Err(JsNativeError::error()
                .with_message(format!("Wasm trapped: {error}"))
                .into()),
        }
    }

    fn eval_to_string(context: &mut Context, script: &str) -> String {
        let value = context
            .eval(Source::from_bytes(script))
            .unwrap_or_else(|error| panic!("the script failed: {error}"));
        value
            .to_string(context)
            .expect("the result is not a string")
            .to_std_string_escaped()
    }

    /// Applies the ban to this process, runs every check, prints one line for each, and panics
    /// if any failed.
    pub fn run_checks() {
        let mut report = Report {
            failures: 0,
            count: 0,
        };

        let set = unsafe { libc::prctl(PR_SET_MDWE, PR_MDWE_REFUSE_EXEC_GAIN, 0, 0, 0) };
        let get = unsafe { libc::prctl(PR_GET_MDWE, 0, 0, 0, 0) };
        report.check(
            "the kernel accepted the ban on new executable memory",
            set == 0 && get == 1,
        );
        let (rwx, flip) = can_make_code();
        report.check("writable and executable memory is refused", !rwx);
        report.check("making written memory executable is refused", !flip);

        // JavaScript on Boa: closures, a regular expression, typed arrays, JSON and a promise job.
        let context = &mut Context::default();
        let script = r#"
            var calls = 0;
            function double(x) { calls++; return x * 2; }
            var words = "the quick brown fox".split(" ").map(function (w) { return w.length; });
            var digits = /(\d+)-(\d+)/.exec("range 10-32")[2];
            var bytes = new Uint8Array(1000); for (var i = 0; i < 1000; i++) bytes[i] = i;
            var later = 0; Promise.resolve(5).then(function (v) { later = v; });
            JSON.stringify({ words: words, digits: digits, sum: bytes.reduce(function (a, b) { return a + b; }, 0) });
        "#;
        report.check(
            "Boa runs JavaScript, a regular expression included",
            eval_to_string(context, script) == r#"{"words":[3,5,5,3],"digits":"32","sum":124716}"#,
        );
        context.run_jobs().expect("run the promise jobs");
        report.check(
            "Boa runs a promise job",
            eval_to_string(context, "later") == "5",
        );

        // Wasm on Wasmtime's interpreter, Pulley.
        match build_wasm(Some("pulley64")) {
            Ok(mut wasm) => {
                let fib = wasm.fib.call(&mut wasm.store, 20);
                report.check(
                    "Wasmtime compiles a module to Pulley bytecode and interprets it",
                    matches!(fib, Ok(6765)),
                );
                INSTANCE.with(|w| *w.borrow_mut() = Some(wasm));
                context
                    .register_global_builtin_callable(
                        JsString::from("wasmDoubleThenAdd"),
                        2,
                        NativeFunction::from_fn_ptr(wasm_double_then_add),
                    )
                    .expect("register wasmDoubleThenAdd");
                report.check(
                    "JavaScript calls Wasm, and Wasm calls back into JavaScript",
                    eval_to_string(
                        context,
                        "[wasmDoubleThenAdd(20, 2), wasmDoubleThenAdd(1, 1), calls].join()",
                    ) == "42,3,2",
                );
            },
            Err(error) => {
                println!("     Pulley failed: {error:?}");
                report.check(
                    "Wasmtime compiles a module to Pulley bytecode and interprets it",
                    false,
                );
            },
        }

        // Wasm compiled to machine code by Cranelift needs executable memory, so it must fail.
        let native = build_wasm(None).and_then(|mut wasm| wasm.fib.call(&mut wasm.store, 20));
        if let Err(error) = &native {
            println!(
                "     Cranelift to machine code, as expected, failed: {}",
                format!("{error:?}").lines().next().unwrap_or("")
            );
        }
        report.check(
            "Wasmtime's machine-code compiler is refused under the ban",
            native.is_err(),
        );

        // The same through `js::wasm`, which is what `WebAssembly` is in a page.
        #[cfg(all(not(feature = "spidermonkey"), target_pointer_width = "64"))]
        {
            use super::wasm_common::{self, Builder, I32};
            let context = &mut wasm_common::context();
            let both = [wasm_common::get(0), wasm_common::call(0)].concat();
            let module = Builder::default().import("f", &[I32], &[I32]).function(
                "through",
                &[I32],
                &[I32],
                &both,
            );
            wasm_common::declare(context, "MODULE", &module);
            report.check(
                "`js::wasm` compiles, instantiates and calls in both directions",
                wasm_common::eval(
                    context,
                    "instantiate(MODULE, { env: { f: x => x * 2 } }).through(21)",
                ) == "42",
            );
        }

        println!("\n{} checks, {} failed.", report.count, report.failures);
        assert_eq!(report.failures, 0, "a check of the ban failed");
        println!("{}", super::SUCCESS_LINE);
    }

    #[test]
    fn kernel_release_is_read_from_the_release_string() {
        assert_eq!(parse_release("6.8.0-1017-azure"), Some((6, 8)));
        assert_eq!(parse_release("7.0.14-32-pve"), Some((7, 0)));
        assert_eq!(parse_release("5.15.0"), Some((5, 15)));
        assert_eq!(parse_release("6.3"), Some((6, 3)));
        assert_eq!(parse_release("nonsense"), None);
    }
}
