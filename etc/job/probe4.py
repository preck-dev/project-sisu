# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of
# the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

import base64
import json
import os
import sys
import time
import subprocess
import urllib.error
import urllib.request

PREFS = [
    "dom_permissions_enabled",
    "dom_notification_enabled",
    "dom_geolocation_enabled",
    "dom_async_clipboard_enabled",
    "dom_intersection_observer_enabled",
    "dom_web_animations_enabled",
    "dom_wakelock_enabled",
    "dom_fontface_enabled",
]


def call(base, method, path, body=None):
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(base + path, data=data, method=method, headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=150) as response:
        return json.load(response).get("value")


FIND = r"""
const sel = arguments[0];
window.__target = [...document.querySelectorAll(sel)].find(e => e.getBoundingClientRect().width > 0) || null;
return !!window.__target;
"""
LOOK = r"""
const d = e => e && e.tagName + (e.id ? '#' + e.id : '') + '.' + String(e.getAttribute('class') || '').slice(0, 90);
const info = e => { const c = getComputedStyle(e), r = e.getBoundingClientRect();
    return [d(e), [r.x, r.y, r.width, r.height].map(Math.round).join(','), c.display, c.position, 'z=' + c.zIndex,
        'op=' + c.opacity, c.visibility, 'pe=' + c.pointerEvents, 'tf=' + c.transform.slice(0, 40),
        'bg=' + c.backgroundColor, 'h=' + c.height + '/' + c.maxHeight, 'ov=' + c.overflow]; };
const chain = e => { const out = []; while (e && out.length < 14) { out.push(info(e)); e = e.parentElement || (e.getRootNode() || {}).host; } return out; };
const t = window.__target, r = t.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2;
const top = document.elementFromPoint(x, y);
const id = t.getAttribute('aria-controls');
const panel = id && document.getElementById(id);
let links = [];
if (panel) links = [...panel.querySelectorAll('a')].slice(0, 6).map(a => { const q = a.getBoundingClientRect();
    const hit = document.elementFromPoint(q.x + q.width / 2, q.y + q.height / 2);
    return [a.textContent.trim().slice(0, 30), Math.round(q.x), Math.round(q.y), a.contains(hit), d(hit)]; });
return { expanded: t.getAttribute('aria-expanded'), at: [x, y], covered: !t.contains(top),
    stack: document.elementsFromPoint(x, y).slice(0, 8).map(d), topChain: chain(top), targetChain: chain(t),
    topHtml: top && top.outerHTML.slice(0, 500), panelChain: panel ? chain(panel) : null, links,
    htmlClass: document.documentElement.className, bodyClass: document.body.className,
    bodyStyle: document.body.getAttribute('style'), seen: window.__seen };
"""
WATCH = r"""
window.__seen = [];
const d = e => e && (e.tagName || e.nodeName) + (e.id ? '#' + e.id : '') + '.' + String((e.getAttribute && e.getAttribute('class')) || '').slice(0, 60);
for (const type of ['pointerover', 'mouseover', 'mouseenter', 'pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click', 'keydown', 'focusin', 'focusout']) {
    window.addEventListener(type, e => { if (window.__seen.length < 80) window.__seen.push(type + ' ' + d(e.composedPath()[0])); }, true);
}
"""
SITES = {
    "github": ("https://github.com/", "button[data-telemetry-action$=toggle_dropdown]"),
    "cnn": ("https://www.cnn.com/", "#headerMenuIcon"),
}


def pointer(actions):
    return {"actions": [{"type": "pointer", "id": "m", "actions": actions}]}


STATE = r"""
const d = e => e && e.tagName + (e.id ? '#' + e.id : '') + '.' + String(e.getAttribute('class') || '').slice(0, 80);
const t = document.querySelector(arguments[0]);
const r = t.getBoundingClientRect();
const hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
const chain = []; for (let e = t; e; e = e.parentElement) chain.push(d(e) + ' pe=' + getComputedStyle(e).pointerEvents);
const id = t.getAttribute('aria-controls'); const panel = id && document.getElementById(id);
const links = panel ? [...panel.querySelectorAll('a')].slice(0, 8).map(a => { const q = a.getBoundingClientRect();
    const h = document.elementFromPoint(q.x + Math.min(q.width / 2, 20), q.y + q.height / 2);
    return [a.textContent.trim().slice(0, 20), Math.round(q.x), Math.round(q.y), a.contains(h), d(h)]; }) : null;
return { at: [Math.round(r.x + r.width / 2), Math.round(r.y + r.height / 2)], hit: d(hit), onTarget: t.contains(hit),
    expanded: t.getAttribute('aria-expanded'), chain, links, active: d(document.activeElement),
    filter: !!document.querySelector('.onetrust-pc-dark-filter') && getComputedStyle(document.querySelector('.onetrust-pc-dark-filter')).display,
    animations: document.getAnimations ? document.getAnimations().length : null };
"""


