/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Size container queries for the inline size.
//! <https://drafts.csswg.org/css-conditional-5/#container-queries>
mod common;

use std::rc::Rc;

use servo::{JSValue, WebView, WebViewBuilder};
use servo_config::prefs::Preferences;
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

/// `.col` moves to the second grid column once the named container `page` is wide enough.
/// `#inner` asks `#half`, which is half of `#outer` only once `#outer`'s own query has
/// matched: the second pass depends on the first. `#shrink` shows inline-size containment:
/// a container that would take the width of its contents is as wide as an empty one.
const PAGE: &str = "data:text/html,<!DOCTYPE html>\
<style>\
  body { margin: 0; container: page / inline-size }\
  .grid { display: grid; grid-template-columns: 0 1fr }\
  .col { grid-column: 2; height: 10px }\
  @container page (min-width: 500px) { .grid { grid-template-columns: 58px 300px } }\
  %23outer { container-type: inline-size; width: 400px }\
  %23half { container-type: inline-size; width: 10px }\
  @container (min-width: 300px) { %23half { width: 50% } }\
  %23inner { height: 1px }\
  @container (min-width: 150px) { %23inner { height: 2px } }\
  %23shrink { float: left; container-type: inline-size; padding: 0 3px }\
  %23shrink div { width: 70px; height: 1px }\
</style>\
<div class=grid><div class=col id=col></div></div>\
<div id=outer><div id=half><div id=inner></div></div></div>\
<div id=shrink><div></div></div>";

const LATE_PAGE: &str = "data:text/html,<!DOCTYPE html>\
<style>\
  %23outer { width: 300px }\
  %23inner { height: 1px }\
  @container (min-width: 200px) { %23inner { height: 2px } }\
</style>\
<div id=outer><div id=inner></div></div>";

/// The column's left edge and width, the widths of `#half` and `#shrink`, and the height
/// of `#inner`.
const MEASURE: &str = "\
(() => {\
  const box = id => document.getElementById(id).getBoundingClientRect();\
  return [box('col').x, box('col').width, box('half').width, box('inner').height,\
    box('shrink').width].join();\
})()";

#[test]
fn test_size_container_queries_follow_the_container() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.layout_css_container_queries_enabled = true;
        builder.preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview: WebView =
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(PAGE).unwrap())
            .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    let run = |script: &str| evaluate_javascript(&servo_test, webview.clone(), script);
    let string = |value: &str| Ok(JSValue::String(value.into()));

    // The window of the tests is 500px wide.
    assert_eq!(run("String(innerWidth)"), string("500"));
    assert_eq!(run(MEASURE), string("58,300,200,2,6"));

    // A script that changes a container must get the new answers at once.
    run("document.body.style.width = '499px'").unwrap();
    assert_eq!(run(MEASURE), string("0,499,200,2,6"));
    run("document.getElementById('outer').style.width = '200px'").unwrap();
    assert_eq!(run(MEASURE), string("0,499,10,1,6"));
    run("document.getElementById('outer').style.width = '600px'").unwrap();
    assert_eq!(run(MEASURE), string("0,499,300,2,6"));
}

/// The page has no query container at first, so layout does not look for one. A script
/// that makes one must still get the answers.
#[test]
fn test_a_query_container_made_by_script() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.layout_css_container_queries_enabled = true;
        builder.preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview: WebView =
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(LATE_PAGE).unwrap())
            .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    let run = |script: &str| evaluate_javascript(&servo_test, webview.clone(), script);
    let height = "String(document.getElementById('inner').getBoundingClientRect().height)";
    let string = |value: &str| Ok(JSValue::String(value.into()));

    assert_eq!(run(height), string("1"));
    run("document.getElementById('outer').style.containerType = 'inline-size'").unwrap();
    assert_eq!(run(height), string("2"));
    // No container any more, and then one again with another width.
    run("document.getElementById('outer').style.containerType = 'normal'").unwrap();
    assert_eq!(run(height), string("1"));
    run("document.getElementById('outer').style.width = '100px'").unwrap();
    run("document.getElementById('outer').style.containerType = 'inline-size'").unwrap();
    assert_eq!(run(height), string("1"));
    run("document.getElementById('outer').style.width = '300px'").unwrap();
    assert_eq!(run(height), string("2"));
}

