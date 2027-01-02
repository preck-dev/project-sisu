# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Tests of the Boa back end of the binding generator (`boa.py`, issue 4 of docs/design/boa-swap/milestone-3.md).

The golden files of its output on the small set are checked by `test_generator.py`, like those of
SpiderMonkey's. These tests check what the goldens cannot say: that a stub replaces what it should and
nothing else, that the stubs and notes are what `stub_count.py` counts, and that all the files of the real set
generate, with the engine-independent half equal to SpiderMonkey's.
"""

import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

from engine_independent import shared_half
from harness import CODEGEN, SCRIPT_BINDINGS, generate_real_set, generate_shared_set, generate_small_set

for path in (
    CODEGEN,
    os.path.join(SCRIPT_BINDINGS, "third_party", "WebIDL", "parser"),
    os.path.join(SCRIPT_BINDINGS, "third_party", "ply"),
):
    sys.path.insert(0, path)

from boa import BoaPerSignatureCall, heap_buffer_members, load_missing_names, stub_conversions  # noqa: E402

STUB_COUNT = os.path.join(SCRIPT_BINDINGS, "..", "..", "docs", "design", "boa-swap", "measure", "stub_count.py")
# The directories of the crate's own Rust code that `stub_count.py` reads: the crate's files, `boa/`, and the test
# build of issue 7 (`tests/generator_tests/`, with `main.rs` and the files that it includes).
CRATE_DIRECTORIES = (
    SCRIPT_BINDINGS,
    os.path.join(SCRIPT_BINDINGS, "boa"),
    os.path.join(SCRIPT_BINDINGS, "tests", "generator_tests"),
)

TEXT = """
impl ToJSValConvertible for Colour {
    fn to_jsval(&self, cx: &mut JSContext, rval: MutableHandleValue) {
        pairs[*self as usize].0.to_jsval(cx, rval);
    }
}

impl FromJSValConvertible for Colour {
    type Config = ();

