# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of
# the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

import json
import os
import subprocess
import sys
import time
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
SITES = {
    "https://github.com/": r"^(product|products|platform)\b",
    "https://www.cnn.com/": r"menu",
}
FIND = r"""
const re = new RegExp(arguments[0], 'i');
const all = [...document.querySelectorAll('button,summary,[role=button],[aria-expanded]')];
const hit = all.filter(e => re.test((e.textContent || '').trim()) || re.test(e.getAttribute('aria-label') || '')
    || re.test(e.id || ''));
const shown = hit.filter(e => e.getBoundingClientRect().width > 0 && e.getBoundingClientRect().height > 0);
window.__target = shown[0] || null;
const d = e => e ? e.tagName + '#' + e.id + '.' + String(e.getAttribute('class') || '').slice(0, 80) : null;
window.__describe = d;
return {
    title: document.title, readyState: document.readyState, elements: document.getElementsByTagName('*').length,
    matches: hit.length,
    candidates: shown.slice(0, 4).map(e => { const r = e.getBoundingClientRect(); const top = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
        return { html: e.outerHTML.slice(0, 400), rect: [r.x, r.y, r.width, r.height],        atCentre: d(top), inside: e.contains(top) }; }),
};
"""
WATCH = r"""
const probe = (window.__probe = { errors: [], console: [] });
const short = v => String((v && (v.stack || v.message)) || v).slice(0, 400);
window.addEventListener('error', e => probe.errors.push(short(e.error || e.message) + ' @ ' + e.filename + ':' + e.lineno));
window.addEventListener('unhandledrejection', e => probe.errors.push('rejection ' + short(e.reason)));
for (const level of ['error', 'warn']) {
    const old = console[level];
    console[level] = (...args) => { if (probe.console.length < 60) probe.console.push(level + ' ' + args.map(short).join(' ')); return old.apply(console, args); };
}
window.__seen = { events: [], changes: [] };
const s = window.__seen, d = window.__describe;
for (const type of ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click', 'keydown', 'keyup', 'focusin', 'toggle']) {
    window.addEventListener(type, e => { setTimeout(() => s.events.push([type, d(e.composedPath()[0]), 'prevented=' + e.defaultPrevented]), 0); }, true);
}
new MutationObserver(list => { for (const m of list) { if (s.changes.length < 60 && m.type === 'attributes')
    s.changes.push([d(m.target), m.attributeName, String(m.target.getAttribute(m.attributeName)).slice(0, 120)]);
    else if (s.changes.length < 60 && m.addedNodes.length) s.changes.push([d(m.target), 'added', m.addedNodes.length]); } })
    .observe(document.documentElement, { subtree: true, attributes: true, childList: true });
"""
STATE = r"""
const t = window.__target, d = window.__describe;
const box = e => { const c = getComputedStyle(e), r = e.getBoundingClientRect();
    return { el: d(e), display: c.display, visibility: c.visibility, opacity: c.opacity, transform: c.transform,
        position: c.position, height: c.height, maxHeight: c.maxHeight, overflow: c.overflow, zIndex: c.zIndex,
        rect: [r.x, r.y, r.width, r.height] }; };
const id = t && (t.getAttribute('aria-controls') || t.getAttribute('popovertarget'));
const near = [];
if (t) { let n = t.nextElementSibling; while (n && near.length < 3) { near.push(box(n)); n = n.nextElementSibling; } }
const menus = [...document.querySelectorAll('[class*=dropdown i],[class*=subnav i],[class*=drawer i],[id*=menu i]')].slice(0, 6).map(box);
return { expanded: t && t.getAttribute('aria-expanded'), targetConnected: t && t.isConnected,
    controlled: id && document.getElementById(id) ? box(document.getElementById(id)) : null,
    siblings: near, menus, active: d(document.activeElement), seen: window.__seen,
    errors: (window.__probe || {}).errors, console: (window.__probe || {}).console };
"""
HAS = r"""
const has = s => { try { return CSS.supports('selector(' + s + ')'); } catch (e) { return String(e); } };
return {
    popover: 'popover' in HTMLElement.prototype, showPopover: typeof HTMLElement.prototype.showPopover,
    showModal: typeof (window.HTMLDialogElement || {prototype: {}}).prototype.showModal,
    has: has('a:has(b)'), popoverOpen: has(':popover-open'), focusVisible: has(':focus-visible'), focusWithin: has(':focus-within'),
    PointerEvent: typeof PointerEvent, ResizeObserver: typeof ResizeObserver, IntersectionObserver: typeof IntersectionObserver,
    ElementInternals: typeof ElementInternals, requestIdleCallback: typeof requestIdleCallback, inert: 'inert' in HTMLElement.prototype,
    checkVisibility: typeof Element.prototype.checkVisibility, adopted: 'adoptedStyleSheets' in document,
    animate: typeof Element.prototype.animate, matchMedia: typeof matchMedia, scrollLock: typeof Element.prototype.scrollTo,
    userAgent: navigator.userAgent,
};
"""


