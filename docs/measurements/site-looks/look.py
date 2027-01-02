#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Opens the target sites in our browser and in Firefox, and takes the same pictures in both.

Usage: look.py OUT_DIR SITES_CSV POSITIONS [--settle SECONDS] [--hide POSITIONS] [--no-use]
       look.py OUT_DIR --pages FILE.html...

POSITIONS are positions of `docs/measurements/compatibility-target-sites.csv`: `1,2,7-12`.

The sites are opened one after another, each once, in both browsers at the same moment. Both start
with an empty, throw-away profile and a page area of 1280x800. No form is sent and nobody signs in.
What is done on a site, with the name of the picture that it gives:

    1-top     the first screen, SETTLE seconds (12) after the load event
    2-below   one screen further down
    3-closed  the first screen after the consent dialogue is closed (refused, if it can be refused
              with one click), when there is one
    4-below   one screen further down after that
    5-menu    after a click on the first button that says it opens a menu
    6-search  after a click into the first search field and typing `weather` (Enter is not pressed)
    7-link    after a click on the first ordinary link to the same site

`--hide` names sites whose photographs and films are hidden in both browsers before any picture is
taken (adult sites). `--no-use` leaves out 5 to 7. `--pages` opens local test pages instead and
takes the first screen only.

Writes, below OUT_DIR, which is never committed (it holds pictures of other people's pages):

    <position>/<ours|other>-<picture>.png
    <position>/<ours|other>.json    what happened: addresses, seconds, what was clicked, figures of
                                    the page, and the boxes of its elements (to find the first
                                    element that is placed differently)
    <position>/ours.log             our engine's own log, with the errors of the page's scripts
    <position>/sheet.png            all pictures of the site in pairs, ours on the left

The environment variables PRECK_HEADLESS, SERVOSHELL, GECKODRIVER and FIREFOX name the programs. The
defaults are target/release/... and the names on PATH.
"""

import base64
import concurrent.futures
import csv
import functools
import html
import http.server
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

WIDTH, HEIGHT = 1280, 800
LOAD_TIMEOUT = 60  # seconds the page load may take
ELEMENT = "element-6066-11e4-a52e-4f735466cecf"

# Every script below starts with these: all elements, with those in open shadow trees, and whether a
# person can see one.
COMMON = """
function all(root, out) {
  for (const e of root.querySelectorAll('*')) { out.push(e); if (e.shadowRoot) all(e.shadowRoot, out); }
  return out;
}
function seen(e) {
  const r = e.getBoundingClientRect();
  if (r.width < 4 || r.height < 4 || r.bottom < 0 || r.right < 0 || r.top > innerHeight || r.left > innerWidth)
    return false;
  const s = getComputedStyle(e);
  return s.visibility !== 'hidden' && s.display !== 'none' && s.opacity !== '0';
}
function name(e) {
  return (e.getAttribute('aria-label') || e.innerText || e.value || e.title || '').trim().replace(/\\s+/g, ' ');
}
"""

CONSENT = (
    COMMON
    + r"""
const refuse = /^(reject|refuse|decline|deny|disagree|only necessary|necessary only|essential only|use necessary|continue without|no,? thanks|(alle )?ablehnen|nur (notwendige|erforderliche|essenzielle)|weiter ohne|avvisa|neka|endast nödvändiga|отклонить|только необходимые|拒绝|同意しない|거부)/i;
const refuseIn = /(reject (all|optional|non)|reject$|decline (all|optional)|refuse (all|non)|alle ablehnen|necessary cookies|essential cookies|without accepting)/i;
const accept = /^(accept|agree|i agree|allow|got it|ok|okay|i understand|understood|consent|yes, i|i am 18|i'm 18|enter|(alle )?akzeptieren|alle akzeptieren|zustimmen|einverstanden|verstanden|принять|согласен|хорошо|понятно|同意|接受|동의|godkänn|acceptera|tillåt|jag förstår|close|dismiss|schließen|stäng)/i;
const buttons = all(document, []).filter(e =>
  (e.matches('button, a, [role=button], input[type=button], input[type=submit]')) && seen(e));
// The words on the button first, then the longer ones that some sites write for screen readers.
function names(e) { return [(e.innerText || '').trim(), name(e)].filter(n => n && n.length < 60); }
const about = /cookie|consent|privacy|datenschutz|zustimm|одобр|куки|隐私|プライバシー|18 (years|or)|adult/i;
function dialogue(e) {
  // Only a button whose surroundings speak of consent: `OK` and `Close` are on many other things.
  for (let n = e, i = 0; n && i < 25; i++, n = n.parentElement || (n.getRootNode() && n.getRootNode().host)) {
    if (n === document.body || n === document.documentElement) return document.body.innerText.length < 4000 &&
      about.test(document.body.innerText);
    if (about.test(n.innerText || '')) return true;
  }
  return false;
}
for (const pattern of [refuse, refuseIn, accept]) {
  const found = buttons.find(e => names(e).some(n => pattern.test(n)) && dialogue(e));
  if (found) return [found, names(found)[0]];
}
return null;
"""
)

MENU = (
    COMMON
    + r"""
const found = all(document, []).find(e => e.matches('button, [role=button], a[aria-haspopup], summary') && seen(e) &&
  (/menu|navigation|menü|меню|more|mehr/i.test(name(e)) || e.hasAttribute('aria-haspopup') || e.getAttribute('aria-expanded') === 'false')
  && !/sign|log.?in|cookie/i.test(name(e)));
return found ? [found, name(found) || found.tagName] : null;
"""
)

SEARCH = (
    COMMON
    + r"""
const found = all(document, []).find(e => e.matches('input, textarea') && seen(e) &&
  /^(search|text|)$/.test(e.getAttribute('type') || '') && !/mail|user|login|phone/i.test(e.name + e.id + e.placeholder)
  || e.matches('[contenteditable=true], [role=searchbox]') && seen(e));
return found ? [found, found.placeholder || found.name || name(found) || found.tagName] : null;
"""
)

LINK = (
    COMMON
    + r"""
const site = location.hostname.split('.').slice(-2).join('.');
const found = all(document, []).find(e => {
  if (e.tagName !== 'A' || !e.href || !seen(e) || e.target === '_blank') return false;
  const u = new URL(e.href, location.href), r = e.getBoundingClientRect();
  return /^https?:$/.test(u.protocol) && u.hostname.endsWith(site) && u.pathname !== location.pathname && u.pathname !== '/' &&
    r.top > 60 && r.bottom < innerHeight && name(e).length > 2 &&
    !/log.?in|sign|account|auth|download|register|cookie|privacy/i.test(e.href + name(e));
});
return found ? [found, name(found).slice(0, 60)] : null;
"""
)

HIDE = """
const s = document.createElement('style');
s.textContent = 'img, video, picture, canvas, iframe { visibility: hidden !important } * { background-image: none !important }';
document.documentElement.appendChild(s);
"""

FIGURES = (
    COMMON
    + r"""
const every = all(document, []);
function path(e) {
  const parts = [];
  for (let n = e; n && n.tagName && parts.length < 5; n = n.parentElement)
    parts.unshift(n.tagName.toLowerCase() + (n.id ? '#' + n.id : '') +
      (typeof n.className === 'string' && n.className ? '.' + n.className.trim().split(/\s+/).slice(0, 2).join('.') : ''));
  return parts.join(' > ');
}
const boxes = [];
for (const e of every) {
  if (boxes.length > 2500) break;
  const r = e.getBoundingClientRect();
  if (r.width && r.height && r.top < 2 * innerHeight)
    boxes.push([path(e), Math.round(r.left), Math.round(r.top + scrollY), Math.round(r.width), Math.round(r.height)]);
}
const images = every.filter(e => e.tagName === 'IMG');
return {
  url: location.href, title: document.title, ready: document.readyState, agent: navigator.userAgent,
  viewport: [innerWidth, innerHeight],
  page: [document.documentElement.scrollWidth, document.documentElement.scrollHeight],
  text: document.body ? document.body.innerText.length : 0, elements: every.length,
  images: images.length, imagesBroken: images.filter(e => e.complete && !e.naturalWidth && e.currentSrc).length,
  undefinedElements: [...new Set(every.filter(e => e.matches(':not(:defined)')).map(e => e.tagName))].slice(0, 20),
  fonts: document.fonts ? [...document.fonts].reduce((n, f) => (n[f.status] = (n[f.status] || 0) + 1, n), {}) : null,
  boxes: boxes
};
"""
)


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


class Browser:
    """One browser with an empty profile, driven over WebDriver."""

    def __init__(self, which: str, scratch: str) -> None:
        self.which = which
        self.profile = os.path.join(scratch, which)
        os.makedirs(self.profile)
        port = free_port()
        self.base = f"http://127.0.0.1:{port}"
        self.session = ""
        options: dict = {"timeouts": {"pageLoad": LOAD_TIMEOUT * 1000, "script": 30000}}
        # One language for both: ours asks for the system's, Firefox for its own (American English).
        env = dict(os.environ, LC_ALL="en_US.UTF-8", LANG="en_US.UTF-8")
        if which == "ours":
            env["PRECK_SERVOSHELL"] = os.path.abspath(os.environ.get("SERVOSHELL", "target/release/servoshell"))
            command = [os.path.abspath(os.environ.get("PRECK_HEADLESS", "target/release/preck-headless")),
                       "webdriver", "--port", str(port), "--window-size", f"{WIDTH}x{HEIGHT}",
                       "--profile-dir", self.profile]  # fmt: skip
            options = {}
            # preck-headless keeps the engine's log in a directory of its own, and deletes it at the end.
            env["TMPDIR"] = os.path.join(scratch, "ours-log")
            os.makedirs(env["TMPDIR"])
        else:
            command = [os.environ.get("GECKODRIVER", "geckodriver"), "--port", str(port),
                       "--profile-root", self.profile]  # fmt: skip
            # The errors of the page's scripts go to the log (issue #2704).
            firefox: dict = {"args": ["-headless"], "prefs": {"browser.dom.window.dump.enabled": True}}
            if "FIREFOX" in os.environ:
                firefox["binary"] = os.path.abspath(os.environ["FIREFOX"])
            options["moz:firefoxOptions"] = firefox
        # What the program itself says; our engine's log is the one in `ours-log`.
        with open(os.path.join(scratch, f"{which}.log"), "wb") as log:
            self.process = subprocess.Popen(command, env=env, stdout=log, stderr=subprocess.STDOUT)
        try:
            self.wait_for_port(port)
            value = self.call("POST", "/session", {"capabilities": {"alwaysMatch": options}})
            self.session = f"/session/{value['sessionId']}"
            if which == "ours":
                self.call("POST", self.session + "/timeouts", {"pageLoad": LOAD_TIMEOUT * 1000, "script": 30000})
            self.fit()
        except BaseException:
            self.stop()
            raise

    def wait_for_port(self, port: int) -> None:
        deadline = time.time() + 60
        while time.time() < deadline:
            with socket.socket() as sock:
                if sock.connect_ex(("127.0.0.1", port)) == 0:
                    return
            time.sleep(0.2)
        raise TimeoutError(f"{self.which}: no WebDriver server after 60 s")

    def call(self, method: str, path: str, body: dict | None = None, timeout: float = 90) -> Any:
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(
            self.base + path, data=data, method=method, headers={"Content-Type": "application/json"}
        )
        try:
            with urllib.request.urlopen(request, timeout=timeout) as response:
                return json.loads(response.read() or b"{}").get("value")
        except urllib.error.HTTPError as error:
            try:
                value = json.loads(error.read())["value"]
                message = f"{value['error']}: {value.get('message', '')}"
            except Exception:  # noqa: BLE001 - not a WebDriver answer
                message = str(error)
            raise RuntimeError(message[:300]) from None

    def fit(self) -> None:
        """Makes the page area WIDTH x HEIGHT; Firefox's window is larger than its page area."""
        for _ in range(2):
            width, height = self.script("return [innerWidth, innerHeight];")
            if (width, height) == (WIDTH, HEIGHT) or self.which == "ours":
                return
            rect = self.call("GET", self.session + "/window/rect")
            size = {"width": rect["width"] + WIDTH - width, "height": rect["height"] + HEIGHT - height}
            self.call("POST", self.session + "/window/rect", size)

    def go(self, url: str) -> None:
        self.call("POST", self.session + "/url", {"url": url}, timeout=LOAD_TIMEOUT + 30)

    def script(self, script: str, *args: Any) -> Any:
        return self.call("POST", self.session + "/execute/sync", {"script": script, "args": list(args)}, timeout=45)

    def frame(self, element: dict | None) -> None:
        self.call("POST", self.session + "/frame", {"id": element})

    def click(self, element: dict) -> str:
        """Clicks as a person does; says so when only a click by script worked."""
        try:
            self.call("POST", f"{self.session}/element/{element[ELEMENT]}/click", {}, timeout=45)
            return "click"
        except Exception as error:  # noqa: BLE001 - noted in the result
            self.script("arguments[0].click();", element)
            return f"by script only ({str(error)[:120]})"

    def type(self, element: dict, text: str) -> None:
        self.call("POST", f"{self.session}/element/{element[ELEMENT]}/value", {"text": text}, timeout=45)

    def picture(self, path: str) -> None:
        data = self.call("GET", self.session + "/screenshot", timeout=60)
        with open(path, "wb") as handle:
            handle.write(base64.b64decode(data))

    def stop(self) -> None:
        for path in (self.session, self.session + "/servo/shutdown" if self.which == "ours" else ""):
            try:
                if self.session and path:
                    self.call("DELETE", path, timeout=15)
            except Exception:  # noqa: BLE001 - the browser may be gone already; it is ended next
                pass
        self.process.terminate()
        try:
            self.process.wait(10)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()


def find(browser: Browser, script: str) -> tuple[dict, str] | None:
    """The element that `script` finds in the page or in one of its frames; stays in that frame."""
    browser.frame(None)
    found = browser.script(script)
    if found:
        return found[0], found[1]
    frames = browser.script(COMMON + "return all(document, []).filter(e => e.tagName === 'IFRAME' && seen(e));")
    for frame in (frames or [])[:6]:
        try:
            browser.frame(frame)
            found = browser.script(script)
            if found:
                return found[0], found[1] + " (in a frame)"
        except Exception:  # noqa: BLE001 - a frame that is gone holds no button
            pass
        browser.frame(None)
    return None


def look(which: str, url: str, folder: Path, settle: float, hide: bool, below: bool, use: bool) -> dict:
    """Everything that is done on one site in one browser. Every step that fails is written down."""
    notes: dict = {"asked": url, "steps": {}}
    steps = notes["steps"]
    scratch = tempfile.mkdtemp(prefix="look-")
    browser = None

    def step(name: str, action: Any) -> Any:
        try:
            value = action()
            steps[name] = "ok" if value is None else value
            return value
        except Exception as error:  # noqa: BLE001 - the failure is the result
            steps[name] = f"FAILED {type(error).__name__}: {error}"[:300]
            return None

    def shoot(browser: Browser, name: str) -> None:
        if hide:
            step(name + " hide", lambda: browser.script(HIDE))
        step(name, lambda: browser.picture(str(folder / f"{which}-{name}.png")))

    def scroll(browser: Browser, y: int) -> None:
        step(f"scroll {y}", lambda: browser.script(f"window.scrollTo(0, {y});"))
        time.sleep(3)

    def press(browser: Browser, name: str, script: str) -> bool:
        def action() -> Any:
            found = find(browser, script)
            return [found[1], browser.click(found[0])] if found else "none found"

        value = step(name, action)
        step(name + " frame", lambda: browser.frame(None))
        time.sleep(4)
        return isinstance(value, list)

    try:
        browser = Browser(which, scratch)
        started = time.time()
        step("load", lambda: browser.go(url))
        notes["seconds"] = round(time.time() - started, 1)
        time.sleep(settle)
        shoot(browser, "1-top")
        notes["figures"] = step("figures", lambda: browser.script(FIGURES))
        steps["figures"] = "ok" if notes["figures"] else steps["figures"]
        if below:
            scroll(browser, HEIGHT)
            shoot(browser, "2-below")
            scroll(browser, 0)
            if press(browser, "consent", CONSENT):
                shoot(browser, "3-closed")
                notes["figuresClosed"] = step("figures closed", lambda: browser.script(FIGURES))
                steps["figures closed"] = "ok" if notes["figuresClosed"] else steps["figures closed"]
                scroll(browser, HEIGHT)
                shoot(browser, "4-below")
                scroll(browser, 0)
        if use:
            if press(browser, "menu", MENU):
                shoot(browser, "5-menu")

            def search() -> Any:
                found = find(browser, SEARCH)
                if not found:
                    return "none found"
                how = browser.click(found[0])
                time.sleep(1)
                # Where a click opens another field, the typing goes to that one.
                target = browser.script("return document.activeElement;") or found[0]
                editable = browser.script(
                    "return arguments[0].matches('input, textarea, [contenteditable]');", target
                )  # fmt: skip
                target = target if editable else found[0]
                browser.type(target, "weather")
                return [found[1], how, browser.script("return arguments[0].value || arguments[0].innerText;", target)]

            if isinstance(step("search", search), list):
                time.sleep(3)
                shoot(browser, "6-search")
            step("search frame", lambda: browser.frame(None))
            before = step("before link", lambda: browser.script("return location.href;"))
            if press(browser, "link", LINK):
                time.sleep(settle / 2)
                after = step("after link", lambda: browser.script("return location.href;"))
                notes["linkWorked"] = bool(after) and after != before
                shoot(browser, "7-link")
    except Exception as error:  # noqa: BLE001 - recorded as the site's result
        steps["browser"] = f"FAILED {type(error).__name__}: {error}"[:300]
    finally:
        if browser:
            notes["alive"] = browser.process.poll() is None
            for log in Path(scratch).glob("ours-log/*/servoshell.log"):
                shutil.copy(log, folder / "ours.log")
            browser.stop()
        shutil.rmtree(scratch, ignore_errors=True)
    (folder / f"{which}.json").write_text(json.dumps(notes, indent=1, ensure_ascii=False), encoding="utf-8")
    return notes


def sheet(folder: Path, title: str) -> None:
    """All pictures of one site on one, in pairs with ours on the left, drawn by Firefox."""
    names = sorted({path.name.split("-", 1)[1] for path in folder.glob("*-[1-7]-*.png")})
    cell = 620
    pairs = "".join(
        "<div>"
        + "".join(
            f"<p>{which} {html.escape(name[:-4])}<br>"
            + (f'<img src="{which}-{name}" width="{cell}">' if (folder / f"{which}-{name}").exists() else "no picture")
            for which in ("ours", "other")
        )
        + "</div>"
        for name in names
    )
    page = folder / "sheet.html"
    page.write_text(
        f"<!DOCTYPE html><meta charset=utf-8><style>body{{margin:4px;font:14px sans-serif}}"
        f"body,div{{display:flex;flex-wrap:wrap}}b{{width:100%}}div{{outline:2px solid #06c;margin:3px}}"
        f"p{{margin:2px;width:{cell}px}}img{{outline:1px solid #888}}</style><b>{html.escape(title)}</b>{pairs}",
        encoding="utf-8",
    )
    scratch = tempfile.mkdtemp(prefix="look-")
    browser = Browser("other", scratch)
    try:
        size = {"width": 4 * (cell + 8) + 40, "height": 440 * ((len(names) + 1) // 2) + 130}
        browser.call("POST", browser.session + "/window/rect", size)
        browser.go(page.resolve().as_uri())
        browser.picture(str(folder / "sheet.png"))
    finally:
        browser.stop()
        shutil.rmtree(scratch, ignore_errors=True)


class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, format: str, *args: Any) -> None:
        pass


def positions(text: str) -> set[int]:
    found: set[int] = set()
    for part in text.split(","):
        first, _, last = part.partition("-")
        found.update(range(int(first), int(last or first) + 1))
    return found


def main() -> None:
    args = sys.argv[1:]
    settle, hidden, use, below = 12.0, set(), True, True
    if "--no-use" in args:
        args.remove("--no-use")
        use = False
    for flag in ("--settle", "--hide"):
        if flag in args:
            index = args.index(flag)
            value = args[index + 1]
            del args[index : index + 2]
            if flag == "--settle":
                settle = float(value)
            else:
                hidden = positions(value)
    if len(args) < 3:
        sys.exit(__doc__)
    out = Path(args[0]).resolve()
    if args[1] == "--pages":
        # Over HTTP, as a site would send them: Firefox takes no second file for a page from the disk.
        # From the root of the checkout, so that a page can use a font of the tests.
        folder_of_pages = Path(args[2]).resolve().parent
        root = next((parent for parent in folder_of_pages.parents if (parent / ".git").exists()), folder_of_pages)
        handler = functools.partial(QuietHandler, directory=str(root))
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        base = f"http://127.0.0.1:{server.server_port}/"
        jobs = [(Path(page).stem, base + Path(page).resolve().relative_to(root).as_posix(), False) for page in args[2:]]
        settle, use, below = min(settle, 2.0), False, False
    else:
        wanted = positions(args[2])
        with open(args[1], newline="", encoding="utf-8") as handle:
            jobs = [
                (row["position"].zfill(3), f"https://{row['site']}/", int(row["position"]) in hidden)
                for row in csv.DictReader(handle)
                if int(row["position"]) in wanted
            ]
    for name, url, hide in jobs:
        folder = out / name
        shutil.rmtree(folder, ignore_errors=True)
        folder.mkdir(parents=True)
        with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
            both = [pool.submit(look, which, url, folder, settle, hide, below, use) for which in ("ours", "other")]
            ours, other = (future.result() for future in both)
        try:
            sheet(folder, f"{name} {url}")
        except Exception as error:  # noqa: BLE001 - the pictures are there without it
            print(f"{name}: no sheet: {error}")
        for which, notes in (("ours", ours), ("other", other)):
            figures = notes.get("figures") or {}
            failed = [f"{key}: {value}" for key, value in notes["steps"].items() if str(value).startswith("FAILED")]
            print(name, which, f"{notes.get('seconds')} s", "text", figures.get("text"), "elements",
                  figures.get("elements"), "page", figures.get("page"), "link", notes.get("linkWorked"),
                  "; ".join(failed), flush=True)  # fmt: skip


if __name__ == "__main__":
    main()
