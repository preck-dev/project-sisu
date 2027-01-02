// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Isolated worlds: the second world that the scripts of an extension will run in, beside a real page (issue 2752,
//! steps A1 to A4 of `docs/design/extensions.md`).
//!
//! The first tests are about what works. Those in [`leaks`] are the rows 3 to 7, 9 and 10 of section 2.3 of the
//! document: the places where the two worlds still meet, or where the second one breaks. **Each states the rule and is
//! expected to fail** (`should_panic`, with the message of that rule, or of the check of debug builds in
//! `preck/js/src/boa/dom/handed.rs`, which stops before it). Who mends a place sees its test turn red, and takes the
//! `should_panic` away. Row 8, the realm's own principals and policy, is mended and tested here, and so is
//! the refusal of row 11, row 1, what a constructor makes, and row 2, the values that an event keeps, for three of
//! the events.
//!
//! Run them as `glue.rs` says, with `isolated_worlds::`.

use std::sync::Arc;

use embedder_traits::resources::ResourceBytes;
use layout::LayoutFactoryImpl;
use net::image_cache::ImageCacheFactoryImpl;
use pixels::DefaultImageCodec;
use script::test::real_window::{
    IsolatedWorld, Page, RealWindow, Target, Thread, with_a_script_thread,
};

const EXTENSION: &str = "https://extension.example";

/// A policy that allows neither `eval` nor inline scripts, as extensions have it.
const STRICT: &str = "script-src 'self'";

/// A policy that allows both.
const OPEN: &str = "script-src 'unsafe-eval' 'unsafe-inline'";

/// Runs `test` with a page for `about:blank` and an isolated world beside it that has the policy `policy`.
fn beside_a_page(
    policy: &'static str,
    test: impl FnOnce(&mut Thread, Page, IsolatedWorld) + Send + 'static,
) {
    with_a_script_thread(
        Arc::new(LayoutFactoryImpl()),
        Arc::new(ImageCacheFactoryImpl::new(
            Arc::new(DefaultImageCodec),
            ResourceBytes::from_vec(vec![]),
        )),
        move |thread| {
            let page = thread.load_about_blank();
            let world = thread.with_window(page, |page| page.add_isolated_world(EXTENSION, policy));
            test(thread, page, world);
        },
    );
}

/// [`beside_a_page`] for a test that needs no tasks to run.
fn in_two_worlds(
    policy: &'static str,
    test: impl FnOnce(&mut RealWindow, IsolatedWorld) + Send + 'static,
) {
    beside_a_page(policy, move |thread, page, world| {
        thread.with_window(page, |page| test(page, world));
    });
}

/// Runs the tasks and microtasks that are queued, twice, since each can queue the other.
fn run_what_is_queued(thread: &mut Thread, page: Page) {
    for _ in 0..2 {
        thread.run_tasks();
        thread.with_window(page, |page| page.collect());
    }
}

/// Runs `code`, which needs no result.
#[track_caller]
fn run(window: &mut RealWindow, code: &str) {
    window.check(&format!("{code}\nreturn true;"));
}

/// Gives the page a policy by a `<meta>` element, as a page does.
#[track_caller]
fn set_policy_of_the_page(page: &mut RealWindow, policy: &str) {
    run(
        page,
        &format!(
            "const meta = document.createElement('meta');
             meta.httpEquiv = 'Content-Security-Policy';
             meta.content = \"{policy}\";
             document.head.append(meta);"
        ),
    );
}

/// Inserts an inline script that sets the global `ran` to `value`.
#[track_caller]
fn insert_inline_script(window: &mut RealWindow, value: &str) {
    run(
        window,
        &format!(
            "const script = document.createElement('script');
             script.textContent = \"globalThis.ran = '{value}'\";
             document.body.append(script);"
        ),
    );
}

#[test]
fn both_worlds_have_the_one_document_and_nothing_else_of_each_other() {
    in_two_worlds(STRICT, |page, world| {
        run(
            page,
            "globalThis.secret = 'page';
             document.body.mark = 'page';
             Element.prototype.patched = true;",
        );
        page.in_isolated_world(world, |content| {
            content.check(
                "return typeof secret === 'undefined' && document.body.mark === undefined &&
                    document.body.patched === undefined && document.body instanceof HTMLElement &&
                    Object.getPrototypeOf(document.body) === HTMLBodyElement.prototype &&
                    Object.getPrototypeOf(globalThis) === Window.prototype;",
            );
            run(
                content,
                "globalThis.secret = 'content';
                 document.body.mark = 'content';
                 document.body.id = 'shared';",
            );
            // A wrapper is the same one each time it is asked for, and keeps what was put on it.
            content.collect();
            content.check(
                "return document.querySelector('#shared') === document.body &&
                    document.body.mark === 'content';",
            );
        });
        page.check(
            "return secret === 'page' && document.body.mark === 'page' &&
                document.body.id === 'shared';",
        );
    });
}

#[test]
fn two_isolated_worlds_do_not_see_each_other() {
    in_two_worlds(STRICT, |page, first| {
        let second = page.add_isolated_world("https://other.example", STRICT);
        page.in_isolated_world(first, |content| {
            run(
                content,
                "globalThis.secret = 'first'; document.body.mark = 'first';",
            );
        });
        page.in_isolated_world(second, |content| {
            content
                .check("return typeof secret === 'undefined' && document.body.mark === undefined;");
            assert_eq!(content.origin_of_the_realm(), "https://other.example");
        });
        page.in_isolated_world(first, |content| {
            assert_eq!(content.origin_of_the_realm(), EXTENSION);
        });
    });
}

