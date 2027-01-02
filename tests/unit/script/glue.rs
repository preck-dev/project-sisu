// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The generated glue of the real interfaces, run (issue 18 of `docs/design/boa-swap/milestone-4.md`; milestone 3's
//! check, section 8, item 3).
//!
//! Every test makes a real `Window` for `about:blank` in a script thread of its own (`script::test::real_window`: the
//! `ScriptThread`, `Window`, `WindowProxy` and `Document` that the browser makes, with the names of the
//! interfaces of `DomTypeHolder` in the realm), evaluates JavaScript in the window's realm, and calls the getters, setters
//! and methods that the generator wrote for `Node`, `Element`, `Document`, `DOMTokenList`, `Event` and others. A
//! test ends in the orderly shutdown of the thread (the script thread is told to exit, every handle is dropped) and
//! fails if a DOM object is still alive: the thread's count is zero or the test fails.
//!
//! Run them with Boa, and with the collector collecting at every allocation (`gc-stress`, which the run's setup is
//! not under: see `with_a_window`):
//!
//! ```sh
//! cargo test -p script_tests --no-default-features --features boa -- glue::
//! cargo test -p script_tests --no-default-features --features boa,gc-stress -- glue::
//! ```

use std::sync::Arc;

use embedder_traits::JavaScriptEvaluationError;
use embedder_traits::resources::ResourceBytes;
use layout::LayoutFactoryImpl;
use net::image_cache::ImageCacheFactoryImpl;
use pixels::DefaultImageCodec;
use script::test::real_window::{
    PrototypeList, RealWindow, Target, Thread, enable_offscreen_canvas, with_a_script_thread,
    with_a_window,
};

/// Runs `test` in a real `Window` for `about:blank` (see the module's documentation).
fn in_a_window(test: impl FnOnce(&mut RealWindow) + Send + 'static) {
    with_a_window(
        Arc::new(LayoutFactoryImpl()),
        Arc::new(ImageCacheFactoryImpl::new(
            Arc::new(DefaultImageCodec),
            ResourceBytes::from_vec(vec![]),
        )),
        test,
    );
}

/// The window is the page of `about:blank`, and its realm has the interface objects of the generated glue, in
/// their chain of prototypes.
#[test]
fn the_realm_of_a_window_has_the_interfaces() {
    in_a_window(|page| {
        assert_eq!(page.url(), "about:blank");
        page.check(
            "
            return typeof Node === 'function' && typeof Document === 'function' &&
                typeof Element === 'function' && typeof HTMLElement === 'function' &&
                typeof EventTarget === 'function' && typeof DOMTokenList === 'function' &&
                typeof Event === 'function' && typeof Window === 'function';
            ",
        );
        page.check(
            "
            return Object.getPrototypeOf(Document.prototype) === Node.prototype &&
                Object.getPrototypeOf(Node.prototype) === EventTarget.prototype &&
                Object.getPrototypeOf(Element.prototype) === Node.prototype &&
                Object.getPrototypeOf(HTMLElement.prototype) === Element.prototype &&
                Object.getPrototypeOf(EventTarget.prototype) === Object.prototype &&
                Node.prototype.constructor === Node && Node.name === 'Node';
            ",
        );
        // The document of the window, a `Document` made by the real parser for the empty page.
        page.check(
            "
            return document instanceof Document && document instanceof Node &&
                document instanceof EventTarget && document.URL === 'about:blank' &&
                document.nodeType === Node.DOCUMENT_NODE &&
                document.documentElement.localName === 'html' &&
                document.body.localName === 'body' && document.head.localName === 'head' &&
                document.documentElement.firstElementChild === document.head;
            ",
        );
        // An interface object is not a constructor of an object that script can make out of nothing.
        assert!(page.throws("TypeError", "new Node();"));
        assert!(page.throws("TypeError", "Node();"));
    });
}

/// A new window has made no members of the interfaces with indexed properties (issue 2649): making the short way
/// for `length` does not ask their prototype objects. A page that uses one of them makes the members of that one.
#[test]
fn a_new_window_has_made_no_members_of_lists() {
    in_a_window(|page| {
        let interfaces = [
            (PrototypeList::ID::CSSStyleProperties, "color"),
            (PrototypeList::ID::CSSStyleDeclaration, "length"),
            (PrototypeList::ID::NodeList, "length"),
            (PrototypeList::ID::HTMLCollection, "length"),
            (PrototypeList::ID::DOMTokenList, "length"),
        ];
        for (interface, member) in interfaces {
            assert!(!page.has_made(interface, member), "{interface:?}");
        }
        page.check("return document.createElement('p').childNodes.length === 0;");
        for (interface, member) in interfaces {
            let used = interface == PrototypeList::ID::NodeList;
            assert_eq!(page.has_made(interface, member), used, "{interface:?}");
        }
        page.check(
            "
            const style = document.createElement('p').style;
            style.color = 'red';
            return style.length === 1 && style[0] === 'color';
            ",
        );
        assert!(page.has_made(PrototypeList::ID::CSSStyleProperties, "color"));
    });
}

/// The interfaces that the window of an empty page makes before any script runs (issue 2679): those of the objects that
/// its document consists of and of the events that loading it fires, with their parents. A name that is not here is an
/// interface that every frame would pay for.
const MADE_BY_ITSELF: [&str; 12] = [
    "EventTarget",
    "Window",
    "AnimationTimeline",
    "DocumentTimeline",
    "Node",
    "Document",
    "DOMStringList",
    "Element",
    "HTMLElement",
    "HTMLHtmlElement",
    "HTMLHeadElement",
    "HTMLBodyElement",
];

/// A new window has made only what it needs itself, and a script that names an interface makes that one and its
/// parents. Listing the names makes none.
#[test]
fn a_new_window_has_made_only_the_interfaces_that_it_needs() {
    in_a_window(|page| {
        let made = page.made_interfaces();
        let others: Vec<_> = made
            .iter()
            .filter(|name| !MADE_BY_ITSELF.contains(name))
            .collect();
        assert!(
            others.is_empty(),
            "made without need: {others:?} of {made:?}"
        );

        page.check(
            "
            const names = Object.getOwnPropertyNames(window);
            for (const name in window) if (name === 'AudioBuffer') return false;
            return names.includes('AudioBuffer') && names.includes('CanvasGradient') &&
                !Object.keys(window).includes('AudioBuffer') && typeof notThere === 'undefined';
            ",
        );
        assert_eq!(page.made_interfaces(), made);

        page.check("return typeof HTMLTableElement === 'function';");
        assert_eq!(page.made_interfaces()[made.len()..], ["HTMLTableElement"]);
        // By an object of it, without its name.
        page.check("return document.createElement('video').localName === 'video';");
        assert_eq!(
            page.made_interfaces()[made.len() + 1..],
            ["HTMLMediaElement", "HTMLVideoElement"]
        );
    });
}