def call(base, method, path, body=None):
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(base + path, data=data, method=method, headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=150) as response:
        return json.load(response).get("value")


def visit(binary, url, pattern, port, results):
    name = url.split("//")[1].strip("/").replace("www.", "")
    log = open(os.path.join(results, name + ".engine.log"), "w")
    command = [binary, "--headless", f"--webdriver={port}", "--window-size", "1280x800"]
    for pref in PREFS:
        command += ["--pref", pref]
    engine = subprocess.Popen(command + ["about:blank"], stdout=log, stderr=log)
    base = f"http://127.0.0.1:{port}"
    out = {}

    def script(source, *args):
        return call(base, "POST", session + "/execute/sync", {"script": source, "args": list(args)})

    def step(key, function):
        try:
            out[key] = function()
        except Exception as error:
            detail = error.read().decode()[:600] if hasattr(error, "read") else ""
            out[key] = f"FAILED {error} {detail}"
        print(name, key, json.dumps(out[key]), flush=True)

    try:
        for _ in range(100):
            try:
                call(base, "GET", "/status")
                break
            except OSError:
                time.sleep(0.3)
        session = "/session/" + call(base, "POST", "/session", {"capabilities": {"alwaysMatch": {}}})["sessionId"]
        call(base, "POST", session + "/timeouts", {"pageLoad": 90000, "script": 90000})
        step("load", lambda: call(base, "POST", session + "/url", {"url": url}))
        time.sleep(30)
        step("capabilities", lambda: script(HAS))
        step("find", lambda: script(FIND, pattern))
        step("watch", lambda: script(WATCH))
        step("before", lambda: script(STATE))

        def pointer():
            x, y = script(
                "const r = window.__target.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2];"
            )
            actions = [
                {"type": "pointerMove", "x": int(x), "y": int(y)},
                {"type": "pointerDown", "button": 0},
                {"type": "pointerUp", "button": 0},
            ]
            call(base, "POST", session + "/actions", {"actions": [{"type": "pointer", "id": "m", "actions": actions}]})
            time.sleep(4)
            return script(STATE)

        step("after_pointer", pointer)

        def keyboard():
            script("window.__seen.events.length = 0; window.__seen.changes.length = 0; window.__target.focus();")
            actions = [{"type": "keyDown", "value": "\ue007"}, {"type": "keyUp", "value": "\ue007"}]
            call(base, "POST", session + "/actions", {"actions": [{"type": "key", "id": "k", "actions": actions}]})
            time.sleep(4)
            return script(STATE)

        step("after_enter", keyboard)
    finally:
        with open(os.path.join(results, name + ".json"), "w") as file:
            json.dump(out, file, indent=1)
        engine.kill()
        engine.wait()
        log.close()
        with open(log.name) as file:
            lines = [line[:500] for line in file if any(w in line for w in ("rror", "anic", "WARN", "warn"))]
        print(name, "engine log:\n" + "".join(lines[:60]), flush=True)


binary, results = sys.argv[1], sys.argv[2]
for number, (url, pattern) in enumerate(SITES.items()):
    visit(binary, url, pattern, 7100 + number, results)
