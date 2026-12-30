// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// The pages of the browser's own, the first-run screen, a narrow window,
// the order of the keyboard, and the two layouts that were set aside:
// sketches 7 to 14. Every word that a sketch shows is taken from the
// specification that the index page names for it; numbers, names of files
// and names of sites are made up to show the layout.

import { drawWindow, GREY, Sketch, widthOf, wrap } from "./kit.mjs";

const OWN_PAGE = { site: "page", star: "grey", reload: false };

// A circle that is filled when its choice is the chosen one.
function radio(s, x, y, chosen) {
  s.circle(x, y, 7, { fill: GREY.paper });
  if (chosen) s.circle(x, y, 3.5, { fill: GREY.ink });
}

// A list that opens when pressed: its value, and a small mark that it opens. Right-aligned.
function choice(s, right, y, words) {
  const w = Math.ceil(widthOf(words, 13) + 40);
  s.rect(right - w, y, w, 28, { fill: GREY.paper, stroke: GREY.line, rx: 4 });
  s.text(right - w + 11, y + 19, words, { size: 13 });
  s.path(`M ${right - 20} ${y + 12} L ${right - 15} ${y + 17} L ${right - 10} ${y + 12}`, { sw: 1.4 });
  return w;
}

// A box for words that are not written yet.
function placeholder(s, x, y, w, h, words) {
  s.rect(x, y, w, h, { fill: GREY.page, stroke: GREY.line, dash: "5 4", rx: 4 });
  s.lines(x + 10, y + 19, wrap(words, w - 24, 12), { size: 12, gap: 16, fill: GREY.dim });
}

// A window with the system's title bar and nothing else of the browser's.
function plainWindow(s, x, y, w, h, title) {
  s.rect(x, y, w, h, { fill: GREY.paper, stroke: GREY.ink, sw: 1.4 });
  s.rect(x, y, w, 28, { fill: GREY.paper, stroke: GREY.soft });
  s.text(x + 12, y + 19, `${title} - (name of the browser)`, { size: 12, fill: GREY.dim });
  const bx = x + w - 92;
  s.path(`M ${bx} ${y + 15} H ${bx + 10}`, { stroke: GREY.dim, sw: 1.3 });
  s.rect(bx + 30, y + 9, 10, 10, { stroke: GREY.dim, sw: 1.3 });
  s.path(`M ${bx + 62} ${y + 9} L ${bx + 72} ${y + 19} M ${bx + 72} ${y + 9} L ${bx + 62} ${y + 19}`, {
    stroke: GREY.dim,
    sw: 1.3,
  });
}

// A page of the browser's own, cut out of its window: the name of its tab and its address above it.
function ownPage(s, x, y, w, h, name, address, { tab = true } = {}) {
  s.rect(x, y, w, h, { fill: GREY.page, stroke: GREY.ink, sw: 1.4 });
  s.rect(x, y, w, 42, { fill: GREY.chrome, stroke: GREY.soft });
  let fx = x + 10;
  if (tab) {
    s.rect(x + 10, y + 7, 150, 35, { fill: GREY.paper, stroke: GREY.line, rx: 4 });
    s.rect(x + 10, y + 7, 150, 3, { fill: GREY.ink, stroke: "none" });
    s.text(x + 20, y + 30, name, { size: 13, bold: true });
    s.icon("close", x + 144, y + 25);
    fx = x + 176;
  }
  s.rect(fx, y + 8, x + w - 10 - fx, 28, { fill: GREY.paper, stroke: GREY.line, rx: 6 });
  s.icon("page", fx + 18, y + 22);
  s.text(fx + 36, y + 27, address, { size: 13 });
  return y + 42;
}