    fn from_jsval(cx: &mut JSContext, value: HandleValue, _option: ())
                         -> Result<ConversionResult<Colour>, ()> {
        let text = "} find_enum_value {";
        match find_enum_value(cx, value, pairs) {
            Err(_) => Err(()),
            Ok(_) => Ok(ConversionResult::Failure(c"'{}' is not a valid value".into())),
        }
    }
}
"""


def run_stub_count(files: dict[str, str], library: str | None = None) -> str:
    with tempfile.TemporaryDirectory() as directory:
        for path, text in files.items():
            target = os.path.join(directory, *path.split("/"))
            os.makedirs(os.path.dirname(target), exist_ok=True)
            with open(target, "w", encoding="utf-8", newline="") as file:
                file.write(text)
        where = ["--library", library] if library else ["--no-library"]
        result = subprocess.run(
            [sys.executable, STUB_COUNT, directory, *where], capture_output=True, text=True, check=True
        )
        return result.stdout


class StubTests(unittest.TestCase):
    def test_a_conversion_that_names_what_is_not_on_boa_is_stubbed_and_the_rest_is_not(self) -> None:
        stubbed = stub_conversions(TEXT, "enum", "Colour", frozenset({"find_enum_value"}))
        self.assertIn('js::boa_stub!("enum Colour: from_jsval", "issue 12")', stubbed)
        # The signature stays, so does the other conversion, and nothing of the body remains.
        self.assertIn("-> Result<ConversionResult<Colour>, ()> {", stubbed)
        self.assertIn("pairs[*self as usize].0.to_jsval(cx, rval);", stubbed)
        self.assertEqual(1, stubbed.count("boa_stub"))
        self.assertNotIn("Failure", stubbed)
        # What follows the stubbed body is the end of the impl, not a piece of the body.
        self.assertTrue(stubbed.rstrip().endswith("}\n}"))

    def test_a_name_in_a_string_or_a_comment_is_not_a_use_of_it(self) -> None:
        text = 'fn to_jsval() { let name = "find_enum_value"; /* find_enum_value */ // find_enum_value\n }'
        self.assertEqual(text, stub_conversions(text, "enum", "Colour", frozenset({"find_enum_value"})))

    def test_nothing_is_stubbed_when_nothing_is_missing(self) -> None:
        self.assertEqual(TEXT, stub_conversions(TEXT, "enum", "Colour", frozenset()))

    def test_every_kind_has_the_issue_that_writes_its_conversions(self) -> None:
        for kind, issue in (
            ("enum", "issue 12"),
            ("dictionary", "issue 14"),
            # A union is the shared text since issue 15. The label of its kind is left for a name that
            # `UNION_NAME_ISSUES` does not know, and `test_no_stub_note_or_marker_waits_for_issue_15` fails on it.
            ("union", "issue 15"),
            ("callback function", "issue 17"),
            ("callback interface", "issue 17"),
        ):
            text = "fn to_jsval(&self) { find_enum_value(); }"
            self.assertIn(f'"{issue}")', stub_conversions(text, kind, "X", frozenset({"find_enum_value"})))

    def test_a_dictionary_with_a_member_that_a_later_issue_converts_waits_for_that_issue(self) -> None:
        text = (
            "pub fn new(cx: &mut JSContext) { done(); }\npub fn to_jsobject(&self) { done(); }\nfn other() { done(); }"
        )
        forced = {"new": "issue 17", "to_jsobject": "issue 17"}
        stubbed = stub_conversions(text, "dictionary", "Options", frozenset(), forced)
        self.assertIn('"dictionary Options: new", "issue 17")', stubbed)
        self.assertIn('"dictionary Options: to_jsobject", "issue 17")', stubbed)
        self.assertEqual(1, stubbed.count("done()"))

    def test_a_function_with_generics_is_found(self) -> None:
        text = (
            "pub fn Call_<T: ThisReflector + OwnerWindow<D>>(&self, cx: &mut JSContext, thisObj: &T)"
            " -> Fallible<()> {\n        call_setup(cx, self, None, |cx| { Ok(()) })\n    }\n\n"
            "pub fn Call__<>(&self, cx: &mut JSContext) -> Fallible<()> {\n        call_setup(cx, self, None)\n    }\n"
            "pub fn Other(&self) {\n        nothing()\n    }\n"
        )
        stubbed = stub_conversions(text, "callback function", "Task", frozenset({"call_setup"}))
        self.assertEqual(2, stubbed.count("boa_stub"))
        self.assertIn('"callback function Task: Call_"', stubbed)
        self.assertIn('"callback function Task: Call__"', stubbed)
        self.assertIn("nothing()", stubbed)

    def test_the_list_of_missing_names_is_names(self) -> None:
        missing = load_missing_names()
        self.assertGreater(len(missing), 90)
        for name in (
            "exception_to_promise",
            "RawHandleValue",
        ):
            self.assertIn(name, missing)
        # `find_enum_value` is on Boa since issue 12, the properties of dictionaries since issue 14.
        on_boa = ("JSContext", "HandleValue", "ToJSValConvertible", "DomRoot", "DOMString", "find_enum_value")
        # The names that a callback calls through are on Boa since issue 17.
        on_boa += ("IsCallable", "Call", "HandleValueArray", "call_setup", "create_callback_rooted")
        on_boa += ("wrap_call_this_value",)
        for name in on_boa + ("get_dictionary_property", "set_dictionary_property", "JS_NewObject"):
            self.assertNotIn(name, missing, "a name that is on Boa")
        # Since issue 15: what sequences, records and rows of DOM objects use.
        for name in ("CustomAutoRooterGuard", "jsid", "PropertyDescriptor", "is_array_like", "native_from_handlevalue"):
            self.assertNotIn(name, missing, "a name that is on Boa")
        # Since issue 19: `js::typedarray` and the typed arrays that `import.rs` names.
        for name in ("typedarray", "HeapArrayBuffer", "HeapArrayBufferView", "HeapFloat32Array", "HeapUint8Array"):
            self.assertNotIn(name, missing, "a name that is on Boa")
        for name in missing:
            self.assertTrue(name.isidentifier(), name)


class SmallSetTests(unittest.TestCase):
    def test_boa_writes_the_files_that_spidermonkey_writes(self) -> None:
        self.assertEqual(sorted(generate_small_set("spidermonkey")), sorted(generate_small_set("boa")))

    def test_the_count_of_stubs_and_notes_is_what_the_files_hold(self) -> None:
        boa = generate_small_set("boa")
        stubs = sum(text.count("js::boa_stub!(") for text in boa.values())
        notes = sum(text.count("// boa: not yet written: ") for text in boa.values())
        # What is left in the small set is what waits for a later milestone, if anything: the glue of every interface
        # of it is written, the wrapper of the global since issue 22.
        self.assertGreaterEqual(stubs, 0)
        self.assertEqual(notes, 0)
        printed = run_stub_count(boa)
        self.assertIn(f"stubs (js::boa_stub!): {stubs}\n", printed)
        self.assertIn(f"glue not yet written (// boa: not yet written): {notes}\n", printed)
        self.assertIn(f"total: {stubs + notes}\n", printed)

    def test_spidermonkey_has_neither(self) -> None:
        printed = run_stub_count(generate_small_set("spidermonkey"))
        self.assertIn("stubs (js::boa_stub!): 0\n", printed)
        self.assertIn("glue not yet written (// boa: not yet written): 0\n", printed)

    def test_every_stub_names_an_issue_or_a_later_milestone(self) -> None:
        for path, text in generate_small_set("boa").items():
            for line in text.splitlines():
                if "js::boa_stub!(" in line:
                    with self.subTest(file=path, line=line.strip()):
                        self.assertRegex(line, r'"(issue \d+|6a|6e)"\)$')

    def test_a_file_that_needs_glue_says_which(self) -> None:
        event = generate_small_set("boa")["Bindings/EventBinding.rs"]
        # Nothing of the interface waits for issue 16 any more: the unforgeable member is written.
        self.assertNotIn("issue 16", event)
        self.assertNotIn("unforgeable members (", event)
        # Its constructor takes a dictionary, which issue 14 writes, so the constructor is written (issue 11).
        self.assertNotIn("not yet written: constructors", event)
        self.assertIn("fn _constructor<D: DomTypes>(", event)
        # What both engines write is there: the trait, and the dictionary of the constructor.
        self.assertIn("pub trait EventMethods<D: DomTypes> {", event)
        self.assertIn("pub struct EventInit {", event)
        # What step a writes (issue 9): the entry point of the one attribute that it can, the table of it, and `Wrap`.
        self.assertIn("fn get_type<D: DomTypes>(", event)
        self.assertIn("generic_getter::<D::Event>(this, args, context, |cx, this, rval| {", event)
        self.assertIn("getter: get_type::<D>,", event)
        self.assertIn("pub unsafe fn Wrap<D: DomTypes>(", event)
        self.assertNotIn("// boa: not yet written: Wrap", event)
        self.assertNotIn("JSClass", event)


class EntryPointTests(unittest.TestCase):
    """What the Boa back end writes since issue 12: `[Throws]` members, optional, default and variadic arguments,
    overloads, enums, and `[Clamp]` and `[EnforceRange]`."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.small = generate_small_set("boa")

    def test_an_overloaded_operation_is_one_entry_point_that_chooses_its_signature(self) -> None:
        text = self.small["Bindings/TestOverloadsBinding.rs"]
        self.assertEqual(1, text.count("fn send<D: DomTypes>("))
        self.assertIn("generic_method::<D::TestOverloads>(this, args, context, 2, |cx, this, args, rval| {", text)
        self.assertIn("let argcount = cmp::min(argc, 2);", text)
        for call in ("this.Send();", "this.Send_(&arg0);", "this.Send__(arg0, arg1);"):
            self.assertIn(call, text)
        # The distinguishing argument is read from the arguments of the call, as every other argument.
        self.assertIn("if args.get(0).get().is_object() {", text)
        self.assertNotIn("from_raw", text)
        self.assertIn('throw_type_error(cx, c"Not enough arguments to \\"TestOverloads.send\\".");', text)
        self.assertIn('name: "send",\n            length: 0,', text)

    def test_a_throws_member_gives_its_error_to_the_embedder(self) -> None:
        text = self.small["Bindings/TestArgumentsBinding.rs"]
        # The operation, the getter and the setter of `[Throws]`.
        self.assertEqual(3, text.count("<D as DomHelpers<D>>::throw_dom_exception(cx, global, e);"))
        self.assertIn("let result: Result<(), Error> = this.Fail(cx, arg0);", text)
        self.assertIn("let result: Result<i32, Error> = this.GetLimit();", text)
        self.assertIn("let result: Result<(), Error> = this.SetLimit(arg0);", text)

    def test_optional_default_and_variadic_arguments(self) -> None:
        text = self.small["Bindings/TestArgumentsBinding.rs"]
        # A variadic operation reads all the arguments of the call; the others as many as they have.
        self.assertIn(
            "generic_method::<D::TestArguments>(this, args, context, args.len(), |cx, this, args, rval| {", text
        )
        self.assertIn("for variadicArg in 1..argc {", text)
        self.assertIn("generic_method::<D::TestArguments>(this, args, context, 3, |cx, this, args, rval| {", text)
        self.assertIn("let arg0: Option<DOMString> = if args.get(0).is_undefined() {\n            None", text)
        self.assertIn("let arg1: i32 = if args.get(1).is_undefined() {\n            2", text)
        self.assertIn("ConversionBehavior::Clamp", text)
        self.assertIn("ConversionBehavior::EnforceRange", text)
        for name, length in (("fail", 1), ("sum", 1), ("greet", 0), ("scale", 1)):
            self.assertIn(f'name: "{name}",\n            length: {length},', text)

    def test_an_enum_converts_and_is_not_a_stub(self) -> None:
        text = self.small["Bindings/TestEnumsBinding.rs"]
        self.assertNotIn("boa_stub", text)
        self.assertIn("match find_enum_value(cx, value, pairs) {", text)
        self.assertIn("fn resolve<D: DomTypes>(", text)
        self.assertIn("            TestDirection::Auto\n", text)
        self.assertIn("getter: get_direction::<D>,\n                setter: Some(set_direction::<D>),", text)

    def test_no_stub_or_note_of_the_real_set_waits_for_issue_12(self) -> None:
        for path, text in generate_real_set("boa").items():
            with self.subTest(file=path):
                self.assertNotIn('"issue 12")', text)
                self.assertNotIn("(issue 12)", text)

    def test_a_member_that_returns_a_promise_rejects_in_place_of_throwing(self) -> None:
        text = self.small["Bindings/TestPromisesBinding.rs"]
        self.assertNotIn("boa_stub", text)
        self.assertNotIn("not yet written: entry points", text)
        # Every operation and the getter that return a promise go through the accessors that turn an exception,
        # and a wrong `this`, into a rejected promise; none through the ones that throw.
        for used in (0, 1):
            self.assertIn(
                f"generic_promise_method::<D::TestPromises>(this, args, context, {used}, |cx, this, args, rval| {{",
                text,
            )
        self.assertEqual(text.count("generic_promise_method::"), 3)
        self.assertIn("generic_promise_getter::<D::TestPromises>(this, args, context, |cx, this, rval| {", text)
        self.assertNotIn("generic_method::", text)
        self.assertNotIn("generic_getter::", text)
        # A `Promise<T>` argument is the embedder's promise, converted by its `StackRoot` (`Promise.resolve`).
        self.assertIn(
            "let arg0: <D::Promise as PromiseHelpers<D>>::StackRoot = "
            "match FromJSValConvertible::from_jsval(cx, args.get(0), ()) {",
            text,
        )
        # An error of a `[Throws]` member is given to the embedder, which leaves it pending to be the reason.
        self.assertIn("<D as DomHelpers<D>>::throw_dom_exception(cx, global, e);\n                return false;", text)
        # A member that does not return a promise still throws.
        other = self.small["Bindings/TestArgumentsBinding.rs"]
        self.assertNotIn("generic_promise_", other)

    def test_no_stub_or_note_of_the_real_set_waits_for_issue_18(self) -> None:
        for path, text in generate_real_set("boa").items():
            with self.subTest(file=path):
                self.assertNotIn('"issue 18")', text)
                self.assertNotIn("(issue 18)", text)

    def test_sequences_records_any_and_object_are_the_shared_text(self) -> None:
        text = self.small["Bindings/TestSequencesBinding.rs"]
        self.assertNotIn("boa_stub", text)
        self.assertNotIn("(issue 15)", text)
        # A sequence and a record are converted by the library's types, in and out.
        self.assertIn(
            "let arg0: Vec<DOMString> = match FromJSValConvertible::from_jsval(cx, args.get(0), "
            "StringificationBehavior::Default) {",
            text,
        )
        self.assertIn("let result: Vec<i32> = this.Sizes(arg0);", text)
        self.assertIn("let arg0: Record<DOMString, DOMString> = match FromJSValConvertible::from_jsval(", text)
        # `any` is the handle of the argument, and an `object` result is a rooted slot that the method fills:
        # the slot is what is converted, and not the `()` that the method returns.
        describe = text[text.index("fn describe<D: DomTypes>(") : text.index("fn echo<D: DomTypes>(")]
        self.assertIn("let arg0: HandleValue = args.get(0);", describe)
        self.assertIn("rooted!(&in(cx) let mut retval: *mut JSObject);", describe)
        self.assertIn("let result: () = this.Describe(arg0, retval.handle_mut());", describe)
        self.assertIn("(retval).to_jsval(cx, rval);", describe)
        self.assertNotIn("(result).to_jsval", describe)
        # A sequence of `any` or of `object` is bare pointers, rooted for the call; a sequence of `any` that is
        # returned is a rooted vector that the method fills.
        self.assertEqual(text.count("auto_root!(&in(cx) let arg0 = arg0);"), 2)
        self.assertIn("let arg0: Vec<JSVal> = match", text)
        self.assertIn("let arg0: Vec<*mut JSObject> = match", text)
        self.assertIn(
            "rooted_vec!(let mut retval);\n        let result: () = this.Echo(arg0, &mut retval);\n\n"
            "        (retval).to_jsval(cx, rval);",
            text,
        )
        # The attribute that is kept in a slot (`[Cached]`) is an ordinary one on Boa: the getter does not read the
        # slot (only an observable array does), so it is written (issue 13).
        self.assertIn("fn get_names<D: DomTypes>(", text)
        self.assertNotIn("(issue 13)", text)
        for name in ("sizes", "counts", "describe", "echo", "keep", "continue", "adopt", "gather", "names"):
            self.assertIn(f'name: "{name}",', text)

    def test_an_operation_named_with_a_keyword_of_rust_has_an_entry_point_that_is_not(self) -> None:
        text = self.small["Bindings/TestSequencesBinding.rs"]
        # The function is named as SpiderMonkey's is; the property keeps the name of the operation.
        self.assertIn("fn continue_<D: DomTypes>(", text)
        self.assertNotIn("fn continue<", text)
        self.assertIn(
            'name: "continue",\n            length: 0,\n'
            "            function: js::dom::interface::Function::Method(continue_::<D>),",
            text,
        )
        spidermonkey = generate_small_set("spidermonkey")["Bindings/TestSequencesBinding.rs"]
        self.assertIn('unsafe extern "C" fn continue_<D: DomTypes>', spidermonkey)
        # An optional `any` is the handle of the argument, and an `any` result a rooted slot.
        self.assertIn("rooted!(&in(cx) let mut retval: JSVal);", text)
        # `IDBCursor.continue` is the one of the 589 files; no entry point of them has a keyword for its name.
        import codegen

        entry = re.compile(r"^fn (\w+)<D: DomTypes>\(", re.MULTILINE)
        names = set()
        for path, real in generate_real_set("boa").items():
            if path.startswith("Bindings/"):
                names.update(entry.findall(real))
        self.assertGreater(len(names), 1000)
        self.assertIn("continue_", names)
        self.assertEqual(set(), names & codegen.RUST_KEYWORDS)

    def test_a_row_of_dom_objects_is_read_as_boa_holds_it(self) -> None:
        text = self.small["Bindings/TestSequencesBinding.rs"]
        adopt = text[text.index("fn adopt<D: DomTypes>(") : text.index("fn gather<D: DomTypes>(")]
        # A variadic argument of an interface type: a rooted vector of handles. The pointer that the conversion
        # gives is read in a marked block (the entry point is not an `unsafe fn` on Boa), and the row of
        # references is borrowed from what `as_ref_slice` returns.
        self.assertIn("rooted_vec!(let mut arg0);", adopt)
        self.assertIn("match native_from_handlevalue(cx, args.get(variadicArg)) {", adopt)
        self.assertIn("arg0.push(Dom::from_ref(unsafe { &*slot }));", adopt)
        self.assertIn("let result: u32 = this.Adopt(&arg0.as_ref_slice());", adopt)
        spidermonkey = generate_small_set("spidermonkey")["Bindings/TestSequencesBinding.rs"]
        self.assertIn("arg0.push(Dom::from_ref(&*slot));", spidermonkey)
        self.assertIn("this.Adopt(arg0.as_ref_slice());", spidermonkey)
        # A sequence of an interface type is a vector of roots, which the method takes as it is.
        self.assertIn("let arg0: Vec<DomRoot<D::Node>> = match FromJSValConvertible::from_jsval(", text)
        self.assertIn("let result: u32 = this.Gather(arg0);", text)

    def test_the_conversions_of_a_union_are_the_shared_text(self) -> None:
        boa = self.small["GenericUnionTypes.rs"]
        spidermonkey = generate_small_set("spidermonkey")["GenericUnionTypes.rs"]
        self.assertNotIn("boa_stub", boa)
        # One union for each rule of the conversion (`TestUnionRules.webidl`), and the two with an interface.
        for name in (
            "LongSequenceOrString",
            "StringSequenceOrStringStringRecord",
            "TestUnionOptionsOrLong",
            "StringLongRecordOrString",
            "ObjectOrString",
            "BooleanOrStringOrDouble",
            "LongOrBoolean",
            "LongSequenceOrBoolean",
            "StringStringOrLongRecordOrBoolean",
            "NodeOrString<D: DomTypes>",
            "StringOrNode<D: DomTypes>",
            "TestCallbackOrString<D: DomTypes>",
        ):
            self.assertIn(f"pub enum {name} {{", boa)
        # Every conversion is SpiderMonkey's text: what differs between the files is not in them.
        pattern = re.compile(r"^impl(?:<D: DomTypes>)? (?:\w+ for )?\w+(?:<D>)? \{\n.*?^\}\n", re.MULTILINE | re.DOTALL)
        conversions = pattern.findall(boa)
        self.assertEqual(len(conversions), 3 * 16)
        self.assertEqual(conversions, pattern.findall(spidermonkey))
        # The order of the standard: the members that take an object, inside one test of the value.
        both = boa[boa.index("impl FromJSValConvertible for StringSequenceOrStringStringRecord {") :]
        both = both[: both.index("impl StringSequenceOrStringStringRecord {")]
        self.assertEqual(both.count("if value.get().is_object() {"), 1)
        self.assertLess(both.index("TryConvertToStringSequence"), both.index("TryConvertToStringStringRecord"))
        # An interface is asked first, by its prototype id, and a value that is not one falls to the string.
        node = boa[boa.index("impl<D: DomTypes> StringOrNode<D> {") :]
        self.assertIn("Ok(Some(match root_from_handlevalue(cx, value) {", node[: node.index("\n}\n")])

    def test_a_union_function_is_stubbed_only_if_it_names_what_is_missing(self) -> None:
        text = (
            "fn to_jsval(&self) { done(); }\n"
            "unsafe fn TryConvertToArrayBuffer(cx: &mut JSContext) { typedarray::HeapArrayBuffer::from(1); }\n"
            "unsafe fn TryConvertToString(cx: &mut JSContext) { done(); }\n"
        )
        stubbed = stub_conversions(text, "union", "X", frozenset())
        # Since issue 19 a buffer source is `js::typedarray`'s: the conversion of it is the shared text, and so is
        # `to_jsval` of a union that has one.
        self.assertIn(
            "unsafe fn TryConvertToArrayBuffer(cx: &mut JSContext) { typedarray::HeapArrayBuffer::from(1); }", stubbed
        )
        self.assertIn("fn to_jsval(&self) { done(); }", stubbed)
        self.assertIn("unsafe fn TryConvertToString(cx: &mut JSContext) { done(); }", stubbed)
        # A missing name leaves the label of the kind.
        other = stub_conversions(text, "union", "X", frozenset({"typedarray"}))
        self.assertIn('"union X: TryConvertToArrayBuffer", "issue 15")', other)

    def test_no_stub_note_or_marker_waits_for_issue_15(self) -> None:
        for path, text in generate_real_set("boa").items():
            with self.subTest(file=path):
                self.assertNotIn('"issue 15")', text)
                self.assertNotIn("(issue 15)", text)
        printed = run_stub_count({}, SCRIPT_BINDINGS)
        self.assertNotIn("issue 15", printed)

    def test_no_stub_note_or_marker_waits_for_issue_19(self) -> None:
        # Since issue 19 the buffer sources are `js::typedarray`'s: no conversion of one is a stub, no member that
        # takes or gives one is a note, and `buffer_source.rs` is in the build.
        for path, text in generate_real_set("boa").items():
            with self.subTest(file=path):
                self.assertNotIn('"issue 19")', text)
                self.assertNotIn("(issue 19)", text)
        printed = run_stub_count({}, SCRIPT_BINDINGS)
        self.assertNotIn("issue 19", printed)

    def test_no_stub_note_or_marker_waits_for_issue_17(self) -> None:
        # Since issue 17 the callbacks are the shared text, called through `call_setup` and the stand-in's `Call`:
        # no conversion of one is a stub, no member that takes, gives or holds one is a note, and `callback.rs`,
        # `settings_stack.rs` and `realms.rs` are in the build with nothing left out.
        for path, text in generate_real_set("boa").items():
            with self.subTest(file=path):
                self.assertNotIn('"issue 17")', text)
                self.assertNotIn("(issue 17)", text)
        printed = run_stub_count({}, SCRIPT_BINDINGS)
        self.assertNotIn("issue 17", printed)

    def test_a_callback_is_the_text_that_spidermonkey_has(self) -> None:
        boa, spidermonkey = generate_small_set("boa"), generate_small_set("spidermonkey")
        for name in ("TestCallbacks", "TestObserver", "TestListener"):
            file = f"Bindings/{name}Binding.rs"
            self.assertNotIn("boa_stub", boa[file])
            # From the first line of the callback's type to the end of its `ToJSValConvertible`, which is the text
            # that both back ends write for it (`CGCallbackFunction` and `CGCallbackInterface`).
            callback = "TestCallback" if name == "TestCallbacks" else name
            at = boa[file].index(f"pub struct {callback}<D: DomTypes> {{")
            begin = boa[file].rindex("#[derive(JSTraceable", 0, at)
            end = boa[file].find("\npub use self::", at)
            shared = boa[file][begin : end if end >= 0 else len(boa[file])]
            self.assertIn(f"pub struct {callback}<D: DomTypes> {{", shared)
            self.assertIn(shared, spidermonkey[file])
        # The call is `Call` of the stand-in, with the arguments in a rooted vector of values, which handles of the
        # vector write (`handle_mut_at`): `RootedGuard::<Vec<JSVal>>` is the stand-in's.
        callbacks = boa["Bindings/TestCallbacksBinding.rs"]
        self.assertIn("rooted!(&in(cx) let mut argv = vec![]);", callbacks)
        self.assertIn("(message).to_jsval(cx, argv.handle_mut_at(0));", callbacks)
        self.assertIn("elements_: std::ops::Deref::deref(&argv).as_ptr()", callbacks)
        # `[LegacyTreatNonObjectAsNull]`: an object that cannot be called is not called, and is not an error.
        self.assertIn("let ok = !IsCallable(self.callback()) || Call(", callbacks)
        # A callback interface with one operation can be called itself; one with several is asked for each by name.
        self.assertIn("let isCallable = IsCallable(self.callback());", boa["Bindings/TestObserverBinding.rs"])
        listener = boa["Bindings/TestListenerBinding.rs"]
        self.assertNotIn("isCallable", listener)
        # An argument that is a sequence is a new array, written by its handle into the vector that holds it.
        self.assertIn("(items).to_jsval(cx, argv.handle_mut_at(0));", listener)
        self.assertIn('self.parent.get_callable_property(cx, c"start")?', listener)
        self.assertIn('self.parent.get_callable_property(cx, c"finish")?', listener)

    def test_a_callback_interface_as_an_argument_is_made_in_an_unsafe_block_and_must_be_an_object(self) -> None:
        guard = BoaPerSignatureCall.guard_callback_interfaces
        # A callback interface that is not nullable has no check of the value in SpiderMonkey's text, and the
        # entry point is not `unsafe`: the Boa text has both.
        text = "        let arg0: RootedCallback<X<D>> = crate::X::new(cx, args.get(0).get().to_object());\n"
        self.assertEqual(
            "        let arg0: RootedCallback<X<D>> = if args.get(0).get().is_object() {\n"
            "            unsafe { crate::X::new(cx, args.get(0).get().to_object()) }\n"
            "        } else {\n"
            '            throw_type_error(cx, c"Value is not an object.");\n'
            "            return false;\n"
            "        };\n",
            guard(text),
        )
        # One that is nullable has the check, and only needs the block.
        nullable = "Some(crate::X::new(cx, args.get(1).get().to_object()))"
        self.assertEqual("Some(unsafe { crate::X::new(cx, args.get(1).get().to_object()) })", guard(nullable))
        # A callback function's `new` is in its block already, and is not put in a second.
        function = "unsafe { X::<D>::new(cx, args.get(0).get().to_object()) }"
        self.assertEqual(function, guard(function))
        done = guard(text)
        self.assertEqual(done, guard(done))
        observer = generate_small_set("boa")["Bindings/TestCallbacksBinding.rs"]
        self.assertNotIn("TestObserver::new(cx, args.get(0).get().to_object());", observer)
        self.assertIn("unsafe { crate::codegen::GenericBindings::TestObserverBinding::TestObserver::new(", observer)
        # SpiderMonkey's text is as it was.
        spidermonkey = generate_small_set("spidermonkey")["Bindings/TestCallbacksBinding.rs"]
        self.assertIn("TestObserver::new(cx, HandleValue::from_raw(args.get(0)).get().to_object());", spidermonkey)

    def test_a_dictionary_and_a_union_with_a_callback_are_written(self) -> None:
        callbacks = generate_small_set("boa")["Bindings/TestCallbacksBinding.rs"]
        # A callback function and a callback interface are both traced by the dictionary (it is a heap value), and
        # the `new` of an interface is in an `unsafe` block.
        self.assertIn("pub onDone: Option<TracedCallback<TestCallback<D>>>,", callbacks)
        self.assertIn("pub observer: Option<Option<TracedCallback<", callbacks)
        self.assertIn(
            "Some(unsafe { crate::codegen::GenericBindings::TestObserverBinding::TestObserver::new(", callbacks
        )
        self.assertIn("value.map(|val| val.map(|val| val.to_traced()))", callbacks)
        self.assertNotIn("boa_stub", callbacks)
        unions = generate_small_set("boa")["GenericUnionTypes.rs"]
        self.assertIn("pub enum TestCallbackOrString<D: DomTypes> {", unions)
        self.assertIn("if unsafe { IsCallable(value.get().to_object()) } {", unions)
        self.assertNotIn('boa_stub!("union TestCallbackOrString', unions)

    def test_the_entry_points_of_the_buffer_sources_are_written(self) -> None:
        boa = generate_small_set("boa")["Bindings/TestBuffersBinding.rs"]
        for name in ("take", "fill", "bytes", "get_samples"):
            self.assertIn(f"fn {name}<D: DomTypes>(", boa)
        # An argument is made by `typedarray::X::from` and rooted for the call, as SpiderMonkey's text has it.
        self.assertIn("typedarray::ArrayBuffer::from(args.get(0).get().to_object())", boa)
        self.assertIn("typedarray::ArrayBufferView::from(args.get(0).get().to_object())", boa)
        self.assertIn("auto_root!(&in(cx) let arg0 = arg0);", boa)
        # A result is a rooted box of the heap type.
        self.assertIn("let result: RootedTraceableBox<HeapArrayBuffer> = this.Take(cx, arg0);", boa)
        spidermonkey = generate_small_set("spidermonkey")["Bindings/TestBuffersBinding.rs"]
        self.assertIn(
            "typedarray::ArrayBuffer::from(HandleValue::from_raw(args.get(0)).get().to_object())", spidermonkey
        )

    def test_a_union_with_a_buffer_source_has_its_conversions(self) -> None:
        unions = generate_small_set("boa")["GenericUnionTypes.rs"]
        self.assertIn("pub enum ArrayBufferViewOrArrayBuffer", unions)
        self.assertNotIn('boa_stub!("union ArrayBufferViewOrArrayBuffer', unions)
        for name in ("TryConvertToArrayBufferView", "TryConvertToArrayBuffer"):
            self.assertIn(f"unsafe fn {name}(", unions)

    def test_the_class_of_a_call_is_put_back_after_an_overload_is_written(self) -> None:
        import codegen
        from boa import BoaMethodCall, BoaPerSignatureCall

        original = codegen.CGPerSignatureCall
        seen = []

        def failing(*_: object) -> None:
            seen.append(codegen.CGPerSignatureCall)
            raise RuntimeError("the generator failed")

        with mock.patch.object(codegen.CGMethodCall, "__init__", failing), self.assertRaises(RuntimeError):
            BoaMethodCall("Send", None, None)  # ty: ignore[invalid-argument-type]
        # The Boa class while the call is made, and SpiderMonkey's again after it, even when it fails.
        self.assertEqual([BoaPerSignatureCall], seen)
        self.assertIs(original, codegen.CGPerSignatureCall)