/// `Node.appendChild`: a method that takes a `Node` and returns it, on the real tree of a document.
#[test]
fn node_append_child() {
    in_a_window(|page| {
        page.check(
            "
            const parent = document.createElement('div');
            const a = document.createElement('span');
            const b = document.createElement('p');
            // It returns its argument, and the argument is the child that the tree has.
            if (parent.appendChild(a) !== a) return false;
            parent.appendChild(b);
            if (parent.childNodes.length !== 2 || parent.firstChild !== a || parent.lastChild !== b) return false;
            if (a.nextSibling !== b || b.previousSibling !== a || a.parentNode !== parent) return false;
            if (a.previousSibling !== null || b.nextSibling !== null) return false;
            // Not in the document yet; in it once the parent is put in the body.
            if (parent.isConnected || a.isConnected) return false;
            document.body.appendChild(parent);
            if (!parent.isConnected || !a.isConnected || document.body.lastChild !== parent) return false;
            if (!parent.contains(a) || parent.contains(document.body)) return false;
            return parent.compareDocumentPosition(a) ===
                (Node.DOCUMENT_POSITION_CONTAINED_BY | Node.DOCUMENT_POSITION_FOLLOWING);
            ",
        );
        // Appending a node that is in the tree moves it, to the end.
        page.check(
            "
            const parent = document.createElement('div');
            const a = parent.appendChild(document.createElement('i'));
            const b = parent.appendChild(document.createElement('b'));
            parent.appendChild(a);
            return parent.firstChild === b && parent.lastChild === a && parent.childNodes.length === 2 &&
                parent.childNodes[0] === b && parent.childNodes[1] === a && parent.childNodes[2] === undefined;
            ",
        );
        // Text, and what the node says of its content.
        page.check(
            "
            const parent = document.createElement('div');
            parent.appendChild(document.createTextNode('one '));
            parent.appendChild(document.createElement('b')).appendChild(document.createTextNode('two'));
            parent.appendChild(document.createComment('not text'));
            return parent.textContent === 'one two' && parent.childNodes.length === 3 &&
                parent.lastChild.nodeType === Node.COMMENT_NODE && parent.lastChild.data === 'not text';
            ",
        );
        // The errors: the DOM's own (a node into its own descendant), and the glue's (an argument that is no node).
        page.check(
            "
            const parent = document.createElement('div');
            const child = parent.appendChild(document.createElement('div'));
            try { child.appendChild(parent); return false; } catch (error) {
                return error instanceof DOMException && error.name === 'HierarchyRequestError' && error.code === 3;
            }
            ",
        );
        assert!(page.throws(
            "TypeError",
            "document.createElement('div').appendChild(null);"
        ));
        assert!(page.throws(
            "TypeError",
            "document.createElement('div').appendChild({});"
        ));
        assert!(page.throws("TypeError", "document.createElement('div').appendChild();"));
        // A method of the interface on an object that is not a `Node`.
        assert!(page.throws(
            "TypeError",
            "Node.prototype.appendChild.call({}, document.createElement('div'));"
        ));
        assert!(page.throws(
            "TypeError",
            "Object.getOwnPropertyDescriptor(Node.prototype, 'firstChild').get.call({});"
        ));
    });
}

/// `Element.setAttribute` and the attributes that the glue reflects.
#[test]
fn element_set_attribute() {
    in_a_window(|page| {
        page.check(
            "
            const el = document.createElement('div');
            if (el.setAttribute('data-x', '1') !== undefined) return false;
            if (el.getAttribute('data-x') !== '1' || !el.hasAttribute('data-x')) return false;
            if (el.attributes.length !== 1 || el.attributes[0].name !== 'data-x' || el.attributes[0].value !== '1') {
                return false;
            }
            if (el.getAttribute('absent') !== null || el.hasAttribute('absent')) return false;
            // The name of an attribute of an HTML element is lowercased; a value is converted to a string; a second
            // call with the name changes the one attribute.
            el.setAttribute('DATA-Y', 42);
            el.setAttribute('data-x', 'two');
            if (el.getAttribute('data-y') !== '42' || el.getAttribute('data-x') !== 'two') return false;
            if (el.attributes.length !== 2) return false;
            const names = el.getAttributeNames();
            if (!Array.isArray(names) || names.join() !== 'data-x,data-y') return false;
            el.removeAttribute('data-x');
            return el.attributes.length === 1 && !el.hasAttribute('data-x');
            ",
        );
        // An attribute and the property that reflects it, in both directions.
        page.check(
            "
            const el = document.createElement('div');
            el.id = 'target';
            el.className = 'a b';
            el.title = 'A title';
            if (el.getAttribute('id') !== 'target' || el.getAttribute('class') !== 'a b') return false;
            if (el.getAttribute('title') !== 'A title') return false;
            el.setAttribute('id', 'renamed');
            if (el.id !== 'renamed') return false;
            if (el.hidden !== false || el.toggleAttribute('hidden') !== true || el.hidden !== true) return false;
            return el.toggleAttribute('hidden') === false && !el.hasAttribute('hidden');
            ",
        );
        // The errors.
        page.check(
            "
            const el = document.createElement('div');
            try { el.setAttribute('a b', 'x'); return false; } catch (error) {
                return error instanceof DOMException && error.name === 'InvalidCharacterError';
            }
            ",
        );
        assert!(page.throws(
            "TypeError",
            "document.createElement('div').setAttribute('only-a-name');"
        ));
        assert!(page.throws(
            "TypeError",
            "Element.prototype.setAttribute.call(document, 'a', 'b');"
        ));
        // An element that is in the document, found by its attribute.
        page.check(
            "
            const el = document.body.appendChild(document.createElement('section'));
            el.setAttribute('id', 'found');
            return document.getElementById('found') === el && document.getElementById('missing') === null;
            ",
        );
    });
}

/// `Document.createElement`: the interface that the name gives, and the names it refuses.
#[test]
fn document_create_element() {
    in_a_window(|page| {
        page.check(
            "
            const div = document.createElement('div');
            return div.localName === 'div' && div.tagName === 'DIV' &&
                div.namespaceURI === 'http://www.w3.org/1999/xhtml' && div.nodeType === Node.ELEMENT_NODE &&
                div.nodeName === 'DIV' && div.ownerDocument === document && div.parentNode === null &&
                div instanceof HTMLDivElement && div instanceof HTMLElement && div instanceof Element &&
                div instanceof Node && div instanceof EventTarget &&
                Object.getPrototypeOf(div) === HTMLDivElement.prototype &&
                div !== document.createElement('div');
            ",
        );
        // A name is lowercased for an HTML document; each interface is the one of the name.
        page.check(
            "
            return document.createElement('DiV').localName === 'div' &&
                document.createElement('a') instanceof HTMLAnchorElement &&
                document.createElement('input') instanceof HTMLInputElement &&
                document.createElement('img') instanceof HTMLImageElement &&
                document.createElement('canvas') instanceof HTMLCanvasElement &&
                document.createElement('script') instanceof HTMLScriptElement &&
                document.createElement('template') instanceof HTMLTemplateElement &&
                document.createElement('nosuchelement') instanceof HTMLUnknownElement &&
                document.createElement('x-custom') instanceof HTMLElement &&
                !(document.createElement('x-custom') instanceof HTMLUnknownElement);
            ",
        );
        page.check(
            "
            const rect = document.createElementNS('http://www.w3.org/2000/svg', 'rect');
            return rect.localName === 'rect' && rect.namespaceURI === 'http://www.w3.org/2000/svg' &&
                rect instanceof SVGElement && !(rect instanceof HTMLElement) &&
                document.createDocumentFragment() instanceof DocumentFragment &&
                document.createTextNode('t') instanceof Text && document.createComment('c') instanceof Comment;
            ",
        );
        // The names it refuses, and the call it refuses.
        for name in ["''", "'1a'", "'a b'", "'<div>'"] {
            assert!(
                page.throws("DOMException", &format!("document.createElement({name});")),
                "createElement({name}) does not throw a DOMException"
            );
        }
        assert!(page.throws("TypeError", "document.createElement();"));
        assert!(page.throws(
            "TypeError",
            "Document.prototype.createElement.call({}, 'div');"
        ));
    });
}