function settings() {
  const s = new Sketch(
    7,
    "Settings, with Privacy and protection open",
    "Settings is a page in a tab. At the top it has its heading, a search field and one button that shows the settings " +
      "that can send something from this computer. At the left is the list of the seven categories, with the button " +
      "Put all settings back under it. To the right is the category that is shown, Privacy and protection: the two " +
      "protection modes, User-friendly and Privacy first, each with its sentences, and under them the settings that the mode sets, " +
      "each with one sentence that says what it does.",
    800,
  );
  const g = drawWindow(s, {
    h: 740,
    title: "Settings",
    tabs: [{ name: "Example Domain" }, { name: "Settings", shown: true }],
    address: [["about:settings", "plain"]],
    ...OWN_PAGE,
  });
  s.rect(g.x + 1, g.pageTop, g.w - 2, g.pageHeight, { fill: GREY.page, stroke: "none" });
  const lx = g.x + 40;
  const y0 = g.pageTop + 40;
  s.text(lx, y0, "Settings", { size: 20, bold: true });
  s.field(lx, y0 + 16, 600, "Search settings");
  s.button(lx, y0 + 56, "Show the settings that can send something from this computer", { h: 30 });

  const names = ["General", "Privacy and protection", "Search", "Appearance", "Keyboard", "Accessibility", "About"];
  let y = y0 + 110;
  const listTop = y;
  for (const name of names) {
    const shown = name === "Privacy and protection";
    s.rect(lx, y, 210, 30, { fill: shown ? GREY.paper : GREY.chrome, stroke: GREY.line, rx: 4 });
    if (shown) s.rect(lx, y, 4, 30, { fill: GREY.ink, stroke: "none" });
    s.text(lx + 14, y + 20, name, { size: 14, bold: shown });
    y += 36;
  }
  s.button(lx, y + 14, "Put all settings back", { h: 30 });

  const cx = lx + 250;
  const right = g.x + g.w - 50;
  const room = right - cx - 30;
  y = listTop + 20;
  s.text(cx, y, "Privacy and protection", { size: 17, bold: true });
  y += 30;
  s.text(cx, y, "Protection mode", { size: 14, bold: true });
  const modeTop = y;
  y += 28;
  radio(s, cx + 10, y - 5, false);
  s.text(cx + 28, y, "User-friendly", { size: 14 });
  y = s.lines(
    cx + 28,
    y + 20,
    wrap(
      "You stay signed in to sites when you close the browser. A site shown inside another site, such as an embedded video, " +
        'cannot use its cookies to follow you from one site to the next. A page without encryption opens, marked "Not secure".',
      room,
      13,
    ),
    { size: 13, gap: 18, fill: GREY.dim },
  );
  y += 10;
  radio(s, cx + 10, y - 5, true);
  s.text(cx + 28, y, "Privacy first", { size: 14, bold: true });
  y = s.lines(
    cx + 28,
    y + 20,
    [
      ...wrap(
        "Every time you close the browser, cookies and site data are deleted, so you are signed out of every site. " +
          "A site shown inside another site cannot store cookies at all. A page without encryption opens only after you agree.",
        room,
        13,
      ),
      "Some sites will not work properly, and some logins will not be kept.",
    ],
    { size: 13, gap: 18, fill: GREY.dim },
  );
  y += 16;
  s.text(cx, y, "What this mode sets", { size: 14, bold: true });
  const setsTop = y;
  y += 32;
  s.text(cx + 12, y, "Cookies and data of a site shown inside another site", { size: 14 });
  choice(s, right, y - 19, "Not stored and not sent");
  y = s.lines(
    cx + 28,
    y + 22,
    wrap("Decides whether a site shown inside another site, such as an embedded video, can keep cookies there.", room, 13),
    { size: 13, gap: 18, fill: GREY.dim },
  );
  y += 14;
  s.text(cx + 12, y, "Cookies and site data when you close the browser", { size: 14 });
  choice(s, right, y - 19, "Kept");
  y = s.lines(
    cx + 28,
    y + 22,
    wrap(
      "Decides whether what sites have stored is deleted every time you close the browser, which signs you out of them.",
      room,
      13,
    ),
    { size: 13, gap: 18, fill: GREY.dim },
  );
  s.text(cx + 28, y + 8, "Changed by you", { size: 13 });
  s.button(cx + 140, y - 10, "Put back", { h: 26 });
  const changedAt = y + 4;

  // The page scrolls: more of the category is below.
  s.rect(g.x + g.w - 16, g.pageTop + 8, 8, g.pageHeight - 16, { fill: GREY.chrome, stroke: "none", rx: 4 });
  s.rect(g.x + g.w - 16, g.pageTop + 8, 8, 220, { fill: GREY.soft, stroke: "none", rx: 4 });

  s.note(lx + 620, y0 + 31);
  s.note(lx + 470, y0 + 71);
  s.note(lx - 18, listTop + 15);
  s.note(cx - 18, modeTop - 5);
  s.note(cx - 18, setsTop - 5);
  s.note(cx + 232, changedAt);
  return ["07-settings.svg", s];
}