/// Row 8, the principals.
#[test]
fn an_isolated_world_runs_for_an_origin_of_its_own() {
    in_two_worlds(STRICT, |page, world| {
        let of_the_page = page.origin_of_the_realm();
        assert_ne!(of_the_page, EXTENSION);
        page.in_isolated_world(world, |content| {
            assert_eq!(content.origin_of_the_realm(), EXTENSION);
        });
        assert_eq!(page.origin_of_the_realm(), of_the_page);
    });
}

/// Row 8, the policy: a strict one holds on a page that has none.
#[test]
fn a_strict_policy_of_a_world_holds_there_and_not_in_the_page() {
    in_two_worlds(STRICT, |page, world| {
        page.in_isolated_world(world, |content| {
            assert!(content.throws("EvalError", "eval('1')"));
            assert!(content.throws("EvalError", "new Function('return 1')"));
            // A string for a timer is refused with no exception and no timer.
            content.check("return setTimeout('globalThis.ran = 1') === 0;");
            insert_inline_script(content, "content");
            run(
                content,
                "document.body.setAttribute('onclick', 'globalThis.ran = 2');",
            );
        });
        page.check("return typeof ran === 'undefined' && document.body.onclick === null;");

        // The page is as free as before.
        page.check("return eval('1 + 1') === 2 && new Function('return 1')() === 1;");
        insert_inline_script(page, "page");
        page.check("return ran === 'page';");
    });
}

/// Row 8, the policy: what the page forbids itself is not forbidden to the world.
#[test]
fn a_policy_of_the_page_does_not_hold_in_an_isolated_world() {
    in_two_worlds(OPEN, |page, world| {
        set_policy_of_the_page(page, "script-src 'none'");
        assert!(page.throws("EvalError", "eval('1')"));
        insert_inline_script(page, "page");
        page.check("return typeof ran === 'undefined';");

        page.in_isolated_world(world, |content| {
            content.check("return eval('1 + 1') === 2 && new Function('return 1')() === 1;");
            insert_inline_script(content, "content");
            // An inline script is the page's, whoever inserted it.
            content.check("return typeof ran === 'undefined';");
        });
        page.check("return ran === 'content';");
    });
}

/// A `securitypolicyviolation` event would tell the page that there is an extension, and what it tried.
#[test]
fn a_page_is_not_told_what_the_policy_of_a_world_refused() {
    beside_a_page(STRICT, |thread, page, world| {
        thread.with_window(page, |page| {
            run(
                page,
                "globalThis.reports = 0;
                 document.addEventListener('securitypolicyviolation', () => { reports++; });",
            );
            page.in_isolated_world(world, |content| {
                assert!(content.throws("EvalError", "eval('1')"));
                insert_inline_script(content, "content");
            });
        });
        run_what_is_queued(thread, page);
        thread.with_window(page, |page| {
            page.check("return reports === 0;");
            // The listener works: the page is told of what its own policy refuses.
            set_policy_of_the_page(page, "script-src 'none'");
            assert!(page.throws("EvalError", "eval('1')"));
        });
        run_what_is_queued(thread, page);
        thread.with_window(page, |page| page.check("return reports === 1;"));
    });
}

/// Row 1: a page is given an event that a content script made, and finds nothing of the other world in it.
#[test]
fn an_event_that_a_world_makes_is_the_pages_own_in_the_page() {
    in_two_worlds(STRICT, |page, world| {
        run(
            page,
            "globalThis.seen = [];
             document.addEventListener('ping', e => { seen.push(e); });",
        );
        page.in_isolated_world(world, |content| {
            run(
                content,
                "globalThis.Mine = class extends Event { own() { return 'content'; } };
                 globalThis.plain = new Event('ping');
                 globalThis.mine = new Mine('ping');
                 mine.mark = 'content';
                 document.dispatchEvent(plain);
                 document.dispatchEvent(mine);",
            );
            content.check(
                "return Object.getPrototypeOf(plain) === Event.prototype &&
                    Object.getPrototypeOf(mine) === Mine.prototype && mine.own() === 'content' &&
                    mine instanceof Event && mine.type === 'ping';",
            );
        });
        page.check(
            "return seen.length === 2 && seen.every(e => e.type === 'ping' &&
                Object.getPrototypeOf(e) === Event.prototype && e.mark === undefined &&
                e.constructor.constructor === Function);",
        );
    });
}

/// Row 1, for an element, a legacy factory function and an interface that the page has not named before.
#[test]
fn what_a_world_constructs_and_puts_into_the_document_is_the_pages_own_in_the_page() {
    in_two_worlds(STRICT, |page, world| {
        page.in_isolated_world(world, |content| {
            run(
                content,
                "const image = new Image();
                 const text = new Text('content');
                 document.body.append(image, text);",
            );
            content.check(
                "return document.body.firstChild instanceof HTMLImageElement &&
                    document.body.lastChild instanceof Text;",
            );
        });
        page.check(
            "const { firstChild: image, lastChild: text } = document.body;
             return Object.getPrototypeOf(image) === HTMLImageElement.prototype &&
                Object.getPrototypeOf(text) === Text.prototype && text.data === 'content' &&
                image.constructor.constructor === Function &&
                text.constructor.constructor === Function;",
        );
    });
}

