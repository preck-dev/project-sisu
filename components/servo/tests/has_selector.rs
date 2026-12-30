/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The selector `:has()`, and that the page follows its changes.
//! <https://drafts.csswg.org/selectors-4/#relational>
//!
//! Every target has `z-index: 0` until the rule with `:has()` of its group matches, and then 1.
use std::rc::Rc;

use servo::{InputEvent, JSValue, MouseButton, MouseMoveEvent, WebView, WebViewBuilder};
use url::Url;
use webrender_api::units::DevicePoint;

use crate::common::{
    ServoTest, WebViewDelegateImpl, click_at_point, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

/// Puts `body` with `style` into a page and returns a function that runs a script in it.
/// Neither may hold a `#` or a `%`.
fn open(style: &str, body: &str) -> (ServoTest, WebView) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = servo::Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_adoptedstylesheet_enabled = true;
        builder.preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let page = format!(
        "data:text/html,<!DOCTYPE html><style>.t {{ z-index: 0 }} {style}</style>\
         <body>{body}<script>\
         function q(s) {{ return document.querySelector(s) }} \
         function z(...s) {{ return s.map(s => getComputedStyle(q(s)).zIndex).join('') }} \
         function el(c) {{ const e = document.createElement('div'); e.className = c; return e }}\
         </script>"
    );
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(&page).unwrap())
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
    (servo_test, webview)
}

/// Runs each script in turn. It must return the string beside it.
fn check(servo_test: &ServoTest, webview: &WebView, steps: &[(&str, &str)]) {
    for (script, expected) in steps {
        assert_eq!(
            evaluate_javascript(servo_test, webview.clone(), script),
            Ok(JSValue::String((*expected).into())),
            "{script}"
        );
    }
}

#[test]
fn test_has_in_scripts() {
    let (servo_test, webview) = open("", "<div class=a><p class=b><i class=c></i></p></div>");
    check(
        &servo_test,
        &webview,
        &[
            ("String(CSS.supports('selector(:has(a))'))", "true"),
            ("q('div:has(.c)').className", "a"),
            ("String(q('.a').matches(':has(> .b)'))", "true"),
            ("String(q('.a').matches(':has(> .c)'))", "false"),
            ("q('.c').closest(':has(> .c)').className", "b"),
            (
                "String(document.querySelectorAll(':not(:has(*))').length > 0)",
                "true",
            ),
        ],
    );
}

#[test]
fn test_has_follows_attributes_and_classes() {
    let (servo_test, webview) = open(
        ".attr:has([data-x]) .t, .cls:has(.on) .t, .id:has([id=k]) .t { z-index: 1 } \
         .not:not(:has(.y)) .t, .is:is(:has(.y), .none) .t { z-index: 1 }",
        "<div class=attr><i></i><b class=t></b></div>\
         <div class=cls><i></i><b class=t></b></div>\
         <div class=id><i></i><b class=t></b></div>\
         <div class=not><i></i><b class=t></b></div>\
         <div class=is><i></i><b class=t></b></div>",
    );
    let all = "z('.attr .t', '.cls .t', '.id .t', '.not .t', '.is .t')";
    check(
        &servo_test,
        &webview,
        &[
            (all, "00010"),
            (
                &format!("q('.attr i').setAttribute('data-x', ''); {all}"),
                "10010",
            ),
            (&format!("q('.cls i').className = 'on'; {all}"), "11010"),
            (&format!("q('.id i').id = 'k'; {all}"), "11110"),
            (&format!("q('.not i').className = 'y'; {all}"), "11100"),
            (&format!("q('.is i').className = 'y'; {all}"), "11101"),
            (
                &format!(
                    "q('.attr i').removeAttribute('data-x'); q('.cls i').className = ''; \
                     q('.id i').id = ''; q('.not i').className = ''; q('.is i').className = ''; \
                     {all}"
                ),
                "00010",
            ),
        ],
    );
}

