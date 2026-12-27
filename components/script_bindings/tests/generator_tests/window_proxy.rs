// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `WindowProxy` of a window (issue 6 of `docs/design/boa-swap/milestone-4.md`, and decision D3 of
//! `milestone-5.md`).
//!
//! On Boa it is a host object (`Exotic` of our fork) that the window's realm was made with as its `this`
//! (`Window`'s global is made with `create_global_object`, which asks for it when the global is a window's),
//! forwarding to the window's global object, and made the page world's wrapper of the `WindowProxy` DOM object by
//! `script`'s `WindowProxy::new`. What `WindowProxy::new` does with the stand-in is [`make_window_proxy`];
//! `script` itself is not in this test build, so the test set's `WindowProxy` takes the real one's place.
//!
//! - **`this`, `globalThis` and every value that would be the global object are the proxy.**
//! - **A window or `Location` of another origin is refused every operation** with a `SecurityError` (in this build
//!   a string), apart from what HTML's `CrossOriginProperties` name and its child frames.
//! - **Navigation replaces the `Window`**, and the proxy keeps its identity.
//! - **A realm that is not a window's has none**: the global of a worker is its own `this`, as Boa has it.

use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;

use js::context::JSContext;
use js::conversions::{ConversionResult, FromJSValConvertible};
use js::dom::interface::{Context, JsObject, JsResult, JsString, JsValue};
use js::dom::testing::{collect, cross_origin_map};
use js::dom::{
    CrossOriginKind, CrossOriginProperty, DomObject, DomRoot, MaybeUnreflectedDom, PAGE_WORLD,
    existing_wrapper, live_objects, new_window_proxy_object, reuse_window_proxy,
    set_cross_origin_properties, set_window_child_hook, set_window_named_child_hook,
    set_window_proxy_target, window_proxy_object, window_proxy_target,
};
use js::jsapi::{CallArgs, GetNonCCWObjectGlobal, JSObject};
use js::jsval::{ObjectValue, UndefinedValue};
use js::realm::AutoRealm;
use js::rooted;
use js::rust::wrappers2::{IsArgumentsObject, NewFunctionWithReserved, SetAnyPromiseIsHandled};
use script_bindings::callback::{ExceptionHandling, get_callable_property_of, in_callback_realm};
use script_bindings::conversions::{
    native_from_object, native_from_object_static, root_from_handlevalue, root_from_object,
};
use script_bindings::js::{JS_ClearPendingException, JS_GetPendingException, NewPromiseObject};
use script_bindings::principals::{ServoJSPrincipals, set_realm_principals};
use script_bindings::reflector::reflect_dom_object;
use servo_url::{ImmutableOrigin, MutableOrigin};

use crate::DomTypeHolder;
use crate::dom::types::{Location, TestWorkerGlobalScope, Window, WindowProxy};
use crate::globals::worker;
use crate::harness::{Page, new_window_in, with_page, with_window_page_in};
use crate::methods::POSTED;

/// The global object of a window, as a pointer: what the window's wrapper is in the page world.
fn global_of(window: &Window) -> NonNull<JSObject> {
    existing_wrapper(window, PAGE_WORLD).expect("a window is its global's wrapper")
}

/// What `WindowProxy::new` of `script` does on Boa: the realm of the window is entered, the object that the realm
/// was made with as its `this` is taken, and it is made the wrapper of a new browsing context, which is a DOM
/// object in the collector.
fn make_window_proxy(cx: &mut JSContext, window: &Window) -> DomRoot<WindowProxy> {
    let window_jsobject = window.reflector().get_jsobject();
    let mut realm = AutoRealm::new_from_handle(cx, window_jsobject);
    let js_proxy = window_proxy_object(&mut realm);
    assert!(!js_proxy.is_null());
    let proxy = MaybeUnreflectedDom::from_box(Box::new(WindowProxy::for_a_test())).into_root();
    // SAFETY: the object was made by the stand-in, and the browsing context has no wrapper yet.
    unsafe {
        proxy.reflector().init_reflector::<WindowProxy>(js_proxy);
    }
    proxy
}

/// The global object that the window proxy `proxy` points at, as a pointer, null if it points at none.
fn target_of(proxy: &WindowProxy) -> *mut JSObject {
    window_proxy_target(proxy.reflector().get_jsobject())
}

/// `this` of the global code of the realm of `global`, as the script of a page sees it.
fn this_in(page: &mut Page, global: NonNull<JSObject>) -> *mut JSObject {
    rooted!(&in(page.cx()) let rooted_global = global.as_ptr());
    let mut other = Page::in_global(page.cx(), rooted_global.handle());
    other.eval_object("this")
}

/// The message of the panic of `f`.
fn panic_message(f: impl FnOnce()) -> String {
    let payload = catch_unwind(AssertUnwindSafe(f)).expect_err("it did not panic");
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
        .expect("the panic has a message")
}

#[test]
fn a_windows_proxy_is_the_this_of_its_realm_and_points_at_the_window() {
    with_window_page_in(|page, window, _| {
        let global = global_of(window);
        let this = page.eval_object("this");
        assert_ne!(
            this,
            global.as_ptr(),
            "script does not hold the global object"
        );
        assert_eq!(page.eval_object("globalThis"), this);
        assert_eq!(
            page.eval_object("window"),
            this,
            "a `Window` that glue returns is the proxy"
        );
        assert_eq!(page.eval_object("(function () { return this; })()"), this);
        assert_eq!(page.eval_object("Function('return this')()"), this);
        page.check("return window === globalThis && this !== undefined;");

        let proxy = make_window_proxy(page.cx(), window);
        let js_proxy = proxy.reflector().get_jsobject();

        // The proxy is that object, and it is the page world's wrapper of the browsing context.
        assert_eq!(js_proxy.get(), this);
        assert_eq!(
            existing_wrapper(&*proxy, PAGE_WORLD).map(NonNull::as_ptr),
            Some(this)
        );
        // Its `Window` is reachable from it.
        assert_eq!(target_of(&proxy), global.as_ptr());
        // And nothing else that the window made is the proxy: the window's own wrapper is its global object.
        assert_eq!(window.reflector().get_jsobject().get(), global.as_ptr());
    });
}

