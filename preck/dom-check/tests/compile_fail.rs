// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What must not compile (issue 10 of `docs/design/boa-swap/milestone-2.md`).
//!
//! - **`#[no_trace]` on a type that is traceable** (decision D5): the derive's assertion that a
//!   type with `#[no_trace]` has no `JSTraceable` impl is what stands in for `crown`'s lint
//!   against forgotten traces on Boa. It must refuse the field with either engine; a reason
//!   (`#[no_trace = "…"]`) must switch the assertion off; and a type that is not traceable must
//!   be accepted.
//! - **A DOM struct whose alignment is above 16** (Boa only): `#[dom_struct]` asserts it where the
//!   struct is made, and not only where `Dom::new` first allocates one.
//! - **A collection while an `UnrootedDom` is alive** (Boa only, issue 11): `UnrootedDom<'a, T>`
//!   borrows the `NoGC` token of the context, and a collection needs `&mut JSContext`.
//!
//! A refusal at compile time can only be seen by compiling something, so each test runs `rustc`
//! on a small program, against the crates as Cargo built them for this test: the macros, `js` and
//! `preck_dom_check`. Where those are, Cargo is asked, through the JSON messages of `cargo test
//! --no-run`, and the test does not look into the target directory itself. The call has exactly
//! the packages, features and targets of the `cargo test` that is running this test (they are in
//! `OUTER`, and must be kept in step with `.github/workflows/build-linux.yml`), so Cargo finds
//! every unit built already and compiles nothing. A call with other packages or targets, such as
//! `cargo build -p preck-dom-check --lib`, unifies the features of the dependencies differently
//! and so builds them again: on SpiderMonkey that took ten minutes in CI. Run with
//! `-- --nocapture` to see what `rustc` said.
//!
//! None of this is about the collector, so none of it is run under the feature `gc-stress`
//! (issue 15), whose command has other features than `OUTER` and would make Cargo build the
//! crates again for each test.

#![cfg(not(feature = "gc-stress"))]

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::OnceLock;

/// The crates that a program needs, by the name that the program gives them.
#[derive(Debug)]
struct Built {
    externs: HashMap<&'static str, PathBuf>,
    /// The directories of every crate of the build, each one once.
    dependencies: Vec<PathBuf>,
}

/// The package of each crate, and the name that a program writes for it.
const PACKAGES: [(&str, &str); 6] = [
    ("preck-dom-check", "preck_dom_check"),
    ("preck-js", "js"),
    ("servo-dom-struct", "dom_struct"),
    ("servo-jstraceable-derive", "jstraceable_derive"),
    ("servo-deny-public-fields", "deny_public_fields"),
    ("malloc_size_of_derive", "malloc_size_of_derive"),
];

fn package_name(package_id: &str) -> Option<&str> {
    // `path+file:///tree/preck/js#preck-js@0.1.0`, or `registry+https://…#name@1.2.3`.
    let after = package_id.rsplit_once('#')?.1;
    let name = after.split('@').next()?;
    // A package id may also be `path+file:///tree/preck/js#0.1.0`, which has the directory's
    // name as its name.
    Some(name)
}

/// Reads the output of `cargo build --message-format=json`: one message on each line, and one of
/// the kind `compiler-artifact` for each crate that the build needed.
fn built_from(messages: &str) -> Built {
    let mut externs = HashMap::new();
    let mut dependencies = Vec::new();
    for line in messages.lines() {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if message["reason"] != "compiler-artifact" {
            continue;
        }
        let files: Vec<PathBuf> = message["filenames"]
            .as_array()
            .map(|names| {
                names
                    .iter()
                    .filter_map(|name| name.as_str().map(PathBuf::from))
                    .collect()
            })
            .unwrap_or_default();
        for file in &files {
            let directory = file
                .parent()
                .expect("the directory of a file")
                .to_path_buf();
            if !dependencies.contains(&directory) {
                dependencies.push(directory);
            }
        }
        let package = message["package_id"].as_str().and_then(package_name);
        let Some((_, name)) = PACKAGES
            .iter()
            .find(|(package_of_crate, _)| Some(*package_of_crate) == package)
        else {
            continue;
        };
        // The library, which is an rlib, or the macros, which are a shared library.
        let library = files.iter().find(|file| {
            file.extension().is_some_and(|extension| {
                ["rlib", "so", "dylib", "dll"]
                    .iter()
                    .any(|wanted| extension.eq_ignore_ascii_case(wanted))
            })
        });
        if let Some(library) = library {
            externs.insert(*name, library.clone());
        }
    }
    Built {
        externs,
        dependencies,
    }
}