#[test]
fn test_has_follows_the_tree() {
    let (servo_test, webview) = open(
        ".child:has(> .new) .t, .deep:has(.new) .t, .next:has(+ .new), .later:has(~ .new) \
         { z-index: 1 } \
         .from:has(.m) .t, .to:has(.m) .t { z-index: 1 } \
         .empty:has(> i:empty) .t, .nth:has(> i:nth-child(2)) .t { z-index: 1 } \
         .last:has(> .n:last-child) .t { z-index: 1 }",
        "<div class=child><b class=t></b></div>\
         <div class=deep><i></i><b class=t></b></div>\
         <div class=sibs><b class='next t'></b></div>\
         <div class=sibs2><b class='later t'></b><i></i></div>\
         <div class=from><i class=m></i><b class=t></b></div><div class=to><b class=t></b></div>\
         <div class=empty><i></i><b class=t></b></div>\
         <div class=nth><b class=t></b><i></i></div>\
         <div class=last><b class=t></b><u class=n></u></div>",
    );
    check(
        &servo_test,
        &webview,
        &[
            // Added and removed.
            ("z('.child .t', '.deep .t')", "00"),
            (
                "q('.child').append(el('new')); q('.deep i').append(el('new')); \
                 z('.child .t', '.deep .t')",
                "11",
            ),
            (
                "q('.child .new').remove(); q('.deep .new').remove(); z('.child .t', '.deep .t')",
                "00",
            ),
            // Siblings.
            ("z('.next', '.later')", "00"),
            (
                "q('.sibs').append(el('new')); q('.sibs2').append(el('new')); z('.next', '.later')",
                "11",
            ),
            (
                "q('.next').after(el('between')); z('.next', '.later')",
                "01",
            ),
            ("q('.between').remove(); z('.next', '.later')", "11"),
            (
                "q('.sibs .new').remove(); q('.sibs2 .new').remove(); z('.next', '.later')",
                "00",
            ),
            // Moved, with and without a new start of its life in the tree.
            ("z('.from .t', '.to .t')", "10"),
            ("q('.to').append(q('.m')); z('.from .t', '.to .t')", "01"),
            (
                "q('.from').moveBefore(q('.m'), null); z('.from .t', '.to .t')",
                "10",
            ),
            // Pseudo-classes of the tree and of the contents.
            ("z('.empty .t', '.nth .t', '.last .t')", "111"),
            ("q('.empty i').append('text'); z('.empty .t')", "0"),
            ("q('.empty i').textContent = ''; z('.empty .t')", "1"),
            ("q('.nth').prepend(el('first')); z('.nth .t')", "0"),
            ("q('.first').remove(); z('.nth .t')", "1"),
            ("q('.last').append(el('after')); z('.last .t')", "0"),
            ("q('.after').remove(); z('.last .t')", "1"),
        ],
    );
}

#[test]
fn test_has_follows_states() {
    let (servo_test, webview) = open(
        ".chk:has(:checked) .t, .foc:has(:focus) .t, .hidden:has(:checked) .t, \
         .hidden:has([data-x]) .u { z-index: 1 } \
         .hov:has(i:hover) .t { z-index: 1 } \
         .hov i { position: fixed; left: 0; top: 0; width: 50px; height: 50px }",
        "<div class=hov><i></i><b class=t></b></div>\
         <div class=chk><input type=checkbox><b class=t></b></div>\
         <div class=foc><input><b class=t></b></div>\
         <div class=hidden><div style='display: none'><input type=checkbox></div>\
         <b class=t></b><b class='u t'></b></div>",
    );
    check(
        &servo_test,
        &webview,
        &[
            (
                "z('.chk .t', '.foc .t', '.hidden .t', '.hidden .u')",
                "0000",
            ),
            ("q('.chk input').checked = true; z('.chk .t')", "1"),
            ("q('.chk input').checked = false; z('.chk .t')", "0"),
            ("q('.foc input').focus(); z('.foc .t')", "1"),
            ("q('.foc input').blur(); z('.foc .t')", "0"),
            // What changes is not styled itself.
            ("q('.hidden input').checked = true; z('.hidden .t')", "1"),
            ("q('.hidden input').checked = false; z('.hidden .t')", "0"),
            (
                "q('.hidden input').setAttribute('data-x', ''); z('.hidden .u')",
                "1",
            ),
            ("z('.hov .t')", "0"),
        ],
    );

    let hovered = |expected: &str| {
        let value = evaluate_javascript(&servo_test, webview.clone(), "z('.hov .t')");
        value != Ok(JSValue::String(expected.into()))
    };
    for (x, expected) in [(10., "1"), (200., "0")] {
        webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
            DevicePoint::new(x, x).into(),
        )));
        servo_test.spin(|| hovered(expected));
    }
}