/// A page with the pref on, and a way to run a script that answers with a string.
fn check(page: &str, steps: impl Fn(&ServoTest, &dyn Fn(&str) -> String)) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.layout_css_container_queries_enabled = true;
        builder.preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview: WebView =
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(&format!("data:text/html,<!DOCTYPE html>{page}")).unwrap())
            .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    let run = |script: &str| match evaluate_javascript(&servo_test, webview.clone(), script) {
        Ok(JSValue::String(value)) => value,
        other => panic!("{script}: {other:?}"),
    };
    steps(&servo_test, &run);
}

/// A reflow adds a limited number of passes; the reflows after it do the rest.
#[test]
fn test_nesting_deeper_than_the_limit_of_passes() {
    let page = "<style>.c { container-type: inline-size } p { margin: 0; height: 1px }\
        @container (min-width: 1px) { p { height: 2px } }</style><body></body>";
    check(page, |servo_test, run| {
        // One query only, so this is the answer of one reflow.
        let first = run("(() => {\
            let at = document.body;\
            for (let i = 0; i < 40; i++) {\
                at = at.appendChild(document.createElement('div'));\
                at.className = 'c';\
            }\
            window.last = at.appendChild(document.createElement('p'));\
            return String(last.getBoundingClientRect().height);\
        })()");
        assert_eq!(first, "1");
        servo_test.spin(|| run("String(last.getBoundingClientRect().height)") != "2");
    });
}

/// An element that stops being a container, for a while, is noticed again when it is one
/// again with the size that it had before. `#mid` matches the query and `#outer` does not,
/// so a kept size would leave `#inner` with the answer of the time in between.
#[test]
fn test_a_container_switched_off_and_on() {
    let page = "<style>%23outer { container-type: inline-size; width: 100px }\
        %23mid { width: 250px; container-type: inline-size } %23inner { height: 1px }\
        @container (min-width: 200px) { %23inner { height: 2px } }</style>\
        <div id=outer><div id=mid><div id=inner></div></div></div>";
    check(page, |_, run| {
        let set = |property: &str, value: &str| {
            run(&format!(
                "mid.style.{property} = '{value}'; String(inner.getBoundingClientRect().height)"
            ))
        };
        assert_eq!(set("containerType", "inline-size"), "2");
        assert_eq!(set("containerType", "normal"), "1");
        assert_eq!(set("containerType", "inline-size"), "2");
        // Still the container that is asked, but without a box the answer is unknown.
        assert_eq!(set("display", "contents"), "1");
        assert_eq!(set("display", "block"), "2");
        assert_eq!(set("display", "none"), "0");
        assert_eq!(set("display", "block"), "2");
    });
}

/// Inline-size containment, where a box takes its width from its contents.
#[test]
fn test_containment_where_the_width_comes_from_the_contents() {
    let page = "<style>.c { container-type: inline-size; padding: 0 3px }\
        .c div { width: 70px; height: 1px } table { border-spacing: 0 } td { padding: 0 }</style>\
        <div style='display: flex'><div class=c><div></div></div></div>\
        <div style='display: grid; grid-template-columns: max-content'><div class=c><div></div></div></div>\
        <table><tr><td><div class=c><div></div></div></td></tr></table>\
        <div style='position: absolute'><div class=c><div></div></div></div>\
        <div><span class=c style='display: inline-block'><div></div></span></div>";
    check(page, |_, run| {
        assert_eq!(
            run("[...document.querySelectorAll('.c')]\
                .map(e => e.getBoundingClientRect().width).join()"),
            "6,6,6,6,6"
        );
    });
}

/// Script reads what follows from the container as it is now, also in a loop.
#[test]
fn test_computed_style_follows_the_container() {
    let page = "<style>%23c { container-type: inline-size; width: 100px }\
        %23t { color: rgb(0, 0, 0) }\
        @container (min-width: 200px) { %23t { color: rgb(1, 2, 3) } }</style>\
        <div id=c><div id=t></div></div>";
    check(page, |_, run| {
        let got = run("(() => {\
            const got = [];\
            for (const width of [300, 100, 300, 100]) {\
                c.style.width = width + 'px';\
                got.push(getComputedStyle(t).color);\
            }\
            return got.join(';');\
        })()");
        assert_eq!(got, "rgb(1, 2, 3);rgb(0, 0, 0);rgb(1, 2, 3);rgb(0, 0, 0)");
    });
}