class UnforgeableTests(unittest.TestCase):
    """What the Boa back end writes for `[LegacyUnforgeable]` members (issue 16): a table of them for each
    interface of ordinary objects, the holder that is made from it with the interface's other objects, and the notes
    for the interfaces whose members go somewhere else."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.small = generate_small_set("boa")
        cls.real = generate_real_set("boa")

    @staticmethod
    def unforgeable_table(text: str) -> list[str] | None:
        """The names in `UNFORGEABLE_MEMBERS`, in order, or None if the file has no such table."""
        match = re.search(r"pub const UNFORGEABLE_MEMBERS: .*? = &\[\n(.*?)\n    \];", text, re.DOTALL)
        return re.findall(r'name: "(\w+)"', match.group(1)) if match else None

    def test_the_member_is_in_the_table_of_the_holder_and_not_in_the_prototype(self) -> None:
        text = self.small["Bindings/EventBinding.rs"]
        self.assertEqual(["isTrusted"], self.unforgeable_table(text))
        members = re.search(r"pub const MEMBERS: .*? = &\[\n(.*?)\n    \];", text, re.DOTALL)
        assert members is not None
        self.assertEqual(["type"], re.findall(r'name: "(\w+)"', members.group(1)))
        # Not configurable and not writable, enumerable: the attributes of `JSPROP_PERMANENT | JSPROP_ENUMERATE`.
        self.assertIn(
            'name: "isTrusted",\n            length: 0,\n            function: js::dom::interface::Function::Accessor {\n'
            "                getter: get_isTrusted::<D>,\n                setter: None,\n            },\n"
            "            attributes: js::dom::interface::Attributes::UNFORGEABLE_ATTRIBUTE,",
            text,
        )
        self.assertIn("generic_getter::<D::Event>(this, args, context, |cx, this, rval| {", text)
        self.assertIn("let result: bool = this.IsTrusted();", text)

    def test_a_descendant_has_the_member_with_an_entry_point_and_a_holder_of_its_own(self) -> None:
        text = self.small["Bindings/UIEventBinding.rs"]
        self.assertEqual(["isTrusted"], self.unforgeable_table(text))
        # The getter is the descendant's: it unwraps `this` as a `UIEvent`, as SpiderMonkey's does.
        self.assertIn("generic_getter::<D::UIEvent>(this, args, context, |cx, this, rval| {", text)
        self.assertIn(
            "create_unforgeable_holder(\n        cx,\n        global,\n        PrototypeList::ID::UIEvent,", text
        )
        self.assertNotIn("PrototypeList::ID::Event,\n        BindingTables", text)

    def test_the_attributes_come_first_then_the_operations_each_with_its_own_conditions(self) -> None:
        text = self.small["Bindings/TestUnforgeableBinding.rs"]
        self.assertEqual(["id", "label", "hidden", "describe"], self.unforgeable_table(text))
        # An attribute that is not read only has its setter in the holder too.
        self.assertIn("getter: get_label::<D>,\n                setter: Some(set_label::<D>),", text)
        # An operation is not writable and not configurable.
        self.assertIn(
            "function: js::dom::interface::Function::Method(describe::<D>),\n"
            "            attributes: js::dom::interface::Attributes::UNFORGEABLE_OPERATION,",
            text,
        )
        # A condition of a member decides whether the holder has it.
        self.assertIn('Condition::Pref("dom_testbinding_enabled")', text)
        self.assertIn("condition: Some(condition_0::<D>),", text)
        # A member that is not unforgeable stays on the prototype object.
        members = re.search(r"pub const MEMBERS: .*? = &\[\n(.*?)\n    \];", text, re.DOTALL)
        assert members is not None
        self.assertEqual(["ordinary"], re.findall(r'name: "(\w+)"', members.group(1)))
        self.assertNotIn("not yet written", text)

    def test_the_holder_is_made_after_the_objects_of_the_interface(self) -> None:
        text = self.small["Bindings/TestUnforgeableBinding.rs"]
        self.assertEqual(1, text.count("create_unforgeable_holder("))
        self.assertLess(text.index("    create_interface("), text.index("    create_unforgeable_holder("))
        self.assertIn("BindingTables::<D>::UNFORGEABLE_MEMBERS,", text)

    def test_an_interface_that_has_none_has_no_table_and_no_holder(self) -> None:
        for name in ("Node", "TestArguments", "EventTarget"):
            with self.subTest(interface=name):
                text = self.small[f"Bindings/{name}Binding.rs"]
                self.assertNotIn("UNFORGEABLE_MEMBERS", text)
                self.assertNotIn("create_unforgeable_holder(", text)

    def test_no_stub_or_note_of_the_real_set_waits_for_issue_16(self) -> None:
        for path, text in self.real.items():
            with self.subTest(file=path):
                self.assertNotIn('"issue 16")', text)
                self.assertNotIn("(issue 16)", text)

    def test_every_interface_of_ordinary_objects_has_its_holder_and_the_rest_say_where_they_wait(self) -> None:
        holders = {
            path
            for path, text in self.real.items()
            if path.startswith("Bindings/") and "create_unforgeable_holder(" in text
        }
        # The 61 descendants of `Event` and the ones of other interfaces that have no later feature in the way.
        self.assertGreaterEqual(len(holders), 60)
        for name in ("Event", "MouseEvent", "KeyboardEvent", "CustomEvent", "FontFaceSet"):
            with self.subTest(interface=name):
                self.assertIn(f"Bindings/{name}Binding.rs", holders)
        # A file that has the call has the table that it is given, with the entry points of its members.
        for path in holders:
            with self.subTest(file=path):
                names = self.unforgeable_table(self.real[path])
                self.assertTrue(names)
        # A global has its own `Wrap` and no holder; a proxy's go to its expando object.
        for name in ("Window", "DissimilarOriginWindow"):
            with self.subTest(interface=name):
                self.assertNotIn("create_unforgeable_holder(", self.real[f"Bindings/{name}Binding.rs"])
        # `Document` and its two descendants have the holder, now that the forwarding setter of `location` is
        # written (issue 13); its `open` that gives a window is written (issue 1243).
        for name in ("Document", "HTMLDocument", "XMLDocument"):
            with self.subTest(interface=name):
                text = self.real[f"Bindings/{name}Binding.rs"]
                self.assertIn("create_unforgeable_holder(", text)
                self.assertNotIn("// boa: not yet written: unforgeable members", text)
                self.assertIn('js::dom::interface::forward_put(cx, this, "location", "href", args.get(0))', text)
                self.assertNotIn("(issue 13)", text)


class ProxyTests(unittest.TestCase):
    """What the Boa back end writes for indexed and named properties (issue 20, decision D6): for each such
    interface the operations as functions over the interface's own, the table that `js::dom::proxy` reads, and the
    call that gives it to the realm in `CreateInterfaceObjects`."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.small = generate_small_set("boa")
        cls.real = generate_real_set("boa")

    @staticmethod
    def table(text: str) -> dict[str, str]:
        """The fields of the table, by name."""
        name = "PROXY: &'static js::dom::proxy::ProxyOperations"
        match = re.search(rf"pub const {name} = &js::dom::proxy::\w+ \{{\n(.*?)\n    \}};", text, re.DOTALL)
        assert match is not None, name
        return dict(re.findall(r"            (\w+): (.*),", match.group(1)))

    def test_an_indexed_getter_and_setter_and_the_length_are_functions_of_the_interface(self) -> None:
        text = self.small["Bindings/TestIndexedBinding.rs"]
        fields = self.table(text)
        self.assertEqual("Some(proxy_indexed_getter::<D>)", fields["indexed_getter"])
        self.assertEqual("Some(proxy_indexed_setter::<D>)", fields["indexed_setter"])
        self.assertEqual("Some(proxy_length::<D>)", fields["length"])
        for field in ("named_getter", "named_setter", "named_deleter", "supported_names"):
            self.assertEqual("None", fields[field], field)
        self.assertEqual("false", fields["unenumerable_named_properties"])
        self.assertEqual("false", fields["override_builtins"])
        # The call and the conversion are the ones that SpiderMonkey's traps have, less the engine's.
        self.assertIn("generic_proxy_getter::<D::TestIndexed>(context, target, |cx, this, mut rval, found| {", text)
        self.assertIn("let result: Option<DOMString> = this.IndexedGetter(index);", text)
        # A found value is reported as found, and a missing one leaves `found` false.
        self.assertIn("if let Some(result) = result {", text)
        self.assertIn("*found = true;", text)
        self.assertIn("generic_proxy_setter::<D::TestIndexed>(context, target, value, |cx, this, value_in| {", text)
        self.assertIn("rooted!(&in(cx) let value = value_in.get());", text)
        self.assertIn("let result: () = this.IndexedSetter(index, value);", text)
        self.assertIn("generic_proxy_length::<D::TestIndexed>(context, target, |cx, this| this.Length())", text)

    def test_a_named_getter_setter_and_deleter_read_the_name_as_a_string_of_the_domstring_type(self) -> None:
        text = self.small["Bindings/TestNamedBinding.rs"]
        fields = self.table(text)
        for field in ("named_getter", "named_setter", "named_deleter", "supported_names"):
            self.assertNotEqual("None", fields[field], field)
        for field in ("indexed_getter", "indexed_setter", "length"):
            self.assertEqual("None", fields[field], field)
        self.assertEqual("false", fields["unenumerable_named_properties"])
        self.assertEqual("false", fields["override_builtins"])
        self.assertIn("let name = DOMString::from(name.to_std_string_lossy());", text)
        self.assertIn("let result: Option<DOMString> = this.NamedGetter(name);", text)
        self.assertIn("let result: () = this.NamedSetter(name, value);", text)
        self.assertIn("let result: () = this.NamedDeleter(name);", text)
        self.assertIn("generic_proxy_deleter::<D::TestNamed>(context, target, |cx, this| {", text)
        self.assertIn("generic_proxy_names::<D::TestNamed>(context, target, |cx, this| {", text)
        self.assertIn("this.SupportedPropertyNames(cx.no_gc())", text)
        # What is SpiderMonkey's does not come with the call.
        for engine in ("UnwrapProxy", "jsid_to_string", "desc.value_", "RawHandleId", "opresult"):
            self.assertNotIn(engine, text)

    def test_override_built_ins_is_a_field_of_the_table_and_an_index_is_not_a_name(self) -> None:
        text = self.small["Bindings/TestOverrideBinding.rs"]
        fields = self.table(text)
        self.assertEqual("true", fields["override_builtins"])
        self.assertEqual("true", fields["unenumerable_named_properties"])
        self.assertNotEqual("None", fields["indexed_getter"])
        self.assertNotEqual("None", fields["named_getter"])
        # Two operations without identifiers: both are `getter`s, one for each kind of key.
        self.assertIn("this.IndexedGetter(index)", text)
        self.assertIn("this.NamedGetter(name)", text)

    def test_the_table_is_all_that_the_library_is_given(self) -> None:
        for name in ("TestIndexed", "TestNamed", "TestOverride", "DOMTokenList", "Storage"):
            text = self.small[f"Bindings/{name}Binding.rs"]
            with self.subTest(file=name):
                self.assertEqual(9, len(self.table(text)))
                # The internal methods are the library's own: no function for each of them (issue #1998).
                self.assertNotIn("TRAPS", text)
                self.assertNotIn("args, context, BindingTables", text)

    def test_the_handler_is_made_after_the_objects_of_the_interface(self) -> None:
        text = self.small["Bindings/StorageBinding.rs"]
        self.assertEqual(1, text.count("create_proxy_handler("))
        self.assertLess(text.index("    create_interface("), text.index("    create_proxy_handler("))
        self.assertIn(
            "create_proxy_handler(\n        cx,\n        PrototypeList::ID::Storage,\n        BindingTables::<D>::PROXY,\n",
            text,
        )

    def test_an_interface_that_is_not_a_proxy_has_none_of_it(self) -> None:
        for name in ("Event", "Node", "TestArguments", "TestUnforgeable"):
            with self.subTest(interface=name):
                text = self.small[f"Bindings/{name}Binding.rs"]
                for part in ("PROXY", "create_proxy_handler", "proxy_get", "generic_proxy"):
                    self.assertNotIn(part, text)

    def test_every_proxy_of_the_real_set_has_its_table_and_location_is_not_one_of_them(self) -> None:
        proxies = {
            path.split("/")[1][: -len("Binding.rs")]
            for path, text in self.real.items()
            if path.startswith("Bindings/") and "pub const PROXY:" in text
        }
        # 32 interfaces that declare indexed or named operations and 5 that inherit them (the real set has 38
        # descriptors that are proxies; `Location` is the cross-origin one).
        self.assertEqual(37, len(proxies))
        for name in (
            "SourceBufferList",
            "NodeList",
            "HTMLCollection",
            "DOMTokenList",
            "Storage",
            "Document",
            "HTMLDocument",
            "CSSStyleProperties",
        ):
            self.assertIn(name, proxies)
        self.assertNotIn("Location", proxies)
        for name in proxies:
            with self.subTest(interface=name):
                self.assertNotIn("proxy handler", self.real[f"Bindings/{name}Binding.rs"])

    def test_no_note_waits_for_issue_20_any_more(self) -> None:
        for path, text in self.real.items():
            with self.subTest(file=path):
                self.assertNotIn("proxy handler (issue 20)", text)
                self.assertNotIn("registration of proxy handlers", text)
                self.assertNotIn("unforgeable members (issue 20)", text)
                self.assertNotIn("observable arrays", text)
                for line in text.splitlines():
                    self.assertFalse("not yet written" in line and "(issue 20)" in line, line)

    def test_the_registration_of_handlers_is_a_function_that_does_nothing_and_says_why(self) -> None:
        text = self.real["RegisterBindings.rs"]
        self.assertIn("pub fn RegisterProxyHandlers<D: DomTypes>() {}", text)
        self.assertIn("each interface that has indexed or named properties makes its", text)