/// The page of the issue: a rule for what has nothing of a kind.
#[test]
fn test_has_in_not_behind_a_sibling_combinator() {
    let (servo_test, webview) = open(
        ".a ~ .a .t:not(:has(.y)) { z-index: 1 }",
        "<div class=a><div class=t><p class=y>one</p></div></div>\
         <div class=a><div class=t>two</div></div>",
    );
    check(
        &servo_test,
        &webview,
        &[
            ("z('.a .t', '.a ~ .a .t')", "01"),
            ("q('.a ~ .a .t').append(el('y')); z('.a ~ .a .t')", "0"),
            ("q('.a ~ .a .y').remove(); z('.a ~ .a .t')", "1"),
        ],
    );
}

/// A sibling combinator inside `:is()` can reach siblings of what holds the anchor, and nothing
/// marks those.
#[test]
fn test_has_follows_siblings_outside_of_the_anchor() {
    let (servo_test, webview) = open(
        ".p:has(.d:is(.a + .b .d)) .t, .n:has(.d:not(.a + .b .d)) .t, \
         .m:has(.d:is(:is(.a + .b) .d)) .t { z-index: 1 }",
        "<div><div class=b><div class=p><i class=d></i><b class=t></b></div></div></div>\
         <div><div class=b><div class=n><i class=d></i><b class=t></b></div></div></div>\
         <div><div class=b><div class=m><i class=d></i><b class=t></b></div></div></div>",
    );
    check(
        &servo_test,
        &webview,
        &[
            ("z('.p .t', '.n .t', '.m .t')", "010"),
            (
                "document.querySelectorAll('.b').forEach(b => b.before(el('a'))); \
                 z('.p .t', '.n .t', '.m .t')",
                "101",
            ),
            (
                "document.querySelectorAll('.a').forEach(a => a.after(el('between'))); \
                 z('.p .t', '.n .t', '.m .t')",
                "010",
            ),
            (
                "document.querySelectorAll('.between').forEach(e => e.remove()); \
                 z('.p .t', '.n .t', '.m .t')",
                "101",
            ),
            (
                "document.querySelectorAll('.a').forEach(a => a.remove()); \
                 z('.p .t', '.n .t', '.m .t')",
                "010",
            ),
        ],
    );
}

/// `:host:has()` asks what the shadow tree holds.
#[test]
fn test_has_on_a_shadow_host() {
    let (servo_test, webview) = open("", "<div class=one></div><div class=two></div>");
    check(
        &servo_test,
        &webview,
        &[
            (
                "window.roots = ['.one', '.two'].map(c => q(c).attachShadow({mode: 'open'})); \
                 for (const r of roots) r.innerHTML = '<style>:host { z-index: 0 } \
                 .t { z-index: 0 } :host:has(.q) { z-index: 1 } :host:has(> .c) .t { z-index: 1 } \
                 :has(.q) .u { z-index: 1 }</style><div class=p></div><b class=t></b>\
                 <b class=\"u t\"></b>'; \
                 window.s = () => roots.map(r => getComputedStyle(r.host).zIndex \
                 + getComputedStyle(r.querySelector('.t')).zIndex \
                 + getComputedStyle(r.querySelector('.u')).zIndex).join(' '); s()",
                "000 000",
            ),
            // A class deep in the shadow tree, then taken away.
            (
                "roots[0].querySelector('.p').append(el('x')); \
                 roots[0].querySelector('.x').className = 'q'; s()",
                "100 000",
            ),
            (
                "roots[0].querySelector('.q').className = ''; s()",
                "000 000",
            ),
            // Put before everything in the shadow root: no sibling before it has a mark.
            ("roots[1].prepend(el('q')); s()", "000 100"),
            ("roots[1].querySelector('.q').remove(); s()", "000 000"),
            // Added to and removed from the shadow root itself.
            ("roots[1].append(el('q')); s()", "000 100"),
            ("roots[1].querySelector('.q').remove(); s()", "000 000"),
            // `.u` is a `.t` too, so this rule reaches both.
            ("roots[1].append(el('c')); s()", "000 011"),
            (
                "roots[1].querySelector('.c').className = ''; s()",
                "000 000",
            ),
            // The light tree of the host is not what it has.
            ("q('.one').append(el('q')); s()", "000 000"),
            // A change of the shadow root's children styles the host again, not what is below
            // it. No sibling before the first child has a mark, so only the host's mark counts.
            ("roots[1].prepend(el('c')); s()", "000 011"),
            ("roots[1].querySelector('.c').remove(); s()", "000 000"),
        ],
    );
}