/// A `DOMTokenList` is read by index, as an array is: it is a platform object with an indexed getter, and not an
/// array.
#[test]
fn dom_token_list_read_by_index() {
    in_a_window(|page| {
        page.check(
            "
            const el = document.createElement('div');
            el.className = 'alpha beta  gamma alpha';
            const list = el.classList;
            // The set of tokens has no duplicate; the string is as it was written.
            if (list.length !== 3 || list.value !== 'alpha beta  gamma alpha') return false;
            if (list[0] !== 'alpha' || list[1] !== 'beta' || list[2] !== 'gamma') return false;
            if (list[3] !== undefined || list[-1] !== undefined || list['1'] !== 'beta') return false;
            if (list.item(1) !== 'beta' || list.item(3) !== null) return false;
            if (!(0 in list) || (3 in list) || !(2 in list)) return false;
            if (Object.keys(list).join() !== '0,1,2') return false;
            if (!(list instanceof DOMTokenList) || Object.getPrototypeOf(list) !== DOMTokenList.prototype) return false;
            if (el.classList !== list) return false;
            const descriptor = Object.getOwnPropertyDescriptor(list, '1');
            return descriptor.value === 'beta' && descriptor.enumerable === true && descriptor.writable === false &&
                descriptor.configurable === true;
            ",
        );
        // It is iterable, and a change of the element's attribute is seen by the list that was got before.
        page.check(
            "
            const el = document.createElement('div');
            el.setAttribute('class', 'a b');
            const list = el.classList;
            const seen = [];
            for (const token of list) seen.push(token);
            if (seen.join() !== 'a,b' || [...list].join() !== 'a,b') return false;
            el.setAttribute('class', 'x y z');
            if (list.length !== 3 || list[0] !== 'x' || list[2] !== 'z') return false;
            const visited = [];
            list.forEach((token, index) => visited.push(index + token));
            return visited.join() === '0x,1y,2z' && typeof list.entries === 'function';
            ",
        );
        // Its methods change the attribute, and the indexes move with them.
        page.check(
            "
            const el = document.createElement('div');
            const list = el.classList;
            list.add('one', 'two', 'three');
            if (el.getAttribute('class') !== 'one two three' || list[2] !== 'three') return false;
            list.remove('two');
            if (list.length !== 2 || list[1] !== 'three' || list[2] !== undefined) return false;
            if (list.toggle('two') !== true || list[2] !== 'two' || list.toggle('two') !== false) return false;
            if (!list.contains('one') || list.contains('two')) return false;
            if (list.replace('one', 'uno') !== true || list[0] !== 'uno' || list.replace('nope', 'x') !== false) {
                return false;
            }
            list.value = 'p q';
            return list.length === 2 && list[0] === 'p' && el.className === 'p q';
            ",
        );
        // A list that is read where it has no index, and written where it has none to write.
        page.check(
            "
            const list = document.createElement('div').classList;
            list.add('a');
            list[0] = 'b';
            list[5] = 'c';
            return list[0] === 'a' && list[5] === undefined && list.length === 1;
            ",
        );
        // The errors of its methods.
        page.check(
            "
            const list = document.createElement('div').classList;
            try { list.add('a b'); return false; } catch (error) {
                if (!(error instanceof DOMException) || error.name !== 'InvalidCharacterError') return false;
            }
            try { list.add(''); return false; } catch (error) {
                return error instanceof DOMException && error.name === 'SyntaxError';
            }
            ",
        );
        assert!(page.throws(
            "TypeError",
            "Object.getOwnPropertyDescriptor(DOMTokenList.prototype, 'length').get.call({});"
        ));
    });
}

/// An event that script makes and dispatches is not trusted; one that the browser fires is, and `isTrusted` is a
/// property of the event itself that script cannot change.
#[test]
fn event_dispatched_and_is_trusted() {
    in_a_window(|page| {
        // A dispatch by script: the path of the event, the phases, and `isTrusted` false in every listener.
        page.check(
            "
            const target = document.body.appendChild(document.createElement('div'));
            const seen = [];
            document.addEventListener('ping', event => seen.push(
                'document:' + event.eventPhase + ':' + (event.target === target) + ':' +
                (event.currentTarget === document) + ':' + event.isTrusted));
            target.addEventListener('ping', event => seen.push(
                'target:' + event.eventPhase + ':' + (event.target === target) + ':' +
                (event.currentTarget === target) + ':' + event.isTrusted));
            const event = new Event('ping', { bubbles: true, cancelable: true });
            if (event.isTrusted !== false || event.type !== 'ping' || !event.bubbles || event.eventPhase !== 0) {
                return false;
            }
            if (target.dispatchEvent(event) !== true) return false;
            return seen.join() === 'target:2:true:true:false,document:3:true:true:false' &&
                event.eventPhase === 0 && event.target === target && event.currentTarget === null;
            ",
        );
        // An event that the browser fires, from Rust (`Event::fire`): the same listeners see `isTrusted` true.
        page.check(
            "
            const target = document.body.appendChild(document.createElement('div'));
            target.id = 'fired-at';
            globalThis.heard = [];
            target.addEventListener('browser', event => heard.push(['target', event.isTrusted, event.type]));
            document.addEventListener('browser', event => heard.push(['document', event.isTrusted, event.bubbles]));
            // `window`, `self` and `location` of a Window are [CrossOriginReadable] and wait for 6e; `globalThis` is the window.
            globalThis.addEventListener('browser', event => heard.push(['window', event.isTrusted]));
            return true;
            ",
        );
        assert!(page.fire_trusted_event(Target::Element("fired-at"), "browser", true));
        page.check(
            "
            return heard.length === 3 && heard[0].join() === 'target,true,browser' &&
                heard[1].join() === 'document,true,true' && heard[2].join() === 'window,true';
            ",
        );
        // A trusted event at the document and at the window, which does not bubble out of them.
        page.check("globalThis.heard = []; document.addEventListener('direct', e => heard.push(e.isTrusted)); return true;");
        assert!(page.fire_trusted_event(Target::Document, "direct", false));
        assert!(page.fire_trusted_event(Target::Window, "direct", false));
        page.check("return heard.length === 1 && heard[0] === true;");
        // `isTrusted` is `[LegacyUnforgeable]`: an own property of each event, an accessor that cannot be changed
        // or redefined, and not a property of the prototype.
        page.check(
            "
            const event = new Event('x');
            const descriptor = Object.getOwnPropertyDescriptor(event, 'isTrusted');
            if (!descriptor || typeof descriptor.get !== 'function' || descriptor.set !== undefined) return false;
            if (descriptor.configurable || !descriptor.enumerable) return false;
            if (Object.getOwnPropertyDescriptor(Event.prototype, 'isTrusted') !== undefined) return false;
            event.isTrusted = true;
            if (event.isTrusted !== false) return false;
            try { Object.defineProperty(event, 'isTrusted', { value: true }); return false; } catch (error) {
                return error instanceof TypeError && event.isTrusted === false;
            }
            ",
        );
        // The rest of an event's surface: cancelling, stopping, a subclass with its own dictionary, `detail`.
        page.check(
            "
            const target = document.createElement('div');
            const order = [];
            target.addEventListener('stop', e => { order.push(1); e.stopImmediatePropagation(); e.preventDefault(); });
            target.addEventListener('stop', () => order.push(2));
            const stop = new Event('stop', { cancelable: true });
            const result = target.dispatchEvent(stop);
            if (result !== false || !stop.defaultPrevented || order.join() !== '1') return false;
            const custom = new CustomEvent('custom', { detail: { count: 7, list: [1, 2] } });
            if (!(custom instanceof Event) || custom.detail.count !== 7 || custom.detail.list[1] !== 2) return false;
            let received = null;
            target.addEventListener('custom', e => { received = e; });
            target.dispatchEvent(custom);
            return received === custom && received.detail.count === 7;
            ",
        );
        // Removing a listener, and a listener that runs once.
        page.check(
            "
            const target = document.createElement('div');
            let calls = 0;
            const listener = () => { calls++; };
            target.addEventListener('t', listener);
            target.dispatchEvent(new Event('t'));
            target.removeEventListener('t', listener);
            target.dispatchEvent(new Event('t'));
            target.addEventListener('t', () => { calls += 10; }, { once: true });
            target.dispatchEvent(new Event('t'));
            target.dispatchEvent(new Event('t'));
            return calls === 11;
            ",
        );
        assert!(page.throws("TypeError", "new Event();"));
        assert!(page.throws("TypeError", "document.dispatchEvent({});"));
    });
}