class ObservableArrayTests(unittest.TestCase):
    """What the Boa back end writes for an attribute of an observable array type (issue 20, decision D6): the
    getter and the setter over the library's, the two algorithms of the attribute as functions over the
    interface's own `OnSet…` and `OnDelete…`, and the table that `js::dom::observable_array` reads."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.small = generate_small_set("boa")
        cls.real = generate_real_set("boa")
        cls.text = cls.small["Bindings/TestObservableArrayBinding.rs"]

    def function(self, name: str, text: str | None = None) -> str:
        """The text of the function `name`, up to the blank line that ends it."""
        text = self.text if text is None else text
        match = re.search(rf"^fn {name}<D: DomTypes>\(.*?\n}}\n", text, re.DOTALL | re.MULTILINE)
        assert match is not None, name
        return match.group(0)

    def test_the_getter_is_the_arrays_of_the_library_and_the_setter_converts_the_sequence(self) -> None:
        getter = self.function("get_names")
        self.assertIn("crate::observablearray::generic_observable_getter::<D::TestObservableArray>(", getter)
        self.assertIn("BindingTables::<D>::OBSERVABLE_NAMES,", getter)
        # What SpiderMonkey's getter does with a reserved slot is not here.
        for engine in ("get_or_create_proxy_object", "ObjectValue(proxy", "JS_GetReservedSlot", "args.rval()"):
            self.assertNotIn(engine, getter)
        setter = self.function("set_names")
        self.assertIn("crate::observablearray::generic_observable_setter::<D::TestObservableArray>(", setter)
        # The argument is converted as a sequence of the item type, and each item becomes the value that script sees.
        self.assertIn("let arg0: Vec<DOMString> = match FromJSValConvertible::from_jsval(", setter)
        self.assertIn("values.push(js::dom::interface::value_of(val.handle()));", setter)
        for engine in ("JS_SetElement", "set_length", "get_or_create_proxy_object"):
            self.assertNotIn(engine, setter)

    def test_an_item_of_an_interface_type_is_converted_as_an_argument_of_that_type_is(self) -> None:
        setter = self.function("set_targets")
        self.assertIn("let arg0: Vec<DomRoot<D::EventTarget>> = match FromJSValConvertible::from_jsval(", setter)
        steps = self.function("observable_targets_set")
        self.assertIn("root_from_handlevalue(cx, value)", steps)
        self.assertIn("Element in ObservableArray backing list does not implement interface EventTarget.", steps)

    def test_the_set_steps_convert_then_delete_the_old_item_then_set_and_return_what_the_list_holds(self) -> None:
        steps = self.function("observable_names_set")
        self.assertIn("crate::observablearray::generic_observable_set::<D::TestObservableArray>(", steps)
        convert = steps.index("let decl: DOMString = match FromJSValConvertible::from_jsval(")
        delete = steps.index("observable_names_delete_steps::<D>(cx, this, old, index)")
        stored = steps.index("decl.to_jsval(cx, stored.reborrow());")
        call = steps.index("this.OnSetNames(cx, decl, index)")
        self.assertLess(convert, delete)
        self.assertLess(delete, stored)
        self.assertLess(stored, call)
        # An error of the step is the exception that the interface gives, and the call is false.
        self.assertIn("<D as DomHelpers<D>>::throw_dom_exception(cx, global, e);", steps)

    def test_the_delete_steps_convert_the_item_that_the_list_holds_and_cannot_meet_one_that_does_not_convert(
        self,
    ) -> None:
        steps = self.function("observable_names_delete_steps")
        self.assertIn("this.OnDeleteNames(cx, decl, index)", steps)
        self.assertIn('debug_assert!(false, "ObservableArray backing list element had the wrong type");', steps)
        entry = self.function("observable_names_delete")
        self.assertIn("generic_observable_delete::<D::TestObservableArray>(", entry)
        self.assertIn("observable_names_delete_steps::<D>(cx, this, value, index)", entry)

    def test_the_table_names_the_interface_and_the_position_of_each_attribute(self) -> None:
        table = re.findall(
            r"pub const (OBSERVABLE_\w+): &'static js::dom::observable_array::ObservableArrayOperations =\n"
            r"        &js::dom::observable_array::ObservableArrayOperations \{\n"
            r"            prototype_id: PrototypeList::ID::(\w+) as u16,\n"
            r"            index: (\d+),\n"
            r"            on_set: (\w+)::<D>,\n"
            r"            on_delete: (\w+)::<D>,\n",
            self.text,
        )
        self.assertEqual(
            [
                ("OBSERVABLE_NAMES", "TestObservableArray", "0", "observable_names_set", "observable_names_delete"),
                (
                    "OBSERVABLE_TARGETS",
                    "TestObservableArray",
                    "1",
                    "observable_targets_set",
                    "observable_targets_delete",
                ),
            ],
            table,
        )
        # The attributes are in the table of members like any other, with their entry points.
        self.assertIn("getter: get_names::<D>,\n                setter: Some(set_names::<D>),", self.text)

    def test_an_interface_without_observable_arrays_has_none_of_it(self) -> None:
        for name in ("Event", "Node", "TestIndexed", "TestSequences"):
            with self.subTest(interface=name):
                text = self.small[f"Bindings/{name}Binding.rs"]
                for part in ("OBSERVABLE", "observablearray", "observable_array"):
                    self.assertNotIn(part, text)

    def test_adopted_style_sheets_of_the_real_set_is_written_for_document_and_shadow_root(self) -> None:
        for name in ("Document", "ShadowRoot"):
            with self.subTest(interface=name):
                text = self.real[f"Bindings/{name}Binding.rs"]
                self.assertIn("fn get_adoptedStyleSheets<D: DomTypes>(", text)
                self.assertIn("BindingTables::<D>::OBSERVABLE_ADOPTED_STYLE_SHEETS", text)
                self.assertIn(f"prototype_id: PrototypeList::ID::{name} as u16,", text)
                self.assertIn("this.OnSetAdoptedStyleSheets(cx, decl, index)", text)
                self.assertIn("this.OnDeleteAdoptedStyleSheets(cx, decl, index)", text)
                self.assertIn('name: "adoptedStyleSheets",', text)
                self.assertNotIn("observable arrays", text)
        # No other file of the 589 has an observable array.
        self.assertEqual(
            {"Document", "ShadowRoot"},
            {
                path.split("/")[1][: -len("Binding.rs")]
                for path, text in self.real.items()
                if path.startswith("Bindings/") and "ObservableArrayOperations" in text
            },
        )


def unbalanced(text: str) -> str | None:
    """Where the brackets of Rust text do not pair, or None. Strings, raw strings, characters and comments are
    skipped (a lifetime is not a character). It is what a missing newline before a closing brace, after a comment
    that has no end but the line, looks like to the compiler: `} // mod X} // mod Y`."""
    pairs = {")": "(", "]": "[", "}": "{"}
    stack: list[tuple[str, int]] = []
    line = 1
    i, size = 0, len(text)
    while i < size:
        char = text[i]
        if char == "\n":
            line += 1
        elif text.startswith("//", i):
            end = text.find("\n", i)
            i = size if end < 0 else end
            continue
        elif text.startswith("/*", i):
            end = text.find("*/", i + 2)
            line += text.count("\n", i, end if end >= 0 else size)
            i = size if end < 0 else end + 2
            continue
        elif match := re.match(r'r(#*)"', text[i:]):
            if i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_"):
                closing = '"' + match.group(1)
                end = text.find(closing, i + len(match.group(0)))
                line += text.count("\n", i, end if end >= 0 else size)
                i = size if end < 0 else end + len(closing)
                continue
        if char == '"':
            j = i + 1
            while j < size and text[j] != '"':
                if text[j] == "\\":
                    j += 1
                if text[j] == "\n":
                    line += 1
                j += 1
            i = j + 1
            continue
        if char == "'":
            quoted = re.match(r"'(\\.[^']*|[^\\'])'", text[i:])
            i += len(quoted.group(0)) if quoted else 1
            continue
        if char in "([{":
            stack.append((char, line))
        elif char in ")]}":
            if not stack or stack[-1][0] != pairs[char]:
                return f"{char} at line {line} has no opening bracket"
            stack.pop()
        i += 1
    return f"{stack[-1][0]} of line {stack[-1][1]} is not closed" if stack else None


class SmallMemberTests(unittest.TestCase):
    """What the Boa back end writes for the small members (issue 13): `[PutForwards]`, `[Replaceable]`,
    `[LegacyLenientSetter]`, `[LegacyLenientThis]`, stringifiers, the default `toJSON`, `[Unscopable]`,
    `[LegacyWindowAlias]`, `[LegacyNoInterfaceObject]` and static members, with `[Serializable]` and
    `[Transferable]`, which need nothing."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.small = generate_small_set("boa")
        cls.real = generate_real_set("boa")

    @staticmethod
    def table(text: str, name: str) -> list[str]:
        """The names in the table `name` (`MEMBERS`, `STATIC_MEMBERS`), in order."""
        match = re.search(rf"pub const {name}: .*? = &\[\n(.*?)\n    \];", text, re.DOTALL)
        assert match is not None, name
        return re.findall(r'name: "(\w+)"', match.group(1))

    def test_a_forwarding_setter_reads_the_attribute_and_sets_the_one_it_names(self) -> None:
        text = self.small["Bindings/TestAttributeExtrasBinding.rs"]
        self.assertIn('js::dom::interface::forward_put(cx, this, "child", "nodeValue", args.get(0))', text)
        self.assertIn('js::dom::interface::forward_put(cx, this, "target", "value", args.get(0))', text)
        # A forwarding attribute that is nullable is written the same way: the check that what it holds is an
        # object is `forward_put`'s, so the getter may answer null.
        self.assertIn('js::dom::interface::forward_put(cx, this, "maybe", "value", args.get(0))', text)
        self.assertIn("setter: Some(set_maybe::<D>),", text)
        self.assertIn("let result: Option<DomRoot<D::TestForward>> = this.GetMaybe();", text)
        # The setter is in the table, so a read only attribute has one.
        self.assertIn("setter: Some(set_child::<D>),", text)
        self.assertIn("setter: Some(set_target::<D>),", text)
        # A forwarding setter does not convert its argument: the attribute that it forwards to does.
        self.assertNotIn("this.SetChild(", text)

    def test_a_replaceable_attribute_defines_the_property_and_a_lenient_setter_ignores_the_value(self) -> None:
        text = self.small["Bindings/TestAttributeExtrasBinding.rs"]
        self.assertIn('js::dom::interface::replace_property(cx, this, "length", args.get(0))', text)
        lenient = text[text.index("fn set_lenient<D") : text.index("fn get_lax<D")]
        self.assertIn(
            "generic_setter::<D::TestAttributeExtras>(this, args, context, |cx, this, args| {\n        true\n", lenient
        )
        self.assertNotIn("this.SetLenient", text)

    def test_a_lenient_this_uses_the_lenient_entry_points_and_nothing_else_does(self) -> None:
        text = self.small["Bindings/TestAttributeExtrasBinding.rs"]
        self.assertIn("generic_lenient_getter::<D::TestAttributeExtras>(this, args, context, |cx, this, rval| {", text)
        self.assertIn("generic_lenient_setter::<D::TestAttributeExtras>(this, args, context, |cx, this, args| {", text)
        self.assertEqual(text.count("generic_lenient_"), 2)
        self.assertEqual(self.table(text, "MEMBERS"), ["child", "target", "maybe", "length", "lenient", "lax"])

    def test_the_stringifier_is_the_last_operation_and_is_named_to_string(self) -> None:
        text = self.small["Bindings/TestMemberExtrasBinding.rs"]
        self.assertEqual(self.table(text, "MEMBERS"), ["toJSON", "clear", "toString", "value", "size"])
        self.assertIn(
            'name: "toString",\n            length: 0,\n'
            "            function: js::dom::interface::Function::Method(__stringifier::<D>),",
            text,
        )
        # The stringifier is the attribute's getter: it answers `this.Value()`, as SpiderMonkey's does.
        stringifier = re.search(r"^fn __stringifier<D: DomTypes>\(.*?\n}\n", text, re.DOTALL | re.MULTILINE)
        assert stringifier is not None
        stringifier = stringifier.group(0)
        self.assertIn(
            "generic_method::<D::TestMemberExtras>(this, args, context, 0, |cx, this, args, rval| {", stringifier
        )
        self.assertIn("let result: DOMString = this.Value();", stringifier)

    def test_the_default_to_json_collects_each_attribute_if_it_is_exposed(self) -> None:
        text = self.small["Bindings/TestMemberExtrasBinding.rs"]
        self.assertIn("rooted!(&in(cx) let result = js::dom::interface::json_object(cx));", text)
        self.assertEqual(
            re.findall(r'define_json_attribute\(cx, result, "(\w+)"', text),
            ["value", "size"],
        )
        self.assertEqual(
            text.count("json_attribute_exposed::<D, _>(cx, this, &[Condition::Exposed(Globals::WINDOW)])"), 2
        )
        self.assertIn("rval.set(ObjectValue(*result));", text)

    def test_the_default_to_json_of_a_descendant_collects_its_ancestors_first(self) -> None:
        text = self.small["Bindings/TestJsonChildBinding.rs"]
        parent = text.index(
            "TestJson_Binding::CollectJSONAttributes::<D>(cx, this.upcast::<D::TestJson>(), result.handle())"
        )
        own = text.index("if !CollectJSONAttributes::<D>(cx, this, result.handle())")
        self.assertLess(parent, own)
        self.assertEqual(re.findall(r'define_json_attribute\(cx, result, "(\w+)"', text), ["flag"])
        parent_text = self.small["Bindings/TestJsonBinding.rs"]
        self.assertEqual(re.findall(r'define_json_attribute\(cx, result, "(\w+)"', parent_text), ["kind", "id"])

    def test_the_order_of_the_attributes_is_the_one_of_the_collecting_method_of_spidermonkey(self) -> None:
        # `Performance.toJSON` in the real set: `CGCollectJSONAttributesMethod` goes through the attributes in
        # the order of the interface, and so does this.
        text = self.real["Bindings/PerformanceBinding.rs"]
        spidermonkey = generate_real_set("spidermonkey")["Bindings/PerformanceBinding.rs"]
        names = re.findall(r'define_json_attribute\(cx, result, "(\w+)"', text)
        self.assertEqual(names, re.findall(r'JS_DefineProperty\(cx, result, c"(\w+)"', spidermonkey))
        self.assertEqual(names, ["timeOrigin", "timing", "navigation"])

    def test_unscopable_names_are_defined_on_the_prototype_after_the_interface_is_made(self) -> None:
        text = self.small["Bindings/TestMemberExtrasBinding.rs"]
        self.assertIn("let objects = create_interface(", text)
        self.assertIn('define_unscopables(cx, &objects, &["size", "clear"]);', text)
        # An interface without any makes no call.
        self.assertNotIn("define_unscopables", self.small["Bindings/TestAttributeExtrasBinding.rs"])
        # The attribute is in the list as well as the operation, in the order of the members.
        names = re.search(r"define_unscopables\(cx, &objects, &\[(.*?)\]\);", text)
        assert names is not None
        self.assertEqual(re.findall(r'"(\w+)"', names.group(1)), ["size", "clear"])
        # In the real set `slot` of `Element` and `fullscreen` of `Document` are attributes that have it.
        for interface, attribute in (("Element", "slot"), ("Document", "fullscreen")):
            names = re.search(
                r"define_unscopables\(cx, &objects, &\[(.*?)\]\);", self.real[f"Bindings/{interface}Binding.rs"]
            )
            assert names is not None, interface
            self.assertIn(attribute, re.findall(r'"(\w+)"', names.group(1)), interface)
        # In the real set the four of `ChildNode` are on `DocumentType` and the others that have them.
        self.assertIn(
            'define_unscopables(cx, &objects, &["before", "after", "replaceWith", "remove"]);',
            self.real["Bindings/DocumentTypeBinding.rs"],
        )

    def test_a_window_alias_is_defined_on_the_global_if_it_is_a_window(self) -> None:
        text = self.small["Bindings/TestLegacyAliasBinding.rs"]
        call = (
            "    if is_exposed_in(cx, global, Globals::WINDOW) {\n"
            "        define_legacy_window_aliases(\n"
            "            cx,\n"
            "            global,\n"
            "            &objects,\n"
            '            &["TestAlias"],\n'
            "        );\n"
            "    }\n"
        )
        self.assertIn(call, text)
        aliases = re.search(
            r"define_legacy_window_aliases\(\s*cx,\s*global,\s*&objects,\s*&\[([^\]]*)\]",
            self.real["Bindings/DOMMatrixBinding.rs"],
        )
        assert aliases is not None
        self.assertEqual(re.findall(r'"(\w+)"', aliases.group(1)), ["SVGMatrix", "WebKitCSSMatrix"])

    def test_an_interface_without_an_interface_object_says_so_and_has_no_define(self) -> None:
        text = self.small["Bindings/TestNoInterfaceObjectBinding.rs"]
        self.assertIn("has_interface_object: false,", text)
        self.assertNotIn("DefineDOMInterface", text)
        self.assertNotIn("(issue 13)", text)
        self.assertIn("fn get_name<D: DomTypes>(", text)

    def test_static_members_are_in_a_table_of_their_own_operations_first(self) -> None:
        text = self.small["Bindings/URLBinding.rs"]
        self.assertEqual(self.table(text, "STATIC_MEMBERS"), ["canParse", "scheme", "lastError"])
        self.assertEqual(self.table(text, "MEMBERS"), ["href"])
        self.assertIn("static_members: BindingTables::<D>::STATIC_MEMBERS,", text)
        method = text[text.index("fn canParse<D") : text.index("fn get_scheme<D")]
        self.assertIn("generic_static_method(this, args, context, 1, |cx, args, rval| {", method)
        self.assertIn("let global = D::GlobalScope::from_current_realm(&mut CurrentRealm::assert(cx));", method)
        self.assertIn("let result: bool = <D::URL>::CanParse(global, arg0);", method)
        self.assertIn("generic_static_getter(this, args, context, |cx, rval| {", text)
        self.assertIn("generic_static_setter(this, args, context, |cx, args| {", text)
        self.assertIn("let result: () = <D::URL>::SetLastError(global, arg0);", text)

    def test_a_static_operation_that_returns_a_promise_rejects_instead_of_throwing(self) -> None:
        text = self.small["Bindings/TestPromisesBinding.rs"]
        self.assertIn("generic_static_promise_method(this, args, context, 1, |cx, args, rval| {", text)
        self.assertEqual(self.table(text, "STATIC_MEMBERS"), ["later"])
        self.assertNotIn("(issue 13)", text)

    def test_the_serializable_and_transferable_markers_need_no_glue_and_are_written_by_the_shared_half(self) -> None:
        spidermonkey = generate_real_set("spidermonkey")
        # The marker is a trait of the interface's struct, written by the half of the generator that does not
        # depend on the engine (`CGStructuredCloneMarker`) into the concrete bindings, in the same text for both
        # back ends; the Boa file of the interface has nothing for it.
        marker = re.compile(
            r"impl(?:<[^>]*>)? (?:script_bindings|crate)::structuredclone::MarkedAs(Serializable|Transferable)InIdl for (\w+)"
        )
        interfaces = {
            path: marker.findall(text)
            for path, text in self.real.items()
            if "ConcreteBindings/" in path and marker.search(text)
        }
        # 15 `[Serializable]` and 6 `[Transferable]` markers, one interface having both: 20 files, in the concrete
        # bindings of `script` and of the crate for Web Crypto.
        self.assertEqual(len(interfaces), 20)
        for path, found in interfaces.items():
            with self.subTest(file=path):
                first, second = marker.search(self.real[path]), marker.search(spidermonkey[path])
                assert first is not None and second is not None
                one, other = self.real[path], spidermonkey[path]
                # The impl of the marker, up to its closing brace.
                self.assertEqual(
                    one[first.start() : one.index("\n}\n", first.start())],
                    other[second.start() : other.index("\n}\n", second.start())],
                )
                for kind, name in found:
                    generic = self.real[f"Bindings/{os.path.basename(path)}"]
                    self.assertNotIn("structuredclone", generic)
                    self.assertNotIn(f"MarkedAs{kind}", generic)
                    self.assertNotIn("(issue 13)", generic)
        self.assertIn("ConcreteBindings/DOMRectBinding.rs", interfaces)
        self.assertIn("ConcreteBindings/ReadableStreamBinding.rs", interfaces)

    def test_nothing_of_the_real_set_waits_for_issue_13(self) -> None:
        for path, text in self.real.items():
            with self.subTest(file=path):
                self.assertNotIn('"issue 13")', text)
                self.assertNotIn("(issue 13)", text)
                self.assertNotIn("not yet ported: issue 13", text)

    def test_the_library_has_no_marker_for_issue_13_either(self) -> None:
        with open(os.path.join(SCRIPT_BINDINGS, "utils.rs")) as utils:
            self.assertNotIn("not yet ported: issue 13", utils.read())


