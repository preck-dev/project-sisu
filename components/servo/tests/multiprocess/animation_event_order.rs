// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The events of CSS animations, CSS transitions and `Animation` objects come in one order:
//! by the time at which they were due, then by composite order (issue #1230).
//! <https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events>

use std::rc::Rc;
use std::time::Duration;

use servo::{JSValue, PrefValue, WebView, WebViewBuilder};
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

tests![
    test_animation_events_come_by_the_time_at_which_they_were_due,
    test_animation_events_of_one_time_come_in_tree_order,
    test_animation_events_of_one_time_come_by_kind,
    test_animation_cancel_events_come_in_composite_order,
    test_animation_cancel_does_not_start_the_transition_again,
    test_animation_finish_keeps_the_composite_order_of_transitions,
    test_an_animation_event_caused_by_a_listener_waits_for_the_next_frame,
];

/// `note` writes down every event of an animation or transition that reaches `target`.
/// `late` keeps the page from rendering until all that is short has ended, so that one
/// rendering update finds all of it due.
const PAGE: &str = "<style>\
  @keyframes k { from { opacity: 0.5 } to { opacity: 0.5 } }\
  @keyframes l { from { color: red } to { color: red } }\
</style><body><script>\
  window.log = [];\
  window.note = target => {\
    for (const type of ['animationstart', 'animationend', 'animationcancel',\
        'transitionrun', 'transitionstart', 'transitionend', 'transitioncancel'])\
      target.addEventListener(type, e => log.push(\
        `${type} ${e.target.id}${e.pseudoElement} ${e.animationName ?? e.propertyName}`));\
  };\
  note(window);\
  window.element = (id, parent = document.body) => {\
    const element = parent.appendChild(document.createElement('div'));\
    element.id = id;\
    return element;\
  };\
  window.late = () => { const t = performance.now(); while (performance.now() - t < 600); };\
  window.script = (element, duration, name) => {\
    const animation = element.animate([{ opacity: 0.5 }, { opacity: 0.5 }], duration);\
    animation.startTime = document.timeline.currentTime;\
    animation.onfinish = () => log.push(`finish ${name}`);\
    return animation;\
  };\
</script>";

struct Page {
    servo_test: ServoTest,
    webview: WebView,
}

impl Page {
    fn new() -> Page {
        let servo_test = ServoTest::new();
        // For `getAnimations`.
        servo_test
            .servo()
            .set_preference("dom_web_animations_enabled", PrefValue::Bool(true));
        // Before the test runner's limit, so that a wait that hangs says what it waits for.
        servo_test.set_deadline(Duration::from_secs(20));
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let url = format!("data:text/html,<!DOCTYPE html>{}", PAGE.replace('#', "%23"));
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(&url).unwrap())
            .build();
        show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
        Page {
            servo_test,
            webview,
        }
    }

    fn run(&self, script: &str) -> String {
        let script = format!("String((() => {{ {script} }})())");
        match evaluate_javascript(&self.servo_test, self.webview.clone(), &script) {
            Ok(JSValue::String(value)) => value,
            other => panic!("{script}: {other:?}"),
        }
    }

    /// Waits until `count` events are written down, and gives them all.
    fn log(&self, count: usize) -> Vec<String> {
        self.servo_test.spin_for(
            || {
                format!(
                    "{count} events, there are: {}",
                    self.run("return log.join('; ')")
                )
            },
            || self.run(&format!("return log.length >= {count}")) != "true",
        );
        self.run("return log.join(';')")
            .split(';')
            .map(str::to_owned)
            .collect()
    }
}

fn test_animation_events_come_by_the_time_at_which_they_were_due() {
    let page = Page::new();
    // The later an element is in the tree, the sooner its animation ends. The negative delay
    // of `e0`, and that of the transition of `u`, does not put a start before it was made.
    page.run(
        "const [e1, e2, e3, t, u, e0, s] =\
            ['e1', 'e2', 'e3', 't', 'u', 'e0', 's'].map(id => element(id));\
        t.style.cssText = 'margin-left: 0px; transition: margin-left 0.25s';\
        u.style.cssText = 'margin-left: 0px; transition: margin-left 1000s -500s';\
        t.offsetWidth;\
        script(s, 350, 'first');\
        script(s, 150, 'second');\
        e1.style.animation = 'k 0.3s';\
        e2.style.animation = 'k 0.2s';\
        e3.style.animation = 'k 0.1s';\
        e0.style.animation = 'k 1000s -500s';\
        t.style.marginLeft = '10px';\
        u.style.marginLeft = '10px';\
        t.offsetWidth;\
        late();",
    );
    assert_eq!(
        page.log(14),
        [
            "transitionrun t margin-left",
            "transitionstart t margin-left",
            "transitionrun u margin-left",
            "transitionstart u margin-left",
            "animationstart e1 k",
            "animationstart e2 k",
            "animationstart e3 k",
            "animationstart e0 k",
            "animationend e3 k",
            "finish second",
            "animationend e2 k",
            "transitionend t margin-left",
            "animationend e1 k",
            "finish first",
        ]
    );
}

