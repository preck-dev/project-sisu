/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;
use std::{env, fmt};

use phf_shared::{self, FmtConst};
use serde_json::{self, Value};

fn main() {
    let start = Instant::now();

    let style_out_dir = PathBuf::from(env::var_os("DEP_SERVO_STYLE_CRATE_OUT_DIR").unwrap());
    let css_properties_json = style_out_dir.join("css-properties.json");
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());

    println!("cargo:out_dir={}", out_dir.display());

    let engine = engine();

    println!("cargo::rerun-if-changed=webidls");
    println!("cargo::rerun-if-changed=codegen");
    println!("cargo::rerun-if-changed=tests/webidls");
    println!("cargo::rerun-if-changed=tests/Bindings.conf");
    println!("cargo::rerun-if-changed={}", css_properties_json.display());
    println!("cargo::rerun-if-changed=third_party/WebIDL/parser/WebIDL.py");
    println!("cargo::rerun-if-changed=third_party/ply");

    let mut generator = find_python();
    generator.arg("codegen/run.py").arg("--engine").arg(engine);
    // The test build (the feature `generator-tests`, issue 7 of docs/design/boa-swap/milestone-3.md): the small
    // set of the generator's own tests and the interfaces that this crate's code names, with a configuration of
    // their own, and without the properties that Stylo adds to `CSSStyleProperties`. The generator reads one
    // directory, so the two directories of the set are copied into one in the output directory.
    let css_properties_json = if env::var_os("CARGO_FEATURE_GENERATOR_TESTS").is_some() {
        let webidls = out_dir.join("generator-tests-webidls");
        copy_webidls(
            &[
                Path::new("codegen/tests/webidls"),
                Path::new("tests/webidls"),
            ],
            &webidls,
        );
        let css_properties_json = out_dir.join("generator-tests-css-properties.json");
        fs::write(&css_properties_json, "{}").unwrap();
        generator
            .arg("--sort-webidls")
            .arg("--webidls")
            .arg(&webidls)
            .arg("--conf")
            .arg("tests/Bindings.conf");
        css_properties_json
    } else {
        css_properties_json
    };
    let status = generator
        .arg(&css_properties_json)
        .arg(&out_dir)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .status()
        .unwrap();
    if !status.success() {
        std::process::exit(1)
    }

    println!("Binding generation completed in {:?}", start.elapsed());

    let json = out_dir.join("InterfaceObjectMapData.json");
    let json: Value = serde_json::from_reader(File::open(json).unwrap()).unwrap();
    let mut map = phf_codegen::Map::new();
    for (key, value) in json.as_object().unwrap() {
        let parts = value.as_array().unwrap();
        map.entry(
            Bytes(key),
            format!(
                "Interface {{ define: {}, enabled: {} }}",
                parts[0].as_str().unwrap(),
                parts[1].as_str().unwrap()
            ),
        );
    }
    let phf = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("InterfaceObjectMapPhf.rs");
    let mut phf = File::create(phf).unwrap();
    writeln!(
        &mut phf,
        "pub(crate) static MAP: phf::Map<&'static [u8], Interface> = {};",
        map.build(),
    )
    .unwrap();
}

/// Copies the `.webidl` files of `sources` into `destination`, which starts empty. A file of a later directory
/// replaces the file of the same name of an earlier one: the crate's own set (`tests/webidls/`) is the last, and
/// replaces what the generator's small set says where the crate's code needs more of it (a `Window` that is a
/// `GlobalScope` and has a `document`).
fn copy_webidls(sources: &[&Path], destination: &Path) {
    if destination.exists() {
        fs::remove_dir_all(destination).unwrap();
    }
    fs::create_dir_all(destination).unwrap();
    for source in sources {
        for entry in fs::read_dir(source).unwrap() {
            let path = entry.unwrap().path();
            if path
                .extension()
                .is_none_or(|extension| extension != "webidl")
            {
                continue;
            }
            fs::copy(&path, destination.join(path.file_name().unwrap())).unwrap();
        }
    }
}

/// The engine that the glue is written for, from the Cargo features of this crate, which `preck-js`
/// also gets: `spidermonkey` wins when both are on, as it does in `preck-js` (its library offers
/// only one engine, and this output must be written for that one).
fn engine() -> &'static str {
    // Cargo gives a build script the features of its package as `CARGO_FEATURE_*`.
    let on = |feature: &str| env::var_os(format!("CARGO_FEATURE_{feature}")).is_some();
    if on("SPIDERMONKEY") {
        "spidermonkey"
    } else if on("BOA") {
        "boa"
    } else {
        panic!(
            "servo-script-bindings needs an engine: the feature `boa` (the default) or \
             `spidermonkey` (with `--no-default-features`)"
        );
    }
}

#[derive(Eq, Hash, PartialEq)]
struct Bytes<'a>(&'a str);

impl FmtConst for Bytes<'_> {
    fn fmt_const(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        write!(formatter, "b\"{}\"", self.0)
    }
}

impl phf_shared::PhfHash for Bytes<'_> {
    fn phf_hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        self.0.as_bytes().phf_hash(hasher)
    }
}

/// Tests if a python command works by running it with --version.
/// Returns Ok(()) if it works, Err with message if not.
fn try_python_command(program: &str, args: &[&str]) -> Result<(), String> {
    let mut command = Command::new(program);
    command.args(args);
    command.arg("--version");
    command.stdin(Stdio::null());

    let command_result = command.output();

    if let Ok(output) = command_result {
        return if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "`{} {:?}` failed with {}",
                program,
                args,
                String::from_utf8_lossy(&output.stderr)
            ))
        };
    }
    Err(format!(
        "`{} {:?}` failed to run (is it installed?)",
        program, args
    ))
}

/// Tries to find a suitable python, which in Servo is always `uv run python`.
///
/// To be accommodating to different environments, which may manage python differently, we fallback
/// to `python3` and `python` in that order.
fn find_python() -> Command {
    // Test uv first - if it works, create a FRESH command to return
    let uv_result = try_python_command("uv", &["run", "--frozen", "python"])
        .inspect_err(|e| println!("cargo:warning={e}"));
    if uv_result.is_ok() {
        let mut cmd = Command::new("uv");
        cmd.args(["run", "--frozen", "python"]);
        return cmd;
    }

    println!(
        "cargo:warning=`uv` not found - Falling back to the default python! \
        If the build fails, please install uv and make sure it is in your PATH or make sure \
        to provision a python environment >= python 3.11."
    );

    let python3_result = try_python_command("python3", &[]);
    if python3_result.is_ok() {
        return Command::new("python3");
    }

    let python_result = try_python_command("python", &[]);
    if python_result.is_ok() {
        return Command::new("python");
    }

    // We first try `python` before printing an error for `python3`, since python3 is often missing
    // provided via python on Windows (but not necessarily on linux).
    println!("cargo:warning={}", python3_result.unwrap_err());
    println!("cargo:warning={}", python_result.unwrap_err());

    panic!("No suitable python found! Tried: `uv run python`, `python3`, `python`.");
}