class GlobalTests(unittest.TestCase):
    """What the Boa back end writes for global interfaces and namespaces (issue 22): the generated `Wrap` of a
    global, which makes the realm, defines its interface objects and gives the global its own properties, and the
    entry points and tables of an interface of a global and of a namespace."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.small = generate_small_set("boa")
        cls.real = generate_real_set("boa")

    def test_the_wrap_of_a_global_makes_the_realm_then_defines_the_interfaces_the_prototype_and_the_members(
        self,
    ) -> None:
        text = self.small["Bindings/WindowBinding.rs"]
        order = [
            "create_global_object(cx, object, Globals::WINDOW, obj.handle_mut())",
            "FillGlobal::<D>(cx, obj.handle())",
            "defer_all_exposed_interfaces::<D>(cx, global)",
            "set_global_prototype(cx, global, canonical_proto.handle())",
            "define_global_properties(",
            "BindingTables::<D>::MEMBERS,",
            "BindingTables::<D>::CONSTANTS,",
            "BindingTables::<D>::UNFORGEABLE_MEMBERS,",
        ]
        positions = [text.find(item) for item in order]
        self.assertNotIn(-1, positions, order)
        self.assertEqual(positions, sorted(positions))
        self.assertNotIn("boa_stub!", text)
        self.assertNotIn("issue 22", text)

    def test_only_a_window_can_have_an_isolated_world(self) -> None:
        name = "pub fn WrapInIsolatedWorld<D: DomTypes>"
        self.assertEqual([path for path, text in self.real.items() if name in text], ["Bindings/WindowBinding.rs"])

    def test_every_interface_that_an_object_can_be_of_has_a_prototype_maker(self) -> None:
        text = self.real["RegisterBindings.rs"]
        made = re.findall(r"ID::(\w+) => GenericBindings::(\w+)::(\w+)::GetProtoObject::<D>", text)
        ids = re.search(r"pub enum ID \{(.*?)\}", self.real["PrototypeList.rs"], re.S)
        assert ids is not None
        names = set(re.findall(r"^\s*(\w+)(?: = \d+)?,", ids[1], re.M)) - {"Last"}
        # A window proxy has no interface objects: `js::dom` makes it (row 3 of `docs/design/extensions.md`, 2.3).
        self.assertEqual(names - {name for name, _, _ in made}, {"GlobalScope", "WindowProxy"})
        for name, module, namespace in made:
            binding = self.real[f"Bindings/{module}.rs"]
            self.assertIn(f"pub mod {namespace} {{", binding)
            self.assertIn(f"ProtoOrIfaceIndex::ID(PrototypeList::ID::{name}),", binding)

    def test_a_global_has_its_members_in_tables_and_not_on_its_prototype_object(self) -> None:
        text = self.small["Bindings/WindowBinding.rs"]
        self.assertIn("pub const MEMBERS:", text)
        self.assertIn("pub const UNFORGEABLE_MEMBERS:", text)
        self.assertIn('name: "note"', text)
        self.assertIn('name: "window"', text)
        # The interface's own table of members is empty: they are the global's.
        self.assertIn("members: &[],", text)
        # An unforgeable member of a global is on the global, so the holder is not made.
        self.assertNotIn("create_unforgeable_holder(", text)

    def test_a_worker_global_is_wrapped_the_same_way_with_its_own_exposure(self) -> None:
        text = self.small["Bindings/TestWorkerGlobalScopeBinding.rs"]
        self.assertIn("create_global_object(cx, object, Globals::TEST_WORKER_GLOBAL_SCOPE, obj.handle_mut())", text)
        self.assertIn("is_exposed_in(cx, aObj, Globals::TEST_WORKER_GLOBAL_SCOPE)", text)
        # It has no unforgeable member and no constant: the tables are empty and nothing is defined from them.
        self.assertNotIn("create_unforgeable_holder(", text)

    def test_a_namespace_has_entry_points_and_a_table_and_makes_its_object(self) -> None:
        text = self.small["Bindings/ConsoleBinding.rs"]
        self.assertIn("pub const STATIC_MEMBERS:", text)
        self.assertIn("create_namespace_interface_objects(", text)
        self.assertIn('name: "console"', text)
        self.assertNotIn("boa_stub!", text)
        self.assertNotIn("issue 22", text)

    def test_no_stub_note_or_marker_of_the_real_set_waits_for_issue_22(self) -> None:
        for path, text in self.real.items():
            with self.subTest(file=path):
                self.assertNotIn('"issue 22")', text)
                self.assertNotIn("(issue 22)", text)
                self.assertNotIn("not yet ported: issue 22", text)

    def test_location_has_every_member_in_its_holder_and_the_handler_that_checks_origins(self) -> None:
        text = self.real["Bindings/LocationBinding.rs"]
        self.assertNotIn("not yet written", text)
        table = text[text.index("pub const UNFORGEABLE_MEMBERS") :]
        table = table[: table.index("\n    ];")]
        for name in (
            "href",
            "origin",
            "protocol",
            "host",
            "hostname",
            "port",
            "pathname",
            "search",
            "hash",
            "ancestorOrigins",
            "assign",
            "replace",
            "reload",
            "toString",
        ):
            with self.subTest(member=name):
                self.assertIn(f'name: "{name}",', table)
        self.assertIn(
            "create_window_checked_handler(\n        cx,\n        PrototypeList::ID::Location,\n"
            "        BindingTables::<D>::CROSS_ORIGIN_PROPERTIES,\n    );",
            text,
        )
        self.assertLess(text.index("    create_interface("), text.index("    create_window_checked_handler("))

    def test_only_location_has_the_handler_that_checks_origins(self) -> None:
        files = [path for path, text in self.real.items() if "create_window_checked_handler(\n" in text]
        self.assertEqual(["Bindings/LocationBinding.rs"], files)

    def test_window_and_document_give_location_and_put_href_through_it(self) -> None:
        for name in ("Window", "Document"):
            with self.subTest(interface=name):
                text = self.real[f"Bindings/{name}Binding.rs"]
                self.assertIn('name: "location",', text)
                self.assertIn('js::dom::interface::forward_put(cx, this, "location", "href", args.get(0))', text)

    def test_no_window_waits_for_6e(self) -> None:
        for name in ("Window", "DissimilarOriginWindow", "Location"):
            with self.subTest(interface=name):
                self.assertNotIn("6e", self.real[f"Bindings/{name}Binding.rs"])

    def test_another_origin_is_given_htmls_cross_origin_properties_and_no_other(self) -> None:
        """HTML's `CrossOriginProperties`: what each table names, and that exactly the entry points of the tables
        leave out the question whether `this` may be reached."""
        operation = ("operation", False)
        get = ("get", False)
        window = {
            "window": get,
            "self": get,
            "location": ("get", True),
            "close": operation,
            "closed": get,
            "focus": operation,
            "blur": operation,
            "frames": get,
            "length": get,
            "top": get,
            "opener": get,
            "parent": get,
            "postMessage": operation,
        }
        location = {"href": (None, True), "replace": operation}
        for name, expected in (("Window", window), ("DissimilarOriginWindow", window), ("Location", location)):
            with self.subTest(interface=name):
                text = self.real[f"Bindings/{name}Binding.rs"]
                table = text.split("pub const CROSS_ORIGIN_PROPERTIES")[1].split("\n    ];")[0]
                found = {}
                entry_points = set()
                for row in table.split("js::dom::CrossOriginProperty {")[1:]:
                    member = re.search(r'name: "(\w+)"', row).group(1)
                    if "CrossOriginKind::Operation" in row:
                        found[member] = operation
                    else:
                        found[member] = ("get" if "get: Some(" in row else None, "set: Some(" in row)
                    entry_points.update(re.findall(r"(\w+)::<D>", row))
                self.assertEqual(expected, found)
                self.assertEqual(list(expected), list(found), "in HTML's order")
                unchecked = re.findall(
                    r"fn (\w+)<D: DomTypes>\([^{]*\{\s*generic_cross_origin_(?:method|getter|setter)::", text
                )
                self.assertEqual(entry_points, set(unchecked))

    def test_the_window_has_its_named_properties_object_under_its_prototype_object(self) -> None:
        # `Window` is the one real interface with a named properties object (the names of its frames and of the
        # named elements of its document): it is made over the parent's prototype object, and the interface's
        # prototype object is made over it (milestone 5, decision D4).
        text = self.real["Bindings/WindowBinding.rs"]
        self.assertIn("D::Window::create_named_properties_object(", text)
        self.assertIn("parent_prototype: Some(named_properties.handle()),", text)
        self.assertNotIn("not yet written: named properties object", text)
        others = [
            path
            for path, other in self.real.items()
            if path.startswith("Bindings/")
            and path != "Bindings/WindowBinding.rs"
            and "create_named_properties_object(" in other
        ]
        self.assertEqual(others, [])

    def test_the_library_has_no_marker_for_issue_22_either(self) -> None:
        for name in ("utils.rs", "conversions.rs", "tasks.rs", "lib.rs", "interfaces.rs", "reflector.rs", "realms.rs"):
            with self.subTest(file=name):
                with open(os.path.join(SCRIPT_BINDINGS, name)) as source:
                    self.assertNotIn("not yet ported: issue 22", source.read())


class RealSetTests(unittest.TestCase):
    """All the files of `webidls/` generate with the Boa back end, and the half that does not depend on the
    engine is the same as SpiderMonkey's."""

    def test_all_the_files_generate_and_the_shared_halves_are_equal(self) -> None:
        spidermonkey = generate_shared_set("spidermonkey")
        boa = generate_shared_set("boa")
        self.assertEqual(sorted(spidermonkey), sorted(boa))
        bindings = [path for path in boa if path.startswith("Bindings/") and path.endswith("Binding.rs")]
        self.assertGreaterEqual(len(bindings), 570)
        for directory in ("ConcreteBindings/", "WebCryptoConcreteBindings/", "WebGPUConcreteBindings/"):
            self.assertTrue(any(path.startswith(directory) for path in boa), directory)
        for name in ("PrototypeList", "InheritTypes", "Globals", "DomTypes", "InterfaceTypes", "GenericUnionTypes"):
            self.assertIn(f"{name}.rs", boa)

        first, other = shared_half(spidermonkey), shared_half(boa)
        self.assertGreater(len(first), 1000)
        self.assertEqual(sorted(first), sorted(other), "the back ends do not write the same items")
        different = [key for key in first if first[key] != other[key]]
        self.assertEqual([], different[:10], f"{len(different)} items differ")

    def test_the_whole_crate_files_that_are_not_the_engines_are_the_same(self) -> None:
        spidermonkey = generate_shared_set("spidermonkey")
        boa = generate_shared_set("boa")
        for path in (
            "InheritTypes.rs",
            "Globals.rs",
            "DomTypeHolder.rs",
            "InterfaceTypes.rs",
            "UnionTypes.rs",
            "ContentEventHandlerNames.rs",
            "doc/apis.html",
        ):
            with self.subTest(file=path):
                self.assertEqual(spidermonkey[path], boa[path])
        # `DomTypes.rs` has, for each type of an interface that has an identity, the three traits of `js::dom` that
        # the generated entry points need of it (issue 9), and has no `IteratorDerives` for an interface that has an
        # iterator interface (issue 21: Boa tells its iterators by prototype id); it is SpiderMonkey's text otherwise.
        added = " + js::dom::DomObject + js::dom::HasPrototype + js::dom::PrototypeInitializer"
        derives = " + crate::iterable::IteratorDerives"
        self.assertGreater(boa["DomTypes.rs"].count(added), 500)
        self.assertGreater(spidermonkey["DomTypes.rs"].count(derives), 5)
        self.assertNotIn(derives, boa["DomTypes.rs"])
        self.assertEqual(spidermonkey["DomTypes.rs"].replace(derives, ""), boa["DomTypes.rs"].replace(added, ""))
        # `PrototypeList.rs` is SpiderMonkey's, with the table of ancestors after it (issue 8).
        self.assertTrue(boa["PrototypeList.rs"].startswith(spidermonkey["PrototypeList.rs"]))

    def test_webassembly_is_written_for_boa_only_and_on_its_namespace(self) -> None:
        # With every Cargo feature on, as `generate_real_set` has it: `ENGINE_BOA` comes from `--engine`, so that
        # SpiderMonkey, which has a `WebAssembly` of its own, gets no second one.
        self.assertNotIn("Bindings/WebAssemblyBinding.rs", generate_real_set("spidermonkey"))
        glue = generate_real_set("boa")["Bindings/WebAssemblyBinding.rs"]
        for name in ("Module", "Instance", "Memory", "Table", "Global", "Tag", "Exception"):
            moved = rf'js::wasm::define_in_namespace\([^;]*"WebAssembly",\s*&objects,\s*"{name}",'
            self.assertRegex(glue, moved)
            # Made with the namespace, and never a name of the global: a page can have a `Module` of its own.
            self.assertIn(f"{name}_Binding::DefineDOMInterface::<D>(cx, global);", glue)
        self.assertEqual(glue.count("js::wasm::define_in_namespace("), 7)
        self.assertEqual(glue.count("create_interface_in_namespace("), 7)
        names = json.loads(generate_real_set("boa")["InterfaceObjectMapData.json"])
        self.assertIn("WebAssembly", names)
        self.assertNotIn("Module", names)
        self.assertIn("js::wasm::define_namespace_errors(cx, PrototypeList::Constructor::WebAssembly as u16);", glue)
        # The namespace and every interface are behind the preference, which is off by default.
        self.assertEqual(glue.count("pref!(dom_webassembly_boa_enabled)"), 8)

    def test_every_file_of_the_boa_output_has_paired_brackets(self) -> None:
        # The first compile of the output (issue 5) found `} // mod NodeFilterConstants} // mod NodeFilter_Binding`:
        # the one callback interface that has constants. A parse error stops the compiler before any other
        # error is reported, so this is checked here, where it takes a second.
        for path, text in generate_real_set("boa").items():
            if path.endswith(".rs"):
                with self.subTest(file=path):
                    self.assertIsNone(unbalanced(text))

    def test_the_count_of_stubs_falls_to_what_is_not_written(self) -> None:
        # The conversions of a `WindowProxy` were the last stubs: what is left are members that are not written.
        printed = run_stub_count(generate_real_set("boa"))
        self.assertRegex(printed, r"stubs \(js::boa_stub!\): 0\n")
        self.assertRegex(printed, r"glue not yet written \(// boa: not yet written\): 0\n")

    def test_the_milestone_ends_with_the_markers_of_later_milestones_only(self) -> None:
        """Milestone 3's check (issue 23): the stub count is zero except the marker `6a` (`6e` is done). The stubs and the
        notes of the real set, and the markers of the crate's own files, name no issue of milestone 3 any more."""
        printed = run_stub_count(generate_real_set("boa"), SCRIPT_BINDINGS)
        # The lines under each heading of the printout are `<count>  <issue or marker>`.
        waiting_for = set(re.findall(r"^ +\d+  (\S.*)$", printed, re.MULTILINE))
        self.assertEqual(set(), waiting_for - {"6a"}, printed)
        self.assertRegex(printed, r"(?m)^total: \d+$")

    def test_the_stand_in_has_no_stub(self) -> None:
        """`stub_count.py` reads the crate and the generator's output, not `preck/js`; the stand-in has its own stubs,
        and the milestone's check lists them (`milestone-3-check.md`, section 3)."""
        source = os.path.join(SCRIPT_BINDINGS, "..", "..", "preck", "js", "src")
        stubs = []
        for directory, _, names in os.walk(source):
            for name in names:
                if name.endswith(".rs"):
                    with open(os.path.join(directory, name), encoding="utf-8") as file:
                        for number, line in enumerate(file, 1):
                            if "boa_stub!(" in line and not line.lstrip().startswith("//"):
                                stubs.append((os.path.relpath(os.path.join(directory, name), source), number, line))
        self.assertEqual([], stubs)