/// More of the generated surface that the five calls above lead to, one test for each so that a failure names one
/// of them: a dictionary argument, a union, a sequence, `[SameObject]`, a legacy platform object that is a
/// collection, an HTML fragment.
#[test]
fn more_of_the_generated_surface() {
    in_a_window(|page| {
        // A dictionary (`ShadowRootInit`) in, an interface out.
        page.check(
            "
            const host = document.createElement('div');
            const shadow = host.attachShadow({ mode: 'open' });
            return shadow instanceof ShadowRoot && shadow.host === host && shadow.mode === 'open' &&
                host.shadowRoot === shadow;
            ",
        );
        // A variadic union (`(Node or DOMString)...`).
        page.check(
            "
            const el = document.createElement('div');
            const child = document.createElement('b');
            el.append('text', child, 'more');
            return el.childNodes.length === 3 && el.childNodes[1] === child && el.textContent === 'textmore';
            ",
        );
        // A collection of nodes, read by index, and a selector.
        page.check(
            "
            const el = document.body.appendChild(document.createElement('div'));
            el.innerHTML = '<p id=first class=x>one</p><p class=x>two</p><span>three</span>';
            const found = el.querySelectorAll('p.x');
            return el.children.length === 3 && found.length === 2 && found[0] === el.firstElementChild &&
                found[1].textContent === 'two' && el.querySelector('#first').textContent === 'one' &&
                el.children.item(2).localName === 'span' && el.children[3] === undefined &&
                el.getElementsByTagName('p').length === 2 && el.querySelector('em') === null;
            ",
        );
        assert!(page.throws("DOMException", "document.querySelector('p[');"));
        // `[SameObject]` and the document's own collections.
        page.check(
            "
            return document.body === document.body && document.children === document.children &&
                document.getElementsByTagName('body')[0] === document.body &&
                document.getElementsByTagName('body').length === 1 && document.title === '';
            ",
        );
        // A clone is not the node, and an adopted node keeps the one wrapper that it has.
        page.check(
            "
            const el = document.createElement('div');
            el.setAttribute('a', 'b');
            el.appendChild(document.createTextNode('t'));
            const copy = el.cloneNode(true);
            const other = document.implementation.createHTMLDocument('other');
            const adopted = other.adoptNode(el);
            return copy !== el && copy.getAttribute('a') === 'b' && copy.textContent === 't' &&
                copy.ownerDocument === document && adopted === el && el.ownerDocument === other &&
                el.isEqualNode(copy);
            ",
        );
    });
}

/// The shutdown is orderly when the page keeps objects that nothing else holds: nodes in the document, listeners,
/// a shadow tree, wrappers with expando properties. The thread's count of live DOM objects, taken after the script
/// thread has exited and every handle is dropped, is what fails the test.
#[test]
fn a_page_that_holds_a_lot_ends_with_no_live_object() {
    in_a_window(|page| {
        page.check(
            "
            const root = document.body.appendChild(document.createElement('main'));
            for (let i = 0; i < 20; i++) {
                const item = root.appendChild(document.createElement('div'));
                item.expando = { index: i, node: item, list: item.classList };
                item.addEventListener('x', () => item.expando);
                item.attachShadow({ mode: 'open' }).appendChild(document.createElement('slot'));
            }
            globalThis.keep = root.children;
            return root.children.length === 20 && keep[19].expando.index === 19;
            ",
        );
    });
}

/// The `WindowProxy` of a frame whose page is in another script thread (decision D5 of
/// `docs/design/boa-swap/milestone-5.md`) is one of another origin: script gets `undefined` for `then` and for the
/// symbols of HTML's `CrossOriginPropertyFallback`, a `null` prototype, what HTML's `CrossOriginProperties` lists,
/// and a `SecurityError` for everything else, also for what every object inherits. It stays one object while its
/// browsing context navigates to this thread, where it reaches the window of that page, and back.
/// (A script of a page that reaches it through `iframe.contentWindow` waits for the getter.)
#[test]
fn the_window_proxy_of_another_thread_is_of_another_origin() {
    in_a_window(|page| {
        let remote = page.add_remote_window("remote");
        let refused = "
            const throws = (read) => {
                try { read(); } catch (error) { return error.name === 'SecurityError'; }
                return false;
            };
            return typeof remote === 'object' && remote !== globalThis &&
                Object.getPrototypeOf(remote) === null &&
                ['then', Symbol.toStringTag, Symbol.hasInstance, Symbol.isConcatSpreadable]
                    .every((key) => remote[key] === undefined) &&
                ['document', 'toString', 'valueOf'].every((name) => throws(() => remote[name])) &&
                remote.window === remote && remote.self === remote && remote.closed === false &&
                typeof remote.location === 'object' && throws(() => remote.location.href) &&
                Reflect.ownKeys(remote).map(String).join() === ['window', 'self', 'location', 'close',
                    'closed', 'focus', 'blur', 'frames', 'length', 'top', 'opener', 'parent', 'postMessage',
                    'then', Symbol.toStringTag, Symbol.hasInstance, Symbol.isConcatSpreadable]
                    .map(String).join();
            ";
        page.check(refused);
        assert!(page.is_remote(&remote));
        page.check("globalThis.kept = remote; return true;");

        page.navigate_here(&remote);
        assert!(!page.is_remote(&remote));
        page.check("return kept === remote && remote.document === document;");

        page.navigate_away(&remote);
        assert!(page.is_remote(&remote));
        page.check(refused);
        page.check("return kept === remote;");
    });
}