/// Row 1: what the page constructs is as before, also with a class of its own.
#[test]
fn what_a_page_constructs_has_its_class_in_the_page_and_not_in_a_world() {
    in_two_worlds(STRICT, |page, world| {
        run(
            page,
            "globalThis.Mine = class extends Text {};
             document.body.append(new Mine('page'));",
        );
        page.check("return Object.getPrototypeOf(document.body.firstChild) === Mine.prototype;");
        page.in_isolated_world(world, |content| {
            content.check(
                "const text = document.body.firstChild;
                 return Object.getPrototypeOf(text) === Text.prototype && text.data === 'page' &&
                    text.constructor.constructor === Function;",
            );
        });
    });
}

/// A default policy of the page that keeps what it was given in the global `heard`.
const DEFAULT_POLICY: &str = "globalThis.heard = [];
    const hear = text => { heard.push(text); return text; };
    trustedTypes.createPolicy('default', { createHTML: hear, createScript: hear });";

/// Counts in the global `reports` what the page is told of refusals.
const COUNT_REPORTS: &str = "globalThis.reports = 0;
    document.addEventListener('securitypolicyviolation', () => { reports++; });";

/// Whether the policy refuses to compile an empty module. It is a `CompileError` then. What the policy allows is a
/// `RangeError` in this program, which has no compiler.
#[track_caller]
fn policy_refuses_wasm(window: &mut RealWindow) -> bool {
    window.throws(
        "WebAssembly.CompileError",
        "new WebAssembly.Module(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]));",
    )
}

/// Row 8, trusted types: the default policy is a function of the page, so it would read what a content script writes.
#[test]
fn the_default_policy_of_a_page_does_not_hear_an_isolated_world() {
    in_two_worlds(OPEN, |page, world| {
        set_policy_of_the_page(page, "require-trusted-types-for 'script'");
        run(page, DEFAULT_POLICY);
        page.in_isolated_world(world, |content| {
            run(content, "document.body.innerHTML = '<b>content</b>';");
            run(
                content,
                "document.body.setHTMLUnsafe('<i>content</i>', { runScripts: true });",
            );
            content.check("return setTimeout('1') !== 0;");
        });
        page.check("return heard.length === 0 && document.body.innerHTML === '<i>content</i>';");
        // The policy works: it hears the page.
        run(page, "document.body.innerHTML = '<b>page</b>';");
        page.check("return heard.length === 1 && heard[0] === '<b>page</b>';");
    });
}

/// Row 8, trusted types, on a page that has no default policy.
#[test]
fn trusted_types_of_a_page_refuse_an_isolated_world_nothing_and_report_nothing() {
    beside_a_page(OPEN, |thread, page, world| {
        thread.with_window(page, |page| {
            run(page, COUNT_REPORTS);
            set_policy_of_the_page(page, "require-trusted-types-for 'script'");
            page.in_isolated_world(world, |content| {
                run(content, "document.body.innerHTML = '<b>content</b>';");
                // Options that need vetting: refused to the page without a default policy.
                run(
                    content,
                    "document.body.setHTMLUnsafe('<i>content</i>', { runScripts: true });",
                );
                content.check("return setTimeout('1') !== 0;");
            });
        });
        run_what_is_queued(thread, page);
        thread.with_window(page, |page| {
            page.check("return reports === 0;");
            assert!(page.throws("TypeError", "document.body.innerHTML = '<b>page</b>';"));
        });
        run_what_is_queued(thread, page);
        thread.with_window(page, |page| page.check("return reports === 1;"));
    });
}

/// Row 8, WebAssembly.
#[test]
fn a_strict_world_does_not_compile_webassembly_where_the_page_may() {
    in_two_worlds(STRICT, |page, world| {
        page.in_isolated_world(world, |content| {
            assert!(policy_refuses_wasm(content));
        });
        assert!(!policy_refuses_wasm(page));
    });
}

/// Row 8, WebAssembly.
#[test]
fn an_open_world_compiles_webassembly_where_the_page_may_not_and_reports_nothing() {
    beside_a_page(OPEN, |thread, page, world| {
        thread.with_window(page, |page| {
            run(page, COUNT_REPORTS);
            set_policy_of_the_page(page, "script-src 'none'");
            page.in_isolated_world(world, |content| assert!(!policy_refuses_wasm(content)));
        });
        run_what_is_queued(thread, page);
        thread.with_window(page, |page| {
            page.check("return reports === 0;");
            assert!(policy_refuses_wasm(page));
        });
        run_what_is_queued(thread, page);
        thread.with_window(page, |page| page.check("return reports === 1;"));
    });
}

/// Makes the page keep the events `name` in the global `seen`.
#[track_caller]
fn keep_events_in_the_page(page: &mut RealWindow, name: &str) {
    run(
        page,
        &format!(
            "globalThis.seen = [];
             document.addEventListener('{name}', e => {{ seen.push(e); }});"
        ),
    );
}

/// Makes the world keep in the global `seen` what the attribute `attribute` of the events `name` is there. It is read
/// with the world's own getter, because the listener is given the page's wrapper of the event (row 7), whose getter is
/// the page's.
#[track_caller]
fn keep_what_the_world_reads(
    page: &mut RealWindow,
    world: IsolatedWorld,
    target: &str,
    name: &str,
    attribute: &str,
) {
    page.leave_listeners_unchecked();
    page.in_isolated_world(world, |content| {
        run(
            content,
            &format!(
                "globalThis.seen = [];
                 const [name, attribute] = '{attribute}'.split('.');
                 const read = Object.getOwnPropertyDescriptor(globalThis[name].prototype, attribute).get;
                 {target}.addEventListener('{name}', e => {{ seen.push(read.call(e)); }});"
            ),
        );
    });
}