def interface_ranges(files: dict[str, str], directory: str) -> dict[str, tuple[int, int]]:
    """`(PROTO_FIRST, PROTO_LAST)` of each `impl IDLInterface for X` in the files under `directory`."""
    pattern = re.compile(
        r"^impl IDLInterface for (\w+) \{.*?const PROTO_FIRST: u16 = (\d+);\s*const PROTO_LAST: u16 = (\d+);",
        re.MULTILINE | re.DOTALL,
    )
    ranges = {}
    for path, text in files.items():
        if path.startswith(directory):
            for name, first, last in pattern.findall(text):
                ranges[name] = (int(first), int(last))
    return ranges


def generic_interface_ranges(files: dict[str, str], where: str) -> dict[str, tuple[int, int]]:
    """`(PROTO_FIRST, PROTO_LAST)` of each `impl<D: DomTypes> IDLInterface for X<D>` (a sub-crate's) in the files whose
    path starts with `where`."""
    pattern = re.compile(
        r"^\s*impl<D: DomTypes> IDLInterface for (\w+)<D> \{.*?"
        r"const PROTO_FIRST: u16 = (\d+);\s*const PROTO_LAST: u16 = (\d+);",
        re.MULTILINE | re.DOTALL,
    )
    ranges = {}
    for path, text in files.items():
        if path.startswith(where):
            for name, first, last in pattern.findall(text):
                ranges[name] = (int(first), int(last))
    return ranges