/// Elements that share an `id` are found in tree order. Layout and the selector engine read them from the row
/// that the id map keeps for that (`TreeOrderedIndexMap::get_all_for_layout`, on Boa a row of its own, which a
/// debug assertion compares with the map's handles at every read).
///
/// The documents are made by `createHTMLDocument`, not the page's own: `about:blank` is in quirks mode, where
/// ids are matched without regard to case, so the selector engine walks the tree and never reads the id map.
#[test]
fn elements_that_share_an_id_are_found_in_tree_order() {
    in_a_window(|page| {
        page.check(
            "
            const doc = document.implementation.createHTMLDocument('');
            const other = document.implementation.createHTMLDocument('');
            if (doc.compatMode !== 'CSS1Compat' || other.compatMode !== 'CSS1Compat') return false;
            const add = (to, id, before) => {
                const p = to.createElement('p');
                p.id = id;
                return to.body.insertBefore(p, before);
            };
            const is = (of, ...want) => {
                const got = of.querySelectorAll('#x');
                return got.length === want.length && want.every((e, i) => got[i] === e) &&
                    of.querySelector('#x') === (want[0] || null);
            };
            // One element, then two, then three, the third before the first.
            const a = add(doc, 'x', null);
            if (!is(doc, a)) return false;
            const b = add(doc, 'x', null);
            if (!is(doc, a, b)) return false;
            const c = add(doc, 'x', a);
            if (!is(doc, c, a, b)) return false;
            // One removed, one whose id changes.
            b.remove();
            if (!is(doc, c, a)) return false;
            a.id = 'y';
            if (!is(doc, c)) return false;
            a.id = 'x';
            if (!is(doc, c, a)) return false;
            // One moved into another document that has an element of the same id.
            const d = add(other, 'x', null);
            if (!is(other, d)) return false;
            other.body.appendChild(c);
            return c.ownerDocument === other && is(doc, a) && is(other, d, c);
            ",
        );
    });
}

/// The same with two pages in one script thread (two webviews, two realms), each with objects of its own: the
/// shutdown ends both in order, and nothing is alive after it.
#[test]
fn two_pages_in_one_thread_end_with_no_live_object() {
    with_a_script_thread(
        Arc::new(LayoutFactoryImpl()),
        Arc::new(ImageCacheFactoryImpl::new(
            Arc::new(DefaultImageCodec),
            ResourceBytes::from_vec(vec![]),
        )),
        |thread| {
            let first = thread.load_about_blank();
            let second = thread.load_about_blank();
            for page in [first, second] {
                thread.with_window(page, |window| {
                    window.check(
                        "
                        const item = document.body.appendChild(document.createElement('div'));
                        item.setAttribute('class', 'a b');
                        item.expando = item.classList;
                        globalThis.kept = item;
                        return item.classList[1] === 'b' && kept.parentNode === document.body;
                        ",
                    );
                });
            }
        },
    );
}

/// A classic script that the page inserts runs at once, one inside another too, in the window's realm, with the
/// script element as `document.currentScript` (issue #614).
#[test]
fn an_inserted_classic_script_runs() {
    in_a_window(|page| {
        page.check(
            "
            globalThis.ran = [];
            globalThis.add = text => {
                const script = document.createElement('script');
                script.textContent = text;
                document.body.appendChild(script);
                return script;
            };
            const outer = add(`
                var declared = document.currentScript;
                ran.push('before');
                add(\"ran.push('inside'); ran.push(document.currentScript !== declared)\");
                ran.push(document.currentScript === declared);
            `);
            return ran.join() === 'before,inside,true,true' && declared === outer &&
                document.currentScript === null;
            ",
        );
        // What one script declares, another sees.
        page.check(
            "add('let shared = 6'); add('globalThis.product = shared * 7'); return product === 42;",
        );
    });
}

/// What a classic script throws, and a script that is not parsed, are reported to the window with the name of the
/// document and the line (issue #614).
#[test]
fn the_errors_of_a_classic_script_reach_the_window() {
    in_a_window(|page| {
        page.check(
            "
            globalThis.seen = [];
            addEventListener('error', event => seen.push(
                event.filename + ':' + event.lineno + ':' + event.message + ':' + typeof event.error));
            const add = text => {
                const script = document.createElement('script');
                script.textContent = text;
                document.body.appendChild(script);
            };
            add('1;\\n2;\\nmissing.x;');
            add('globalThis.parsed = 1;\\nvar = 2;');
            add('\\n\\n\\nthrow 5;');
            return true;
            ",
        );
        page.check(
            "
            return seen.length === 3 && seen[0].startsWith('about:blank:3:') && seen[0].includes('missing') &&
                seen[1].startsWith('about:blank:2:') && seen[1].endsWith(':object') &&
                seen[2] === 'about:blank:4:uncaught exception: 5:number' && !('parsed' in globalThis);
            ",
        );
    });
}

/// The script of a WebDriver command or of the embedder runs on Boa, and one that fails says how (issue #614).
#[test]
fn script_is_evaluated_on_the_global() {
    in_a_window(|page| {
        page.evaluate_on_global("globalThis.fromOutside = document.URL")
            .expect("the script runs");
        page.check("return fromOutside === 'about:blank';");
        assert!(matches!(
            page.evaluate_on_global("var = 1"),
            Err(JavaScriptEvaluationError::CompilationFailure)
        ));
        match page.evaluate_on_global("\nthrow new Error('missing')") {
            Err(JavaScriptEvaluationError::EvaluationFailure(Some(error))) => {
                assert!(error.message.contains("missing"), "{}", error.message);
                assert_eq!(error.line_number, 2);
            },
            other => panic!("{other:?}"),
        }
        // A script that is not parsed is reported to the window with the line of the error (issue #629).
        page.check(
            "globalThis.lines = []; addEventListener('error', event => lines.push(event.lineno)); return true;",
        );
        assert!(page.evaluate_on_global("\n\nvar = 1").is_err());
        page.check("return lines.join() === '3';");
    });
}

/// The language's own types are copied (issue #916), and what cannot be is a `DataCloneError`.
#[test]
fn a_value_of_the_language_is_cloned() {
    in_a_window(|page| {
        page.check(
            "
            const map = new Map([[1, new Set(['a'])]]);
            const copy = structuredClone({ map });
            return copy.map !== map && copy.map instanceof Map && copy.map.get(1).has('a');
            ",
        );
        page.check(
            "
            const state = { a: [1, 2] };
            history.pushState(state, '');
            return history.state !== state && history.state.a.join() === '1,2';
            ",
        );
        page.check("history.replaceState(new Date(5), ''); return history.state.getTime() === 5;");
        page.check(
            "new MessageChannel().port1.postMessage('a'); new BroadcastChannel('a').postMessage('a'); return true;",
        );
        page.check(
            "try { structuredClone(() => 1); } catch (error) { return error.name === 'DataCloneError'; }",
        );
        for platform_object in ["window", "document"] {
            page.check(&format!(
                "try {{ structuredClone({platform_object}); }} \
                 catch (error) {{ return error.name === 'DataCloneError'; }}"
            ));
        }
    });
}

/// A window proxy is a `DataCloneError`, whichever window it is for: the page's own, one of a frame in another
/// script thread, and that one after its browsing context has navigated to a page of this thread (issue #916).
#[test]
fn a_window_proxy_is_not_cloned() {
    in_a_window(|page| {
        const REFUSED: &str = "
            const refused = copy => {
                try { copy(); return false; } catch (error) { return error.name === 'DataCloneError'; }
            };
            const wrong = [window, other].flatMap((proxy, number) => [
                () => structuredClone(proxy),
                () => structuredClone({ deep: [new Map([[1, proxy]])] }),
                () => postMessage(proxy, '*'),
                () => new MessageChannel().port1.postMessage(proxy),
                () => history.pushState(proxy, ''),
                () => structuredClone(null, { transfer: [proxy] }),
            ].map((copy, way) => refused(copy) ? '' : number + ':' + way)).join('');
            if (wrong || other === window) throw new Error('copied: ' + wrong);
            return true;
        ";
        let remote = page.add_remote_window("other");
        page.check(REFUSED);
        page.navigate_here(&remote);
        page.check(REFUSED);
    });
}