#[test]
fn what_script_does_to_the_proxy_is_done_to_the_global_object() {
    with_window_page_in(|page, _, _| {
        page.check(
            "window.x = 1; if (x !== 1 || globalThis.x !== 1) return false;
             globalThis.y = 2; if (y !== 2 || !('y' in window)) return false;
             return Object.keys(window).includes('x') && delete window.x && typeof x === 'undefined';",
        );
        page.check(
            "if (Object.getPrototypeOf(window) !== Window.prototype || !(window instanceof Window)) return false;
             Object.setPrototypeOf(window, Window.prototype);
             if (Reflect.setPrototypeOf(window, {})) return false;
             if (Reflect.preventExtensions(window) || !Object.isExtensible(window)) return false;
             return window.window === window;",
        );
        // A property is reported and defined as the global object has it, also one that is not configurable.
        page.check(
            "const found = Object.getOwnPropertyDescriptor(window, 'window');
             if (found.configurable !== true || found.get === undefined) return false;
             if (!Reflect.defineProperty(window, 'z', { value: 1, configurable: false })) return false;
             if (Object.getOwnPropertyDescriptor(window, 'z').configurable !== false) return false;
             if (Reflect.defineProperty(window, 'z', { value: 3 }) || window.z !== 1) return false;
             return Object.getOwnPropertyDescriptor(window, 'nothing') === undefined;",
        );
        // What script puts on `Object.prototype` is not read as a part of a descriptor by the traps.
        // (`defineProperty` itself reads inherited fields of what it is given, so that one has no prototype.)
        page.check(
            "Object.prototype.get = () => 0; Object.prototype.configurable = false;
             try {
                 window.q = 4;
                 Object.defineProperty(window, 'r', { __proto__: null, value: 5 });
                 return window.q === 4 && window.r === 5 &&
                     Object.getOwnPropertyDescriptor(window, 'q').value === 4;
             } finally { delete Object.prototype.get; delete Object.prototype.configurable; }",
        );
        // Accessors are called with the proxy, and the glue finds the `Window` in it.
        page.check(
            "Object.defineProperty(window, 'me', { get() { return this; }, configurable: true });
             if (window.me !== window) return false;
             window.name = 'n'; return window.name === 'n' && name === 'n';",
        );
    });
}

/// Gives the realm of `window` the principals of `origin`, as `Window::new` of `script` does.
fn set_origin(page: &mut Page, window: &Window, origin: &MutableOrigin) {
    let principals = ServoJSPrincipals::new::<DomTypeHolder>(origin);
    let mut realm = AutoRealm::new(page.cx(), global_of(window));
    set_realm_principals(&mut realm, &principals);
}

/// What is refused on `other`, the window proxy of another window, and on `theirs`, its `Location`: each is one
/// thing that a page can do with either.
const OPERATIONS: &[&str] = &[
    "o.variable",
    "o.variable = 2",
    "o.document",
    "o.answer()",
    "o.name",
    "o.href",
    "o.ANSWER",
    "o[0]",
    "o[Symbol.iterator]",
    "o[Symbol.for('mine')]",
    "'variable' in o",
    "delete o.variable",
    "delete o.then",
    "o.then = 1",
    "Object.getOwnPropertyDescriptor(o, 'variable')",
    "Object.defineProperty(o, 'planted', { value: 1 })",
    "Object.defineProperty(o, 'then', { value: 1 })",
    "Reflect.get(o, 'variable')",
    "Reflect.set(o, 'variable', 2)",
    "Object.create(o).variable",
    // The paths that ask `HasProperty` and `Get` in one (the engine's `__try_get__`).
    "Object.defineProperty({}, 'a', o)",
    "Array.prototype.indexOf.call(o, 1)",
    "with (o) { variable }",
];

/// The members of this realm, called on the other window.
const MEMBERS: &[&str] = &[
    "Object.getOwnPropertyDescriptor(window, 'document').get.call(o)",
    // A member that `Window` inherits.
    "window.dispatch.call(o, 'planted')",
    // A `[LegacyLenientThis]` member ignores a wrong `this`, but not a window that may not be reached.
    "Object.getOwnPropertyDescriptor(TestAttributeExtras.prototype, 'lax').get.call(o)",
    "Object.getOwnPropertyDescriptor(TestAttributeExtras.prototype, 'lax').set.call(o, 'planted')",
];

/// What a window of another origin answers, to `o` and `theirs` alike (HTML's internal methods of a window of
/// another origin, without its members).
const ANSWERED: &str = "
    for (const o of [other, theirs]) {
        if (Object.getPrototypeOf(o) !== null || o instanceof Object) return false;
        if (!Reflect.setPrototypeOf(o, null) || Reflect.setPrototypeOf(o, {})) return false;
        if (!Reflect.isExtensible(o) || Reflect.preventExtensions(o)) return false;
        for (const key of ['then', Symbol.toStringTag, Symbol.hasInstance, Symbol.isConcatSpreadable]) {
            if (!(key in o) || o[key] !== undefined || Object.create(o)[key] !== undefined) return false;
            const found = Object.getOwnPropertyDescriptor(o, key);
            if (found.value !== undefined || found.writable || found.enumerable || !found.configurable ||
                Object.getPrototypeOf(found) !== Object.prototype) return false;
        }
        if (Object.prototype.toString.call(o) !== '[object Object]') return false;
    }
    return true;";

/// A `Location` of `window`, which script of the page has as `name`.
fn define_location(page: &mut Page, window: &Window, name: &str) -> DomRoot<Location> {
    let location: DomRoot<Location> = {
        let mut realm = AutoRealm::new(page.cx(), global_of(window));
        reflect_dom_object::<DomTypeHolder, _, _>(
            &mut realm,
            Box::new(Location::for_a_test()),
            window,
        )
    };
    page.define_object(name, location.reflector().get_jsobject().get());
    location
}

/// Gives a class's private elements to `o`.
const ADD_PRIVATE: &[&str] = &[
    "class C extends Base { #field = 1 }; new C(o);",
    "class C extends Base { #method() {} }; new C(o);",
    "class C extends Base { get #accessor() { return 1 } }; new C(o);",
];

/// Makes a second window of `origin`, with a variable and a function, and makes its proxy the variable `other` of
/// the page.
fn other_window(page: &mut Page, origin: &MutableOrigin) -> DomRoot<Window> {
    let other = new_window_in(page.cx(), origin);
    set_origin(page, &other, origin);
    let global = global_of(&other);
    rooted!(&in(page.cx()) let rooted_global = global.as_ptr());
    let proxy = {
        let mut theirs = Page::in_global(page.cx(), rooted_global.handle());
        theirs.check("globalThis.variable = 1; globalThis.answer = () => 42; window.name = 'theirs'; return true;");
        theirs.eval_object("this")
    };
    page.define_object("other", proxy);
    other
}

thread_local! {
    /// What the host was told around promise jobs: whether a job began or ended, and the address of the global
    /// object of its realm.
    static SURROUNDED: RefCell<Vec<(bool, usize)>> = const { RefCell::new(Vec::new()) };
}

fn no_incumbent(_: &mut JSContext) -> *mut JSObject {
    std::ptr::null_mut()
}

fn surround(cx: &mut JSContext, global: *mut JSObject, run: &mut dyn FnMut(&mut JSContext)) {
    SURROUNDED.with_borrow_mut(|seen| seen.push((true, global as usize)));
    run(cx);
    SURROUNDED.with_borrow_mut(|seen| seen.push((false, global as usize)));
}