class IdentityTests(unittest.TestCase):
    """What the Boa back end writes for the identity of an interface (issue 8), on all the 589 files: the prototype
    ids and their table of ancestors, `IDLInterface`, the traits of `js::dom` and `Inherits`."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.spidermonkey = generate_shared_set("spidermonkey")
        cls.boa = generate_shared_set("boa")
        cls.inherit_types = cls.boa["ConcreteInheritTypes.rs"]

    def test_the_identity_moves_from_the_bindings_to_the_inherit_types_and_is_the_same_set(self) -> None:
        moved = interface_ranges(self.spidermonkey, "ConcreteBindings/")
        self.assertGreater(len(moved), 500)
        self.assertEqual(moved, interface_ranges(self.boa, "ConcreteInheritTypes.rs"))
        self.assertEqual({}, interface_ranges(self.boa, "ConcreteBindings/"))
        spidermonkey_asserts = sum(
            text.count("fn __assert_parent_type")
            for path, text in self.spidermonkey.items()
            if path.startswith("ConcreteBindings/")
        )
        self.assertGreater(spidermonkey_asserts, 400)
        self.assertEqual(spidermonkey_asserts, self.inherit_types.count("fn __assert_parent_type"))
        # The sub-crates' files move the identity too (milestone 4, issue 2): what SpiderMonkey's have of it, the check
        # of the parent (`__assert_parent_type`) and `IDLInterface` over the interface's `Class`, is in the sub-crate's
        # own `ConcreteInheritTypes.rs`, over the interface chain and with the same ranges. What is left in the
        # files is the same as SpiderMonkey's, less the `IteratorDerives` of an iterator interface, which Boa does not
        # write (issue 21): an iterator is told by the prototype id of its interface there
        # (`PrototypeList::iterator_id`), not by the address of a `DOMClass`.
        derives = re.compile(
            r"\n    impl<D: DomTypes> crate::dom::bindings::iterable::IteratorDerives for \w+<D> \{\n.*?\n    \}\n",
            re.DOTALL,
        )
        assert_parent = re.compile(
            r"\n    impl<D: Equivalence> \w+<D> \{\n        fn __assert_parent_type.*?\n    \}\n", re.DOTALL
        )
        interface = re.compile(r"\n    impl<D: DomTypes> IDLInterface for \w+<D> \{\n.*?\n    \}\n", re.DOTALL)

        def squashed(text: str) -> str:
            return re.sub(r"\n\s*\n+", "\n\n", text)

        for directory, inherit_types in (
            ("WebCryptoConcreteBindings/", "WebCryptoConcreteInheritTypes.rs"),
            ("WebGPUConcreteBindings/", "WebGPUConcreteInheritTypes.rs"),
        ):
            for path in self.boa:
                if path.startswith(directory) and path.endswith("Binding.rs"):
                    self.assertNotIn("IteratorDerives", self.boa[path], path)
                    self.assertNotIn("IDLInterface", self.boa[path], path)
                    self.assertNotIn("__assert_parent_type", self.boa[path], path)
                    self.assertNotIn("_Binding::Class", self.boa[path], path)
                    without_identity = interface.sub(
                        "", assert_parent.sub("", derives.sub("", self.spidermonkey[path]))
                    )
                    self.assertEqual(squashed(without_identity), squashed(self.boa[path]), path)
            self.assertEqual(
                generic_interface_ranges(self.spidermonkey, directory),
                generic_interface_ranges(self.boa, inherit_types),
                inherit_types,
            )
            self.assertEqual(
                sum(
                    text.count("fn __assert_parent_type")
                    for path, text in self.spidermonkey.items()
                    if path.startswith(directory)
                ),
                self.boa[inherit_types].count("fn __assert_parent_type"),
                inherit_types,
            )

    def test_every_interface_has_the_traits_of_js_dom_and_a_derives_over_its_range(self) -> None:
        ranges = interface_ranges(self.boa, "ConcreteInheritTypes.rs")
        text = self.inherit_types
        found = re.findall(
            r"unsafe impl js::dom::DomObject for (\w+) \{.*?\((\d+)\.\.=(\d+)\)\.contains\(&proto_id\)", text, re.DOTALL
        )
        self.assertEqual(ranges, {name: (int(first), int(last)) for name, first, last in found})
        names = set(ranges)
        self.assertEqual(names, set(re.findall(r"impl js::dom::HasPrototype for (\w+) \{", text)))
        self.assertEqual(names, set(re.findall(r"impl js::dom::PrototypeInitializer for (\w+) \{", text)))
        # And a check that what `#[dom_struct]` wrote says the same id.
        self.assertEqual(len(names), text.count("::PROTOTYPE_ID as u16 == PrototypeList::ID::"))
        self.assertNotIn("Class.get()", text)

    def test_inherits_is_written_for_every_pair_that_derived_from_is(self) -> None:
        text = self.inherit_types
        derived = {
            (base, name)
            for base, name in re.findall(r"^impl DerivedFrom<(\w+)> for (\w+) \{\}", text, re.MULTILINE)
            if base != name
        }
        inherits = set(re.findall(r"unsafe impl js::dom::Inherits<(\w+)> for (\w+) \{", text))
        self.assertGreater(len(derived), 700)
        self.assertEqual(derived, inherits)
        self.assertEqual(len(inherits), text.count("unsafe impl js::dom::Inherits<"), "a pair is written twice")
        # An interface that derives from nothing and has nothing derived from it has no `Inherits` and no `Castable`.
        self.assertNotIn("Inherits<Reflector", text)

    def test_the_table_of_ancestors_and_the_ranges_agree(self) -> None:
        text = self.boa["PrototypeList.rs"]
        enum = text[text.index("pub enum ID {") : text.index("Last = ")]
        names = re.findall(r"^\s+(\w+)(?: = \d+)?,$", enum, re.MULTILINE)
        table = text[text.index("pub const ANCESTORS") : text.index("pub const LAST_DESCENDANT")]
        chains = [re.findall(r"ID::(\w+)", row) for row in re.findall(r"^\s+&\[(.*)\],$", table, re.MULTILINE)]
        listed = re.search(r"LAST_DESCENDANT: \[u16; ID::Last as usize\] = \[([\d, ]+)\]", text)
        self.assertIsNotNone(listed)
        last = [int(n) for n in listed.group(1).split(", ")] if listed else []
        self.assertGreater(len(names), 500)
        self.assertEqual(len(names), len(chains))
        self.assertEqual(len(names), len(last))
        index = {name: i for i, name in enumerate(names)}
        for i, name in enumerate(names):
            chain = chains[i]
            self.assertEqual(name, chain[-1], f"the chain of {name} ends in itself")
            self.assertGreaterEqual(last[i], i)
            self.assertLess(last[i], len(names))
            if len(chain) > 1:
                parent = index[chain[-2]]
                self.assertEqual(chains[parent], chain[:-1], f"the chain of {name} is its parent's and itself")
                # Depth-first order: a child is inside its parent's range, and ends where or before it does.
                self.assertTrue(parent < i <= last[parent] and last[i] <= last[parent], name)
        # `IDLInterface` and `derives` say the range of the table.
        for name, (first, end) in interface_ranges(self.boa, "ConcreteInheritTypes.rs").items():
            self.assertEqual((index[name], last[index[name]]), (first, end), name)

    def test_the_stub_count_does_not_rise_for_the_identity(self) -> None:
        # The `type_id` accessors of the top interfaces, which SpiderMonkey reads from a `DOMClass`, are written
        # from the prototype id (issue 9): no note and no stub.
        self.assertEqual(0, self.inherit_types.count("// boa: not yet written"))
        self.assertEqual(0, self.inherit_types.count("js::boa_stub!"))
        self.assertGreater(self.inherit_types.count("pub(crate) fn type_id(&self) -> &'static"), 3)
        self.assertNotIn("get_dom_class", self.inherit_types)


class DictionaryBufferTests(unittest.TestCase):
    """A member of a dictionary that is a buffer source keeps its buffer alive on Boa (milestone 4, issue 2): it is
    held as the `Heap...` form of its type, which the dictionary's trace reports to the collector, and not as a
    pointer for the stack, which has no `Trace`. The test of the glue under `gc-stress` is
    `tests/generator_tests/buffers.rs` (a dictionary kept by a DOM object and read after collections)."""

    BUFFERS = (
        "ArrayBuffer",
        "ArrayBufferView",
        "Float32Array",
        "Uint8Array",
        "Float64Array",
        "Uint8ClampedArray",
    )

    def test_the_text_of_a_member_is_changed_where_the_type_is_written_and_where_it_is_made(self) -> None:
        text = (
            "pub ciphertext: Option<typedarray::ArrayBuffer>,\n"
            "match typedarray::ArrayBuffer::from(rval.handle().get().to_object()) {\n"
            "pub other: Option<typedarray::HeapUint8Array>,\n"
            "let js_typedarray = 1; // not typedarray::lower\n"
        )
        changed = heap_buffer_members(text)
        self.assertIn("pub ciphertext: Option<typedarray::HeapArrayBuffer>,", changed)
        self.assertIn("match typedarray::HeapArrayBuffer::from(", changed)
        # What is a `Heap` form already stays one, and a name that is not a buffer source is not touched.
        self.assertIn("pub other: Option<typedarray::HeapUint8Array>,", changed)
        self.assertNotIn("HeapHeap", changed)
        self.assertIn("let js_typedarray = 1; // not typedarray::lower", changed)
        self.assertEqual(changed, heap_buffer_members(changed))

    def test_a_dictionary_of_the_small_set_holds_its_buffers_as_heap_forms_on_boa_only(self) -> None:
        boa = generate_small_set("boa")["Bindings/TestBuffersBinding.rs"]
        spidermonkey = generate_small_set("spidermonkey")["Bindings/TestBuffersBinding.rs"]
        for member, kind in (
            ("buffer", "ArrayBuffer"),
            ("view", "ArrayBufferView"),
            ("samples", "Float32Array"),
        ):
            with self.subTest(member=member):
                self.assertIn(f"pub {member}: Option<typedarray::Heap{kind}>,", boa)
                self.assertIn(f"match typedarray::Heap{kind}::from(", boa)
                self.assertIn(f"pub {member}: Option<typedarray::{kind}>,", spidermonkey)
                self.assertNotIn(f"Option<typedarray::{kind}>", boa)
        # The dictionary is traced and made as the others are: its conversions are the shared text, not stubs.
        self.assertIn("pub struct TestBufferOptions {", boa)
        self.assertNotIn('boa_stub!("dictionary TestBufferOptions', boa)
        # An argument of a method is not a member of a dictionary: it stays the pointer for the stack.
        self.assertIn("typedarray::ArrayBuffer::from(args.get(0).get().to_object())", boa)

    def test_no_dictionary_of_the_real_set_holds_a_buffer_as_a_pointer_for_the_stack(self) -> None:
        boa = generate_real_set("boa")
        spidermonkey = generate_real_set("spidermonkey")
        path = "Bindings/SubtleCryptoBinding.rs"
        found = 0
        for text, held in ((boa[path], True), (spidermonkey[path], False)):
            structs = re.findall(r"^pub struct \w+(?:<D: DomTypes>)? \{\n(.*?)^\}", text, re.MULTILINE | re.DOTALL)
            for body in structs:
                for kind in self.BUFFERS:
                    form = f"Option<typedarray::{'Heap' if held else ''}{kind}>"
                    wrong = f"Option<typedarray::{'' if held else 'Heap'}{kind}>"
                    self.assertNotIn(wrong, body)
                    found += body.count(form)
        # `EncapsulatedKey` has one member of the kind and `EncapsulatedBits` two, on each engine.
        self.assertEqual(6, found)
        for path, text in boa.items():
            if path.startswith("Bindings/") and path.endswith("Binding.rs"):
                for body in re.findall(
                    r"^pub struct \w+(?:<D: DomTypes>)? \{\n(.*?)^\}", text, re.MULTILINE | re.DOTALL
                ):
                    self.assertIsNone(re.search(r"typedarray::(?!Heap)[A-Z]", body), path)


class SubCrateTests(unittest.TestCase):
    """The concrete bindings and `ConcreteInheritTypes.rs` that the Boa back end writes for `script_webcrypto` and
    `script_webgpu` (milestone 4, issue 2). Each is a text that the crate includes in a module of its own
    (`lib.rs`), which already has some names; the files here are checked against the real set, and what the crates
    compile is the ratchet of `clippy.yml`."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.small = generate_small_set("boa")
        cls.boa = generate_real_set("boa")

    def test_the_small_set_has_interfaces_in_both_sub_crates(self) -> None:
        webcrypto = self.small["WebCryptoConcreteInheritTypes.rs"]
        webgpu = self.small["WebGPUConcreteInheritTypes.rs"]
        self.assertIn("impl<D: DomTypes> IDLInterface for TestJsonChild<D> {", webcrypto)
        self.assertIn(
            "impl<D: DomTypes> js::dom::Inherits<D::TestJson> for TestJsonChild<D>", webcrypto.replace("unsafe ", "")
        )
        self.assertIn("pub(crate) fn type_id(&self) -> &'static TestJsonTypeId {", webcrypto)
        self.assertIn("impl<D: DomTypes> IDLInterface for TestMemberExtras<D> {", webgpu)
        # And the interfaces are not in the crate's own.
        self.assertNotIn("TestJson", self.small["ConcreteInheritTypes.rs"])
        self.assertNotIn("TestMemberExtras", self.small["ConcreteInheritTypes.rs"])

    def test_the_identity_is_the_chain_of_the_class_and_not_the_class(self) -> None:
        for path in ("WebCryptoConcreteInheritTypes.rs", "WebGPUConcreteInheritTypes.rs"):
            text = self.boa[path]
            self.assertGreater(text.count("impl<D: DomTypes> IDLInterface for"), 0, path)
            self.assertNotIn("Class.get()", text, path)
            self.assertEqual(
                text.count("impl<D: DomTypes> IDLInterface for"),
                text.count("class.interface_chain["),
                path,
            )
        # The bindings keep the sub-crate's interface objects out of reach of `Class`: no file names it.
        for path, text in self.boa.items():
            if path.startswith(("WebCryptoConcreteBindings/", "WebGPUConcreteBindings/")):
                self.assertNotIn("_Binding::Class", text, path)

    def test_a_free_item_does_not_name_the_type_parameter_that_only_an_impl_has(self) -> None:
        # The check that `#[dom_struct]`'s id is the generated one cannot be a `const _` for a generic type: `D` is
        # not in scope there. It is made in `set_proto_id`, which every object that is made calls.
        for path in ("WebCryptoConcreteInheritTypes.rs", "WebGPUConcreteInheritTypes.rs"):
            text = self.boa[path]
            self.assertNotIn("const _: () = assert!(", text, path)
            self.assertEqual(
                text.count("impl<D: DomTypes> js::dom::PrototypeInitializer for"),
                text.count("const { assert!(<"),
                path,
            )
        self.assertIn("const _: () = assert!(", self.boa["ConcreteInheritTypes.rs"])

    def test_the_file_takes_only_the_names_that_the_crate_does_not_have(self) -> None:
        # `script_webgpu/lib.rs` includes the file in the module that has `IDLInterface`, `PrototypeList`,
        # `Reflector` and `DOMClass`: a second `use` of one is E0252.
        for path in ("WebCryptoConcreteInheritTypes.rs", "WebGPUConcreteInheritTypes.rs"):
            text = self.boa[path]
            uses = re.findall(r"^use (.*);$", text, re.MULTILINE)
            for name in ("IDLInterface", "PrototypeList", "Reflector", "DOMClass"):
                for line in uses:
                    self.assertNotRegex(line, rf"\b{name}\b", path)
            self.assertIn("crate::dom::bindings::conversions::DerivedFrom", uses, path)
            self.assertIn("crate::dom::bindings::inheritance::Castable", uses, path)
        # The crate's own file is as it was.
        self.assertIn("use script_bindings::codegen::PrototypeList;", self.boa["ConcreteInheritTypes.rs"])