/// The query of one container changes the width of the one beside it, which was looked at
/// in the same pass. It gets its new size in the same reflow.
#[test]
fn test_sibling_containers_that_size_each_other() {
    let page = "<style>body { margin: 0; width: 500px }\
        %23a { float: left; width: 100px; container-type: inline-size }\
        %23b { display: flow-root; container-type: inline-size }\
        @container (min-width: 50px) { %23a1 { height: 50px } }\
        %23b1 { height: 3px } @container (max-width: 450px) { %23b1 { height: 7px } }</style>\
        <div id=a><div id=a1></div></div><div id=b><div id=b1></div></div>";
    check(page, |_, run| {
        let read = "[a1.getBoundingClientRect().height, b.getBoundingClientRect().width,\
            b1.getBoundingClientRect().height].join()";
        assert_eq!(run(read), "50,400,7");
    });
}

/// Two containers that size each other for ever: in one column both are 500px wide, so their
/// contents get so tall that they need two columns of 250px, where the contents are low again.
/// The reflow still ends.
#[test]
fn test_containers_that_size_each_other_for_ever_end() {
    let page = "<style>body { margin: 0 }\
        %23f { display: flex; flex-flow: column wrap; width: 500px; height: 100px }\
        %23a, %23b { container-type: inline-size }\
        %23a1, %23b1 { height: 10px }\
        @container (min-width: 400px) { %23a1, %23b1 { height: 80px } }</style>\
        <div id=f><div id=a><div id=a1></div></div><div id=b><div id=b1></div></div></div>";
    check(page, |_, run| {
        // Which of the two answers is left over is not fixed; that there is one is.
        let width = run("String(a.offsetWidth)");
        assert!(width == "250" || width == "500", "{width}");
        assert_eq!(run("String(b.offsetWidth)"), width);
    });
}

/// Without the pref, `@container` and `container` are unknown, also to `CSS.supports`
/// and in a serialised sheet. With it, a list of conditions with a range is kept.
fn what_the_parser_knows(pref: bool, wanted: &str) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.layout_css_container_queries_enabled = pref;
        builder.preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let page = "data:text/html,<!DOCTYPE html><style>\
        @container card (200px <= width < 400px), (width > 900px) { p { color: red } }\
        p { container: a / inline-size }</style>";
    let webview: WebView =
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(page).unwrap())
            .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    let got = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "(() => {\
            const rules = [...document.styleSheets[0].cssRules];\
            return [CSS.supports('container', 'a / inline-size'),\
                CSS.supports('container-name', 'a'), CSS.supports('at-rule(@container)'),\
                rules.length, ...rules.map(rule => rule.conditionText ?? rule.cssText)].join('|');\
        })()",
    );
    assert_eq!(got, Ok(JSValue::String(wanted.into())));
}

#[test]
fn test_the_parser_without_the_pref() {
    what_the_parser_knows(false, "false|false|false|1|p { }");
}

#[test]
fn test_the_parser_with_the_pref() {
    what_the_parser_knows(
        true,
        "true|true|true|2|card (200px <= width < 400px), (width > 900px)|\
         p { container: a / inline-size; }",
    );
}

/// The CSSOM of a `@container` rule.
#[test]
fn test_the_rule_as_script_sees_it() {
    let page = "<style>@container card (min-width: 200px) { p { color: red } }</style>";
    check(page, |_, run| {
        let got = run("(() => {\
            const rule = document.styleSheets[0].cssRules[0];\
            return [rule.constructor.name, rule.type, rule.containerName, rule.containerQuery,\
                rule.conditionText, rule.cssRules.length].join('|');\
        })()");
        assert_eq!(
            got,
            "CSSContainerRule|0|card|(min-width: 200px)|card (min-width: 200px)|1"
        );
    });
}

