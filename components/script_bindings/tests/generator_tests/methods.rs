// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `…Methods` traits of the set, implemented by the test structs and doing nothing: this is what the
//! generated glue calls, and a test of the glue that needs one of them says what it returns, in the issue that
//! writes the glue (the milestone's issues 9 to 22). The impls follow the traits that the generator writes for
//! the set; a change to the set or to the generator that changes a signature fails the build here, where the
//! signature is.

#![allow(non_snake_case)]
// The four interfaces that iterate have their own impls on Boa (`iterable_dom.rs`, issue 21), so their traits are not
// imported here.
#![cfg_attr(not(feature = "spidermonkey"), allow(unused_imports))]

use js::context::{JSContext, NoGC};
use js::gc::RootedVec;
use js::jsapi::{Heap, JSObject, Value};
use js::jsval::JSVal;
use js::rust::{CustomAutoRooterGuard, HandleObject, HandleValue, MutableHandle};
use js::typedarray;
use js::typedarray::{HeapArrayBuffer, HeapFloat32Array, HeapUint8Array};
use script_bindings::callback::RootedCallback;
use script_bindings::codegen::GenericUnionTypes;
use script_bindings::error::{ErrorResult, Fallible};
use script_bindings::interfaces::PromiseHelpers;
use script_bindings::record::Record;
use script_bindings::root::DomRoot;
use script_bindings::str::{BorrowedDOMString, DOMString, USVString};
use script_bindings::trace::RootedTraceableBox;

use crate::DomTypeHolder;
use crate::dom::bindings::codegen::GenericBindings::TestCallbacksBinding::{
    TestCallback, TestCallbackOptions, TestHandlerNonNull, TestResultCallback,
};
use crate::dom::bindings::codegen::GenericBindings::TestDictionariesBinding::TestOptions;
use crate::dom::bindings::codegen::GenericBindings::TestEnumsBinding::TestDirection;
use crate::dom::bindings::codegen::GenericBindings::{
    ConsoleBinding::Console_Binding::consoleMethods,
    DOMTokenListBinding::DOMTokenList_Binding::DOMTokenListMethods,
    EventBinding::Event_Binding::EventMethods,
    EventTargetBinding::EventTarget_Binding::EventTargetMethods,
    HeadersBinding::Headers_Binding::HeadersMethods,
    LocationBinding::Location_Binding::LocationMethods, NodeBinding::Node_Binding::NodeMethods,
    StorageBinding::Storage_Binding::StorageMethods,
    TestArgumentsBinding::TestArguments_Binding::TestArgumentsMethods,
    TestAttributeExtrasBinding::TestAttributeExtras_Binding::TestAttributeExtrasMethods,
    TestBorrowedStringsBinding::TestBorrowedStrings_Binding::TestBorrowedStringsMethods,
    TestBuffersBinding::TestBuffers_Binding::TestBuffersMethods,
    TestCallbacksBinding::TestCallbacks_Binding::TestCallbacksMethods,
    TestDictionariesBinding::TestDictionaries_Binding::TestDictionariesMethods,
    TestEnumsBinding::TestEnums_Binding::TestEnumsMethods,
    TestForwardBinding::TestForward_Binding::TestForwardMethods,
    TestIndexedBinding::TestIndexed_Binding::TestIndexedMethods,
    TestJsonBinding::TestJson_Binding::TestJsonMethods,
    TestJsonChildBinding::TestJsonChild_Binding::TestJsonChildMethods,
    TestLegacyAliasBinding::TestLegacyAlias_Binding::TestLegacyAliasMethods,
    TestMaplikeBinding::TestMaplike_Binding::TestMaplikeMethods,
    TestMemberExtrasBinding::TestMemberExtras_Binding::TestMemberExtrasMethods,
    TestNamedBinding::TestNamed_Binding::TestNamedMethods,
    TestNoInterfaceObjectBinding::TestNoInterfaceObject_Binding::TestNoInterfaceObjectMethods,
    TestObservableArrayBinding::TestObservableArray_Binding::TestObservableArrayMethods,
    TestOverloadsBinding::TestOverloads_Binding::TestOverloadsMethods,
    TestOverrideBinding::TestOverride_Binding::TestOverrideMethods,
    TestPromisesBinding::TestPromises_Binding::TestPromisesMethods,
    TestSequencesBinding::TestSequences_Binding::TestSequencesMethods,
    TestSetOfNamesBinding::TestSetOfNames_Binding::TestSetOfNamesMethods,
    TestUnforgeableBinding::TestUnforgeable_Binding::TestUnforgeableMethods,
    TestUnionsBinding::TestUnions_Binding::TestUnionsMethods,
    TestWorkerGlobalScopeBinding::TestWorkerGlobalScope_Binding::TestWorkerGlobalScopeMethods,
    UIEventBinding::UIEvent_Binding::UIEventMethods, URLBinding::URL_Binding::URLMethods,
    WindowBinding::Window_Binding::WindowMethods,
};
use crate::dom::types::*;
use crate::helpers::unused;