/// The packages and features of the `cargo test` that runs this test, as the workflow and
/// `docs/checks.md` write them. They are the whole of what makes the call in `built` find every
/// unit built already: another set unifies the features of the dependencies differently, and
/// builds them again.
#[cfg(feature = "boa")]
const OUTER: [&str; 9] = [
    "--package",
    "preck-js",
    "--package",
    "preck-js-check",
    "--package",
    "preck-dom-check",
    "--no-default-features",
    "--features",
    "boa",
];
#[cfg(not(feature = "boa"))]
const OUTER: [&str; 7] = [
    "--package",
    "preck-js-check",
    "--package",
    "preck-dom-check",
    "--no-default-features",
    "--features",
    "spidermonkey",
];

/// Has Cargo say where the crates are; once for all tests.
///
/// `cargo test --no-run` with the arguments of `OUTER` makes the same units as the run that is
/// running this test, finds them built, and prints one message for each. It builds nothing.
fn built() -> &'static Built {
    static BUILT: OnceLock<Built> = OnceLock::new();
    BUILT.get_or_init(|| {
        let mut cargo = Command::new(env!("CARGO"));
        cargo
            .args(["test", "--locked", "--no-run", "--message-format=json"])
            .args(OUTER);
        let output = cargo
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("cargo runs");
        assert!(
            output.status.success(),
            "cargo could not find the crates of preck-dom-check:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let built = built_from(&String::from_utf8_lossy(&output.stdout));
        for (_, name) in PACKAGES {
            assert!(
                built.externs.contains_key(name),
                "no library of {name} in the messages of Cargo"
            );
        }
        built
    })
}

/// What a program that uses the macros starts with: the names that their output looks for, at
/// the root of the program.
const PRELUDE: &str = r"
#![allow(unused)]
#[macro_use]
extern crate jstraceable_derive;

use dom_struct::dom_struct;
use malloc_size_of_derive::MallocSizeOf;
use preck_dom_check::{
    DomObject, HasParent, JSTraceable, MutDomObject, Reflector, malloc_size_of, script_bindings,
};

/// A type that is traceable, and one that is not.
pub struct Held;

// SAFETY: it holds nothing.
unsafe impl JSTraceable for Held {
    js::custom_trace!(this, mark, {});
}

js::impl_finalize!(Held);

pub struct NotTraceable(pub u32);
";

fn compile(name: &str, program: &str) -> Output {
    let built = built();

    let directory =
        std::env::temp_dir().join(format!("preck_dom_check_{name}_{}", std::process::id()));
    fs::create_dir_all(&directory).expect("a temporary directory");
    let source = directory.join("lib.rs");
    fs::write(&source, format!("{PRELUDE}{program}")).expect("the source file");

    // `--emit=metadata` is enough: the assertions that these programs trip are evaluated when
    // the crate is checked, which is before any code is made.
    let mut rustc = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()));
    rustc
        .arg("--edition=2024")
        .arg("--crate-type=lib")
        .arg("--crate-name=program")
        .arg("--emit=metadata")
        .arg("--out-dir")
        .arg(&directory);
    for (name, path) in &built.externs {
        rustc
            .arg("--extern")
            .arg(format!("{name}={}", path.display()));
    }
    for dependency in &built.dependencies {
        rustc
            .arg("-L")
            .arg(format!("dependency={}", dependency.display()));
    }
    let output = rustc.arg(&source).output().expect("rustc runs");

    fs::remove_dir_all(&directory).ok();
    output
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn no_trace_on_a_type_that_is_not_traceable_compiles() {
    let output = compile(
        "no_trace_ok",
        "
        #[derive(JSTraceable)]
        pub struct Fine {
            traced: Held,
            #[no_trace]
            number: NotTraceable,
        }
        ",
    );
    assert!(
        output.status.success(),
        "must compile:\n{}",
        stderr_of(&output)
    );
}