/// The first pass styles without the size of the container. That must not count as a
/// style to make a transition from.
#[test]
fn test_no_transition_from_the_first_pass() {
    let page = "<style>%23c { container-type: inline-size; width: 300px }\
        %23t { color: rgb(0, 0, 0); transition: color 100s }\
        @container (min-width: 200px) { %23t { color: rgb(100, 200, 250) } }</style>\
        <div id=c><div id=t></div></div>";
    check(page, |_, run| {
        // With a transition from the first pass this would still be close to black.
        assert_eq!(run("getComputedStyle(t).color"), "rgb(100, 200, 250)");
    });
}

/// An animation that only the style of the first pass names does not run, on a new page and
/// for an element added by script, also on `::before` and `::after`. No `animationcancel` is
/// sent for it. One that both styles name runs.
#[test]
fn test_no_animation_from_the_first_pass() {
    let page = "<style>%23c { container-type: inline-size; width: 300px }\
        @keyframes k { from { opacity: 0.2 } to { opacity: 0.8 } }\
        @keyframes l { from { opacity: 0.2 } to { opacity: 0.8 } }\
        .t, .t::before, .t::after { animation: k 100s linear infinite }\
        .t::before { content: 'a' } .t::after { content: 'b' }\
        .u { animation: l 100s -50s linear infinite }\
        @container (min-width: 200px) { .t, .t::before, .t::after { animation: none } }</style>\
        <script>var cancels = 0, starts = 0;\
        addEventListener('animationcancel', () => cancels++);\
        addEventListener('animationstart', () => starts++);</script>\
        <div id=c><div class=t id=t></div><div class=u id=u></div></div>";
    check(page, |servo_test, run| {
        let read = "[null, '::before', '::after'].map(pseudo => {\
            const style = getComputedStyle(t, pseudo);\
            return style.animationName + ' ' + style.opacity;\
        }).join()";
        let none = "none 1,none 1,none 1";
        let opacity = || run("getComputedStyle(u).opacity").parse::<f32>().unwrap();
        let kept_one_runs = || {
            let first = opacity();
            assert!(first >= 0.5, "{first}");
            servo_test.spin(|| opacity() <= first);
        };
        assert_eq!(run(read), none);
        kept_one_runs();
        servo_test.spin(|| run("String(starts)") != "1");

        run("c.innerHTML = '<div class=t id=t></div><div class=u id=u></div>'; ''");
        assert_eq!(run(read), none);
        kept_one_runs();
        // The kept animation of the new element has started, so the events of that time are
        // through. (The event of the removed `.u` does not reach the window.)
        servo_test.spin(|| run("String(starts)") != "2");
        assert_eq!(run("String(cancels)"), "0");
    });
}

/// The same for elements that a script adds, and for elements that are shown again, inside
/// nested containers. An element that was there before still has its transition.
#[test]
fn test_transitions_of_elements_added_or_shown_later() {
    let page = "<style>.c { container-type: inline-size; width: 300px }\
        .t, .t::before { color: rgb(0, 0, 0); transition: color 100s } .t::before { content: 'a' }\
        @container (min-width: 200px) { .t, .t::before { color: rgb(100, 200, 250) } }\
        </style><div class=c id=outer></div>";
    check(page, |_, run| {
        let new = "rgb(100, 200, 250) rgb(100, 200, 250)";
        let read = "getComputedStyle(t).color + ' ' + getComputedStyle(t, '::before').color";
        // Into a container that has its size, and with a container of its own around it.
        let add = |html: &str| run(&format!("outer.innerHTML = '{html}'; {read}"));
        assert_eq!(add("<div class=t id=t></div>"), new);
        assert_eq!(
            add("<div class=c><div class=c><div class=t id=t></div></div></div>"),
            new
        );
        let show = |display: &str| run(&format!("outer.style.display = '{display}'; {read}"));
        show("none");
        assert_eq!(show("block"), new);

        // A change of size that the user can see is a change to make a transition from.
        // The colour is then still the old one, at the start of its transition.
        let shrink = "document.querySelectorAll('.c').forEach(e => e.style.width = '100px')";
        assert_eq!(run(&format!("{shrink}; {read}")), new);
    });
}