/// `:is()` inside `:host:has()`: the way from the changed element to the host goes through the
/// inner selector.
#[test]
fn test_has_on_a_shadow_host_through_is() {
    let (servo_test, webview) = open("", "<div class=one></div>");
    check(
        &servo_test,
        &webview,
        &[
            (
                "window.root = q('.one').attachShadow({mode: 'open'}); \
                 root.innerHTML = '<style>:host { z-index: 0 } .t, .u { z-index: 0 } \
                 :host:has(:is(.a .b)) { z-index: 1 } :host:has(:is(.a .b)) .t { z-index: 1 } \
                 :host:has(:is(.q)) .u { z-index: 1 }</style>\
                 <div class=p><i class=b></i></div><b class=t></b><b class=u></b>'; \
                 window.s = () => [root.host, root.querySelector('.t'), root.querySelector('.u')]\
                 .map(e => getComputedStyle(e).zIndex).join(''); s()",
                "000",
            ),
            ("root.querySelector('.p').classList.add('a'); s()", "110"),
            ("root.querySelector('.p').classList.remove('a'); s()", "000"),
            ("root.querySelector('i').classList.add('q'); s()", "001"),
            ("root.querySelector('i').classList.remove('q'); s()", "000"),
        ],
    );
}

/// One sheet in the document and in the shadow tree: from inside, the host has what its shadow
/// root holds, from outside what it holds itself. Neither answer may stand for the other.
#[test]
fn test_has_on_a_shadow_host_with_a_shared_sheet() {
    let (servo_test, webview) = open("", "<div id=h><div class=c></div></div>");
    check(
        &servo_test,
        &webview,
        &[(
            "const sheet = new CSSStyleSheet(); \
             sheet.replaceSync(':is(:host, [id=h]):has(.c) { z-index: 1 }'); \
             const root = q('[id=h]').attachShadow({mode: 'open'}); \
             root.innerHTML = '<slot></slot>'; \
             document.adoptedStyleSheets = [sheet]; root.adoptedStyleSheets = [sheet]; z('[id=h]')",
            "1",
        )],
    );
}

/// `:read-only` follows the attribute, with and without `:has()`.
#[test]
fn test_has_follows_read_only() {
    let (servo_test, webview) = open(
        "input:read-only + .t, .p:has(input:read-only) .u { z-index: 1 }",
        "<div class=p><input><b class=t></b><b class=u></b></div>",
    );
    check(
        &servo_test,
        &webview,
        &[
            ("z('.t', '.u')", "0auto"),
            ("q('input').readOnly = true; z('.t', '.u')", "11"),
            ("q('input').readOnly = false; z('.t', '.u')", "0auto"),
        ],
    );
}

/// A read-only element that is inserted or removed has no state to be found by.
///
/// Here and in the two tests below, the anchor is not the parent of what comes and goes:
/// that parent can be styled again for the change alone, which would hide a missed
/// invalidation.
#[test]
fn test_has_follows_an_inserted_read_only_element() {
    let (servo_test, webview) = open(
        ".p:has(> .w > :read-only) { z-index: 1 }",
        "<div class=p><div class=w><input></div></div>",
    );
    check(
        &servo_test,
        &webview,
        &[
            ("z('.p')", "auto"),
            ("q('.w').append(el('n')); z('.p')", "1"),
            ("q('.n').remove(); z('.p')", "auto"),
        ],
    );
}

/// An element gains or loses `:only-child` as its siblings come and go.
#[test]
fn test_has_follows_only_child() {
    let (servo_test, webview) = open(
        ".p:has(> .w > .x:only-child) { z-index: 1 }",
        "<div class=p><div class=w><b class=x></b></div></div>",
    );
    check(
        &servo_test,
        &webview,
        &[
            ("z('.p')", "1"),
            ("q('.w').append(el('n')); z('.p')", "auto"),
            ("q('.n').remove(); z('.p')", "1"),
            ("q('.w').prepend(el('n')); z('.p')", "auto"),
            ("q('.n').remove(); z('.p')", "1"),
        ],
    );
}