#[test]
fn no_trace_on_a_type_that_is_traceable_does_not_compile() {
    let output = compile(
        "no_trace_bad",
        "
        #[derive(JSTraceable)]
        pub struct Bad {
            #[no_trace]
            held: Held,
        }
        ",
    );
    let stderr = stderr_of(&output);
    // Shown with `-- --nocapture`.
    eprintln!("--- rustc output for #[no_trace] on a traceable type ---\n{stderr}");
    assert!(
        !output.status.success(),
        "#[no_trace] on a traceable type must not compile"
    );
    // The derive's guard is a generic trait with a blanket impl that a second impl makes
    // ambiguous, which rustc reports as a type that it cannot infer. The error is on the field's
    // type, and says so by naming the trait.
    assert!(
        stderr.contains("NoTraceOnJSTraceable"),
        "the output does not name the derive's guard:\n{stderr}"
    );
    assert!(
        stderr.contains("type annotations needed"),
        "the output is not the ambiguity that the guard makes:\n{stderr}"
    );
}

#[test]
fn no_trace_with_a_reason_on_a_type_that_is_traceable_compiles() {
    let output = compile(
        "no_trace_reason",
        r#"
        #[derive(JSTraceable)]
        pub struct Trusted {
            #[no_trace = "holds nothing, and is left out on purpose"]
            held: Held,
        }
        "#,
    );
    assert!(
        output.status.success(),
        "must compile:\n{}",
        stderr_of(&output)
    );
}

#[test]
fn no_trace_on_a_container_of_a_traceable_type_does_not_compile() {
    // The derive also refuses a map whose keys or values are traceable.
    let output = compile(
        "no_trace_map",
        "
        use std::collections::HashMap;
        #[derive(JSTraceable)]
        pub struct Bad {
            #[no_trace]
            map: HashMap<u32, Held>,
        }
        ",
    );
    assert!(
        !output.status.success(),
        "#[no_trace] on a map of a traceable type must not compile"
    );
}

/// A DOM struct with a field of the given alignment, written with `#[dom_struct]`.
#[cfg(all(
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
))]
fn dom_struct_aligned(align: usize) -> String {
    format!(
        r#"
        #[repr(align({align}))]
        pub struct Aligned(pub u8);

        impl malloc_size_of::MallocSizeOf for Aligned {{
            fn size_of(&self, _: &mut malloc_size_of::MallocSizeOfOps) -> usize {{ 0 }}
        }}

        #[dom_struct]
        pub struct Node {{
            reflector_: Reflector,
            #[no_trace]
            aligned: Aligned,
        }}
        "#
    )
}

#[cfg(all(
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
))]
mod dom_struct_alignment {
    use super::*;

    /// The text of the assertion that `js::dom_struct_impl!` writes
    /// (`preck/js/src/boa/dom/macros.rs`).
    const MESSAGE: &str = "js::dom: the alignment of a DOM object must be 16 or less, or it cannot be found again from a reference to its parent";

    #[test]
    fn a_dom_struct_of_alignment_16_compiles() {
        let output = compile("align16", &dom_struct_aligned(16));
        assert!(
            output.status.success(),
            "must compile:\n{}",
            stderr_of(&output)
        );
    }

    #[test]
    fn a_dom_struct_of_alignment_above_16_does_not_compile() {
        for align in [32, 64] {
            let output = compile(&format!("align{align}"), &dom_struct_aligned(align));
            let stderr = stderr_of(&output);
            // Shown with `-- --nocapture`.
            eprintln!("--- rustc output for a #[dom_struct] of alignment {align} ---\n{stderr}");
            assert!(
                !output.status.success(),
                "a #[dom_struct] of alignment {align} must not compile"
            );
            assert!(
                stderr.contains(MESSAGE),
                "the output does not have the message of the assertion:\n{stderr}"
            );
        }
    }
}

/// `UnrootedDom<'a, T>` borrows the `NoGC` token (issue 11): while one is alive, a collection,
/// which takes `&mut JSContext`, is refused by the borrow checker, as it is on SpiderMonkey.
#[cfg(all(
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
))]
mod unrooted_dom {
    use super::*;

    /// What the programs below start with.
    const NAMES: &str = r"
        use js::context::JSContext;
        use js::dom::{Dom, DomRoot, MutDom, MutNullableDom};
        use js::jsapi::GCReason;
        use js::rust::wrappers2::JS_GC;
        use preck_dom_check::model::Node;
    ";

    /// What the borrow checker says of a collection that is asked for while the token is
    /// borrowed.
    const MESSAGE: &str = "cannot borrow `*cx` as mutable because it is also borrowed as immutable";