#[test]
fn each_promise_job_runs_as_the_host_prepares_it_with_the_global_of_its_realm() {
    with_window_page_in(|page, window, origin| {
        set_origin(page, window, origin);
        js::jobs::settings_with(
            page.cx(),
            js::jobs::Settings {
                incumbent: no_incumbent,
                run_a_script: surround,
                run_a_callback: surround,
            },
        );
        let other = other_window(page, origin);
        let first = global_of(window).as_ptr() as usize;
        let second = global_of(&other).as_ptr() as usize;

        page.check("Promise.resolve().then(() => 1); return true;");
        rooted!(&in(page.cx()) let global = global_of(&other).as_ptr());
        Page::in_global(page.cx(), global.handle())
            .check("Promise.resolve().then(() => 1); return true;");
        // A task is not a promise job: the host is not told of it.
        js::rust::microtasks::enqueue(page.cx(), Box::new(|_| {}));
        page.run_jobs();

        SURROUNDED.with_borrow(|seen| {
            assert_eq!(
                *seen,
                [
                    (true, first),
                    (false, first),
                    (true, second),
                    (false, second)
                ]
            );
        });
    });
}

#[test]
fn a_window_of_another_origin_is_refused_every_operation() {
    with_window_page_in(|page, window, origin| {
        set_origin(page, window, origin);
        let stranger = MutableOrigin::new(ImmutableOrigin::new_opaque());
        let _other = other_window(page, &stranger);
        let _location = define_location(page, &_other, "theirs");
        for target in ["other", "theirs"] {
            for operation in OPERATIONS.iter().chain(MEMBERS) {
                // `with` is not of strict code, and `check` runs sloppy code.
                page.check(&format!(
                    "const o = {target}; try {{ {operation}; }} \
                     catch (error) {{ return error === 'SecurityError'; }} return false;"
                ));
            }
        }
        page.check(ANSWERED);
        // Nor on the empty `WindowProxy` of a frame of another script thread that points at it.
        rooted!(&in(page.cx()) let target = global_of(&_other).as_ptr());
        rooted!(&in(page.cx()) let remote = new_window_proxy_object(target.handle()));
        page.define_object("remote", remote.get());
        page.check(
            "try { Object.getOwnPropertyDescriptor(window, 'document').get.call(remote); }
             catch (error) { return error === 'SecurityError'; } return false;",
        );
        // The proxy itself can be held and compared.
        page.check("return other === other && other !== window && typeof other === 'object';");
    });
}

#[test]
fn a_window_of_the_same_origin_is_reached() {
    with_window_page_in(|page, window, origin| {
        set_origin(page, window, origin);
        let other = other_window(page, origin);
        page.check(
            "return other.variable === 1 && other.answer() === 42 && other.name === 'theirs' &&
                 other.window === other && 'variable' in other;",
        );
        page.check(
            "other.variable = 2; return other.variable === 2 && typeof variable === 'undefined';",
        );
        page.check(
            "return Object.getOwnPropertyDescriptor(window, 'window').get.call(other) === other;",
        );
        // A realm without principals is reached by no other.
        {
            let mut realm = AutoRealm::new(page.cx(), global_of(&other));
            let fresh = MutableOrigin::new(ImmutableOrigin::new_opaque());
            set_realm_principals(&mut realm, &ServoJSPrincipals::new::<DomTypeHolder>(&fresh));
        }
        page.check("try { other.variable; } catch (error) { return error === 'SecurityError'; } return false;");
    });
}

/// An accessor of the global object that script reaches by a name alone gets the proxy, never the global object
/// (our fork's topic `global-accessor-this`).
#[test]
fn an_accessor_read_by_a_name_alone_gets_the_window() {
    with_window_page_in(|page, _, _| {
        page.check(
            "Object.defineProperty(window, 'me', {
                 get() { return this; }, set(value) { value.seen = this; }, configurable: true });
             const box = {};
             me = box;
             return me === window && typeof me === 'object' && (() => me)() === window &&
                 eval('me') === window && box.seen === window;",
        );
    });
}

/// What `call_setup` and `customElements.define` do with an object that script gave is to enter its realm and read
/// it there. For a window of another origin that must not enter the window's realm, which would pass the check.
#[test]
fn entering_the_realm_of_a_window_of_another_origin_reads_nothing_of_it() {
    with_window_page_in(|page, window, origin| {
        set_origin(page, window, origin);
        let stranger = MutableOrigin::new(ImmutableOrigin::new_opaque());
        for (their_origin, refused) in [(&stranger, true), (origin, false)] {
            let _other = other_window(page, their_origin);
            let proxy = page.eval_object("other");
            rooted!(&in(page.cx()) let proxy = proxy);
            page.in_the_realm(|cx| {
                // SAFETY: the proxy is rooted above.
                let found = unsafe {
                    in_callback_realm(
                        cx,
                        proxy.get(),
                        ExceptionHandling::Rethrow,
                        |_| unreachable!(),
                        |cx| get_callable_property_of(cx, proxy.get(), c"answer").is_ok(),
                    )
                };
                assert_eq!(found, !refused);
                rooted!(&in(cx) let mut exception = UndefinedValue());
                assert_eq!(JS_GetPendingException(cx, exception.handle_mut()), refused);
                JS_ClearPendingException(cx);
            });
        }
    });
}

/// An argument of an interface type is converted by `root_from_handlevalue` or `DomRoot<T>::from_jsval`, and
/// glue has `root_from_object` and `native_from_object` besides. None follows the proxy of a window that the
/// current realm may not reach, and none leaves an exception pending: the caller throws its `TypeError`.
#[test]
fn a_conversion_does_not_follow_the_proxy_of_a_window_of_another_origin() {
    with_window_page_in(|page, window, origin| {
        set_origin(page, window, origin);
        let stranger = MutableOrigin::new(ImmutableOrigin::new_opaque());
        for (their_origin, refused) in [(&stranger, true), (origin, false)] {
            let other = other_window(page, their_origin);
            let proxy = page.eval_object("other");
            rooted!(&in(page.cx()) let value = ObjectValue(proxy));
            page.in_the_realm(|cx| {
                rooted!(&in(cx) let mut exception = UndefinedValue());
                let mut nothing_pending = |cx: &mut JSContext| {
                    assert!(!JS_GetPendingException(cx, exception.handle_mut()));
                };
                let found = root_from_handlevalue::<Window>(cx, value.handle());
                assert_eq!(found.is_err(), refused);
                if let Ok(found) = found {
                    assert!(std::ptr::eq(&*found, &*other));
                }
                nothing_pending(cx);
                let converted = DomRoot::<Window>::from_jsval(cx, value.handle(), ());
                assert_eq!(
                    matches!(converted, Ok(ConversionResult::Failure(_))),
                    refused
                );
                assert_eq!(
                    matches!(converted, Ok(ConversionResult::Success(_))),
                    !refused
                );
                nothing_pending(cx);
                // SAFETY: the proxy is rooted above.
                unsafe {
                    assert_eq!(root_from_object::<Window>(cx, proxy).is_err(), refused);
                    assert_eq!(native_from_object::<Window>(cx, proxy).is_err(), refused);
                    // It has no context to ask with, and follows no window proxy.
                    assert!(native_from_object_static::<Window>(proxy).is_err());
                }
                nothing_pending(cx);
            });
        }
    });
}