/// Size containment has no effect on tables and table cells, and a query to them has no
/// answer: <https://drafts.csswg.org/css-contain-2/#containment-size>
#[test]
fn test_tables_and_cells_are_not_contained() {
    let page = "<style>.c { container-type: inline-size } .x { width: 70px; height: 1px }\
        table { border-spacing: 0 } td { padding: 0 }\
        @container (min-width: 1px) { .x { height: 2px } }</style>\
        <table class=c><tr><td><div class=x></div></td></tr></table>\
        <table><tr><td class=c><div class=x></div></td></tr></table>\
        <div style='display: table' class=c><div class=x></div></div>\
        <div class=c style='width: 300px'><div style='display: table' class=c>\
        <div class=x></div></div></div>";
    check(page, |_, run| {
        // The last one is the container around the last table, which is a plain one.
        assert_eq!(
            run(
                "[...document.querySelectorAll('table.c, td.c, div[style*=table].c')]\
                .map(e => e.getBoundingClientRect().width).join()"
            ),
            "70,70,70,70"
        );
        // Also inside a container that could answer: the table is the one that is asked.
        assert_eq!(
            run("[...document.querySelectorAll('.x')]\
                .map(e => e.getBoundingClientRect().height).join()"),
            "1,1,1,1"
        );
    });
}

/// A query container is an independent formatting context, also one made by script: the
/// margin of a child stays inside, and it makes room for a float. It is no containing block
/// for positioned descendants.
#[test]
fn test_a_container_is_an_independent_formatting_context() {
    let page = "<style>body { margin: 0; width: 400px } %23f { float: left; width: 30px; height: 50px }\
        %23c { height: 100px } %23m { margin-top: 10px; height: 5px }\
        %23a { position: absolute; left: 0; width: 1px; height: 1px }</style>\
        <div id=f></div><div id=c><div id=m></div><div id=a></div></div>";
    check(page, |_, run| {
        let read = "[c.getBoundingClientRect().x, c.getBoundingClientRect().y,\
            m.getBoundingClientRect().y, a.getBoundingClientRect().x].join()";
        assert_eq!(run(read), "0,10,10,0");
        assert_eq!(
            run(&format!("c.style.containerType = 'inline-size'; {read}")),
            "30,0,10,0"
        );
        assert_eq!(
            run(&format!("c.style.containerType = 'normal'; {read}")),
            "0,10,10,0"
        );
    });
}

/// The pref is on without anyone asking for it.
#[test]
fn test_container_queries_are_on_by_default() {
    assert!(Preferences::default().layout_css_container_queries_enabled);
}

/// Fifty plain elements in a container, so a whole subtree that is styled again shows in the
/// count. `#q`, the `::before` elements and the elements with `cqw` are what a size can change.
const PARTS_PAGE: &str = "<style>body { margin: 0 } div { height: auto }\
    %23c, %23n { container-type: inline-size } %23c { width: 400px } %23n { width: 50%25 }\
    %23q { color: rgb(0, 0, 0) } %23q p { margin: 0; height: 1px; color: inherit }\
    @container (min-width: 300px) { %23q { color: rgb(1, 2, 3) } }\
    @container (min-width: 500px) { %23b::before { content: ''; display: block; height: 5px } }\
    %23c::before { content: ''; display: block; height: 0 }\
    @container (min-width: 500px) { %23c::before { height: 3px } }\
    %23i { height: 1px } @container (min-width: 120px) { %23i { height: 2px } }\
    %23u { width: 10cqw; height: 1px }\
    %23v { --w: 20cqw } %23v div { width: var(--w); height: 1px }\
    %23p::after { content: ''; display: block; width: 30cqw; height: 1px }\
    %23h { font-size: 10cqw }</style>\
    <div id=c><div id=plain></div><div id=q><p id=qp></p></div><div id=b></div>\
    <div id=n><div id=i></div></div><div id=u></div><div id=v><div id=vd></div></div>\
    <div id=p></div><div id=h><div id=hd></div></div></div>\
    <script>for (let i = 0; i < 50; i++) plain.appendChild(document.createElement('div'));</script>";

/// The colour that `#qp` inherits, the height that `#b::before` gives `#b`, the height of
/// `#c` above `#plain`, the height of `#i`, the widths of `#u` and `#vd`, and the font size
/// that `#hd` inherits.
const PARTS: &str = "[getComputedStyle(qp).color, b.offsetHeight,\
    plain.offsetTop - c.offsetTop, i.offsetHeight, u.offsetWidth, vd.offsetWidth,\
    getComputedStyle(p, '::after').width, getComputedStyle(hd).fontSize].join(';')";