thread_local! {
    /// What `Window::PostMessage` was called with: the address of the window and the message.
    pub static POSTED: std::cell::RefCell<Vec<(usize, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

impl consoleMethods<DomTypeHolder> for Console {
    fn Log(_global: &GlobalScope, _messages: Vec<HandleValue>) {
        unused()
    }
    fn Count(_global: &GlobalScope, _label: DOMString) {
        unused()
    }
}

#[cfg(feature = "spidermonkey")]
impl DOMTokenListMethods<DomTypeHolder> for DOMTokenList {
    fn Length(&self) -> u32 {
        unused()
    }
    fn Item(&self, _index: u32) -> Option<DOMString> {
        unused()
    }
    fn Contains(&self, _token: DOMString) -> bool {
        unused()
    }
    fn IndexedGetter(&self, _index: u32) -> Option<DOMString> {
        unused()
    }
}

impl EventMethods<DomTypeHolder> for Event {
    fn Type(&self) -> DOMString {
        unused()
    }
    fn IsTrusted(&self) -> bool {
        unused()
    }
    fn Constructor(
        _cx: &mut JSContext,
        _global: &Window,
        _proto: Option<HandleObject>,
        _type_: DOMString,
        _eventInitDict: &crate::dom::bindings::codegen::GenericBindings::EventBinding::EventInit,
    ) -> DomRoot<Event> {
        unused()
    }
}

impl EventTargetMethods<DomTypeHolder> for EventTarget {
    fn Dispatch(&self, _type_: DOMString) -> bool {
        unused()
    }
    fn Constructor(
        _cx: &mut JSContext,
        _global: &Window,
        _proto: Option<HandleObject>,
    ) -> DomRoot<EventTarget> {
        unused()
    }
    fn MakeEventTarget(
        _cx: &mut JSContext,
        _global: &Window,
        _proto: Option<HandleObject>,
        _label: DOMString,
        _note: Option<DOMString>,
    ) -> Fallible<DomRoot<EventTarget>> {
        unused()
    }
}

#[cfg(feature = "spidermonkey")]
impl HeadersMethods<DomTypeHolder> for Headers {
    fn Constructor(
        _cx: &mut JSContext,
        _global: &GlobalScope,
        _proto: Option<HandleObject>,
    ) -> DomRoot<Headers> {
        unused()
    }
}

impl NodeMethods<DomTypeHolder> for Node {
    fn NodeType(&self) -> u16 {
        unused()
    }
    fn NodeName(&self) -> DOMString {
        unused()
    }
    fn GetNodeValue(&self) -> Option<DOMString> {
        unused()
    }
    fn SetNodeValue(&self, _value: Option<DOMString>) {
        unused()
    }
    fn GetParentNode(&self) -> Option<DomRoot<Node>> {
        unused()
    }
}

impl StorageMethods<DomTypeHolder> for Storage {
    fn Length(&self) -> u32 {
        unused()
    }
    fn GetItem(&self, _key: DOMString) -> Option<DOMString> {
        unused()
    }
    fn SetItem(&self, _key: DOMString, _value: DOMString) {
        unused()
    }
    fn RemoveItem(&self, _key: DOMString) {
        unused()
    }
    fn SupportedPropertyNames(&self, _no_gc: &NoGC) -> Vec<DOMString> {
        unused()
    }
    fn NamedGetter(&self, _key: DOMString) -> Option<DOMString> {
        unused()
    }
    fn NamedSetter(&self, _key: DOMString, _value: DOMString) {
        unused()
    }
    fn NamedDeleter(&self, _key: DOMString) {
        unused()
    }
}

impl TestAttributeExtrasMethods<DomTypeHolder> for TestAttributeExtras {
    fn Child(&self) -> DomRoot<Node> {
        unused()
    }
    fn Target(&self) -> DomRoot<TestForward> {
        unused()
    }
    fn GetMaybe(&self) -> Option<DomRoot<TestForward>> {
        unused()
    }
    fn Length(&self) -> i32 {
        unused()
    }
    fn Lenient(&self) -> DOMString {
        unused()
    }
    fn Lax(&self) -> DOMString {
        unused()
    }
    fn SetLax(&self, _value: DOMString) {
        unused()
    }
}

impl TestBorrowedStringsMethods<DomTypeHolder> for TestBorrowedStrings {
    fn Matches(&self, _no_gc: &NoGC, _selectors: BorrowedDOMString<'_>) -> Fallible<bool> {
        unused()
    }
    fn Closest(
        &self,
        _cx: &mut JSContext,
        _selectors: BorrowedDOMString<'_>,
        _depth: i32,
    ) -> Option<DOMString> {
        unused()
    }
    fn Owned(&self, _text: DOMString) -> bool {
        unused()
    }
}

impl TestBuffersMethods<DomTypeHolder> for TestBuffers {
    fn Take(
        &self,
        _cx: &mut JSContext,
        _buffer: CustomAutoRooterGuard<typedarray::ArrayBuffer>,
    ) -> RootedTraceableBox<HeapArrayBuffer> {
        unused()
    }
    fn Fill(&self, _cx: &NoGC, _view: CustomAutoRooterGuard<typedarray::ArrayBufferView>) {
        unused()
    }
    fn Bytes(
        &self,
        _cx: &mut JSContext,
        _source: CustomAutoRooterGuard<typedarray::Uint8Array>,
    ) -> RootedTraceableBox<HeapUint8Array> {
        unused()
    }
    fn ByteLength(
        &self,
        _cx: &NoGC,
        _view: CustomAutoRooterGuard<typedarray::ArrayBufferView>,
    ) -> u32 {
        unused()
    }
    fn Transfer(
        &self,
        _cx: &mut JSContext,
        _buffer: CustomAutoRooterGuard<typedarray::ArrayBuffer>,
    ) -> Fallible<RootedTraceableBox<HeapArrayBuffer>> {
        unused()
    }
    fn Keep(&self, _view: CustomAutoRooterGuard<typedarray::ArrayBufferView>) {
        unused()
    }
    fn Kept(&self) -> GenericUnionTypes::ArrayBufferViewOrArrayBuffer {
        unused()
    }
    fn Describe(
        &self,
        _data: GenericUnionTypes::ArrayBufferViewOrArrayBuffer,
    ) -> GenericUnionTypes::ArrayBufferViewOrArrayBuffer {
        unused()
    }
    fn Samples(&self) -> RootedTraceableBox<HeapFloat32Array> {
        unused()
    }
}

impl TestCallbacksMethods<DomTypeHolder> for TestCallbacks {
    fn Each(
        &self,
        _cx: &mut JSContext,
        _callback: RootedCallback<TestCallback<DomTypeHolder>>,
    ) -> Fallible<()> {
        unused()
    }
    fn Observe(
        &self,
        _cx: &mut JSContext,
        _observer: RootedCallback<
            crate::dom::bindings::codegen::GenericBindings::TestObserverBinding::TestObserver<
                DomTypeHolder,
            >,
        >,
    ) {
        unused()
    }
    fn Listen(
        &self,
        _cx: &mut JSContext,
        _listener: RootedCallback<
            crate::dom::bindings::codegen::GenericBindings::TestListenerBinding::TestListener<
                DomTypeHolder,
            >,
        >,
    ) -> Fallible<DOMString> {
        unused()
    }
    fn Compute(
        &self,
        _cx: &mut JSContext,
        _callback: RootedCallback<TestResultCallback<DomTypeHolder>>,
    ) -> Fallible<DOMString> {
        unused()
    }
    fn Describe(
        &self,
        _cx: &mut JSContext,
        _listener: RootedCallback<
            crate::dom::bindings::codegen::GenericBindings::TestListenerBinding::TestListener<
                DomTypeHolder,
            >,
        >,
    ) -> Fallible<DOMString> {
        unused()
    }
    fn Fire(&self, _cx: &mut JSContext, _event: DOMString) -> Fallible<DOMString> {
        unused()
    }
    fn Configure(&self, _options: &TestCallbackOptions<DomTypeHolder>) {
        unused()
    }
    fn Current(&self, _cx: &mut JSContext) -> Option<RootedCallback<TestCallback<DomTypeHolder>>> {
        unused()
    }
    fn GetOnmessage(
        &self,
        _cx: &mut JSContext,
    ) -> Option<RootedCallback<TestCallback<DomTypeHolder>>> {
        unused()
    }
    fn SetOnmessage(&self, _value: Option<RootedCallback<TestCallback<DomTypeHolder>>>) {
        unused()
    }
    fn GetOnhandler(
        &self,
        _cx: &mut JSContext,
    ) -> Option<RootedCallback<TestHandlerNonNull<DomTypeHolder>>> {
        unused()
    }
    fn SetOnhandler(&self, _value: Option<RootedCallback<TestHandlerNonNull<DomTypeHolder>>>) {
        unused()
    }
    fn Action(&self) -> GenericUnionTypes::TestCallbackOrString<DomTypeHolder> {
        unused()
    }
    fn SetAction(&self, _value: GenericUnionTypes::TestCallbackOrString<DomTypeHolder>) {
        unused()
    }
}

impl TestArgumentsMethods<DomTypeHolder> for TestArguments {
    fn Fail(&self, _cx: &mut JSContext, _kind: DOMString) -> Fallible<()> {
        unused()
    }
    fn GetLimit(&self) -> Fallible<i32> {
        unused()
    }
    fn SetLimit(&self, _value: i32) -> ErrorResult {
        unused()
    }
    fn Sum(&self, _first: i32, _rest: Vec<i32>) -> i32 {
        unused()
    }
    fn Greet(&self, _name: Option<DOMString>) -> DOMString {
        unused()
    }
    fn Scale(&self, _value: i32, _factor: i32, _negate: bool) -> i32 {
        unused()
    }
    fn Clamped(&self, _value: u8) -> u8 {
        unused()
    }
    fn Enforced(&self, _value: i32) -> i32 {
        unused()
    }
}

impl TestDictionariesMethods<DomTypeHolder> for TestDictionaries {
    fn GetOptions(&self) -> RootedTraceableBox<TestOptions> {
        unused()
    }
    fn SetOptions(
        &self,
        _options: &crate::dom::bindings::codegen::GenericBindings::TestDictionariesBinding::TestOptions,
    ) {
        unused()
    }
    fn Constructor(
        _cx: &mut JSContext,
        _global: &Window,
        _proto: Option<HandleObject>,
        _options: &crate::dom::bindings::codegen::GenericBindings::TestDictionariesBinding::TestOptions,
    ) -> DomRoot<TestDictionaries> {
        unused()
    }
}

impl TestEnumsMethods<DomTypeHolder> for TestEnums {
    fn Direction(&self) -> TestDirection {
        unused()
    }
    fn SetDirection(&self, _value: TestDirection) {
        unused()
    }
    fn Resolve(&self, _hint: TestDirection) -> TestDirection {
        unused()
    }
}

impl TestForwardMethods<DomTypeHolder> for TestForward {
    fn Value(&self) -> DOMString {
        unused()
    }
    fn SetValue(&self, _value: DOMString) {
        unused()
    }
}

impl TestIndexedMethods<DomTypeHolder> for TestIndexed {
    fn Length(&self) -> u32 {
        unused()
    }
    fn Item(&self, _index: u32) -> Option<DOMString> {
        unused()
    }
    fn Describe(&self) -> DOMString {
        unused()
    }
    fn IndexedGetter(&self, _index: u32) -> Option<DOMString> {
        unused()
    }
    fn IndexedSetter(&self, _index: u32, _value: DOMString) {
        unused()
    }
}

impl TestNamedMethods<DomTypeHolder> for TestNamed {
    fn NamedItem(&self, _name: DOMString) -> Option<DOMString> {
        unused()
    }
    fn Describe(&self) -> DOMString {
        unused()
    }
    fn SupportedPropertyNames(&self, _no_gc: &NoGC) -> Vec<DOMString> {
        unused()
    }
    fn NamedGetter(&self, _name: DOMString) -> Option<DOMString> {
        unused()
    }
    fn NamedSetter(&self, _name: DOMString, _value: DOMString) {
        unused()
    }
    fn NamedDeleter(&self, _name: DOMString) {
        unused()
    }
}

impl TestOverrideMethods<DomTypeHolder> for TestOverride {
    fn Length(&self) -> u32 {
        unused()
    }
    fn Describe(&self) -> DOMString {
        unused()
    }
    fn IndexedGetter(&self, _index: u32) -> Option<DOMString> {
        unused()
    }
    fn SupportedPropertyNames(&self, _no_gc: &NoGC) -> Vec<DOMString> {
        unused()
    }
    fn NamedGetter(&self, _name: DOMString) -> Option<DOMString> {
        unused()
    }
}

impl TestJsonMethods<DomTypeHolder> for TestJson {
    fn Kind(&self) -> DOMString {
        unused()
    }
    fn Id(&self) -> i32 {
        unused()
    }
}

impl TestJsonChildMethods<DomTypeHolder> for TestJsonChild {
    fn Flag(&self) -> bool {
        unused()
    }
}

impl TestLegacyAliasMethods<DomTypeHolder> for TestLegacyAlias {
    fn Name(&self) -> DOMString {
        unused()
    }
}

#[cfg(feature = "spidermonkey")]
impl TestMaplikeMethods<DomTypeHolder> for TestMaplike {
    fn Size(&self) -> u32 {
        unused()
    }
}

impl TestMemberExtrasMethods<DomTypeHolder> for TestMemberExtras {
    fn Value(&self) -> DOMString {
        unused()
    }
    fn SetValue(&self, _value: DOMString) {
        unused()
    }
    fn Size(&self) -> i32 {
        unused()
    }
    fn Clear(&self) {
        unused()
    }
}

impl TestNoInterfaceObjectMethods<DomTypeHolder> for TestNoInterfaceObject {
    fn Name(&self) -> DOMString {
        unused()
    }
}

impl TestObservableArrayMethods<DomTypeHolder> for TestObservableArray {
    fn Count(&self) -> u32 {
        unused()
    }
    fn Describe(&self) -> DOMString {
        unused()
    }
    fn OnSetNames(&self, _cx: &mut JSContext, _value: DOMString, _index: u32) -> ErrorResult {
        unused()
    }
    fn OnDeleteNames(&self, _cx: &mut JSContext, _value: DOMString, _index: u32) -> ErrorResult {
        unused()
    }
    fn OnSetTargets(
        &self,
        _cx: &mut JSContext,
        _value: DomRoot<EventTarget>,
        _index: u32,
    ) -> ErrorResult {
        unused()
    }
    fn OnDeleteTargets(
        &self,
        _cx: &mut JSContext,
        _value: DomRoot<EventTarget>,
        _index: u32,
    ) -> ErrorResult {
        unused()
    }
}

impl TestOverloadsMethods<DomTypeHolder> for TestOverloads {
    fn Send(&self) {
        unused()
    }
    fn Send_(&self, _node: &Node) {
        unused()
    }
    fn Send__(&self, _data: DOMString, _flag: bool) {
        unused()
    }
    fn Send___(&self, _width: i32, _height: i32) {
        unused()
    }
}

impl TestPromisesMethods<DomTypeHolder> for TestPromises {
    fn Flush(&self, _cx: &mut JSContext) -> <Promise as PromiseHelpers<DomTypeHolder>>::StackRoot {
        unused()
    }
    fn Read(&self, _size: &Promise) -> <Promise as PromiseHelpers<DomTypeHolder>>::StackRoot {
        unused()
    }
    fn Ready(&self, _cx: &mut JSContext) -> <Promise as PromiseHelpers<DomTypeHolder>>::StackRoot {
        unused()
    }
    fn Measure(
        &self,
        _cx: &mut JSContext,
        _size: i32,
    ) -> Fallible<<Promise as PromiseHelpers<DomTypeHolder>>::StackRoot> {
        unused()
    }
    fn Later(
        _cx: &mut JSContext,
        _global: &Window,
        _text: DOMString,
    ) -> <Promise as PromiseHelpers<DomTypeHolder>>::StackRoot {
        unused()
    }
}

impl TestSequencesMethods<DomTypeHolder> for TestSequences {
    fn Names(&self) -> Vec<DOMString> {
        unused()
    }
    fn Sizes(&self, _names: Vec<DOMString>) -> Vec<i32> {
        unused()
    }
    fn Counts(&self, _input: Record<DOMString, DOMString>) -> Record<DOMString, i32> {
        unused()
    }
    fn Describe(&self, _value: HandleValue, _rval: MutableHandle<*mut JSObject>) {
        unused()
    }
    fn Echo(
        &self,
        _values: CustomAutoRooterGuard<Vec<JSVal>>,
        _rval: &mut RootedVec<Box<Heap<Value>>>,
    ) {
        unused()
    }
    fn Keep(&self, _things: CustomAutoRooterGuard<Vec<*mut JSObject>>) {
        unused()
    }
    fn Continue(&self, _key: HandleValue, _rval: MutableHandle<Value>) {
        unused()
    }
    fn Adopt(&self, _nodes: &[&Node]) -> u32 {
        unused()
    }
    fn Gather(&self, _nodes: Vec<DomRoot<Node>>) -> u32 {
        unused()
    }
}

#[cfg(feature = "spidermonkey")]
impl TestSetOfNamesMethods<DomTypeHolder> for TestSetOfNames {
    fn Size(&self) -> u32 {
        unused()
    }
}

impl TestUnforgeableMethods<DomTypeHolder> for TestUnforgeable {
    fn Id(&self) -> i32 {
        unused()
    }
    fn Label(&self) -> DOMString {
        unused()
    }
    fn SetLabel(&self, _value: DOMString) {
        unused()
    }
    fn Describe(&self, _prefix: DOMString) -> DOMString {
        unused()
    }
    fn Hidden(&self) -> bool {
        unused()
    }
    fn Ordinary(&self) -> i32 {
        unused()
    }
}

impl TestUnionsMethods<DomTypeHolder> for TestUnions {
    fn Value(&self) -> GenericUnionTypes::StringOrLong {
        unused()
    }
    fn SetValue(&self, _value: GenericUnionTypes::StringOrLong) {
        unused()
    }
    fn Set(
        &self,
        _target: GenericUnionTypes::StringOrNode<DomTypeHolder>,
        _flag: Option<GenericUnionTypes::BooleanOrDouble>,
    ) {
        unused()
    }
    fn Find(&self, _name: DOMString) -> Option<GenericUnionTypes::NodeOrString<DomTypeHolder>> {
        unused()
    }
}

impl TestWorkerGlobalScopeMethods<DomTypeHolder> for TestWorkerGlobalScope {
    fn Label(&self) -> DOMString {
        unused()
    }
}

impl UIEventMethods<DomTypeHolder> for UIEvent {
    fn IsTrusted(&self) -> bool {
        unused()
    }
    fn Detail(&self) -> i32 {
        unused()
    }
}

impl URLMethods<DomTypeHolder> for URL {
    fn CanParse(_global: &Window, _url: USVString) -> bool {
        unused()
    }
    fn Scheme(_global: &Window) -> DOMString {
        unused()
    }
    fn LastError(_global: &Window) -> DOMString {
        unused()
    }
    fn SetLastError(_global: &Window, _value: DOMString) {
        unused()
    }
    fn Href(&self) -> USVString {
        unused()
    }
    fn Constructor(
        _cx: &mut JSContext,
        _global: &Window,
        _proto: Option<HandleObject>,
        _url: USVString,
    ) -> DomRoot<URL> {
        unused()
    }
}

impl LocationMethods<DomTypeHolder> for Location {
    fn Href(&self) -> DOMString {
        DOMString::from("about:blank")
    }
    fn SetHref(&self, url: DOMString) {
        record(self, format!("href {}", String::from(url)));
    }
    fn Replace(&self, url: DOMString) {
        record(self, format!("replace {}", String::from(url)));
    }
}

/// Adds to [`POSTED`] that `object` was called with `what`.
fn record<T>(object: &T, what: String) {
    POSTED.with_borrow_mut(|posted| posted.push((object as *const T as usize, what)));
}

impl WindowMethods<DomTypeHolder> for Window {
    fn PostMessage(&self, message: DOMString) {
        POSTED.with_borrow_mut(|posted| {
            posted.push((self as *const Window as usize, String::from(message)))
        });
    }
    fn Window(&self) -> DomRoot<Window> {
        DomRoot::from_ref(self)
    }
    fn Document(&self) -> DomRoot<Document> {
        unused()
    }
}