#[test]
fn a_port_that_is_gone_is_started_and_posted_to_without_a_panic() {
    in_a_window(|page| page.use_ports_that_are_gone());
}

/// A transferred buffer and port arrive, and the sender's are detached (issue #916).
#[test]
fn an_object_is_transferred() {
    enable_offscreen_canvas();
    in_a_window(|page| {
        page.check(
            "
            const buffer = new Uint8Array([7]).buffer;
            const copy = structuredClone(buffer, { transfer: [buffer] });
            return buffer.byteLength === 0 && new Uint8Array(copy)[0] === 7;
            ",
        );
        page.check(
            "
            const port = new MessageChannel().port1;
            const copy = structuredClone({ port }, { transfer: [port] });
            return copy.port instanceof MessagePort && copy.port !== port;
            ",
        );
        page.check(
            "
            const port = new MessageChannel().port1;
            structuredClone(null, { transfer: [port] });
            try { structuredClone(null, { transfer: [port] }); }
            catch (error) { return error.name === 'DataCloneError'; }
            ",
        );
        page.check(
            "
            const buffer = new ArrayBuffer(1);
            try { structuredClone(null, { transfer: [buffer, {}] }); }
            catch (error) { return error.name === 'DataCloneError' && buffer.byteLength === 1; }
            ",
        );
        page.check(
            "
            const canvas = new OffscreenCanvas(3, 2);
            const copy = structuredClone(canvas, { transfer: [canvas] });
            return copy instanceof OffscreenCanvas && copy !== canvas && copy.width === 3 && copy.height === 2 &&
                canvas.width === 0 && canvas.height === 0;
            ",
        );
    });
}

/// Sending on a port of a page that is gone gives an error (issue #2836).
#[test]
fn a_port_of_a_page_that_is_gone_is_not_sent_on() {
    in_a_thread(|thread| {
        let stays = thread.load_about_blank();
        let goes = thread.load_about_blank();
        thread.with_window(goes, |window| {
            window.check("globalThis.port = new MessageChannel().port1; return true;");
        });
        thread.share("port", goes, stays);
        thread.exit(goes);
        thread.with_window(stays, |window| {
            // Twice: a refused port is not changed by the refusal.
            window.check(
                "
                return [1, 2].every(() => {
                    try { structuredClone(null, { transfer: [port] }); }
                    catch (error) { return error.name === 'DataCloneError'; }
                });
                ",
            );
        });
    });
}

/// A copied `ImageBitmap` leaves the first one as it is, and a transferred one is detached. A task resolves the
/// promise that makes one, so this test has a script thread.
#[test]
fn an_image_bitmap_is_transferred() {
    in_a_thread(|thread| {
        let page = thread.load_about_blank();
        thread.with_window(page, |window| {
            window
                .evaluate_on_global(
                    "createImageBitmap(new ImageData(3, 2)).then(bitmap => { globalThis.bitmap = bitmap; });",
                )
                .expect("the script runs");
        });
        thread.run_tasks();
        thread.with_window(page, |window| {
            window.check(
                "
                const second = structuredClone(bitmap);
                if (!(second instanceof ImageBitmap && second !== bitmap && second.width === 3 && bitmap.width === 3))
                    return false;
                const copy = structuredClone(bitmap, { transfer: [bitmap] });
                return copy instanceof ImageBitmap && copy !== bitmap && copy.width === 3 && copy.height === 2 &&
                    bitmap.width === 0;
                ",
            );
        });
    });
}

/// A transferred stream is locked, and a locked one is not transferred.
#[test]
fn a_stream_is_transferred() {
    in_a_window(|page| {
        // A transferred stream is piped to its copy through two ports, and the pipe is still open at the end,
        // where it must keep nothing (issue #1875).
        page.check(
            "
            const stream = new ReadableStream();
            const copy = structuredClone(stream, { transfer: [stream] });
            return copy instanceof ReadableStream && copy !== stream && stream.locked && !copy.locked;
            ",
        );
        page.check(
            "
            const stream = new WritableStream();
            const copy = structuredClone(stream, { transfer: [stream] });
            return copy instanceof WritableStream && copy !== stream && stream.locked && !copy.locked;
            ",
        );
        page.check(
            "
            const stream = new TransformStream();
            const copy = structuredClone(stream, { transfer: [stream] });
            return copy instanceof TransformStream && copy !== stream && stream.readable.locked &&
                stream.writable.locked && !copy.readable.locked && !copy.writable.locked;
            ",
        );
        page.check(
            "
            const stream = new ReadableStream();
            stream.getReader();
            try { structuredClone(stream, { transfer: [stream] }); }
            catch (error) { return error.name === 'DataCloneError'; }
            ",
        );
    });
}

/// The bytes of a transferred object are not trusted: its interface and its numbers have to name one that the message
/// carries, once.
#[test]
fn a_transferred_object_that_the_bytes_name_wrongly_is_not_received() {
    // The numbers of `StructuredCloneTags`.
    const PORT: u32 = 0xFFFF_8004;
    const BITMAP: u32 = 0xFFFF_800C;
    in_a_window(|page| {
        assert!(page.reads_a_transferred_port(&[PORT], |index| index));
        // No transferable interface.
        assert!(!page.reads_a_transferred_port(&[7], |index| index));
        // No index, and one that the message does not carry.
        assert!(!page.reads_a_transferred_port(&[PORT], |_| 0));
        assert!(!page.reads_a_transferred_port(&[PORT], |index| index + 1));
        // The same object twice.
        assert!(!page.reads_a_transferred_port(&[PORT, PORT], |index| index));
        // A port's numbers for another interface.
        assert!(!page.reads_a_transferred_port(&[BITMAP], |index| index));
    });
}

/// A transferred object that a message carries beside its bytes, and that the bytes do not name, is not dropped
/// without a word. A table of copied objects is no reason to refuse the message.
#[test]
fn a_message_with_transferred_objects_is_not_read() {
    in_a_window(|page| {
        assert!(page.reads_a_message_that_carries(None));
        assert!(page.reads_a_message_that_carries(Some("empty")));
        assert!(page.reads_a_message_that_carries(Some("blobs")));
        assert!(!page.reads_a_message_that_carries(Some("ports")));
        assert!(!page.reads_a_message_that_carries(Some("offscreen_canvases")));
    });
}

/// Where a message that cannot be read is answered with `messageerror`, the engine's exception is discarded
/// (issue #2524).
#[test]
fn an_unreadable_message_leaves_no_exception() {
    in_a_window(|page| {
        // `read` leaves it, for the caller that throws; `read_or_clear` does not.
        assert_eq!(
            page.exceptions_left_by_an_unreadable_message(),
            (true, false)
        );
    });
}

/// One message with a transferred and a copied platform object beside a moved buffer (issue #916).
#[test]
fn a_message_holds_transferred_and_copied_objects() {
    in_a_window(|page| {
        page.check(
            "
            const port = new MessageChannel().port1;
            const blob = new Blob(['abc']);
            const buffer = new Uint8Array([7]).buffer;
            const copy = structuredClone({ port, blob, buffer }, { transfer: [port, buffer] });
            return copy.port instanceof MessagePort && copy.port !== port && copy.blob !== blob &&
                copy.blob.size === 3 && buffer.byteLength === 0 && new Uint8Array(copy.buffer)[0] === 7;
            ",
        );
    });
}