function lists() {
  const s = new Sketch(
    8,
    "Downloads, bookmarks and history",
    "Three parts, one under the other. First, the window with the downloads button in the toolbar and its panel open: " +
      "two files, each with its name, the site it came from, its state in words and its buttons, and at the foot " +
      "Show all downloads and Clear the list. Second, the Bookmarks page: a search field, the buttons New folder, Import and Export, " +
      "and a list with one folder and three bookmarks, each with Edit and Delete, and a line that says what was deleted, with Undo. " +
      "Third, the History page: a search field, the button Clear browsing data, and three visited pages, " +
      "each with Delete and Delete all from this site.",
    1030,
  );
  // Downloads.
  const g = drawWindow(s, {
    h: 400,
    tabs: [{ name: "Example Domain", shown: true }, { name: "The Rust Programming Language" }],
    count: 11,
    downloads: "Downloads 45%",
  });
  s.pageOfTheWeb(g.x + 1, g.pageTop, g.w - 2, g.pageHeight);
  s.ring(g.downloads.x, g.downloads.y, g.downloads.w, g.downloads.h);
  const pw = 460;
  const px = g.downloads.x + g.downloads.w - pw + 38;
  const py = g.downloads.y + g.downloads.h + 10;
  s.panel(px, py, pw, 268);
  const files = [
    ["report-2026.pdf", "From example.org", "18 MB of 40 MB", ["Pause", "Cancel"]],
    ["photos.zip", "From shop.example.net", "40 MB, finished", ["Open", "Show in folder", "Remove from the list"]],
  ];
  let y = py + 12;
  files.forEach(([name, from, state, buttons], index) => {
    if (index > 0) s.rule(px + 1, y - 6, pw - 2);
    s.text(px + 18, y + 18, name, { size: 14, bold: true });
    s.text(px + pw - 18, y + 18, state, { size: 13, anchor: "end" });
    s.text(px + 18, y + 38, from, { size: 13, fill: GREY.dim });
    let bx = px + 18;
    for (const words of buttons) bx += s.button(bx, y + 48, words, { h: 26 }) + 8;
    y += 96;
  });
  s.rule(px + 1, y - 6, pw - 2);
  let bx = px + 18;
  bx += s.button(bx, y + 6, "Show all downloads", { h: 28 }) + 8;
  s.button(bx, y + 6, "Clear the list", { h: 28 });
  s.text(px + 18, y + 54, "The files stay where they are.", { size: 13, fill: GREY.dim });
  s.note(g.downloads.x + 20, g.downloads.y - 8);
  s.note(px - 2, py + 30);
  s.note(px - 2, y + 20);

  // Bookmarks.
  let top = 462;
  const fx = 20;
  const fw = 920;
  let inner = ownPage(s, fx, top, fw, 290, "Bookmarks", "about:bookmarks");
  const lx = fx + 30;
  const right = fx + fw - 30;
  s.text(lx, inner + 34, "Bookmarks", { size: 18, bold: true });
  s.field(lx + 130, inner + 12, 300, "Search bookmarks");
  bx = right;
  for (const words of ["Export", "Import", "New folder"]) bx -= s.button(bx, inner + 13, words, { h: 28, right: true }) + 8;
  const marks = [
    [0, "Reading", "folder, 2 bookmarks", true],
    [1, "The Rust Book", "doc.rust-lang.org/book", false],
    [1, "Rust by Example", "doc.rust-lang.org/rust-by-example", false],
    [0, "Example Domain", "example.org/guide/start", false],
  ];
  y = inner + 60;
  for (const [depth, name, second, folder] of marks) {
    s.rule(lx, y, right - lx);
    const nx = lx + 8 + depth * 28;
    s.text(nx, y + 22, name, { size: 14, bold: folder });
    s.text(nx + 190, y + 22, second, { size: 13, fill: GREY.dim });
    const dw = s.button(right, y + 4, "Delete", { h: 26, right: true });
    s.button(right - dw - 8, y + 4, "Edit", { h: 26, right: true });
    y += 34;
  }
  s.rule(lx, y, right - lx);
  s.text(lx + 8, y + 24, "Deleted: Old page", { size: 13 });
  s.button(lx + 140, y + 6, "Undo", { h: 26 });
  s.note(fx + 4, top + 22, 4);
  s.note(lx + 446, inner + 27);
  s.note(right + 14, inner + 77);
  s.note(lx + 216, y + 19);

  // History.
  top = 772;
  inner = ownPage(s, fx, top, fw, 238, "History", "about:history");
  s.text(lx, inner + 34, "History", { size: 18, bold: true });
  s.field(lx + 130, inner + 12, 300, "Search history");
  s.button(right, inner + 13, "Clear browsing data", { h: 28, right: true });
  const visits = [
    ["Example Domain", "example.org/guide/start", "3 hours ago"],
    ["The Rust Book", "doc.rust-lang.org/book", "3 hours ago"],
    ["Basket", "shop.example.net/basket", "2 days ago"],
  ];
  y = inner + 60;
  for (const [name, address, when] of visits) {
    s.rule(lx, y, right - lx);
    s.text(lx + 8, y + 22, name, { size: 14 });
    s.text(lx + 198, y + 22, address, { size: 13, fill: GREY.dim });
    s.text(lx + 470, y + 22, when, { size: 13, fill: GREY.dim });
    const dw = s.button(right, y + 4, "Delete all from this site", { h: 26, right: true });
    s.button(right - dw - 8, y + 4, "Delete", { h: 26, right: true });
    y += 34;
  }
  s.rule(lx, y, right - lx);
  s.note(fx + 4, top + 22, 8);
  s.note(right - 190, inner + 27);
  s.note(right + 14, inner + 77);
  return ["08-downloads-bookmarks-history.svg", s];
}