/// In a realm that was left, a DOM attribute that is read by a name alone is read on that realm's own window,
/// not on the one that the proxy points at now (issue #912). The next window is of another origin, so reading the
/// attribute on it would throw.
#[test]
fn a_dom_attribute_read_by_a_name_alone_in_a_realm_that_was_left_reads_its_own_window() {
    with_window_page_in(|page, first, origin| {
        set_origin(page, first, origin);
        let proxy = make_window_proxy(page.cx(), first);
        page.check("return window === this;");

        let stranger = MutableOrigin::new(ImmutableOrigin::new_opaque());
        let second = new_window_in(page.cx(), &stranger);
        set_origin(page, &second, &stranger);
        rooted!(&in(page.cx()) let new_target = global_of(&second).as_ptr());
        set_window_proxy_target(proxy.reflector().get_jsobject(), new_target.handle());

        // The window's proxy is the same object, whatever it points at.
        page.check("return window === this && typeof window === 'object';");
    });
}

#[test]
fn a_window_that_has_no_principals_is_reached_from_its_own_realm_only() {
    with_window_page_in(|page, _, origin| {
        let other = new_window_in(page.cx(), origin);
        let global = global_of(&other);
        let proxy = this_in(page, global);
        page.define_object("other", proxy);
        // The page has no principals either, so no `DOMException` is made for it: it is a `TypeError`.
        page.check(
            "try { other.document; } catch (error) { return error instanceof TypeError; } return false;",
        );
        page.check("window.mine = 1; return window.mine === 1;");
    });
}

#[test]
fn the_next_window_of_a_browsing_context_has_the_same_proxy_for_its_this() {
    with_window_page_in(|page, first, origin| {
        set_origin(page, first, origin);
        let proxy = make_window_proxy(page.cx(), first);
        let object = proxy.reflector().get_jsobject().get();
        page.check("globalThis.which = 'first'; return true;");

        reuse_window_proxy(page.cx(), proxy.reflector().get_jsobject());
        let second = new_window_in(page.cx(), origin);
        set_origin(page, &second, origin);
        let second_global = global_of(&second);
        // Until the browsing context is told, the proxy forwards to the window that it did.
        assert_eq!(target_of(&proxy), global_of(first).as_ptr());
        assert_eq!(this_in(page, second_global), object);

        rooted!(&in(page.cx()) let new_target = second_global.as_ptr());
        set_window_proxy_target(proxy.reflector().get_jsobject(), new_target.handle());
        {
            rooted!(&in(page.cx()) let rooted_global = second_global.as_ptr());
            let mut theirs = Page::in_global(page.cx(), rooted_global.handle());
            theirs.check(
                "globalThis.which = 'second';
                 return this === window && window === globalThis && window.which === 'second';",
            );
        }
        // Script of the first window holds the same object, and reaches the second window with it.
        page.check("return this.which === 'second' && which === 'first';");

        // Only the next realm gets it: the one after has a proxy of its own.
        let third = new_window_in(page.cx(), origin);
        assert_ne!(this_in(page, global_of(&third)), object);
    });
}

#[test]
fn a_window_of_another_origin_after_a_navigation_has_its_proxy_to_itself() {
    with_window_page_in(|page, first, origin| {
        set_origin(page, first, origin);
        let proxy = make_window_proxy(page.cx(), first);

        reuse_window_proxy(page.cx(), proxy.reflector().get_jsobject());
        let stranger = MutableOrigin::new(ImmutableOrigin::new_opaque());
        let second = new_window_in(page.cx(), &stranger);
        set_origin(page, &second, &stranger);
        let second_global = global_of(&second);
        rooted!(&in(page.cx()) let new_target = second_global.as_ptr());
        set_window_proxy_target(proxy.reflector().get_jsobject(), new_target.handle());
        {
            rooted!(&in(page.cx()) let rooted_global = second_global.as_ptr());
            let mut theirs = Page::in_global(page.cx(), rooted_global.handle());
            // Nothing of the first window's realm is in the way, or comes through.
            theirs.check(
                "window.x = 1; window.x = 2; this.y = 3;
                 Object.defineProperty(window, 'z', { value: 4 });
                 return x === 2 && y === 3 && z === 4 && delete window.x &&
                     Object.getOwnPropertyDescriptor(window, 'y').value === 3 &&
                     Object.getPrototypeOf(Object.getOwnPropertyDescriptor(window, 'y')) === Object.prototype &&
                     Object.getPrototypeOf(Object.keys(window)) === Array.prototype;",
            );
        }
        // And the first window's script is refused.
        page.check(
            "try { this.y; } catch (error) { return error === 'SecurityError'; } return false;",
        );
    });
}

#[test]
fn only_a_window_proxy_is_reused() {
    with_window_page_in(|page, _, origin| {
        let plain = page.eval_object("({})");
        rooted!(&in(page.cx()) let rooted_plain = plain);
        reuse_window_proxy(page.cx(), rooted_plain.handle());
        let second = new_window_in(page.cx(), origin);
        assert_ne!(this_in(page, global_of(&second)), plain);
    });
}

/// The object of a `WindowProxy` that was made for a page of another script thread is the `this` of the realm
/// that the browsing context gets in this one.
#[test]
fn the_proxy_of_a_window_elsewhere_becomes_the_next_realms_this() {
    with_window_page_in(|page, first, origin| {
        rooted!(&in(page.cx()) let target = global_of(first).as_ptr());
        rooted!(&in(page.cx()) let remote = new_window_proxy_object(target.handle()));
        reuse_window_proxy(page.cx(), remote.handle());
        let second = new_window_in(page.cx(), origin);
        assert_eq!(this_in(page, global_of(&second)), remote.get());
    });
}

#[test]
fn a_second_window_gets_a_proxy_of_its_own() {
    with_window_page_in(|page, first, origin| {
        // Same origin, and so the same world: the proxies are two objects all the same.
        let second = new_window_in(page.cx(), origin);
        let first_global = global_of(first);
        let second_global = global_of(&second);
        assert_ne!(first_global, second_global);

        let first_proxy = make_window_proxy(page.cx(), first);
        let second_proxy = make_window_proxy(page.cx(), &second);
        let first_object = first_proxy.reflector().get_jsobject().get();
        let second_object = second_proxy.reflector().get_jsobject().get();
        assert_ne!(first_object, second_object, "one proxy for each window");

        assert_eq!(target_of(&first_proxy), first_global.as_ptr());
        assert_eq!(target_of(&second_proxy), second_global.as_ptr());

        // Each is the `this` of its own window's realm.
        assert_eq!(this_in(page, first_global), first_object);
        assert_eq!(this_in(page, second_global), second_object);
    });
}

