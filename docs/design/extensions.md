<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Extensions: the groundwork, and the first password manager

- **Status:** a study. Nothing in the browser changes
- **Date:** 1 January 2027, on `dev` at `8db3d4e4b0`
- **Issue:** [#2703](https://github.com/preck-dev/project-sisu/issues/2703). Roadmap: [Extensions](../../ROADMAP.md#extensions-phase-4)
- **Beside it:** [the counted functions](extensions/calls.tsv) and [the script that counts](extensions/count_calls.py); [the trial of a second world](extensions/second_world.rs), which says how to run it again

**In short.**

- **The expensive part is built.** A DOM object on Boa can have a wrapper for each JavaScript world, and the probe's 16 checks still pass. What is missing is not the table but the places that go past it.
- **Those places are holes in the wall, not gaps in comfort.** In the trial, an event made the way a content script's `new Event()` makes it gave the page the content script's global object, and with it everything the script keeps there. For a password manager that is the vault. Section 2.3 lists eleven kinds of such places.
- **Build four small things soon after the switch to Boa, and none before it** ([section 5](#5-what-to-build-now-and-what-can-wait)): the content script's global as a second wrapper of the page's own `Window`, the right prototype for what a content script constructs, one type for script values that a DOM object keeps, and a check that catches new holes. The rest waits for phase 4 at little extra cost: the fields concerned grew from 50 to 67 in 14 months.
- **154 functions are named by the four extensions that were counted; 20 by all four, 50 by three or more.** KeePassXC-Browser needs 50, Bitwarden 65 more, Proton Pass another 15, uBlock Origin another 24.
- **First password manager: KeePassXC-Browser as the one we build against, Bitwarden as the first we offer.** The first is small, needs no account and no WebAssembly; the second has the long list and needs both.
- **1Password is not counted:** we found no published source.
- **In private windows an extension is off** until the person turns it on for that extension.

## 1. What was done

Read: our bindings on Boa, the process split and the private windows, and the source of four extensions. Run: the probe of [`boa-swap/probe`](boa-swap/probe) and three tests of our own, in [one job on GitHub](https://github.com/preck-dev/project-sisu/actions/runs/53198044030), all green, the tests also with a collection at every allocation. No code of the extensions was run. "Tested" below means that job; everything else is from reading and is not proved by a test.

## 2. A second world for a page

### 2.1 What is there

| Piece | State |
| --- | --- |
| One wrapper per world for a DOM object, made when the world first asks; properties on it survive collection | Built ([dom-wrappers.md](boa-swap/dom-wrappers.md)). Tested by the probe and by `preck/js/tests/dom_wrappers.rs` |
| A realm with a number, prototypes and interface objects of its own | Built (`reflect_as_isolated_global`, `preck/js/src/boa/dom/wrap.rs`). Used by tests only |
| A DOM object that is returned to script becomes the wrapper of the world that asks | Built: `DomRoot<T>::to_jsval` calls `wrap` |
| Scripts that the window gives to pages | Built by Servo (`UserContentManager`). They run **in the page's own world**, when `<head>` is added; there is no choice of moment, frame or address |

### 2.2 Whose global object is it?

[Milestone 9](boa-swap/milestone-6.md#5-milestone-9-a-second-world) said that the second world needs a DOM object "that is not the `Window`". **It should be the same `Window`, with a second wrapper.** The generated constructors take the `Window` from the current realm (`global.downcast::<Window>().unwrap()`), so another kind of object would make `new Event("input")` panic, and a second `Window` would be a second page. Blink does the same: one window, one context for each pair of frame and world.[1]

Tested: a function of five lines in `wrap.rs` makes such a global. The page's slot does not change, both globals lead to the one `Window`, and an element has two wrappers that share neither properties nor patched prototypes.

### 2.3 Where a second world leaks or breaks today

Two objects of different worlds must never meet: from any object, `x.constructor.constructor("return this")()` gives the global object of the world it is from. SpiderMonkey's compartments would stop that; Boa has none, so the bindings have to.

| # | Place | What happens | What Blink does | Size |
| --- | --- | --- | --- | --- |
| 1 | `new Event()`, and every constructor, in a content script | **Mended with A2, and tested** with a real `dispatchEvent`: the page's wrapper has the page's prototype, and the world that asks gets a wrapper of its own with the prototype of `new.target`. Before, the page's wrapper had the content script's prototype, and with it a way to the content script's global. Not meant by this: `[HTMLConstructor]`, the constructor of a custom element, sets the prototype by itself (row 9) | The wrapper is made in the world that asks | S |
| 2 | Script values that a DOM object keeps: `CustomEvent.detail`, `MessageEvent.data`, `ErrorEvent.error`, `history.state`, frozen arrays | Every world gets the same object. **Tested** that a plain object of one world gives the other its global and, in a run with a real `dispatchEvent`, that a listener of the page got the content script's own object as `detail`. That the other attributes hand it over is from reading. 67 fields in 43 files were of this kind. **Mended with A3, and tested,** for the first three: `KeptValue` (`components/script/dom/bindings/keptvalue.rs`) remembers the world. Another one gets a clone, made anew each time and with the getters run in the value's own world, or `null` if the value cannot be cloned. **Open:** the other fields (B3); and a message that carries a transferred object (a port, a stream) has the `data` `null` in another world, where Blink keeps the message as it was sent and reads it again | A type that knows the value's world and gives another world a structured clone;[2] for an error, `null`[3] | M |
| 3 | `window`, `self`, `parent`, `top`, `contentWindow`, `event.source`, and `location` | There is one window proxy for each browsing context, in the page's slot. In a second world `wrap` finds no prototype for it and **panics**, so the word `window` ends the content process. `location` cannot be read there. **Both tested** | One proxy per world | M |
| 4 | Promises: `fetch()`, `document.fonts.ready`, `animation.finished` | Made in the page's realm (`Promise::new(global)`, 106 calls) and the same one for each world; 68 fields keep one. `await` reads the page's patched `then`. **The value has the same fault:** `response.json()`, `arrayBuffer()` and `bytes()` enter the realm of the response, the page's, and build the object there (`consume_body` and `run_json_data_algorithm` in `fetch/body.rs`); the error for bad JSON too. So a promise of the right world would still bring the content script an object of the page (row 10 is the same fault without a promise) | One promise per world for a kept one[4] | M |
| 5 | `element.onclick` and the other handler attributes, 275 in all | Reading it gives the other world's function | One handler per world[5] | S |
| 6 | An exception or a rejected promise in a content script | The page's `error` or `unhandledrejection` event gets the error object. Since A3 the `error` of what a **listener** threw is `null` in the page; the page still hears of it, and of a rejection it still gets the object. **Open, and tested:** a listener that is an object made without a prototype (`{ __proto__: null, handleEvent() { … } }`) has no realm that Boa could find (`realm_of`). It is called in the realm of whoever dispatches the event, so the page is given the error itself. A listener that drops its prototype during the call is mended with A4: its realm is taken before. The mend for the other is to remember the realm when the listener is added | The event reaches its own world only[3] | S |
| 7 | `this` in a listener, an observer's callback or a timer's function; `window.event`; **the event itself** | The page's wrapper, because the code takes `get_jsobject()`, the page's slot. 81 lines in `components/script` (without the debugger) and `callback.rs` use it; each has to be read. **Found with A1, and tested:** the argument of a listener is the page's wrapper too. The `to_jsval` that `#[dom_struct]` writes takes the page's slot, and the generated callbacks are given a `&Event`. So every listener of a content script holds an object of the page. **Found in the review of A1, and tested:** `this` in a function that a content script gives to `setTimeout` is not the global of its world, and reading a property of it throws a `SecurityError`. It is an object of the page's world: the debug check of A4 stops there. That it is the window proxy of the page is from reading (`Call_` is given the `GlobalScope`, whose slot is the page's), and the check between windows refuses it, because the principals of the world are of another origin. If B1 lets a world reach its page's windows before B3 mends this, the content script gets the page's global | The wrapper of the callback's world | S |
| 8 | Who the second realm is | **Mended with A1:** the world has principals and a policy of its own, for `eval`, `Function`, strings given to timers, WebAssembly, inline scripts and handlers. What the policy refuses is not reported to the page. The page's trusted types are not asked of a world, so its default policy does not hear what a content script writes. **Open, from reading:** a string that a content script gives to `setTimeout` runs in the page's world (B3). The page's policy still decides about `javascript:` addresses (`should_navigation_request_be_blocked`) and about what a content script loads (`connect-src` and the others), **and the page is told of both**: the report of an address can carry the start of its code, and that of a load names what was asked for. If the page inserts a script whose text a world set, its default policy hears that text (`prepare_the_script_text`). And the world's policy decides about inline scripts and handlers that then run in the **page's** world: see "Before B4" in section 5 | The extension's own policy for the world | S |
| 9 | Functions that a DOM object keeps and gives back. **Custom elements:** `customElements.get()` and `whenDefined()` give the constructor itself, a function of the world that defined it, so one world reaches the other's global. `define()` in a content script would also make the page's elements with the content script's class. **`size` of `CountQueuingStrategy` and `ByteLengthQueuingStrategy`:** one function for the whole `Window`, made in the world that asks first. **`trustedTypes`:** one factory for the `Window`. The page's `trusted-types` decides which policies a world may make, and the page is told the name of one that is refused. A `default` policy that a world makes becomes the page's: the page reads it as `trustedTypes.defaultPolicy`, and can call the world's function through it with objects of its own. **Each tested** | `customElements` is `null` outside the page's world.[8] `size` was not looked up. One `trustedTypes` for each world, under the world's own policy[9] | S |
| 10 | Values that a DOM method builds after it has entered the realm of the global or of its object: `structuredClone()` | The reader enters the realm of the window's page wrapper (`structuredclone::read`), so the content script gets an object of the page, and a setter that the page put on its `Object.prototype` can see what is written to it. **Tested** for `structuredClone()`. About 80 lines in `components/script/dom` enter the realm of `global` or `self`; each has to be read | Not looked up | M |
| 11 | `import()` | **Refused in an isolated world, and tested** (`import_module`, `components/script/boa/scripting/modules.rs`). The module map belongs to the `Window`, and a module is compiled and evaluated in the page's realm. So a content script would get the page's own module, and a module that exports `then` would be handed functions of the content script. Offering it needs a module map for each world | A module map for each world[10] | M |

**How the fields of rows 2 and 4 were counted.** With GNU grep, in the root of the repository. The three commands give 67, 43 and 68; the first gives 50 in Servo 0.0.1 (`721214fbe4`).

```sh
field='^ *(pub(\([a-z]+\))? )?[a-z_]+: '
kept="$field(Box<|RefCell<|DomRefCell<|Option<)*(Heap<JSVal>|Heap<\*mut JSObject>|CachedFrozenArray)"
# Row 2: the fields, then the files they are in
grep -rnE "$kept" components/script/dom | grep -vE '/debugger|testbinding|/testing' | wc -l
grep -rlE "$kept" components/script/dom | grep -vE '/debugger|testbinding|/testing' | wc -l
# Row 4: the fields that keep a promise
grep -rnE "$field.*(Rc<Promise>|TracedPromise)" components/script/dom | grep -vE 'fn |let ' | wc -l
```

For row 2 a field counts when its type begins with the value, also inside `Box`, `Option` or a cell; values in maps and tuples are left out. The numbers show the size and the trend. They are not a full list, and another pattern gives others.

`document`, `document.defaultView`, lists, and what a getter returns as a `DomRoot` come out right by themselves, because they pass through `wrap`. What is handed over as a `&T` does not: see row 7. The records given to observers have to be looked at for this. An object of the page whose interface the second world has not named yet has its interface made from its number (`RegisterBindings::prototype_maker`).

**Cost of a world.** An isolated world is a realm with its own interface objects, made for each frame with a content script. All four extensions ask for every frame of every page. An empty frame takes 3.2 ms today and 1.0 ms with [late interface objects](boa-swap/late-interfaces.md); a world should cost about the same, which was not measured. At the page with 134 globals in that study, four extensions would mean over 500 realms, so **late interface objects come before extensions are offered**.

### 2.4 Blink's rules or Firefox's

Firefox lets a content script look through to the page's objects (`wrappedJSObject`) and hand objects over (`cloneInto`, `exportFunction`).[6] That needs a membrane between worlds, which Boa does not have. **Take Blink's rules:** nothing crosses, kept values are cloned. Of the four, only uBlock Origin's build for Firefox needs `wrappedJSObject`; Proton Pass falls back without it, and KeePassXC-Browser uses `cloneInto` only where its own address begins with `moz-extension`. For scripts in the page's world the manifest has `"world": "MAIN"`, which Bitwarden and Proton Pass use.

### 2.5 What gets dearer if it is built later

- **The table:** would have, and is done.
- **Kept values (row 2):** slowly. Counted the same way, Servo 0.0.1 of October 2025 had 50 such fields and our `dev` has 67. Each monthly merge can bring one, and nothing tells us. So the type and its check come early; changing the old fields can wait.
- **Window proxies and promises (rows 3 and 4):** no. Both are one place each in the bindings, and a longer wait adds no callers that matter.
- **Nothing here is needed for the switch to Boa,** as [milestone 6](boa-swap/milestone-6.md) already says.

## 3. What the extensions call

Counted from the published source at commits of 30 December 2026 to 1 January 2027 (they are named in the script), files for tests left out. A function counts when the source names it. All 154 are in [calls.tsv](extensions/calls.tsv).

| | Bitwarden | Proton Pass | KeePassXC-Browser | uBlock Origin |
| --- | ---: | ---: | ---: | ---: |
| Functions, events and settings named | 105 | 69 | 50 | 75 |
| New, if built in the order KeePassXC, Bitwarden, Proton, uBlock | 65 | 15 | 50 | 24 |
| A build without a service worker | yes | yes | yes | yes |
| WebAssembly | yes | yes | no | optional |
| Channel to a desktop program | optional | optional | **needed** | no |

**Sorted by how many need them:**

| Needed by | How many | Which |
| --- | ---: | --- |
| All four | 20 | `runtime`: `sendMessage`, `onMessage`, `getURL`, `getManifest`, `lastError`. `storage.local`: `get`, `set`. `storage.session`: `get`, `set`, `remove`. `tabs`: `query`, `get`, `create`, `sendMessage`, `onUpdated`, `onRemoved`. `action`: `setIcon`, `setBadgeText`, `setBadgeBackgroundColor`. `commands.onCommand` |
| Three | 30 | The rest of `tabs` in daily use, `alarms`, `contextMenus`, `webNavigation` (frames, `onCommitted`), `webRequest` (`onBeforeRequest`, `onAuthRequired`, `onCompleted`, `onErrorOccurred`), `windows` (`create`, `update`, `onFocusChanged`), `runtime.connectNative`, `onConnect`, `onInstalled` and `reload`, `permissions.request`, `i18n.getMessage`, `storage.managed.get`, `privacy.services.passwordSavingEnabled` |
| Two | 25 | `scripting` and its older forms, `runtime.connect`, `notifications.create`, `extension.getViews`, `dom.openOrClosedShadowRoot`, `webRequest.onHeadersReceived` and others |
| One | 79 | 24 of them uBlock Origin's alone, such as `webRequest.filterResponseData` and `dns.resolve` |

**All three password managers** name 28. Content scripts need far fewer: `runtime` messages and ports, `getURL`, `i18n.getMessage`, and for two of them `dom.openOrClosedShadowRoot`.

**What the count does not say.** It reads names: a function that is named for another browser counts too (KeePassXC-Browser's `offscreen` is for Chrome), and one that is reached through a variable had to be added by hand. It says nothing about options: `onAuthRequired` with an answer is far more work than `onCompleted`.

**1Password** is on the roadmap's list, and we found no published source of it. KeePassXC-Browser took its place, because it is the one that cannot work without the channel to a desktop program. Somebody has to try 1Password itself before we promise it.

**From the web platform they also need** things that are off here by default: `IntersectionObserver` (KeePassXC-Browser's icons, Bitwarden), IndexedDB (uBlock Origin's cache, a part of Bitwarden and of Proton Pass), adopted style sheets (Proton Pass). A release on Boa has WebAssembly only with content processes and the lockdown ([#2131](https://github.com/preck-dev/project-sisu/issues/2131)), so **Bitwarden and Proton Pass wait for that too**.

**How they tell browsers apart decides which path they take.** Bitwarden looks for `Firefox/` in the user agent, which [ours has](user-agent.md), and KeePassXC-Browser looks at the scheme of its own address. So: a scheme of our own, and a test of each extension with the user agent as it is.

## 4. Processes and private windows

### 4.1 Where each part runs

| Part | Process | Why |
| --- | --- | --- |
| Content script | The page's content process, in a world of its own | It works on the DOM. **The world protects it from the page's script, not from a content process that was taken over:** whoever has the process has both worlds |
| Background, popup, settings page, and the extension's frames inside a page | One content process for each extension, and none shared with a site | They hold the secrets. `extension.getBackgroundPage` and `getViews` need background and popup together |
| The functions themselves (`tabs`, `storage`, `webRequest` and so on) | The first process, behind the gates of [the broker](process-broker.md) | As for everything that a content process asks for |
| The desktop program of `connectNative` | Started by the first process, never by the extension's | A content process under the lockdown starts nothing |

**Rules for the gates:**

1. The record of a process says which extension it holds. Only such a process may call more than messages, and only what the extension's permissions allow.
2. A page's process may speak as an extension only for a page into which the first process put that extension's script.
3. **The first process writes the sender** (extension, tab, frame, address) of every message. What the process says about itself is not passed on. A password manager decides by this address which password it gives.
4. An extension gives a content script only what belongs to that page's site. We cannot enforce that; the review for our store has to look for it.
5. `connectNative` starts only a program whose own manifest names this extension, after the person has allowed it.

**Missing in the engine today:**

- **An extension's address has no origin.** For a scheme that it does not know, the URL library gives an opaque origin, a new one each time. So two pages of one extension would share no storage and no process (`registered_domain_name` is `None`). The scheme needs a tuple origin, and a process is then chosen by extension.
- **Frames of an extension in a page** (the menus of Bitwarden and Proton Pass) would count as embedded sites and get no storage ([third-party.md](third-party.md)). They need an exception, for the extension's own frames only.
- **`webRequest` has half a hook.** `load_web_resource` can stop a request or answer it, in the first process, as the built-in blocker does. It cannot change headers and does not see the answer's headers, and it would have to wait for another process, with a limit in time.

### 4.2 Private windows

The rule there is: nothing goes from a private window into what is kept ([windows.md](ux/windows.md#3-a-private-window)). An extension that sees private pages can break it: `storage.local` is one store for both, and a background page can send an address to a server with the ordinary cookies. Mozilla's documentation warns of exactly this.[7] The browser cannot prevent it.

- **Off by default, turned on for each extension,** as in Firefox.[7] The question says plainly that the extension may keep what it sees.
- **While off,** private tabs and windows do not exist for the extension: no content script, no event, no entry in `tabs.query`.
- **While on,** one background serves both kinds of window ("spanning") and each tab says `incognito: true`. An extension that asks for two copies ("split") stays off, as Firefox does it.[7] uBlock Origin asks for that in its build for Chromium only.
- **An extension's frame in a private page** runs in a private process with the private, in-memory storage, and reaches the background by messages only.
- `storage.session` is memory in any case. What an extension writes to `storage.local` stays after the private session, and the question has to say so.

## 5. What to build now, and what can wait

Sizes as in [milestone-6.md](boa-swap/milestone-6.md): S, M, L.

### Now: after the switch to Boa, before the bindings count as finished

| | Step | Size |
| --- | --- | --- |
| A1 | **Done** (`components/script/boa/isolated_world.rs`, for tests only). Milestone 9-1 as corrected here: a global that is a second wrapper of the page's `Window`, with principals and a policy of its own (row 8); a script runs in it on a real page, for tests | M |
| A2 | **Done** (`reflect_in_with_proto`, `preck/js/src/boa/dom/wrap.rs`). What a constructor makes gets the world's prototype in the world that asked, and the ordinary one in the page's (row 1) | S |
| A3 | **Done** (`KeptValue`). One type for kept script values, which remembers its world and gives another one a clone or `null`. Used for `CustomEvent`, `MessageEvent` and `ErrorEvent` first (row 2) | M |
| A4 | **Done** (see below). **The check:** in a debug build the glue stops when a wrapper or a function of one world is handed to another; and a step of Style that refuses a new bare `Heap<JSVal>` field in a DOM struct, with a list of the old ones that only shrinks | S |

**A4 is done** (`preck/js/src/boa/dom/handed.rs`, `etc/ci/check_kept_values.py`). The check stands at the three places where a value goes from the host to script: what a native function returns, what it throws, and `this` and the arguments of a callback. Until B3 mends row 7 every listener in an isolated world is given the page's event, so a test that needs one says `leave_listeners_unchecked`; B3 takes that away. What the host stores and gives out later inside an array (an observable array) is not asked.

A4 sees wrappers, which carry their world, and functions, which carry their realm (`GetFunctionRealm`). The functions matter for row 9: its fields are callbacks and not `Heap<JSVal>`, so neither A3 nor the step of Style sees them. A plain object carries no world on Boa; `realm_of` (`preck/js/src/boa/object.rs`) infers one from its prototypes, which script can change, so that may help the debug check but is no wall. A3 is the answer for those that a field keeps, B2 for those that a promise brings.

### Phase 4: the wall is closed, then the first extension

| | Step | Size | Needs |
| --- | --- | --- | --- |
| B1 | Window proxies for each world (row 3) | M | A1 |
| B2 | Promises for each world, and what they bring is built in the realm of the promise, not in that of the object (row 4). Other values that a method builds are built in the realm that asks (row 10) | M | A1 |
| B3 | Handlers, errors, `this` (in listeners, observers and timers), the event that a listener is given, `window.event`, strings given to timers (rows 5 to 8), `customElements` as `null` in a content script, one `size` function and one `trustedTypes` for each world (row 9), and the old fields of A3's list | M | A3 |
| B4 | A test page that reaches from each world for everything it can and finds nothing of the other. **No extension is offered before it passes** and a second person has reviewed it | M | B1 to B3 |
| C1 | A scheme with an origin, and a process for each extension | M | the split as the default |
| C2 | Loading an extension from a folder: manifest versions 2 and 3, permissions, a page in Settings. Background as a page or scripts, **no service worker** | L | C1 |
| C3 | Content scripts by address, frame and moment, with style sheets and `"world": "MAIN"` | M | B4, C2 |
| C4 | Messages and ports, with the rules of section 4.1 in the broker | L | C2 |
| C5 | `storage`, `tabs`, `windows`, `webNavigation`, `alarms`, `i18n` | L | C4 |
| C6 | The button with its badge and popup, the context menu, shortcuts, notifications | L | C4 |
| C7 | `webRequest` to watch, and to answer a sign-in question | M | C4 |
| C8 | The channel to a desktop program | M | C4 |
| | **KeePassXC-Browser works, as a test** (50 functions) | | C1 to C8 |
| D1 | The private switch of section 4.2 | M | C5 |
| D2 | The 65 further functions of Bitwarden; most are variants of the above | L | C8, WebAssembly in releases |
| | **Bitwarden is offered** | | D1, D2, late interface objects |
| D3 | Proton Pass: 15 more functions, adopted style sheets | M | D2 |
| E1 | uBlock Origin: 24 more functions, `webRequest` that changes headers and waits, `filterResponseData`, IndexedDB | L | C7 |

The store, its review and updates are a study of their own.

### What B1, B4 and C1 must not rest on

- **B1: the check between windows** (`window_access::check`) compares principals. Those of a world are the extension's, so by themselves they would shut a world out of its own page's frames, and let it into a frame of the extension's origin. What a world may reach is decided in B1 and stated there, not inherited from its principals.
- **B1 and B3: a wrapper that cannot be made ends the process.** `prototype_maker` has nothing to give for a window proxy or a bare global scope, and `wrap` panics. No script may be able to reach that.
- **B4: this table.** Rows 10 and 11 and `trustedTypes` in row 9 were missing until the review of A1. So the test page reaches from each world for everything it can find, not only for what the rows name.
- **C1: the world as a wall against a content process that was taken over.** It stands between scripts, in one process. An extension's secrets stay in the extension's own process, and a content script is given only what it needs.
- **C1: the way in that the tests have** (`new_isolated_world`, where the caller names the origin and the policy). The module it is reached through, `script::test::real_window` (`components/script/boa/test_window.rs`), is compiled into every build with Boa, not only into the tests. A real world has an entry of its own, and its origin and policy come from the first process, never from a message of a content process.
- **Any later step: `isolated_world::is_running`** says yes for every realm with a world number that is not the page's. A new kind of realm that is given a number would be free of the page's trusted types, and would be allowed nothing by a policy it does not have.

**Before B4, one decision:** whose policy judges an inline script or handler that a content script inserts. Today it is the world's, and the script runs in the page's world. So a strict world silently drops the page's own handlers when it puts markup back, and an open one lets through what the page's policy refuses. The recommendation is to go by the world where the script will run.

**Before B4, from reading:** a `DOMException` that a world makes keeps the calls of that moment in the page's wrapper too (`error_stack`, `preck/js/src/boa/dom/wrap.rs`), so its `stack` could tell the page the names of a content script's functions.

### Why KeePassXC-Browser first

It names 50 functions in 42 script files, where Bitwarden names 105 and its browser folder alone has 640 such files. It needs no server and no account, so a check can run it against a stand-in for the desktop program. And it uses the hard parts: every frame, messages, a popup, a desktop program, and `CustomEvent.detail` across the two worlds, which is row 2. Bitwarden is the first to offer because it works for a person who installs nothing else.

## 6. Not known

- Whether the extensions run with the functions counted: none was run.
- What a world costs in time and memory on a real page.
- Whether the desktop programs of KeePassXC, Bitwarden and Proton accept a browser they do not know. Each has a list of extensions or addresses that may call it.
- What 1Password needs.
- Rows 3 to 7, 9 and 10 of section 2.3 each have a test that is expected to fail, in `tests/unit/script/isolated_worlds.rs`; not every name in a row has one.

## Sources

Chromium at commit `9882d0f35e`, Mozilla's and Chrome's documentation, all read on 1 January 2027.

- [1] https://chromium.googlesource.com/chromium/src/+/9882d0f35ea6cc76994a4356544e96d6700e78cd/third_party/blink/renderer/bindings/core/v8/V8BindingDesign.md — "each world has its own DOM wrappers"; a context for each pair of frame and world
- [2] https://chromium.googlesource.com/chromium/src/+/9882d0f35ea6cc76994a4356544e96d6700e78cd/third_party/blink/renderer/bindings/core/v8/world_safe_v8_reference.h — "an accessor that clones the value when accessed across worlds"
- [3] https://chromium.googlesource.com/chromium/src/+/9882d0f35ea6cc76994a4356544e96d6700e78cd/third_party/blink/renderer/core/events/error_event.cc — "Errors carry a reference to the isolated world's global object, and thus passing it around would cause leakage."
- [4] https://chromium.googlesource.com/chromium/src/+/9882d0f35ea6cc76994a4356544e96d6700e78cd/third_party/blink/renderer/bindings/core/v8/script_promise_property.h — "contains multiple promises internally, one for each world that accesses the property"
- [5] https://chromium.googlesource.com/chromium/src/+/9882d0f35ea6cc76994a4356544e96d6700e78cd/third_party/blink/renderer/core/dom/events/event_target.cc — `GetAttributeRegisteredEventListener` compares the listener's world
- [6] https://developer.mozilla.org/en-US/docs/Mozilla/Add-ons/WebExtensions/Sharing_objects_with_page_scripts — "only available in Firefox"
- [7] https://developer.mozilla.org/en-US/docs/Mozilla/Add-ons/WebExtensions/manifest.json/incognito — "By default, extensions do not run in private browsing windows"; "Firefox doesn't support "split" mode"; "take care not to leak state from private to non-private browsing sessions"
- [8] https://chromium.googlesource.com/chromium/src/+/9882d0f35ea6cc76994a4356544e96d6700e78cd/third_party/blink/renderer/core/frame/local_dom_window.cc — `LocalDOMWindow::customElements` returns `nullptr` if the world is not the main one
- [9] The same file — `GetTrustedTypesForWorld` keeps a factory for each world, and `RequireTrustedTypesForWorld` asks the world's own policy if it has one
- [10] https://chromium.googlesource.com/chromium/src/+/9882d0f35ea6cc76994a4356544e96d6700e78cd/third_party/blink/renderer/core/script/modulator.cc — `Modulator::From` keeps a modulator, which holds the module map, for each script state: one for each pair of frame and world