function failed() {
  const s = new Sketch(
    9,
    "A page that failed to load, and the line under the toolbar",
    "Two parts. Above, a window whose page is one of the browser's own: the heading example.org could not be found, " +
      "two sentences on what happened and what to try, and the buttons Try again, Report this site and Details. " +
      "The address field keeps the address that failed. Below, a window in which one line stands between the toolbar and the page: " +
      "This browser cannot play protected video yet, with a Close button.",
    640,
  );
  const g = drawWindow(s, {
    h: 350,
    title: "example.org could not be found",
    tabs: [{ name: "example.org could not be found", shown: true }, { name: "The Rust Programming Language" }],
    address: [["example.org", "strong"], ["/guide/start", "dim"]],
    site: "page",
    star: "grey",
  });
  s.rect(g.x + 1, g.pageTop, g.w - 2, g.pageHeight, { fill: GREY.page, stroke: "none" });
  const lx = g.x + 70;
  let y = g.pageTop + 54;
  s.text(lx, y, "example.org could not be found", { size: 20, bold: true });
  y = s.lines(
    lx,
    y + 34,
    wrap("The name example.org could not be looked up. It may be misspelt, or this computer may have no connection.", 640, 14),
    { gap: 20 },
  );
  y = s.lines(
    lx,
    y + 6,
    wrap(
      "Check the address for typing mistakes, and check that this computer is connected to a network. " +
        "If the site opens in another browser on this computer, report the site.",
      640,
      14,
    ),
    { gap: 20 },
  );
  let bx = lx;
  for (const words of ["Try again", "Report this site", "Details"]) bx += s.button(bx, y + 6, words, { h: 32, size: 14 }) + 10;
  s.note(g.addressX + 190, g.field.y + 16);
  s.note(g.site.x + 13, g.site.y + 38);
  s.note(lx - 22, g.pageTop + 48);
  s.note(bx + 12, y + 22);

  const g2 = drawWindow(s, {
    y: 420,
    h: 190,
    title: "Blue room",
    tabs: [{ name: "Blue room", shown: true }, { name: "The Rust Programming Language" }],
    address: [["meet.example.net", "strong"], ["/room/blue", "dim"]],
  });
  s.rect(g2.x + 1, g2.pageTop, g2.w - 2, 40, { fill: GREY.chrome, stroke: "none" });
  s.line(g2.x, g2.pageTop + 40, g2.x + g2.w, g2.pageTop + 40, { stroke: GREY.line });
  s.text(g2.x + 16, g2.pageTop + 25, "This browser cannot play protected video yet.", { size: 14 });
  s.button(g2.x + g2.w - 12, g2.pageTop + 6, "Close", { h: 28, right: true });
  s.pageOfTheWeb(g2.x + 1, g2.pageTop + 41, g2.w - 2, g2.pageHeight - 41);
  s.note(g2.x + 350, g2.pageTop + 20);
  return ["09-page-failed.svg", s];
}