/// `:last-child` also follows beside a selector that counts from the end.
#[test]
fn test_has_follows_an_end_beside_a_count() {
    let (servo_test, webview) = open(
        ".p:has(> .w > .y:last-child) { z-index: 1 } .w i:nth-last-child(5) { color: red }",
        "<div class=p><div class=w><i class=y></i></div></div>",
    );
    check(
        &servo_test,
        &webview,
        &[
            ("z('.p')", "1"),
            ("q('.w').append(el('n')); z('.p')", "auto"),
            ("q('.n').remove(); z('.p')", "1"),
        ],
    );
}

/// `:open` follows the attribute of a dialog, with and without `:has()`.
#[test]
fn test_has_follows_the_open_dialog() {
    let (servo_test, webview) = open(
        "dialog:open + .t, .p:has(dialog:open) .u { z-index: 1 }",
        "<div class=p><dialog open></dialog><b class=t></b><b class=u></b></div>",
    );
    check(
        &servo_test,
        &webview,
        &[
            ("z('.t', '.u')", "11"),
            ("q('dialog').open = false; z('.t', '.u')", "0auto"),
            ("q('dialog').open = true; z('.t', '.u')", "11"),
        ],
    );
}

/// A fullscreen element matches `:modal`, as a modal dialog does, and the style follows, also
/// through `:has()`. A modal dialog that is not the topmost one keeps its `:modal` rules.
#[test]
fn test_has_follows_modal() {
    let (servo_test, webview) = open(
        ".p:has(.f:modal) { z-index: 1 } .f:modal + .t { z-index: 1 } :modal { z-index: 1 }",
        "<button onclick=\"q('.f').requestFullscreen()\">full screen</button>\
         <div class=p><div class=f></div><b class=t></b></div>\
         <dialog class=t></dialog><dialog class=t></dialog>",
    );
    check(
        &servo_test,
        &webview,
        &[
            (
                "window.d = () => [...document.querySelectorAll('dialog')]\
                 .map(e => getComputedStyle(e).zIndex).join(''); d()",
                "00",
            ),
            (
                "document.querySelectorAll('dialog').forEach(e => e.showModal()); d()",
                "11",
            ),
            (
                "document.querySelectorAll('dialog').forEach(e => e.close()); d()",
                "00",
            ),
            ("z('.p', '.p .t')", "auto0"),
        ],
    );

    let styled = |expected: &str| {
        let value = evaluate_javascript(&servo_test, webview.clone(), "z('.p', '.p .t')");
        value == Ok(JSValue::String(expected.into()))
    };
    let go_fullscreen = || {
        click_at_point(&webview, DevicePoint::new(12., 12.), MouseButton::Primary);
        servo_test.spin(|| !styled("11"));
    };

    go_fullscreen();
    check(
        &servo_test,
        &webview,
        &[("String(q('.f').matches(':modal'))", "true")],
    );
    evaluate_javascript(&servo_test, webview.clone(), "document.exitFullscreen(); 1").unwrap();
    servo_test.spin(|| !styled("auto0"));

    // Taken out of the page while it is fullscreen.
    go_fullscreen();
    check(
        &servo_test,
        &webview,
        &[("q('.f').remove(); z('.p', '.p .t')", "auto0")],
    );
}

/// The shadow root is the parent of its direct children: sibling and position selectors follow
/// there as they do inside an element (#2238).
#[test]
fn test_has_among_the_children_of_a_shadow_root() {
    let (servo_test, webview) = open("", "<div class=host></div>");
    check(
        &servo_test,
        &webview,
        &[
            (
                "window.root = q('.host').attachShadow({mode: 'open'}); \
                 root.innerHTML = '<style>.b, .d, .e, .f { z-index: 0 } .a + .b { z-index: 1 } \
                 .p:has(.d:is(.a + .b .d)) .e { z-index: 1 } .f:last-child { z-index: 1 }</style>\
                 <i class=b></i><div class=b><div class=p><i class=d></i><b class=e></b></div></div>\
                 <b class=f></b>'; \
                 window.s = () => ['.b', '.e', '.f']\
                 .map(c => getComputedStyle(root.querySelector(c)).zIndex).join(''); s()",
                "001",
            ),
            ("root.querySelector('.b').before(el('a')); s()", "101"),
            ("root.querySelector('.a').remove(); s()", "001"),
            ("root.querySelector('div.b').before(el('a')); s()", "011"),
            ("root.querySelector('.a').remove(); s()", "001"),
            ("root.append(el('x')); s()", "000"),
            ("root.querySelector('.x').remove(); s()", "001"),
        ],
    );
    // A count from the end changes for the children before the one that comes or goes.
    check(
        &servo_test,
        &webview,
        &[
            (
                "root.innerHTML = '<style>i:nth-last-child(2) { z-index: 1 }</style><i></i><b></b>'; \
                 window.n = () => getComputedStyle(root.querySelector('i')).zIndex; n()",
                "1",
            ),
            ("root.append(el('x')); n()", "auto"),
            ("root.querySelector('.x').remove(); n()", "1"),
        ],
    );
}