/// `structuredClone` of the platform objects that a script can make at once: each copy is another object of the same
/// interface with the same value. `ImageBitmap` is in `an_image_bitmap_is_transferred`; `CryptoKey` needs a secure
/// context and the feature `subtlecrypto`, and is left to the web platform tests.
#[test]
fn platform_objects_are_copied() {
    in_a_window(|page| {
        page.check(
            "
            const made = [
                [new Blob(['abc']), o => o.size],
                [new File(['abcd'], 'f.txt'), o => o.name + o.size],
                [new DOMPoint(1, 2, 3, 4), o => o.y],
                [new DOMPointReadOnly(1, 2, 3, 4), o => o.z],
                [new DOMRect(1, 2, 3, 4), o => o.width],
                [new DOMRectReadOnly(1, 2, 3, 4), o => o.height],
                [new DOMQuad({ x: 7 }), o => o.p1.x],
                [new DOMMatrix([1, 2, 3, 4, 5, 6]), o => o.f],
                [new DOMMatrixReadOnly([1, 2, 3, 4, 5, 6]), o => o.e],
                [new DOMException('m', 'AbortError'), o => o.name + o.message],
                [new QuotaExceededError('m', { quota: 5, requested: 6 }), o => o.quota + ',' + o.requested],
                [new ImageData(new Uint8ClampedArray([9, 8, 7, 6]), 1), o => o.data.join()],
                [Object.assign(document.createElement('input'), { type: 'file' }).files, o => o.length],
            ];
            const wrong = made.filter(([object, value]) => {
                const copy = structuredClone(object);
                return copy === object || Object.getPrototypeOf(copy) !== Object.getPrototypeOf(object) ||
                    value(copy) !== value(object);
            });
            if (wrong.length) throw new Error(wrong.map(([object]) => object.constructor.name).join());
            return true;
            ",
        );
        page.check(
            "
            const point = new DOMPoint(1, 2);
            const copy = structuredClone({ a: point, b: point });
            return copy.a === copy.b && copy.a !== point;
            ",
        );
        page.check(
            "try { structuredClone(new Headers()); } catch (error) { return error.name === 'DataCloneError'; }",
        );
    });
}

/// An `import()` that cannot be resolved rejects in the realm of the page, and `import.meta` of an inline module
/// script is the document's (issue #1820).
#[test]
fn an_import_of_a_page_rejects() {
    in_a_window(|page| {
        page.evaluate_on_global(
            "import('a').then(() => { globalThis.refused = 'loaded'; }, error => { globalThis.refused = error; });",
        )
        .expect("the script runs");
        page.check("return refused instanceof TypeError;");
        page.run_module_script(
            "globalThis.meta = [import.meta.url, import.meta.resolve('https://a.test/x')];",
        );
        page.check("return meta.join() === 'about:blank,https://a.test/x';");
    });
}

/// An inline module script runs as a module, and what it throws after a top-level `await` is reported (issue #1820).
#[test]
fn an_inline_module_script_runs() {
    in_a_window(|page| {
        page.check(
            "
            globalThis.seen = [];
            addEventListener('error', event => seen.push(event.error));
            return true;
            ",
        );
        page.run_module_script(
            "var local = 1; globalThis.ran = this === undefined && local === 1;",
        );
        page.check("return ran && !('local' in globalThis) && seen.length === 0;");
        page.run_module_script("await null; globalThis.waited = true; throw 'late';");
        page.check("return waited && seen.join() === 'late';");
    });
}

/// A module script that is not parsed, asks for what cannot be resolved, is of a type that nobody knows or throws
/// is reported to the window, and nothing of a module whose graph fails runs (issue #1820).
#[test]
fn the_errors_of_a_module_script_reach_the_window() {
    in_a_window(|page| {
        page.check(
            "
            globalThis.seen = [];
            addEventListener('error', event => seen.push(event.error));
            return true;
            ",
        );
        for code in [
            "var = 1;",
            "globalThis.ran = true; import 'bare';",
            "globalThis.ran = true; import 'https://example.org/a.js' with { type: 'nothing' };",
            "globalThis.ran = true; import 'https://example.org/a.js' with { kind: 'json' };",
            "throw new RangeError('thrown');",
        ] {
            page.run_module_script(code);
        }
        page.check(
            "
            return seen.map(error => error.constructor.name).join() ===
                'SyntaxError,TypeError,TypeError,SyntaxError,RangeError' && !('ran' in globalThis);
            ",
        );
    });
}

/// A script thread of its own, with no page loaded yet.
fn in_a_thread(test: impl FnOnce(&mut Thread) + Send + 'static) {
    with_a_script_thread(
        Arc::new(LayoutFactoryImpl()),
        Arc::new(ImageCacheFactoryImpl::new(
            Arc::new(DefaultImageCodec),
            ResourceBytes::from_vec(vec![]),
        )),
        test,
    );
}

/// A page that is left with streams that are still busy keeps nothing (issue #1875). What the streams' handlers
/// share holds promises, values and objects of the page, and each of these would keep its window: nothing of the
/// page is alive after the collection with which its thread ends. (While the thread runs, at most its first page
/// stays, held by the maps of `preck-js`: issue #1820.)
#[test]
fn a_left_page_with_open_streams_is_freed() {
    const PAGES: &[(&str, &str)] = &[
        (
            "an open pipe",
            "new ReadableStream().pipeTo(new WritableStream());",
        ),
        (
            "a write that does not end",
            "new ReadableStream({ start(c) { c.enqueue({}); } })
                .pipeTo(new WritableStream({ write() { return new Promise(() => {}); } }));",
        ),
        (
            "an abort of the sink that does not end",
            "new ReadableStream({ start(c) { c.error({}); } })
                .pipeTo(new WritableStream({ abort() { return new Promise(() => {}); } }))
                .catch(() => {});",
        ),
        (
            "a pipe with a signal",
            "new ReadableStream().pipeTo(new WritableStream(), { signal: new AbortController().signal });",
        ),
        ("a transform stream", "new TransformStream();"),
        (
            "a pipe through a transform",
            "new ReadableStream().pipeThrough(new TransformStream());",
        ),
        ("a tee", "new ReadableStream().tee();"),
        ("a byte tee", "new ReadableStream({ type: 'bytes' }).tee();"),
        // The window holds the branches, as a page does that goes on to use the other one.
        (
            "a tee with one branch cancelled",
            "window.kept = new ReadableStream().tee(); kept[0].cancel({});",
        ),
        (
            "a byte tee with one branch cancelled",
            "window.kept = new ReadableStream({ type: 'bytes' }).tee(); kept[0].cancel({});",
        ),
        (
            "a transferred readable stream",
            "const stream = new ReadableStream();
            window.kept = structuredClone(stream, { transfer: [stream] });",
        ),
        (
            "a transferred writable stream",
            "const stream = new WritableStream();
            window.kept = structuredClone(stream, { transfer: [stream] });",
        ),
        (
            "a transferred transform stream",
            "const stream = new TransformStream();
            window.kept = structuredClone(stream, { transfer: [stream] });",
        ),
        (
            "a pipe aborted while a write does not end",
            "const controller = new AbortController();
            window.kept = new Promise(() => {});
            new ReadableStream({ start(c) { c.enqueue({}); } })
                .pipeTo(
                    new WritableStream({
                        // The abort comes while the write is on its way.
                        write() { queueMicrotask(() => controller.abort({})); return kept; },
                    }),
                    { signal: controller.signal },
                );",
        ),
        // The abort comes from inside the write, so the shutdown waits for the abort of the sink, which waits
        // for the write (issue #1915).
        (
            "a pipe aborted inside a write that does not end",
            "const controller = new AbortController();
            window.kept = new Promise(() => {});
            new ReadableStream({ start(c) { c.enqueue({}); } })
                .pipeTo(
                    new WritableStream({ write() { controller.abort({}); return kept; } }),
                    { signal: controller.signal },
                );",
        ),
    ];
    let mut kept = Vec::new();
    // Each page in a thread of its own, whose end fails if a DOM object is left.
    for &(name, script) in PAGES {
        let run = std::panic::catch_unwind(move || {
            in_a_thread(move |thread| {
                let page = thread.load_about_blank();
                thread.with_window(page, |window| {
                    // As the browser runs a script: with an entry on the settings stack, so that no microtask
                    // runs in the middle of it.
                    window.evaluate_on_global(script).expect("the script runs");
                    window.collect();
                });
                thread.run_tasks();
                thread.exit(page);
                thread.run_tasks();
            });
        });
        if run.is_err() {
            kept.push(name);
        }
    }
    assert!(kept.is_empty(), "left pages that are not freed: {kept:#?}");
}

