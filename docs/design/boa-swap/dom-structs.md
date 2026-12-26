<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# `JSTraceable`, `#[no_trace]` and `#[dom_struct]` write Boa's `Trace`

- **Issue:** [#142](https://github.com/Preckster/project-sisu/issues/142), issue 10 of [milestone 2](milestone-2.md)
- **Code:** `preck/js/src/lib.rs` (the macros `custom_trace!`, `trace_field!`, `impl_finalize!` and, under `spidermonkey`, `dom_struct_impl!`), `preck/js/src/boa/gc.rs` (`Traceable`), `preck/js/src/boa/dom/macros.rs` (`dom_struct_impl!` under `boa`), `components/jstraceable_derive` and `components/dom_struct` (the two proc-macro crates), `preck/dom-check/` (the model and its tests)
- **Date:** 11 December 2026

This is where the structs of Servo's scripting crates start to compile from one source against either engine's collector. `#[derive(JSTraceable)]` (477 uses in the four scripting crates), `#[no_trace]` (651 fields) and `#[dom_struct]` (613 structs) write the impl that the engine in use needs, and under SpiderMonkey they write the same traversal as before. The page records the shape of the macros and why, what is left for milestone 3, the audit that section 3, item 5 of the milestone asks for, and where the tests are.

`components/script` and `components/script_bindings` do not compile on Boa yet: that is milestone 3. What compiles on Boa now is the macros, the stand-in's `Traceable`, and a model of four DOM structs written with the real macros (`preck/dom-check`).

## In brief

| Question | Answer |
| --- | --- |
| Does the derive crate have a feature? | No. Neither proc-macro crate does. The derive writes `js::custom_trace!(…)` and `js::impl_finalize!(…)`, and `#[dom_struct]` writes `js::dom_struct_impl!(…)`. Those are macros of `preck-js`, which already decides which engine the tree is built for; each writes the engine's text, or nothing. Section 1 says why. |
| What is `js::gc::Traceable` on Boa? | Boa's `Trace` (decision D2), as the trait; and Servo's own `#[derive(JSTraceable)]` as the derive. The stand-in's own trait, which had SpiderMonkey's signature and which Boa's collector never called, is gone. Section 1 says why the derive is part of the name. |
| What does a type need that has `Trace` on Boa? | `Finalize` as well. `js::impl_finalize!(Type)` writes it on Boa and nothing on SpiderMonkey. The derive writes it. |
| What does `#[dom_struct]` write on Boa? | What it wrote before, and `unsafe impl DomStruct`, and, for a struct without generics, a compile-time check that the alignment is 16 or less and that the first field is at offset 0. Not `Inherits<P>`: section 3. |
| Does the check that `#[no_trace]` is not traceable stay (D5)? | Yes, on both engines. `preck/dom-check/tests/compile_fail.rs` compiles small programs against the macros as built; the one with `#[no_trace]` on a traceable type must not compile. Section 2 says where the check will refuse more on Boa. |
| What is left for milestone 3? | Section 4. |

## 1. The macros of `preck-js`

### `js::custom_trace!`

```rust
unsafe impl js::gc::Traceable for Pair {
    js::custom_trace!(this, mark, {
        mark(&this.first);
        mark(&this.second);
    });
}
js::impl_finalize!(Pair);
```

| | SpiderMonkey | Boa |
| --- | --- | --- |
| `custom_trace!(this, mark, { … })` | The one method `trace(&self, *mut JSTracer)`; `mark(x)` is `x.trace(tracer)`. As in issue 4, unchanged. | Boa's own `custom_trace!`, forwarded: `trace`, `trace_non_roots` and `run_finalizer`, with the body in each. |
| `custom_trace!(this, mark, mark_custom: Trait, { … })` | As above, and `mark_custom(x)` is `<dyn Trait>::trace(x, tracer)`. | The same three methods, written out here (Boa's macro cannot take a second function). `mark_custom(x)` calls `trace`, `trace_non_roots` or `run_finalizer` of `Trait`, whichever method it is in. It does not call `Finalize::finalize(self)` as Boa's does, because a foreign type cannot have a `Finalize` of ours. |
| `custom_trace!(this, mark, tracer, { … })` and the same with `mark_custom: Trait` | The same method, with the tracer under the name that the caller gave it, for `trace_field!`. | The same as without `tracer`; the name is not used. Only the derive calls these. |
| `trace_field!(mark, tracer, field)` | `field.trace(tracer)`, as a method call, with `Traceable` in scope. | `mark(field)`. |
| `impl_finalize!(Type)`, or `impl_finalize!([generics] [where clause] Type)` | Nothing. | `impl Finalize for Type {}`, with the generics and the `where` clause as given. |

**Why a second form.** A field that is only `CustomTraceable` (a foreign type that Servo's orphan rules keep from having `Traceable`; `#[custom_trace]` marks one) cannot be given to `mark`, which takes a `&dyn Traceable`. Issue 4 left some impls as files for that reason, and said that this issue must decide what `CustomTraceable` is on Boa. The decision: **it stays a trait of its own, and on Boa it has the three methods of Boa's `Trace` and no `Finalize`.** `mark_custom` is the bridge, and `#[derive(JSTraceable)]` uses it for `#[custom_trace]` fields. The trait is in `script_bindings`, because the orphan rules make it so. Nothing in the macro names it: the derive passes `crate::CustomTraceable`, and the form takes any trait path. The trait itself is changed when `script_bindings` first compiles on Boa (section 4); today it still has SpiderMonkey's one method, and `js::custom_trace!(…, mark_custom: …)` is written for either.

### Why the proc-macro crates have no feature

A proc-macro crate cannot ask which engine the crate that uses it is built for. It would need a Cargo feature that every scripting crate forwards (`servo-jstraceable-derive/boa`), and with Cargo's feature unification a workspace build with every feature on would then write Boa's text for SpiderMonkey's build. `preck-js` already has the rule that `spidermonkey` wins when both are on. Writing the engine's text in `preck-js` keeps that rule in one place. The cost: each derived impl is one macro call to read where it was a method, and under SpiderMonkey the derive and `#[dom_struct]` write one macro call that expands to nothing (`impl_finalize!`, `dom_struct_impl!`). The macro's own unit test (`dom_struct/lib.rs`) is therefore the same under both engines, and says so.

### `Traceable` has the derive of Servo, not Boa's

Boa's `Trace` is a trait and a derive macro of one name, and `use boa_gc::Trace as Traceable;` would bring both. Servo renames `Traceable` to `JSTraceable` in the files that also write `#[derive(JSTraceable)]` (`script_bindings/lib.rs` and the `use crate::JSTraceable` lines of `script`); there Boa's derive would win over the one that `#[macro_use] extern crate jstraceable_derive` provides, and would not write the `Finalize`. So `js::gc::Traceable` is made of Boa's glob (the trait) and of one explicit macro that shadows Boa's in the namespace of macros only: `pub use jstraceable_derive::JSTraceable as Trace` in a module next to `pub use boa_gc::*`. It makes `preck-js` depend on `servo-jstraceable-derive` under `boa`; the crate is a leaf (`proc-macro2`, `syn`, `synstructure`). `preck/dom-check` imports `JSTraceable` by name and derives it in the same file, which is how this was found.

### What the derive writes, before and after

Three structs that stand for the three shapes in Servo's code: every field traced; a field with `#[no_trace]`; a generic struct with a `#[custom_trace]` field and a `#[no_trace = "…"]` one. `expansion::expansion_of_three_structs` in `components/jstraceable_derive/lib.rs` prints the derive's output (`cargo test -p servo-jstraceable-derive --lib -- --nocapture`). The "before" is that test run against the derive of `dev` (a1183de8d3c).

Before (SpiderMonkey, and the only text there was):

```rust
#[expect(unsafe_code)]
unsafe impl crate::JSTraceable for Plain {
    #[inline]
    #[expect(unused_variables, unused_imports)]
    unsafe fn trace(&self, tracer: *mut js::jsapi::JSTracer) {
        use crate::JSTraceable;
        match *self {
            Plain {
                first: ref __binding_0,
                second: ref __binding_1,
                third: ref __binding_2,
            } => {
                {
                    __binding_0.trace(tracer);
                }
                {
                    __binding_1.trace(tracer);
                }
                {
                    __binding_2.trace(tracer);
                }
            }
        }
    }
}
```

After:

```rust
#[expect(unsafe_code)]
unsafe impl crate::JSTraceable for Plain {
    js::custom_trace!(
        this, mark, tracer, { match * this { Plain { first : ref __binding_0, second :
        ref __binding_1, third : ref __binding_2, } => { { js::trace_field!(mark, tracer,
        __binding_0); } { js::trace_field!(mark, tracer, __binding_1); } {
        js::trace_field!(mark, tracer, __binding_2); } } } }
    );
}
js::impl_finalize!([] [] Plain);
```

Under SpiderMonkey `js::custom_trace!(this, mark, tracer, { … })` is `unsafe fn trace(&self, tracer: *mut JSTracer)` with the body in it, and `js::trace_field!(mark, tracer, field)` is `field.trace(tracer)`: the call that the derive wrote before, as a method call, with `Traceable` brought into scope. So the same fields are reported in the same order, because the match arms are the same and each arm makes the same call. What moves is only the frame: `#[inline]`, `#[expect(unused_variables, unused_imports)]` and `use crate::JSTraceable;` are in the macro, and the method is named by it.

**Why a macro and not `mark(field)`.** The first version of the derive wrote `mark(field)`, a function that takes a `&dyn Traceable`. `./mach build` showed that this is not the same call. The old `field.trace(tracer)` is method resolution in the module that the derive is used in: it dereferences (`TaskCanceller::cancelled` is an `Arc<AtomicBool>`, `RootedCallback<T>` has a `Deref`), and it finds `mozjs`'s `CustomTrace` when the module has it in scope, which the files that the binding generator writes do, for the typed arrays and the `*mut JSObject` fields of dictionaries. A function that takes a `&dyn Traceable` does none of that. `js::trace_field!` keeps the method call on SpiderMonkey and is `mark(field)` on Boa, where the one `Trace` of Boa is all there is; it needs the name of the tracer, which is why the derive uses the forms of `custom_trace!` that name it.

The other two structs, before and after, are in the pull request. At run time, `preck/dom-check/tests/derive.rs` records the order in which the fields of structs of all shapes are reported, under SpiderMonkey and under Boa, and checks that it is the order of the fields, that a `#[no_trace]` field is left out, and that a `#[custom_trace]` field is reported in its place. `./mach build` and `./mach test-unit` are the proof that the 477 derives in `script` and `script_bindings` still compile and run.

## 2. `#[no_trace]`, `#[custom_trace]` and decision D5

**Meaning.** `#[no_trace]` leaves the field out, and asserts at compile time that its type is not traceable; `#[no_trace = "reason"]` leaves it out and skips the assertion; `#[custom_trace]` reports it through `CustomTraceable`. All three are as before. The assertion is the derive's `assert_not_impl_traceable`: a trait with a blanket impl and one more impl for every traceable type, which makes the field's type ambiguous when it is traceable (or is a map with a traceable key or value). It is written for the crate's own `crate::JSTraceable`, which is Boa's `Trace` on Boa.

**The test that does not compile** is `preck/dom-check/tests/compile_fail.rs`. It asks Cargo where the crates are, with `cargo test --no-run` and exactly the packages and features of the CI step that runs the test (a different set builds the dependencies again: with SpiderMonkey, `cargo build -p preck-dom-check --lib` rebuilt the `mozjs` glue and took ten minutes in run 48729775625), then runs `rustc` on small programs against them. `#[no_trace]` on a type that is not traceable compiles; on a type that is traceable, with no reason, it does not; with a reason it compiles; and a map of traceable values is refused too. The text of the refusal, from the run under Boa:

```console
error[E0283]: type annotations needed
  --> lib.rs:26:19
   |
26 |             held: Held,
   |                   ^^^^ cannot infer type
   |
note: multiple `impl`s satisfying `Held: NoTraceOnJSTraceable<_>` found
  --> lib.rs:23:18
   |
23 |         #[derive(JSTraceable)]
   |                  ^^^^^^^^^^^
   = note: this error originates in the derive macro `JSTraceable` (in Nightly builds, run with -Z macro-backtrace for more info)
```

**Where it will refuse more on Boa.** Boa implements `Trace` for the standard types: the numbers, `String`, `Instant`, the atomics, `&'static T`, `Option<T>`, `Vec<T>`, `Cell<T>` and the like. A field with a bare `#[no_trace]` whose type is one of them compiles on SpiderMonkey, where Servo has no impl for it, and is refused on Boa, because it is traceable there. Of the 651 fields with a bare `#[no_trace]` in the four crates, the ones that are plainly of such a type, found by reading the list of types and checking them against `core/gc/src/trace.rs` of Boa: `scheduled_for: Instant` (`event_loop/timers.rs`), `last_click_time: Option<Instant>` (`document_event_handler.rs`), `start_timestamp: Instant` (`servoparser/encoding.rs`), and the `&'static Encoding` fields of `servoparser/encoding.rs`. Each needs `#[no_trace = "reason"]` on Boa. Milestone 3 has the full list when `script` first compiles on Boa, and decides there whether to give each a reason or to unwrap it. The reverse is also a milestone-3 finding: `unsafe_no_jsmanaged_fields!` (in `trace.rs` of both crates) gives Servo's empty `JSTraceable` impl to types that Boa has an impl for already, and two impls of one trait for a type are an error.

## 3. `#[dom_struct]` on Boa

`#[dom_struct]` writes, after what it wrote before, `js::dom_struct_impl!([generics] [where clause] Name<…>, first_field);`. On Boa that expands to:

- `unsafe impl js::dom::DomStruct for Name {}`, which lets `Dom::new` take a `Name`;
- for a struct without generics, a `const` that asserts `align_of::<Name>() <= MAX_ALIGN` (16; the message is the one of `Dom::new`) and `offset_of!(Name, first_field) == 0`. A struct with generics gets no constant, because a constant cannot name a type that is not yet one; `Dom::new` makes the check about alignment for each type that it is called with.

The struct is `#[repr(C)]` already, because the macro puts the attribute on it, and has its `Reflector` (or its parent) first, as before. The macro's own tests (`dom_struct/lib.rs:89` and following) are the same for both engines, because the text is: the expected output has the one new line.

**What it does not write, and why.** `Inherits<P>` (`is_instance`) needs to know which prototype ids belong to `P` and to every struct that derives from it. The macro sees one struct. Servo's binding generator sees all of them, and writes `DerivedFrom` for every pair and `IDLInterface::derives` for every interface; on Boa it will write `Inherits` the same way. The model of `preck-dom-check` writes `Inherits` by hand, as the generator would, from the prototype id in the reflector (`preck/dom-check/src/model.rs`; a test cannot, because of the orphan rules). This was agreed with the author of issue 9 (#141) on the ticket of each: `Reflector<T>` is his (`js::dom::Reflector`, with `PrototypeInitializer::set_proto_id`), and it has landed (#217). The model keeps a stand-in of Servo's shape instead of it, because the model is built with both engines and `js::dom::Reflector` is on Boa only; putting `js::dom::Reflector` under the Boa build of the model is a change to `model.rs` alone, and belongs to the first Boa build of `script_bindings` (milestone 3).

## 4. What issue 4 left as files, and what milestone 3 does

Hand-written impls of `Traceable` and `CustomTraceable`, 45 in the four crates, all use `js::custom_trace!` now but the ones in this table, which cannot:

| Impl | File | State |
| --- | --- | --- |
| `Dom<T>` (`trace_reflector`) | `script_bindings/root.rs` | Replaced as a whole by `js::dom::Dom` (decision D1), so it gets no Boa version of its own. |
| `MutableWeakRef`, `DOMTracker` | `script/dom/bindings/weakref.rs` | **Done in issue 12** ([`weak-refs.md`](weak-refs.md)): `js::dom` has Boa versions of both. They do not clean their lists when traced, because in Boa's `trace` nobody knows yet which objects are dead. |
| `WeakRangeVec` | `script/dom/range/range.rs` | **Shown to need no version of its own** in issue 12 ([`weak-refs.md`](weak-refs.md), section 4): its `JSTraceable` impl goes, and the rest is written over `WeakRefVec`. |
| `HeapBufferSource`, `DOMStringType`, `NameOrUrl` | `buffer_source.rs`, `domstring.rs`, `performanceentry.rs` | **Converted here** (issue 4's search missed them: they trace through `RootedTraceableBox` or `DOMString`, in `unsafe` blocks). |
| `RootedPromise` | `promise.rs` | **New impl.** It was traced through `Deref` to `Promise` by `field.trace(tracer)` of `task!` and of the derive; `mark` takes a `&dyn Traceable` and does not dereference. |
| `TraceableTokenizer` | `servoparser/prefetch.rs` | **Converted here**, with `mark_custom`. |
| `DomRefCell<T>`'s `CustomTraceable` | `script_bindings/cell.rs` | **Converted here**; and `impl_finalize!` for it. |
| The `CustomTraceable` impls of `trace.rs` (`Box<T>`, `Option<T>`, `OnceCell<T>`, `Sender<T>`, `ServoArc<T>`, `RwLock<T>`, `AtomicRefCell<T>`, `IndexSet<T>`, `SmallVec`, `IndexMap`, the two stylesheet sets, `AuthorStyles`, `LossyDecoder`, `Hand`, `Finger`, `TreeBuilder`, `Tokenizer`, `XmlTokenizer`, the two code-unit types) | `script_bindings/trace.rs` | **Converted here**: `js::custom_trace!`, with `mark_custom` for the ones that hold a `CustomTraceable`. |

**What milestone 3 does with the rest.**

- **`CustomTraceable` gets three methods on Boa** (`trace(&self, &mut Tracer)`, `trace_non_roots`, `run_finalizer`) where it has one now. That is a `cfg` in the trait's definition in `script_bindings/trace.rs`, and no change to the impls.
- **A `Finalize` line for each `Traceable` impl that issue 4 converted** that has a local type for `Self`: `js::impl_finalize!(Type)` after the impl. This ticket added it to the ones it touched, to the `task!` macro, and to `DomRefCell`, which both its impls need. The compiler finds the rest on the first build of `script_bindings` on Boa; each is one line.
- **The `TreeBuilder` and `XmlTokenizer` impls pass `mark` to html5ever as an `Fn(&dyn JSTraceable)`**, and `mark` in `trace` on Boa is a closure that holds the tracer, which is an `FnMut`. html5ever's `trace_handle(&self, …)` takes `&self`, so the closure has to be called through a `Cell` or `RefCell` there. That is a change in two functions, found by the first build.
- **`RootedPromise`'s `Trace` on Boa** has to report a promise's `Heap` as the handle it is; it has no more to it than the `mark` call.
- **The stand-in's `JSTracer`** is still an empty struct that nothing takes. The `CustomTraceable` trait on SpiderMonkey names it.

## 5. The audit (milestone 2, section 3, item 5)

*A handle must be reached by exactly one traced path.* `non_root_count` counts every visit; a handle that is held once inside a shared owner, and traced from two heap objects, is counted twice and the real owner is no longer seen. The shapes that can do it in Servo's code are `ServoArc`, `RwLock` and `AtomicRefCell` that hold a `Dom` and are shared. This is every field of them in the four scripting crates: `rg '(ServoArc|servo_arc::Arc|RwLock|AtomicRefCell)<'` over `components/script`, `script_bindings`, `script_webcrypto` and `script_webgpu` has 41 lines, of which 22 are the type of a field or a static (the others are function signatures and `use` lines). Where a field is `#[no_trace]`, the derive asserts that its type is not traceable (D5), so that it holds no `Dom` that anyone expects to be kept alive: a `Dom<T>` is `JSTraceable`.

| Field | Type | Holds a `Dom`? | Traced from |
| --- | --- | --- | --- |
| `Selection::visible_range` (`selection.rs:80`) | `AtomicRefCell<Option<SelectionRange>>` | **Yes**: `SelectionRange` is two `SelectionBoundary`, each a `Dom<Node>` | The one field, `#[custom_trace]`, through `CustomTraceable for AtomicRefCell`. The `range` field next to it is a separate value: a copy clones each `Dom`, which is one more counted handle, reached from its own field once. |
| `HTMLImageElement::current_request` (`htmlimageelement.rs:123`) | `AtomicRefCell<Box<ImageRequest>>` | **Yes**: `ImageRequest::blocker` is a `LoadBlocker`, which has a `Dom<Document>` | The one field, `#[custom_trace]`. `pending_request` is a `DomRefCell<Option<Box<ImageRequest>>>`, a separate request. |
| `Document::stylesheets` (`document.rs:505`) | `DomRefCell<DocumentStylesheetSet<ServoStylesheetInDocument>>` | **Yes**, through the set's entries: `ServoStylesheetInDocument::owner` is a `StylesheetSource`, a `Dom<Element>` or a `Dom<CSSStyleSheet>`. The `ServoArc<Stylesheet>` next to it is `#[no_trace]` and holds none | The one field, `#[custom_trace]` |
| `ShadowRoot::author_styles` (`shadowroot.rs:81`) | `DomRefCell<AuthorStyles<ServoStylesheetInDocument>>` | **Yes**, as above | The one field, `#[custom_trace]` |
| `Document::url`, `default_language` | `AtomicRefCell<ServoUrl>`, `AtomicRefCell<Option<String>>` | No | `#[no_trace]` |
| `Element::id_attribute` | `AtomicRefCell<Option<Atom>>` | No | `#[no_trace]` |
| `Element::style_attribute` | `DomRefCell<Option<ServoArc<Locked<PropertyDeclarationBlock>>>>` | No: Stylo's block of declarations | `#[no_trace]` |
| `CharacterData::data` | `AtomicRefCell<String>` | No | `#[no_trace]` |
| `HTMLInputElement::text_input`, `HTMLTextAreaElement::text_input` | `AtomicRefCell<TextInput<EmbedderClipboardProvider>>` | No: text and a selection of offsets | `#[no_trace]` |
| `HTMLMediaElement::current_src`, `HTMLVideoElement::poster_url` | `AtomicRefCell<String>`, `AtomicRefCell<Option<UrlWithBlobClaim>>` | No | `#[no_trace]` |
| `SVGSVGElement::cached_serialized_data_url` | `AtomicRefCell<Option<Result<ServoUrl, ()>>>` | No | `#[no_trace]` |
| `CustomStateSet::internal` | `AtomicRefCell<IndexSet<DOMString>>` | No `Dom`. It holds `DOMString`s, which can hold a `JSString`; not a `Dom`, so not in the scope of this audit | `#[no_trace]` |
| `FontFace::css_font_face_rule` | `DomRefCell<Option<ServoArc<FontFaceRuleInfo>>>` | No: descriptors, an index and Stylo's rule | `#[no_trace]` |
| `CanvasState::font_style` | `Option<ServoArc<Font>>` | No | `#[no_trace]` |
| `XMLHttpRequest::sync_status` | `Arc<AtomicRefCell<Option<ErrorResult>>>` | No: `ErrorResult` is `Result<(), Error>` and `Error` has no `Dom` | Not a `Dom` owner; shared with the sync request, and not traced |
| `AnimationManager::animating_images` | `Arc<RwLock<AnimatingImages>>` | No: a map from `OpaqueNode` (an address) to the state of an animation | `#[no_trace]`; shared with layout |
| `MediaFrameRenderer::glplayer_id` | `Arc<RwLock<Option<u64>>>` | No | Not a DOM struct |
| `STYLESHEETCONTENTS_CACHE` (`stylesheetcontentscache.rs`) | `RefCell<HashMap<_, ServoArc<StylesheetContents>>>` in a `thread_local!` | No: Stylo's contents | Not a field |

**Result.** Four fields hold a `Dom` behind one of the three types or behind a type that contains one: `Selection::visible_range`, `HTMLImageElement::current_request`, `Document::stylesheets` and `ShadowRoot::author_styles`. Each is owned and not shared: none of the types is inside an `Arc` or an `Rc`, so each handle has one owner, and each owner is traced from the one `#[custom_trace]` field. Where a value is copied into a second field the copy is a clone of each `Dom`, a handle of its own, reached once from its own field, which is what the rule asks for. The shared owners (`Arc<AtomicRefCell<…>>` of `XMLHttpRequest::sync_status`, `Arc<RwLock<…>>` of the animation manager and of the media renderer, every `ServoArc` of Stylo's) hold no `Dom`. `CustomTraceable for ServoArc<T>` and `for RwLock<T>` are reached by no field of the four crates; `CustomTraceable for AtomicRefCell<T>` by the two fields that hold one.

**A `ServoArc` keeps the rule by itself** (issue #1942). On Boa it reports what it holds only while it is the only owner, as `Rc` and `Arc` do in `boa_gc`; while it is shared, what it holds stays alive. So a field that puts a `Dom` behind one later cannot break the rule. What that costs: a cycle through a `ServoArc` is not freed while the `ServoArc` is shared.

**What the audit does not cover.** It looked at the types that the milestone names. It did not look at `Rc`, `Arc` and `Mutex` in general. A `Dom` behind one that is not traced is a counted handle that nobody reports, which is a leak and not a dangling pointer (the module documentation of `js::dom`); one that is traced from two owners is what the rule forbids, and the stress mode of issue 15 is what would find one that nobody thought of.

## 6. The tests, and what each one shows

| Where | Under | What it shows |
| --- | --- | --- |
| `preck/js/tests/custom_trace.rs` | both engines | The marks reach the engine's trait in the order of the body (a field left out, a loop, an early `return`, an empty body, a body inside a body, a generic type with a `where` clause); the second form reports a `CustomTraceable` field in its place; on Boa the body is in all three methods. |
| `preck/js-check/tests/heap.rs`, `rooted_traceable_box.rs` | both engines | A struct with `Heap`s that implements `Trace` with `custom_trace!` is kept alive and freed as before. |
| `preck/dom-check/tests/derive.rs` | both engines | What `#[derive(JSTraceable)]` reports and in which order: named, tuple and unit structs, enums, generics, `#[no_trace]`, `#[no_trace = "…"]` on a traceable type, a struct inside a struct, `#[custom_trace]`. |
| `preck/dom-check/tests/compile_fail.rs` | both engines; the alignment tests on Boa | What must not compile: `#[no_trace]` on a traceable type, on a map of traceable values; a `#[dom_struct]` aligned to 32 or 64. |
| `preck/dom-check/tests/inheritance.rs` | Boa | The probe's inheritance checks on four structs that `#[dom_struct]` wrote (an event target, a node, an element aligned to 16, a document): up and down through three levels; a handle made from a reference to the parent; what the macros wrote (`DomStruct`, the parent at offset 0, the prototype id along the chain, the equality); a field left out of the derive is a leak. |
| `components/jstraceable_derive/lib.rs` | the host | The output of the derive for three structs, printed. |
| `components/dom_struct/lib.rs` | the host | The output of the macro for a struct with a `Reflector`, with the one new line; the two panics. |

`cargo test -p preck-js -p preck-js-check -p preck-dom-check --no-default-features --features boa` and `cargo test -p preck-js-check -p preck-dom-check` run them (rows of [`checks.md`](../../checks.md)); `cargo test -p servo-dom-struct` and `cargo test -p servo-jstraceable-derive --lib` run the two unit tests of the macros.