#[test]
fn navigation_replaces_the_window_that_the_proxy_points_at_and_the_proxy_stays() {
    with_window_page_in(|page, first, origin| {
        let second = new_window_in(page.cx(), origin);
        let first_global = global_of(first);
        let second_global = global_of(&second);
        let proxy = make_window_proxy(page.cx(), first);
        let before = proxy.reflector().get_jsobject().get();
        assert_eq!(target_of(&proxy), first_global.as_ptr());

        // The browsing context gets its next `Window` (`WindowProxy::set_window`): it is the same proxy object, and
        // it points at the new window.
        rooted!(&in(page.cx()) let new_target = second_global.as_ptr());
        set_window_proxy_target(proxy.reflector().get_jsobject(), new_target.handle());
        assert_eq!(proxy.reflector().get_jsobject().get(), before);
        assert_eq!(target_of(&proxy), second_global.as_ptr());

        // And back: the old window is not kept as a second target.
        rooted!(&in(page.cx()) let old_target = first_global.as_ptr());
        set_window_proxy_target(proxy.reflector().get_jsobject(), old_target.handle());
        assert_eq!(proxy.reflector().get_jsobject().get(), before);
        assert_eq!(target_of(&proxy), first_global.as_ptr());
    });
}

#[test]
fn the_proxy_of_a_window_elsewhere_is_another_origins_and_is_in_that_windows_realm() {
    with_window_page_in(|page, first, origin| {
        set_origin(page, first, origin);
        let first_global = global_of(first);
        // What stands for the `DissimilarOriginWindow`: a global that is no window of this thread, of the same
        // origin, which must not matter.
        let worker = worker::Wrap(
            page.cx(),
            origin,
            Box::new(TestWorkerGlobalScope::for_a_test()),
        );
        let elsewhere =
            existing_wrapper(&*worker, PAGE_WORLD).expect("a worker is its global's wrapper");
        rooted!(&in(page.cx()) let target = elsewhere.as_ptr());
        rooted!(&in(page.cx()) let proxy = new_window_proxy_object(target.handle()));
        assert_eq!(window_proxy_target(proxy.handle()), elsewhere.as_ptr());

        // Its realm is that of the window it points at, but no other realm enters it.
        // SAFETY: the object is rooted above.
        assert_eq!(
            unsafe { GetNonCCWObjectGlobal(proxy.get()) },
            elsewhere.as_ptr()
        );
        page.in_the_realm(|cx| {
            let realm = AutoRealm::new(cx, NonNull::new(proxy.get()).unwrap());
            assert_eq!(realm.global().get(), first_global.as_ptr());
        });

        rooted!(&in(page.cx()) let first_object = first_global.as_ptr());
        {
            let mut outer = Page::in_global(page.cx(), first_object.handle());
            outer.define_object("remote", proxy.get());
            outer.check(
                "if (Object.getPrototypeOf(remote) !== null || remote.then !== undefined) return false;
                 // Its global says of no member that another origin reaches it.
                 if (Reflect.ownKeys(remote).length !== 4 || Object.keys(remote).length !== 0) return false;
                 for (const operation of [() => remote.document, () => 'toString' in remote,
                                          () => remote.window]) {
                     try { operation(); return false; }
                     catch (error) { if (error !== 'SecurityError') return false; }
                 }
                 return true;",
            );
        }

        // The browsing context navigates to a page of this thread: the same object points at it.
        set_window_proxy_target(proxy.handle(), first_object.handle());
        page.define_object("remote", proxy.get());
        page.check("return remote.window === window;");
    });
}

#[test]
fn a_locations_realm_is_entered_only_from_a_realm_that_may_reach_its_window() {
    with_window_page_in(|page, first, origin| {
        set_origin(page, first, origin);
        let second = new_window_in(page.cx(), origin);
        set_origin(page, &second, origin);
        let first_global = global_of(first);
        let second_global = global_of(&second);
        let location: DomRoot<Location> = {
            let mut realm = AutoRealm::new(page.cx(), second_global);
            reflect_dom_object::<DomTypeHolder, _, _>(
                &mut realm,
                Box::new(Location::for_a_test()),
                &*second,
            )
        };
        let object = location.reflector().get_jsobject().get();

        page.in_the_realm(|cx| {
            let realm = AutoRealm::new(cx, NonNull::new(object).unwrap());
            assert_eq!(realm.global().get(), second_global.as_ptr());
        });

        // Its window goes to another origin: entering its realm would pass the check that this one fails.
        let stranger = MutableOrigin::new(ImmutableOrigin::new_opaque());
        set_origin(page, &second, &stranger);
        page.in_the_realm(|cx| {
            {
                let realm = AutoRealm::new(cx, NonNull::new(object).unwrap());
                assert_eq!(realm.global().get(), first_global.as_ptr());
            }
            // SAFETY: the object is rooted by `location`.
            assert!(unsafe { root_from_object::<Location>(cx, object) }.is_err());
        });
    });
}

/// The prototype slot of a window proxy or a `Location` has the `Object.prototype` of the realm that was current
/// when the proxy was made, so an object that has one in its chain of prototypes is not taken for that realm's: it
/// is the current realm's, also when the other window is of another origin.
#[test]
fn an_object_whose_prototype_is_of_another_window_is_in_the_current_realm() {
    with_window_page_in(|page, first, origin| {
        set_origin(page, first, origin);
        let first_global = global_of(first).as_ptr();
        let stranger = MutableOrigin::new(ImmutableOrigin::new_opaque());
        for their_origin in [origin, &stranger] {
            let other = other_window(page, their_origin);
            let location: DomRoot<Location> = {
                let mut realm = AutoRealm::new(page.cx(), global_of(&other));
                reflect_dom_object::<DomTypeHolder, _, _>(
                    &mut realm,
                    Box::new(Location::for_a_test()),
                    &*other,
                )
            };
            page.define_object("theirLocation", location.reflector().get_jsobject().get());
            for code in [
                "Object.create(window)",
                "Object.create(other)",
                "Object.create(Object.create(other))",
                "Object.create(theirLocation)",
            ] {
                rooted!(&in(page.cx()) let object = page.eval_object(code));
                page.in_the_realm(|cx| {
                    // SAFETY: the object is rooted above.
                    let global = unsafe { GetNonCCWObjectGlobal(object.get()) };
                    assert_eq!(global, first_global, "{code}");
                    let realm = AutoRealm::new(cx, NonNull::new(object.get()).unwrap());
                    assert_eq!(realm.global().get(), first_global, "{code}");
                });
            }
        }
    });
}

#[test]
fn only_a_window_proxy_has_a_target_and_only_a_windows_realm_has_a_proxy() {
    with_window_page_in(|page, window, _| {
        let global = global_of(window);
        // The global object and a plain object are not window proxies: they point at nothing.
        let plain = page.eval_object("({})");
        rooted!(&in(page.cx()) let rooted_plain = plain);
        assert!(window_proxy_target(rooted_plain.handle()).is_null());
        assert!(window_proxy_target(window.reflector().get_jsobject()).is_null());
        // A plain object cannot be given a target either.
        let message = panic_message(|| {
            set_window_proxy_target(rooted_plain.handle(), window.reflector().get_jsobject());
        });
        assert!(message.contains("not a window proxy's"), "{message}");

        // A realm has one object for a proxy, and one `WindowProxy` takes it.
        let _proxy = make_window_proxy(page.cx(), window);
        let message = panic_message(|| {
            let mut realm = AutoRealm::new(page.cx(), global);
            window_proxy_object(&mut realm);
        });
        assert!(
            message.contains("taken the realm's this already"),
            "{message}"
        );
    });
}