/// The callback of a `FinalizationRegistry` runs after a collection, in a task of the page (issue #705).
#[test]
fn a_finalization_registry_calls_back_in_a_task() {
    in_a_thread(|thread| {
        let page = thread.load_about_blank();
        thread.with_window(page, |window| {
            window.check(
                "
                globalThis.log = [];
                globalThis.registry = new FinalizationRegistry(held => {
                    log.push(held);
                    Promise.resolve().then(() => log.push('microtask'));
                });
                registry.register({}, 'object');
                registry.register(document.body, 'body');
                const token = {};
                registry.register({}, 'unregistered', token);
                return registry.unregister(token);
                ",
            );
            window.collect();
            window.check("return log.length === 0;");
        });
        thread.run_tasks();
        thread.with_window(page, |window| {
            window.check("return log.join() === 'object,microtask';");
            // The registry goes on.
            window.check("registry.register({}, 'second'); return true;");
            window.collect();
        });
        thread.run_tasks();
        thread.with_window(page, |window| {
            window.check("return log.join() === 'object,microtask,second,microtask';");
        });
    });
}

/// An exception of the callback is reported to the window, and the other objects still get their call.
#[test]
fn a_finalization_registry_reports_what_its_callback_throws() {
    in_a_thread(|thread| {
        let page = thread.load_about_blank();
        thread.with_window(page, |window| {
            window.check(
                "
                globalThis.seen = [];
                addEventListener('error', event => seen.push(event.error));
                globalThis.registry = new FinalizationRegistry(held => { throw held; });
                registry.register({}, 'a');
                registry.register({}, 'b');
                return true;
                ",
            );
            window.collect();
        });
        thread.run_tasks();
        thread.with_window(page, |window| {
            window.check("return seen.sort().join() === 'a,b';");
        });
    });
}

/// The callback does not run once the page is gone, also when its task was queued before.
#[test]
fn a_finalization_registry_does_not_call_back_after_its_page() {
    for exit_first in [false, true] {
        in_a_thread(move |thread| {
            let page = thread.load_about_blank();
            let other = thread.load_about_blank();
            thread.with_window(page, |window| {
                window.check(
                    "
                    globalThis.log = [];
                    globalThis.registry = new FinalizationRegistry(held => log.push(held));
                    globalThis.target = {};
                    registry.register(target, 'gone');
                    return true;
                    ",
                );
            });
            // The other page keeps the registry and its log alive.
            thread.share("log", page, other);
            thread.share("registry", page, other);
            thread.with_window(page, |window| window.check("target = null; return true;"));
            if !exit_first {
                thread.with_window(page, |window| window.collect());
            }
            thread.exit(page);
            thread.with_window(other, |window| window.collect());
            thread.run_tasks();
            thread.with_window(other, |window| {
                window.check("return typeof registry.register === 'function';");
                window.check("return log.length === 0;");
            });
        });
    }
}

/// A page that stays has a registry whose callback is a function of another page. The task is the first page's, so it
/// runs; the callback is called only while the other page is there.
#[test]
fn a_finalization_registry_does_not_call_a_function_of_a_page_that_is_gone() {
    for gone in [false, true] {
        in_a_thread(move |thread| {
            let page = thread.load_about_blank();
            let other = thread.load_about_blank();
            thread.with_window(other, |window| {
                window.check(
                    "
                    globalThis.log = [];
                    globalThis.callback = held => log.push(held);
                    return true;
                    ",
                );
            });
            thread.share("log", other, page);
            thread.share("callback", other, page);
            thread.with_window(page, |window| {
                window.check(
                    "
                    globalThis.registry = new FinalizationRegistry(callback);
                    registry.register({}, 'object');
                    return true;
                    ",
                );
            });
            if gone {
                thread.exit(other);
            }
            thread.with_window(page, |window| window.collect());
            thread.run_tasks();
            let expected = if gone { "" } else { "object" };
            thread.with_window(page, |window| {
                window.check(&format!("return log.join() === '{expected}';"));
            });
        });
    }
}

/// A page has no shared memory, as on SpiderMonkey, and so no `Atomics.waitAsync` (issue #705).
#[test]
fn a_window_has_no_shared_memory() {
    in_a_window(|page| {
        page.check("return !('SharedArrayBuffer' in globalThis) && !('Atomics' in globalThis);");
    });
}

/// `serviceWorker.register()` in a page with no storage key takes no other call's promise off the queue (issue #705).
#[test]
fn a_failed_register_leaves_the_call_before_it() {
    in_a_window(|page| assert!(page.register_leaves_the_call_before_it()));
}

/// A stop during a copy ends quietly: where a stream makes a value of the copy's error, it gets undefined
/// (issue 2517).
#[test]
fn a_stop_during_a_copy_ends_quietly() {
    in_a_window(|page| {
        assert!(page.a_stopped_copy_as_a_value());
        page.check("return structuredClone([1])[0] === 1;");
    });
}

/// A stop during `json()` of a long body ends quietly.
#[test]
fn a_stop_during_json_ends_quietly() {
    in_a_window(|page| {
        assert!(page.a_stopped_json_body_ends_quietly());
        page.check("return JSON.parse('[1]')[0] === 1;");
    });
}

/// A `DOMException` has a `stack`, and its copy has the same one (issue 1905), also with a name that is in no
/// table and for an interface that inherits from it.
#[test]
fn a_dom_exception_keeps_its_stack_in_a_copy() {
    in_a_window(|page| {
        page.check(
            "
            function thrower() {
                try { document.createElement(''); } catch (e) { return e; }
            }
            const thrown = thrower();
            const copy = structuredClone(thrown);
            return thrown.stack.startsWith('    at thrower (') && copy.stack === thrown.stack &&
                !Object.hasOwn(thrown, 'stack') && !Object.hasOwn(copy, 'stack');
            ",
        );
        page.check(
            "
            function make() { return new DOMException('m', 'mine'); }
            const made = make();
            const copy = structuredClone(made);
            return copy.name === 'mine' && copy.message === 'm' && copy.code === 0 &&
                made.stack.startsWith('    at make (') && copy.stack === made.stack;
            ",
        );
        page.check(
            "
            function over() { return new QuotaExceededError('full'); }
            const original = over();
            const copy = structuredClone(original);
            return copy instanceof QuotaExceededError && original.stack.startsWith('    at over (') &&
                copy.stack === original.stack;
            ",
        );
    });
}