function firstRun() {
  const s = new Sketch(
    10,
    "The first-run screen",
    "Two windows side by side, the two steps of one screen. Step 1, Before you start: the privacy notice and the terms of use, " +
      "each a box of words that a lawyer and the owner still have to write, each with a button that shows the full text, " +
      "then a sentence on what accepting means, also still to be written, and the buttons Quit and Accept and continue, drawn alike. " +
      "Step 2, Choose a protection mode: User-friendly and Privacy first, neither chosen, each with its sentences, " +
      "a button that compares the two, and the buttons Quit, Back and Start browsing.",
    620,
  );
  const w = 455;
  const h = 560;
  const top = 40;
  const quit = "If you quit, nothing is saved on this computer and nothing is sent.";

  // Step 1.
  let x = 20;
  plainWindow(s, x, top, w, h, "Before you start");
  let lx = x + 22;
  let room = w - 44;
  let y = top + 62;
  s.text(lx, y, "Before you start", { size: 17, bold: true });
  s.text(x + w - 22, y, "Step 1 of 2", { size: 12, fill: GREY.dim, anchor: "end" });
  y += 34;
  s.text(lx, y, "Privacy notice", { size: 14, bold: true });
  placeholder(
    s,
    lx,
    y + 10,
    room,
    92,
    "PLACEHOLDER: the short privacy notice, about nine lines of plain sentences. To be written by a lawyer and the owner.",
  );
  s.button(lx, y + 112, "Read the full privacy notice", { h: 28 });
  y += 174;
  s.text(lx, y, "Terms of use", { size: 14, bold: true });
  placeholder(
    s,
    lx,
    y + 10,
    room,
    44,
    "PLACEHOLDER: a few lines that say what the terms of use are. To be written by a lawyer and the owner.",
  );
  s.button(lx, y + 64, "Read the full terms of use", { h: 28 });
  y += 112;
  placeholder(
    s,
    lx,
    y,
    room,
    60,
    'PLACEHOLDER: the sentence that says what choosing "Accept and continue" means. To be written by a lawyer and the owner.',
  );
  const sentenceAt = y;
  s.rule(x + 1, top + h - 112, w - 2);
  s.lines(lx, top + h - 88, wrap(quit, room, 13), { size: 13, gap: 18 });
  s.button(lx, top + h - 46, "Quit", { w: 150, h: 32, size: 14 });
  s.button(x + w - 22, top + h - 46, "Accept and continue", { w: 190, h: 32, size: 14, right: true });
  s.note(x + w - 8, top + 126);
  s.note(x + w - 8, sentenceAt + 30);
  s.note(x + w / 2 - 20, top + h - 30);

  // Step 2.
  x = 485;
  plainWindow(s, x, top, w, h, "Before you start");
  lx = x + 22;
  room = w - 44;
  y = top + 62;
  s.text(lx, y, "Choose a protection mode", { size: 17, bold: true });
  s.text(x + w - 22, y, "Step 2 of 2", { size: 12, fill: GREY.dim, anchor: "end" });
  y = s.lines(
    lx,
    y + 26,
    wrap(
      "Both modes block ads and trackers, and neither sends anything about you to the makers of this browser. " +
        "You can change the mode later in Settings, under Privacy and protection.",
      room,
      13,
    ),
    { size: 13, gap: 18 },
  );
  y += 12;
  const modesAt = y;
  radio(s, lx + 8, y - 5, false);
  s.text(lx + 26, y, "User-friendly", { size: 14, bold: true });
  y = s.lines(
    lx + 26,
    y + 20,
    wrap(
      "You stay signed in to sites when you close the browser. A site shown inside another site, such as an embedded video, " +
        'cannot use its cookies to follow you from one site to the next. A page without encryption opens, marked "Not secure".',
      room - 30,
      13,
    ),
    { size: 13, gap: 18, fill: GREY.dim },
  );
  y += 12;
  radio(s, lx + 8, y - 5, false);
  s.text(lx + 26, y, "Privacy first", { size: 14, bold: true });
  y = s.lines(
    lx + 26,
    y + 20,
    [
      ...wrap(
        "Every time you close the browser, cookies and site data are deleted, so you are signed out of every site. " +
          "A site shown inside another site cannot store cookies at all. A page without encryption opens only after you agree.",
        room - 30,
        13,
      ),
      ...wrap("Some sites will not work properly, and some logins will not be kept.", room - 30, 13),
    ],
    { size: 13, gap: 18, fill: GREY.dim },
  );
  s.button(lx, y, "Compare the two modes", { h: 28 });
  s.rule(x + 1, top + h - 112, w - 2);
  s.lines(lx, top + h - 88, wrap(quit, room, 13), { size: 13, gap: 18 });
  const qw = s.button(lx, top + h - 46, "Quit", { w: 90, h: 32, size: 14 });
  s.button(lx + qw + 8, top + h - 46, "Back", { w: 90, h: 32, size: 14 });
  s.button(x + w - 22, top + h - 46, "Start browsing", { w: 150, h: 32, size: 14, right: true });
  s.note(x + w - 8, modesAt - 5);
  s.note(x + w - 8, top + h - 30);
  return ["10-first-run.svg", s];
}