#[test]
fn test_a_new_size_styles_only_what_it_can_change() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.layout_css_container_queries_enabled = true;
        preferences.dom_servo_helpers_enabled = true;
        builder.preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview: WebView =
        WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(Url::parse(&format!("data:text/html,<!DOCTYPE html>{PARTS_PAGE}")).unwrap())
            .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    let run = |script: &str| match evaluate_javascript(&servo_test, webview.clone(), script) {
        Ok(JSValue::String(value)) => value,
        other => panic!("{script}: {other:?}"),
    };
    // Resize the outer container, and count the elements that the reflow styles.
    let resize = |width: u32| {
        run(&format!(
            "c.style.width = '{width}px'; \
             String(ServoTestUtils.forceLayout().styledElementCount)"
        ))
        .parse::<u32>()
        .unwrap()
    };

    assert_eq!(run(PARTS), "rgb(1, 2, 3);0;0;2;40;80;120px;40px");

    // No limit of a query is crossed: the answers stay, the units follow, and the fifty
    // plain elements are left alone.
    let styled = resize(440);
    assert!((1..20).contains(&styled), "{styled}");
    assert_eq!(run(PARTS), "rgb(1, 2, 3);0;0;2;44;88;132px;44px");

    // A limit is crossed: also by a pseudo-element that was not there, and by the one of
    // the container itself.
    let styled = resize(600);
    assert!((1..20).contains(&styled), "{styled}");
    assert_eq!(run(PARTS), "rgb(1, 2, 3);5;3;2;60;120;180px;60px");

    // The inner container gets less than its limit, and the outer one less than the others.
    let styled = resize(200);
    assert!((1..20).contains(&styled), "{styled}");
    assert_eq!(run(PARTS), "rgb(0, 0, 0);0;0;1;20;40;60px;20px");
    resize(600);
    assert_eq!(run(PARTS), "rgb(1, 2, 3);5;3;2;60;120;180px;60px");
}

/// `font-size` and `font` take container units, alone and in math functions. They are of the
/// container above the element, also where the element is a container itself, and of the
/// small viewport where there is none. The first pass, which does not know the size of the
/// container, is no style to make a transition from.
#[test]
fn test_a_font_size_in_container_units() {
    let page = "<style>body { margin: 0 } %23outer { container-type: inline-size; width: 400px }\
        %23alone { font-size: 10cqi } %23calc { font-size: calc(10px + 5cqw) }\
        %23min { font-size: min(10cqw, 100px) } %23max { font-size: max(10cqw, 10px) }\
        %23clamp { font-size: clamp(10px, 10cqw, 35px) }\
        %23short { font: 10cqw/2 serif } %23math { font: italic calc(5cqw + 1px) serif }\
        %23var { --size: 10cqw; font-size: var(--size) }\
        %23block { font-size: 10cqh } %23block2 { font-size: 10cqb }\
        %23least { font-size: 10cqmin } %23most { font: 10cqmax serif }\
        %23slow { font-size: 10cqw; transition: font-size 100s }\
        %23self { container-type: inline-size; width: 200px; font-size: 10cqw }\
        %23self::before { content: 'a'; font-size: 10cqw }\
        %23under { font-size: 10cqw } %23none { font-size: 10cqw }</style>\
        <div id=outer><p id=alone></p><p id=calc></p><p id=min></p><p id=max></p><p id=clamp></p>\
        <p id=short></p><p id=math></p><p id=var></p><p id=block></p><p id=block2></p>\
        <p id=least></p><p id=most></p><p id=slow></p><div id=self><p id=under></p></div></div>\
        <p id=none></p>";
    check(page, |_, run| {
        let got = run(
            "['alone', 'calc', 'min', 'max', 'clamp', 'short', 'math', 'var', 'slow',\
            'self', 'under', 'none'].map(id =>\
            parseFloat(getComputedStyle(document.getElementById(id)).fontSize)).join()",
        );
        assert_eq!(got, "40,30,40,40,35,40,21,40,40,40,20,50");
        assert_eq!(run("getComputedStyle(short).lineHeight"), "80px");
        // A pseudo-element has the element that it belongs to among its containers.
        assert_eq!(
            run("getComputedStyle(document.getElementById('self'), '::before').fontSize"),
            "20px"
        );
        // No container has a size in the block axis: the height of the window stands in.
        let got = run("(() => {\
            const size = id => Math.round(parseFloat(\
                getComputedStyle(document.getElementById(id)).fontSize));\
            const h = innerHeight / 10;\
            const wanted = [h, h, Math.min(40, h), Math.max(40, h)].map(Math.round).join();\
            const got = ['block', 'block2', 'least', 'most'].map(size).join();\
            return got === wanted ? 'as wanted' : `got ${got}, wanted ${wanted}`;\
        })()");
        assert_eq!(got, "as wanted");
    });
}