#[test]
fn the_global_of_a_realm_that_is_not_a_window_is_its_own_this() {
    with_page(|page| {
        // The runtime's own realm, and a worker's global: Boa's default, no object for a proxy.
        page.check("return this === globalThis;");
        let message = panic_message(|| {
            page.in_the_realm(|realm| {
                window_proxy_object(realm);
            });
        });
        assert!(
            message.contains("not that of a window's global"),
            "{message}"
        );

        let origin = MutableOrigin::new(ImmutableOrigin::new_opaque());
        let worker = worker::Wrap(
            page.cx(),
            &origin,
            Box::new(TestWorkerGlobalScope::for_a_test()),
        );
        let global =
            existing_wrapper(&*worker, PAGE_WORLD).expect("a worker is its global's wrapper");
        assert_eq!(this_in(page, global), global.as_ptr());
        let message = panic_message(|| {
            let mut realm = AutoRealm::new(page.cx(), global);
            window_proxy_object(&mut realm);
        });
        assert!(
            message.contains("not that of a window's global"),
            "{message}"
        );
    });
}

/// A cache that a read or write has warmed must not answer for a window that the object has moved on to.
#[test]
fn a_warm_read_of_a_window_that_navigates_away_is_refused() {
    with_window_page_in(|page, first, origin| {
        set_origin(page, first, origin);
        let other = other_window(page, origin);
        page.check(
            "globalThis.inherits = Object.create(other);
             globalThis.sites = [
                 () => other.variable,
                 () => { other.variable = 1; },
                 () => inherits.variable,
                 () => other.name,
             ];
             for (const site of sites) for (let i = 0; i < 2000; i++) site();
             return true;",
        );
        let stranger = MutableOrigin::new(ImmutableOrigin::new_opaque());
        let next = new_window_in(page.cx(), &stranger);
        set_origin(page, &next, &stranger);
        rooted!(&in(page.cx()) let proxy = page.eval_object("other"));
        rooted!(&in(page.cx()) let target = global_of(&next).as_ptr());
        set_window_proxy_target(proxy.handle(), target.handle());
        page.check(
            "return sites.every(site => {
                 try { site(); } catch (error) { return error === 'SecurityError'; }
                 return false;
             });",
        );
        drop(other);
    });
}

#[test]
fn no_private_element_is_added_to_a_window_proxy_or_a_location() {
    with_window_page_in(|page, window, origin| {
        set_origin(page, window, origin);
        let stranger = MutableOrigin::new(ImmutableOrigin::new_opaque());
        for their_origin in [origin, &stranger] {
            let other = other_window(page, their_origin);
            let _location = define_location(page, &other, "theirs");
            for target in ["window", "other", "theirs"] {
                for add in ADD_PRIVATE {
                    page.check(&format!(
                        "class Base {{ constructor(o) {{ return o; }} }}; const o = {target};
                         try {{ {add} }} catch (error) {{ return error instanceof TypeError; }} return false;"
                    ));
                }
            }
        }
        // An ordinary object takes them.
        for add in ADD_PRIVATE {
            page.check(&format!(
                "class Base {{ constructor(o) {{ return o; }} }}; const o = {{}}; {add} return true;"
            ));
        }
    });
}

/// `IsArgumentsObject` runs no script, though a window proxy and a `Location` read their tag as the page says.
#[test]
fn asking_whether_an_object_is_an_arguments_object_runs_no_getter_of_a_window_or_a_location() {
    with_window_page_in(|page, window, origin| {
        set_origin(page, window, origin);
        let _location = define_location(page, window, "here");
        page.check(
            "globalThis.reads = 0;
             for (const o of [window, here]) {
                 Object.defineProperty(o, Symbol.toStringTag, {
                     get() { reads++; return 'Arguments'; }, configurable: true });
             }
             return String(window) === '[object Arguments]' && String(here) === '[object Arguments]' &&
                 reads === 2;",
        );
        for (code, expected) in [
            ("(function () { return arguments })()", true),
            ("window", false),
            ("here", false),
            (
                "(function () { return Object.setPrototypeOf(arguments, window) })()",
                false,
            ),
            (
                "(function () { return Object.setPrototypeOf(arguments, here) })()",
                false,
            ),
        ] {
            rooted!(&in(page.cx()) let object = page.eval_object(code));
            page.in_the_realm(|_| {
                // SAFETY: the object is rooted above, and the context is not in use.
                let found = unsafe { IsArgumentsObject(object.handle()) };
                assert_eq!(found, expected, "{code}");
            });
        }
        page.check("return reads === 2;");
    });
}

/// The windows and messages that `postMessage` was called with since the last call.
fn posted() -> Vec<(usize, String)> {
    POSTED.take()
}

fn address_of(window: &Window) -> usize {
    window as *const Window as usize
}

#[test]
fn another_origin_calls_post_message_as_a_function_of_its_own_realm() {
    with_window_page_in(|page, window, origin| {
        set_origin(page, window, origin);
        let stranger = MutableOrigin::new(ImmutableOrigin::new_opaque());
        let other = other_window(page, &stranger);
        let _location = define_location(page, &other, "theirs");
        posted();

        page.check(
            "const f = other.postMessage;
             if (typeof f !== 'function' || f.name !== 'postMessage' || f.length !== 1) return false;
             if (Object.getPrototypeOf(f) !== Function.prototype || f === window.postMessage) return false;
             if (other.postMessage !== f || !('postMessage' in other)) return false;
             const found = Object.getOwnPropertyDescriptor(other, 'postMessage');
             return found.value === f && !found.writable && !found.enumerable && found.configurable &&
                 Reflect.get(other, 'postMessage') === f && Object.create(other).postMessage === f;",
        );
        page.check("other.postMessage('called'); return true;");
        // This window's own function takes a window of another origin too.
        page.check("window.postMessage.call(other, 'borrowed'); return true;");
        assert_eq!(
            posted(),
            [
                (address_of(&other), "called".to_owned()),
                (address_of(&other), "borrowed".to_owned()),
            ]
        );

        // What is thrown is of the realm that asks: a wrong `this`, no argument, and one that does not convert.
        page.check(
            "return [
                 () => other.postMessage.call({}, 'x'),
                 () => other.postMessage.call(theirs, 'x'),
                 () => other.postMessage(),
                 () => other.postMessage(Symbol()),
             ].every(call => {
                 try { call(); } catch (error) { return error instanceof TypeError; }
                 return false;
             });",
        );
        // The property cannot be changed, and a `Location` gives no `postMessage`.
        page.check(
            "return [
                 () => { other.postMessage = 1; },
                 () => { delete other.postMessage; },
                 () => Object.defineProperty(other, 'postMessage', { value: 1 }),
                 () => theirs.postMessage,
                 () => Object.getOwnPropertyDescriptor(theirs, 'postMessage'),
             ].every(site => {
                 try { site(); } catch (error) { return error === 'SecurityError'; }
                 return false;
             });",
        );
        assert_eq!(posted(), []);
    });
}