function narrow() {
  const s = new Sketch(
    11,
    "A narrow window",
    "Two parts side by side. At the left, the window at a little over half its usual width: five tabs at their least width and the edge of a sixth, " +
      "the button that opens a tab still at the end of the row, and a toolbar in which the address field has shrunk to its least width " +
      "and shows the whole name of the site with the rest of the address cut, and the downloads button has lost its words and shows only its line and its share, 45%. At the right, Settings in a window that is narrower still: " +
      "the list of categories stands above the category, as one row that wraps.",
    540,
  );
  const g = drawWindow(s, {
    w: 600,
    h: 470,
    title: "Sign in",
    tabs: [
      { name: "Sign in", shown: true },
      { name: "Example Domain" },
      { name: "The Rust Programming Language" },
      { name: "OpenStreetMap" },
      { name: "Blue room" },
      { name: "Basket" },
    ],
    count: 11,
    address: [["app.", "dim"], ["example.org", "strong"], ["/session/start?step=2", "dim"]],
    downloads: "45%",
  });
  s.pageOfTheWeb(g.x + 1, g.pageTop, g.w - 2, g.pageHeight);
  s.note(g.tabs[1].x + 48, g.tabs[1].y - 2);
  s.note(g.newTab.x + g.newTab.w + 14, g.newTab.y + 14);
  s.note(g.field.x + 90, g.field.y + 42);
  s.note(g.downloads.x + 60, g.downloads.y + 42);

  // Settings at the same width.
  const x = 650;
  const w = 290;
  const inner = ownPage(s, x, 40, w, 470, "Settings", "about:settings", { tab: false });
  const lx = x + 22;
  s.text(lx, inner + 36, "Settings", { size: 20, bold: true });
  s.field(lx, inner + 50, w - 44, "Search settings");
  s.rect(lx, inner + 90, w - 44, 46, { fill: GREY.chrome, stroke: GREY.line, rx: 4 });
  s.lines(lx + 12, inner + 109, ["Show the settings that can send", "something from this computer"], { size: 13, gap: 17 });
  let bx = lx;
  let y = inner + 150;
  for (const name of ["General", "Privacy and protection", "Search", "Appearance", "Keyboard", "Accessibility", "About"]) {
    const bw = Math.ceil(widthOf(name, 13, name === "General") + 22);
    if (bx + bw > x + w - 22) {
      bx = lx;
      y += 34;
    }
    s.button(bx, y, name, { w: bw, h: 28, bold: name === "General", fill: name === "General" ? GREY.paper : GREY.chrome });
    bx += bw + 6;
  }
  const rowsEnd = y;
  y += 40;
  s.button(lx, y, "Put all settings back", { h: 28 });
  y += 56;
  s.text(lx, y, "General", { size: 17, bold: true });
  y += 26;
  s.text(lx, y, "When the browser starts, open", { size: 14 });
  choice(s, lx + 122, y + 10, "A new tab");
  s.note(x + w - 10, rowsEnd - 6);
  return ["11-narrow-window.svg", s];
}