    /// A function that makes an `UnrootedDom` in `make`, asks for a collection, and then uses
    /// the `UnrootedDom`, so that it is alive at the collection. `drop_first` drops it before.
    fn program(make: &str, drop_first: bool) -> String {
        let drop_it = if drop_first { "drop(unrooted);" } else { "" };
        let use_it = if drop_first { "" } else { "drop(unrooted);" };
        format!(
            r"
            {NAMES}
            pub fn collect(
                cx: &mut JSContext,
                cell: &MutNullableDom<Node>,
                always: &MutDom<Node>,
                dom: &Dom<Node>,
                root: DomRoot<Node>,
            ) {{
                let unrooted = {make};
                {drop_it}
                // SAFETY: nothing here runs; the program is only compiled.
                unsafe {{ JS_GC(cx, GCReason::API) }};
                {use_it}
            }}
            "
        )
    }

    /// The ways to an `UnrootedDom`: each takes the token that `cx.no_gc()` gives.
    const MAKES: [(&str, &str); 4] = [
        (
            "nullable",
            "cell.get_unrooted(cx.no_gc()).expect(\"a value\")",
        ),
        ("mut", "always.get_unrooted(cx.no_gc())"),
        ("dom", "dom.as_unrooted(cx.no_gc())"),
        ("root", "root.as_unrooted(cx.no_gc())"),
    ];

    #[test]
    fn a_collection_while_an_unrooted_dom_is_alive_does_not_compile() {
        for (name, make) in MAKES {
            let output = compile(&format!("unrooted_{name}"), &program(make, false));
            let stderr = stderr_of(&output);
            // Shown with `-- --nocapture`.
            eprintln!(
                "--- rustc output for a collection beside an UnrootedDom ({name}) ---\n{stderr}"
            );
            assert!(
                !output.status.success(),
                "a collection while an UnrootedDom ({name}) is alive must not compile"
            );
            assert!(
                stderr.contains(MESSAGE),
                "the output is not the borrow checker's refusal ({name}):\n{stderr}"
            );
        }
    }

    /// The same programs with the `UnrootedDom` dropped before the collection compile, so the
    /// refusal above is the token's and not a mistake of the programs.
    #[test]
    fn a_collection_after_the_unrooted_dom_is_dropped_compiles() {
        for (name, make) in MAKES {
            let output = compile(&format!("rooted_{name}"), &program(make, true));
            assert!(
                output.status.success(),
                "must compile ({name}):\n{}",
                stderr_of(&output)
            );
        }
    }
}

#[test]
fn cargo_messages_are_read_for_the_crates_that_the_programs_need() {
    let messages = r#"{"reason":"compiler-artifact","package_id":"path+file:///tree/preck/js#preck-js@0.1.0","target":{"kind":["lib"],"crate_types":["lib"],"name":"js"},"filenames":["/tree/target/debug/libjs.rlib","/tree/target/debug/libjs.rmeta"],"executable":null,"fresh":true}
{"reason":"compiler-artifact","package_id":"path+file:///tree/components/dom_struct#servo-dom-struct@0.9.0","target":{"kind":["proc-macro"],"crate_types":["proc-macro"],"name":"servo_dom_struct"},"filenames":["/tree/target/debug/deps/libservo_dom_struct-1.so"],"executable":null,"fresh":true}
{"reason":"compiler-artifact","package_id":"registry+https://github.com/rust-lang/crates.io-index#quote@1.0.47","target":{"kind":["lib"],"crate_types":["lib"],"name":"quote"},"filenames":["/tree/target/debug/build/quote/1/out/libquote.rlib"],"executable":null,"fresh":true}
{"reason":"build-finished","success":true}
"#;
    let built = built_from(messages);
    assert_eq!(
        built.externs["js"],
        PathBuf::from("/tree/target/debug/libjs.rlib")
    );
    assert_eq!(
        built.externs["dom_struct"],
        PathBuf::from("/tree/target/debug/deps/libservo_dom_struct-1.so")
    );
    // Every other crate is not named, and its directory is searched all the same.
    assert_eq!(built.externs.len(), 2);
    assert_eq!(
        built.dependencies,
        [
            PathBuf::from("/tree/target/debug"),
            PathBuf::from("/tree/target/debug/deps"),
            PathBuf::from("/tree/target/debug/build/quote/1/out"),
        ]
    );
}