/// Layout has no size for a `container-type: size` container yet. A font size that needs one
/// of its axes is inherited, not taken from further out or from the window.
#[test]
fn test_a_font_size_under_a_container_of_unknown_size_is_inherited() {
    let boxed = "<div class=box><p style='font-size: 50cqmin'></p>\
        <p style='font-size: 50cqh'></p><p style='font-size: 50cqw'></p>\
        <p style='font-size: calc(10px + 50cqi)'></p><p style='font: 50cqb serif'></p>\
        <p style='--size: min(50cqmax, 90px); font-size: var(--size)'></p></div>";
    let page = format!(
        "<style>body {{ margin: 0; font-size: 14px }}\
        .box {{ container-type: size; width: 40px; height: 40px }}\
        %23outer, %23inner {{ container-type: inline-size; width: 400px }}\
        %23inner {{ width: 200px }}</style>\
        {boxed}<div id=outer>{boxed}\
        <div class=box><p id=wide style='width: 10cqw'></p><div id=inner>\
        <p id=follows style='font-size: 10cqw'></p>\
        <p id=both style='font-size: 10cqmin'></p></div></div></div>"
    );
    check(&page, |_, run| {
        let got = run("[...document.querySelectorAll('.box > p:not([id])')]\
            .map(e => parseFloat(getComputedStyle(e).fontSize)).join()");
        assert_eq!(got, ["14"; 12].join(","));
        // A nearer container answers for its own axis, not for the other one.
        assert_eq!(run("getComputedStyle(follows).fontSize"), "20px");
        assert_eq!(run("getComputedStyle(both).fontSize"), "14px");
        // Other properties still take the size from further out.
        assert_eq!(run("getComputedStyle(wide).width"), "40px");
    });
}

/// What depends on a font size in container units follows the container: `em`, line heights,
/// and what the children inherit. `#queried` keeps its width of 400px, but its font size
/// follows `#c`, and so does the answer to a query in `em` under it.
#[test]
fn test_what_depends_on_a_font_size_follows_the_container() {
    let page = "<style>body { margin: 0 } %23c { container-type: inline-size; width: 400px }\
        %23t { font-size: 10cqw; line-height: 2; width: 10em }\
        %23child { height: 1em } %23half { font-size: 0.5em; height: 1em }\
        %23line { height: 1lh } %23mono { font-family: monospace }\
        %23queried { container-type: inline-size; width: 400px; font-size: 5cqw }\
        %23asks { height: 1px } @container (min-width: 20em) { %23asks { height: 2px } }</style>\
        <div id=c><div id=t><div id=child></div><div id=half></div><div id=line></div>\
        <div id=mono></div></div><div id=queried><div id=asks></div></div></div>";
    check(page, |_, run| {
        let resize = |width: u32| {
            run(&format!(
                "c.style.width = '{width}px'; \
                 [t.offsetWidth, child.offsetHeight, half.offsetHeight, line.offsetHeight,\
                 parseFloat(getComputedStyle(mono).fontSize), asks.offsetHeight].join()"
            ))
        };
        assert_eq!(resize(400), "400,40,20,80,40,2");
        assert_eq!(resize(600), "600,60,30,120,60,1");
        assert_eq!(resize(200), "200,20,10,40,20,2");
    });
}

