// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! DOM changes that take a node from one document to another.
mod common;

use std::rc::Rc;

use servo::{JSValue, WebViewBuilder};

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

/// Runs `change` on a page with a second document (`other`, an empty frame of the same origin)
/// and `notStartedScript()`, a connected script that runs when a comment child of it is taken out.
/// What the change runs asks both documents for a box.
fn run_script_in_a_change_of_two_documents(change: &str) {
    runs(change, 1.0)
}

fn runs(change: &str, times: f64) {
    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .build();
    let script = format!(
        r#"
        const holder = document.body.appendChild(document.createElement("iframe"));
        window.other = holder.contentDocument;
        window.ran = 0;
        window.ask = () => {{
            document.body.getBoundingClientRect();
            other.body.getBoundingClientRect();
            ran++;
        }};
        const notStartedScript = () => {{
            const script = document.createElement("script");
            script.type = "text/plain";
            const comment = document.createComment("");
            script.append("window.ask();", comment);
            document.body.appendChild(script);
            script.removeAttribute("type");
            return comment;
        }};
        {change};
        ran
        "#
    );
    let result = evaluate_javascript(&servo_test, webview, script);
    assert_eq!(result, Ok(JSValue::Number(times)));
}

#[test]
fn test_two_documents_insert_frame_into_the_other() {
    run_script_in_a_change_of_two_documents(
        "const frame = document.createElement('iframe'); frame.onload = ask; \
         other.body.appendChild(frame)",
    );
}

#[test]
fn test_two_documents_insert_frame_from_the_other() {
    run_script_in_a_change_of_two_documents(
        "const frame = other.createElement('iframe'); frame.onload = ask; \
         document.body.appendChild(frame)",
    );
}

#[test]
fn test_two_documents_adopt() {
    run_script_in_a_change_of_two_documents("other.adoptNode(notStartedScript())");
}

#[test]
fn test_two_documents_insert() {
    run_script_in_a_change_of_two_documents("other.body.appendChild(notStartedScript())");
}

#[test]
fn test_two_documents_replace_all() {
    run_script_in_a_change_of_two_documents("other.body.replaceChildren(notStartedScript())");
}

#[test]
fn test_two_documents_replace_child() {
    runs(
        "const c = other.body.appendChild(other.createElement('p')); other.body.replaceChild(notStartedScript(), c)",
        1.0,
    );
}

#[test]
fn test_two_documents_replace_child_frame() {
    runs(
        "const frame = document.createElement('iframe'); frame.onload = ask; const c = other.body.appendChild(other.createElement('p')); other.body.replaceChild(frame, c)",
        1.0,
    );
}

#[test]
fn test_two_documents_replace_with() {
    runs(
        "const c = other.body.appendChild(other.createElement('p')); c.replaceWith(notStartedScript())",
        1.0,
    );
}

#[test]
fn test_two_documents_fragment() {
    runs(
        "const frame = document.createElement('iframe'); frame.onload = ask; const f = document.createDocumentFragment(); f.append(frame); other.body.appendChild(f)",
        1.0,
    );
}

#[test]
fn test_two_documents_replace_children_frame() {
    runs(
        "const frame = document.createElement('iframe'); frame.onload = ask; other.body.replaceChildren(frame)",
        1.0,
    );
}

#[test]
fn test_two_documents_replace_children_frame_back() {
    runs(
        "const frame = other.createElement('iframe'); frame.onload = ask; const d = document.body.appendChild(document.createElement('div')); d.replaceChildren(frame)",
        1.0,
    );
}

#[test]
fn test_two_documents_replace_children_both() {
    runs(
        "const frame = document.createElement('iframe'); frame.onload = ask; other.body.replaceChildren(notStartedScript(), frame)",
        2.0,
    );
}

#[test]
fn test_two_documents_shadow() {
    runs(
        "const frame = document.createElement('iframe'); frame.onload = ask; const h = other.body.appendChild(other.createElement('div')); h.attachShadow({mode:'open'}).appendChild(frame)",
        1.0,
    );
}

#[test]
fn test_two_documents_range() {
    runs(
        "const frame = document.createElement('iframe'); frame.onload = ask; const r = other.createRange(); r.selectNodeContents(other.body); r.insertNode(frame)",
        1.0,
    );
}

#[test]
fn test_two_documents_template() {
    runs(
        "const t = document.createElement('template'); t.content.appendChild(notStartedScript())",
        1.0,
    );
}

#[test]
fn test_two_documents_nested() {
    runs(
        "const back = other.createElement('iframe'); back.onload = ask; const frame = document.createElement('iframe'); frame.onload = () => { ask(); document.body.appendChild(back); ask(); }; other.body.appendChild(frame)",
        3.0,
    );
}

#[test]
fn test_two_documents_move_whole_frame() {
    runs(
        "const frame = document.createElement('iframe'); frame.onload = ask; document.body.appendChild(frame); other.body.appendChild(frame)",
        2.0,
    );
}