def enclosing_item_is_left_out(lines: list[str], number: int) -> bool:
    """Whether the item that holds line `number` (an indented line) has a `// not yet ported` marker of its own.

    The header of the enclosing item is the nearest line above that starts in the first column and is not the
    rest of a header or the end of something (`where`, `{`, `}`, `)`); its attributes and comments are the lines
    above it.
    """
    index = number - 1
    while index >= 0:
        text = lines[index]
        if text and not text[0].isspace() and not text.startswith(("}", "{", ")", "]", ">", "where")):
            break
        index -= 1
    else:
        return False
    index -= 1
    while index >= 0 and lines[index] and lines[index].startswith(("#[", "//", " ", ")", "]")):
        if lines[index].startswith("// not yet ported"):
            return True
        index -= 1
    return False


class LibraryTests(unittest.TestCase):
    """The files of `script_bindings` that are left out under `--features boa` (issue 5): each one, or each
    item of one, has `// not yet ported: issue N` above `#[cfg(feature = "spidermonkey")]`, and
    `stub_count.py` counts them with the stubs."""

    def test_the_markers_of_a_library_are_counted_by_issue(self) -> None:
        with tempfile.TemporaryDirectory() as library:
            os.makedirs(os.path.join(library, "boa"))
            os.makedirs(os.path.join(library, "tests", "generator_tests"))
            os.makedirs(os.path.join(library, "tests", "webidls"))
            for path, text in {
                # The test build of issue 7 is counted too: its root and the files that the root includes.
                "tests/generator_tests/main.rs": '// not yet ported: issue 6\n#[cfg(feature = "spidermonkey")]\nmod dom;\n',
                "tests/generator_tests/h.rs": 'fn s() { js::boa_stub!("in a test", "issue 9") }\n',
                # Not counted: not Rust, or not a file of the test build.
                "tests/webidls/i.rs": "// not yet ported: issue 9\n",
                "tests/j.rs": "// not yet ported: issue 9\n",
                "a.rs": '// not yet ported: issue 9\n#[cfg(feature = "spidermonkey")]\nfn f() {}\n'
                '// not yet ported: issue 9\n#[cfg(feature = "spidermonkey")]\nfn g() {}\n'
                '// not yet ported: issue 20\n#[cfg(feature = "spidermonkey")]\nmod m;\n',
                "boa/b.rs": '// not yet ported: 6e\n#[cfg(feature = "spidermonkey")]\nfn h() {}\n'
                # A stub of the library's own: counted, on one line or on several.
                'fn s() { js::boa_stub!("a conversion", "issue 9") }\n'
                'fn t() {\n    js::boa_stub!(\n        "another",\n        "issue 12",\n    )\n}\n'
                # Not a stub: it is in a comment.
                '// js::boa_stub!("in a comment", "issue 9")\n',
                # Not counted: not a marker, or not a file of the crate's own code.
                "c.rs": "// the code that is not yet ported uses this\nfn i() {}\n",
                "d.txt": '// not yet ported: issue 9\njs::boa_stub!("x", "issue 9")\n',
            }.items():
                with open(os.path.join(library, *path.split("/")), "w", encoding="utf-8") as file:
                    file.write(text)
            printed = run_stub_count({}, library)
        self.assertIn("library not yet ported (// not yet ported): 5\n", printed)
        self.assertIn("       2  issue 9\n", printed)
        self.assertIn("       1  issue 20\n", printed)
        self.assertIn("       1  6e\n", printed)
        self.assertIn("       1  issue 6\n", printed)
        self.assertIn(
            "library stubs (js::boa_stub! in the crate's own files): 3\n       2  issue 9\n       1  issue 12\n",
            printed,
        )
        # The total holds the four kinds.
        self.assertIn("total: 8\n", printed)

    def test_every_marker_of_the_crate_names_an_issue_and_has_its_cfg(self) -> None:
        for directory in CRATE_DIRECTORIES:
            if not os.path.isdir(directory):
                continue
            for name in sorted(os.listdir(directory)):
                if not name.endswith(".rs"):
                    continue
                with open(os.path.join(directory, name), encoding="utf-8") as file:
                    lines = file.read().splitlines()
                for number, line in enumerate(lines):
                    if "// not yet ported" not in line:
                        continue
                    with self.subTest(file=name, line=number + 1):
                        self.assertRegex(line.strip(), r"^// not yet ported: (issue \d+|6[ae])$")
                        # The cfg is on the next line, or after other attributes of the same item.
                        following = [text.strip() for text in lines[number + 1 : number + 4]]
                        self.assertIn('#[cfg(feature = "spidermonkey")]', following)
                        # An item inside an item that is left out is left out with it, and not counted again.
                        if line[0].isspace():
                            self.assertFalse(
                                enclosing_item_is_left_out(lines, number),
                                "this marker is inside an item that is left out already: remove it",
                            )

    def test_a_marker_inside_a_left_out_item_is_noticed(self) -> None:
        lines = [
            "// not yet ported: issue 6",
            '#[cfg(feature = "spidermonkey")]',
            "impl<T> Thing<T>",
            "where",
            "    T: Other,",
            "{",
            "    // not yet ported: issue 6",
            '    #[cfg(feature = "spidermonkey")]',
            "    fn inner() {}",
            "}",
            "",
            "impl<T> Free<T> {",
            "    // not yet ported: issue 9",
            '    #[cfg(feature = "spidermonkey")]',
            "    fn inner() {}",
            "}",
        ]
        self.assertTrue(enclosing_item_is_left_out(lines, 6))
        self.assertFalse(enclosing_item_is_left_out(lines, 12))

    def test_the_count_that_the_script_prints_is_the_markers_and_stubs_of_the_crate(self) -> None:
        printed = run_stub_count({}, SCRIPT_BINDINGS)
        match = re.search(r"library not yet ported \(// not yet ported\): (\d+)\n", printed)
        assert match is not None, printed
        stub_match = re.search(r"library stubs \(js::boa_stub! in the crate's own files\): (\d+)\n", printed)
        assert stub_match is not None, printed
        total = 0
        stubs = 0
        for directory in CRATE_DIRECTORIES:
            if os.path.isdir(directory):
                for name in os.listdir(directory):
                    if name.endswith(".rs"):
                        with open(os.path.join(directory, name), encoding="utf-8") as file:
                            text = file.read()
                        total += text.count("// not yet ported: ")
                        # `js::boa_stub!(` outside a comment line; the macro itself is not in these files.
                        stubs += sum(
                            line.count("js::boa_stub!(")
                            for line in text.splitlines()
                            if not line.lstrip().startswith("//")
                        )
        self.assertEqual(total, int(match.group(1)))
        self.assertEqual(stubs, int(stub_match.group(1)))
        # Issue 11 wrote the last of the library's own stubs, so the count is not above 0 any more; what is
        # checked is that the script counts what the files say.
        self.assertGreaterEqual(stubs, 0)


if __name__ == "__main__":
    unittest.main()