function keyboard() {
  const s = new Sketch(
    12,
    "The order of the keyboard, and the ring",
    "The window with every control that can be there: three tabs, the button that opens a tab, Back, Forward, Reload, " +
      "the site button, the address field, the zoom button, the star, the downloads button and the menu button; under the toolbar a line with a Close button, " +
      "and under that the find bar with its field and three buttons; then the page. Numbers from 1 to 18 give the order in which Tab visits them. " +
      "Forward is greyed and has no number: it is skipped. A thick ring is drawn round the address field, which has the keyboard. " +
      "An arrow at the right, marked F6, joins the toolbar and the page.",
    470,
  );
  const g = drawWindow(s, {
    h: 400,
    tabs: [{ name: "Example Domain", shown: true }, { name: "The Rust Programming Language" }, { name: "OpenStreetMap" }],
    count: 11,
    zoom: "150%",
    downloads: "Downloads",
  });
  // The line under the toolbar.
  let y = g.pageTop;
  s.rect(g.x + 1, y, g.w - 2, 40, { fill: GREY.chrome, stroke: "none" });
  s.line(g.x, y + 40, g.x + g.w, y + 40, { stroke: GREY.line });
  s.text(g.x + 16, y + 25, "This browser cannot play protected video yet.", { size: 14 });
  const closeW = s.button(g.x + g.w - 12, y + 6, "Close", { h: 28, right: true });
  const lineClose = { x: g.x + g.w - 12 - closeW, y: y + 6 };
  // The find bar.
  y += 41;
  s.rect(g.x + 1, y, g.w - 2, 44, { fill: GREY.paper, stroke: "none" });
  s.line(g.x, y + 44, g.x + g.w, y + 44, { stroke: GREY.line });
  s.rect(g.x + 14, y + 7, 240, 30, { fill: GREY.paper, stroke: GREY.line, rx: 4 });
  s.text(g.x + 24, y + 27, "Find in page", { size: 14, fill: GREY.dim });
  s.text(g.x + 268, y + 27, "2 of 3", { size: 13 });
  let bx = g.x + 330;
  const findButtons = [];
  for (const words of ["Previous match", "Next match", "Close find bar"]) {
    findButtons.push(bx);
    bx += s.button(bx, y + 8, words, { h: 28 }) + 8;
  }
  const findY = y;
  y += 45;
  s.pageOfTheWeb(g.x + 1, y, g.w - 2, g.y + g.h - y - 1);
  const pageY = y;
  s.ring(g.field.x, g.field.y, g.field.w, g.field.h);

  let n = 0;
  const next = (x, at) => {
    n += 1;
    s.note(x, at, n);
  };
  for (const tab of g.tabs) next(tab.x + 14, tab.y - 1);
  next(g.newTab.x + 14, g.newTab.y - 3);
  next(g.back.x + 16, g.back.y + 35);
  next(g.reload.x + 16, g.reload.y + 35);
  next(g.site.x + 13, g.site.y + 34);
  next(g.addressX + 190, g.field.y + 37);
  next(g.zoom.x + g.zoom.w / 2, g.zoom.y + 33);
  next(g.star.x + 14, g.star.y + 34);
  next(g.downloads.x + g.downloads.w / 2, g.downloads.y + 35);
  next(g.menu.x + 16, g.menu.y + 35);
  next(lineClose.x - 16, lineClose.y + 14);
  next(g.x + 14 + 240 - 16, findY + 22);
  for (const fx of findButtons) next(fx + 4, findY + 8);
  next(g.x + 60, pageY + 22);

  // F6 goes between the two halves.
  const ax = g.x + g.w - 60;
  s.path(`M ${ax} ${pageY + 34} V ${pageY + 150}`, { sw: 2 });
  s.path(`M ${ax - 6} ${pageY + 42} L ${ax} ${pageY + 34} L ${ax + 6} ${pageY + 42}`, { sw: 2 });
  s.path(`M ${ax - 6} ${pageY + 142} L ${ax} ${pageY + 150} L ${ax + 6} ${pageY + 142}`, { sw: 2 });
  s.rect(ax - 20, pageY + 78, 40, 26, { fill: GREY.paper, stroke: GREY.ink, rx: 4 });
  s.text(ax, pageY + 96, "F6", { size: 14, bold: true, anchor: "middle" });
  return ["12-keyboard-focus.svg", s];
}