/// Elements that match the same rules under containers of different widths do not share a
/// font size, also where they are no siblings.
#[test]
fn test_font_sizes_are_not_shared_between_containers() {
    let page = "<style>.c { container-type: inline-size; width: 400px } .n { width: 200px }\
        h2 { font-size: 10cqw }</style>\
        <div class=c><h2></h2><div><h2></h2></div></div>\
        <div class='c n'><h2></h2><div><h2></h2></div></div>";
    check(page, |_, run| {
        assert_eq!(
            run("[...document.querySelectorAll('h2')]\
                .map(e => getComputedStyle(e).fontSize).join()"),
            "40px,40px,20px,20px"
        );
    });
}

/// Containers nested deeper than the limit of passes, each with a font size from the one
/// above and a width from its own font size. The window is 500px wide, so what was styled
/// before its container had a size has a font size of 25px.
#[test]
fn test_font_sizes_of_containers_nested_deeper_than_the_limit_of_passes() {
    let page = "<style>body { margin: 0 } %23top { container-type: inline-size; width: 400px }\
        .c { container-type: inline-size; font-size: 5cqw; width: 20em }</style>\
        <div id=top></div>";
    check(page, |servo_test, run| {
        run("(() => {\
            let at = document.getElementById('top');\
            for (let i = 0; i < 40; i++) {\
                at = at.appendChild(document.createElement('div'));\
                at.className = 'c';\
            }\
            window.last = at.appendChild(document.createElement('p'));\
            return String(last.offsetWidth);\
        })()");
        servo_test.spin(|| {
            run("[getComputedStyle(last).fontSize, last.offsetWidth].join()") != "20px,400"
        });
    });
}

/// An animation in container units that starts with the first style takes them from its
/// container, not from the first pass, which does not know the container's size yet.
#[test]
fn test_an_animation_starts_with_the_units_of_its_container() {
    let page = "<style>%23c { container-type: inline-size; width: 100px }\
        @keyframes k { from { margin-left: 10cqw } to { margin-left: 10cqw } }\
        %23t { animation: k 100s linear infinite }</style>\
        <div id=c><div id=t></div></div>";
    check(page, |_, run| {
        assert_eq!(run("getComputedStyle(t).marginLeft"), "10px");
    });
}

/// The styles of `::marker` and `::backdrop` are computed when their box is built, and leave no
/// flag on their element. The first pass, which does not know the size of the container, must
/// not be what they keep. The markers are inside their boxes, so they give them their height:
/// one asks a query, one has a container unit (in `line-height`), one belongs to the `::before`
/// of an element that is no list item itself (`#b::marker` matches that marker too). `#d` is a
/// modal dialog whose `::backdrop` a query narrows to the left edge.
#[test]
fn test_markers_and_backdrops_of_the_first_pass() {
    let page = "<style>body { margin: 0 } %23c { container-type: inline-size; width: 2000px }\
        li { list-style: inside decimal } li::marker { font-size: 10px }\
        %23b::before { content: ''; display: list-item; list-style: inside decimal }\
        @container (min-width: 300px) { %23a::marker { font-size: 100px }\
        %23d::backdrop { right: auto; width: 5px } }\
        %23u::marker, %23b::marker { line-height: 20cqw }</style>\
        <div id=c><ul><li id=a></li><li id=u></li></ul><div id=b></div></div>";
    check(page, |_, run| {
        // 20cqw of the container is 400px. Without a container size it would be a fifth of the
        // window, which is less than 300px.
        let tall = "[a, u, b].map((e, i) => e.offsetHeight > (i ? 300 : 50)).join()";
        assert_eq!(run(tall), "true,true,true");
        // A new container, whose elements all get their first style before it has a size.
        assert_eq!(
            run(&format!(
                "window.html = document.body.innerHTML; document.body.innerHTML = ''; \
                 document.body.offsetHeight; document.body.innerHTML = html; {tall}"
            )),
            "true,true,true"
        );
        // The backdrop is hit as its dialog: at the left edge, and no longer further right.
        assert_eq!(
            run(
                "document.body.innerHTML = '<div id=c><dialog id=d></dialog></div>'; \
                 d.showModal(); \
                 [2, 200].map(x => document.elementFromPoint(x, 300) === d).join()"
            ),
            "true,false"
        );
    });
}
