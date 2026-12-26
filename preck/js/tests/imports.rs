// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `import()` and `import.meta` on Boa (issues #631 and #1820): the host's `ModuleHooks` are asked, and without
//! them an `import()` rejects, ends no process and reads no file.
//!
//! Every test runs on a thread of its own with a runtime, so with the feature `gc-stress` every allocation
//! collects as well. Boa only.

#![cfg(all(feature = "boa", target_pointer_width = "64"))]

use std::any::Any;
use std::ptr;
use std::rc::Rc;

use js::context::JSContext;
use js::dom::testing;
use js::jobs::run_jobs;
use js::jsapi::OnNewGlobalHookOption;
use js::jsval::{Int32Value, UndefinedValue};
use js::modules::{
    DynamicImport, Evaluation, ModuleHooks, RequestedModule, active_host_data, compile_module,
    evaluate, link, set_module_hooks,
};
use js::realm::AutoRealm;
use js::rooted;
use js::rust::wrappers2::JS_NewGlobalObject;
use js::rust::{
    JSEngine, RealmOptions, Runtime, SIMPLE_GLOBAL_CLASS, compile_script,
    error_info_from_error_object, error_info_from_exception_stack, execute_script,
};

/// Runs `test` in the realm of a new global.
fn in_a_realm(test: impl FnOnce(&mut JSContext) + Send + 'static) {
    testing::on_a_thread_of_its_own(move || {
        let mut runtime = Runtime::new(engine_handle());
        {
            let cx = runtime.cx();
            let options = RealmOptions::default();
            // SAFETY: the global is rooted at once.
            rooted!(&in(cx) let global = unsafe {
                JS_NewGlobalObject(
                    cx,
                    &SIMPLE_GLOBAL_CLASS,
                    ptr::null_mut(),
                    OnNewGlobalHookOption::FireOnNewGlobalHook,
                    &*options,
                )
            });
            let mut realm = AutoRealm::new_from_handle(cx, global.handle());
            test(&mut realm);
        }
        drop(runtime);
    });
}

/// A handle to the engine, which starts once in a process and stays for the rest of it.
fn engine_handle() -> js::rust::JSEngineHandle {
    static HANDLE: std::sync::OnceLock<std::sync::Mutex<js::rust::JSEngineHandle>> =
        std::sync::OnceLock::new();
    HANDLE
        .get_or_init(|| {
            let engine = JSEngine::init().expect("the engine starts once in a process");
            let handle = engine.handle();
            std::mem::forget(engine);
            std::sync::Mutex::new(handle)
        })
        .lock()
        .expect("the handle is not poisoned")
        .clone()
}

fn run(cx: &mut JSContext, code: &str) {
    let script = compile_script(cx, code, "a.js", 1);
    execute_script(cx, &script, None).expect("the script runs");
}

/// Whether `code` gives `true`.
fn is_true(cx: &mut JSContext, code: &str) -> bool {
    let script = compile_script(cx, code, "a.js", 1);
    rooted!(&in(cx) let mut rval = UndefinedValue());
    execute_script(cx, &script, Some(rval.handle_mut())).expect("the script runs");
    rval.get().is_boolean() && rval.get().to_boolean()
}

const IMPORT: &str = "
    globalThis.outcome = 'none';
    import('tests/a_module.js').then(
        module => { outcome = 'read: ' + module.read; },
        error => { outcome = error; });
";

#[test]
fn an_import_rejects_and_reads_no_file() {
    // The file is there, below the directory that Boa's own loader would read from.
    assert!(std::path::Path::new("tests/a_module.js").is_file());
    in_a_realm(|cx| {
        run(cx, IMPORT);
        assert!(is_true(cx, "outcome === 'none'"));
        assert!(run_jobs(cx));
        assert!(is_true(
            cx,
            "outcome instanceof TypeError && outcome.message === 'modules are not supported'"
        ));
    });
}

fn no_url(_: Option<Rc<dyn Any>>) -> String {
    String::from("test:module")
}

/// The data of the referrer, a `&str`, is put before the specifier. A specifier `no` is not resolved, and `active`
/// is answered with the data of the script or module whose code calls.
fn resolve(cx: &mut JSContext, data: Option<Rc<dyn Any>>, specifier: String) -> Option<String> {
    if specifier == "no" {
        js::error::throw_range_error(cx, c"no such specifier");
        return None;
    }
    if specifier == "active" {
        let active = active_host_data(cx).and_then(|data| data.downcast_ref::<&str>().copied());
        return Some(active.unwrap_or("none").to_owned());
    }
    let data = data.and_then(|data| data.downcast_ref::<&str>().copied());
    Some(format!("{}/{specifier}", data.unwrap_or("?")))
}

/// Ends each `import()` at once: `./no` is refused, another specifier gets a module that exports what was asked.
fn import(
    cx: &mut JSContext,
    data: Option<Rc<dyn Any>>,
    request: RequestedModule,
    import: DynamicImport,
) {
    let data = data.and_then(|data| data.downcast_ref::<&str>().copied());
    let asked = format!(
        "{} {} {:?} {}",
        data.unwrap_or("?"),
        request.specifier,
        request.module_type,
        request.unsupported_attribute
    );
    if request.specifier == "./no" {
        rooted!(&in(cx) let reason = Int32Value(7));
        return import.reject(cx, reason.handle());
    }
    let source = format!("export const asked = '{}';", asked.replace('\'', ""));
    let module = compile_module(cx, &source, "test:imported", 1).expect("the module parses");
    import.finish(cx, &module);
}

const HOOKS: ModuleHooks = ModuleHooks {
    import,
    url: no_url,
    resolve,
};

