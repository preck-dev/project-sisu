// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Works the examples of ../../first-run.md through model.mjs and prints them
// as the drawings and tables of that document. Run it as README.md says, and
// compare with expected.txt.

import {
  CONTROL_NAME,
  LEGAL,
  MODES,
  MODE_NAME,
  SAME,
  SETTINGS,
  STRINGS,
  STRING_USE,
  againView,
  atClose,
  begin,
  changed,
  controls,
  effective,
  firstStart,
  press,
  run,
  secondStart,
  switchMode,
} from "./model.mjs";

const row = (cells) => `| ${cells.join(" | ")} |`;
const code = (text) => `\`${text}\``;
const section = (name) => console.log(`\n== ${name} ==`);
const problems = [];
const check = (ok, what) => {
  if (!ok) problems.push(what);
};

// ---------- Drawings ----------

const WIDTH = 74;
// The room that the short notice takes (FN1), as a number and as the word the screen's placeholder uses.
const NOTICE_LINES = 9;
const NOTICE_WORD = ["", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten"][NOTICE_LINES];
check(STRINGS.s1_privacy_short.includes(`about ${NOTICE_WORD} lines`), "the placeholder of the short notice does not name the room that the drawing of section 5.1 leaves");

function wrap(text, width) {
  const lines = [];
  let line = "";
  for (const word of text.split(" ")) {
    if (line && (line + " " + word).length > width) {
      lines.push(line);
      line = word;
    } else {
      line = line ? `${line} ${word}` : word;
    }
  }
  if (line) lines.push(line);
  return lines;
}

const pad = (text) => `| ${text.padEnd(WIDTH)} |`;
const edge = `+${"-".repeat(WIDTH + 2)}+`;
const para = (text, indent = 0) => wrap(text, WIDTH - indent).map((line) => pad(" ".repeat(indent) + line));
const ends = (left, right) => pad(left + " ".repeat(WIDTH - left.length - right.length) + right);
const button = (id) => `[ ${STRINGS[id]} ]`;
const step = (n) => STRINGS.step.replace("{n}", n).replace("{total}", 2);
const box = (lines) => [edge, ...lines.flat(), edge].join("\n");

// Section 5.1: the short notice takes about nine lines at this width (eight before issue #233). The
// placeholder is shorter, so the drawing leaves the room and says so.
function withRoom(lines, total, note) {
  const out = [...lines];
  const middle = lines.length + Math.floor((total - lines.length) / 2);
  while (out.length < total) {
    const dot = "  .";
    out.push(pad(out.length === middle ? dot + " ".repeat(WIDTH - dot.length - note.length - 2) + note : dot));
  }
  return out;
}

section("Section 5.1: step 1");
console.log(
  box([
    ends(STRINGS.s1_heading, step(1)),
    pad(""),
    pad(STRINGS.s1_privacy_heading),
    withRoom(para(STRINGS.s1_privacy_short, 2), NOTICE_LINES, `(room for about ${NOTICE_WORD} lines in all)`),
    pad(`  ${button("s1_read_privacy")}`),
    pad(""),
    pad(STRINGS.s1_terms_heading),
    para(STRINGS.s1_terms_short, 2),
    pad(`  ${button("s1_read_terms")}`),
    pad(""),
    para(STRINGS.s1_accept_meaning),
    pad(""),
    para(STRINGS.quit_note),
    pad(""),
    ends(button("quit"), button("accept")),
  ]),
);

// FR11. The identifiers, the date and the line in square brackets are made up.
section("Section 5.5: step 1, shown again");
console.log(
  box([
    pad(STRINGS[againView({ terms: true, privacy: false }).heading]),
    pad(""),
    pad(STRINGS.again_what),
    para(`${STRINGS.s1_terms_heading}: [the line that says what changed, which comes with terms-0002 in the list of versions]`, 2),
    pad(""),
    pad(STRINGS.s1_privacy_heading),
    pad("  ... the short notice and its button, as in section 5.1 ..."),
    pad(""),
    pad(STRINGS.s1_terms_heading),
    pad("  ... the lines about the terms and their button, as in section 5.1 ..."),
    pad(""),
    para(STRINGS.s1_accept_meaning),
    pad(""),
    para(STRINGS.quit_note_again),
    pad(""),
    ends(button("quit"), button("accept")),
  ]),
);

section("Section 5.5: the three cases");
console.log(row(["What changed", "Heading, and title of the window", `Under "${STRINGS.again_what}"`, "The sentence on what accepting means", "Buttons"]));
console.log(row(["---", "---", "---", "---", "---"]));
for (const [what, again, lines] of [
  ["The terms", { terms: true, privacy: false }, "One line for each version of the terms that matters"],
  ["Only the privacy notice", { terms: false, privacy: true }, "One line for each version of the notice that matters"],
  ["Both", { terms: true, privacy: true }, "The lines of both, those of the terms first"],
]) {
  const view = againView(again);
  console.log(row([what, `"${STRINGS[view.heading]}"`, lines, view.accepts ? "shown" : "left out", `"${STRINGS.quit}", "${STRINGS[view.button]}"`]));
}
check(againView({ terms: false, privacy: true }).button === "continue" && !againView({ terms: false, privacy: true }).accepts, "a changed notice alone has something to accept");

section("Section 5.3: a full text");
console.log(
  box([
    pad(STRINGS.full_terms_heading),
    pad(STRINGS.full_version.replace("{id}", "terms-0001")),
    pad(""),
    para(STRINGS.full_terms_text, 2),
    pad("  ."),
    pad("  .                                              (the text scrolls here)"),
    pad("  ."),
    pad(""),
    para(STRINGS.full_address.replace("{address}", "https://example.org/terms/terms-0001")),
    pad(""),
    ends(button("back"), button("copy_address")),
  ]),
);

section("Section 6.1: step 2");
console.log(
  box([
    ends(STRINGS.s2_heading, step(2)),
    para(STRINGS.s2_intro),
    pad(""),
    pad(`( ) ${STRINGS.mode_uf}`),
    para(`${STRINGS.uf_1} ${STRINGS.uf_2} ${STRINGS.uf_3}`, 4),
    pad(""),
    pad(`( ) ${STRINGS.mode_pf}`),
    para(`${STRINGS.pf_1} ${STRINGS.pf_2} ${STRINGS.pf_3}`, 4),
    para(STRINGS.pf_warning, 4),
    pad(""),
    pad(button("compare")),
    pad(""),
    para(STRINGS.quit_note),
    pad(""),
    ends(`${button("quit")}  ${button("back")}`, button("start")),
  ]),
);

section("Section 6.4: the comparison");
console.log(row([STRINGS.cmp_col_what, STRINGS.mode_uf, STRINGS.mode_pf]));
console.log(row(["---", "---", "---"]));
console.log(row([STRINGS.cmp_embedded, STRINGS.cmp_embedded_uf, STRINGS.cmp_embedded_pf]));
console.log(row([STRINGS.cmp_close, STRINGS.cmp_close_uf, STRINGS.cmp_close_pf]));
console.log(row([STRINGS.cmp_http, STRINGS.cmp_http_uf, STRINGS.cmp_http_pf]));
console.log(row([STRINGS.cmp_blocking, STRINGS.cmp_blocking_both, STRINGS.cmp_blocking_both]));
console.log(row([STRINGS.cmp_makers, STRINGS.cmp_makers_both, STRINGS.cmp_makers_both]));

// ---------- Section 3.3: when the screen is shown ----------

const shipped = { terms_id: "terms-0001", privacy_id: "privacy-0001" };
const answered = { account: "ana", mode: "privacy-first", ...shipped };
const first = { ...shipped, on: "2026-12-10", asked_by: "browser" };
const done = { done: true, mode: "user-friendly", entries: [first] };
// FR11: later versions of the texts, made up. `matters` is set by those who
// write a version, not by the program.
const newer = { terms_id: "terms-0002", privacy_id: "privacy-0001" };
const v = (id, matters = false) => ({ id, matters });
const termsChanged = { terms: [v("terms-0001"), v("terms-0002", true)], privacy: [v("privacy-0001")] };
const noticeChanged = { terms: [v("terms-0001")], privacy: [v("privacy-0001"), v("privacy-0002", true)] };
const wordingOnly = { terms: [v("terms-0001"), v("terms-0002")], privacy: [v("privacy-0001"), v("privacy-0002")] };
const twoUpdates = { terms: [v("terms-0001"), v("terms-0002", true), v("terms-0003")], privacy: [v("privacy-0001")] };
const bothChanged = { terms: [v("terms-0001"), v("terms-0002", true)], privacy: [v("privacy-0001"), v("privacy-0002", true)] };
const carried = (versions) => ({ versions, shipped: { terms_id: versions.terms.at(-1).id, privacy_id: versions.privacy.at(-1).id } });
const acceptedAgain = { ...done, entries: [first, { ...newer, on: "2027-03-01", asked_by: "browser" }] };
const fromLater = { ...done, entries: [{ terms_id: "terms-0003", privacy_id: "privacy-0001", on: "2026-12-10", asked_by: "browser" }] };
const starts = [
  ["A zip, or a Linux package: there is no installer", {}],
  ["The Windows installer, run with its screens; the same account starts the browser", { handover: answered }],
  ["The Windows installer, run without its screens (a silent install)", {}],
  ["The installer asked Ana; Ben, who has another account on the computer, starts the browser", { account: "ben", handover: answered }],
  ["The installer asked, and the browser was replaced by a newer one before its first start, with newer terms that are a change that matters", { handover: answered, ...carried(termsChanged) }],
  ["The installer's hand-over holds the texts and no mode", { handover: { account: "ana", ...shipped } }],
  ["The installer's hand-over cannot be read", { handover: { account: "ana" } }],
  ["The person quit at step 1 last time", {}, "Quitting wrote nothing (FR5)"],
  ["The person pressed \"Accept and continue\" last time and quit at step 2", {}, "Quitting wrote nothing, the acceptance included (FR5)"],
  ["The screen was finished on an earlier start", { record: done }],
  ["The person deleted the profile folder", {}, "The record went with the folder (FR1)"],
  ["The window's self-check (`--check`), in its throwaway profile", { selfCheck: true }],
  ["The screen was finished; an update brought new terms, marked as a change that matters", { record: done, ...carried(termsChanged) }],
  ["The screen was finished; an update brought a new privacy notice, marked as a change that matters; the terms are the same", { record: done, ...carried(noticeChanged) }],
  ["The screen was finished; an update brought new versions of both texts in which only the wording was corrected", { record: done, ...carried(wordingOnly) }],
  ["The screen was finished; two updates were installed before the next start, the first with a change to the terms that matters, the second with a correction of their wording", { record: done, ...carried(twoUpdates) }],
  ["The person quit at step 1 shown again last time", { record: done, ...carried(termsChanged) }, "Quitting wrote nothing: the record is as it was (FR11)"],
  ["Step 1 shown again was finished on an earlier start", { record: acceptedAgain, ...carried(termsChanged) }, "The record names the texts this browser carries (FR11)"],
  ["An older browser was put back over a newer one: the record names terms that it does not know", { record: fromLater, ...carried(termsChanged) }],
  ["The screen was finished; an update brought new terms and a new privacy notice, both marked as changes that matter", { record: done, ...carried(bothChanged) }],
  ["The installer asked, and the browser was replaced by a newer one before its first start, with texts in which only the wording was corrected", { handover: answered, ...carried(wordingOnly) }, "The texts handed over differ from this browser's only in wording (FI4)"],
];
const stepName = { terms: "step 1", mode: "step 2" };
const shownAgain = (again) => `step 1 again, with ${CONTROL_NAME[againView(again).button]}`;

section("Section 3.3: when the screen is shown");
console.log(row(["#", "The start", "The screen shows", "Then the welcome page", "Why"]));
console.log(row(["---", "---", "---", "---", "---"]));
starts.forEach(([what, given, why], index) => {
  const result = firstStart({ shipped, ...given });
  const shows = result.steps.length === 0 ? "nothing" : result.again ? shownAgain(result.again) : result.steps.map((s) => stepName[s]).join(" and ");
  console.log(row([index + 1, what, shows, result.welcome ? "yes" : "no", why ?? result.why]));
});
check(firstStart({ shipped, handover: answered }).steps.length === 0, "a full hand-over still shows a step");
check(firstStart({ shipped }).steps.join() === "terms,mode", "no hand-over does not show both steps");
check(firstStart({ record: done, ...carried(wordingOnly) }).steps.length === 0, "a correction of wording shows a screen");
check(firstStart({ record: done, ...carried(noticeChanged) }).again.terms === false, "a changed notice asks for the terms to be accepted again");
check(firstStart({ record: done, ...carried(termsChanged) }).welcome === false, "step 1 shown again leads to the welcome page");
check(firstStart({ handover: answered, ...carried(wordingOnly) }).steps.length === 0, "a hand-over that is behind only by a correction of wording shows a step");
check(firstStart({ handover: answered, ...carried(termsChanged) }).steps.join() === "terms", "a hand-over with older terms that matter does not show step 1");

// ---------- Section 7: what each mode sets ----------

section("Section 7.1: what each mode sets");
console.log(row(["Setting", "What it decides", MODE_NAME[MODES[0]], MODE_NAME[MODES[1]], `Leaves the computer in ${MODE_NAME[MODES[0]]}`, `Leaves the computer in ${MODE_NAME[MODES[1]]}`]));
console.log(row(["---", "---", "---", "---", "---", "---"]));
for (const s of SETTINGS) {
  const cell = (mode) => `**${s.values[mode]}**: ${s.means[mode]}`;
  console.log(row([code(s.key) + (s.reserved ? " (reserved, FP6)" : ""), s.what, cell(MODES[0]), cell(MODES[1]), s.leaves[MODES[0]], s.leaves[MODES[1]]]));
}

section("Section 7.2: the same in both modes");
console.log(row(["Setting", "In both modes", "What leaves the computer", "Specified in"]));
console.log(row(["---", "---", "---", "---"]));
for (const line of SAME) console.log(row(line));

section("Section 6.3: each sentence and its setting");
console.log(row(["Setting", `Sentence of ${MODE_NAME[MODES[0]]}`, `Sentence of ${MODE_NAME[MODES[1]]}`]));
console.log(row(["---", "---", "---"]));
const usedSentences = [];
for (const s of SETTINGS) {
  const cell = (mode) => (s.sentence[mode] ? STRINGS[s.sentence[mode]] : "none, until there is a protection to describe (FP6)");
  console.log(row([code(s.key), cell(MODES[0]), cell(MODES[1])]));
  for (const mode of MODES) if (s.sentence[mode]) usedSentences.push(s.sentence[mode]);
  check(s.reserved || MODES.every((mode) => s.sentence[mode]), `${s.key} has no sentence in a description`);
}
check(usedSentences.sort().join() === ["pf_1", "pf_2", "pf_3", "uf_1", "uf_2", "uf_3"].join(), "a sentence of a description states no setting, or two");

// ---------- Section 8: switching and closing ----------

const ownOff = { "site_data.clear_on_close": "off" };
const ownHttps = { "connections.https_only": "on" };
const switches = [
  ["User-friendly, nothing changed by hand", { mode: "user-friendly" }, "privacy-first"],
  ["Privacy first, nothing changed by hand", { mode: "privacy-first" }, "user-friendly"],
  ["Privacy first, with deleting at close turned off by hand", { mode: "privacy-first", own: ownOff }, "user-friendly"],
  ["User-friendly, with `connections.https_only` turned on by hand", { mode: "user-friendly", own: ownHttps }, "privacy-first"],
  ["User-friendly, with `connections.https_only` turned on by hand and put back since", { mode: "user-friendly", own: { "connections.https_only": "off" } }, "privacy-first"],
];

section("Section 8.3: switching, worked");
console.log(row(["#", "Before", "Switched to", "Asks first", "Deleted at the switch", "Pages reloaded", "Settings afterwards", "At the next close"]));
console.log(row(["---", "---", "---", "---", "---", "---", "---", "---"]));
switches.forEach(([what, before, to], index) => {
  const result = switchMode(before, to);
  const values = SETTINGS.filter((s) => !s.reserved).map((s) => `${code(s.key)} ${result.values[s.key]}`).join(", ");
  const close = result.values["site_data.clear_on_close"] === "on" ? "Cookies and site data of every site not on the list to keep are deleted" : "Nothing is deleted";
  console.log(row([index + 1, what, MODE_NAME[to], result.asks ? `yes: ${result.reasons.join(", and ")}` : "no", result.deletedNow, result.reloaded, values, close]));
  check(changed(result.after.mode, result.after.own).length === 0, "a switch left a setting away from the mode's value");
});

const data = [
  { site: "example.org", what: "a sign-in" },
  { site: "example.net", what: "a basket" },
  { site: "tracker.example", inside: "example.org", what: "an identifier, set while shown inside example.org" },
];
const closes = [
  ["User-friendly", { mode: "user-friendly" }],
  ["Privacy first, nothing on the list of sites to keep", { mode: "privacy-first" }],
  ["Privacy first, `example.org` on the list", { mode: "privacy-first", keep: ["example.org"] }],
  ["Privacy first, with deleting at close turned off by hand", { mode: "privacy-first", own: ownOff }],
  ["User-friendly, switched to Privacy first an hour ago, `example.net` on the list", { mode: "privacy-first", keep: ["example.net"] }],
];

section("Section 8.4: closing, worked");
console.log(row(["#", "The browser is in", ...data.map((d) => `${code(d.site)}: ${d.what}`)]));
console.log(row(["---", "---", ...data.map(() => "---")]));
closes.forEach(([what, settings], index) => {
  const result = atClose(settings, data);
  console.log(row([index + 1, what, ...result.map((r) => (r.deleted ? "deleted" : "kept"))]));
});
check(atClose({ mode: "privacy-first", keep: ["example.org"] }, data)[2].deleted, "the list kept an embedded site's data");

// ---------- Section 10: keyboard ----------

const fresh = (extra = {}) => begin({ shipped, today: "2026-12-10", ...extra });
const VIEW_NAME = { step1: "Step 1", privacy: "The full privacy notice", terms: "The full terms", step2: "Step 2", compare: "The comparison" };
// FR11: step 1 shown again, in a profile whose record is `done`.
const againTerms = { steps: ["terms"], again: { terms: true, privacy: false }, record: done, shipped: newer, today: "2027-03-01" };
const againNotice = { steps: ["terms"], again: { terms: false, privacy: true }, record: done, shipped: { terms_id: "terms-0001", privacy_id: "privacy-0002" }, today: "2027-03-01" };
const views = [
  ["step1", fresh()],
  ["privacy", run(fresh(), ["Tab", "Enter"])],
  ["terms", run(fresh(), ["Tab", "Tab", "Enter"])],
  ["step2", run(fresh(), ["Tab", "Tab", "Tab", "Tab", "Enter"])],
  ["compare", run(fresh(), ["Tab", "Tab", "Tab", "Tab", "Enter", "Tab", "Tab", "Enter"])],
  ["step1", fresh(againTerms), "Step 1, shown again because the terms changed"],
  ["step1", fresh(againNotice), "Step 1, shown again because only the privacy notice changed"],
];
// FR11: a changed notice is shown and not accepted; changed terms are accepted.
check(controls(fresh(againNotice)).includes("continue") && !controls(fresh(againNotice)).includes("accept"), "a changed notice alone offers \"Accept and continue\"");
check(controls(fresh(againTerms)).includes("accept") && !controls(fresh(againTerms)).includes("continue"), "changed terms offer \"Continue\"");
check(!controls(fresh()).includes("continue"), "the first run offers \"Continue\"");

section("Section 10.2: focus order");
console.log(row(["View", "Focus when it opens", "Tab goes to, in this order", "Then", "Escape"]));
console.log(row(["---", "---", "---", "---", "---"]));
for (const [view, state, name] of views) {
  check(state.view === view, `the keys did not reach ${view}`);
  const order = [];
  let s = state;
  for (let i = 0; i < controls(state).length; i += 1) {
    s = press(s, "Tab");
    order.push(CONTROL_NAME[s.focus]);
  }
  const again = press(s, "Tab");
  check(again.focus === controls(state)[0], `Tab does not come round in ${view}`);
  check(order.join() === controls(state).map((c) => CONTROL_NAME[c]).join(), `Tab order is not the order on screen in ${view}`);
  let back = state;
  const reverse = [];
  for (let i = 0; i < controls(state).length; i += 1) {
    back = press(back, "Shift+Tab");
    reverse.push(CONTROL_NAME[back.focus]);
  }
  check(reverse.reverse().join() === order.join(), `Shift+Tab is not Tab backwards in ${view}`);
  const escaped = press(state, "Escape");
  const escape = escaped.view === state.view ? "does nothing" : `back to ${VIEW_NAME[escaped.view].toLowerCase()}, with focus on ${CONTROL_NAME[escaped.focus]}`;
  console.log(row([name ?? VIEW_NAME[view], CONTROL_NAME[state.focus], order.join(", "), `${order[0]} again`, escape]));
}

const toStep2 = ["Tab", "Tab", "Tab", "Tab", "Enter"];
const runs = [
  ["Presses Enter as soon as the screen opens", ["Enter"], {}, "step1"],
  ["Presses Escape at step 1", ["Escape"], {}, "step1"],
  ["Quits at step 1", ["Tab", "Tab", "Tab", "Enter"], {}, "quit"],
  ["Closes the window at step 1", ["Close"], {}, "quit"],
  ["Reads the full terms, comes back with Escape, quits", ["Tab", "Tab", "Enter", "Tab", "Escape", "Tab", "Enter"], {}, "quit"],
  ["Accepts, then quits at step 2", [...toStep2, "Tab", "Tab", "Tab", "Enter"], {}, "quit"],
  ["Accepts, chooses Privacy first, then closes the window", [...toStep2, "Tab", "Down", "Close"], {}, "quit"],
  ["Accepts, and presses \"Start browsing\" with nothing chosen", [...toStep2, "Shift+Tab", "Enter"], {}, "step2"],
  ["Accepts, chooses User-friendly with Space, starts", [...toStep2, "Tab", "Space", "Tab", "Tab", "Tab", "Tab", "Enter"], {}, "done"],
  ["Accepts, chooses Privacy first with the Down key, starts", [...toStep2, "Tab", "Down", "Shift+Tab", "Enter"], {}, "done"],
  ["Accepts, chooses Privacy first, goes back to step 1, accepts again, starts", [...toStep2, "Tab", "Down", "Tab", "Tab", "Tab", "Enter", ...toStep2, "Shift+Tab", "Enter"], {}, "done"],
  ["Was started with an address, and finishes", [...toStep2, "Tab", "Space", "Shift+Tab", "Enter"], { address: "https://example.org/guide/start" }, "done"],
  ["Was started with an address, and quits", ["Tab", "Tab", "Tab", "Enter"], { address: "https://example.org/guide/start" }, "quit"],
  ["The installer asked for the mode only; accepts", ["Tab", "Tab", "Tab", "Tab", "Enter"], { steps: ["terms"], mode: "privacy-first" }, "done"],
  ["Step 1 is shown again because the terms changed; accepts", ["Tab", "Tab", "Tab", "Tab", "Enter"], againTerms, "done"],
  ["Step 1 is shown again because the terms changed; quits", ["Tab", "Tab", "Tab", "Enter"], againTerms, "quit"],
  ["Step 1 is shown again because only the privacy notice changed; continues", ["Tab", "Tab", "Tab", "Tab", "Enter"], againNotice, "done"],
  ["Step 1 is shown again, and the browser was started with an address; closes the window", ["Close"], { ...againTerms, address: "https://example.org/guide/start" }, "quit"],
];
// FR9: what an entry of the record says.
const entryText = (entry) => `${entry.terms_id ? `accepted ${entry.terms_id}, ` : ""}shown ${entry.privacy_id}, ${entry.on}`;
const END = { quit: "The program has ended", done: "The browser's window is open", step1: "Still on step 1", step2: "Still on step 2" };

section("Section 10.3: the screen from the keyboard, worked");
console.log(row(["#", "The person", "Keys", "Ends", "Written to the profile", "Sent", "Opened"]));
console.log(row(["---", "---", "---", "---", "---", "---", "---"]));
runs.forEach(([what, keys, extra, expected], index) => {
  const state = run(fresh(extra), keys);
  check(state.view === expected, `run ${index + 1} ended on ${state.view}, not on ${expected}`);
  const before = extra.record ?? null;
  let written = "nothing";
  if (state.view === "done" && state.record !== before) {
    written = before ? `one more entry in the record: ${entryText(state.record.entries.at(-1))}` : `the record: mode ${state.record.mode}; ${entryText(state.record.entries[0])}`;
    // FR11: everything but the new, last entry is as it was.
    check(!before || JSON.stringify({ ...state.record, entries: state.record.entries.slice(0, -1) }) === JSON.stringify(before), `run ${index + 1} changed more of the record than one entry`);
  }
  const opened = state.opened ? state.opened.map((o) => (o.startsWith("http") ? code(o) : o)).join(", then ") : "nothing";
  let end = END[state.view] ?? state.view;
  if (state.message) end += `; the message "${state.message}"; focus on ${CONTROL_NAME[state.focus]}`;
  console.log(row([index + 1, what, keys.join(", "), end, written, state.sent.length === 0 ? "nothing" : state.sent.join(", "), opened]));
  check(state.sent.length === 0, `run ${index + 1} sent something`);
  check(state.view === "done" || state.record === before, `run ${index + 1} wrote before the end`);
  check(state.view !== "done" || state.record !== before, `run ${index + 1} reached the end and wrote nothing`);
  check(state.view !== "done" || MODES.includes(state.record.mode), `run ${index + 1} ended without a mode`);
  check(state.view !== "quit" || state.held === null, `run ${index + 1} kept the address after quitting`);
});

// FR12: second starts while the screen is open. Not a table of the document.
const startedWith = "https://example.org/";
const later = ["https://example.org/a", "https://example.net/b"];
const called = later.reduce(secondStart, fresh({ address: startedWith }));
const finished = run(called, runs[11][1]);
check(finished.view === "done" && finished.opened.join() === ["the welcome page", startedWith, ...later].join(), "the addresses of second starts are not opened after the screen, in their order");
check(called.sent.length === 0 && called.record === null, "a second start sent or wrote something");
check(run(called, ["Close"]).later.length === 0, "quitting kept the address of a second start");
const many = Array.from({ length: 25 }, (_, n) => `https://example.org/${n}`).reduce(secondStart, fresh());
check(many.later.length === 20 && many.later[19] === "https://example.org/19", "not the first 20 addresses of second starts are kept");

// ---------- Section 12: every word ----------

section("Section 12: every word of the screen");
console.log(row(["Name", "Text", "Where"]));
console.log(row(["---", "---", "---"]));
for (const [key, text] of Object.entries(STRINGS)) console.log(row([code(key), text, STRING_USE[key]]));

// ---------- Check ----------

const all = Object.values(STRINGS).join("\n");
check(Object.keys(STRINGS).join() === Object.keys(STRING_USE).join(), "a string has no place, or a place no string");
check(!/donat/i.test(all), "a string mentions donations");
// FX3: no string holds the name of the product or of the project. The
// company's name may stand in the strings that are legal wording, and nowhere else.
check(!/sisu|mettle|servo/i.test(all), "a string holds the name of the product or the project");
for (const [key, text] of Object.entries(STRINGS)) {
  check(LEGAL.includes(key) || !/preck/i.test(text), `${key}: a string that is not legal wording holds the company's name`);
  check(LEGAL.includes(key) === text.includes("PLACEHOLDER"), `${key}: legal wording and the placeholder mark do not agree`);
}
const words = (keys) => keys.map((k) => STRINGS[k]).join(" ").split(/\s+/).length;
const sentences = ["uf_1", "uf_2", "uf_3", "pf_1", "pf_2", "pf_3", "pf_warning", "quit_note", "no_choice", "quit_note_again"].flatMap((k) => STRINGS[k].split(/(?<=\.) /));
const longest = Math.max(...sentences.map((sentence) => sentence.split(/\s+/).length));
check(longest <= 25, "a sentence of a description is longer than 25 words");
// Section 6.4 and FX5, after the specification of own requests (#218): the last
// row of the comparison claims what the sentence above the choices claims, in
// the same words. A row without "about you" would claim that nothing is sent.
const claim = "about you to the makers of this browser";
check(STRINGS.s2_intro.includes(claim) && STRINGS.cmp_makers.includes(claim), "the comparison's row about the makers does not have the words of the sentence above the choices");

section("Check");
console.log(
  `${Object.keys(STRINGS).length} strings, ${LEGAL.length} of them placeholders; ` +
    `${MODE_NAME[MODES[0]]}: ${words(["uf_1", "uf_2", "uf_3"])} words, ${MODE_NAME[MODES[1]]}: ${words(["pf_1", "pf_2", "pf_3", "pf_warning"])} words, longest sentence ${longest} words; ` +
    `${SETTINGS.length} settings set by a mode, for ${SETTINGS.filter((s) => !s.built).length} of which the engine cannot carry out both values today; ` +
    `${starts.length} starts, ${runs.length} runs, ${switches.length} switches, ${closes.length} closes; ` +
    `effective values with nothing changed: ${MODES.map((m) => Object.values(effective(m)).join("/")).join(" and ")}`,
);
console.log(problems.length === 0 ? "model checks: all passed" : `MODEL PROBLEMS: ${problems.join("; ")}`);
if (problems.length > 0) process.exitCode = 1;