#[test]
fn a_window_keeps_one_cross_origin_function_for_each_realm_that_asks() {
    with_window_page_in(|page, window, origin| {
        set_origin(page, window, origin);
        let stranger = MutableOrigin::new(ImmutableOrigin::new_opaque());
        let _other = other_window(page, &stranger);
        let sibling = new_window_in(page.cx(), origin);
        set_origin(page, &sibling, origin);
        rooted!(&in(page.cx()) let global = global_of(&sibling).as_ptr());
        let proxy = Page::in_global(page.cx(), global.handle()).eval_object("this");
        page.define_object("sibling", proxy);

        // Asked through another realm's `Reflect`, the function is that realm's.
        page.check(
            "const mine = other.postMessage;
             const theirs = sibling.Reflect.get(other, 'postMessage');
             globalThis.kept = mine;
             return theirs !== mine && sibling.Reflect.get(other, 'postMessage') === theirs &&
                 Object.getPrototypeOf(theirs) === sibling.Function.prototype &&
                 other.postMessage === mine;",
        );

        // After a navigation the functions are the new window's.
        let next = new_window_in(page.cx(), &stranger);
        set_origin(page, &next, &stranger);
        rooted!(&in(page.cx()) let proxy = page.eval_object("other"));
        rooted!(&in(page.cx()) let target = global_of(&next).as_ptr());
        set_window_proxy_target(proxy.handle(), target.handle());
        posted();
        page.check(
            "if (other.postMessage === kept || other.postMessage !== other.postMessage) return false;
             other.postMessage('after'); return true;",
        );
        assert_eq!(posted(), [(address_of(&next), "after".to_owned())]);
    });
}

fn answer_to_another_origin(_: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    Ok(42.into())
}

/// The current realm when a window is made is that of the script that asked for it.
#[test]
fn a_new_window_does_not_keep_the_realm_that_made_it_alive() {
    with_window_page_in(|page, _, origin| {
        let creator = new_window_in(page.cx(), origin);
        let window = {
            let mut realm = AutoRealm::new(page.cx(), global_of(&creator));
            new_window_in(&mut realm, origin)
        };
        collect();
        let before = live_objects().expect("a debug build counts");
        drop(creator);
        collect();
        assert_eq!(live_objects(), Some(before - 1), "the creator is not freed");
        drop(window);
    });
}

#[test]
fn a_window_that_asked_for_a_cross_origin_function_is_not_kept_alive() {
    with_window_page_in(|page, window, origin| {
        set_origin(page, window, origin);
        let stranger = MutableOrigin::new(ImmutableOrigin::new_opaque());
        let other = other_window(page, &stranger);
        let asking = new_window_in(page.cx(), origin);
        set_origin(page, &asking, origin);
        {
            rooted!(&in(page.cx()) let proxy = page.eval_object("other"));
            rooted!(&in(page.cx()) let global = global_of(&asking).as_ptr());
            let mut theirs = Page::in_global(page.cx(), global.handle());
            theirs.define_object("other", proxy.get());
            theirs.check("return typeof other.postMessage === 'function';");
        }
        collect();
        let before = live_objects().expect("a debug build counts");
        drop(asking);
        collect();
        assert_eq!(
            live_objects(),
            Some(before - 1),
            "the asking window is not freed"
        );
        drop(other);
    });
}

/// What a page does that makes the stand-in keep a table for the whole context: a promise that is marked
/// handled, and a function with reserved slots.
fn use_the_tables_of_the_context(page: &mut Page, window: &Window) {
    let mut realm = AutoRealm::new(page.cx(), global_of(window));
    let cx: &mut JSContext = &mut realm;
    rooted!(&in(cx) let promise = NewPromiseObject(cx));
    // SAFETY: the promise is rooted above.
    assert!(unsafe { SetAnyPromiseIsHandled(cx, promise.handle()) });
    // SAFETY: the name is a C string.
    let function = unsafe { NewFunctionWithReserved(cx, Some(nothing), 0, 0, c"held".as_ptr()) };
    assert!(!function.is_null());
}

fn nothing(_: &mut JSContext, _: CallArgs) -> bool {
    true
}

/// A browsing context goes from page to page in one script thread (issue #1889). The pages that it left are
/// freed; at most the first one stays, whose realm was current when the proxy and the context's tables were made.
#[test]
fn the_pages_that_a_browsing_context_left_are_not_all_kept_alive() {
    with_window_page_in(|page, _, origin| {
        collect();
        let without_pages = live_objects().expect("a debug build counts");
        let mut window = new_window_in(page.cx(), origin);
        set_origin(page, &window, origin);
        let proxy = make_window_proxy(page.cx(), &window);
        use_the_tables_of_the_context(page, &window);
        for _ in 0..5 {
            reuse_window_proxy(page.cx(), proxy.reflector().get_jsobject());
            let next = new_window_in(page.cx(), origin);
            set_origin(page, &next, origin);
            rooted!(&in(page.cx()) let target = global_of(&next).as_ptr());
            set_window_proxy_target(proxy.reflector().get_jsobject(), target.handle());
            use_the_tables_of_the_context(page, &next);
            window = next;
        }
        collect();
        // The `WindowProxy`, the page that is open, and at most the first page: not the four between.
        let kept = live_objects().expect("a debug build counts") - without_pages;
        assert!(
            (2..=3).contains(&kept),
            "{kept} DOM objects are alive after five pages were left"
        );
        drop(window);
        drop(proxy);
    });
}

#[test]
fn a_window_of_another_script_thread_gives_what_its_global_says() {
    with_window_page_in(|page, window, origin| {
        set_origin(page, window, origin);
        // What stands for the `DissimilarOriginWindow`, as above.
        let worker = worker::Wrap(
            page.cx(),
            origin,
            Box::new(TestWorkerGlobalScope::for_a_test()),
        );
        let elsewhere =
            existing_wrapper(&*worker, PAGE_WORLD).expect("a worker is its global's wrapper");
        rooted!(&in(page.cx()) let target = elsewhere.as_ptr());
        static PROPERTIES: &[CrossOriginProperty] = &[CrossOriginProperty {
            name: "postMessage",
            kind: CrossOriginKind::Operation {
                length: 1,
                function: answer_to_another_origin,
            },
        }];
        set_cross_origin_properties(page.cx(), target.handle(), PROPERTIES);
        rooted!(&in(page.cx()) let proxy = new_window_proxy_object(target.handle()));
        page.define_object("remote", proxy.get());

        page.check(
            "if (remote.postMessage() !== 42 || remote.postMessage !== remote.postMessage) return false;
             try { remote.close; } catch (error) { return error === 'SecurityError'; }
             return false;",
        );
    });
}

