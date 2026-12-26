// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Prints the tables and drawings of ../../crash-reports.md, each under
// "== Section ... ==", and ends with the model's own checks.
// Run it with: node examples.mjs
// After a change that is meant: node examples.mjs --record
//
// What is wanted is written here a second time, as literals, and is not
// taken from the model: a check that asks the model what the model does
// checks nothing.

import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  ACTS,
  AFTER,
  BORROWED,
  COMPILER,
  FETCHED,
  FORM_ADDRESS,
  FORM_HOST,
  NAME_LIMIT,
  NO_RECORD,
  PACKAGED,
  PACKAGES,
  PARTS,
  PATH_LIMIT,
  PLATFORM,
  PRIVATE_FORM_ADDRESS,
  SPOKEN,
  STEPS,
  STEP_LIMIT,
  STRINGS,
  SYSTEM_TRIED,
  TEXT_LIMIT,
  THREADS,
  VERSION,
  act,
  answer,
  canAsk,
  cleanPath,
  closeBrowser,
  closePage,
  closeTab,
  crash,
  drawLine,
  drawPage,
  fill,
  finishStep,
  lineIn,
  makeRecord,
  newBrowser,
  pageItems,
  press,
  releaseProblems,
  reload,
  reportLines,
  reportText,
  start,
  stepLine,
  steps,
  stops,
  text,
  threadKind,
  tidy,
} from "./model.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const record = process.argv.includes("--record");
let printed = "";
const problems = [];
const say = (line = "") => {
  printed += `${line}\n`;
  console.log(line);
};
const section = (name) => say(`\n== ${name} ==\n`);
const cell = (value) => String(value).replace(/\|/g, "\\|");
const table = (head, rows) => {
  say(`| ${head.join(" | ")} |`);
  say(`| ${head.map(() => "---").join(" | ")} |`);
  for (const row of rows) say(`| ${row.map(cell).join(" | ")} |`);
};
const check = (holds, words) => {
  if (!holds) problems.push(words);
};
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
const throws = (run) => {
  try {
    run();
    return false;
  } catch {
    return true;
  }
};
const show = (value) => JSON.stringify(value);
// A state that nothing may change: a function that tries stops with an error.
const frozen = (value) => {
  if (value && typeof value === "object" && !Object.isFrozen(value)) {
    Object.values(value).forEach(frozen);
    Object.freeze(value);
  }
  return value;
};
let PATHS_MADE = 0;
let OWED_RUNS = 0;

const FORM = { line: true, publicForm: true };
const NOWHERE = { line: true, publicForm: false };
const BUILDS = [FORM, NOWHERE];
const NO_BUILDS = [NOWHERE, {}, null, undefined, { publicForm: true }, { line: false, publicForm: true }, { line: true }, { line: true, publicForm: "yes" }, { line: true, publicForm: 1 }, { line: true, receiver: true }];
const TABS = { a: "ordinary", b: "ordinary", p: "private" };

// ---------- What the window could lay hands on at a crash ----------
// Every value that must stay out of a report holds the word PLANTED. The
// frames, the place and the thread are what a record may take from, and they
// carry planted words too, in the places that the rules take away.

const FRAMES = [
  { module: "preck-content.exe", name: "core::panicking::panic_bounds_check", file: "/rustc/9fc6b43126469e3858e2fe86cafb4f0fd5068869/library/core/src/panicking.rs", line: 280 },
  { module: "preck-content.exe", name: "script::dom::node::Node::insert", file: "components\\script\\dom\\node.rs", line: 2231 },
  { module: "preck-content.exe", name: "script::dom::servoparser::ServoParser::do_parse_sync", file: "components\\script\\dom\\servoparser\\mod.rs", line: 512 },
  { module: "plantedav.dll", name: "PlantedGuard::hook", file: "D:\\PLANTEDBUILD\\guard\\hook.cpp", line: 77 },
  { module: "plantedav.dll", name: "PlantedGuard::scan", file: "D:\\PLANTEDBUILD\\guard\\scan.cpp", line: 12 },
  { module: "preck-content.exe", name: "tokio::runtime::task::harness::Harness<T,S>::poll", file: "C:\\Users\\PLANTEDUSER\\.cargo\\registry\\src\\index.crates.io-6f17d22bba15001f\\tokio-1.38.0\\src\\runtime\\task\\harness.rs", line: 153 },
  { module: "preck-content.exe", name: "script::script_thread::ScriptThread::handle_msgs", file: "components\\script\\script_thread.rs", line: 1407 },
  { module: "ntdll.dll", name: "RtlUserThreadStart", file: null, line: null },
];

const NAMELESS = [
  { module: "preck-shell.exe", name: null, offset: 1715772 },
  { module: "preck-shell.exe", name: null, offset: 1716004 },
  { module: "plantedav.dll", name: null, offset: 4242 },
  { module: "preck-shell.exe", name: "", offset: 88120 },
  { module: "kernel32.dll", name: null, offset: 77 },
];

const SURROUNDINGS = {
  words: "index out of bounds: the len is 3 but the index is 7 PLANTEDWORDS https://plantedwords.example/account?id=PLANTEDQUERY",
  address: "https://planted-site.example/private/PLANTEDPATH?q=PLANTEDSEARCH#PLANTEDPART",
  title: "PLANTEDTITLE",
  typed: "PLANTEDTYPED",
  form: "PLANTEDFORM",
  password: "PLANTEDPASSWORD",
  cookies: "session=PLANTEDCOOKIE",
  otherTabs: ["https://planted-other.example/"],
  history: ["https://planted-history.example/"],
  memory: "PLANTEDMEMORY",
  registers: "rax=PLANTEDREGISTER",
  profile: "/home/PLANTEDUSER/.config/browser/PLANTEDPROFILE",
  computer: "PLANTEDCOMPUTER",
  user: "PLANTEDUSER",
  copy: "PLANTEDCOPY",
  installed: "PLANTEDINSTALLDAY",
  crashed: "PLANTEDCLOCK",
  running: "PLANTEDUPTIME",
  language: "PLANTEDLANGUAGE",
  graphics: "PLANTEDGRAPHICS",
  programs: ["plantedav.dll"],
  settings: "PLANTEDSETTINGS",
  crashes: "PLANTEDCOUNT",
};

const PLACE = { file: "components\\script\\dom\\node.rs", line: 2231 };
const known = (over = {}) => ({ part: "page", tabs: ["a"], windows: ["ordinary"], during: "use", thread: "Script#3", place: PLACE, frames: FRAMES, ...SURROUNDINGS, ...over });
const lost = (over = {}) => known({ frames: null, place: null, thread: null, ...over });
const browserStops = known({ part: "browser", tabs: [], windows: [], thread: "Constellation" });
const browserEnded = lost({ part: "browser", tabs: [], windows: [] });
const planted = (value) => /planted/i.test(typeof value === "string" ? value : JSON.stringify(value));
const off = (build = FORM, tabs = TABS) => closeBrowser(newBrowser(build, tabs));
const lines = (state) => Object.keys(state.tabs).filter((tab) => state.tabs[tab].asks);

// ---------- Section 4.2: paths, cleaned ----------

section("Section 4.2: paths, cleaned");
const NO_FILE = "(a file outside the browser's source)";
const HEX40 = "9fc6b43126469e3858e2fe86cafb4f0fd5068869";
const OTHER40 = "8fc6b43126469e3858e2fe86cafb4f0fd5068869";
const INDEX = "index.crates.io-6f17d22bba15001f";
const BOA = "boa-1a2b3c4d5e6f7a8b";
const PATHS = [
  // The browser's own source: a path that is not absolute and begins with one of its folders.
  ["components/script/dom/node.rs", "components/script/dom/node.rs"],
  ["components\\script\\dom\\node.rs", "components/script/dom/node.rs"],
  ["preck\\process\\tests\\windows_lockdown.rs", "preck/process/tests/windows_lockdown.rs"],
  ["ports/servoshell/desktop/app.rs", "ports/servoshell/desktop/app.rs"],
  ["support/android/build.rs", "support/android/build.rs"],
  ["third_party/wpt/tools/x.rs", "third_party/wpt/tools/x.rs"],
  ["./components/./script/dom/node.rs", "components/script/dom/node.rs"],
  // A package or a fetched repository that the build is made from, in the layout of the build tool.
  [`/home/ana/.cargo/registry/src/${INDEX}/tokio-1.38.0/src/runtime/task/harness.rs`, "tokio-1.38.0/src/runtime/task/harness.rs"],
  [`C:\\Users\\ana\\.cargo\\registry\\src\\${INDEX}\\tokio-1.38.0\\src\\lib.rs`, "tokio-1.38.0/src/lib.rs"],
  [`/home/ana/.cargo/registry/src/${INDEX}/tokio-1.38.0/src/components/x.rs`, "tokio-1.38.0/src/components/x.rs"],
  [`/home/ana/.cargo/git/checkouts/${BOA}/4d5e6f7/core/engine/src/vm/mod.rs`, `${BOA}/4d5e6f7/core/engine/src/vm/mod.rs`],
  // The language's own library, under the compiler of this build.
  [`/rustc/${HEX40}/library/core/src/panicking.rs`, "library/core/src/panicking.rs"],
  // The browser's own source under a folder of the build computer: nothing is cut off the front.
  ["/build/ws/components/script/dom/node.rs", NO_FILE],
  ["/home/ana/src/browser/components/layout/flow.rs", NO_FILE],
  ["C:\\Users\\ana\\browser\\preck\\shell\\src\\app.rs", NO_FILE],
  // A folder that is merely called like a folder of the source, or like a part of the build tool's layout.
  ["/home/support/ana/forks/mylib/src/lib.rs", NO_FILE],
  ["C:\\Users\\preck\\Documents\\patched\\src\\lib.rs", NO_FILE],
  ["/builds/preck/browser/target/release/build/script-0a1b2c3d4e5f6a7b/out/Bindings/NodeBinding.rs", NO_FILE],
  ["/home/ana/registry/src/notes-0123456789abcdef/diary-2024.1.2/january/monday.txt", NO_FILE],
  [`/home/ana/.cargo/registry/src/${INDEX}/tokio-1.38.1/src/lib.rs`, NO_FILE],
  [`/home/ana/.cargo/registry/src/${INDEX}/README.md`, NO_FILE],
  ["/home/ana/.cargo/git/checkouts/notes-1a2b3c4d5e6f7a8b/4d5e6f7/private/x.rs", NO_FILE],
  [`/home/ana/.cargo/git/checkouts/${BOA}/notes.txt`, NO_FILE],
  [`/home/ana/rustc/${HEX40}/library/core/x.rs`, NO_FILE],
  [`/rustc/${OTHER40}/library/core/src/panicking.rs`, NO_FILE],
  [`/rustc/${HEX40}/library`, NO_FILE],
  ["/home/ana/notes/crash.rs", NO_FILE],
  ["components", NO_FILE],
  ["Components/secret/x.rs", NO_FILE],
  ["components/../../home/ana/secret.rs", NO_FILE],
  ["components/script/..", NO_FILE],
  ["components/script/my file.rs", NO_FILE],
  ["D:\\guard\\hook.cpp", NO_FILE],
];
table(["A path, as the program holds it", "In a report"], PATHS.map(([path, wanted]) => [`\`${path}\``, wanted === NO_FILE ? wanted : `\`${wanted}\``]));
for (const [path, wanted] of PATHS) check(cleanPath(path) === wanted, `the path ${path} becomes ${cleanPath(path)} and not ${wanted} (CR5)`);
check(text("w_no_file") === NO_FILE, "the words for a path that cannot be named are not the ones written in the examples");
check(same(PACKAGES, ["tokio-1.38.0", "smallvec-1.13.2"]) && same(FETCHED, [BOA]) && COMPILER === HEX40, "what the model's build is made from is not what the examples write (CR5)");
for (const nothing of [null, undefined, "", "   ", 7, {}, []]) check(cleanPath(nothing) === null, `a path that is ${show(nothing)} is given a name (CR5)`);
{
  // CR5, worked a second time and in another way. A path is put together from a beginning (none, a slash, a drive), up to two
  // folders before, a middle that is one of the build tool's layouts with every piece of it right or wrong, up to two folders
  // after, and a file. What it should become is written here from the pieces, not found in the text.
  const product = (lists) => lists.reduce((rows, list) => rows.flatMap((row) => list.map((item) => [...row, item])), [[]]);
  const MIDDLES = [
    ...product([["registry", "Registry", "registr", "PLANTED"], ["src", "source", "PLANTED"], [INDEX, "x", "PLANTED"], ["tokio-1.38.0", "smallvec-1.13.2", "tokio-1.38.1", "tokio", "Tokio-1.38.0", "tokio-1.38.0x", "xtokio-1.38.0", "PLANTED-1.0.0"]]),
    ...product([["git", "Git", "PLANTED"], ["checkouts", "checkout", "PLANTED"], [BOA, "boa-1a2b3c4d5e6f7a80", `${BOA}0`, "boa", "PLANTED-1a2b3c4d5e6f7a8b"], ["4d5e6f7", "PLANTED"]]),
    ...product([["rustc", "Rustc", "PLANTED"], [HEX40, OTHER40, HEX40.slice(1), HEX40.slice(0, 39), `${HEX40}0`, `${HEX40.slice(0, 39)}0`, "PLANTED"], ["library", "Library", "PLANTED"]]),
    ...["components", "ports", "preck", "support", "third_party", "Components", "componentsx", "xcomponents"].map((root) => [root]),
    [],
  ];
  const BEFORE = [[], ["PLANTED"], ["home"], ["components"], ["registry"], ["registry", "src"], ["PLANTED", "components"], ["git", "checkouts"]];
  const AFTER_IT = [[], ["src"], ["components"], ["x"], ["src", "x"], ["registry", "src"]];
  const BEGINNINGS = [["", "/"], ["", "\\"], ["/", "/"], ["C:\\", "\\"], ["\\\\PLANTED\\share\\", "\\"]];
  const SOURCE = ["components", "ports", "preck", "support", "third_party"];
  const KNOWN = ["tokio-1.38.0", "smallvec-1.13.2"];
  const wanted = (beginning, parts) => {
    const file = parts.length - 1;
    if (beginning === "" && file >= 1 && SOURCE.includes(parts[0])) return parts.join("/");
    let from = -1;
    for (let index = 0; index < file; index += 1) {
      if (index >= 3 && parts[index - 3] === "registry" && parts[index - 2] === "src" && KNOWN.includes(parts[index])) from = index;
      if (index >= 2 && index + 1 < file && parts[index - 2] === "git" && parts[index - 1] === "checkouts" && parts[index] === BOA) from = index;
    }
    if (from >= 0) return parts.slice(from).join("/");
    if (beginning === "/" && file >= 3 && parts[0] === "rustc" && parts[1] === HEX40 && parts[2] === "library") return parts.slice(2).join("/");
    return NO_FILE;
  };
  let made = 0;
  let namedPaths = 0;
  for (const [beginning, slash] of BEGINNINGS) for (const before of BEFORE) for (const middle of MIDDLES) for (const after of AFTER_IT) {
    const parts = [...before, ...middle, ...after, "x.rs"];
    const path = `${beginning}${parts.join(slash)}`;
    const want = wanted(beginning, parts);
    const got = cleanPath(path);
    made += 1;
    if (got !== NO_FILE) namedPaths += 1;
    if (got !== want) check(false, `the path ${path} becomes ${got} and not ${want} (CR5)`);
    // Whatever is named begins at a place the build knows: a folder of the source at the very front of a path that is not absolute, a package or a repository of the build, or the library.
    if (got !== NO_FILE && !(SOURCE.includes(got.split("/")[0]) && beginning === "") && !KNOWN.includes(got.split("/")[0]) && got.split("/")[0] !== BOA && got.split("/")[0] !== "library") check(false, `the path ${path} is named from ${got.split("/")[0]}, which the build does not know (CR5)`);
  }
  check(made === BEGINNINGS.length * BEFORE.length * MIDDLES.length * AFTER_IT.length && made > 80000 && namedPaths > 3000 && namedPaths < made / 4, `the paths that are put together are ${made}, of which ${namedPaths} are named: too few of one kind for the comparison to mean anything`);
  PATHS_MADE = made;
}
{
  // CR5: whatever stands before a package, a repository or the library's place is not kept; before the library nothing may stand at all.
  for (const before of ["/home/PLANTEDUSER/", "C:\\Users\\PLANTED USER\\", "\\\\PLANTEDCOMPUTER\\share\\", "/PLANTED\n/", "/srv/registry/src/PLANTED/", "/PLANTED/git/checkouts/", "/rustc/PLANTED/", "PLANTED/", ""]) {
    check(cleanPath(`${before}registry/src/${INDEX}/tokio-1.38.0/src/lib.rs`) === "tokio-1.38.0/src/lib.rs" && cleanPath(`${before}git/checkouts/${BOA}/4d5e6f7/core/x.rs`) === `${BOA}/4d5e6f7/core/x.rs`, `what stands before a package or a repository is kept, or the path is not named, when it is ${show(before)} (CR5)`);
    if (before) check(cleanPath(`${before}rustc/${HEX40}/library/core/x.rs`) === NO_FILE && cleanPath(`${before}components/script/x.rs`) === NO_FILE, `a path is named from the library or from a folder of the source although ${show(before)} stands before it (CR5)`);
  }
  // 200 characters are named and 201 are not, in each of the three kinds of place.
  const filled = (front, length) => `${front}${"a".repeat(length - front.length - 3)}.rs`;
  for (const [lead, front] of [["", "components/"], [`/h/registry/src/${INDEX}/`, "tokio-1.38.0/"], [`/rustc/${HEX40}/`, "library/"]]) check(PATH_LIMIT === 200 && cleanPath(`${lead}${filled(front, 200)}`) === filled(front, 200) && cleanPath(`${lead}${filled(front, 199)}`) === filled(front, 199) && cleanPath(`${lead}${filled(front, 201)}`) === NO_FILE, `a path that begins with ${front} is named up to another length than 200 characters (CR5)`);
  // A space, a character that cannot be seen or one outside plain ASCII is in no named path, in each kind of place and in each part of what is kept.
  for (const code of [0x00, 0x09, 0x0a, 0x0d, 0x1f, 0x20, 0x7f, 0x85, 0xa0, 0xe9, 0x200b, 0x202e, 0x2028, 0xfeff, 0x1f600]) for (const where of ["components/script/a%b.rs", "components/%/b.rs", "components/script/b.rs%", `/h/registry/src/${INDEX}/tokio-1.38.0/src/a%b.rs`, `/h/registry/src/${INDEX}/tokio-1.38.0/%/b.rs`, `/h/git/checkouts/${BOA}/4d5e6f7/a%b.rs`, `/h/git/checkouts/${BOA}/4d%5e6f7/b.rs`, `/rustc/${HEX40}/library/core/a%b.rs`]) check(cleanPath(where.replace("%", String.fromCodePoint(code))) === NO_FILE, `a path with the character U+${code.toString(16)} in it is named (CR5)`);
  for (const code of [0x21, 0x2d, 0x5f, 0x7e]) check(cleanPath(`components/a${String.fromCodePoint(code)}b.rs`) === `components/a${String.fromCodePoint(code)}b.rs`, `a path with the visible character U+${code.toString(16)} is not named (CR5)`);
  // A path that cannot be named in the one way that applies is not named in another.
  check(cleanPath(`/h/registry/src/${INDEX}/tokio-1.38.0/my dir/components/a/b.rs`) === NO_FILE && cleanPath(`components/my dir/registry/src/${INDEX}/tokio-1.38.0/src/lib.rs`) === NO_FILE && cleanPath(`/rustc/${HEX40}/library/a b/registry/src/${INDEX}/tokio-1.38.0/x.rs`) === "tokio-1.38.0/x.rs", "a path that cannot be named in the way that applies to it is named in another, or the order of the three ways is another (CR5)");
  // Each folder of the source counts at the very front of a path that is not absolute, and nowhere else; no other word counts.
  for (const root of ["components", "ports", "preck", "support", "third_party"]) {
    check(cleanPath(`${root}/a/b.rs`) === `${root}/a/b.rs` && cleanPath(`${root}\\a\\b.rs`) === `${root}/a/b.rs` && cleanPath(`./${root}/b.rs`) === `${root}/b.rs` && cleanPath(`${root}/PLANTED/registry/src/${INDEX}/tokio-1.38.0/x.rs`) === `${root}/PLANTED/registry/src/${INDEX}/tokio-1.38.0/x.rs`, `a path that begins with the folder ${root} of the source is not named whole (CR5)`);
    for (const wrong of [root, `${root}/`, `/${root}/a.rs`, `\\${root}\\a.rs`, `C:${root}\\a.rs`, `C:\\${root}\\a.rs`, `c:/${root}/a.rs`, `x/${root}/a.rs`, `${root.toUpperCase()}/a.rs`, `${root}s/a.rs`, `y${root}/a.rs`, `//${root}/a.rs`, `${root}/../a.rs`, `${root}/a/..`, `${root}/..`, `../${root}/a.rs`]) check(cleanPath(wrong) === NO_FILE, `the path ${wrong} is named (CR5)`);
  }
  for (const word of ["Users", "home", "src", "browser", "registry", "checkouts", "rustc", "library", "git", "target", "build", "tokio-1.38.0", BOA]) check(cleanPath(`${word}/a/b.rs`) === NO_FILE, `a path is named from the folder ${word}, which is no folder of the source (CR5)`);
  // Of two packages or repositories in one path, the last counts, whichever kinds they are.
  const twice = [[`registry/src/${INDEX}/smallvec-1.13.2/vendor/registry/src/${INDEX}/tokio-1.38.0/src/lib.rs`, "tokio-1.38.0/src/lib.rs"], [`registry/src/${INDEX}/tokio-1.38.0/vendor/git/checkouts/${BOA}/4d5e6f7/core/x.rs`, `${BOA}/4d5e6f7/core/x.rs`], [`git/checkouts/${BOA}/4d5e6f7/vendor/registry/src/${INDEX}/tokio-1.38.0/x.rs`, "tokio-1.38.0/x.rs"], [`git/checkouts/${BOA}/4d5e6f7/git/checkouts/${BOA}/0000000/core/x.rs`, `${BOA}/0000000/core/x.rs`]];
  for (const [rest, want] of twice) for (const lead of ["/home/PLANTED/", ""]) check(cleanPath(`${lead}${rest}`) === want, `of two places in the path ${rest}, the first is taken (CR5)`);
  // The file itself is never the place: a package or a repository with nothing in it, and a repository with only one folder under it.
  for (const dots of [`/h/registry/src/${INDEX}/tokio-1.38.0/src/..`, `/h/registry/src/${INDEX}/tokio-1.38.0/../x.rs`, `/h/git/checkouts/${BOA}/4d5e6f7/core/..`, `/rustc/${HEX40}/library/core/..`, `/rustc/${HEX40}/library/../x.rs`]) check(cleanPath(dots) === NO_FILE, `the path ${dots}, which climbs with "..", is named (CR5)`);
  for (const bare of [`/h/registry/src/${INDEX}/tokio-1.38.0`, `/h/registry/src/${INDEX}/tokio-1.38.0/`, `/h/git/checkouts/${BOA}/4d5e6f7`, `/h/git/checkouts/${BOA}`, `/rustc/${HEX40}/library`, `/rustc/${HEX40}/library/`]) check(cleanPath(bare) === NO_FILE, `the path ${bare}, which ends at the place itself, is named (CR5)`);
  check(cleanPath(`/h/registry/src/${INDEX}/tokio-1.38.0/a.rs`) === "tokio-1.38.0/a.rs" && cleanPath(`/h/git/checkouts/${BOA}/4d5e6f7/build.rs`) === `${BOA}/4d5e6f7/build.rs` && cleanPath(`/rustc/${HEX40}/library/a.rs`) === "library/a.rs", "a file that stands straight under a package, a revision or the library is not named (CR5)");
  // Slashes of both kinds, doubled slashes and single dots change nothing.
  check(cleanPath("components\\script/x.rs") === "components/script/x.rs" && cleanPath("components//script/./x.rs") === "components/script/x.rs" && cleanPath(`C:\\Users\\x/.cargo\\registry/src\\${INDEX}/tokio-1.38.0\\a.rs`) === "tokio-1.38.0/a.rs" && cleanPath("C:\\b\\components/script/x.rs") === NO_FILE, "slashes of both kinds in one path are not read alike (CR5)");
}