#[test]
fn the_host_ends_an_import_of_a_script() {
    in_a_realm(|cx| {
        set_module_hooks(cx, HOOKS);
        let script = compile_script(
            cx,
            "import('./a', { with: { type: 'json' } }).then(m => { globalThis.got = m.asked; }); \
             import('./b', { with: { other: 'x' } }).then(m => { globalThis.other = m.asked; }); \
             import('./no').catch(error => { globalThis.refused = error; });",
            "test.js",
            1,
        );
        script.set_host_data(Rc::new("script"));
        execute_script(cx, &script, None).expect("the script runs");
        assert!(run_jobs(cx));
        assert!(is_true(cx, r#"got === 'script ./a Some("json") false'"#));
        assert!(is_true(cx, "other === 'script ./b None true'"));
        assert!(is_true(cx, "refused === 7"));
    });
}

#[test]
fn import_meta_and_the_import_of_a_module() {
    in_a_realm(|cx| {
        set_module_hooks(cx, HOOKS);
        let module = compile_module(
            cx,
            "globalThis.url = import.meta.url; \
             globalThis.resolved = import.meta.resolve(5); \
             try { import.meta.resolve('no'); } catch (error) { globalThis.thrown = error.name; } \
             import('./c').then(m => { globalThis.got = m.asked; });",
            "test:module",
            1,
        )
        .expect("the module parses");
        module.set_host_data(Rc::new("module"));
        assert!(link(cx, &module).is_ok());
        assert!(matches!(evaluate(cx, &module), Evaluation::Done));
        assert!(run_jobs(cx));
        assert!(is_true(
            cx,
            "url === 'test:module' && resolved === 'module/5'"
        ));
        assert!(is_true(cx, "thrown === 'RangeError'"));
        assert!(is_true(cx, "got === 'module ./c None false'"));
    });
}

#[test]
fn the_active_script_is_the_one_whose_code_runs() {
    in_a_realm(|cx| {
        set_module_hooks(cx, HOOKS);
        let module = compile_module(
            cx,
            "globalThis.resolve = import.meta.resolve; \
             globalThis.ask = () => resolve('active'); \
             globalThis.own = ask();",
            "test:module",
            1,
        )
        .expect("the module parses");
        module.set_host_data(Rc::new("module"));
        assert!(link(cx, &module).is_ok());
        assert!(matches!(evaluate(cx, &module), Evaluation::Done));
        let script = compile_script(
            cx,
            "globalThis.direct = resolve('active'); globalThis.through = ask();",
            "test.js",
            1,
        );
        script.set_host_data(Rc::new("script"));
        execute_script(cx, &script, None).expect("the script runs");
        // A function's code belongs to the script that made it, also when another script calls it.
        assert!(is_true(
            cx,
            "own === 'module' && direct === 'script' && through === 'module'"
        ));
    });
}

#[test]
fn a_module_that_is_not_parsed_tells_the_place() {
    in_a_realm(|cx| {
        assert!(compile_module(cx, "export let a = 1;\n\n)", "test:broken", 1).is_err());
        rooted!(&in(cx) let mut value = UndefinedValue());
        let info = error_info_from_exception_stack(cx, value.handle_mut()).expect("an error");
        assert_eq!((info.filename.as_str(), info.line), ("test:broken", 3));
        // The message of an error object is its `message`, without the name.
        assert!(
            info.message.starts_with("unexpected token"),
            "{}",
            info.message
        );
        // The error keeps its place for whoever reports the same object later.
        rooted!(&in(cx) let object = value.to_object());
        let info = error_info_from_error_object(cx, object.handle()).expect("an error object");
        assert_eq!((info.filename.as_str(), info.line), ("test:broken", 3));
    });
}

/// A link error names the module and the place of the `import` that found no export, also when that is a
/// dependency of the module that is linked.
#[test]
fn a_link_error_tells_the_place_of_the_import_in_a_dependency() {
    in_a_realm(|cx| {
        let main = compile_module(cx, "import './dep.js';", "test:main", 1).unwrap();
        let dep = compile_module(cx, "\nimport { x } from './c.js';", "test:dep", 1).unwrap();
        let c = compile_module(cx, "export let y = 1;", "test:c", 1).unwrap();
        main.set_imported(&main.requests()[0], &dep);
        dep.set_imported(&dep.requests()[0], &c);
        assert!(link(cx, &main).is_err());
        rooted!(&in(cx) let mut value = UndefinedValue());
        let info = error_info_from_exception_stack(cx, value.handle_mut()).expect("an error");
        assert_eq!(
            (info.filename.as_str(), info.line, info.col),
            ("test:dep", 2, 10)
        );
        assert!(!info.message.contains(" at line "), "{}", info.message);
    });
}

/// The same for a re-export that finds no export. SpiderMonkey's column for `y as z` is that of the
/// whole specifier, which is also that of `y`, the name asked for.
#[test]
fn a_link_error_tells_the_place_of_a_re_export() {
    in_a_realm(|cx| {
        let main = compile_module(cx, "import './dep.js';", "test:main", 1).unwrap();
        let dep = compile_module(cx, "\nexport { y as z } from './c.js';", "test:dep", 1).unwrap();
        let c = compile_module(cx, "export let x = 1;", "test:c", 1).unwrap();
        main.set_imported(&main.requests()[0], &dep);
        dep.set_imported(&dep.requests()[0], &c);
        assert!(link(cx, &main).is_err());
        rooted!(&in(cx) let mut value = UndefinedValue());
        let info = error_info_from_exception_stack(cx, value.handle_mut()).expect("an error");
        assert_eq!(
            (info.filename.as_str(), info.line, info.col),
            ("test:dep", 2, 10)
        );
        assert!(!info.message.contains(" at line "), "{}", info.message);
    });
}