#[test]
fn test_has_in_a_shadow_tree() {
    let (servo_test, webview) = open("", "<div class=host></div>");
    check(
        &servo_test,
        &webview,
        &[
            (
                "window.root = q('.host').attachShadow({mode: 'open'}); \
                 root.innerHTML = '<style>.t { z-index: 0 } .p:has(.q) .t { z-index: 1 }</style>\
                 <div class=p><i></i><b class=t></b></div>'; \
                 window.s = () => getComputedStyle(root.querySelector('.t')).zIndex; s()",
                "0",
            ),
            ("root.querySelector('i').className = 'q'; s()", "1"),
            ("root.querySelector('i').className = ''; s()", "0"),
            ("root.querySelector('i').append(el('q')); s()", "1"),
            ("root.querySelector('.q').remove(); s()", "0"),
        ],
    );
}

/// The language is inherited: a changed `lang` or `xml:lang` also restyles what is under the
/// element, down into shadow trees (#2239).
#[test]
fn test_lang_of_an_ancestor() {
    let (servo_test, webview) = open(
        ".t:lang(en) { z-index: 1 }",
        "<div class=a><p><b class=t></b></p></div><div class=host></div>",
    );
    let xml = "http://www.w3.org/XML/1998/namespace";
    check(
        &servo_test,
        &webview,
        &[
            ("z('.t')", "0"),
            ("q('.a').lang = 'en'; z('.t')", "1"),
            ("q('.a').lang = 'fr'; z('.t')", "0"),
            (
                &format!("q('.a').setAttributeNS('{xml}', 'xml:lang', 'en'); z('.t')"),
                "1",
            ),
            (
                &format!("q('.a').removeAttributeNS('{xml}', 'lang'); z('.t')"),
                "0",
            ),
            (
                "window.root = q('.host').attachShadow({mode: 'open'}); \
                 root.innerHTML = '<style>.t { z-index: 0 } .t:lang(en) { z-index: 1 }</style>\
                 <p><b class=t></b></p>'; \
                 window.s = () => getComputedStyle(root.querySelector('.t')).zIndex; s()",
                "0",
            ),
            ("q('.host').lang = 'en'; s()", "1"),
            ("q('.host').removeAttribute('lang'); s()", "0"),
        ],
    );
}

/// `::part():lang()` matches by the language that the part inherits from its own host, also
/// between two hosts that are otherwise alike (#2239).
#[test]
fn test_lang_of_a_part() {
    let (servo_test, webview) = open(
        ".h::part(p) { z-index: 0 } .h::part(p):lang(en) { z-index: 1 } \
         .h::part(p):lang(fr) { z-index: 2 }",
        "<div class=h></div><div class=h lang=fr></div>",
    );
    check(
        &servo_test,
        &webview,
        &[
            (
                "const roots = [...document.querySelectorAll('.h')].map(h => { \
                     const root = h.attachShadow({mode: 'open'}); \
                     root.innerHTML = '<b part=p></b>'; \
                     return root }); \
                 window.p = i => roots[i].querySelector('b'); \
                 window.s = () => [0, 1].map(i => getComputedStyle(p(i)).zIndex).join(''); s()",
                "02",
            ),
            ("q('.h').lang = 'en'; s()", "12"),
            ("p(1).lang = 'en'; s()", "11"),
            ("p(1).removeAttribute('lang'); s()", "12"),
            ("q('.h').removeAttribute('lang'); s()", "02"),
        ],
    );
}