/// Row 2: the `detail` that a content script gives is its own there, and a clone in the page.
#[test]
fn the_detail_of_an_event_of_a_world_is_a_clone_in_the_page() {
    in_two_worlds(STRICT, |page, world| {
        keep_events_in_the_page(page, "ping");
        page.in_isolated_world(world, |content| {
            run(
                content,
                "globalThis.detail = { list: [1, 2], point: new DOMPoint(3, 4) };
                 globalThis.mine = new CustomEvent('ping', { detail });
                 document.dispatchEvent(mine);
                 document.dispatchEvent(new CustomEvent('ping', { detail: 'text' }));
                 const made = document.createEvent('CustomEvent');
                 made.initCustomEvent('ping', false, false, detail);
                 document.dispatchEvent(made);",
            );
            content.check("return mine.detail === detail;");
        });
        page.check(
            "const [first, text, made] = seen;
             return seen.length === 3 && text.detail === 'text' &&
                [first.detail, made.detail].every(detail =>
                    Object.getPrototypeOf(detail) === Object.prototype &&
                    detail.list instanceof Array && detail.list.join() === '1,2' &&
                    detail.point instanceof DOMPoint && detail.point.y === 4 &&
                    detail.point.constructor.constructor === Function);",
        );
        // What the page does with its clone does not reach the other world.
        run(page, "seen[0].detail.list.push(3);");
        page.in_isolated_world(world, |content| {
            content.check("return mine.detail === detail && detail.list.length === 2;");
        });
    });
}

/// Row 2, the other way.
#[test]
fn the_detail_of_an_event_of_the_page_is_a_clone_in_a_world() {
    in_two_worlds(STRICT, |page, world| {
        keep_what_the_world_reads(page, world, "document", "ping", "CustomEvent.detail");
        run(
            page,
            "globalThis.detail = { list: [1, 2], point: new DOMPoint(3, 4) };
             globalThis.mine = new CustomEvent('ping', { detail });
             document.dispatchEvent(mine);
             document.dispatchEvent(new CustomEvent('ping', { detail: 'text' }));",
        );
        page.check("return mine.detail === detail;");
        page.in_isolated_world(world, |content| {
            content.check(
                "const [detail, text] = seen;
                 return seen.length === 2 && text === 'text' &&
                    Object.getPrototypeOf(detail) === Object.prototype &&
                    detail.list instanceof Array && detail.list.join() === '1,2' &&
                    detail.point instanceof DOMPoint && detail.point.y === 4 &&
                    detail.point.constructor.constructor === Function;",
            );
        });
    });
}

/// Row 2: a function and an element cannot be cloned, nor what throws when it is read. No exception is left behind.
#[test]
fn a_detail_that_cannot_be_cloned_is_null_in_another_world() {
    in_two_worlds(STRICT, |page, world| {
        keep_events_in_the_page(page, "ping");
        page.in_isolated_world(world, |content| {
            run(
                content,
                "const details = [() => {}, document.body, { get a() { throw new Error('x'); } }];
                 for (const detail of details) {
                     const event = new CustomEvent('ping', { detail });
                     document.dispatchEvent(event);
                     if (event.detail !== detail) { throw new Error('the world has its own'); }
                 }",
            );
        });
        page.check("return seen.length === 3 && seen.every(e => e.detail === null);");
    });
}

/// Row 2: an event of one isolated world in another.
#[test]
fn two_isolated_worlds_are_given_clones_of_each_others_details() {
    in_two_worlds(STRICT, |page, first| {
        let second = page.add_isolated_world("https://other.example", STRICT);
        keep_what_the_world_reads(page, second, "document", "ping", "CustomEvent.detail");
        page.in_isolated_world(first, |content| {
            run(
                content,
                "document.dispatchEvent(new CustomEvent('ping', { detail: { a: 1 } }));",
            );
        });
        page.in_isolated_world(second, |content| {
            content
                .check("return seen.length === 1 && seen[0].a === 1 && seen[0] instanceof Object;");
        });
    });
}

/// Row 2: the getters of a value run while it is cloned. The engine makes an array for the trap of a proxy, which must
/// be of the page's world and not of the one that reads.
#[test]
fn a_getter_that_runs_for_a_clone_is_given_nothing_of_the_world_that_reads() {
    in_two_worlds(STRICT, |page, world| {
        keep_what_the_world_reads(page, world, "document", "ping", "CustomEvent.detail");
        run(
            page,
            "globalThis.given = [];
             const get = new Proxy(() => 1, {
                 apply(target, self, list) { given.push(list); return 7; },
             });
             const detail = Object.defineProperty({}, 'a', { get, enumerable: true });
             document.dispatchEvent(new CustomEvent('ping', { detail }));",
        );
        page.in_isolated_world(world, |content| {
            content.check("return seen.length === 1 && seen[0].a === 7;");
        });
        page.check(
            "return given.length === 1 && given[0] instanceof Array &&
                given[0].constructor.constructor === Function;",
        );
    });
}