fn test_animation_events_of_one_time_come_in_tree_order() {
    let page = Page::new();
    // The tree: `p` (with `::before`, `::after` and the child `c`), the host, with `s` in its
    // shadow tree and `d` below itself, then `q`. The elements are animated last first.
    page.run(
        "const p = element('p'), c = element('c', p), host = element('host'),\
            d = element('d', host), q = element('q');\
        const root = host.attachShadow({ mode: 'open' });\
        root.innerHTML = '<style>@keyframes k { from { opacity: 0.5 } to { opacity: 0.5 } }\
            </style><div id=s></div><slot></slot>';\
        const s = root.getElementById('s');\
        note(s);\
        const style = document.head.appendChild(document.createElement('style'));\
        style.textContent = '#p::before, #p::after { content: \"\" }\
            #p.go::after, #p.go::before { animation: k 0.1s }';\
        document.body.offsetWidth;\
        for (const e of [q, d, s, c]) e.style.animation = 'k 0.1s';\
        p.style.animation = 'l 0.1s, k 0.1s';\
        p.className = 'go';\
        document.body.offsetWidth;\
        late();",
    );
    let order = [
        "p l",
        "p k",
        "p::before k",
        "p::after k",
        "c k",
        "s k",
        "d k",
        "q k",
    ];
    let expected: Vec<String> = ["animationstart", "animationend"]
        .iter()
        .flat_map(|kind| order.iter().map(move |event| format!("{kind} {event}")))
        .collect();
    assert_eq!(page.log(16), expected);
}

/// An element with a transition, a CSS animation and a script animation, made in the reverse
/// order of their classes, and `animations` with the three in composite order. `note_on` writes
/// down their own events.
fn three_kinds(duration: &str) -> String {
    format!(
        "const x = element('x');\
        x.style.marginLeft = '0px';\
        x.offsetWidth;\
        const made = script(x, {duration} * 1000, 'script');\
        x.style.animation = 'k {duration}s';\
        x.style.transition = 'margin-left {duration}s';\
        x.style.marginLeft = '10px';\
        const animations = x.getAnimations();\
        const names = ['transition', 'animation', 'script'];\
        const note_on = type => animations.forEach((animation, i) =>\
            animation['on' + type] = () => log.push(`${{type}} ${{names[i]}}`));"
    )
}

fn test_animation_events_of_one_time_come_by_kind() {
    let page = Page::new();
    page.run(&format!(
        "{} note_on('finish'); late();",
        three_kinds("0.1")
    ));
    assert_eq!(
        page.log(8),
        [
            "transitionrun x margin-left",
            "transitionstart x margin-left",
            "animationstart x k",
            "finish transition",
            "finish animation",
            "finish script",
            "transitionend x margin-left",
            "animationend x k",
        ]
    );
}

/// As `Sorts cancel events by composite order` of `update-and-send-events.html`.
fn test_animation_cancel_events_come_in_composite_order() {
    let page = Page::new();
    page.run(&format!(
        "{} note_on('cancel');\
        Promise.all(animations.map(animation => animation.ready)).then(() => {{\
            let rejected = 0;\
            for (const animation of animations) animation.finished.catch(() => rejected++);\
            for (const animation of [...animations].reverse()) animation.cancel();\
            Promise.resolve().then(() => window.rejected = rejected);\
            requestAnimationFrame(() => window.seen = log.filter(e => e.includes('cancel')));\
        }});",
        three_kinds("100")
    ));
    page.servo_test.spin_for(
        || "the frame after the cancel".to_owned(),
        || page.run("return window.seen !== undefined") != "true",
    );
    // The promises are rejected by the calls, not by the next rendering update.
    assert_eq!(page.run("return rejected"), "3");
    assert_eq!(
        page.run("return seen.join(';')"),
        "cancel transition;cancel animation;cancel script;\
         transitioncancel x margin-left;animationcancel x k"
    );
}

fn test_animation_cancel_does_not_start_the_transition_again() {
    let page = Page::new();
    page.run(
        "const x = element('x');\
        x.style.cssText = 'margin-left: 0px; transition: margin-left 100s';\
        x.offsetWidth;\
        x.style.marginLeft = '10px';",
    );
    page.log(2);
    page.run(
        "const x = document.getElementById('x');\
        x.getAnimations()[0].cancel();\
        x.style.transition = 'none';\
        requestAnimationFrame(() => requestAnimationFrame(() => window.seen = true));",
    );
    page.servo_test.spin_for(
        || "two frames after the cancel".to_owned(),
        || page.run("return window.seen === true") != "true",
    );
    assert_eq!(
        page.run("return log.join(';')"),
        "transitionrun x margin-left;transitionstart x margin-left;\
         transitioncancel x margin-left"
    );
}

/// Two transitions of one change of style have one generation, so they come by property name,
/// also when a script finishes them.
fn test_animation_finish_keeps_the_composite_order_of_transitions() {
    let page = Page::new();
    page.run(
        "const x = element('x');\
        x.style.cssText = 'margin-left: 0px; color: black;\
            transition: color 100s, margin-left 200s';\
        x.offsetWidth;\
        x.style.color = 'red';\
        x.style.marginLeft = '10px';\
        window.finished = [];\
        for (const animation of x.getAnimations().reverse()) {\
            animation.onfinish = () => finished.push(animation.transitionProperty);\
            animation.finish();\
        }",
    );
    page.servo_test.spin_for(
        || "two finish events".to_owned(),
        || page.run("return finished.length === 2") != "true",
    );
    assert_eq!(page.run("return finished.join(';')"), "color;margin-left");
}

/// As `Queues a cancel event in transitionstart event callback` of the same file.
fn test_an_animation_event_caused_by_a_listener_waits_for_the_next_frame() {
    let page = Page::new();
    page.run(
        "const x = element('x');\
        const animation = x.animate(null, 100000);\
        let canceled = false;\
        animation.oncancel = () => canceled = true;\
        x.addEventListener('animationstart', () => {\
            animation.cancel();\
            requestAnimationFrame(() => {\
                const first = canceled;\
                requestAnimationFrame(() => window.seen = `${first} ${canceled}`);\
            });\
        });\
        x.style.animation = 'k 100s';",
    );
    page.servo_test.spin_for(
        || "two frames after the start".to_owned(),
        || page.run("return window.seen !== undefined") != "true",
    );
    assert_eq!(page.run("return seen"), "false true");
}