def visit(binary, name, url, selector, port, results):
    log = open(os.path.join(results, f"{name}.engine.log"), "w")
    command = [binary, "--headless", f"--webdriver={port}", "--window-size", "1280x800"]
    for pref in PREFS:
        command += ["--pref", pref]
    engine = subprocess.Popen(command + ["about:blank"], stdout=log, stderr=log)
    base = f"http://127.0.0.1:{port}"
    out = {}

    def script(source, *args):
        return call(base, "POST", session + "/execute/sync", {"script": source, "args": list(args)})

    def note(label, value):
        out[label] = value
        print(name, label, json.dumps(value), flush=True)

    def shot(label):
        started = time.time()
        try:
            data = call(base, "GET", session + "/screenshot")
            with open(os.path.join(results, f"{name}-{label}.png"), "wb") as file:
                file.write(base64.b64decode(data))
            note("shot " + label, f"ok {time.time() - started:.1f}s")
        except urllib.error.HTTPError as error:
            note("shot " + label, f"{error.code} {time.time() - started:.1f}s {error.read()[:600]!r}")

    def state(label):
        note(label, script(STATE, selector))
        shot(label)

    def click(target):
        x, y = script("const r = document.querySelector(arguments[0]).getBoundingClientRect();"
                      "return [Math.round(r.x + r.width / 2), Math.round(r.y + r.height / 2)];", target)
        call(base, "POST", session + "/actions", pointer([{"type": "pointerMove", "x": x, "y": y + 40}]))
        call(base, "POST", session + "/actions", pointer([{"type": "pointerMove", "x": x, "y": y}]))
        time.sleep(2)
        note("expanded on hover", script("return document.querySelector(arguments[0]).getAttribute('aria-expanded')", target))
        call(base, "POST", session + "/actions",
             pointer([{"type": "pointerDown", "button": 0}, {"type": "pointerUp", "button": 0}]))
        time.sleep(4)

    def key(value):
        call(base, "POST", session + "/actions", {"actions": [{"type": "key", "id": "k", "actions": [
            {"type": "keyDown", "value": value}, {"type": "keyUp", "value": value}]}]})
        time.sleep(2)

    try:
        for _ in range(100):
            try:
                call(base, "GET", "/status")
                break
            except OSError:
                time.sleep(0.3)
        session = "/session/" + call(base, "POST", "/session", {"capabilities": {"alwaysMatch": {}}})["sessionId"]
        call(base, "POST", session + "/timeouts", {"pageLoad": 90000, "script": 90000})
        call(base, "POST", session + "/url", {"url": url})
        time.sleep(30)
        state("loaded")
        if name == "cnn":
            sheets = script("return [...document.querySelectorAll('link[rel=stylesheet]')].map(l => l.href)")
            texts = script("return [...document.querySelectorAll('style')].map(s => s.textContent)")
            for href in sheets:
                try:
                    request = urllib.request.Request(href, headers={"User-Agent": "Mozilla/5.0"})
                    texts.append(urllib.request.urlopen(request, timeout=30).read().decode("utf-8", "replace"))
                except OSError as error:
                    note("sheet failed", [href, str(error)])
            rules = []
            for text in texts:
                for chunk in text.split("}"):
                    if "pointer-events" in chunk and "header" in chunk:
                        rules.append(chunk.strip()[-400:])
            note("pointer-events rules", sorted(set(rules))[:60])
            click("#onetrust-accept-btn-handler")
            time.sleep(8)
            state("accepted")
        click(selector)
        state("clicked")
        click(selector)
        state("clicked again")
        script("document.querySelector(arguments[0]).focus()", selector)
        key("\ue007")
        state("enter")
        key("\ue004")
        state("tab")
    except Exception as error:
        note("failed", str(error))
    finally:
        with open(os.path.join(results, f"{name}.json"), "w") as file:
            json.dump(out, file, indent=1)
        engine.kill()
        engine.wait()
        log.close()


binary, results = sys.argv[1], sys.argv[2]
for number, (name, (url, selector)) in enumerate(SITES.items()):
    visit(binary, name, url, selector, 7301 + number, results)