/// Row 2, `MessageEvent.data`, which `initMessageEvent` sets anew.
#[test]
fn the_data_of_a_message_is_a_clone_in_another_world() {
    in_two_worlds(STRICT, |page, world| {
        keep_events_in_the_page(page, "note");
        page.in_isolated_world(world, |content| {
            run(
                content,
                "globalThis.data = { from: 'content' };
                 globalThis.mine = new MessageEvent('note', { data });
                 document.dispatchEvent(mine);",
            );
            content.check("return mine.data === data;");
        });
        page.check(
            "const { data } = seen[0];
             return data.from === 'content' && Object.getPrototypeOf(data) === Object.prototype;",
        );
        // The same event, with a value of the page now.
        run(
            page,
            "globalThis.data = { from: 'page' };
             seen[0].initMessageEvent('note', false, false, data);",
        );
        page.check("return seen[0].data === data;");
        page.in_isolated_world(world, |content| {
            content.check(
                "return mine.data !== data && mine.data.from === 'page' &&
                    Object.getPrototypeOf(mine.data) === Object.prototype;",
            );
        });
    });
}

/// Row 2, `ErrorEvent.error`, which is `null` in another world and not a clone.
#[test]
fn the_error_of_an_event_is_null_in_another_world() {
    in_two_worlds(STRICT, |page, world| {
        keep_events_in_the_page(page, "oops");
        keep_what_the_world_reads(page, world, "document", "oops", "ErrorEvent.error");
        page.in_isolated_world(world, |content| {
            run(
                content,
                "globalThis.error = new Error('x');
                 globalThis.mine = new ErrorEvent('oops', { error });
                 document.dispatchEvent(mine);",
            );
            content.check("return mine.error === error && seen[0] === error;");
        });
        page.check("return seen[0].error === null;");

        run(
            page,
            "globalThis.error = new Error('y');
             document.dispatchEvent(new ErrorEvent('oops', { error }));",
        );
        page.check("return seen[1].error === error;");
        page.in_isolated_world(world, |content| {
            content.check("return seen.length === 2 && seen[1] === null;");
            // What is no object is of no world.
            run(
                content,
                "document.dispatchEvent(new ErrorEvent('oops', { error: 'text' }));",
            );
        });
        page.check("return seen.length === 3 && seen[2].error === 'text';");
    });
}

/// Row 2: `window.onerror` is given the error itself and not the event, and by the script that dispatches it.
#[test]
fn a_handler_of_errors_is_not_given_the_error_of_another_world() {
    in_two_worlds(STRICT, |page, world| {
        run(
            page,
            "globalThis.given = [];
             globalThis.onerror = (message, file, line, column, error) => { given.push(error); };",
        );
        page.in_isolated_world(world, |content| {
            run(
                content,
                "dispatchEvent(new ErrorEvent('error', { error: new Error('x') }));",
            );
        });
        page.check("return given.length === 1 && given[0] === null;");
        page.check(
            "const error = new Error('y');
             dispatchEvent(new ErrorEvent('error', { error }));
             return given.length === 2 && given[1] === error;",
        );
    });
}

/// Row 2 and a part of row 6: what a listener of a content script throws is reported in the page, without the error.
#[test]
fn an_error_that_a_listener_of_a_world_throws_is_null_in_the_page() {
    in_two_worlds(STRICT, |page, world| {
        run(
            page,
            "globalThis.errors = [];
             addEventListener('error', e => { errors.push(e.error); });",
        );
        page.leave_listeners_unchecked();
        page.in_isolated_world(world, |content| {
            run(
                content,
                "document.addEventListener('ping', () => { throw new Error('x'); });",
            );
        });
        run(page, "document.dispatchEvent(new Event('ping'));");
        page.check("return errors.length === 1 && errors[0] === null;");
        // The page's own are as before.
        run(
            page,
            "globalThis.own = new Error('y');
             document.addEventListener('pong', () => { throw own; });
             document.dispatchEvent(new Event('pong'));",
        );
        page.check("return errors.length === 2 && errors[1] === own;");
    });
}

/// A listener that is an object, and has lost its prototype when it throws `error`: on Boa the prototypes of a plain
/// object say of which realm it is.
fn add_a_listener_that_drops_its_prototype(window: &mut RealWindow, error: &str) {
    run(
        window,
        &format!(
            "document.addEventListener('ping', {{ handleEvent() {{
                 Object.setPrototypeOf(this, null);
                 throw {error};
             }} }});"
        ),
    );
}

/// Keeps in the global `errors` what the page is told of errors.
const KEEP_ERRORS: &str = "globalThis.errors = [];
    addEventListener('error', e => { errors.push(e.error); });";

/// Row 6, a part: the error is reported in the realm that the listener had before the call.
#[test]
fn an_error_of_a_listener_of_a_world_that_drops_its_prototype_is_null_in_the_page() {
    in_two_worlds(STRICT, |page, world| {
        run(page, KEEP_ERRORS);
        page.leave_listeners_unchecked();
        page.in_isolated_world(world, |content| {
            add_a_listener_that_drops_its_prototype(content, "new Error('x')");
        });
        run(page, "document.dispatchEvent(new Event('ping'));");
        page.check("return errors.length === 1 && errors[0] === null;");
    });
}

/// The other way: the page is given its own error, also when a content script dispatches the event.
#[test]
fn an_error_of_a_listener_of_the_page_that_drops_its_prototype_is_the_pages_own() {
    in_two_worlds(STRICT, |page, world| {
        run(page, KEEP_ERRORS);
        run(page, "globalThis.own = new Error('y');");
        add_a_listener_that_drops_its_prototype(page, "own");
        page.in_isolated_world(world, |content| {
            run(content, "document.dispatchEvent(new Event('ping'));");
        });
        page.check("return errors.length === 1 && errors[0] === own;");
    });
}