#[test]
fn another_origin_finds_the_members_of_html_and_no_other_key() {
    with_window_page_in(|page, window, origin| {
        set_origin(page, window, origin);
        let stranger = MutableOrigin::new(ImmutableOrigin::new_opaque());
        let other = other_window(page, &stranger);
        let _location = define_location(page, &other, "theirs");

        page.check(
            "const fallback = [Symbol.toStringTag, Symbol.hasInstance, Symbol.isConcatSpreadable];
             for (const [o, names] of [[other, ['window', 'postMessage']], [theirs, ['href', 'replace']]]) {
                 const expected = [...names, 'then', ...fallback];
                 const keys = Reflect.ownKeys(o);
                 if (keys.length !== expected.length || keys.some((key, i) => key !== expected[i])) return false;
                 if (Object.keys(o).length !== 0 || Object.assign({}, o).then !== undefined) return false;
                 for (const key in o) return false;
                 if (!names.every(name => name in o)) return false;
             }
             return true;",
        );
    });
}

#[test]
fn another_origin_reads_a_cross_origin_attribute_and_writes_none_that_is_readonly() {
    with_window_page_in(|page, window, origin| {
        set_origin(page, window, origin);
        let stranger = MutableOrigin::new(ImmutableOrigin::new_opaque());
        let _other = other_window(page, &stranger);

        page.check(
            "const found = Object.getOwnPropertyDescriptor(other, 'window');
             return other.window === other && found.set === undefined && !found.enumerable &&
                 found.configurable && found.get.name === 'get window' &&
                 Object.getPrototypeOf(found.get) === Function.prototype &&
                 Object.getOwnPropertyDescriptor(other, 'window').get === found.get &&
                 Object.getOwnPropertyDescriptor(window, 'window').get.call(other) === other;",
        );
        page.check(
            "return [
                 () => { other.window = 1; },
                 () => Reflect.set(other, 'window', 1),
                 () => { delete other.window; },
                 () => Object.defineProperty(other, 'window', { value: 1 }),
             ].every(site => {
                 try { site(); } catch (error) { return error === 'SecurityError'; }
                 return false;
             });",
        );
    });
}

#[test]
fn another_origin_navigates_a_location_and_reads_nothing_of_it() {
    with_window_page_in(|page, window, origin| {
        set_origin(page, window, origin);
        let stranger = MutableOrigin::new(ImmutableOrigin::new_opaque());
        let other = other_window(page, &stranger);
        let location = define_location(page, &other, "theirs");
        let sibling = new_window_in(page.cx(), origin);
        set_origin(page, &sibling, origin);
        rooted!(&in(page.cx()) let global = global_of(&sibling).as_ptr());
        let proxy = Page::in_global(page.cx(), global.handle()).eval_object("this");
        page.define_object("sibling", proxy);
        posted();

        page.check(
            "const found = Object.getOwnPropertyDescriptor(theirs, 'href');
             const replace = theirs.replace;
             if (found.get !== undefined || found.enumerable || !found.configurable) return false;
             if (Object.getPrototypeOf(found.set) !== Function.prototype || found.set.name !== 'set href') return false;
             if (Object.getPrototypeOf(replace) !== Function.prototype || theirs.replace !== replace) return false;
             const theirReplace = sibling.Reflect.get(theirs, 'replace');
             if (theirReplace === replace || Object.getPrototypeOf(theirReplace) !== sibling.Function.prototype)
                 return false;
             theirs.href = 'one';
             replace.call(theirs, 'two');
             return Reflect.set(theirs, 'href', 'three');",
        );
        let address = &*location as *const Location as usize;
        assert_eq!(
            posted(),
            [
                (address, "href one".to_owned()),
                (address, "replace two".to_owned()),
                (address, "href three".to_owned()),
            ]
        );

        page.check(
            "return [
                 () => theirs.href,
                 () => { theirs.replace = 1; },
                 () => { delete theirs.href; },
                 () => Object.defineProperty(theirs, 'href', { value: 1 }),
             ].every(site => {
                 try { site(); } catch (error) { return error === 'SecurityError'; }
                 return false;
             });",
        );
        // What the member itself throws is of the realm that asks.
        page.check(
            "try { theirs.replace(Symbol()); } catch (error) { return error instanceof TypeError; }
             return false;",
        );
        assert_eq!(posted(), []);
    });
}

thread_local! {
    /// The object that the child hooks give, which a variable of the page holds.
    static CHILD: Cell<*mut JSObject> = const { Cell::new(std::ptr::null_mut()) };
}

fn one_child(_: &mut Context, _: &JsObject, index: u32) -> JsResult<Option<*mut JSObject>> {
    Ok((index == 0).then(|| CHILD.get()))
}

fn one_named_child(
    _: &mut Context,
    _: &JsObject,
    name: &JsString,
) -> JsResult<Option<*mut JSObject>> {
    Ok((*name == "kid" || *name == "window").then(|| CHILD.get()))
}

#[test]
fn another_origin_finds_a_child_frame_by_index_and_by_name() {
    with_window_page_in(|page, window, origin| {
        set_origin(page, window, origin);
        let stranger = MutableOrigin::new(ImmutableOrigin::new_opaque());
        let _other = other_window(page, &stranger);
        CHILD.set(page.eval_object("globalThis.child = {}"));
        set_window_child_hook(one_child);
        set_window_named_child_hook(one_named_child);

        page.check(
            "const at = Object.getOwnPropertyDescriptor(other, 0);
             const named = Object.getOwnPropertyDescriptor(other, 'kid');
             return other[0] === child && at.enumerable && !at.writable && at.configurable &&
                 other.kid === child && !named.enumerable && !named.writable && named.configurable &&
                 Reflect.ownKeys(other)[0] === '0' && !Reflect.ownKeys(other).includes('kid') &&
                 // A member comes before a child of its name.
                 other.window === other;",
        );
        page.check(
            "return [() => other[1], () => other.nobody, () => { other[0] = 1; }, () => { other.kid = 1; }]
                 .every(site => {
                     try { site(); } catch (error) { return error === 'SecurityError'; }
                     return false;
                 });",
        );
    });
}

#[test]
fn a_location_has_the_default_properties_of_html() {
    with_window_page_in(|page, window, origin| {
        set_origin(page, window, origin);
        let _location = define_location(page, window, "here");
        page.check(
            "const value = Object.getOwnPropertyDescriptor(here, 'valueOf');
             const primitive = Object.getOwnPropertyDescriptor(here, Symbol.toPrimitive);
             return value.value === Object.prototype.valueOf && primitive.value === undefined &&
                 [value, primitive].every(d => !d.writable && !d.enumerable && !d.configurable);",
        );
    });
}

/// The current realm when a window is made is that of the script that asked for it, whose `WeakMap.prototype`
/// would lead the new window back to it.
#[test]
fn what_a_window_keeps_for_other_origins_is_made_in_its_own_realm() {
    with_window_page_in(|page, _, origin| {
        let creator = new_window_in(page.cx(), origin);
        let window = {
            let mut realm = AutoRealm::new(page.cx(), global_of(&creator));
            new_window_in(&mut realm, origin)
        };
        rooted!(&in(page.cx()) let global = global_of(&window).as_ptr());
        rooted!(&in(page.cx()) let map = cross_origin_map(global.handle()));
        assert!(!map.get().is_null());
        let mut theirs = Page::in_global(page.cx(), global.handle());
        theirs.define_object("map", map.get());
        theirs.check("return Object.getPrototypeOf(map) === WeakMap.prototype;");
    });
}