// ---------- Section 4.3: threads, by kind ----------

section("Section 4.3: threads, by kind");
const THREAD_ROWS = [
  ["Script#3", "script"],
  ["StyleThread#2", "style"],
  ["WW:dedicated", "worker"],
  ["SWW:shared", "worker"],
  ["SharedWorkerManager", "worker"],
  ["ResourceManager", "network"],
  ["FetchThread", "network"],
  ["WebStorageManager", "storage"],
  ["IndexedDBManager", "storage"],
  ["ClientStorageThread", "storage"],
  ["CacheStorageThread", "storage"],
  ["WRRenderBackend", "painting"],
  ["WRSceneBuilder#1", "painting"],
  ["WRWorker#1", "painting"],
  ["PaintTimerThread", "painting"],
  ["WebGL", "canvas"],
  ["Canvas", "canvas"],
  ["SystemFontService", "fonts"],
  ["GStreamerBackend", "media"],
  ["Constellation", "tabs and frames"],
  ["main", "the window"],
  ["Script#3 https://www.example.org/", "another"],
  ["BackgroundHangMonitor", "another"],
  ["anything else", "another"],
];
table(["The name the engine gives a thread", "In a report"], THREAD_ROWS.map(([name, kind]) => [`\`${name}\``, kind]));
const KINDS = ["script", "style", "worker", "network", "storage", "painting", "canvas", "fonts", "media", "tabs and frames", "the window", "another"];
check(same(STRINGS.filter(([id]) => id.startsWith("w_t_")).map(([, words]) => words), KINDS), "the kinds of thread are not the twelve written in the examples (CR4)");
for (const [name, kind] of THREAD_ROWS) {
  check(threadKind(name) === kind, `the thread ${name} is called ${threadKind(name)} and not ${kind} (CR4)`);
  const grows = /^S?WW:/.test(name); // a worker's name goes on with an address, and stays "worker"
  for (const before of ["x", " ", "\n", "PLANTED "]) check(threadKind(`${before}${name}`) === "another", `a name that only ends in ${name} is called ${threadKind(`${before}${name}`)} (CR4)`);
  for (const after of [" ", " x", "x", "\n", "PLANTED", "1x", "#", "#1"]) check(threadKind(`${name}${after}`) === (grows ? "worker" : "another"), `the thread ${name} with ${show(after)} after it is called ${threadKind(`${name}${after}`)} (CR4)`);
  for (const other of grows ? [name.toLowerCase(), `${name[0].toLowerCase()}${name.slice(1)}`] : [name.toUpperCase(), name.toLowerCase()]) if (other !== name) check(threadKind(other) === "another", `the name ${other}, in other capitals than ${name}, is called ${threadKind(other)} (CR4)`);
  if (/#\d+$/.test(name)) check(threadKind(name.replace(/\d+$/, "")) === "another" && threadKind(name.replace(/\d+$/, "12")) === kind && threadKind(name.replace(/\d+$/, "1a")) === "another", `the name ${name} without its number, or with another, is not called as the rule says (CR4)`);
}
// Every name that the model's list holds has a row above, so that no name can be taken out or added unseen.
check(same(THREADS.map(([pattern]) => pattern.source), ["^Script#\\d+$", "^StyleThread#\\d+$", "^(WW:|SWW:)", "^SharedWorkerManager$", "^(ResourceManager|FetchThread)$", "^(WebStorageManager|IndexedDBManager|ClientStorageThread|CacheStorageThread)$", "^(WRRenderBackend|WRSceneBuilder#\\d+|WRWorker#\\d+|PaintTimerThread)$", "^(WebGL|Canvas)$", "^SystemFontService$", "^GStreamerBackend$", "^Constellation$", "^main$"]) && THREADS.every(([pattern]) => pattern.flags === ""), "the list of names of threads is not the one written in the examples (CR4)");
for (const name of [null, undefined, "", 7, {}, "WW:https://plantedworker.example/w.js?key=PLANTED", "PLANTED", "Script#3\nPLANTED", "ww:x", "sww:x", "WW", "SWW", "XWW:x", "ServiceWorker", "preck-shell", "tokio-runtime-worker"]) check(KINDS.includes(threadKind(name)) && !planted(threadKind(name)), `a thread named ${show(name)} is shown as ${threadKind(name)} (CR4)`);
for (const name of [null, undefined, "", 7, {}, ["Constellation"], ["WW:x"], { toString: () => "main" }, "PLANTED", "ww:x", "sww:x", "WW", "SWW", "XWW:x", "ServiceWorker", "preck-shell", "tokio-runtime-worker"]) check(threadKind(name) === "another", `a thread named ${show(name)} is not "another" (CR4)`);

// ---------- Section 4.4: crashes, worked ----------

section("Section 4.4: crashes, worked");
// Each row: what stops, where, and what is wanted; `go` gives the state after the crash.
const CRASHES = [
  { what: "The part that shows a page stops at a fault it found", where: "a tab of an ordinary window", record: "yes", kept: "in memory, with the tab", asked: "at once, in that tab", go: () => crash(newBrowser(FORM, TABS), known()), now: ["a"] },
  { what: "The part that shows a page is ended by the system, or cannot be reached", where: "a tab of an ordinary window", record: "yes: it says that the part was lost, and no more", kept: "in memory, with the tab", asked: "at once, in that tab", go: () => crash(newBrowser(FORM, TABS), lost()), now: ["a"] },
  { what: "The part that shows a page stops, either way", where: "a tab of a private window", record: "none", kept: "nothing", asked: "no", go: () => crash(crash(newBrowser(FORM, TABS), known({ tabs: ["p"] })), lost({ tabs: ["p"] })), now: [] },
  { what: "One part that was showing pages in two tabs stops", where: "two tabs of an ordinary window", record: "yes: one", kept: "in memory, with the two tabs", asked: "at once, in both tabs; one answer answers for both", go: () => crash(newBrowser(FORM, TABS), known({ tabs: ["a", "b"] })), now: ["a", "b"] },
  { what: "One part that was showing pages in two tabs stops", where: "a tab of an ordinary window and a tab of a private one", record: "none", kept: "nothing", asked: "no", go: () => crash(newBrowser(FORM, TABS), known({ tabs: ["a", "p"] })), now: [] },
  { what: "The part that shows a page could not be started", where: "a tab of an ordinary window", record: "none: nothing has stopped", kept: "nothing", asked: "no", go: () => crash(newBrowser(FORM, TABS), lost({ started: false })), now: [] },
  { what: "A part that was showing no tab stops", where: "none", record: "none: the window is told of no tab", kept: "nothing", asked: "no", go: () => crash(newBrowser(FORM, TABS), known({ tabs: [] })), now: [] },
  { what: "The browser itself stops at a fault it found", where: "ordinary windows only", record: "yes", kept: "one file in the profile, until the start that asks", asked: "at the next start that is use by a person", go: () => crash(newBrowser(FORM, { a: "ordinary" }), browserStops), now: [] },
  { what: "The browser itself stops at a fault it found", where: "a private window is open as well", record: "yes: it says nothing of any window", kept: "one file in the profile, until the start that asks", asked: "at the next start that is use by a person", go: () => crash(newBrowser(FORM, TABS), browserStops), now: [] },
  { what: "The browser itself is ended by the system, or the power goes", where: "any", record: "none", kept: "nothing", asked: "no", go: () => crash(newBrowser(FORM, TABS), browserEnded), now: [] },
  { what: "Any part stops", where: "before the first-run screen is finished", record: "none", kept: "nothing", asked: "no", go: () => crash(crash(start(off(), { during: "first-run" }), known()), browserStops), now: [] },
  { what: "Any part stops", where: "while step 1 of the first-run screen is shown again", record: "none", kept: "nothing", asked: "no", go: () => crash(crash(start(off(), { during: "step-one-again" }), known()), browserStops), now: [] },
  { what: "Any part stops", where: "the window's self-check, or an automated test", record: "none", kept: "nothing", asked: "no", go: () => crash(crash(start(off(), { during: "self-check" }), known()), browserStops), now: [] },
  { what: "Any part stops", where: "the headless program", record: "none", kept: "nothing", asked: "no", go: () => crash(crash(start(off(), { during: "headless" }), known()), browserStops), now: [] },
  { what: "Any part stops", where: "a build whose reports have nowhere to go", record: "none", kept: "nothing", asked: "no", go: () => crash(crash(newBrowser(NOWHERE, TABS), known()), browserStops), now: [] },
];
table(["#", "What stops", "Where", "A crash record?", "Kept", "The person is asked"], CRASHES.map((row, index) => [index + 1, row.what, row.where, row.record, row.kept, row.asked]));
for (const [index, row] of CRASHES.entries()) {
  const after = row.go();
  const n = index + 1;
  const inMemory = Object.keys(after.memory).length;
  check(same(lines(after), row.now), `row ${n}: after the crash the tabs ${lines(after).join(", ") || "none"} show a crash line, and not ${row.now.join(", ") || "none"}`);
  if (row.kept.startsWith("in memory")) check(row.record.startsWith("yes") && inMemory === 1 && after.profile === null && row.asked.startsWith("at once"), `row ${n}: what is kept is not one crash record in memory`);
  else if (row.kept.startsWith("one file")) {
    check(row.record.startsWith("yes") && inMemory === 0 && after.profile !== null && !after.running && row.asked.startsWith("at the next start"), `row ${n}: what is kept is not one file in the profile`);
    const later = start(after);
    check(same(lines(later), ["a"]) && later.profile === null && lineIn(later, "a").sentence.startsWith("Before this start, this browser stopped by itself."), `row ${n}: the next start that is use by a person does not ask, in the first ordinary tab, which stands for the tab in front, and delete the file`);
    check(same(Object.keys(after.profile).sort(), ["how", "more", "part", "steps", "thread", "where"]) && !planted(after.profile), `row ${n}: the file says something of a window, or holds a planted word`);
  } else {
    check(row.kept === "nothing" && row.record.startsWith("none") && row.asked === "no" && inMemory === 0 && after.profile === null, `row ${n}: something is kept: ${show([after.memory, after.profile])}`);
    if (!after.running) check(lines(start(after)).length === 0, `row ${n}: the next start asks`);
  }
}
check(same(NO_RECORD, ["first-run", "step-one-again", "self-check", "headless"]), "the list of where no record is made is not the one written in the examples (CR10)");
for (const during of ["first-run", "step-one-again", "self-check", "headless", undefined, null, "", "USE", "test"]) for (const how of [known, lost]) for (const part of ["page", "browser"]) check(makeRecord(how({ part, during }), FORM) === null, `a crash record is made during ${show(during)} (CR10)`);
for (const build of NO_BUILDS) for (const how of [known, lost]) for (const part of ["page", "browser"]) check(makeRecord(how({ part }), build) === null && !canAsk(build), `a crash record is made in a build ${show(build)}, whose reports have nowhere to go (CV2)`);
check(canAsk(FORM) && canAsk({ line: true, publicForm: true, more: 1 }), "a build with the crash line and the public form cannot ask (CV2)");
// CR8: a private window among the tabs of the part that stopped leaves no record, wherever it stands and however many there are.
for (const windows of [["private"], ["private", "private"], ["ordinary", "private"], ["private", "ordinary"], ["ordinary", "ordinary", "private"], ["private", "ordinary", "private"], ["ordinary", "private", "ordinary", "ordinary"], ["ordinary", "other"], [null], ["Private"]]) for (const how of [known, lost]) check(makeRecord(how({ windows }), FORM) === null, `a crash record is made for a part that was showing a page of a private window, or of an unknown kind (${windows.join(", ")}) (CR8)`);
for (const windows of [["ordinary"], ["ordinary", "ordinary"], ["ordinary", "ordinary", "ordinary"]]) for (const how of [known, lost]) check(makeRecord(how({ windows }), FORM) !== null, "no crash record is made for a part that was showing pages of ordinary windows only");
for (const windows of [[], null, undefined, "ordinary"]) check(makeRecord(known({ windows }), FORM) === null, "a crash record is made for a part that the window was told no tab of");
for (const part of ["window", "", null, undefined, "Page"]) check(throws(() => makeRecord(known({ part }), FORM)), `a part named ${show(part)}, which is neither a page's nor the browser itself, gets a record`);
// CR1: the first process writes a record only at a fault it found; a part that shows a page and left no trace is "lost", and no more.
for (const frames of [null, undefined, [], "PLANTED", {}]) {
  check(makeRecord(known({ part: "browser", windows: [], frames }), FORM) === null, "the browser itself leaves a record without a trace (CR1)");
  check(same(makeRecord(known({ frames }), FORM), { part: "page", how: "lost" }), `a part that shows a page and left ${show(frames)} for a trace is not recorded as lost, and no more (CR1, CR2)`);
}
for (const started of [true, undefined, null]) check(makeRecord(lost({ started }), FORM) !== null, "a part that had been started leaves no record when it is lost (CR1)");
// CR8, in the browser: a part that shows a private tab among its tabs leaves nothing, whichever tab that is.
for (const tabs of [["p"], ["a", "p"], ["p", "a"], ["a", "b", "p"], ["p", "b", "a"]]) for (const how of [known, lost]) {
  const before = newBrowser(FORM, TABS);
  check(same(crash(before, how({ tabs })), before), `a crash of a part that shows the tabs ${tabs.join(", ")} leaves something (CR8)`);
}
{
  const two = newBrowser(FORM, { a: "ordinary", p: "private", q: "private" });
  check(same(crash(two, known({ tabs: ["p", "q"] })), two), "a crash of a part that shows two private tabs leaves something (CR8)");
}

// ---------- Section 5.1: the parts of a report ----------

section("Section 5.1: the parts of a report");
const PART_ROWS = [
  ["What kind of report it is", "always", "A crash of the browser", "That the page was opened from a crash line"],
  ["Which part of the browser stopped", "always", "What stopped: {part}", "Which process stopped: the one that the engine named, or the first process itself"],
  ["How it stopped", "always", "How it stopped: {how}", "Whether the stopping process left a trace"],
  ["What the person was doing", "only if the person writes one", "Description: {description}", "What the person types, as one line of at most 1,000 characters"],
  ["The browser's version and the kind of computer", "always", "Browser: version {version}, {platform}", "The running browser. The kind of computer is the one a download of an update names (own requests, request O3)"],
  ["The kind of thread that stopped", "only for a fault that the program found", "Thread: {thread}", "The kind of the thread that stopped, from the list of section 4.3"],
  ["The place in the program's source", "only where the place is known and can be named", "Where: {file}, line {line}", "The file and the line of the program's source at which it stopped, cleaned as section 4.2 shows"],
  ["The steps before it", "only for a fault that the program found", "Steps before it: {count}", "The functions of the program that were at work, the newest first, one line for each or for a run of them outside the browser's code: sixty lines at most, and then how many more there were"],
];
table(["Part", "In the report", "Its line", "Where the browser has it from"], PART_ROWS);
check(same(PARTS.map((part) => [part.when, text(part.string), part.from]), PART_ROWS.map((row) => row.slice(1))) && same(PARTS.map((part) => part.id), ["kind", "part", "how", "description", "browser", "thread", "where", "steps"]), "the parts of a report are not the eight written in the examples, in that order (section 5.1)");
check(VERSION === "1.4.2" && PLATFORM === "windows-x86_64", "the made-up version or kind of computer is another one than in the examples");

// ---------- Section 5.2: reports, worked ----------

const REPORT_A = [
  "A crash of the browser",
  "What stopped: the part that shows a page",
  "How it stopped: by itself, at a fault it found",
  "Browser: version 1.4.2, windows-x86_64",
  "Thread: script",
  "Where: components/script/dom/node.rs, line 2231",
  "Steps before it: 7",
  "  core::panicking::panic_bounds_check (library/core/src/panicking.rs:280)",
  "  script::dom::node::Node::insert (components/script/dom/node.rs:2231)",
  "  script::dom::servoparser::ServoParser::do_parse_sync (components/script/dom/servoparser/mod.rs:512)",
  "  (outside this browser's own code)",
  "  tokio::runtime::task::harness::Harness<T,S>::poll (tokio-1.38.0/src/runtime/task/harness.rs:153)",
  "  script::script_thread::ScriptThread::handle_msgs (components/script/script_thread.rs:1407)",
  "  (outside this browser's own code)",
];
const REPORT_B = ["A crash of the browser", "What stopped: the part that shows a page", "How it stopped: it was ended or lost, and no more is known", "Browser: version 1.4.2, windows-x86_64"];
const REPORT_C = [
  "A crash of the browser",
  "What stopped: the browser itself",
  "How it stopped: by itself, at a fault it found",
  "Description: I had a video running in one tab and opened Settings.",
  "Browser: version 1.4.2, windows-x86_64",
  "Thread: painting",
  "Steps before it: 5",
  "  (preck-shell, at 1715772)",
  "  (preck-shell, at 1716004)",
  "  (outside this browser's own code)",
  "  (preck-shell, at 88120)",
  "  (outside this browser's own code)",
];
const recordA = makeRecord(known(), FORM);
const recordB = makeRecord(lost(), FORM);
const recordC = makeRecord(known({ part: "browser", windows: [], thread: "WRRenderBackend", place: null, frames: NAMELESS }), FORM);
section("Section 5.2: report A");
say(reportText(recordA));
check(same(reportLines(recordA), REPORT_A), "report A is not the one written in the examples");
section("Section 5.2: report B");
say(reportText(recordB));
check(same(reportLines(recordB), REPORT_B), "report B is not the one written in the examples");
section("Section 5.2: report C");
say(reportText(recordC, "I had a video running in one tab\nand opened Settings."));
check(same(reportLines(recordC, "I had a video running in one tab\nand opened Settings."), REPORT_C), "report C is not the one written in the examples");
section("Section 5.2: a step, by what is known of it");
const STEP_ROWS = [
  ["It is in a file of the browser's package, and its name, its file and its line are known", { module: "preck-content.exe", name: "script::dom::node::Node::insert", file: "components/script/dom/node.rs", line: 2231 }, "`script::dom::node::Node::insert (components/script/dom/node.rs:2231)`"],
  ["The same, and its file cannot be named or its line is not known", { module: "preck-content.exe", name: "script::dom::node::Node::insert", file: "/home/ana/notes/node.rs", line: 2231 }, "`script::dom::node::Node::insert`"],
  ["It is in a file of the browser's package and has no name there, and where it is in that file is known", { module: "preck-shell.exe", name: null, offset: 1715772 }, "`(preck-shell, at 1715772)`"],
  ["It is in a file of the browser's package, and neither is known", { module: "preck-shell.exe", name: null }, "`(a step of this browser that has no name)`"],
  ["It is in any other file", { module: "plantedav.dll", name: "PlantedGuard::hook", file: "D:\\PLANTEDBUILD\\guard\\hook.cpp", line: 77 }, "`(outside this browser's own code)`"],
];
table(["What is known of a step", "Its line in the report"], STEP_ROWS.map(([words, frame, line]) => [words, line]));
for (const [words, frame, line] of STEP_ROWS) check(`\`${stepLine(frame)}\`` === line, `a step of which this is known: "${words}" becomes ${stepLine(frame)} (CR6)`);
section("Section 5.2: the end of a long report");
const LONG = Array.from({ length: 63 }, (_, index) => ({ module: "preck-content.exe", name: `layout::flow::Flow::place_${index + 1}`, file: "components/layout/flow.rs", line: 100 + index }));
const recordLong = makeRecord(known({ frames: LONG }), FORM);
const longLines = reportLines(recordLong);
say(longLines.slice(-3).join("\n"));
check(same(longLines.slice(-3), ["  layout::flow::Flow::place_59 (components/layout/flow.rs:158)", "  layout::flow::Flow::place_60 (components/layout/flow.rs:159)", "  and 3 more that are not listed"]), "the end of a long report is not the one written in the examples (CR6)");
check(STEP_LIMIT === 60 && longLines.filter((line) => line.startsWith("  ")).length === 61 && longLines.includes("Steps before it: 63"), "a report lists another number of steps than sixty, or does not say how many there were (CR6)");
const OUTSIDE = "(outside this browser's own code)";
const UNNAMED = "(a step of this browser that has no name)";
const outsideFrame = { module: "ntdll.dll", name: "RtlUserThreadStart" };
for (const count of [1, 2, 59, 60, 61, 62, 500, 501, 1200]) for (const end of ["a step of the browser", "a step outside"]) {
  // A trace of `count` lines, of which the last is a named step or a step outside the browser's code.
  const frames = Array.from({ length: count }, (_, index) => (end === "a step outside" && index === count - 1 ? outsideFrame : { module: "preck-shell", name: `a::b_${index}` }));
  const made = makeRecord(known({ frames }), FORM);
  const report = reportLines(made);
  const setIn = report.filter((line) => line.startsWith("  "));
  check(made.steps.length === Math.min(count, 60) && made.more === Math.max(count - 60, 0) && report.includes(`Steps before it: ${count}`), `a trace of ${count} lines that ends in ${end} is recorded as ${made.steps.length} lines and ${made.more} more: a crash record keeps sixty lines and the number of the rest (CR6)`);
  check(same(made.steps.map((step) => `  ${step}`), setIn.slice(0, Math.min(count, 60))), `a trace of ${count} lines: the crash record keeps a step that the report does not list, or the other way round (CR2)`);
  check(setIn.length === Math.min(count, 60) + (count > 60 ? 1 : 0) && (count <= 60 ? setIn.at(-1) === `  ${end === "a step outside" ? OUTSIDE : `a::b_${count - 1}`}` : setIn.at(-1) === `  and ${count - 60} more that are not listed`) && setIn[Math.min(count, 60) - 1] === `  ${end === "a step outside" && count <= 60 ? OUTSIDE : `a::b_${Math.min(count, 60) - 1}`}`, `a report of ${count} lines of steps that ends in ${end} does not list sixty at most and then say how many more (CR6)`);
}

// ---------- Section 5.3: never in a report ----------

section("Section 5.3: never in a report");
const NEVER = [
  ["The engine's own words about the fault", "The engine hands them to the window with every crash", "words", "The window does not keep them and no record has a place for them (CR3)"],
  ["The address of the page, of any other tab, or of anything in the history", "The window knows the address of every tab", "address, otherTabs, history", "A record is made from the trace alone (CR2)"],
  ["The title of the page, and anything of its content", "The window knows the title; the content is in the memory of the part that stopped", "title, memory", "No memory is read (CR7)"],
  ["What was typed into the address field or into a page, and what a form held", "They are in memory at the moment of the crash", "typed, form, password", "No memory is read (CR7)"],
  ["Cookies and other site data", "They are in the profile, and in memory", "cookies", "The same"],
  ["An image of memory, and what the processor held", "The reporter of another browser collects them[2]", "memory, registers", "None is made (CR7), and the system is asked to make none (CR12)"],
  ["The name the engine gave the thread", "The name of a worker's thread holds the address of the worker's file", "thread", "A thread is named by its kind (CR4)"],
  ["A folder or a name of the computer the program was built on", "The program holds the paths of its source as they were when it was built", "place, frames", "A path is named only where it begins at a place that the build knows (CR5)"],
  ["Other programs on the computer", "A step of the trace can be in another program's file", "frames, programs", "Such a step is not named (CR6)"],
  ["The profile's folder, the computer's name, the person's name on the computer", "The running program knows them", "profile, computer, user", "A record is made from the trace alone (CR2)"],
  ["A number of the copy, of the person or of the computer; the day of installing", "The reports of another browser hold a field by which the crashes of one user can be told[3]", "copy, installed", "There is none to send (CR2)"],
  ["When the crash was, and for how long the browser had run", "The clock", "crashed, running", "A record holds no time (CR2)"],
  ["The language, the graphics card, the settings, the protection mode", "The running program knows them", "language, graphics, settings", "A record is made from the trace alone (CR2)"],
  ["How many crashes there have been", "It would have to be counted", "crashes", "No count is kept (CR11)"],
  ["Anything from a private window", "A part that shows a page of a private window can stop like any other", "(the whole record)", "No record is made (CR8)"],
];
const FIELDS = Object.keys(SURROUNDINGS).concat(["thread", "place", "frames"]);
const WORDS_FIELDS = NEVER.flatMap((row) => row[2].split(", ")).filter((field) => !field.startsWith("("));
check(same([...new Set(WORDS_FIELDS)].sort(), [...FIELDS].sort()), `the table of what is never in a report does not name every value that the examples plant: ${FIELDS.filter((field) => !WORDS_FIELDS.includes(field)).concat(WORDS_FIELDS.filter((field) => !FIELDS.includes(field))).join(", ")}`);
for (const field of Object.keys(SURROUNDINGS)) check(planted(SURROUNDINGS[field]), `the value ${field} holds no planted word, so no check would notice it in a report`);

// Every combination of what a record is made from, each with every description.
const THREADS_TRIED = [
  ["Script#3", "script"],
  ["WW:https://plantedworker.example/w.js?key=PLANTEDKEY", "worker"],
  ["SWW:https://plantedworker.example/s.js", "worker"],
  ["Constellation", "tabs and frames"],
  ["PLANTEDTHREAD", "another"],
  [null, "another"],
];
const PLACES_TRIED = [
  { place: { file: "components\\script\\dom\\node.rs", line: 2231 }, where: "Where: components/script/dom/node.rs, line 2231" },
  { place: { file: `C:\\Users\\PLANTEDUSER\\.cargo\\registry\\src\\${INDEX}\\tokio-1.38.0\\src\\runtime\\task\\harness.rs`, line: 153 }, where: "Where: tokio-1.38.0/src/runtime/task/harness.rs, line 153" },
  { place: { file: `/rustc/${HEX40}/library/core/src/panicking.rs`, line: 0 }, where: "Where: library/core/src/panicking.rs, line 0" },
  { place: { file: "/home/PLANTEDUSER/src/browser/components/script/dom/node.rs", line: 7 }, where: null },
  { place: { file: "/srv/registry/src/work/PLANTEDUSER/browser/components/script/dom/node.rs", line: 0 }, where: null },
  { place: { file: "/home/support/PLANTEDUSER/forks/lib.rs", line: 4 }, where: null },
  { place: { file: "components/script/dom/node.rs", line: "PLANTEDLINE" }, where: null },
  { place: { file: "components/script/dom/node.rs", line: 2.5 }, where: null },
  { place: { file: "components/script/dom/node.rs\nWhat stopped: PLANTED", line: 5 }, where: null },
  { place: null, where: null },
];
const EVIL = [{ module: "preck-shell", name: "preck_shell::app::App::update\nWhat stopped: PLANTED", file: "preck/shell/src/app.rs", line: 9 }, { module: "preck-shell", name: "PLANTED\u202ename", offset: "PLANTEDOFFSET" }, { module: "C:\\PLANTEDFOLDER\\preck-shell.exe", name: "preck_shell::main", file: null, line: null }, null, "PLANTEDFRAME"];
const FRAMES_TRIED = [
  { frames: FRAMES, lines: REPORT_A.slice(7) },
  { frames: NAMELESS, lines: REPORT_C.slice(7) },
  { frames: [{ module: "plantedav.dll", name: "PlantedGuard::hook", file: "D:\\PLANTEDBUILD\\hook.cpp", line: 1 }], lines: [`  ${OUTSIDE}`] },
  { frames: EVIL, lines: [`  ${UNNAMED}`, `  ${UNNAMED}`, `  ${OUTSIDE}`] },
  { frames: null, lines: null },
];
const DESCRIPTIONS = [
  ["", null],
  ["I pressed Back twice.", "Description: I pressed Back twice."],
  ["It happened\nWhat stopped: the browser itself\r\n\u202eagain\u200b.", "Description: It happened What stopped: the browser itself again."],
];
let reports = 0;
let shortest = Infinity;
let longest = 0;
for (const part of ["page", "browser"])
  for (const [thread, kind] of THREADS_TRIED)
    for (const tried of PLACES_TRIED)
      for (const trace of FRAMES_TRIED)
        for (const [description, descriptionLine] of DESCRIPTIONS) {
          const made = makeRecord(known({ part, windows: part === "page" ? ["ordinary"] : [], thread, place: tried.place, frames: trace.frames }), FORM);
          const label = `${part}, thread ${show(thread)}, place ${show(tried.place)}, ${trace.lines?.length ?? "no"} steps`;
          if (part === "browser" && trace.lines === null) {
            check(made === null, `${label}: the browser itself leaves a record without a trace (CR1)`);
            continue;
          }
          reports += 1;
          const report = reportLines(made, description);
          shortest = Math.min(shortest, report.length);
          longest = Math.max(longest, report.length);
          check(!planted(made), `${label}: the crash record holds a planted word: ${show(made)}`);
          check(!planted(report.join("\n")), `${label}: the report holds a planted word`);
          // The whole report, line for line, as the examples write it.
          const fault = trace.lines !== null;
          const wanted = ["A crash of the browser", `What stopped: ${part === "page" ? "the part that shows a page" : "the browser itself"}`, `How it stopped: ${fault ? "by itself, at a fault it found" : "it was ended or lost, and no more is known"}`];
          if (descriptionLine) wanted.push(descriptionLine);
          wanted.push("Browser: version 1.4.2, windows-x86_64");
          if (fault) {
            wanted.push(`Thread: ${kind}`);
            if (tried.where) wanted.push(tried.where);
            wanted.push(`Steps before it: ${trace.lines.length}`, ...trace.lines);
          }
          check(same(report, wanted), `${label}: the report is ${show(report)} and not ${show(wanted)}`);
          check(report.every((line) => /^[\x20-\x7e]+$/.test(line)), `${label}: a line of the report holds a character that cannot be seen, or a line break`);
          check(same(Object.keys(made).sort(), fault ? (tried.where ? ["how", "more", "part", "steps", "thread", "where"] : ["how", "more", "part", "steps", "thread"]) : ["how", "part"]), `${label}: the crash record has other entries than the report has lines for (CR2): ${Object.keys(made)}`);
          // CR2: what the record keeps of the steps is what the report lists, to the letter, and a number.
          if (fault) check(made.steps.length <= 60 && Number.isInteger(made.more) && made.more >= 0 && same(made.steps.map((step) => `  ${step}`), report.filter((line) => line.startsWith("  ") && !/^  and \d+ more that are not listed$/.test(line))) && report.includes(`Steps before it: ${made.steps.length + made.more}`), `${label}: the crash record keeps of the steps something other than the lines the report lists and the number of the rest (CR2, CR6)`);
        }
table(["Never in a report", "Where the browser could have had it from", "Planted in the model as", "What keeps it out", `In any of the ${reports} reports and records built`], NEVER.map((row) => [...row, "no"]));
check(reports === 1620 && shortest === 4 && longest === 15, `the examples build ${reports} reports, the shortest of ${shortest} lines and the longest of ${longest}`);

// The steps, one by one (CR6).
check(same(PACKAGED, ["preck-shell", "preck-shell.exe", "preck-content", "preck-content.exe"]), "the files of the browser's package are not the four written in the examples (CR6)");
check(text("w_outside") === OUTSIDE && text("w_unnamed") === UNNAMED, "the words for a step that is not named are not the ones written in the examples");
for (const module of ["preck-shell", "preck-shell.exe", "preck-content", "preck-content.exe"]) {
  const program = module.replace(".exe", "");
  check(stepLine({ module, name: "a::b" }) === "a::b" && stepLine({ module, name: null, offset: 12 }) === `(${program}, at 12)` && stepLine({ module, name: null, offset: 0 }) === `(${program}, at 0)` && stepLine({ module, name: null }) === UNNAMED, `a step in ${module}, a file of the package, is not shown as the rule says (CR6)`);
}
for (const module of ["plantedav.dll", "ntdll.dll", "libc.so.6", "", null, undefined, 7, "preck-shell.exe.PLANTED", "xpreck-shell", "PRECK-SHELL", " preck-shell", "preck-shell ", "preck-helper", "preck", "C:\\x\\preck-shell.exe"]) for (const frame of [{ module, name: "a::b" }, { module, name: null, offset: 12 }, { module, name: "a::b", file: "preck/shell/src/app.rs", line: 3 }]) check(stepLine(frame) === OUTSIDE, `a step in ${show(module)}, which is no file of the package, is named (CR6)`);
for (const frame of [null, undefined, "PLANTED", 7, {}]) check(stepLine(frame) === OUTSIDE, `a step that is ${show(frame)} is named (CR6)`);
for (const offset of [-1, 1.5, "12", null, undefined, NaN, Infinity, {}]) check(stepLine({ module: "preck-shell", name: null, offset }) === UNNAMED, `a step with the place ${show(offset)} is shown as a number (CR6)`);
for (const line of [2.5, "3", -1, null, undefined, NaN]) check(stepLine({ module: "preck-shell", name: "a::b", file: "preck/shell/src/app.rs", line }) === "a::b", `a step with the line ${show(line)} is given a place (CR6)`);
check(stepLine({ module: "preck-shell", name: "a::b", file: "preck/shell/src/app.rs", line: 0 }) === "a::b (preck/shell/src/app.rs:0)" && stepLine({ module: "preck-shell", name: "a::b", file: "/home/x/notes.rs", line: 3 }) === "a::b" && stepLine({ module: "preck-shell", name: "a::b", file: null, line: 3 }) === "a::b", "a step with a path that cannot be named is given a place, or one with a place is not (CR6)");
{
  // A name is one line of visible characters, not more than 300, and does not begin with a space.
  const at = (name) => stepLine({ module: "preck-shell", name, offset: 5 });
  check(NAME_LIMIT === 300 && at("a".repeat(300)) === "a".repeat(300) && at("a".repeat(301)) === "(preck-shell, at 5)" && at("a b") === "a b" && at("a") === "a", "a name of a function is shown up to another length than 300 characters (CR6)");
  for (const code of [0x00, 0x09, 0x0a, 0x0d, 0x1f, 0x7f, 0x85, 0xa0, 0xe9, 0x200b, 0x202e, 0x2028, 0xfeff, 0x1f600]) for (const name of ["a%b", "%ab", "ab%"]) check(at(name.replace("%", String.fromCodePoint(code))) === "(preck-shell, at 5)", `a name with the character U+${code.toString(16)} in it is shown (CR6)`);
  for (const name of [" a::b", "", null, undefined, 7, {}, ["a"]]) check(at(name) === "(preck-shell, at 5)", `a name that is ${show(name)} is shown (CR6)`);
}
{
  // Only steps outside the browser's code are joined, and only when they follow each other.
  const own = { module: "preck-shell", name: "a::b" };
  const bare = { module: "preck-shell", name: null };
  const numbered = { module: "preck-shell", name: null, offset: 9 };
  check(same(steps([own, own]), ["a::b", "a::b"]) && same(steps([bare, bare]), [UNNAMED, UNNAMED]) && same(steps([numbered, numbered]), ["(preck-shell, at 9)", "(preck-shell, at 9)"]), "two steps of the browser that read the same are made one line (CR6)");
  check(same(steps([outsideFrame, outsideFrame, own, outsideFrame, null, outsideFrame]), [OUTSIDE, "a::b", OUTSIDE]) && same(steps([outsideFrame, bare, outsideFrame]), [OUTSIDE, UNNAMED, OUTSIDE]), "steps outside the browser's code that follow each other are not one line, or others are joined (CR6)");
  check(same(steps(EVIL), [UNNAMED, UNNAMED, OUTSIDE]) && same(steps(null), []) && same(steps(undefined), []), "the steps of the mixed trace are not the three written in the examples (CR6)");
}
check(throws(() => reportLines(null)) && throws(() => reportLines(undefined)), "a report is made from no record");

// CP3: what the person writes is one line, at most 1,000 characters.
check(TEXT_LIMIT === 1000 && Array.from(tidy("x".repeat(999) + "\u{1F600}\u{1F600}")).length === 1000 && tidy("x".repeat(999) + "\u{1F600}\u{1F600}").endsWith("\u{1F600}") && tidy("x".repeat(1000)).length === 1000 && tidy("x".repeat(1001)).length === 1000, "what the person writes is cut elsewhere than after 1,000 characters, or in the middle of one (CP3)");
check(tidy("x".repeat(999) + " y") === "x".repeat(999) && tidy("x".repeat(998) + "  y") === `${"x".repeat(998)} y` && tidy(`${"\u200b".repeat(5)}${"x".repeat(1000)}`).length === 1000 && tidy(`${"x".repeat(990)}${"\n".repeat(30)}y`) === `${"x".repeat(990)} y`, "what the person writes ends in a space after the cut, or is cut before what is taken out is taken out (CP3)");
check(tidy(" a \t b\n\nc ") === "a b c" && tidy("a\u200db") === "a\u200db" && tidy("a\u200cb") === "a\u200cb" && tidy(null) === "" && tidy(undefined) === "" && tidy("   \n\t ") === "", "what the person writes is not made one line as the broken-site flow makes its description (CP3)");
{
  // Each character that becomes a space, and each that is taken out, one by one.
  const spaces = [...Array.from({ length: 0x20 }, (_, code) => code), ...Array.from({ length: 0x21 }, (_, code) => 0x7f + code), 0x2028, 0x2029];
  for (const code of spaces) check(tidy(`a${String.fromCodePoint(code)}b`) === "a b", `the character U+${code.toString(16)} in what the person writes does not become a space (CP3)`);
  const gone = [0xad, 0x61c, 0x200b, 0x200e, 0x200f, 0x202a, 0x202b, 0x202c, 0x202d, 0x202e, ...Array.from({ length: 16 }, (_, code) => 0x2060 + code), 0xfeff];
  for (const code of gone) check(tidy(`a${String.fromCodePoint(code)}b`) === "ab", `the character U+${code.toString(16)} in what the person writes is not taken out (CP3)`);
  for (const code of [0x20, 0x21, 0x7e, 0xa0, 0xe9, 0x200c, 0x200d, 0x2027, 0x202f, 0x205f, 0x2070, 0xfffd, 0x1f600]) check(tidy(`a${String.fromCodePoint(code)}b`) === `a${String.fromCodePoint(code)}b`, `the character U+${code.toString(16)} in what the person writes is changed (CP3)`);
}
check(reportLines(recordB, "   \n\t ").length === 4 && reportLines(recordB, "\u200b").length === 4, "a description of nothing that can be seen is a line of the report (CP3)");

// ---------- Section 6.2: the crash line, drawn ----------

const LINE_PAGE = "A part of this browser stopped while it was showing a page in this tab. Do you want to see a report of the crash? Looking at it sends nothing.";
const LINE_BROWSER = "Before this start, this browser stopped by itself. Do you want to see a report of the crash? Looking at it sends nothing.";
const flat = (drawing) => drawing.replace(/\s*\|\n\|\s*(: )?/g, " ").replace(/\[ See the report \] \[ No \]/, "").replace(/\s+/g, " ");

section("Section 6.2: the crash line, for a part that shows a page");
const afterPage = crash(newBrowser(FORM), known());
say(drawLine(lineIn(afterPage, "a")));
section("Section 6.2: the crash line, at the next start");
const afterStart = start(crash(newBrowser(FORM), browserStops));
say(drawLine(lineIn(afterStart, "a")));
for (const [state, wanted] of [[afterPage, LINE_PAGE], [crash(newBrowser(FORM), lost()), LINE_PAGE], [afterStart, LINE_BROWSER]]) {
  const line = lineIn(state, "a");
  check(line.sentence === wanted, `the crash line says "${line.sentence}" and not what the examples write (CQ3)`);
  check(same(line.buttons, ["ask_see", "ask_no"]) && text("ask_see") === "See the report" && text("ask_no") === "No", "the crash line has other buttons than \"See the report\" and \"No\" (CQ3)");
  const drawing = drawLine(line);
  check(drawing.split("\n").every((row) => row.length === 80) && flat(drawing).includes(wanted) && drawing.split("\n")[1].endsWith("[ See the report ] [ No ] |") && !drawing.split("\n").slice(2).some((row) => row.includes("[ ")), "the drawing of the crash line cuts its sentence, leaves its frame or does not have its two buttons at the end of its first row (CQ3)");
}
{
  // A sentence of any length is drawn whole, within the frame.
  const long = { sentence: `${"word ".repeat(60)}${"x".repeat(120)} end.`, buttons: ["ask_see", "ask_no"] };
  const drawing = drawLine(long);
  check(drawing.split("\n").every((row) => row.length === 80) && flat(drawing).replace(/ /g, "").includes(long.sentence.replace(/ /g, "")), "the drawing of a long crash line cuts its sentence or leaves its frame (CQ3)");
}
check(lineIn(newBrowser(FORM), "a") === null && lineIn(afterPage, "nobody") === null, "a tab that asks about no crash has a crash line");

// ---------- Section 6.3: crash lines, worked ----------

section("Section 6.3: crash lines, worked");
const apply = (state, [what, first]) => {
  switch (what) {
    case "crash":
      return crash(state, first);
    case "reload":
      return reload(state);
    case "answer":
      return answer(state, first[0], first[1]);
    case "closeTab":
      return closeTab(state, first);
    case "closeBrowser":
      return closeBrowser(state);
    case "start":
      return start(state, first ? { during: first } : undefined);
    case "finishStep":
      return finishStep(state);
    default:
      throw new Error(`the examples have no event ${what}`);
  }
};
const pageStops = ["crash", known()];
const bothStop = ["crash", known({ tabs: ["a", "b"] })];
const no = (tab) => ["answer", [tab, "no"]];
const see = (tab) => ["answer", [tab, "see"]];
const RUNS = [
  ["The part that shows tab a stops", [pageStops], ["a"], 1, "no"],
  ["The same, and then \"Try again\" on the page", [pageStops, ["reload"]], ["a"], 1, "no"],
  ["The same, and then \"No\"", [pageStops, ["reload"], no("a")], [], 0, "no"],
  ["The same, and then \"See the report\"", [pageStops, ["reload"], see("a")], [], 0, "no"],
  ["One part that shows tabs a and b stops", [bothStop], ["a", "b"], 1, "no"],
  ["The same, and then \"No\" in tab b", [bothStop, no("b")], [], 0, "no"],
  ["The same, and then tab b is closed", [bothStop, ["closeTab", "b"]], ["a"], 1, "no"],
  ["The part that shows tab a stops, and stops again after \"Try again\"", [pageStops, ["reload"], ["crash", lost()]], ["a"], 1, "no"],
  ["The part that shows tab a stops, and tab a is closed", [pageStops, ["closeTab", "a"]], [], 0, "no"],
  ["The part that shows tab a stops; the browser is closed and started again", [pageStops, ["closeBrowser"], ["start"]], [], 0, "no"],
  ["The part that shows tab p, in a private window, stops", [["crash", known({ tabs: ["p"] })]], [], 0, "no"],
  ["The browser itself stops", [["crash", browserStops]], [], 0, "yes"],
  ["The same, and the browser is started again", [["crash", browserStops], ["start"]], ["a"], 1, "no"],
  ["The same, and then \"No\"", [["crash", browserStops], ["start"], no("a")], [], 0, "no"],
  ["The browser itself stops; it is started, the line is left unanswered, and it is closed and started again", [["crash", browserStops], ["start"], ["closeBrowser"], ["start"]], [], 0, "no"],
  ["The browser itself stops; at the next start step 1 of the first-run screen is shown again", [["crash", browserStops], ["start", "step-one-again"]], [], 0, "yes"],
  ["The same, and the step is finished", [["crash", browserStops], ["start", "step-one-again"], ["finishStep"]], ["a"], 1, "no"],
  ["The same as row 16, and the browser is closed at that step and started again: the step is shown again", [["crash", browserStops], ["start", "step-one-again"], ["closeBrowser"], ["start"]], [], 0, "yes"],
  ["The browser itself stops; the next start is the window's self-check", [["crash", browserStops], ["start", "self-check"]], [], 0, "yes"],
  ["The browser itself stops, is started, and stops again before the line is answered", [["crash", browserStops], ["start"], ["crash", browserStops]], [], 0, "yes"],
  ["The part that shows tab a stops; then the browser itself is ended by the system, and is started again", [pageStops, ["crash", browserEnded], ["start"]], [], 0, "no"],
  ["The browser itself stops and is started again; then the part that shows tab a stops", [["crash", browserStops], ["start"], pageStops], ["a"], 1, "no"],
  ["The same as row 18, and the step is then finished", [["crash", browserStops], ["start", "step-one-again"], ["closeBrowser"], ["start"], ["finishStep"]], ["a"], 1, "no"],
];
table(["#", "What happens, in order", "Tabs that show a crash line afterwards", "Crash records in memory", "A crash record in the profile", "Sent"], RUNS.map(([words, events, shown, held, file], index) => [index + 1, words, shown.join(", ") || "none", held, file, "nothing"]));
for (const [index, [words, events, shown, held, file]] of RUNS.entries()) {
  let end = null;
  try {
    end = events.reduce(apply, newBrowser(FORM, TABS));
  } catch (error) {
    check(false, `run ${index + 1} (${words}): the model stopped (${error.message})`);
    continue;
  }
  check(same(lines(end), shown) && Object.keys(end.memory).length === held && (end.profile !== null) === (file === "yes") && end.sent.length === 0, `run ${index + 1} (${words}): ends with lines in ${lines(end).join(", ") || "no tab"}, ${Object.keys(end.memory).length} records in memory, ${end.profile ? "a" : "no"} file, ${end.sent.length} requests`);
}
{
  // CQ6: the record of the second crash of run 8 is the newer one; in run 22 the page's crash takes the browser's place in tab a.
  const second = [pageStops, ["reload"], ["crash", lost()]].reduce(apply, newBrowser(FORM, TABS));
  check(same(Object.values(second.memory), [{ part: "page", how: "lost" }]), "after a second crash in one tab, the older record is kept (CQ6)");
  const taken = [["crash", browserStops], ["start"], pageStops].reduce(apply, newBrowser(FORM, TABS));
  check(Object.values(taken.memory).length === 1 && Object.values(taken.memory)[0].part === "page" && lineIn(taken, "a").sentence === LINE_PAGE, "a crash of a page in the tab that asks about the browser's own crash does not take its place (CQ6)");
  // CR9: one file, and a newer one takes the older one's place; a crash that leaves no record leaves the older file.
  const older = crash(newBrowser(FORM, TABS), browserStops);
  const newer = crash(start(older, { during: "self-check" }), known({ part: "browser", tabs: [], thread: "ResourceManager" }));
  check(newer.profile === null || newer.profile.thread === "tabs and frames", "a crash during the self-check takes the place of the file (CR10)");
  const twice = crash(start(crash(start(off(), { during: "self-check" }), browserStops)), known({ part: "browser", tabs: [], thread: "ResourceManager" }));
  check(twice.profile?.thread === "network", "after a second crash of the browser itself, the profile does not hold the newer record (CR9)");
  const overFile = crash({ ...newBrowser(FORM, TABS), profile: older.profile }, known({ part: "browser", tabs: [], thread: "ResourceManager" }));
  check(older.profile.thread === "tabs and frames" && overFile.profile.thread === "network", "a file that is still there when the browser itself stops again is not replaced by the newer record (CR9)");
  for (const ending of [browserEnded, known({ part: "browser", tabs: [], frames: [] })]) check(same(crash(start(older, { during: "self-check" }), ending).profile, older.profile) && same(crash({ ...newBrowser(FORM, TABS), profile: older.profile }, ending).profile, older.profile), "a browser that is ended from outside takes the file of an earlier crash away (CR9)");
  // CV2: a file that an earlier build left is deleted, unread, by a build whose reports have nowhere to go.
  for (const build of NO_BUILDS) {
    const later = start({ ...older, build });
    check(later.profile === null && Object.keys(later.memory).length === 0 && lines(later).length === 0, `a build ${show(build)}, whose reports have nowhere to go, shows the crash line of a file that an earlier build left, or leaves the file (CV2)`);
    const waiting = start({ ...older, build }, { during: "step-one-again" });
    check(same(waiting.profile, older.profile), "a start that shows a step of the first-run screen deletes a file (CR10)");
  }
  // CQ1: where no tab of an ordinary window is there at the start, one is, and the line is in it; never in a private tab.
  for (const tabs of [{}, { p: "private" }]) {
    const later = start(crash(newBrowser(FORM, tabs), browserStops));
    check(same(lines(later), ["start"]) && later.tabs.start.kind === "ordinary", "a start with no tab of an ordinary window shows no crash line, or shows it elsewhere (CQ1)");
  }
  const mixed = start({ ...older, tabs: { p: { kind: "private", asks: null }, a: { kind: "ordinary", asks: null } } });
  check(same(lines(mixed), ["a"]), "the crash line of the browser's own crash is shown in a tab of a private window (CQ1, CR8)");
  // Every way of starting that is not use by a person leaves the file and shows nothing; a start of a browser that runs is none.
  for (const during of ["first-run", "step-one-again", "self-check", "headless"]) {
    const later = start(older, { during });
    check(same(later.profile, older.profile) && lines(later).length === 0 && Object.keys(later.memory).length === 0 && later.mode === during, `a start that is ${during} reads the file or shows a line (CR10)`);
    check(throws(() => finishStep(later)) === (during === "self-check" || during === "headless"), `a start that is ${during} can be turned into use by a person, or one with a step of the first-run screen cannot (CR10)`);
  }
  check(throws(() => start(newBrowser(FORM))) && throws(() => start(older, { during: "holiday" })) && throws(() => finishStep(newBrowser(FORM))) && throws(() => finishStep(older)), "a browser that runs is started, or a start of an unknown kind is made");
  // Rules FR5, FN10 and FR11 of the first-run screen, with CR10: a profile that owes a step of the first-run screen shows it at every start that would be use by a person, until the step is finished.
  // The runs are put together from their pieces, and what has to hold is worked out here from the pieces and not read from the model.
  check(same(STEPS, ["first-run", "step-one-again"]), "the steps of the first-run screen are not the two written in the examples");
  for (const build of [FORM, ...NO_BUILDS]) for (const tabs of [undefined, {}, TABS]) check(newBrowser(build, tabs).owed === null && closeBrowser(newBrowser(build, tabs)).owed === null && start(closeBrowser(newBrowser(build, tabs))).owed === null && start(closeBrowser(newBrowser(build, tabs))).mode === "use", `a browser of a build ${show(build)}, of which nothing else is said, owes a step of the first-run screen`);
  const LEAVES = [
    ["closed", (state) => closeBrowser(state)],
    ["stopped at a fault", (state) => crash(state, browserStops)],
    ["stopped at a fault of another thread", (state) => crash(state, known({ part: "browser", tabs: [], windows: [], thread: "ResourceManager" }))],
    ["ended by the system", (state) => crash(state, browserEnded)],
    ["stopped with no step in its trace", (state) => crash(state, known({ part: "browser", tabs: [], windows: [], frames: [] }))],
  ];
  const BETWEEN = [null, "self-check", "headless"];
  const SAID = [undefined, null, {}, { during: undefined }, { during: null }, { during: "use" }];
  // Each of these ways names no kind of start, or names use by a person: with a profile that owes nothing, each is use by a person.
  for (const how of SAID) for (const build of [FORM, NOWHERE]) for (const file of [null, older.profile]) {
    const plain = start(closeBrowser({ ...newBrowser(build, TABS), profile: file }), how);
    check(plain.running && plain.mode === "use" && plain.owed === null && plain.profile === null, `a start (${show(how)}) with a profile that owes nothing, in a build ${show(build)}, is not use by a person, or leaves the file`);
  }
  for (const step of ["first-run", "step-one-again"]) for (const build of [FORM, NOWHERE, { publicForm: true }, { line: true }, null]) for (const file of [null, older.profile]) for (const tabs of [{ a: "ordinary", b: "ordinary" }, {}]) for (const sent of [[], ["earlier"]]) for (const leaveFrom of LEAVES.keys()) for (const betweenFrom of BETWEEN.keys()) {
    OWED_RUNS += 1;
    const need = (holds, words) => holds || check(false, words()); // the words are put together only where a check fails
    const other = step === "first-run" ? "step-one-again" : "first-run";
    const asks = build === FORM && file !== null; // only this build has the crash line and the public form, and only a file is asked about
    const names = Object.keys(tabs);
    const at = (time) => `${step} owed, in a build ${show(build)}, ${file ? "with a file" : "with no file"}, ${names.length} tabs, ${sent.length} sent before, time ${time}`;
    // Nothing of the profile, the tabs, the memory or what was sent may change until the step is finished.
    const untouched = (state) => state.owed === step && same(state.profile, file) && lines(state).length === 0 && Object.keys(state.memory).length === 0 && Object.keys(state.pages).length === 0 && same(Object.keys(state.tabs), names) && same(state.sent, sent);
    let time = 0;
    try {
      let shown = start(closeBrowser({ ...newBrowser(FORM, tabs), build, profile: file, sent }), { during: step });
      for (time = 1; time <= 6; time += 1) {
        const [ending, leave] = LEAVES[(leaveFrom + time) % LEAVES.length];
        const between = BETWEEN[(betweenFrom + time) % BETWEEN.length];
        need(shown.running && shown.mode === step && untouched(shown), () => `${at(time)}: the start does not show the step, or it read the file, showed a line, opened a tab or ended what is owed (CR10)`);
        need(same(crash(shown, known()), shown) && same(crash(shown, lost({ tabs: ["a", "b"] })), shown) && throws(() => start(shown)), () => `${at(time)}: a crash of a page at the step leaves a crash record or changes something (CR10)`);
        let left = leave(shown);
        need(!left.running && untouched(left), () => `${at(time)}: after the browser was ${ending} at the step, the step is owed no more, or the file, the tabs or what was sent are not as they were (CR10)`);
        if (between) {
          const aside = start(left, { during: between });
          need(aside.running && aside.mode === between && untouched(aside) && throws(() => finishStep(aside)) && same(crash(aside, known()), aside), () => `${at(time)}: a start that is ${between} ends what is owed, can finish the step, or changes the file, the tabs or what was sent`);
          left = LEAVES[(leaveFrom + time + 2) % LEAVES.length][1](aside);
          need(!left.running && untouched(left), () => `${at(time)}: after a start that is ${between} ended, the step is owed no more, or something is not as it was`);
        }
        need(throws(() => start(left, { during: other })), () => `${at(time)}: a profile that owes ${step} is started at ${other}`);
        for (const how of SAID) {
          const again = start(left, how);
          need(again.running && again.mode === step && untouched(again), () => `${at(time)}: the start (${show(how)}) after the browser was ${ending} at the step is use by a person, or reads the file, shows a crash line or opens a tab (CR10, and FR11 of the first-run screen)`);
        }
        shown = start(left, time % 2 ? undefined : { during: step });
      }
      const done = finishStep(shown);
      need(done.mode === "use" && done.owed === null && done.profile === null && same(lines(done), asks ? [names[0] ?? "start"] : []) && Object.keys(done.memory).length === (asks ? 1 : 0) && same(Object.keys(done.tabs), names.length ? names : ["start"]) && same(done.sent, sent), () => `${at(7)}: finishing the step does not end what is owed, read the file and show its one line where the build can ask, or delete it unread where it cannot (CR10, CV2)`);
      const after = start(closeBrowser(done));
      need(after.mode === "use" && after.owed === null && lines(after).length === 0 && after.profile === null, () => `${at(7)}: after the step is finished, the next start is not use by a person, or asks again (CQ4)`);
      need(start(closeBrowser(done), { during: other }).owed === other && start(closeBrowser(done), { during: step }).owed === step && throws(() => finishStep(done)), () => `${at(7)}: after the step is finished, a later start that shows a step leaves the profile owing none, or the step can be finished twice`);
    } catch (error) {
      need(false, () => `${at(time)}: the model stopped (${error.message})`);
    }
  }
  for (const run of [() => crash(older, known()), () => answer(older, "a", "no"), () => reload(older), () => closeTab(older, "a"), () => closePage(older, "x"), () => closeBrowser(older)]) check(throws(run), "a browser that does not run does something");
  check(throws(() => answer(afterPage, "a", "later")) && throws(() => answer(afterPage, "a", undefined)) && same(answer(afterPage, "nobody", "no"), afterPage), "an answer that is neither of the two buttons is taken, or an answer in a tab that asks nothing changes something (CQ4)");
  // CP6: closing one page leaves the others; closing the browser leaves the file where it is.
  const twoPages = { ...newBrowser(FORM), pages: { x: { record: recordA, description: "", copied: false }, y: { record: recordB, description: "", copied: false } } };
  check(same(Object.keys(closePage(twoPages, "x").pages), ["y"]) && same(closePage(twoPages, "nothing"), twoPages), "closing one crash report page closes another (CP6)");
  check(same(closeBrowser(start(older, { during: "self-check" })).profile, older.profile) && same(closeBrowser({ ...newBrowser(FORM, TABS), profile: older.profile }).profile, older.profile), "closing the browser deletes the file (CR9)");
}

// Every run of four events from five states, in each kind of build, and what has to hold after each event.
const EVENTS = [
  ["crash", known()],
  ["crash", lost({ tabs: ["b"] })],
  ["crash", known({ tabs: ["a", "b"] })],
  ["crash", known({ tabs: ["p"] })],
  ["crash", lost({ tabs: ["a", "b", "p"] })],
  ["crash", browserStops],
  ["crash", browserEnded],
  ["reload"],
  no("a"),
  no("b"),
  see("a"),
  see("b"),
  ["closeTab", "b"],
  ["closeBrowser"],
  ["start"],
  ["start", "step-one-again"],
  ["start", "first-run"],
  ["start", "self-check"],
  ["start", "headless"],
  ["finishStep"],
];
// The walk keeps its own count of the step that the profile owes (`owes`), and does not read the model's.
const STEP_STARTS = ["first-run", "step-one-again"];
let walked = 0;
const walk = (state, depth, trail, owes) => {
  if (depth === 0) return;
  for (const event of EVENTS) {
    const [what, first] = event;
    if (state.running === (what === "start")) continue; // a browser that runs is not started, and one that does not run does nothing else
    if (what === "finishStep" && state.mode !== "step-one-again" && state.mode !== "first-run") continue;
    if (what === "start" && owes && STEP_STARTS.includes(first) && first !== owes) {
      // a profile that owes one of the two steps is not started at the other: the model refuses it
      check(throws(() => apply(frozen(state), event)), `after ${trail.join(", ")} in a build ${show(state.build)}: a profile that owes ${owes} is started at ${first}`);
      continue;
    }
    let next = null;
    try {
      next = apply(frozen(state), event);
    } catch (error) {
      check(false, `after ${[...trail, what].join(", ")} in a build ${show(state.build)}: the model stopped (${error.message})`);
      continue;
    }
    walked += 1;
    const name = what + (typeof first === "string" ? ` ${first}` : Array.isArray(first) ? ` ${first.join(" ")}` : first?.part ? ` ${first.part} ${first.tabs.join("+")}` : "");
    const at = `after ${[...trail, name].join(", ")} in a build ${show(state.build)}`;
    const can = state.build.line === true && state.build.publicForm === true;
    check(next.sent.length === 0, `${at}: something was sent (CW1)`);
    check(!planted([next.memory, next.profile, next.pages]), `${at}: what is kept holds a planted word`);
    const asking = Object.values(next.tabs).map((tab) => tab.asks).filter(Boolean);
    check(same([...new Set(asking)].sort(), Object.keys(next.memory).sort()), `${at}: a crash record is held that no tab asks about, or a tab asks about a record that is gone (CR9)`);
    check(Object.values(next.tabs).every((tab) => tab.kind !== "private" || !tab.asks), `${at}: a tab of a private window shows a crash line (CR8)`);
    check(new Set(next.asked).size === next.asked.length && Object.keys(next.memory).every((id) => next.asked.includes(id)), `${at}: one crash was asked about twice, or a line is shown that the count of askings does not know (CQ4)`);
    check(next.running || (Object.keys(next.memory).length === 0 && Object.keys(next.pages).length === 0 && next.asked.length === 0 && Object.values(next.tabs).every((tab) => tab.kind === "ordinary" && !tab.asks)), `${at}: a browser that does not run holds a crash record in memory, a page, or a private window`);
    check(next.profile === null || (same(Object.keys(next.profile).filter((key) => key !== "where").sort(), ["how", "more", "part", "steps", "thread"]) && next.profile.part === "browser" && next.profile.how === "fault" && next.profile.steps.length <= 60), `${at}: the file is not the record of a fault of the browser itself (CR9)`);
    if (!can) check(next.profile === null && Object.keys(next.memory).length === 0 && lines(next).length === 0 && Object.keys(next.pages).length === 0, `${at}: a build whose reports have nowhere to go keeps or asks something (CV2)`);
    // A start of which nothing is said is use by a person, unless a step is owed: then it is that step again.
    const kind = what === "start" ? (first ?? owes ?? "use") : null;
    const owing = what === "finishStep" ? null : STEP_STARTS.includes(kind) ? kind : owes;
    check(next.owed === owing, `${at}: the profile owes ${show(next.owed)} of the first-run screen, and not ${show(owing)}`);
    check(!next.running || (next.mode === "use" ? owing === null : !STEP_STARTS.includes(next.mode) || next.mode === owing), `${at}: a start is use by a person while a step of the first-run screen is owed, or shows a step that is not owed (CR10)`);
    if (what === "start") {
      check(next.running && next.mode === kind, `${at}: the start is not of the kind it was made as, or not the step that is owed`);
      if (kind !== "use") check(same(next.profile, state.profile) && lines(next).length === 0 && same(Object.keys(next.tabs), Object.keys(state.tabs)), `${at}: a start that is not use by a person read the file, showed a line or opened a tab (CR10)`);
      else check(next.profile === null && (lines(next).length === 1) === (can && state.profile !== null), `${at}: a start that is use by a person left the file, or did not show exactly its one line (CR9, CQ1)`);
    }
    if (what === "finishStep") check(next.mode === "use" && next.profile === null && (lines(next).length === 1) === (can && state.profile !== null), `${at}: finishing the step did not read the file and show its line (CR10)`);
    if (what === "reload") check(same(next, state), `${at}: "Try again" changed what is kept or asked (CQ7)`);
    if (what === "closeBrowser") check(same(next.profile, state.profile), `${at}: closing the browser changed the file (CR9)`);
    if (what === "closeTab" || what === "answer") check(same(next.profile, state.profile) && Object.keys(next.memory).length <= Object.keys(state.memory).length, `${at}: an answer or a closed tab changed the file, or made a record`);
    if (what === "answer") {
      const asked = state.tabs[first[0]]?.asks;
      check(!asked || (!next.memory[asked] && Object.values(next.tabs).every((tab) => tab.asks !== asked)), `${at}: an answer in one tab did not answer for the crash in every tab (CQ6)`);
      check(Object.keys(next.pages).length === Object.keys(state.pages).length + (asked && first[1] === "see" ? 1 : 0), `${at}: "See the report" did not open exactly one page, or "No" opened one (CP1)`);
    }
    if (what === "crash" && first.part === "page") {
      const shown = first.tabs.filter((tab) => state.tabs[tab]);
      const makes = can && state.mode === "use" && shown.length > 0 && shown.every((tab) => state.tabs[tab].kind === "ordinary");
      check(same(next.profile, state.profile) && next.running, `${at}: a crash of a part that shows a page changed the file or ended the browser`);
      if (!makes) check(same(next, state), `${at}: a crash that leaves no record changed what is kept (CR8, CR10, CV2)`);
      else check(shown.every((tab) => next.tabs[tab].asks && next.tabs[tab].asks === next.tabs[shown[0]].asks && !state.asked.includes(next.tabs[tab].asks)) && lineIn(next, shown[0]).sentence === LINE_PAGE, `${at}: a crash of a part that shows a page does not ask, once, in each of its tabs (CQ1, CQ6)`);
    }
    if (what === "crash" && first.part === "browser") {
      const makes = can && state.mode === "use" && Array.isArray(first.frames) && first.frames.length > 0;
      check(!next.running && (makes ? next.profile !== null && next.profile.thread === "tabs and frames" : same(next.profile, state.profile)), `${at}: a crash of the browser itself did not end it, or the file is not what the crash leaves (CR1, CR9, CR10)`);
    }
    walk(next, depth - 1, [...trail, name], owing);
  }
};
for (const build of BUILDS) {
  const fresh = newBrowser(build, TABS);
  const stopped = crash(fresh, browserStops);
  for (const [from, label, owes] of [[fresh, "new", null], [stopped, "stopped", null], [start(stopped, { during: "step-one-again" }), "stopped, step 1 again", "step-one-again"], [off(build), "closed", null], [crash(crash(fresh, known({ tabs: ["a", "b"] })), lost({ tabs: ["b"] })), "two crashes", null]]) walk(from, 4, [label], owes);
}

// ---------- Section 7.2: the crash report page, drawn ----------

const seen = (state, tab) => {
  const next = answer(state, tab, "see");
  return [next, Object.keys(next.pages).at(-1)];
};
const readBack = (drawing, wanted, label) => {
  const rows = drawing.split("\n");
  check(rows.every((row) => row.length === 80), `${label}: a row of the drawing leaves its frame`);
  const run = drawing.replace(/\s*\|\n\|\s*(: )?/g, " ").replace(/\s+/g, " ");
  let from = 0;
  for (const words of wanted) {
    const at = run.indexOf(words.replace(/\s+/g, " "), from);
    check(at >= 0, `${label}: the drawing lacks "${words.slice(0, 60)}", or has it out of order`);
    if (at >= 0) from = at + 1;
  }
};
const PAGE_HEAD = ["A report of a crash", "Nothing on this page is sent anywhere. This is what this browser kept of the crash. You can copy it and post it yourself in a public form.", "The report names the part of this browser's own program that stopped. This browser puts no address into it, nothing of any page, and nothing that tells you or this computer from anyone else.", "Say what you were doing, if you like"];
const NOTE = "Leave out passwords, names and anything else that is private: the form is public.";
const TEXT_NOTE = "This is everything. Nothing is added when you copy it, and this browser keeps no copy.";
const COPIED = "Copied. Nothing was sent.";
const PAGE_TAIL = [
  "This opens a page of code.example in a new tab, and sends it nothing of the report. To post there you need an account with it. What you post can be read by everyone, under your account's name.",
  "A post stays in the public form until it is deleted. If you want yours deleted, say so in a comment under it, and the makers delete it.",
  "[ Open the public form ]",
  "If the crash comes back every time you open a certain page, it may be a security problem. Then do not post the report in the public form, where everyone can read it. Report it in the private form. That form is another page of code.example: it opens in a new tab, and it needs an account with it too.",
  "[ Open the private form ]",
];
const pageWords = (report, { description = "", copied = false } = {}) => [...PAGE_HEAD, ...(description ? [description] : []), NOTE, "The report, in full", ...report.map((line) => line.trim()), TEXT_NOTE, "[ Copy the report ]", ...(copied ? [COPIED] : []), ...PAGE_TAIL];

section("Section 7.2: the page, as it opens");
const [pageA, idA] = seen(afterPage, "a");
say(drawPage(pageA, idA));
readBack(drawPage(pageA, idA), pageWords(REPORT_A), "the page as it opens");
check(!drawPage(pageA, idA).includes(COPIED), "the page says \"Copied\" before anything was copied");
{
  // The report as the page draws it, row for row: each line begins after "  : ", and a step is set in two more.
  const rows = drawPage(pageA, idA).split("\n").map((row) => row.slice(2, -2).trimEnd());
  const DRAWN_A = [
    "  : A crash of the browser",
    "  : What stopped: the part that shows a page",
    "  : How it stopped: by itself, at a fault it found",
    "  : Browser: version 1.4.2, windows-x86_64",
    "  : Thread: script",
    "  : Where: components/script/dom/node.rs, line 2231",
    "  : Steps before it: 7",
    "  :   core::panicking::panic_bounds_check",
    "  :   (library/core/src/panicking.rs:280)",
    "  :   script::dom::node::Node::insert (components/script/dom/node.rs:2231)",
    "  :   script::dom::servoparser::ServoParser::do_parse_sync",
    "  :   (components/script/dom/servoparser/mod.rs:512)",
    "  :   (outside this browser's own code)",
    "  :   tokio::runtime::task::harness::Harness<T,S>::poll",
    "  :   (tokio-1.38.0/src/runtime/task/harness.rs:153)",
    "  :   script::script_thread::ScriptThread::handle_msgs",
    "  :   (components/script/script_thread.rs:1407)",
    "  :   (outside this browser's own code)",
  ];
  const from = rows.indexOf("The report, in full");
  check(same(rows.slice(from + 1, from + 1 + DRAWN_A.length), DRAWN_A) && rows[from + 1 + DRAWN_A.length] === "  This is everything. Nothing is added when you copy it, and this browser", "the report is not drawn on the page as the examples write it, row for row (CP2)");
  check(same(rows.slice(1, 3), ["A report of a crash", ""]) && rows.filter((row) => row.startsWith("[ ")).join() === "[ Copy the report ],[ Open the public form ],[ Open the private form ]" && rows.find((row) => row.startsWith("  [")) === "  [" + " ".repeat(72) + "]", "the heading, the empty text field or the three buttons are not drawn as the examples write them");
}

section("Section 7.2: the page, for a part that was lost, with a description");
const [openedB, idB] = seen(crash(newBrowser(FORM), lost()), "a");
const pageB = act(openedB, idB, "describe", { value: "I had just opened a long page." });
say(drawPage(pageB, idB));
const REPORT_B_SAID = [...REPORT_B.slice(0, 3), "Description: I had just opened a long page.", REPORT_B[3]];
readBack(drawPage(pageB, idB), pageWords(REPORT_B_SAID, { description: "I had just opened a long page." }), "the page for a part that was lost");

section("Section 7.2: the same page, after \"Copy the report\"");
const copiedB = act(pageB, idB, "copy");
say(drawPage(copiedB, idB));
readBack(drawPage(copiedB, idB), pageWords(REPORT_B_SAID, { description: "I had just opened a long page.", copied: true }), "the page after the report was copied");
check(copiedB.clipboard === REPORT_B_SAID.join("\n") && copiedB.sent.length === 0, "what is copied is not report B with its description, or copying sends (CP2, CW1)");
{
  // "Copied" is said of the text that was copied: when the text changes, it is no longer said.
  const changed = act(copiedB, idB, "describe", { value: "Another thing." });
  check(!drawPage(changed, idB).includes(COPIED) && changed.clipboard === REPORT_B_SAID.join("\n") && drawPage(act(changed, idB, "copy"), idB).includes(COPIED), "the page says \"Copied\" of a text that is no longer the one that was copied (CP2)");
}

section("Section 7.2: the page, opened by its address");
say(drawPage(newBrowser(FORM), "nothing"));
const NONE = ["There is no crash to report here", "After a crash, this browser asks whether you want to see a report of it. It keeps no list of crashes."];
for (const state of [newBrowser(FORM), pageA, afterPage, newBrowser(NOWHERE)]) {
  readBack(drawPage(state, "nothing"), NONE, "the page opened by its address");
  check(!drawPage(state, "nothing").includes("[ ") && drawPage(state, "nothing").split("\n").length === 6 && same(stops("page", state, "nothing"), []), "the page that has no crash to report has a button, or says more than its two sentences (CP1)");
}

// CP2: the text drawn is the text copied, for every record and description above, and for a long step and a long description.
const WIDE = makeRecord(known({ frames: [{ module: "preck-shell", name: `wide::${"segment_".repeat(15)}end` }, { module: "preck-shell", name: "x".repeat(300), file: `components/${"y".repeat(180)}.rs`, line: 7 }] }), FORM);
for (const made of [recordA, recordB, recordC, recordLong, WIDE]) for (const [description] of [...DESCRIPTIONS, ["z".repeat(1000)], [`${"many words ".repeat(40)}end`]]) {
  const state = { ...newBrowser(FORM), pages: { x: { record: made, description, copied: false } } };
  const drawn = pageItems(state, "x").find((item) => item.report).lines.join("\n");
  const copied = act(state, "x", "copy").clipboard;
  check(drawn === copied && copied === reportText(made, description), "the text that is copied is not the text that the page shows (CP2)");
  const drawing = drawPage(act(state, "x", "copy"), "x");
  readBack(drawing, pageWords(reportLines(made, description)).filter((words) => !/\S{60,}/.test(words)), "a page drawn from a record");
  check(drawing.replace(/[\s|:[\]]/g, "").includes(reportLines(made, description).join("").replace(/[\s|:[\]]/g, "")), "the drawing cuts a long line of the report");
  const fieldRows = drawing.split("\n").filter((row) => row.startsWith("|   [ ") && row.endsWith(" ] |")).map((row) => row.slice(6, -4));
  check(fieldRows.join("").replace(/\s/g, "") === tidy(description).replace(/\s/g, "") && !/[\u0000-\u001f\u007f-\u009f\u200b\u202a-\u202e]/.test(drawing.replace(/\n/g, "")), "the text field does not show the one line that is made of what was typed, whole (CP3)");
}
{
  // The whole list of what the page shows, in order, for the page with a description that was copied.
  const kinds = pageItems(copiedB, idB).map((item) => item.heading ?? item.text ?? item.status ?? item.field ?? item.report ?? item.button ?? "gap");
  check(same(kinds, ["page_title", "page_intro", "page_holds", "gap", "page_describe", "rep_describe_note", "gap", "rep_text", "rep_text_note", "rep_copy", "rep_copied", "rep_form_note", "page_delete", "rep_form", "page_security", "rep_private"]), `the page shows other things, or in another order, than the examples write: ${kinds.join(", ")}`);
  const marks = pageItems(copiedB, idB).map((item) => (item.setIn ? "in" : "out")).join(" ");
  check(marks === "out out out out out in out out in out in in in out in out", `the sentences that stand with a control are not the ones set in: ${marks}`);
}

// ---------- Section 8.2: what each act sends ----------

section("Section 8.2: what each act sends");
const ACT_ROWS = [
  ["A part of the browser stops", "none. The crash record is made and kept as section 4 says", "", "", ""],
  ["The crash line is shown", "none", "", "", ""],
  ["Press \"No\"", "none. The crash record is dropped", "", "", ""],
  ["Press \"See the report\"", "none. The crash report page opens in a new tab", "", "", ""],
  ["Write what you were doing", "none", "", "", ""],
  ["Select text of the report", "none", "", "", ""],
  ["Press \"Copy the report\"", "none. The report's text is put on the clipboard of this computer", "", "", ""],
  ["Press \"Open the public form\"", "yes", "`code.example`", "`https://code.example/browser/reports/new`", "nothing"],
  ["Press \"Open the private form\"", "yes", "`code.example`", "`https://code.example/browser/security/report`", "nothing"],
  ["Close the crash report page", "none. Nothing of the crash is kept", "", "", ""],
  ["Start the browser after it stopped by itself", "none. At a start that is use by a person the crash line is shown, if a crash record was kept; any other start shows none and leaves the file", "", "", ""],
  ["The next check for updates or for the blocker's lists", "as ever. The same requests as before the crash: a crash changes no byte of them and sets off none", "", "", ""],
];
const actRows = ACTS.map((row) => [row.act, row.sends === null ? `none${row.note ? `. ${row.note}` : ""}` : row.sends === "as ever" ? `as ever. ${row.note}` : "yes", row.sends?.to ? `\`${row.sends.to}\`` : "", row.sends?.address ? `\`${row.sends.address}\`` : "", row.sends?.holds ?? ""]);
table(["Act", "A request?", "To", "The address", "What of the report is in it"], actRows);
check(same(actRows, ACT_ROWS) && same(ACTS.map((row) => row.id), ["crash", "line", "no", "see", "describe", "select", "copy", "form", "private", "close", "start", "check"]), "the table of acts is not the one written in the examples (CW1)");
const SENDS_NOW = { form: "https://code.example/browser/reports/new", private: "https://code.example/browser/security/report" };
check(FORM_ADDRESS === SENDS_NOW.form && PRIVATE_FORM_ADDRESS === SENDS_NOW.private && FORM_HOST === "code.example", "an address of the forms is not the one written in the examples (CW2)");
{
  // Each act of the page, carried out in every order of two: what the model sends is what the table says.
  const ACTING = ["describe", "copy", "form", "private"];
  for (const made of [recordA, recordB, recordC]) for (const [description] of DESCRIPTIONS) for (const first of ACTING) for (const second of ACTING) {
    let state = { ...newBrowser(FORM), pages: { x: { record: made, description: "", copied: false } } };
    const wanted = [];
    for (const what of ["describe", first, second]) {
      state = act(state, "x", what, { value: description });
      if (what === "form" || what === "private") wanted.push({ method: "GET", address: SENDS_NOW[what], fields: [], body: "" });
      check(same(state.sent, wanted), `after ${what}, what was sent is ${show(state.sent)} (CW1, CW3)`);
      if (what === "copy") check(state.clipboard === reportText(made, description), "the clipboard does not hold the report (CP2)");
    }
    const closed = closePage(state, "x");
    check(same(closed.sent, wanted) && Object.keys(closed.pages).length === 0, "closing the page sends something, or keeps the report (CP6)");
  }
  for (const address of Object.values(SENDS_NOW)) {
    const url = new URL(address);
    check(url.protocol === "https:" && url.host === "code.example" && !url.search && !url.hash && !url.username && !url.password, `the address ${address} is not a bare address of the one host, with encryption (CW2, CW3)`);
  }
  const open = { ...newBrowser(FORM), pages: { x: { record: recordB, description: "", copied: false } } };
  for (const what of ["post", "send", "do-not-send", "delete", "", undefined]) check(throws(() => act(open, "x", what)), `the page has an act ${show(what)} that the table does not name (CH1)`);
  check(throws(() => act(open, "nothing", "copy")) && throws(() => act(off(), "x", "copy")), "an act is carried out on a page that is not open, or in a browser that does not run");
  for (const what of ["describe", "copy", "form", "private"]) check(throws(() => act({ ...open, running: false }, "x", what)), `a browser that does not run carries out the act ${what} of a page`);
}

// ---------- Section 9.2: builds, worked ----------

section("Section 9.2: builds, worked");
const READY = { line: true, publicForm: true, privateForm: true, deleterNamed: true, engineWordsOnPage: false, cleaningTested: true, privateWindows: false, systemImage: "tried, and holds" };
const WHY = {
  publicForm: "the crash line is shown, and a report has nowhere to go (CV2)",
  privateForm: "the page names a private form, and there is none (CV1)",
  deleterNamed: "the page says that the makers delete a post, and nobody is named who does (CW5)",
  engineWordsOnPage: "the page for a stopped tab shows the engine's words, or it was not looked at (CR3)",
  cleaningTested: "tests CT1 and CT2 have not passed (CV1)",
  privateTested: "the build has private windows, and test CT3 has not passed (CR8)",
  systemImage: "it has not been tried on each system that the system keeps no image of memory (CR12)",
  setting: "a setting for crash reports (CQ2)",
  remembersAnswer: "an answer is remembered (CQ5)",
  sendButton: "a button that sends: that is a change to the document first (CH1)",
};
const BUILD_ROWS = [
  ["No crash line: the browser of today", {}, []],
  ["The crash line; the public form; the private form; someone named who deletes posts; nothing of the engine's words on the page of a stopped tab; tests CT1 and CT2 passed; no private windows; tried on each system that it keeps no image of memory", READY, []],
  ["The same, and the public form does not exist", { ...READY, publicForm: false }, ["publicForm"]],
  ["The same as row 2, and the private form does not exist", { ...READY, privateForm: false }, ["privateForm"]],
  ["The same as row 2, and nobody is named who deletes posts", { ...READY, deleterNamed: false }, ["deleterNamed"]],
  ["The same as row 2, and the page of a stopped tab still shows the engine's words", { ...READY, engineWordsOnPage: true }, ["engineWordsOnPage"]],
  ["The same as row 2, and tests CT1 and CT2 have not passed", { ...READY, cleaningTested: false }, ["cleaningTested"]],
  ["The same as row 2, and the system has been asked, and it was not tried whether that holds", { ...READY, systemImage: "asked, and not tried" }, ["systemImage"]],
  ["The same as row 2, and the build has private windows", { ...READY, privateWindows: true }, ["privateTested"]],
  ["The same, and test CT3 has passed", { ...READY, privateWindows: true, privateTested: true }, []],
  ["The same as row 2, and a setting \"Send crash reports\"", { ...READY, setting: true }, ["setting"]],
  ["The same as row 2, and a tick \"Do not ask me again\"", { ...READY, remembersAnswer: true }, ["remembersAnswer"]],
  ["The same as row 2, and a button that sends a report", { ...READY, sendButton: true }, ["sendButton"]],
  ["The crash line, and nothing else of row 2", { line: true }, ["publicForm", "privateForm", "deleterNamed", "engineWordsOnPage", "cleaningTested", "privateTested", "systemImage"]],
];
table(["#", "A build with", "Goes out?", "Why not"], BUILD_ROWS.map(([words, build], index) => [index + 1, words, releaseProblems(build).length ? "no" : "yes", releaseProblems(build).join("; ")]));
for (const [index, [words, build, why]] of BUILD_ROWS.entries()) check(same(releaseProblems(build), why.map((key) => WHY[key])), `build ${index + 1} (${words}): the reasons are ${show(releaseProblems(build))}`);
{
  check(SYSTEM_TRIED === "tried, and holds", "the words for a system that was tried are not the ones written in the examples (CR12)");
  // Each thing that a build with a crash line needs, alone and lacking in every way: absent, and each value that is not plainly so.
  for (const base of [READY, { ...READY, privateWindows: true, privateTested: true }]) {
    for (const key of ["publicForm", "privateForm", "deleterNamed", "cleaningTested"]) for (const lacking of [false, undefined, null, 0, "", "yes", 1, "true", {}]) check(same(releaseProblems({ ...base, [key]: lacking }), [WHY[key]]), `a build goes out although ${key} is ${show(lacking)}`);
    for (const lacking of [true, undefined, null, 0, "", "no", 1]) check(same(releaseProblems({ ...base, engineWordsOnPage: lacking }), [WHY.engineWordsOnPage]), `a build goes out although whether the engine's words are on the page is ${show(lacking)} (CR3)`);
    for (const lacking of ["asked, and not tried", "not asked", "asked not to", undefined, null, true, "", "tried"]) check(same(releaseProblems({ ...base, systemImage: lacking }), [WHY.systemImage]), `a build goes out although the system's image of memory is ${show(lacking)} (CR12)`);
    for (const key of ["publicForm", "privateForm", "deleterNamed", "cleaningTested", "engineWordsOnPage", "systemImage"]) {
      const gone = { ...base };
      delete gone[key];
      check(same(releaseProblems(gone), [WHY[key]]), `a build goes out although ${key} is absent`);
    }
  }
  for (const windows of [true, undefined, null, "yes", 1]) for (const tested of [false, undefined, null, 0, "yes", 1]) check(same(releaseProblems({ ...READY, privateWindows: windows, privateTested: tested }), [WHY.privateTested]), `a build whose private windows are ${show(windows)} goes out with test CT3 ${show(tested)} (CR8)`);
  // A setting, a remembered answer and a button that sends stop any build, with a crash line or without one, whatever stands for "yes".
  for (const base of [{}, READY, { line: false }]) for (const key of ["setting", "remembersAnswer", "sendButton"]) {
    for (const there of [true, 1, "Send crash reports", {}]) check(same(releaseProblems({ ...base, [key]: there }), [WHY[key]]), `a build goes out although ${key} is ${show(there)}`);
    for (const not of [false, undefined, null, 0, ""]) check(releaseProblems({ ...base, [key]: not }).length === 0, `a build is held back although ${key} is ${show(not)}`);
  }
  for (const not of [false, undefined, null, 0, ""]) check(releaseProblems({ line: not, publicForm: false }).length === 0, "a build without a crash line is held back for what a crash line needs");
}

// ---------- Section 11: keyboard ----------

section("Section 11.2: where Tab stops");
const quote = (id) => `"${text(id)}"`;
const PAGE_STOPS = ["Say what you were doing, if you like", "The report, in full", "Copy the report", "Open the public form", "Open the private form"];
const STOPS = [
  ["The crash line", "line", null, null, ["See the report", "No"]],
  ["The crash report page", "page", pageA, idA, PAGE_STOPS],
  ["The same, after \"Copy the report\"", "page", copiedB, idB, PAGE_STOPS],
  ["The crash report page, opened by its address", "page", newBrowser(FORM), "nothing", []],
];
table(["Screen", "Stops, in order"], STOPS.map(([screen, kind, state, page, wanted]) => [screen, wanted.length ? wanted.map((words) => `"${words}"`).join(", ") : "none: the page has no control, and focus is on the page itself"]));
for (const [screen, kind, state, page, wanted] of STOPS) check(same(stops(kind, state, page).map(text), wanted), `${screen}: Tab stops at ${stops(kind, state, page).map(text).join(", ")} (CK1)`);
check(throws(() => stops("toolbar")), "a screen that the model does not have has stops");
// CK1: the report's text comes before every button of the page, in every state.
for (const [state, page] of [[pageA, idA], [pageB, idB], [copiedB, idB]]) {
  const order = stops("page", state, page);
  const kinds = order.map((id) => [...STRINGS, ...BORROWED].find(([name]) => name === id)[3]);
  check(order.indexOf("rep_text") === 1 && kinds.indexOf("button") === 2 && kinds.slice(2).every((kind) => kind === "button") && same(kinds.slice(0, 2), ["label", "label"]), "a button of the page comes before the report's text (CK1)");
}

section("Section 11.3: runs of keys, worked");
const where = (screen, focus) => (focus === null ? (screen === "line" ? "the page of the tab" : "the page itself") : Object.values(AFTER).includes(focus) && !focus.startsWith("rep_") ? focus : quote(focus));
const KEYS = [
  ["The crash line", "line", null, null, ["Enter"], "the page of the tab", "nothing"],
  ["The crash line", "line", null, null, ["Space"], "the page of the tab", "nothing"],
  ["The crash line", "line", null, null, ["Escape"], "the page of the tab", "nothing"],
  ["The crash line", "line", null, null, ["Tab", "Enter"], "the page of the tab", "nothing"],
  ["The crash line", "line", null, null, ["F6"], "\"See the report\"", "nothing"],
  ["The crash line", "line", null, null, ["F6", "Tab"], "\"No\"", "nothing"],
  ["The crash line", "line", null, null, ["F6", "Shift+Tab"], "\"No\"", "nothing"],
  ["The crash line", "line", null, null, ["F6", "Tab", "Tab"], "\"See the report\"", "nothing"],
  ["The crash line", "line", null, null, ["F6", "F6"], "the page of the tab", "nothing"],
  ["The crash line", "line", null, null, ["F6", "Tab", "F6"], "the page of the tab", "nothing"],
  ["The crash line", "line", null, null, ["F6", "F6", "Enter"], "the page of the tab", "nothing"],
  ["The crash line", "line", null, null, ["F6", "Enter"], "the new tab: its first stop", "\"See the report\""],
  ["The crash line", "line", null, null, ["F6", "Space"], "the new tab: its first stop", "\"See the report\""],
  ["The crash line", "line", null, null, ["F6", "Tab", "Enter"], "the page of the tab", "\"No\""],
  ["The crash line", "line", null, null, ["F6", "Tab", "Space"], "the page of the tab", "\"No\""],
  ["The crash line", "line", null, null, ["F6", "Escape"], "the page of the tab", "nothing"],
  ["The crash line", "line", null, null, ["F6", "Tab", "Escape"], "the page of the tab", "nothing"],
  ["The crash line", "line", null, null, ["F6", "Tab", "Escape", "F6"], "\"See the report\"", "nothing"],
  ["The crash report page", "page", pageA, idA, [], "\"Say what you were doing, if you like\"", "nothing"],
  ["The crash report page", "page", pageA, idA, ["Enter"], "\"Say what you were doing, if you like\"", "nothing"],
  ["The crash report page", "page", pageA, idA, ["Tab"], "\"The report, in full\"", "nothing"],
  ["The crash report page", "page", pageA, idA, ["Tab", "Enter"], "\"The report, in full\"", "nothing"],
  ["The crash report page", "page", pageA, idA, ["Tab", "Tab"], "\"Copy the report\"", "nothing"],
  ["The crash report page", "page", pageA, idA, ["Tab", "Tab", "Enter"], "\"Copy the report\"", "\"Copy the report\""],
  ["The crash report page", "page", pageA, idA, ["Tab", "Tab", "Tab", "Space"], "\"Open the public form\"", "\"Open the public form\""],
  ["The crash report page", "page", pageA, idA, ["Shift+Tab"], "\"Open the private form\"", "nothing"],
  ["The crash report page", "page", pageA, idA, ["Shift+Tab", "Enter"], "\"Open the private form\"", "\"Open the private form\""],
  ["The crash report page", "page", pageA, idA, ["Tab", "Tab", "Tab", "Tab", "Tab"], "\"Say what you were doing, if you like\"", "nothing"],
  ["The crash report page", "page", pageA, idA, ["Tab", "Tab", "Escape"], "\"Copy the report\"", "nothing"],
  ["The crash report page, opened by its address", "page", newBrowser(FORM), "nothing", ["Tab", "Enter", "Escape"], "the page itself", "nothing"],
];
table(["#", "Screen", "Keys, from where focus is when the screen appears", "Focus ends on", "Pressed"], KEYS.map(([screen, kind, state, page, keys, focus, pressed], index) => [index + 1, screen, keys.join(", ") || "none", focus, pressed]));
for (const [index, [screen, kind, state, page, keys, focus, pressed]] of KEYS.entries()) {
  const got = press(kind, keys, state, page);
  check(where(kind, got.focus) === focus && (got.pressed ? quote(got.pressed) : "nothing") === pressed, `run ${index + 1} of keys (${screen}: ${keys.join(", ")}): focus ends on ${where(kind, got.focus)} and ${got.pressed ? quote(got.pressed) : "nothing"} is pressed`);
}
{
  check(same(AFTER, { ask_see: "the new tab: its first stop", ask_no: "the page of the tab", rep_copy: "rep_copy", rep_form: "rep_form", rep_private: "rep_private" }), "where focus is after a button was pressed is not what the examples write (CK6)");
  const reach = (count) => Array.from({ length: count }, () => "Tab");
  for (const [screen, kind, state, page, wanted] of STOPS) {
    const order = stops(kind, state, page);
    const lead = kind === "line" ? ["F6"] : [];
    for (const [at, stop] of order.entries()) {
      const isButton = [...STRINGS, ...BORROWED].find(([name]) => name === stop)[3] === "button";
      // Enter and Space press the button that has focus, and nothing in a field (CK4); Escape answers nothing anywhere (CK3).
      for (const key of ["Enter", "Space"]) check(press(kind, [...lead, ...reach(at), key], state, page).pressed === (isButton ? stop : null), `${screen}: ${key} on ${text(stop)} presses ${press(kind, [...lead, ...reach(at), key], state, page).pressed} (CK4)`);
      const escaped = press(kind, [...lead, ...reach(at), "Escape"], state, page);
      check(escaped.pressed === null && escaped.focus === (kind === "line" ? null : stop), `${screen}: Escape on ${text(stop)} presses ${escaped.pressed} and leaves focus on ${escaped.focus}: it answers nothing, and on the line it puts focus back in the page (CK3)`);
      if (kind === "line") check(press(kind, ["F6", ...reach(at), "Escape", "F6"]).focus === "ask_see" && press(kind, ["F6", ...reach(at), "Escape", "F6", "Tab", "Enter"]).pressed === "ask_no", "after Escape the crash line cannot be reached again, or its buttons no longer answer (CK3)");
      // Tab and then Shift+Tab, and the other way round, end where they began; Tab goes on to the next stop and round.
      check(press(kind, [...lead, ...reach(at), "Tab", "Shift+Tab"], state, page).focus === stop && press(kind, [...lead, ...reach(at), "Shift+Tab", "Tab"], state, page).focus === stop && press(kind, [...lead, ...reach(at), "Tab"], state, page).focus === order[(at + 1) % order.length] && press(kind, [...lead, ...reach(at), "Shift+Tab"], state, page).focus === order[(at + order.length - 1) % order.length], `${screen}: Tab and Shift+Tab from ${text(stop)} do not go to its neighbours (CK1)`);
      // F6 from any stop of the line goes back to the page of the tab (CK2).
      if (kind === "line") check(press(kind, ["F6", ...reach(at), "F6"]).focus === null && press(kind, ["F6", ...reach(at), "F6", "Enter", "Space", "Escape"]).pressed === null, `F6 from ${text(stop)} of the crash line does not go back to the page (CK2)`);
    }
    if (kind === "page") check(throws(() => press(kind, ["F6"], state, page)), "F6 is worked on the crash report page, where the model has no toolbar");
    if (order.length) check(throws(() => press(kind, [...lead, ...reach(order.length - 1), "Enter", "Tab"], state, page)) && throws(() => press(kind, [...lead, "Left"], state, page)), `${screen}: a key after a button was pressed is taken, or a key that the model does not have`);
  }
  // CQ4: no key answers the crash line while focus is in the page of the tab.
  for (const keys of [["Enter"], ["Space"], ["Escape"], ["Tab"], ["Shift+Tab"], ["Tab", "Enter"], ["Shift+Tab", "Space"], ["Enter", "Enter", "Space", "Escape", "Tab", "Enter"]]) check(same(press("line", keys), { focus: null, pressed: null }), `the keys ${keys.join(", ")} answer the crash line while focus is in the page (CQ4)`);
  // A page with no control: no key does anything, and none stops the model.
  for (const keys of [[], ["Enter"], ["Tab"], ["Shift+Tab"], ["Space", "Escape", "Tab", "Enter"]]) check(same(press("page", keys, newBrowser(FORM), "nothing"), { focus: null, pressed: null }), `on the page that has no control, the keys ${keys.join(", ")} do something`);
}

// ---------- Section 12: what a screen reader is given ----------

section("Section 12: what a screen reader is given");
const SPOKEN_ROWS = [
  ["The crash line, when it appears", "`Status`", "", "\"A part of this browser stopped while it was showing a page in this tab.\" \"Do you want to see a report of the crash? Looking at it sends nothing.\" or \"Before this start, this browser stopped by itself.\" \"Do you want to see a report of the crash? Looking at it sends nothing.\" (the words of the line, whichever line it is; said once, and focus does not move)"],
  ["\"See the report\"", "`Button`", "\"See the report\"", "\"A part of this browser stopped while it was showing a page in this tab.\" \"Do you want to see a report of the crash? Looking at it sends nothing.\" or \"Before this start, this browser stopped by itself.\" \"Do you want to see a report of the crash? Looking at it sends nothing.\" (the words of its line, whichever line it is)"],
  ["\"No\"", "`Button`", "\"No, close this message\"", "\"A part of this browser stopped while it was showing a page in this tab.\" \"Do you want to see a report of the crash? Looking at it sends nothing.\" or \"Before this start, this browser stopped by itself.\" \"Do you want to see a report of the crash? Looking at it sends nothing.\" (the same words; its name is longer than its word)"],
  ["The crash report page", "`Document`", "\"A report of a crash\"", "\"Nothing on this page is sent anywhere. This is what this browser kept of the crash. You can copy it and post it yourself in a public form.\" \"The report names the part of this browser's own program that stopped. This browser puts no address into it, nothing of any page, and nothing that tells you or this computer from anyone else.\""],
  ["The text field", "`TextInput`", "\"Say what you were doing, if you like\"", "\"Leave out passwords, names and anything else that is private: the form is public.\""],
  ["The report's text", "`MultilineTextInput`", "\"The report, in full\"", "\"This is everything. Nothing is added when you copy it, and this browser keeps no copy.\" (read-only; its value is the report, and it changes without being said)"],
  ["\"Copy the report\"", "`Button`", "\"Copy the report\"", ""],
  ["After it is pressed", "`Status`", "", "\"Copied. Nothing was sent.\""],
  ["\"Open the public form\"", "`Button`", "\"Open the public form\"", "\"This opens a page of code.example in a new tab, and sends it nothing of the report. To post there you need an account with it. What you post can be read by everyone, under your account's name.\" \"A post stays in the public form until it is deleted. If you want yours deleted, say so in a comment under it, and the makers delete it.\""],
  ["\"Open the private form\"", "`Button`", "\"Open the private form\"", "\"If the crash comes back every time you open a certain page, it may be a security problem. Then do not post the report in the public form, where everyone can read it. Report it in the private form. That form is another page of code.example: it opens in a new tab, and it needs an account with it too.\""],
  ["The page, opened by its address", "`Document`", "\"There is no crash to report here\"", "\"After a crash, this browser asks whether you want to see a report of it. It keeps no list of crashes.\""],
];
const filled = (id) => fill(id, { form_host: FORM_HOST });
const spokenRows = SPOKEN.map((row) => [row.thing, `\`${row.type}\``, row.name ? `"${text(row.name)}"` : "", [row.says.map((id) => `"${filled(id)}"`).join(" "), row.or ? `or ${row.or.map((id) => `"${filled(id)}"`).join(" ")}` : "", row.note ?? ""].filter(Boolean).join(" ")]);
table(["Thing", "Type", "Name", "Description, or what is said"], spokenRows);
check(same(spokenRows, SPOKEN_ROWS), "the table for a screen reader is not the one written in the examples (CA1 to CA4)");
{
  // CA2: every sentence, heading, button, label and status is in a row, and in a row of the right type.
  const named = SPOKEN.flatMap((row) => [row.name, ...(row.also ?? [])]).filter(Boolean);
  const said = SPOKEN.flatMap((row) => [...row.says, ...(row.or ?? [])]);
  for (const [id, , , kind] of [...STRINGS, ...BORROWED]) {
    if (kind === "report" || kind === "word") continue;
    check(named.includes(id) || said.includes(id), `the string ${id} is in no row of the table for a screen reader (CA2)`);
    if (kind === "button") check(SPOKEN.some((row) => row.type === "Button" && (row.name === id || (row.also ?? []).includes(id))), `the button ${id} is no row of the type Button (CA1)`);
    if (kind === "status") check(SPOKEN.some((row) => row.type === "Status" && row.says.includes(id)), `the status ${id} is said in no row of the type Status (CA3)`);
    if (kind === "heading") check(SPOKEN.some((row) => row.type === "Document" && row.name === id), `the heading ${id} names no row of the type Document (CA4)`);
  }
  check(SPOKEN.filter((row) => row.also).length === 1 && SPOKEN.every((row) => (row.type === "Status") === (row.name === null)), "more than the one button has a name that is not its words, or a thing that is no status has no name (CA1)");
  // CA2: the sentences that stand above a button in the page are that button's description, as the page has them.
  const items = pageItems(pageA, idA);
  for (const [at, item] of items.entries()) {
    if (!item.button) continue;
    const above = [];
    for (let back = at - 1; back >= 0 && items[back].text && items[back].setIn; back -= 1) above.unshift(items[back].text);
    const owner = items[at - above.length - 1];
    if (owner && (owner.field || owner.report)) above.shift(); // the first sentence under a field is that field's
    const row = SPOKEN.find((entry) => entry.name === item.button);
    check(row && same(row.says, above), `the sentences above ${item.button} in the page are not its description (CA2)`);
  }
  const under = (id) => items[items.findIndex((item) => (item.field ?? item.report) === id) + 1];
  check(under("page_describe").text === "rep_describe_note" && under("rep_text").text === "rep_text_note", "the sentence under a field of the page is not the one that is its description (CA2)");
  check(same(items.slice(1, 3).map((item) => item.text), SPOKEN[3].says) && same(pageItems(newBrowser(FORM), "nothing").slice(1).map((item) => item.text), SPOKEN[10].says), "what a page says when it appears is not its sentences, as the page has them (CA2)");
  // CA2: each button of the crash line has the line's sentences as its description, since Tab passes the sentences over.
  for (const id of lineIn(afterPage, "a").buttons) {
    const row = SPOKEN.find((entry) => entry.type === "Button" && (entry.name === id || (entry.also ?? []).includes(id)));
    check(row && same(row.says, ["ask_page", "ask_look"]) && same(row.or, ["ask_browser", "ask_look"]), `the button ${id} of the crash line does not have the line's two sentences as its description (CA2)`);
  }
  for (const state of [afterPage, afterStart]) {
    const sentence = lineIn(state, "a").sentence;
    check([SPOKEN[0].says, SPOKEN[0].or].some((ids) => ids.map(text).join(" ") === sentence), "what the crash line says when it appears is not its sentence (CA3)");
  }
}

// ---------- Section 13: every word ----------

const beforeWords = printed;
section("Section 13.1: every word");
table(["Name", "Words", "Where", "What it is"], STRINGS.map(([id, words, place, kind]) => [`\`${id}\``, words, place, kind]));
section("Section 13.2: words taken from the broken-site flow");
table(["Its name there", "Words", "Where it stands here", "What it is"], BORROWED.map(([id, words, place, kind]) => [`\`${id}\``, words, place, kind]));
{
  const ids = [...STRINGS, ...BORROWED].map((entry) => entry[0]);
  check(new Set(ids).size === ids.length, "two strings have one name");
  check(STRINGS.length === 43 && BORROWED.length === 8, `the strings are ${STRINGS.length} of this document's own and ${BORROWED.length} taken`);
  const flatBefore = `${beforeWords}\n${drawLine(lineIn(afterPage, "a"))}`.replace(/\s*\|\n\|\s*(: |\[ )?/g, " ").replace(/\s+/g, " ");
  const escape = (piece) => piece.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  for (const [id, words, place, kind] of [...STRINGS, ...BORROWED]) {
    check(["heading", "text", "button", "label", "status", "report", "word"].includes(kind) && place.length > 0, `${id}: the list does not say what it is or where it stands`);
    check(new RegExp(words.split(/\{\w+\}/).map(escape).join(".+?")).test(flatBefore), `the string ${id} is in no table and no drawing above`);
    const plain = words.replace(/\{\w+\}/g, "");
    check(!/\b(un)?safe(r|st|ly|ty)?\b|\bsecure(ly)?\b|\btrust|donat|\bsorry\b|apolog|\boops\b|unfortunately|\bplease\b|\bregret|\bhelp us\b|\bimprove\b|\bthank/i.test(plain), `${id}: a word that these screens do not use`);
    check(!/sisu|preck|servo|firefox|chrom(e|ium)|brave|vivaldi|safari|\bedge\b|\bopera\b|github|gitlab|google|mozilla|microsoft|\bapple\b/i.test(plain), `${id}: a name of a product or of a company`);
    check(!/\b(color|center|license[ds]?|behavior|canceled|favorite|dialog|gray|catalog|labeled|traveled|misspelled)\b|\b\w{3,}iz(e|es|ed|ing|ation)s?\b/i.test(plain), `${id}: a spelling that is not British`);
    check(!/[!]/.test(words), `${id}: an exclamation mark`);
    check(!/\bpanic|backtrace|stack|process\b|\bcrashed\b|minidump|\bdump\b|\bthread\b(?!:)/i.test(plain) || id === "r_thread", `${id}: a word of the engine's, where the screens have a plain one`);
    check(!/\d/.test(plain), `${id}: a number that no rule gives a meaning`);
    check(!/PLACEHOLDER|TODO|\bsen[dt]/i.test(plain.replace(/Looking at it sends nothing\.|, and sends it nothing of the report\.|Copied\. Nothing was sent\.|^Nothing on this page is sent anywhere\./g, "")), `${id}: a string of this build holds a form of "send" outside the four places that say nothing is sent, or is a placeholder (CH1)`);
  }
  // The words that the examples write out above are the words of the list: each sentence of the page and of the line.
  for (const [id, words] of [["ask_page", LINE_PAGE.slice(0, 71)], ["ask_browser", LINE_BROWSER.slice(0, 50)], ["ask_look", LINE_PAGE.slice(72)], ["ask_no_name", "No, close this message"], ["page_title", PAGE_HEAD[0]], ["page_intro", PAGE_HEAD[1]], ["page_holds", PAGE_HEAD[2]], ["page_describe", PAGE_HEAD[3]], ["page_delete", PAGE_TAIL[1]], ["page_none", NONE[0]], ["page_none_how", NONE[1]], ["rep_describe_note", NOTE], ["rep_text_note", TEXT_NOTE], ["rep_copied", COPIED], ["rep_text", "The report, in full"], ["rep_copy", "Copy the report"], ["rep_form", "Open the public form"], ["rep_private", "Open the private form"], ["r_more", "and {n} more that are not listed"], ["w_at", "({program}, at {number})"]]) check(text(id) === words, `the string ${id} has other words than the examples write: ${text(id)}`);
  check(fill("page_security", { form_host: "code.example" }) === PAGE_TAIL[3] && fill("rep_form_note", { form_host: "code.example" }) === PAGE_TAIL[0], "a sentence above a button that opens a form has other words than the examples write");
  check(throws(() => text("nothing")) && throws(() => fill("r_part")) && throws(() => fill("r_where", { file: "x" })) && fill("r_part", { part: "x", more: "y" }) === "What stopped: x", "a string that is not there is given, or a sentence is shown with a gap in it");
}

// The words taken from the broken-site flow are its words, and what the
// person writes is made one line as there. The model of that flow was
// deleted when its tables became unit tests of the window (issue #291), so
// two things stand in its place. What that model made of each written text
// below was recorded from it as it last stood (commit 7640fffd0e, on
// 16 December 2026) and is written out beside the text. And the words are
// read from the table of section 14 of that document, by its place in the
// repository; where the document is not there, this is said and left out.
// The window's own function for a written text (`tidy` in
// preck/shell/src/broken/report.rs) is Rust, and these examples do not run it.
const WRITTEN = [
  ["", ""],
  ["  ", ""],
  ["a \u200b b", "a b"],
  ["\u00a0a\u00a0", "a"],
  [`${"x".repeat(999)}\u00a0y`, "x".repeat(999)],
  ["plain words", "plain words"],
  [" a \t b\n\nc ", "a b c"],
  ["a\u200db", "a\u200db"],
  ["a\u202eb\u200bc\ufeff", "abc"],
  ["x".repeat(1005), "x".repeat(1000)],
  ["x".repeat(999) + "\u{1F600}\u{1F600}", "x".repeat(999) + "\u{1F600}"],
  ["line one\r\nSite: evil.test\u2028third", "line one Site: evil.test third"],
  ["\u0000\u001f\u007f\u009f", ""],
  ["caf\u00e9 na\u00efve \u4f60\u597d", "caf\u00e9 na\u00efve \u4f60\u597d"],
  ["a\u00adb\u061cc\u2060d\u206fe", "abcde"],
  ["tab\there", "tab here"],
  ["   lead and trail   ", "lead and trail"],
  ["x".repeat(998) + " \u{1F600} y", "x".repeat(998) + " \u{1F600}"],
  ["x".repeat(999) + " y", "x".repeat(999)],
  [`${"\u200b".repeat(5)}${"x".repeat(1000)}`, "x".repeat(1000)],
  ["a\u0085b\u2029c\u200fd\u202ae\u2066f", "a b cdef"],
  ["   " + "x".repeat(1000), "x".repeat(1000)],
];
let agreed = 0;
for (const [written, line] of WRITTEN) {
  check(tidy(written) === line, `what is written as ${show(written.slice(0, 30))} is made another line here than the model of the broken-site flow made of it (CP3)`);
  agreed += tidy(written) === line ? 1 : 0;
}
check(WRITTEN.length === 22 && new Set(WRITTEN.map(([written]) => written)).size === 22, "the written texts are not the 22 that were recorded");
const siblingPath = join(here, "..", "..", "broken-site.md");
let sibling = "not there: the comparison was left out";
if (existsSync(siblingPath)) {
  const other = readFileSync(siblingPath, "utf8");
  const from = other.indexOf("\n## 14. Every word\n");
  const lines14 = from < 0 ? [] : other.slice(from, other.indexOf("\n## 15. ", from)).split("\n");
  // The words of a row of that table, by the string's name; null where the table has no such row, or has it twice.
  const wordsOf = (id) => {
    const rows = lines14.filter((line) => line.startsWith(`| \`${id}\` | `));
    return rows.length === 1 ? rows[0].split(" | ")[1] : null;
  };
  check(lines14.length > 100 && wordsOf("nothing_of_this_name") === null, "the table of the strings of the broken-site flow was not found in its document");
  for (const [id, words] of BORROWED) check(wordsOf(id) === words, `the string ${id} of the broken-site flow has other words in its document, or is not there`);
  check(wordsOf("line_close_name") === "Close this message" && text("ask_no_name") === "No, close this message", "the name of the button that closes is no longer built like the one of the broken-site flow");
  // The addresses of the two forms, the version and the kind of computer of the drawings, and the limit of what is written: each is in that document as it is here.
  const VALUES = [FORM_ADDRESS, PRIVATE_FORM_ADDRESS, FORM_HOST, VERSION, PLATFORM, `${String(TEXT_LIMIT).replace(/(\d)(\d{3})$/, "$1,$2")} characters`];
  for (const value of VALUES) check(other.includes(value), `${value} is not in the document of the broken-site flow: an address of the forms, the version, the kind of computer or the limit of what is written is another one there`);
  check(VALUES.length === 6 && VALUES[5] === "1,000 characters", "the values that are looked for in the document of the broken-site flow are not the six");
  sibling = `${BORROWED.length} strings, the name of the button that closes and ${VALUES.length} values are in it as they are here`;
}

// ---------- Single cases that a second reader's second pass showed ----------
{
  const one = [{ module: "preck-shell", name: "a::b" }];
  const page = (over = {}) => ({ part: "page", during: "use", windows: ["ordinary"], tabs: ["a"], frames: one, ...over });
  const brow = (over = {}) => ({ part: "browser", during: "use", windows: [], tabs: [], frames: one, ...over });
  // CR6: the name of a step is shown only when it cannot pass for a path or for a fixed line of a report.
  const at = (name) => stepLine({ module: "preck-shell", name, offset: 5 });
  for (const name of ["a::b ", " a::b", "a::b\t", "call_once<[closure@/home/PLANTED/x.rs:12:5]>", "f (components/script/dom/node.rs:1)", "C:\\PLANTED\\x", "a/b", "(outside this browser's own code)", "(preck-shell, at 5)", "(a step of this browser that has no name)", "(anything)", "and 7 more that are not listed", "and 0 more that are not listed", "and 1234 more that are not listed"]) check(at(name) === "(preck-shell, at 5)", `the name ${show(name)} of a step is shown (CR6)`);
  for (const name of ["a::b", "a b", "<T as core::fmt::Debug>::fmt", "x::{{closure}}", "f(int)", "and more", "and 7 more", "and x more that are not listed", "and 7 more that are not listed here", "a (b)", "operator()"]) check(at(name) === name, `the name ${show(name)} of a step is not shown (CR6)`);
  check(same(steps([{ module: "preck-shell", name: "(outside this browser's own code)", offset: 1 }, { module: "ntdll.dll" }, { module: "preck-shell", name: "(outside this browser's own code)", offset: 1 }, { module: "ntdll.dll" }, { module: "kernel32.dll" }]), ["(preck-shell, at 1)", "(outside this browser's own code)", "(preck-shell, at 1)", "(outside this browser's own code)"]), "a step of the browser is joined with a step outside it (CR6)");
  // CR6: a number that a report shows is a whole number from nought up that the program can hold exactly.
  for (const number of [2 ** 53, 1e21, Infinity, -1, 1.5, "5", null, undefined, NaN]) check(stepLine({ module: "preck-shell", name: null, offset: number }) === "(a step of this browser that has no name)" && stepLine({ module: "preck-shell", name: "a::b", file: "components/x.rs", line: number }) === "a::b" && !("where" in makeRecord(page({ place: { file: "components/x.rs", line: number } }), FORM)), `the number ${String(number)} is shown as where a step is, or as a line (CR6)`);
  for (const number of [0, 1, 2 ** 53 - 1]) check(stepLine({ module: "preck-shell", name: null, offset: number }) === `(preck-shell, at ${number})` && stepLine({ module: "preck-shell", name: "a::b", file: "components/x.rs", line: number }) === `a::b (components/x.rs:${number})` && same(makeRecord(page({ place: { file: "components/x.rs", line: number } }), FORM).where, { file: "components/x.rs", line: number }), `the number ${number} is not shown as where a step is, or as a line (CR6)`);
  // CR1, CV2: which crash leaves a crash record.
  check(throws(() => makeRecord({ part: "window", during: "use" }, NOWHERE)) && throws(() => makeRecord({ part: "window", during: "use" }, FORM)) && throws(() => makeRecord({ during: "use" }, null)), "a part that the model does not have is taken, where the build cannot ask");
  check(makeRecord(page({ started: false }), FORM) === null && makeRecord(page({ started: false, frames: null }), FORM) === null, "a part that could not be started leaves a crash record when a trace is there (CR1)");
  for (const started of [true, undefined, null, 0, "no"]) check(makeRecord(page({ started }), FORM) !== null, `a part of which "started" is ${show(started)} leaves no crash record (CR1)`);
  check(makeRecord(brow({ started: false }), FORM)?.part === "browser", "\"could not be started\" is said of the browser itself, and it leaves no crash record (CR1)");
  check(crash(newBrowser(FORM, { a: "ordinary", p: "private" }), brow({ tabs: ["p"] })).profile?.part === "browser" && crash(newBrowser(FORM, { p: "private" }), brow({ tabs: ["p", "a"] })).profile?.part === "browser", "a crash of the browser itself leaves no crash record when it is given a tab of a private window (CR8)");
  // CR2: a place without a file, or without a line, is no place.
  for (const place of [{ line: 4 }, { file: null, line: 4 }, { file: "", line: 4 }, { file: "/home/x/notes.rs", line: 4 }, { file: "components/x.rs" }, {}, "components/x.rs"]) check(!("where" in makeRecord(page({ place }), FORM)), `the place ${show(place)} is recorded (CR2)`);
  // CR6: the number of the rest counts lines, not steps of the trace; a report lists sixty lines whatever record it is given.
  const joined = [...Array.from({ length: 61 }, (_, index) => ({ module: "preck-shell", name: `a::b_${index}` })), { module: "ntdll.dll" }, { module: "kernel32.dll" }];
  const madeJoined = makeRecord(page({ frames: joined }), FORM);
  check(madeJoined.steps.length === 60 && madeJoined.more === 2 && reportLines(madeJoined).at(-1) === "  and 2 more that are not listed" && reportLines(madeJoined).includes("Steps before it: 62"), "the number of steps that are not listed counts steps of the trace, not lines (CR6)");
  check(reportLines({ part: "page", how: "fault", thread: "script", steps: Array.from({ length: 61 }, (_, index) => `s${index}`), more: 0 }).filter((line) => line.startsWith("  ")).length === 60, "a report lists more than sixty lines of steps when a record holds them (CR6)");
  // CP3: what a person writes.
  check(tidy("a \u200b b") === "a b" && tidy("\u00a0a\u00a0") === "a" && tidy(`${"x".repeat(999)}\u00a0y`).length === 999 && tidy(" \u200b a") === "a", "what is taken out of a description is taken out after the spaces are made one, or only plain spaces are trimmed (CP3)");
  // The browser: what a start, a closed tab and the end of the program do.
  const closed = closeBrowser(newBrowser(FORM, { p: "private" }));
  check(same(start(closed).tabs, { start: { kind: "ordinary", asks: null } }) && same(start(closeBrowser(newBrowser(NOWHERE, { p: "private" }))).tabs, { start: { kind: "ordinary", asks: null } }) && same(Object.keys(start(closeBrowser(newBrowser(FORM))).tabs), ["a"]), "a start with no ordinary tab left opens none, or a start with one opens another (CQ1)");
  check(start(closed, null).mode === "use" && start(closed, {}).mode === "use" && start(closed).mode === "use" && start(closed, { during: "headless" }).mode === "headless" && throws(() => start(closed, { during: "holiday" })), "a start of which nothing is said is not use by a person");
  check(same(Object.keys(closeBrowser(newBrowser(FORM, { a: "ordinary", k: "kiosk", p: "private" })).tabs), ["a", "k"]), "closing the browser closes a tab that is not of a private window, or leaves one that is");
  const seenA = answer(crash(newBrowser(FORM), page()), "a", "see");
  const pageId = Object.keys(seenA.pages)[0];
  check(same(Object.keys(crash(newBrowser(FORM), page()).memory), ["crash-1"]) && same(Object.keys(seenA.pages), ["page-2"]) && seenA.pages[pageId].from === "a" && same(Object.keys(closeTab(seenA, "a").pages), [pageId]), "the first crash of a run is not its first, the page does not know the tab it came from, or closing that tab closes the page (CP1, CP6)");
  const copied = act(seenA, pageId, "copy");
  const formed = act(copied, pageId, "form");
  check(typeof closeBrowser(copied).clipboard === "string" && closeBrowser(formed).sent.length === 1 && closeBrowser(formed).next === 1 && closeBrowser(formed).asked.length === 0, "closing the browser empties the clipboard of the computer or the list of what was sent, or the model's count of crash lines goes on (CR11)");
  check(same(newBrowser().build, { line: true, publicForm: true }) && same(newBrowser().tabs, { a: { kind: "ordinary", asks: null } }) && canAsk(newBrowser().build), "a browser of which nothing is said is not of a build with the crash line and the public form, with one ordinary tab");
  // CV1, CV2: a build without the crash line keeps nothing of a crash, whatever else it has.
  for (const build of [{ publicForm: true }, { line: false, publicForm: true }, { line: 0, publicForm: true }, { line: "", publicForm: true }]) check(!canAsk(build) && same(crash(newBrowser(build), page()), newBrowser(build)) && crash(newBrowser(build), brow()).profile === null && releaseProblems(build).length === 0, `a build ${show(build)} without the crash line keeps something of a crash, or is held back (CV2)`);
  for (const line of [true, 1, "yes", {}]) check(canAsk({ line, publicForm: true }) && releaseProblems({ line }).length === 7 && releaseProblems({ ...READY, line }).length === 0, `a build whose crash line is ${show(line)} is not taken for one that has it (CV1)`);
  // No function changes the state it is given: each gives a new one.
  const running = frozen(structuredClone(act(formed, pageId, "describe", { value: "typed" })));
  const stopped = frozen(structuredClone(crash(running, brow())));
  const stepped = frozen(structuredClone(start(stopped, { during: "step-one-again" })));
  for (const [state, runs] of [[running, [() => crash(running, page()), () => crash(running, brow()), () => answer(running, "a", "no"), () => reload(running), () => closeTab(running, "a"), () => closePage(running, pageId), () => closeBrowser(running), () => act(running, pageId, "describe", { value: "other" }), () => act(running, pageId, "copy"), () => act(running, pageId, "form"), () => act(running, pageId, "private")]], [stopped, [() => start(stopped), () => start(stopped, { during: "first-run" })]], [stepped, [() => finishStep(stepped), () => crash(stepped, page())]]]) {
    const kept = JSON.stringify(state);
    for (const run of runs) {
      let result = null;
      try {
        result = run();
      } catch {
        result = null;
      }
      check(result !== null && result !== state && JSON.stringify(state) === kept, "a function changes the state it is given, or gives the same one back");
    }
  }
  // A tab or a page that the browser does not have is none, whatever it is called.
  for (const name of ["constructor", "toString", "__proto__", "hasOwnProperty", "nobody"]) {
    const base = newBrowser(FORM);
    check(crash(base, page({ tabs: ["a", name] })).tabs.a.asks === "crash-1" && same(crash(base, page({ tabs: [name] })), base) && same(answer(base, name, "no"), base) && same(closeTab(base, name), base) && lineIn(base, name) === null && same(closePage(base, name), base) && throws(() => act(base, name, "copy")) && pageItems(base, name).length === 2, `a tab or a page called ${name}, which the browser does not have, is taken for one`);
  }
  // The acts of the page: each changes what it should, and nothing else.
  const typed = act(seenA, pageId, "describe", { value: "a\nb" });
  const copiedTyped = act(typed, pageId, "copy");
  check(typed.pages[pageId].copied === false && typed.clipboard === undefined && copiedTyped.pages[pageId].description === "a\nb" && copiedTyped.pages[pageId].copied === true && copiedTyped.clipboard === ["A crash of the browser", "What stopped: the part that shows a page", "How it stopped: by itself, at a fault it found", "Description: a b", "Browser: version 1.4.2, windows-x86_64", "Thread: another", "Steps before it: 1", "  a::b"].join("\n"), "writing copies, or copying rewrites what was written (CP2, CP3)");
  for (const what of ["form", "private"]) {
    const after = act(copiedTyped, pageId, what);
    check(after.pages[pageId].copied === true && after.clipboard === copiedTyped.clipboard && after.pages[pageId].description === "a\nb" && same(after.sent, [{ method: "GET", address: what === "form" ? "https://code.example/browser/reports/new" : "https://code.example/browser/security/report", fields: [], body: "" }]) && act(after, pageId, what).sent.length === 2 && same(act(after, pageId, what).sent[0], after.sent[0]), `the act ${what} changes what was written, what was copied or "Copied", or a second press takes the place of the first in what was sent (CW1)`);
  }
  // CP2: "Copied" is said for as long as it is true of the report's text.
  for (const [value, still] of [["a\nb", true], ["a b", true], [" a\u200b b ", true], ["a  b", true], ["a c", false], ["", false], ["a b c", false], ["A b", false]]) check(act(copiedTyped, pageId, "describe", { value }).pages[pageId].copied === still, `after "Copied", writing ${show(value)} over "a b" ${still ? "takes the sentence away" : "leaves the sentence"} (CP2)`);
  check(act(typed, pageId, "describe", { value: "a\nb" }).pages[pageId].copied === false && act(act(copiedTyped, pageId, "describe", { value: "x" }), pageId, "describe", { value: "a b" }).pages[pageId].copied === false, "writing makes \"Copied\" appear, or writing the old words again brings it back");
  // The release check: each reason stands by itself and in the order of the rules.
  check(same(releaseProblems({ ...READY, privateWindows: 0 }), [WHY.privateTested]) && same(releaseProblems({ ...READY, privateWindows: "" }), [WHY.privateTested]) && same(releaseProblems({ ...READY, privateWindows: 0, privateTested: true }), []), "a build of which it is not plainly said that it has no private windows goes out without test CT3 (CR8)");
  const ANY = ["setting", "remembersAnswer", "sendButton"];
  const LINE_REASONS = ["publicForm", "privateForm", "deleterNamed", "engineWordsOnPage", "cleaningTested", "privateTested", "systemImage"].map((key) => WHY[key]);
  for (const [base, first] of [[{}, []], [READY, []], [{ line: true }, LINE_REASONS], [{ ...READY, publicForm: false, systemImage: "asked" }, [WHY.publicForm, WHY.systemImage]]]) for (const mask of [1, 2, 3, 4, 5, 6, 7]) {
    const keys = ANY.filter((_, index) => mask & (1 << index));
    check(same(releaseProblems({ ...base, ...Object.fromEntries(keys.map((key) => [key, true])) }), [...first, ...keys.map((key) => WHY[key])]), `a build ${show(base)} with ${keys.join(" and ")} is not held back for each of them, after what the crash line lacks (CV1)`);
  }
  // Drawings: a field and a line of a report that fill a row exactly stay on one row, and spaces inside a step are kept.
  const opened = (made, description = "") => ({ ...newBrowser(FORM), pages: { x: { record: made, description, copied: false, from: "a" } } });
  const wasLost = { part: "page", how: "lost" };
  const withSteps = (list) => ({ part: "page", how: "fault", thread: "script", steps: list, more: 0 });
  const fieldRows = (drawing) => drawing.split("\n").filter((row) => row.startsWith("|   [ ")).length;
  const rowsWith = (drawing, words) => drawing.split("\n").filter((row) => row.includes(words)).length;
  check(fieldRows(drawPage(opened(wasLost, "w".repeat(70)), "x")) === 1 && fieldRows(drawPage(opened(wasLost, "w".repeat(71)), "x")) === 2 && fieldRows(drawPage(opened(wasLost, ""), "x")) === 1 && fieldRows(drawPage(opened(wasLost, `${"w".repeat(35)} ${"v".repeat(34)}`), "x")) === 1, "a description that fills the field's row exactly is drawn on two rows, or an empty field on none (CP3)");
  const drawnRows = (length) => drawPage(opened(withSteps(["n".repeat(length)])), "x").split("\n").length;
  check(rowsWith(drawPage(opened(withSteps(["n".repeat(70)])), "x"), "n".repeat(70)) === 1 && drawnRows(70) === drawnRows(1) && drawnRows(71) === drawnRows(1) + 1 && drawnRows(140) === drawnRows(1) + 1 && drawnRows(141) === drawnRows(1) + 2 && drawPage(opened(withSteps(["a  b"])), "x").includes("|   :   a  b "), "a line of a report that fills its row exactly is drawn on two rows, or two spaces in a step become one (CP2)");
  // Keys: a key after a button was pressed, and a key that the model does not have, are refused wherever focus is.
  check(throws(() => press("line", ["F6", "Enter", "Escape"])) && throws(() => press("line", ["F6", "Tab", "Enter", "F6"])) && throws(() => press("line", ["Left"])) && throws(() => press("line", ["F6", "Left"])) && throws(() => press("page", ["Left"], seenA, pageId)) && throws(() => press("page", ["Tab", "Tab", "Enter", "Escape"], seenA, pageId)), "a key after a button was pressed is taken, or a key that the model does not have (CK6)");
  // The tables: which name stands for which button, and no row that sends has a note that the table would not print.
  check(same(SPOKEN.map((row) => row.also ?? null), [null, null, ["ask_no"], null, null, null, null, null, null, null, null]) && ACTS.filter((row) => row.sends && row.sends !== "as ever").every((row) => !("note" in row)) && ACTS.filter((row) => row.sends && row.sends !== "as ever").length === 2, "a button of the table for a screen reader stands for another as well, or an act that sends has a note that the table does not print");
}

// ---------- Check ----------

const beforeCheck = printed;
section("Check");
say(`${STRINGS.length} strings of this document's own and ${BORROWED.length} taken from the broken-site flow; ${PATHS.length} paths, and ${PATHS_MADE} more that were put together from their pieces; ${THREAD_ROWS.length} names of threads; ${CRASHES.length} crashes worked; ${reports} reports and records built with planted words, the shortest of ${shortest} lines and the longest of ${longest}; ${RUNS.length} runs of crash lines, ${OWED_RUNS} more that were put together for a step of the first-run screen that is owed, and ${walked} steps walked in runs of up to four events from five states in two kinds of build; ${ACTS.length} acts; ${BUILD_ROWS.length} builds; ${KEYS.length} runs of keys; ${SPOKEN.length} rows for a screen reader.`);
say(`The broken-site flow: ${agreed} of ${WRITTEN.length} written texts are made the line that its model made of them. Its document: ${sibling}.`);

// The last check: what was printed above is what expected.txt holds.
const expectedPath = join(here, "expected.txt");
if (!record) {
  const expected = existsSync(expectedPath) ? readFileSync(expectedPath, "utf8").split("\n== Check ==\n")[0] : null;
  if (expected === null) problems.push("expected.txt is not there");
  else if (expected.trimEnd() !== beforeCheck.trimEnd()) {
    const [was, is] = [expected.trimEnd().split("\n"), beforeCheck.trimEnd().split("\n")];
    const at = is.findIndex((line, index) => line !== was[index]);
    problems.push(`the output is not what expected.txt holds; the first difference is in line ${(at < 0 ? is.length : at) + 1}`);
  }
}

if (problems.length === 0) {
  say("All checks passed.");
} else {
  const shown = [...new Set(problems)];
  for (const problem of shown.slice(0, 40)) say(`PROBLEM: ${problem}`);
  if (shown.length > 40) say(`... and ${shown.length - 40} more problems of ${problems.length} in all.`);
  process.exitCode = 1;
}
if (record) writeFileSync(expectedPath, printed);