/// Row 11. The window's module map would give a world the page's own module, so `import()` is refused there. Nothing
/// answers a fetch in this program: without the refusal the promise stays pending.
#[test]
fn an_isolated_world_cannot_import_a_module() {
    /// Keeps what `import()` of `specifier` is rejected with in the global `reason`.
    fn import(window: &mut RealWindow, specifier: &str) {
        run(
            window,
            &format!(
                "globalThis.reason = null;
                 import('{specifier}').then(() => {{ reason = 'loaded'; }}, error => {{ reason = error; }});"
            ),
        );
    }
    const REFUSED: &str =
        "reason instanceof TypeError && reason.message.includes('isolated world')";

    in_two_worlds(OPEN, |page, world| {
        page.in_isolated_world(world, |content| {
            import(content, "data:text/javascript,export default 1");
            content.collect();
            content.check(&format!("return {REFUSED};"));
        });
        // The page is not refused: a name that no import map has fails for that.
        import(page, "a-bare-name");
        page.collect();
        page.check(&format!(
            "return reason instanceof TypeError && !({REFUSED});"
        ));
    });
}

/// Where the worlds still meet. Every test here is expected to fail: see the head of the file.
mod leaks {
    use super::*;

    /// States a rule: `code` must give `true`.
    #[track_caller]
    fn rule(window: &mut RealWindow, rule: &str, code: &str) {
        let holds = window.eval_bool(&format!("(() => {{\n{code}\n}})()"));
        assert!(holds, "{rule}");
    }

    /// Row 3. There is one window proxy for each browsing context, the page's, and a second world has no wrapper for
    /// it: the content process ends at the word `window`. Step B1.
    #[test]
    #[should_panic(expected = "has no prototype object")]
    fn row_3_window_is_the_global_of_the_world() {
        in_two_worlds(STRICT, |page, world| {
            page.in_isolated_world(world, |content| {
                rule(
                    content,
                    "row 3: `window` is of the world that asks",
                    "globalThis.mark = 1; return window.mark === 1 && self === window;",
                );
            });
        });
    }

    /// Row 3, found with this step: `Location` asks for the window of its realm, and the realm of a second world has
    /// none that it could ask. Step B1.
    #[test]
    #[should_panic(expected = "row 3: `location` can be read")]
    fn row_3_location_can_be_read() {
        in_two_worlds(STRICT, |page, world| {
            page.in_isolated_world(world, |content| {
                rule(
                    content,
                    "row 3: `location` can be read",
                    "try { return location.href === 'about:blank'; } catch { return false; }",
                );
            });
        });
    }

    /// Row 4. A promise that a DOM object keeps is the page's. Step B2.
    #[test]
    #[should_panic(expected = "row 4: a kept promise is of the world that asks")]
    fn row_4_a_kept_promise_is_of_the_world_that_asks() {
        in_two_worlds(STRICT, |page, world| {
            page.in_isolated_world(world, |content| {
                rule(
                    content,
                    "row 4: a kept promise is of the world that asks",
                    "return document.fonts.ready instanceof Promise;",
                );
            });
        });
    }

    /// Row 4. What a promise brings is built in the realm of the DOM object, the page's. Step B2.
    #[test]
    #[should_panic(expected = "row 4: what a promise brings is of the world that asked")]
    fn row_4_what_a_promise_brings_is_of_the_world_that_asked() {
        beside_a_page(STRICT, |thread, page, world| {
            thread.with_window(page, |page| {
                page.in_isolated_world(world, |content| {
                    run(
                        content,
                        "globalThis.value = null;
                         new Response('{\"a\": 1}').json().then(json => { value = json; });",
                    );
                });
            });
            run_what_is_queued(thread, page);
            thread.with_window(page, |page| {
                page.in_isolated_world(world, |content| {
                    content.check("return value !== null && value.a === 1;");
                    rule(
                        content,
                        "row 4: what a promise brings is of the world that asked",
                        "return value instanceof Object;",
                    );
                });
            });
        });
    }