function sidebarFirst() {
  const w = 470;
  const s = new Sketch(
    13,
    "Set aside: sidebar first",
    "A layout that was rejected. A panel down the left side of the window holds everything: Back, Forward, Reload and the menu in one row, " +
      "the address field under them, a list of pinned sites, a line that opens a new tab, and the list of tabs. The page fills the rest of the window.",
    340,
    w,
  );
  const x = 20;
  const y = 40;
  const ww = w - 40;
  const h = 280;
  plainWindow(s, x, y, ww, h, "Example Domain");
  const side = 170;
  s.rect(x + 1, y + 29, side, h - 30, { fill: GREY.chrome, stroke: "none" });
  s.line(x + side, y + 28, x + side, y + h, { stroke: GREY.line });
  s.iconButton("back", x + 10, y + 36, { size: 28 });
  s.iconButton("forward", x + 42, y + 36, { size: 28, grey: true });
  s.iconButton("reload", x + 74, y + 36, { size: 28 });
  s.iconButton("menu", x + side - 38, y + 36, { size: 28 });
  s.rect(x + 10, y + 72, side - 20, 28, { fill: GREY.paper, stroke: GREY.line, rx: 6 });
  s.icon("shield", x + 26, y + 86);
  s.text(x + 42, y + 91, "example.org", { size: 13, bold: true });
  s.text(x + 12, y + 124, "Pinned", { size: 12, fill: GREY.dim });
  s.text(x + 22, y + 144, "Mail", { size: 13 });
  s.text(x + 22, y + 164, "Calendar", { size: 13 });
  s.rule(x + 10, y + 176, side - 20);
  s.text(x + 12, y + 198, "+ New tab", { size: 13 });
  s.rect(x + 8, y + 208, side - 16, 26, { fill: GREY.paper, stroke: GREY.line, rx: 4 });
  s.text(x + 22, y + 226, "Example Domain", { size: 13, bold: true });
  s.text(x + 22, y + 254, "The Rust Book", { size: 13 });
  s.pageOfTheWeb(x + side + 1, y + 29, ww - side - 2, h - 30);
  return ["13-set-aside-sidebar-first.svg", s];
}

function workbench() {
  const w = 470;
  const s = new Sketch(
    14,
    "Set aside: workbench",
    "A layout that was not chosen. Tabs along the top and one toolbar, as in the main window, with one more button, Panels. " +
      "A strip down the left edge has four buttons that open panels: bookmarks, history, downloads and notes. " +
      "A status bar along the bottom shows the link under the pointer and the zoom.",
    340,
    w,
  );
  const g = drawWindow(s, {
    w: w - 40,
    h: 280,
    tabs: [{ name: "Example Domain", shown: true }, { name: "The Rust Book" }],
    star: null,
    address: [["example.org", "strong"]],
    worded: "Panels",
  });
  const strip = 40;
  const status = 26;
  s.rect(g.x + 1, g.pageTop, strip, g.pageHeight - status, { fill: GREY.chrome, stroke: "none" });
  s.line(g.x + strip, g.pageTop, g.x + strip, g.y + g.h - status, { stroke: GREY.line });
  ["B", "H", "D", "N"].forEach((letter, index) => {
    s.button(g.x + 6, g.pageTop + 8 + index * 34, letter, { w: 28, h: 28 });
  });
  s.pageOfTheWeb(g.x + strip + 1, g.pageTop, g.w - strip - 2, g.pageHeight - status);
  s.rect(g.x + 1, g.y + g.h - status, g.w - 2, status - 1, { fill: GREY.chrome, stroke: "none" });
  s.line(g.x, g.y + g.h - status, g.x + g.w, g.y + g.h - status, { stroke: GREY.line });
  s.text(g.x + 10, g.y + g.h - 8, "link under the pointer", { size: 12, fill: GREY.dim });
  s.text(g.x + g.w - 10, g.y + g.h - 8, "zoom 100%", { size: 12, fill: GREY.dim, anchor: "end" });
  return ["14-set-aside-workbench.svg", s];
}

export const PAGE_SKETCHES = [settings, lists, failed, firstRun, narrow, keyboard, sidebarFirst, workbench];