    /// Row 5. There is one handler for both worlds, so the page is given a function of the other. Step B3.
    #[test]
    #[should_panic(
        expected = "the value of a native function is of world 1 and is handed to world 0"
    )]
    fn row_5_a_page_does_not_see_the_handler_of_another_world() {
        in_two_worlds(STRICT, |page, world| {
            page.in_isolated_world(world, |content| {
                run(content, "document.body.onclick = () => {};");
            });
            rule(
                page,
                "row 5: a page does not see the handler of another world",
                "return document.body.onclick === null;",
            );
        });
    }

    /// Row 6. The page's `error` event has the error object of the other world. Step B3.
    #[test]
    #[should_panic(expected = "row 6: a page does not hear of an error in another world")]
    fn row_6_a_page_does_not_hear_of_an_error_in_another_world() {
        in_two_worlds(STRICT, |page, world| {
            run(
                page,
                "globalThis.seen = 'nothing'; addEventListener('error', e => { seen = e.error; });",
            );
            page.in_isolated_world(world, |content| {
                assert!(content.evaluate_on_global("throw new Error('x')").is_err());
            });
            rule(
                page,
                "row 6: a page does not hear of an error in another world",
                "return seen === 'nothing';",
            );
        });
    }

    /// Row 6. A listener that never had a prototype has no realm that Boa could find, so it is called in the realm of
    /// whoever dispatches the event, and its error is reported there. Step B3.
    #[test]
    #[should_panic(
        expected = "row 6: a page is not given the error of a listener without a prototype"
    )]
    fn row_6_a_page_is_not_given_the_error_of_a_listener_without_a_prototype() {
        in_two_worlds(STRICT, |page, world| {
            run(page, KEEP_ERRORS);
            page.leave_listeners_unchecked();
            page.in_isolated_world(world, |content| {
                run(
                    content,
                    "document.addEventListener('ping', {
                         __proto__: null,
                         handleEvent() { throw new Error('x'); },
                     });",
                );
            });
            run(page, "document.dispatchEvent(new Event('ping'));");
            page.check("return errors.length === 1;");
            rule(
                page,
                "row 6: a page is not given the error of a listener without a prototype",
                "return errors[0] === null;",
            );
        });
    }

    /// Row 6, for a promise that nobody handles. Step B3.
    #[test]
    #[should_panic(expected = "row 6: a page does not hear of a rejection in another world")]
    fn row_6_a_page_does_not_hear_of_a_rejection_in_another_world() {
        beside_a_page(STRICT, |thread, page, world| {
            thread.with_window(page, |page| {
                run(
                    page,
                    "globalThis.seen = 'nothing';
                     addEventListener('unhandledrejection', e => { seen = e.reason; });",
                );
                page.in_isolated_world(world, |content| {
                    run(content, "Promise.reject(new Error('x'));");
                });
                page.collect();
            });
            run_what_is_queued(thread, page);
            thread.with_window(page, |page| {
                rule(
                    page,
                    "row 6: a page does not hear of a rejection in another world",
                    "return seen === 'nothing';",
                );
            });
        });
    }

    /// Adds a listener for `ping` in the world, which sets the global `right` to what `test` gives, and fires one.
    fn listen_in_the_world(page: &mut RealWindow, world: IsolatedWorld, test: &str) {
        page.in_isolated_world(world, |content| {
            run(
                content,
                &format!(
                    "globalThis.right = null;
                     document.addEventListener('ping', function (e) {{ right = {test}; }});"
                ),
            );
        });
        assert!(page.fire_trusted_event(Target::Document, "ping", false));
        page.in_isolated_world(world, |content| {
            content.check("return right !== null;");
        });
    }

    /// Row 7. `this` of a listener is the page's wrapper. Step B3.
    #[test]
    #[should_panic(expected = "`this` of a callback is of world 0 and is handed to world 1")]
    fn row_7_this_of_a_listener_is_of_its_world() {
        in_two_worlds(STRICT, |page, world| {
            listen_in_the_world(page, world, "this === document");
            page.in_isolated_world(world, |content| {
                rule(
                    content,
                    "row 7: `this` of a listener is of its world",
                    "return right;",
                );
            });
        });
    }

    /// Row 7. `this` of a timer's function is not the global of its world but an object of the page's: from reading, its
    /// window proxy, which refuses the world every property, since its principals are of another origin. Step B3.
    #[test]
    #[should_panic(expected = "`this` of a callback is of world 0 and is handed to world 1")]
    fn row_7_this_of_a_timer_is_of_its_world() {
        const SET_A_TIMER: &str = "globalThis.given = null;
             setTimeout(function () {
                 given = [this === globalThis, 'nothing'];
                 try { given[1] = String(this.owner); } catch (e) { given[1] = e.name; }
             });";
        beside_a_page(STRICT, |thread, page, world| {
            thread.with_window(page, |page| {
                run(page, "globalThis.owner = 'page';");
                run(page, SET_A_TIMER);
                page.in_isolated_world(world, |content| {
                    run(content, "globalThis.owner = 'world';");
                    run(content, SET_A_TIMER);
                });
            });
            // A timer without a delay can still be due a moment later.
            for _ in 0..1000 {
                run_what_is_queued(thread, page);
                let both_ran = thread.with_window(page, |page| {
                    page.eval_bool("given !== null") &&
                        page.in_isolated_world(world, |content| {
                            content.eval_bool("given !== null")
                        })
                });
                if both_ran {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            thread.with_window(page, |page| {
                page.check("return given[0] && given[1] === 'page';");
                page.in_isolated_world(world, |content| {
                    content.check("return given !== null;");
                    let owner = ["page", "world", "SecurityError"]
                        .into_iter()
                        .find(|owner| content.eval_bool(&format!("given[1] === '{owner}'")));
                    let own = content.eval_bool("given[0]");
                    assert!(
                        own && owner == Some("world"),
                        "row 7: `this` of a timer is the global of its world, and not: {owner:?}"
                    );
                });
            });
        });
    }

    /// Row 7, found with this step: a listener is given the page's wrapper of the event. `#[dom_struct]` writes
    /// `to_jsval` with the page's slot, and the generated callbacks are given a `&Event`. Step B3.
    #[test]
    #[should_panic(expected = "an argument of a callback is of world 0 and is handed to world 1")]
    fn row_7_the_event_of_a_listener_is_of_its_world() {
        in_two_worlds(STRICT, |page, world| {
            page.in_isolated_world(world, |content| {
                run(
                    content,
                    "globalThis.right = null;
                     document.addEventListener('ping', {
                         handleEvent(e) { right = e instanceof Event; },
                     });",
                );
            });
            assert!(page.fire_trusted_event(Target::Document, "ping", false));
            page.in_isolated_world(world, |content| {
                rule(
                    content,
                    "row 7: the event of a listener is of its world",
                    "return right;",
                );
            });
        });
    }

    /// Row 7. `window.event` is the page's wrapper of the event. Step B3.
    #[test]
    #[should_panic(
        expected = "the value of a native function is of world 0 and is handed to world 1"
    )]
    fn row_7_the_current_event_is_of_the_world_that_asks() {
        in_two_worlds(STRICT, |page, world| {
            page.leave_listeners_unchecked();
            listen_in_the_world(page, world, "globalThis.event instanceof Event");
            page.in_isolated_world(world, |content| {
                rule(
                    content,
                    "row 7: `event` is of the world that asks",
                    "return right;",
                );
            });
        });
    }

    /// Row 2, a field that A3 has not reached (`etc/ci/kept_values_allowed.txt`): a wrapper of the page, by a getter
    /// of the world. Step B3.
    #[test]
    #[should_panic(
        expected = "the value of a native function is of world 0 and is handed to world 1"
    )]
    fn row_2_the_reason_of_a_rejection_is_not_the_pages_wrapper() {
        in_two_worlds(STRICT, |page, world| {
            keep_what_the_world_reads(
                page,
                world,
                "document",
                "ping",
                "PromiseRejectionEvent.reason",
            );
            run(
                page,
                "const promise = Promise.resolve();
                 const reason = document.body;
                 document.dispatchEvent(new PromiseRejectionEvent('ping', { promise, reason }));",
            );
            page.in_isolated_world(world, |content| {
                rule(
                    content,
                    "row 2: the reason of a rejection is not the page's wrapper",
                    "return seen[0] === null;",
                );
            });
        });
    }

    /// Row 9. The registry gives the page's constructors, and would take the world's. Step B3.
    #[test]
    #[should_panic(expected = "row 9: `customElements` is the page's alone")]
    fn row_9_custom_elements_are_the_pages_alone() {
        in_two_worlds(STRICT, |page, world| {
            page.in_isolated_world(world, |content| {
                rule(
                    content,
                    "row 9: `customElements` is the page's alone",
                    "return customElements === null;",
                );
            });
        });
    }

    /// Row 9. The function `size` of a queuing strategy is made once for the `Window`, in the world that asks first.
    /// Step B3.
    #[test]
    #[should_panic(
        expected = "the value of a native function is of world 0 and is handed to world 1"
    )]
    fn row_9_size_of_a_queuing_strategy_is_of_the_world_that_asks() {
        in_two_worlds(STRICT, |page, world| {
            page.check("return new CountQueuingStrategy({ highWaterMark: 1 }).size() === 1;");
            page.in_isolated_world(world, |content| {
                rule(
                    content,
                    "row 9: `size` is a function of the world that asks",
                    "return new CountQueuingStrategy({ highWaterMark: 1 }).size instanceof Function;",
                );
            });
        });
    }

    /// Row 9. There is one `trustedTypes` for the `Window`, and the page's `trusted-types` decides which policies a
    /// world may make. Step B3.
    #[test]
    #[should_panic(expected = "row 9: a page does not decide about the trusted types of a world")]
    fn row_9_a_page_does_not_decide_about_the_trusted_types_of_a_world() {
        in_two_worlds(OPEN, |page, world| {
            set_policy_of_the_page(page, "trusted-types a");
            page.in_isolated_world(world, |content| {
                rule(
                    content,
                    "row 9: a page does not decide about the trusted types of a world",
                    "try { trustedTypes.createPolicy('b', {}); return true; } catch { return false; }",
                );
            });
        });
    }

    /// Row 9. What the page's `trusted-types` refuses a world is reported to the page, with the name. Step B3.
    #[test]
    #[should_panic(expected = "row 9: a page does not hear of the trusted types of a world")]
    fn row_9_a_page_does_not_hear_of_the_trusted_types_of_a_world() {
        beside_a_page(OPEN, |thread, page, world| {
            thread.with_window(page, |page| {
                run(page, COUNT_REPORTS);
                set_policy_of_the_page(page, "trusted-types a");
                page.in_isolated_world(world, |content| {
                    run(
                        content,
                        "try { trustedTypes.createPolicy('b', {}); } catch {}",
                    );
                });
            });
            run_what_is_queued(thread, page);
            thread.with_window(page, |page| {
                rule(
                    page,
                    "row 9: a page does not hear of the trusted types of a world",
                    "return reports === 0;",
                );
            });
        });
    }

    /// Row 9. The default policy of a world becomes the page's, which can call its functions. Step B3.
    #[test]
    #[should_panic(expected = "row 9: the default policy of a world is not the page's")]
    fn row_9_the_default_policy_of_a_world_is_not_the_pages() {
        in_two_worlds(OPEN, |page, world| {
            page.in_isolated_world(world, |content| {
                run(
                    content,
                    "trustedTypes.createPolicy('default', { createHTML: text => text });",
                );
            });
            rule(
                page,
                "row 9: the default policy of a world is not the page's",
                "return trustedTypes.defaultPolicy === null;",
            );
        });
    }

    /// Row 10. The copy is built in the realm of the `Window`, the page's. Step B2.
    #[test]
    #[should_panic(expected = "row 10: a structured clone is of the world that asks")]
    fn row_10_a_structured_clone_is_of_the_world_that_asks() {
        in_two_worlds(STRICT, |page, world| {
            page.in_isolated_world(world, |content| {
                content.check("return structuredClone({ a: [1] }).a[0] === 1;");
                rule(
                    content,
                    "row 10: a structured clone is of the world that asks",
                    "return structuredClone({ a: [1] }) instanceof Object;",
                );
            });
        });
    }
}
