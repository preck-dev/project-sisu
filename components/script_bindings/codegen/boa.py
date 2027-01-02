# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The Boa back end of the binding generator (`run.py --engine boa`).

What it writes is what both engines have, and a stub or a note for the rest
(docs/design/boa-swap/milestone-3.md, decisions D1 to D3 and issue 4):

* **Shared as text.** The enums, dictionaries, union types, callback types and typedefs as Rust types; the
  `...Methods` traits; the constants; and the files of the whole crate (`PrototypeList`, `InheritTypes`,
  `Globals`, `DomTypes`, `InterfaceTypes`, `UnionTypes`, ...) with the bodies that they have for SpiderMonkey.
  The classes of `codegen.py` write them; this back end does not write them again.
* **A stub where a conversion names something that is not on Boa.** The conversions that come with the types
  above (`to_jsval`, `from_jsval`, a dictionary's `new`, a union's `TryConvertTo...`, a callback's calls) are
  written by the same classes. Where the body of one names an item that Boa does not have, the body is
  replaced by `js::boa_stub!("<what>", "<issue>")` (`BoaConversions`). Which items Boa does not have is
  `boa_missing_names.txt`, which comes from `docs/design/boa-swap/measure/names_on_boa.py`. A stub falls
  when the issue that it names writes the conversion, or when the name is added to the stand-in and taken
  off the list.
* **A note where the glue is not written yet.** What is specific to an engine and that Boa does not have yet
  (the entry points of members, the member tables, interface objects, `Wrap`, proxies, ...) is not written,
  and each file says so, one line for each piece: `// boa: not yet written: <what> (issue N)`.
  `docs/design/boa-swap/measure/stub_count.py` counts the stubs and the notes.
"""

from __future__ import annotations

import os
import re
from collections.abc import Sequence
from dataclasses import dataclass
from itertools import groupby
from typing import TYPE_CHECKING, Any, cast

from backend import Backend
from codegen import (
    CONSTRUCT_HOOK_NAME,
    CGConstant,
    CGConstructorEnabled,
    CGDefineDOMInterfaceMethod,
    CGDictionary,
    CGGeneric,
    CGGetConstructorObjectMethod,
    CGGetProtoObjectMethod,
    CGImports,
    CGIndenter,
    CGInterfaceTrait,
    CGIterableMethodGenerator,
    CGList,
    CGMethodCall,
    CGNamespace,
    CGPerSignatureCall,
    CGProxyIndexedGetter,
    CGProxyIndexedSetter,
    CGProxyNamedDeleter,
    CGProxyNamedGetter,
    CGProxyNamedSetter,
    CGSpecializedGetter,
    CGSpecializedMethod,
    CGSpecializedSetter,
    CGThing,
    CGWrapper,
    FakeArgument,
    GetConstructorNameForReporting,
    MemberCondition,
    PropertyDefiner,
    camel_to_upper_snake,
    convertConstIDLValueToJSVal,
    fill,
    getJSToNativeConversionInfo,
    innerContainerType,
    instantiateJSToNativeConversionTemplate,
    methodLength,
    toBindingModuleFileFromDescriptor,
    toBindingNamespace,
    type_needs_auto_root,
    wrapForType,
)
from configuration import MakeNativeName, MemberIsLegacyUnforgeable, MethodType, iteratorNativeType
from rust_text import functions, identifiers

if TYPE_CHECKING:
    from configuration import Configuration, Descriptor, DescriptorProvider
    from WebIDL import (
        IDLAttribute,
        IDLConst,
        IDLConstructor,
        IDLInterfaceMember,
        IDLMaplikeOrSetlikeOrIterableBase,
        IDLMethod,
    )

HERE = os.path.dirname(os.path.abspath(__file__))
MISSING_NAMES = os.path.join(HERE, "boa_missing_names.txt")

# The issue of docs/design/boa-swap/milestone-3.md that writes the conversions of each kind of item.
CONVERSION_ISSUES = {
    "enum": "issue 12",
    "dictionary": "issue 14",
    "union": "issue 15",
    "callback function": "issue 17",
    "callback interface": "issue 17",
}

# The functions of each kind of item that are conversions: the ones that a stub can replace. The rest of the
# text (the type, `Default`, `From`, the traits that only hold the callback) is the same on both engines.
CONVERSION_FUNCTIONS = {
    "enum": r"to_jsval|from_jsval",
    "dictionary": r"new|to_jsobject|to_jsval|from_jsval",
    "union": r"to_jsval|from_jsval|TryConvertTo\w+",
    "callback function": r"new|to_jsval|[A-Z]\w*",
    "callback interface": r"new|to_jsval|[A-Z]\w*",
}

# A line that imports one name by a path: `use crate::utils::find_enum_value;`, with a visibility or not.
SINGLE_USE = re.compile(
    r"^[ \t]*(?:pub(?:\([a-z]+\))? )?use (?:[A-Za-z0-9_]+::)+([A-Za-z0-9_]+);[ \t]*\n", re.MULTILINE
)

# The issues of the milestone, as numbers, so that the latest of several can be found. `6e` is later than all of them.
LATER_THAN_ALL = 99

# The conversions that are stubbed whatever they name. None since issue 17: a callback converts to a JavaScript
# value through its object's pointer (`self.callback().to_jsval(..)`), which the stand-in has a conversion for.
ALWAYS_STUBBED: dict[str, set[str]] = {}


# A buffer source of a dictionary member, as the generator writes the type and the conversion: `typedarray::ArrayBuffer`,
# `typedarray::Float32Array`, ... but not the `Heap...` forms that a union has.
BUFFER_SOURCE_MEMBER = re.compile(r"\btypedarray::(?!Heap)([A-Z]\w*)")


def heap_buffer_members(text: str) -> str:
    """The text of a dictionary with each buffer-source member held as the `Heap...` form of its type.

    SpiderMonkey writes a member as `typedarray::ArrayBuffer`, a pointer that the dictionary's trace reports to
    the tracer. On Boa that type is a bare pointer for what is rooted on the stack (`CustomTrace`, no `Trace`), and
    a dictionary is not on the stack: it is on the heap whenever a callee keeps it (a `RootedTraceableBox`), and a
    bare pointer in it would not keep the buffer alive. `typedarray::HeapArrayBuffer` holds the object in a
    `Heap`, which reports it with the dictionary, as a union's member does and as the `any` and `object` members
    of a dictionary do (`docs/design/boa-swap/milestone-4.md`, issue 2)."""
    return BUFFER_SOURCE_MEMBER.sub(r"typedarray::Heap\1", text)


def load_missing_names(path: str = MISSING_NAMES) -> frozenset[str]:
    """The names that generated code uses and that are not on Boa: one name for each line, `#` begins a comment."""
    names = set()
    with open(path, encoding="utf-8") as file:
        for line in file:
            line = line.split("#", 1)[0].strip()
            if line:
                names.add(line)
    return frozenset(names)


def drop_missing_imports(text: str, missing: frozenset[str]) -> str:
    """`text` without the `use` lines that import a name that is not on Boa.

    The text of an enum, a dictionary or a union imports what its conversions use (an enum's module has
    `use crate::utils::find_enum_value;`). When a stub has replaced those conversions, the import is the one thing
    left that names what Boa does not have, and it fails to compile. A name that is still used after that is
    one that the stub did not cover, and the compiler says so."""
    return SINGLE_USE.sub(lambda match: "" if match.group(1) in missing else match.group(0), text)


def stub_conversions(
    text: str, kind: str, name: str, missing: frozenset[str], forced: dict[str, str] | None = None
) -> str:
    """`text` with the body of each conversion function that names something from `missing` replaced by a stub.
    `forced` names functions that are stubbed whatever they name, with the issue that writes them (the
    conversions of a dictionary that has a member of a type that a later issue writes).

    Since issue 15 the conversions of a union are the shared text. Its buffer sources are `js::typedarray`'s since
    issue 19, and its `WindowProxy` is read by `windowproxy_from_handlevalue` of the crate."""
    issue = CONVERSION_ISSUES[kind]
    forced = forced or {}
    names = re.compile(CONVERSION_FUNCTIONS[kind])
    # From the end, so that the indices of the functions before it stay right.
    for function, start, end in reversed(functions(text, names)):
        names_missing = identifiers(text[start : end + 1]) & missing
        if function in forced:
            stub_issue = forced[function]
        elif names_missing or function in ALWAYS_STUBBED.get(kind, ()):
            stub_issue = issue
        else:
            continue
        what = f"{kind} {name}: {function}"
        text = text[: start + 1] + f'\n    js::boa_stub!("{what}", "{stub_issue}")\n' + text[end:]
    return text


class BoaConversions(CGThing):
    """A type that both engines write, with its conversions stubbed where they name what is not on Boa, or where
    a dictionary has a member of a type that a later issue converts."""

    def __init__(self, kind: str, name: str, thing: CGThing, backend: BoaBackend) -> None:
        CGThing.__init__(self)
        self.kind = kind
        self.name = name
        self.thing = thing
        self.backend = backend

    def define(self) -> str:
        forced = {}
        if self.kind == "dictionary":
            waits = dictionary_issue(getattr(self.thing, "dictionary"))
            if waits is not None:
                forced = {"new": issue_name(waits), "to_jsobject": issue_name(waits)}
        text = self.thing.define()
        if self.kind == "dictionary":
            text = heap_buffer_members(text)
        text = stub_conversions(text, self.kind, self.name, self.backend.missing, forced)
        return drop_missing_imports(text, self.backend.missing)


class WithoutMissingImports(CGThing):
    """A root of the generator's output without the `use` lines of names that are not on Boa (the imports of
    `GenericUnionTypes.rs` are written by `UnionTypes` in `codegen.py`, and name `windowproxy_from_handlevalue` and
    `js::typedarray`, whose users are stubbed)."""

    def __init__(self, thing: CGThing, missing: frozenset[str]) -> None:
        CGThing.__init__(self)
        self.thing = thing
        self.missing = missing

    def define(self) -> str:
        return drop_missing_imports(self.thing.define(), self.missing)


def glue_not_written(descriptor: Descriptor) -> list[tuple[str, str]]:
    """What the Boa back end does not write yet for an interface: (what, issue of the milestone's document)."""
    interface = descriptor.interface
    pieces = []
    if not interface.isCallback():
        # Entry points and member tables: what is written is `CGBoaMembers`'s; the rest of the members stay a
        # note that names the last issue that they wait for (so that a note falls when its last issue is done).
        pieces.extend(members_not_written(descriptor))
    constructor_notes = [constructor_issue(descriptor, ctor) for ctor in constructors_of(descriptor)]
    waiting = [issue for issue in constructor_notes if issue is not None]
    if waiting:
        # The constructors that wait for something are not written: the interface object throws `TypeError`.
        pieces.append(("constructors", issue_name(max(waiting))))
    if descriptor.hasLegacyUnforgeableMembers and not descriptor.isMaybeCrossOriginObject():
        waits = unforgeable_issue(descriptor)
        if waits is not None:
            pieces.append(("unforgeable members", issue_name(waits)))
    if descriptor.isMaybeCrossOriginObject() and descriptor.name not in (
        *SAME_ORIGIN_WRITTEN,
        *CROSS_ORIGIN_PROPERTIES,
    ):
        pieces.append(("members that other origins reach", "6e"))
    return pieces


def has_identity(descriptor: Descriptor) -> bool:
    """Whether a descriptor is an interface with a Rust struct of its own that has a prototype id: the ones that
    `CGIDLInterface` writes `IDLInterface` for (an iterator interface is a generic struct, a namespace has no id)."""
    interface = descriptor.interface
    return (descriptor.concrete or descriptor.hasDescendants()) and not (
        interface.isIteratorInterface() or interface.isNamespace()
    )


def boa_type_ids(config: Configuration, only_interfaces: set[str], generic: bool) -> list[CGThing]:
    """`type_id()` of each top interface (`EventTarget`, say), which SpiderMonkey reads from the `DOMClass` of the
    object's class (`get_dom_class(..).type_id`). Boa has no class: the prototype id of the reflector says which
    interface the object is, and each id has its row in a `match`, whose value is the nested `TypeId` that the
    class's table holds on SpiderMonkey. The values are constants, so each is a `&'static`."""
    descriptors = [d for d in config.getDescriptors(register=True, isCallback=False) if d.name in only_interfaces]
    top_types = [d.name for d in descriptors if d.hasDescendants() and len(d.prototypeChain) == 1]
    hierarchy: dict[str, list[str]] = {}
    for descriptor in descriptors:
        if len(descriptor.prototypeChain) != 1:
            assert descriptor.interface.parent is not None
            hierarchy.setdefault(descriptor.interface.parent.identifier.name, []).append(descriptor.name)

    def type_id_value(descriptor: Descriptor) -> str:
        """The `TypeId` of an interface, from the top enum down: `EventTargetTypeId::Node(NodeTypeId::Element(..))`."""
        chain = descriptor.prototypeChain
        if len(chain) == 1:
            return f"{chain[0]}TypeId::{chain[0]}"
        value = None
        for name, parent in reversed(list(zip(chain[1:], chain))):
            if name in hierarchy:
                variant = f"{name}({value if value is not None else f'{name}TypeId::{name}'})"
            else:
                variant = name
            value = f"{parent}TypeId::{variant}"
        assert value is not None
        return value

    things: list[CGThing] = []
    for base in hierarchy:
        if base not in top_types:
            continue
        rows = "".join(
            f"            id if id == PrototypeList::ID::{d.name} as u16 => &{type_id_value(d)},\n"
            for d in descriptors
            if d.concrete and d.prototypeChain[0] == base and has_identity(d)
        )
        type_line = f"<D: DomTypes> {base}<D>" if generic else base
        things.append(
            CGGeneric(f"""impl {type_line} {{
    /// Which interface the object is, as the nested `TypeId` of the interfaces that derive from `{base}`.
    #[allow(dead_code)]
    pub(crate) fn type_id(&self) -> &'static {base}TypeId {{
        match script_bindings::reflector::DomObject::reflector(self).proto_id() {{
{rows}            _ => unreachable!("an object of `{base}` has the prototype id of an interface that derives from it"),
        }}
    }}
}}

""")
        )
    return things


class CGBoaIteratorIds(CGThing):
    """`PrototypeList::iterator_id`: the id of the iterator interface (`HeadersIterator`) of each interface that has
    an iterable, maplike or setlike declaration (`Headers`), which is not told by the names (the ids are in the
    order of the hierarchy). `IterableIterator` is one generic struct for them all, and its wrapper is made with the
    prototype object of the id that this says (issue 21)."""

    def __init__(self, config: Configuration, protos: list[str]) -> None:
        CGThing.__init__(self)
        self.config = config
        self.protos = protos

    def define(self) -> str:
        rows = []
        for name in self.protos:
            interface = self.config.getDescriptor(name).interface
            if interface.isIteratorInterface():
                iterable = interface.iterableInterface
                assert iterable is not None
                rows.append(f"        ID::{iterable.identifier.name} => ID::{name},\n")
        return f"""
/// The id of the iterator interface of the interface with the id `id`, which has an iterable, maplike or setlike
/// declaration: `ID::HeadersIterator` for `ID::Headers`.
///
/// # Panics
/// If the interface has no iterator interface (it is a compile-time error where this is an associated constant).
pub const fn iterator_id(id: ID) -> ID {{
    match id {{
{"".join(rows)}        _ => panic!("the interface has no iterator interface"),
    }}
}}
"""


class CGBoaPrototypeMakers(CGThing):
    """`RegisterBindings::prototype_maker`: the `GetProtoObject` of each interface, by the id that an object has of
    its interface. An isolated world (issue 2752) wraps objects that were made without it, and has only the id."""

    def __init__(self, config: Configuration) -> None:
        CGThing.__init__(self)
        self.config = config

    def define(self) -> str:
        rows = []
        for d in self.config.getDescriptors(isCallback=False, isNamespace=False, register=True):
            # An inline interface (`GlobalScope`) and one that is not registered (`WindowProxy`) have an id and no
            # prototype object.
            if has_interface_objects(d):
                path = f"GenericBindings::{toBindingModuleFileFromDescriptor(d)}::{toBindingNamespace(d.name)}"
                rows.append(f"        ID::{d.name} => {path}::GetProtoObject::<D>,\n")
        rows.sort()
        return f"""
/// What makes the prototype object, and with it all the objects, of an interface in a realm.
pub type PrototypeMaker = fn(&mut js::context::JSContext, js::rust::HandleObject, js::rust::MutableHandleObject);

/// The `GetProtoObject` of the interface with the id `id`.
///
/// # Panics
/// If the interface has no prototype object: an object of it cannot be wrapped by its id alone.
pub fn prototype_maker<D: DomTypes>(id: u16) -> PrototypeMaker {{
    use crate::codegen::PrototypeList::{{ID, proto_id_to_id}};
    match proto_id_to_id(id) {{
{"".join(rows)}        _ => panic!("the interface {{id}} has no prototype object"),
    }}
}}
"""


class CGAncestors(CGThing):
    """The table of ancestors at the end of `PrototypeList.rs`: for each interface, by id, the interfaces that it
    derives from and itself, and the last id of its descendants. The ids are in depth-first order, so the ids of an
    interface and of all that derive from it are the range `id..=LAST_DESCENDANT[id]`."""

    def __init__(self, config: Configuration, protos: list[str], proto_ranges: dict[str, tuple[int, int]]) -> None:
        CGThing.__init__(self)
        self.protos = protos
        self.proto_ranges = proto_ranges
        self.config = config

    def define(self) -> str:
        chains = []
        for name in self.protos:
            descriptor = self.config.getDescriptor(name)
            chains.append("&[" + ", ".join(f"ID::{ancestor}" for ancestor in descriptor.prototypeChain) + "]")
        last = [str(self.proto_ranges[name][1]) for name in self.protos]
        ancestors = ",\n".join(f"    {chain}" for chain in chains)
        descendants = ", ".join(last)
        return f"""
/// The interfaces that each interface derives from, and itself, root first and by id: `ANCESTORS[ID::Element as
/// usize]` is `[ID::EventTarget, ID::Node, ID::Element]`. A struct that is `Inherits<P>` for a `P` is
/// `ANCESTORS[its id]` with `P` in it.
pub const ANCESTORS: [&[ID]; ID::Last as usize] = [
{ancestors},
];

/// The last id that is an interface or derived from it, by id of the interface. The ids are in depth-first order,
/// so the ids of an interface and of every interface derived from it are `id..=LAST_DESCENDANT[id]`; this is what
/// `derives` and `IDLInterface::PROTO_LAST` say.
pub const LAST_DESCENDANT: [u16; ID::Last as usize] = [{descendants}];

/// The interfaces that the interface with id `id` derives from, and itself.
pub const fn ancestors(id: u16) -> &'static [ID] {{
    ANCESTORS[id as usize]
}}

/// Whether an object with the prototype id `object` is the interface with the id `interface`, or derived from it.
pub const fn derives(object: u16, interface: ID) -> bool {{
    object >= interface as u16 && object <= LAST_DESCENDANT[interface as usize]
}}
"""


class CGBoaIdentity(CGThing):
    """What one interface says about itself, for `js::dom` and for `Castable`: the check that its first field is
    its parent, `IDLInterface`, and the three traits of `js::dom` (`DomObject` with `derives` over the range of
    descendants, `HasPrototype`, `PrototypeInitializer`). The sub-crates' versions have the last three only."""

    def __init__(self, descriptor: Descriptor, generic: bool) -> None:
        CGThing.__init__(self)
        self.descriptor = descriptor
        self.generic = generic

    def define(self) -> str:
        import codegen

        descriptor = self.descriptor
        interface = descriptor.interface
        name = interface.identifier.name
        first, last = codegen._proto_ranges[name]
        parts = []
        decl, ty = ("<D: DomTypes>", f"{name}<D>") if self.generic else ("", name)
        if descriptor.concrete:
            parts.append(codegen.CGAssertInheritance(descriptor, generic=self.generic).define())
        # The sub-crates' version is the same text with the type generic over `D` (what `CGIDLInterface` writes for a
        # sub-crate on SpiderMonkey, with the interface chain's check in place of the class's: Boa has no class).
        parts.append(f"""
impl{decl} IDLInterface for {ty} {{
    #[inline]
    fn derives(class: &'static DOMClass) -> bool {{
        class.interface_chain[{descriptor.prototypeDepth}] == PrototypeList::ID::{name}
    }}

    const PROTO_ID: PrototypeList::ID = PrototypeList::ID::{name};

    const PROTO_FIRST: u16 = {first};
    const PROTO_LAST: u16 = {last};
}}
""")
        # What `#[dom_struct]` wrote for the interface (`script_bindings::reflector::HasPrototype`) must say the same id.
        # A free `const` has no `D`, so a sub-crate's version is checked where it is made for a `D`: in `set_proto_id`,
        # which every object that is made calls.
        prototype_check = (
            f"<{ty} as script_bindings::reflector::HasPrototype>::PROTOTYPE_ID as u16"
            f" == PrototypeList::ID::{name} as u16"
        )
        if self.generic:
            set_proto_check = f"        const {{ assert!({prototype_check}) }};\n"
            const_check = ""
        else:
            set_proto_check = ""
            const_check = f"""
// What `#[dom_struct]` wrote for `{name}` (`script_bindings::reflector::HasPrototype`) says the same id.
const _: () = assert!(
    {prototype_check}
);
"""
        parts.append(f"""
// SAFETY: `#[dom_struct]` makes `{name}` `#[repr(C)]` with its parent, or the reflector, first; the check above
// (`__assert_parent_type`) makes the compiler say if that is not so. The ids `{first}..={last}` are `{name}` and
// every interface that derives from it, and no other: they are in depth-first order (`PrototypeList::ANCESTORS`).
#[allow(unsafe_code)]
unsafe impl{decl} js::dom::DomObject for {ty} {{
    type ReflectorType = <{ty} as script_bindings::reflector::DomObject>::ReflectorType;

    #[inline]
    fn reflector(&self) -> &js::dom::Reflector<Self::ReflectorType> {{
        <{ty} as script_bindings::reflector::DomObject>::reflector(self)
    }}

    #[inline]
    fn derives(proto_id: u16) -> bool {{
        ({first}..={last}).contains(&proto_id)
    }}
}}

impl{decl} js::dom::HasPrototype for {ty} {{
    const PROTOTYPE_ID: u16 = PrototypeList::ID::{name} as u16;
}}

impl{decl} js::dom::PrototypeInitializer for {ty} {{
    #[inline]
    fn set_proto_id(&mut self, id: u16) {{
{set_proto_check}        <{ty} as script_bindings::reflector::PrototypeInitializer>::set_proto_id(
            self,
            PrototypeList::proto_id_to_id(id),
        );
    }}
}}
{const_check}""")
        return "".join(parts)


class CGBoaInherits(CGThing):
    """`Inherits<P>` for each ancestor `P` of an interface: `P` starts the struct (the check of `CGBoaIdentity`, at
    each step of the chain), and an object that says it is of `P` is of this interface if its prototype id is in
    the range of this interface's descendants."""

    def __init__(self, descriptor: Descriptor, generic: bool) -> None:
        CGThing.__init__(self)
        self.descriptor = descriptor
        self.generic = generic

    def define(self) -> str:
        descriptor = self.descriptor
        name = descriptor.name
        decl, ty = ("<D: DomTypes>", f"{name}<D>") if self.generic else ("", name)
        parts = []
        for ancestor in descriptor.prototypeChain[:-1]:
            parent = f"D::{ancestor}" if self.generic else ancestor
            parts.append(f"""
// SAFETY: `{name}` starts with `{ancestor}`, through its parents, each of which starts with its own parent; and
// `derives` is true for the ids of `{name}` and of what derives from it.
#[allow(unsafe_code)]
unsafe impl{decl} js::dom::Inherits<{parent}> for {ty} {{
    #[inline]
    fn is_instance(parent: &{parent}) -> bool {{
        <{ty} as js::dom::DomObject>::derives(
            script_bindings::reflector::DomObject::reflector(parent).proto_id(),
        )
    }}
}}
""")
        return "".join(parts)


# What each issue is about, for the note of an interface that still has members waiting for it.
ISSUE_FEATURES = {
    LATER_THAN_ALL: "other origins",
}


def issue_name(issue: int) -> str:
    return "6e" if issue == LATER_THAN_ALL else f"issue {issue}"


def type_issue(type: Any, provider: DescriptorProvider | None, allow_undefined: bool = False) -> int | None:
    """The issue that writes the conversion of `type` in an entry point, or `None` if step a does: a boolean, a
    number, a string, an interface of the DOM, or one of them nullable (and `undefined` for a result)."""
    if allow_undefined and type.isUndefined():
        return None
    if type.isObservableArray():
        # Since issue 20: the attribute's own entry points (`BoaObservableArrays`) convert each item as the
        # conversion of the element type does, so the array waits for what its element type waits for.
        return type_issue(type.inner, provider)
    if type.isSequence() or type.isRecord():
        # Since issue 15: a sequence is read through the iterator protocol and written as an array, a record
        # through the own keys of an object; each waits for what its members wait for.
        return type_issue(innerContainerType(type), provider)
    if type.isUnion():
        # Since issue 15: the conversion of a union is the shared text, and a union waits for the latest issue
        # that one of its members waits for (the conversion of that member is a stub in `GenericUnionTypes.rs`).
        issues = [type_issue(member, provider, allow_undefined=True) for member in type.unroll().flatMemberTypes]
        found = [issue for issue in issues if issue is not None]
        return max(found) if found else None
    if type.isAny() or type.isObject():
        # Since issue 15: a handle, or a slot that the owner traces.
        return None
    if type.isPromise():
        # Since issue 18: the conversion is the embedder's `D::Promise` (`FromJSValConvertible` of its
        # `StackRoot`, which is `Promise.resolve` of the value), the same text on both engines.
        return None
    if type.isCallback():
        # Since issue 17: a callback function is `new` (`create_callback_rooted`) of the shared text, taken if
        # `IsCallable` says so, and called through `call_setup` and the stand-in's `Call`.
        return None
    if type.isDictionary():
        return dictionary_issue(type.unroll().inner, provider)
    if type.isSpiderMonkeyInterface() or type.isBufferSource():
        # Since issue 19: `js::typedarray` is the stand-in's, over Boa's array buffers, and the conversions are
        # the shared text. A union with a buffer source among its members waits for what its others wait for.
        return None
    if type.isEnum() or (type.isPrimitive() and not type.isUndefined()):
        # An enum, and an integer with `[Clamp]` or `[EnforceRange]` too, since issue 12.
        return None
    if type.isDOMString() or type.isUSVString() or type.isByteString():
        return None
    if type.isGeckoInterface():
        inner = type.unroll().inner
        if inner.isCallback():
            # A callback interface (since issue 17), like a callback function.
            return None
        # Since issue 21: an iterator interface is the result of `entries()` and the like, which is
        # `IterableIterator`'s own wrapper (`to_jsval` of the root), and cannot be named in WebIDL, so no argument
        # or member of a dictionary has it.
        return None
    # Every type of the 589 files is one of the above. A type that is not says so here, where the back end is
    # asked about it, and not as a stub with the label of an issue that is done.
    raise TypeError(f"the Boa back end does not know which issue converts the type {type}")


def dictionary_issue(dictionary: Any, provider: DescriptorProvider | None = None) -> int | None:
    """The issue that writes the conversions of a dictionary, or `None` if issue 14 has: the latest issue that a
    member of it or of an ancestor waits for."""
    issues: list[int | None] = []
    while dictionary is not None:
        for member in dictionary.members:
            issues.append(type_issue(member.type, provider))
        dictionary = dictionary.parent
    found = [issue for issue in issues if issue is not None]
    return max(found) if found else None


# The interfaces with members that another origin may reach whose members are written, for script of the same origin
# only. A `Location` object has the handler that refuses every other origin (`create_window_checked_handler`).
SAME_ORIGIN_WRITTEN = ("Window", "Location")


def unforgeable_issue(descriptor: Descriptor) -> int | None:
    """The issue that gives the objects of an interface their `[LegacyUnforgeable]` members, or `None` if issue 16
    (or, for a proxy, issue 20) does: an interface of ordinary objects, which `js::dom`'s `wrap` copies the holder's
    properties to, and an interface of proxies (`Document`), whose target is such an ordinary object and holds
    them, which is where script's own properties go as well. The other places that the members would go are not
    those issues': what other origins can reach (`DissimilarOriginWindow`; `Location` has a holder
    since issue 3 of milestone 5), which has no
    holder at all, as `CGPrototypeJSClass` says. The global object of a `Window` is the exception (issue 18 of
    milestone 4): its own `Wrap` defines the members on it with `define_global_properties` and copies nothing from
    a holder, so the `[LegacyUnforgeable]` members of `Window` that other origins cannot reach (`document`) are
    written, and so are the ones that are `[CrossOriginReadable]`, for script of the same origin (`window`,
    `location`, `top`)."""
    if descriptor.interface.hasCrossOriginMembers and not (descriptor.isGlobal() or descriptor.name == "Location"):
        return LATER_THAN_ALL
    return None


def member_trivial_condition(descriptor: Descriptor, member: IDLInterfaceMember) -> bool:
    """Whether a member has no condition of its own: no preference, function or secure context, and it is exposed
    where its interface is (which the interface's own condition says, issue 10)."""
    from codegen import PropertyDefiner

    if PropertyDefiner.getStringAttr(member, "Pref") or PropertyDefiner.getStringAttr(member, "Func"):
        return False
    if member.getExtendedAttribute("SecureContext"):
        return False
    exposed = getattr(member, "exposureSet", None)
    return exposed is None or exposed == descriptor.interface.exposureSet


# HTML's `CrossOriginProperties`, in the order that `[[OwnPropertyKeys]]` gives them.
CROSS_ORIGIN_WINDOW = (
    "window",
    "self",
    "location",
    "close",
    "closed",
    "focus",
    "blur",
    "frames",
    "length",
    "top",
    "opener",
    "parent",
    "postMessage",
)
CROSS_ORIGIN_PROPERTIES = {
    "Window": CROSS_ORIGIN_WINDOW,
    "DissimilarOriginWindow": CROSS_ORIGIN_WINDOW,
    "Location": ("href", "replace"),
}


def is_cross_origin_written(descriptor: Descriptor, member: IDLInterfaceMember) -> bool:
    """Whether a realm of another origin reaches a member of a window or a `Location`: it is in the interface's
    `CROSS_ORIGIN_PROPERTIES`, and the entry points that such a realm is given do not ask whether `this` may be
    reached. The list of names and the IDL's attributes must both say so."""
    if member.identifier.name not in CROSS_ORIGIN_PROPERTIES.get(descriptor.name, ()):
        return False
    if member.isMethod():
        return member.getExtendedAttribute("CrossOriginCallable") is not None
    return member.isAttr() and (cross_origin_get(member) or cross_origin_set(member))


def cross_origin_get(attr: IDLInterfaceMember) -> bool:
    return attr.getExtendedAttribute("CrossOriginReadable") is not None


def cross_origin_set(attr: IDLInterfaceMember) -> bool:
    return attr.getExtendedAttribute("CrossOriginWritable") is not None


def cross_origin_members(descriptor: Descriptor) -> list[IDLInterfaceMember]:
    prototype, unforgeable = prototype_members(descriptor), unforgeable_members(descriptor)
    members = [*prototype[0], *prototype[1], *unforgeable[0], *unforgeable[1]]
    order = CROSS_ORIGIN_PROPERTIES.get(descriptor.name, ())
    found = {}
    for member in members:
        if is_cross_origin_written(descriptor, member):
            found.setdefault(member.identifier.name, member)
    return [found[name] for name in order if name in found]


def cross_origin_row(descriptor: Descriptor, member: IDLInterfaceMember) -> str:
    """The row of `CROSS_ORIGIN_PROPERTIES` for a member."""
    if member.isMethod():
        method = cast("IDLMethod", member)
        name = property_name(method)
        kind = (
            "js::dom::CrossOriginKind::Operation {\n"
            f"                length: {methodLength(method)},\n"
            f"                function: {entry_name(method)}::<D>,\n"
            "            }"
        )
    else:
        name = member.identifier.name
        internal = descriptor.internalNameFor(name)
        get = f"Some(get_{internal}::<D>)" if cross_origin_get(member) else "None"
        put = f"Some(set_{internal}::<D>)" if cross_origin_set(member) else "None"
        kind = (
            "js::dom::CrossOriginKind::Attribute {\n"
            f"                get: {get},\n"
            f"                set: {put},\n"
            "            }"
        )
    return (
        "        js::dom::CrossOriginProperty {\n"
        f'            name: "{name}",\n'
        f"            kind: {kind},\n"
        "        },\n"
    )


def same_origin_member_is_written(descriptor: Descriptor, member: IDLInterfaceMember) -> bool:
    """Whether a member that another origin may reach is written, for script of the same origin only: those of
    `Window` and `Location` (milestone 5, decision D3). The window proxy and the handler of a `Location` refuse
    every other origin (`js::dom::check_window_access`), apart from what `CROSS_ORIGIN_PROPERTIES` names."""
    return descriptor.name in SAME_ORIGIN_WRITTEN


def attribute_issue(descriptor: Descriptor, attr: IDLAttribute) -> int | None:
    """The issue that writes the getter and the setter of an attribute, or `None` if step a does. Everything of
    issue 13 is written: a static attribute, `[PutForwards]`, `[Replaceable]`, `[LegacyLenientSetter]` and
    `[LegacyLenientThis]`. `[Cached]` and `[StoreInSlot]` are not a reason to wait: they put the value in a slot
    for SpiderMonkey's JIT to read, and the getter that the generator writes does not read it (only an observable
    array's getter does), so on Boa the attribute is an ordinary one."""
    provider = descriptor.config.getDescriptorProvider()
    issues: list[int | None] = [type_issue(attr.type, provider)]
    if MemberIsLegacyUnforgeable(attr, descriptor):
        issues.append(unforgeable_issue(descriptor))
    cross_origin = attr.getExtendedAttribute("CrossOriginReadable") or attr.getExtendedAttribute("CrossOriginWritable")
    if (
        cross_origin
        and not same_origin_member_is_written(descriptor, attr)
        and not is_cross_origin_written(descriptor, attr)
    ):
        issues.append(LATER_THAN_ALL)
    found = [issue for issue in issues if issue is not None]
    return max(found) if found else None


def method_issue(descriptor: Descriptor, method: IDLMethod) -> int | None:
    """The issue that writes the entry point of an operation, or `None` if step a does. A stringifier, a static
    operation and the default `toJSON` are written (issue 13); the default `toJSON` waits for what its
    attributes, and those of the ancestors that have one, wait for."""
    provider = descriptor.config.getDescriptorProvider()
    issues: list[int | None] = []
    if method.isDefaultToJSON():
        issues.append(default_to_json_issue(descriptor))
    if MemberIsLegacyUnforgeable(method, descriptor):
        issues.append(unforgeable_issue(descriptor))
    if (
        method.getExtendedAttribute("CrossOriginCallable")
        and not same_origin_member_is_written(descriptor, method)
        and not is_cross_origin_written(descriptor, method)
    ):
        issues.append(LATER_THAN_ALL)
    # `[Throws]`, optional, default and variadic arguments, and overloads are written since issue 12.
    for result, arguments in method.signatures():
        issues.append(type_issue(result, provider, allow_undefined=True))
        for argument in arguments:
            issues.append(type_issue(argument.type, provider))
    found = [issue for issue in issues if issue is not None]
    return max(found) if found else None


def json_attributes(descriptor: Descriptor) -> list[IDLAttribute]:
    """The attributes that `CollectJSONAttributes` of an interface that has the default `toJSON` reads, in the
    order of the interface's members (SpiderMonkey's `CGCollectJSONAttributesMethod`): the attributes that are
    not static and whose type is a JSON type."""
    return [m for m in descriptor.interface.members if m.isAttr() and not m.isStatic() and m.type.isJSONType()]


def json_chain(descriptor: Descriptor) -> list[Descriptor]:
    """The descriptors whose attributes the default `toJSON` of an interface collects, the oldest ancestor first
    and the interface itself last (SpiderMonkey's `CGDefaultToJSONMethod` builds the list from the interface up
    and walks it in reverse): the interface and each ancestor that has the default `toJSON` of its own."""
    chain = [descriptor]
    interface = descriptor.interface.parent
    while interface:
        parent = descriptor.getDescriptor(interface.identifier.name)
        if parent.hasDefaultToJSON:
            chain.append(parent)
        interface = interface.parent
    return chain[::-1]


def collect_json_issue(descriptor: Descriptor) -> int | None:
    """The issue that writes `CollectJSONAttributes` of an interface: the latest that one of the attributes that
    it collects waits for."""
    found = [issue for issue in (attribute_issue(descriptor, a) for a in json_attributes(descriptor)) if issue]
    return max(found) if found else None


def default_to_json_issue(descriptor: Descriptor) -> int | None:
    """The issue that writes the default `toJSON` of an interface: the latest that the attributes of the interface
    or of an ancestor that has the default `toJSON` wait for."""
    found = [issue for issue in (collect_json_issue(d) for d in json_chain(descriptor)) if issue]
    return max(found) if found else None


def constructors_of(descriptor: Descriptor) -> list[IDLConstructor]:
    """The constructor of an interface and its legacy factory functions: what script can call with `new` on the
    interface object and on the global. Only an interface that has an interface object has them."""
    interface = descriptor.interface
    if not interface.hasInterfaceObject() or interface.isCallback() or interface.isNamespace():
        return []
    ctor = interface.ctor()
    return ([ctor] if ctor else []) + list(interface.legacyFactoryFunctions)


def constructor_issue(descriptor: Descriptor, ctor: IDLConstructor) -> int | None:
    """The issue that writes the entry point of a constructor or a factory function, or `None` if issue 11 does:
    since issue 12 that is every constructor whose arguments are of the types that step a converts, with
    optional, default and variadic arguments and overloads written as for an operation (`BoaMethodCall`). An error
    that the constructor returns (`Fallible`) is handled here: `DomHelpers::throw_dom_exception` makes the exception,
    as it does for SpiderMonkey. An `[HTMLConstructor]` has no arguments and nothing to convert."""
    if ctor.isHTMLConstructor():
        return None
    provider = descriptor.config.getDescriptorProvider()
    issues: list[int | None] = []
    for _result, arguments in ctor.signatures():
        for argument in arguments:
            issues.append(type_issue(argument.type, provider))
    found = [issue for issue in issues if issue is not None]
    return max(found) if found else None


def written_constructors(descriptor: Descriptor) -> list[IDLConstructor]:
    """The constructors that `CGBoaConstructor` writes: the ones that no later issue is needed for."""
    return [ctor for ctor in constructors_of(descriptor) if constructor_issue(descriptor, ctor) is None]


def constructor_name(ctor: IDLConstructor) -> str:
    """The name of the entry point of a constructor, as SpiderMonkey's hook is named: `_constructor` for the
    interface's own and `_constructor_<Name>` for a factory function."""
    if ctor.identifier.name == "constructor":
        return CONSTRUCT_HOOK_NAME
    return f"{CONSTRUCT_HOOK_NAME}_{ctor.identifier.name}"


class CGBoaConstructor(CGThing):
    """The entry point of a constructor, `new Foo(…)` (and of a legacy factory function, `new Image(…)`).

    Boa passes `new.target` as the `this` of a native function that is called with `new`, and `undefined` as the
    `this` of one that is called without it, so the function is a constructor that treats `this` as `new.target`:
    `generic_constructor` throws `TypeError` if it is not an object. For `[HTMLConstructor]` the work is
    `DomHelpers::call_html_constructor` (the custom element registry is `script`'s). For the rest it is
    `call_default_constructor`, which finds the prototype of `new.target` (`get_desired_proto`) and calls the
    interface's `Constructor` (the factory function's own method) with it as `proto: Option<HandleObject>`, after
    the check of the number of arguments and the conversion of each, as SpiderMonkey's `CGClassConstructHook` and
    `CGMethodCall` write them.
    """

    def __init__(self, descriptor: Descriptor, ctor: IDLConstructor) -> None:
        CGThing.__init__(self)
        self.descriptor = descriptor
        self.ctor = ctor

    def define(self) -> str:
        descriptor, ctor = self.descriptor, self.ctor
        reported = GetConstructorNameForReporting(descriptor, ctor)
        proto_id = f"PrototypeList::ID::{MakeNativeName(descriptor.name)}"
        global_root = "let global = D::GlobalScope::from_current_realm(&mut CurrentRealm::assert(cx));"
        if ctor.isHTMLConstructor():
            used = "0"
            body = (
                f"{global_root}\n"
                f"<D as DomHelpers<D>>::call_html_constructor::<D::{descriptor.name}>(\n"
                f"    cx,\n"
                f"    new_target,\n"
                f"    &global,\n"
                f"    {proto_id},\n"
                f"    CreateInterfaceObjects::<D>,\n"
                f"    rval,\n"
                f")"
            )
        else:
            used = arguments_used(ctor)
            exposure = list(descriptor.interface.exposureSet)
            global_argument = f"global.downcast::<D::{exposure[0]}>().unwrap()" if len(exposure) == 1 else "global"
            native = MakeNativeName(descriptor.binaryNameFor(ctor.identifier.name, True))
            call = (
                BoaMethodCall(native, descriptor, ctor, args_pre=[global_argument, "Some(desired_proto)"], static=True)
                .define()
                .lstrip("\n")
            )
            inner = CGIndenter(CGGeneric(f"let argc = args.argc();\n{call}"), 4).define()
            body = (
                f"{global_root}\n"
                f"call_default_constructor::<D::GlobalScope>(\n"
                f"    cx,\n"
                f"    new_target,\n"
                f"    &global,\n"
                f"    {proto_id},\n"
                f"    CreateInterfaceObjects::<D>,\n"
                f"    |cx: &mut JSContext, global: &D::GlobalScope, desired_proto: HandleObject| {{\n"
                f"{inner}\n"
                f"    }},\n"
                f")"
            )
        return (
            f"fn {constructor_name(ctor)}<D: DomTypes>{ENTRY_SIGNATURE} {{\n"
            f'    generic_constructor(this, args, context, "{reported}", {used}, |cx, new_target, args, rval| {{\n'
            f"{CGIndenter(CGGeneric(body), 8).define()}\n"
            f"    }})\n"
            f"}}\n"
        )


def has_entry_points(descriptor: Descriptor) -> bool:
    """Whether the Boa back end writes entry points and a member table for an interface: not for a callback
    interface (it has no members of its own that script calls). An iterator interface has them (`next`, issue 21),
    a namespace's members are all static (the table is `STATIC_MEMBERS`, which `NamespaceInit` takes), and a
    global's are the properties of its global object (`MEMBERS`, which `Wrap` defines on it; issue 22)."""
    return not descriptor.interface.isCallback()


def prototype_members(descriptor: Descriptor) -> tuple[list[IDLMethod], list[IDLAttribute]]:
    """The operations and the attributes that go in the member table, each in the order of SpiderMonkey's
    `MethodDefiner` and `AttrDefiner` (the methods, then the attributes; not static, not unforgeable). The
    stringifier is the last method, as `MethodDefiner` appends its `toString`; the methods of a maplike, setlike
    or iterable declaration and the `@@iterator` of an indexed getter come before it (issue 21)."""
    interface = descriptor.interface
    methods = [
        m
        for m in interface.members
        if m.isMethod()
        and not m.isStatic()
        and not m.isIdentifierLess()
        and not MemberIsLegacyUnforgeable(m, descriptor)
    ]
    stringifier = descriptor.operations["Stringifier"]
    if stringifier and not MemberIsLegacyUnforgeable(stringifier, descriptor):
        methods.append(stringifier)
    attrs = [
        m for m in interface.members if m.isAttr() and not m.isStatic() and not MemberIsLegacyUnforgeable(m, descriptor)
    ]
    return methods, attrs


@dataclass(frozen=True)
class IterationRow:
    """A row of the member table that makes an interface iterable and that is not an operation of its own: the
    `name` of the property, a function of `%Array.prototype%` (`array`) or another name of an operation that the
    table has (`target`), and the member of the interface whose condition the row has."""

    name: str
    target: str
    length: int
    array: bool
    attributes: str
    member: IDLInterfaceMember | None


def array_methods(descriptor: Descriptor) -> list[IterationRow]:
    """What an interface has of `%Array.prototype%` (WebIDL's "value iterator" and "indexed property getter",
    which SpiderMonkey's `MethodDefiner` writes with the self-hosted names `$ArrayValues`, `ArrayKeys`,
    `ArrayEntries` and `ArrayForEach`): `[Symbol.iterator]` for an interface with an indexed getter, which is not
    enumerable, then `keys`, `values`, `entries` and `forEach` for a value iterable, which are, each the function
    of `%Array.prototype%` and not a copy of it."""
    interface = descriptor.interface
    rows = []
    if descriptor.supportsIndexedProperties():
        rows.append(IterationRow("@@iterator", "values", 0, True, "HIDDEN_OPERATION", None))
    like = interface.maplikeOrSetlikeOrIterable
    if like and like.isIterable() and like.isValueIterator():
        for name, length in (("keys", 0), ("values", 0), ("entries", 0), ("forEach", 1)):
            rows.append(IterationRow(name, name, length, True, "OPERATION", like))
    return rows


def method_aliases(descriptor: Descriptor) -> list[IterationRow]:
    """The operations that have `[Alias=@@iterator]` (the generator gives it to `entries` of a pair iterable and
    of a maplike, and to `values` of a setlike): another row of the same function object."""
    methods, _ = prototype_members(descriptor)
    rows = []
    for method in methods:
        for alias in method.aliases:
            assert alias == "@@iterator", f"{alias}: the Boa back end writes the alias of an iterable only"
            rows.append(IterationRow(alias, method.identifier.name, 0, False, "HIDDEN_OPERATION", method))
    return rows


def unforgeable_members(descriptor: Descriptor) -> tuple[list[IDLMethod], list[IDLAttribute]]:
    """The operations and the attributes that are `[LegacyUnforgeable]` and have a holder: those of a concrete
    interface (`hasLegacyUnforgeableMembers`; the members of one that is abstract are in no table, as for
    SpiderMonkey). Each is in the order of SpiderMonkey's `MethodDefiner` and `AttrDefiner` for them."""
    if not descriptor.hasLegacyUnforgeableMembers:
        return [], []
    interface = descriptor.interface
    methods = [
        m
        for m in interface.members
        if m.isMethod() and not m.isStatic() and not m.isIdentifierLess() and MemberIsLegacyUnforgeable(m, descriptor)
    ]
    stringifier = descriptor.operations["Stringifier"]
    if stringifier and MemberIsLegacyUnforgeable(stringifier, descriptor):
        methods.append(stringifier)
    attrs = [
        m for m in interface.members if m.isAttr() and not m.isStatic() and MemberIsLegacyUnforgeable(m, descriptor)
    ]
    return methods, attrs


def static_members(descriptor: Descriptor) -> tuple[list[IDLMethod], list[IDLAttribute]]:
    """The static operations and attributes of an interface, which are properties of its interface object and go
    in `BindingTables::STATIC_MEMBERS`, in the order of SpiderMonkey's `static_methods` and `static_attrs`: the
    operations, then the attributes (issue 13). A callback interface, a namespace and a global have none that the
    Boa back end writes yet (`has_entry_points`)."""
    interface = descriptor.interface
    if not has_entry_points(descriptor) or not interface.hasInterfaceObject():
        return [], []
    methods = [m for m in interface.members if m.isMethod() and m.isStatic()]
    attrs = [m for m in interface.members if m.isAttr() and m.isStatic()]
    return methods, attrs


def has_static_members(descriptor: Descriptor) -> bool:
    """Whether the Boa back end writes a table of static members for an interface: one that has any member that
    no later issue is needed for."""
    methods, attrs = static_members(descriptor)
    return any(method_issue(descriptor, m) is None for m in methods) or any(
        attribute_issue(descriptor, a) is None for a in attrs
    )


def unscopable_names(descriptor: Descriptor) -> list[str]:
    """The names of the members that have `[Unscopable]`, in the order of the interface's members (SpiderMonkey's
    `unscopableNames`): the operations and the attributes, which `Symbol.unscopables` of the prototype object
    has. A callback interface and a namespace have no prototype object."""
    interface = descriptor.interface
    if interface.isCallback() or interface.isNamespace():
        return []
    names = []
    for m in interface.members:
        if m.isMethod() and (not m.isIdentifierLess() or m == descriptor.operations["Stringifier"]):
            if m.getExtendedAttribute("Unscopable"):
                assert not m.isStatic()
                names.append(m.identifier.name)
        elif m.isAttr() and m.getExtendedAttribute("Unscopable"):
            assert not m.isStatic()
            names.append(m.identifier.name)
    return names


def rust_string(text: str) -> str:
    """A name as a Rust string literal: the names of members and aliases are identifiers, which need no escape."""
    assert text.isidentifier(), text
    return f'"{text}"'


def written_unforgeable_members(descriptor: Descriptor) -> tuple[list[IDLMethod], list[IDLAttribute]]:
    """The unforgeable members that step i writes: the ones that no later issue is needed for."""
    methods, attrs = unforgeable_members(descriptor)
    return (
        [m for m in methods if method_issue(descriptor, m) is None],
        [a for a in attrs if attribute_issue(descriptor, a) is None],
    )


def members_not_written(descriptor: Descriptor) -> list[tuple[str, str]]:
    """The note for the members of an interface that step a does not write: one, with the last of the issues that
    the members wait for, or none if every member is written."""
    if not has_entry_points(descriptor):
        # A callback interface has no entry points on either engine.
        return []
    methods, attrs = prototype_members(descriptor)
    unforgeable_methods, unforgeable_attrs = unforgeable_members(descriptor)
    static_methods, static_attrs = static_members(descriptor)
    needs: set[int] = set()
    for method in [*methods, *unforgeable_methods, *static_methods]:
        issue = method_issue(descriptor, method)
        if issue is not None:
            needs.add(issue)
    for attr in [*attrs, *unforgeable_attrs, *static_attrs]:
        issue = attribute_issue(descriptor, attr)
        if issue is not None:
            needs.add(issue)
    # Members that are not in a table at all: the unforgeable ones of an interface that has no holder (an abstract
    # one has none, which is as SpiderMonkey has it; one that waits for something else says so in its own note).
    if not needs:
        return []
    features = ", ".join(ISSUE_FEATURES[issue] for issue in sorted(needs))
    return [(f"entry points and member tables of the members that need {features}", issue_name(max(needs)))]


class BoaIterableMethodGenerator(CGIterableMethodGenerator):
    """`CGIterableMethodGenerator` for Boa (issue 21): `entries`, `keys` and `values` are the same text (an
    `IterableIterator` of the object, made in the current realm); `forEach` is written again. It calls the function
    that script gave with the value, the key and the object that `forEach` was called on, in a loop that asks the
    object's length at each step, so that a callback that adds or removes entries is seen (WebIDL's `forEach`).
    What differs from SpiderMonkey's text: the entry point is not `unsafe` and has no `_obj` (the wrapper of
    `this` is the reflector's), so the unsafe calls are marked.

    `CGMaplikeOrSetlikeMethodGenerator` makes `forEach` of a maplike or setlike with `CGIterableMethodGenerator`
    (by its name in `codegen.py`), so `BoaPerSignatureCall` points that name here, as `BoaMethodCall` points
    `CGPerSignatureCall` at its own class, while it is made."""

    def __init__(self, descriptor: Descriptor, iterable: IDLMaplikeOrSetlikeOrIterableBase, methodName: str) -> None:
        if methodName != "forEach":
            # The realm is a guard with a destructor on Boa (`CurrentRealm::assert` takes the context, and the
            # result is converted with the same context afterwards), so it ends before the conversion.
            CGGeneric.__init__(
                self,
                fill(
                    """
                    let result = {
                      let mut realm = CurrentRealm::assert(cx);
                      ${iterClass}::new(&mut realm, this, IteratorType::${itrMethod})
                    };
                    """,
                    iterClass=iteratorNativeType(descriptor, True),
                    itrMethod=methodName.title(),
                ),
            )
            return
        CGGeneric.__init__(
            self,
            fill(
                """
                if !unsafe { IsCallable(arg0) } {
                  throw_type_error(cx, c"Argument 1 of ${ifaceName}.forEach is not callable.");
                  return false;
                }
                rooted!(&in(cx) let arg0 = ObjectValue(arg0));
                rooted!(&in(cx) let mut call_arg1 = UndefinedValue());
                rooted!(&in(cx) let mut call_arg2 = UndefinedValue());
                rooted!(&in(cx) let mut this_slot = UndefinedValue());
                // The wrapper of the current realm's world: a DOM struct's own `to_jsval` is the page world's.
                DomRoot::from_ref(this).to_jsval(cx, this_slot.handle_mut());
                rooted!(&in(cx) let mut ignoredReturnVal = UndefinedValue());

                // This has to be a while loop since get_iterable_length() may change during
                // the callback, and we need to avoid iterator invalidation.
                //
                // It is possible for this to loop infinitely, but that matches the spec
                // and other browsers.
                //
                // https://heycam.github.io/webidl/#es-forEach
                let mut i = 0;
                while i < (*this).get_iterable_length(cx) {
                  (*this).get_value_at_index(cx, i).to_jsval(cx, call_arg1.handle_mut());
                  (*this).get_key_at_index(cx, i).to_jsval(cx, call_arg2.handle_mut());
                  // The values are rooted by the slots above and by `this`, so the array of their bits is enough.
                  let call_args = [call_arg1.handle().get(), call_arg2.handle().get(), this_slot.handle().get()];
                  let call_args_handle = HandleValueArray::from_slice(&call_args);
                  if !unsafe { Call(cx, arg1, arg0.handle(), &call_args_handle,
                           ignoredReturnVal.handle_mut()) } {
                    return false;
                  }

                  i += 1;
                }

                let result = ();
                """,
                ifaceName=descriptor.interface.identifier.name,
            ),
        )


class BoaPerSignatureCall(CGPerSignatureCall):
    """`CGPerSignatureCall` for the Boa entry points of step a: the arguments are handles that the library's
    `Arguments` gives (`args.get(i)`), and the result is converted into `rval`, a handle to a rooted slot."""

    def __init__(self, *args: Any, **kwargs: Any) -> None:
        # The methods of an iterable, maplike or setlike declaration are written inside the constructor of the
        # base class, by `CGIterableMethodGenerator` (see `BoaIterableMethodGenerator`).
        import codegen

        original = codegen.CGIterableMethodGenerator
        codegen.CGIterableMethodGenerator = BoaIterableMethodGenerator  # ty: ignore[invalid-assignment]
        try:
            CGPerSignatureCall.__init__(self, *args, **kwargs)
        finally:
            codegen.CGIterableMethodGenerator = original

    ARGUMENT = re.compile(r"HandleValue::from_raw\((args\.get\(\w+\))\)")
    # A row of handles to DOM objects that the method takes as a row of references (`process_arg`, for a
    # variadic argument or a sequence of an interface type). SpiderMonkey reads the row as it is; on Boa
    # `as_ref_slice` gives the references in a vector of their own (`js::dom::RefSlice`), which is borrowed.
    REF_SLICE = re.compile(r"\b(\w+\.as_ref_slice\(\))")
    # An item of a variadic argument of an interface type is a `*const T` that `native_from_handlevalue` gave,
    # read at once to make a handle of it. SpiderMonkey's entry point is an `unsafe fn`; Boa's is not, so the
    # read is marked. The pointer is good while the wrapper is alive, and the arguments hold the wrapper.
    VARIADIC_ITEM = "Dom::from_ref(&*slot)"
    # A callback interface as an argument: `Interface::new(cx, args.get(0).get().to_object())`, with no `unsafe`
    # (SpiderMonkey's entry point is an `unsafe fn`, Boa's is not, and `new` is `unsafe`), and, for an argument
    # that is not nullable, with no check that the value is an object, which the standard asks of it as it does
    # of a callback function (the conversion of which has the check, in `getJSToNativeConversionInfo`).
    UNGUARDED_INTERFACE = re.compile(
        r"^(?P<indent>[ \t]*)let (?P<name>\w+): (?P<type>RootedCallback<.*>) = "
        r"(?P<call>(?:\w+::)*\w+::new\(cx, args\.get\((?P<i>\d+)\)\.get\(\)\.to_object\(\)\));$",
        re.MULTILINE,
    )
    INTERFACE_NEW = re.compile(
        r"(?<!unsafe \{ )(?<![\w:])((?:\w+::)*\w+::new\(cx, args\.get\(\d+\)\.get\(\)\.to_object\(\)\))"
    )

    @classmethod
    def guard_callback_interfaces(cls, text: str) -> str:
        def guarded(match: re.Match[str]) -> str:
            indent, i = match.group("indent"), match.group("i")
            return (
                f"{indent}let {match.group('name')}: {match.group('type')} = if args.get({i}).get().is_object() {{\n"
                f"{indent}    unsafe {{ {match.group('call')} }}\n"
                f"{indent}}} else {{\n"
                f'{indent}    throw_type_error(cx, c"Value is not an object.");\n'
                f"{indent}    return false;\n"
                f"{indent}}};"
            )

        text = cls.UNGUARDED_INTERFACE.sub(guarded, text)
        return cls.INTERFACE_NEW.sub(lambda match: f"unsafe {{ {match.group(1)} }}", text)

    def wrap_return_value(self) -> str:
        # `CGPerSignatureCall` says which variable holds the value: `result`, or `retval` for a result of type
        # `any` or `object`, which the method writes into a rooted slot that it is given (issue 15).
        return super().wrap_return_value().replace("MutableHandleValue::from_raw(args.rval())", "rval")

    def define(self) -> str:
        text = self.ARGUMENT.sub(r"\1", super().define())
        # `set` of a maplike and `add` of a setlike give `this` back. A DOM struct's own `to_jsval` is the wrapper of
        # the page's world; the root's is the wrapper of the current realm's world, which a second global is.
        text = text.replace("let result = this;\n", "let result = DomRoot::from_ref(this);\n")
        text = text.replace(self.VARIADIC_ITEM, "Dom::from_ref(unsafe { &*slot })")
        text = self.guard_callback_interfaces(text)
        return self.REF_SLICE.sub(r"&\1", text)


class BoaSetterCall(BoaPerSignatureCall):
    """The setter's call: one argument that is converted, no result. A static attribute's setter is given the
    global first (`args_pre`)."""

    def __init__(
        self,
        descriptor: Descriptor,
        attr: IDLAttribute,
        native_name: str,
        args_pre: list[str] | None = None,
        static: bool = False,
    ) -> None:
        BoaPerSignatureCall.__init__(
            self,
            None,
            args_pre or [],
            [FakeArgument(attr.type, attr, allowTreatNonObjectAsNull=True)],
            native_name,
            static,
            descriptor,
            attr,
            methodType=MethodType.Setter,
        )

    def wrap_return_value(self) -> str:
        return "\ntrue"

    def getArgc(self) -> str:
        return "1"


class BoaObservableArraySetter(CGGeneric):
    """What the setter of an observable array attribute does once its argument is converted into `arg0`, a `Vec`
    of the element type: each item as the value that script sees, pushed to `values`, which is what the library
    sets in the array after it has emptied it (`SpiderMonkey`'s `CGObservableArraySetterGenerator` sets each
    through the proxy itself)."""

    def __init__(self, descriptor: Descriptor, attr: IDLAttribute) -> None:
        conversion = wrapForType(
            "val.handle_mut()",
            result="(&arg0)[i]",
            successCode="values.push(js::dom::interface::value_of(val.handle()));",
        )
        CGGeneric.__init__(
            self,
            fill(
                """
                rooted!(&in(cx) let mut val = UndefinedValue());
                for i in 0..arg0.len() {
                    ${conversion}
                }
                """,
                conversion=conversion,
            ),
        )


class BoaObservableArraySetterCall(BoaSetterCall):
    """`BoaSetterCall` for an attribute of an observable array type: the conversion of the argument is the same
    text, and the part that SpiderMonkey's `CGPerSignatureCall` fills in with `CGObservableArraySetterGenerator`
    is `BoaObservableArraySetter`. Only issue 1 edits `codegen.py` (decision D2), so the name is pointed at the
    Boa class while the call is made, and put back after it; the generator runs on one thread."""

    def __init__(self, descriptor: Descriptor, attr: IDLAttribute, native_name: str) -> None:
        import codegen

        original = codegen.CGObservableArraySetterGenerator
        setattr(codegen, "CGObservableArraySetterGenerator", BoaObservableArraySetter)
        try:
            BoaSetterCall.__init__(self, descriptor, attr, native_name)
        finally:
            setattr(codegen, "CGObservableArraySetterGenerator", original)


# The signature of every entry point: Boa's `NativeFunctionPointer`, with `js::dom::interface`'s names.
ENTRY_SIGNATURE = (
    "(\n"
    "    this: &js::dom::interface::JsValue,\n"
    "    args: &[js::dom::interface::JsValue],\n"
    "    context: &mut js::dom::interface::Context,\n"
    ") -> js::dom::interface::JsResult<js::dom::interface::JsValue>"
)


class CGBoaGetter(CGThing):
    """`get_<name>`: unwraps `this`, calls the getter of the `...Methods` trait and converts the result. The getter
    of an attribute whose type is a promise goes through `generic_promise_getter` (`CGGetterPromiseWrapper`): a
    wrong `this` and an error of the getter are a rejected promise, not an exception (issue 18). The getter of an
    attribute with `[LegacyLenientThis]` goes through `generic_lenient_getter`: a `this` that is not an object of
    the interface gives `undefined` (issue 13)."""

    def __init__(self, descriptor: Descriptor, attr: IDLAttribute) -> None:
        CGThing.__init__(self)
        self.descriptor = descriptor
        self.attr = attr

    def define(self) -> str:
        descriptor, attr = self.descriptor, self.attr
        name = f"get_{descriptor.internalNameFor(attr.identifier.name)}"
        if attr.type.isObservableArray():
            # The array of the object that `this` is, the same one each time (issue 20).
            return (
                f"fn {name}<D: DomTypes>{ENTRY_SIGNATURE} {{\n"
                f"    crate::observablearray::generic_observable_getter::<{descriptor.concreteType}>(\n"
                "        this,\n"
                "        context,\n"
                f"        BindingTables::<D>::{observable_array_constant(attr)},\n"
                "    )\n"
                "}\n"
            )
        native = CGSpecializedGetter.makeNativeName(descriptor, attr)
        body = BoaPerSignatureCall(
            attr.type, [], [], native, False, descriptor, attr, methodType=MethodType.Getter
        ).define()
        if attr.type.isPromise():
            generic = "generic_promise_getter"
        elif attr.legacyLenientThis:
            generic = "generic_lenient_getter"
        elif is_cross_origin_written(descriptor, attr) and cross_origin_get(attr):
            generic = "generic_cross_origin_getter"
        else:
            generic = "generic_getter"
        return (
            f"fn {name}<D: DomTypes>{ENTRY_SIGNATURE} {{\n"
            f"    {generic}::<{descriptor.concreteType}>(this, args, context, |cx, this, rval| {{\n"
            f"{CGIndenter(CGGeneric(body), 8).define()}\n"
            f"    }})\n"
            f"}}\n"
        )


def has_setter(attr: IDLAttribute) -> bool:
    """Whether an attribute has a setter in the member table: one that is not readonly, and a readonly one that
    forwards (`[PutForwards]`), can be replaced (`[Replaceable]`) or ignores what is assigned
    (`[LegacyLenientSetter]`), as SpiderMonkey's `AttrDefiner` has it."""
    return (
        not attr.readonly
        or bool(attr.getExtendedAttribute("PutForwards"))
        or bool(attr.getExtendedAttribute("Replaceable"))
        or bool(attr.getExtendedAttribute("LegacyLenientSetter"))
    )


class CGBoaSetter(CGThing):
    """`set_<name>`: unwraps `this`, converts the one argument and calls the setter of the trait. The three kinds
    of setter of a readonly attribute (issue 13) are the three that SpiderMonkey writes, in this order:
    `[PutForwards=x]` sets `x` of the object that the attribute holds (`js::dom::interface::forward_put`),
    `[Replaceable]` defines the attribute as an own property of the object (`replace_property`), and
    `[LegacyLenientSetter]` does nothing."""

    def __init__(self, descriptor: Descriptor, attr: IDLAttribute) -> None:
        CGThing.__init__(self)
        self.descriptor = descriptor
        self.attr = attr

    def special_body(self) -> str | None:
        """The body of the setter of a readonly attribute, or `None` for an attribute that is not readonly."""
        attr = self.attr
        if not attr.readonly:
            return None
        name = attr.identifier.name
        forwarded = attr.getExtendedAttribute("PutForwards")
        if forwarded:
            return f'js::dom::interface::forward_put(cx, this, "{name}", "{forwarded[0]}", args.get(0))'
        if attr.getExtendedAttribute("Replaceable"):
            return f'js::dom::interface::replace_property(cx, this, "{name}", args.get(0))'
        assert attr.getExtendedAttribute("LegacyLenientSetter")
        return "true"

    def define(self) -> str:
        descriptor, attr = self.descriptor, self.attr
        name = f"set_{descriptor.internalNameFor(attr.identifier.name)}"
        native = CGSpecializedSetter.makeNativeName(descriptor, attr)
        if attr.type.isObservableArray():
            # The sequence that script assigned, converted, goes to the array (issue 20).
            body = BoaObservableArraySetterCall(descriptor, attr, native).define()
            return (
                f"fn {name}<D: DomTypes>{ENTRY_SIGNATURE} {{\n"
                f"    crate::observablearray::generic_observable_setter::<{descriptor.concreteType}>(\n"
                "        this,\n"
                "        args,\n"
                "        context,\n"
                f"        BindingTables::<D>::{observable_array_constant(attr)},\n"
                "        |cx, this, args, values| {\n"
                f"{CGIndenter(CGGeneric(body), 12).define()}\n"
                "        },\n"
                "    )\n"
                "}\n"
            )
        body = self.special_body() or BoaSetterCall(descriptor, attr, native).define()
        generic = "generic_lenient_setter" if attr.legacyLenientThis else "generic_setter"
        if is_cross_origin_written(descriptor, attr) and cross_origin_set(attr):
            generic = "generic_cross_origin_setter"
        return (
            f"fn {name}<D: DomTypes>{ENTRY_SIGNATURE} {{\n"
            f"    {generic}::<{descriptor.concreteType}>(this, args, context, |cx, this, args| {{\n"
            f"{CGIndenter(CGGeneric(body), 8).define()}\n"
            f"    }})\n"
            f"}}\n"
        )


class BoaMethodCall(CGMethodCall):
    """`CGMethodCall` with the Boa call of each signature (`BoaPerSignatureCall`): the check of the number of
    arguments, and for an overloaded operation the choice of the signature by the number of arguments and then by
    the type of the distinguishing argument, are `CGMethodCall`'s own text (issue 12).

    `CGMethodCall` makes the call of each signature with the class of `codegen.py` named `CGPerSignatureCall`.
    Only issue 1 edits `codegen.py` (decision D2), so that name is pointed at the Boa class while `CGMethodCall`
    is made, and put back after it; the generator runs on one thread."""

    def __init__(
        self,
        native: str,
        descriptor: Descriptor,
        method: IDLMethod,
        args_pre: list[str] | None = None,
        static: bool = False,
    ) -> None:
        import codegen

        original = codegen.CGPerSignatureCall
        codegen.CGPerSignatureCall = BoaPerSignatureCall  # ty: ignore[invalid-assignment]
        try:
            CGMethodCall.__init__(self, args_pre or [], native, static, descriptor, method)
        finally:
            codegen.CGPerSignatureCall = original

    def define(self) -> str:
        # The distinguishing argument of an overload is read in `CGMethodCall`'s own text, not in a call.
        return BoaPerSignatureCall.ARGUMENT.sub(r"\1", super().define())


def entry_name(method: IDLMethod) -> str:
    """The name of the Rust function that is the entry point of an operation: the name of the operation, with
    `_` after one that is a keyword of Rust, as `CGAbstractMethod` names SpiderMonkey's (`IDBCursor.continue` is
    `continue_`). The name of the property is the operation's own."""
    return CGDictionary.makeMemberName(method.identifier.name)


def arguments_used(method: IDLMethod) -> str:
    """How many arguments the entry point of an operation reads, as Rust: the most that a signature has, or all
    of the call's if a signature ends in a variadic argument."""
    signatures = method.signatures()
    if any(arguments and arguments[-1].variadic for _, arguments in signatures):
        return "args.len()"
    return str(max(len(arguments) for _, arguments in signatures))


class CGBoaMethod(CGThing):
    """The entry point of an operation: checks how many arguments there are, chooses the signature of an
    overloaded operation, converts the arguments, calls the method and converts the result, as `CGMethodCall`
    writes it for SpiderMonkey. An operation that returns a promise goes through `generic_promise_method`
    (`CGMethodPromiseWrapper`): every exception, a wrong `this` included, is a rejected promise (issue 18)."""

    def __init__(self, descriptor: Descriptor, method: IDLMethod) -> None:
        CGThing.__init__(self)
        self.descriptor = descriptor
        self.method = method

    def define(self) -> str:
        descriptor, method = self.descriptor, self.method
        if method.isDefaultToJSON():
            return CGBoaDefaultToJSON(descriptor, method).define()
        native = CGSpecializedMethod.makeNativeName(descriptor, method)
        call = BoaMethodCall(native, descriptor, method).define().lstrip("\n")
        body = f"let argc = args.argc();\n{call}"
        used = arguments_used(method)
        generic = "generic_promise_method" if method.returnsPromise() else "generic_method"
        if is_cross_origin_written(descriptor, method):
            assert not method.returnsPromise(), "a cross-origin operation that returns a promise"
            generic = "generic_cross_origin_method"
        return (
            f"fn {entry_name(method)}<D: DomTypes>{ENTRY_SIGNATURE} {{\n"
            f"    {generic}::<{descriptor.concreteType}>(this, args, context, {used}, |cx, this, args, rval| {{\n"
            f"{CGIndenter(CGGeneric(body), 8).define()}\n"
            f"    }})\n"
            f"}}\n"
        )


def static_entry_name(descriptor: Descriptor, method: IDLMethod) -> str:
    """The name of the Rust function that is the entry point of a static operation: its binary name (`Response.json`
    is `createFromJson`, so that it is not `Body`'s `json`), as SpiderMonkey's `MethodDefiner` names it."""
    return CGDictionary.makeMemberName(descriptor.binaryNameFor(method.identifier.name, True))


def property_name(method: IDLMethod) -> str:
    """The name of the property that an operation is: its own, and `toString` for a stringifier (whose entry
    point is `__stringifier`, as SpiderMonkey's is)."""
    return "toString" if method.isIdentifierLess() else method.identifier.name


def global_for_static_members(descriptor: Descriptor) -> str:
    """The `global` that the body of a static member makes, as `CGAbstractStaticBindingMethod` does for
    SpiderMonkey (`D::GlobalScope::from_object(args.callee())`, downcast when the interface is exposed on one
    global): from the current realm, which is the realm of the interface object that is running."""
    exposure = list(descriptor.interface.exposureSet)
    lines = "let global = D::GlobalScope::from_current_realm(&mut CurrentRealm::assert(cx));\n"
    if len(exposure) == 1:
        lines += f"let global = global.downcast::<D::{exposure[0]}>().unwrap();\n"
    return lines


def global_argument(descriptor: Descriptor) -> str:
    """The argument that the embedder's static member is given for the global: the `&D::Window` that
    `global_for_static_members` downcast to is one already, and the `DomRoot` of a global that more than one
    kind is exposed on is borrowed."""
    return "global" if len(list(descriptor.interface.exposureSet)) == 1 else "&global"


class CGBoaStaticMethod(CGThing):
    """The entry point of a static operation: the same text as an operation's, over the global (which the
    embedder's static method is given first, as `CGStaticMethod` writes it for SpiderMonkey) instead of an object
    that `this` unwraps to (issue 13). An operation that returns a promise goes through
    `generic_static_promise_method`: every exception is a rejected promise."""

    def __init__(self, descriptor: Descriptor, method: IDLMethod) -> None:
        CGThing.__init__(self)
        self.descriptor = descriptor
        self.method = method

    def define(self) -> str:
        descriptor, method = self.descriptor, self.method
        native = CGSpecializedMethod.makeNativeName(descriptor, method)
        call = (
            BoaMethodCall(native, descriptor, method, args_pre=[global_argument(descriptor)], static=True)
            .define()
            .lstrip("\n")
        )
        body = f"{global_for_static_members(descriptor)}let argc = args.argc();\n{call}"
        used = arguments_used(method)
        generic = "generic_static_promise_method" if method.returnsPromise() else "generic_static_method"
        return (
            f"fn {static_entry_name(descriptor, method)}<D: DomTypes>{ENTRY_SIGNATURE} {{\n"
            f"    {generic}(this, args, context, {used}, |cx, args, rval| {{\n"
            f"{CGIndenter(CGGeneric(body), 8).define()}\n"
            f"    }})\n"
            f"}}\n"
        )


class CGBoaStaticGetter(CGThing):
    """`get_<name>` of a static attribute: the getter of the trait is called with the global (`CGStaticGetter`)."""

    def __init__(self, descriptor: Descriptor, attr: IDLAttribute) -> None:
        CGThing.__init__(self)
        self.descriptor = descriptor
        self.attr = attr

    def define(self) -> str:
        descriptor, attr = self.descriptor, self.attr
        native = CGSpecializedGetter.makeNativeName(descriptor, attr)
        call = BoaPerSignatureCall(
            attr.type, [global_argument(descriptor)], [], native, True, descriptor, attr, methodType=MethodType.Getter
        ).define()
        body = f"{global_for_static_members(descriptor)}{call.lstrip(chr(10))}"
        return (
            f"fn get_{attr.identifier.name}<D: DomTypes>{ENTRY_SIGNATURE} {{\n"
            f"    generic_static_getter(this, args, context, |cx, rval| {{\n"
            f"{CGIndenter(CGGeneric(body), 8).define()}\n"
            f"    }})\n"
            f"}}\n"
        )


class CGBoaStaticSetter(CGThing):
    """`set_<name>` of a static attribute: `CGStaticSetter` throws `TypeError` for a call with no argument and
    calls the setter of the trait with the global and the converted argument."""

    def __init__(self, descriptor: Descriptor, attr: IDLAttribute) -> None:
        CGThing.__init__(self)
        self.descriptor = descriptor
        self.attr = attr

    def define(self) -> str:
        descriptor, attr = self.descriptor, self.attr
        native = CGSpecializedSetter.makeNativeName(descriptor, attr)
        call = BoaSetterCall(descriptor, attr, native, args_pre=[global_argument(descriptor)], static=True).define()
        body = (
            f"{global_for_static_members(descriptor)}"
            "if args.argc() == 0 {\n"
            f'    throw_type_error(cx, c"Not enough arguments to {attr.identifier.name} setter.");\n'
            "    return false;\n"
            "}\n"
            "let argc = args.argc();\n"
            f"{call.lstrip(chr(10))}"
        )
        return (
            f"fn set_{attr.identifier.name}<D: DomTypes>{ENTRY_SIGNATURE} {{\n"
            f"    generic_static_setter(this, args, context, |cx, args| {{\n"
            f"{CGIndenter(CGGeneric(body), 8).define()}\n"
            f"    }})\n"
            f"}}\n"
        )


class CGBoaDefaultToJSON(CGThing):
    """The default `toJSON` (`[Default] object toJSON()`): an object like `{}` that has the attributes of the
    interface and of each ancestor that has a default `toJSON` of its own, the oldest ancestor's first, each
    written by that interface's `CollectJSONAttributes` (SpiderMonkey's `CGDefaultToJSONMethod`)."""

    def __init__(self, descriptor: Descriptor, method: IDLMethod) -> None:
        CGThing.__init__(self)
        self.descriptor = descriptor
        self.method = method

    def define(self) -> str:
        descriptor = self.descriptor
        chain = json_chain(descriptor)
        collects = ""
        for member in chain:
            namespace = "" if member is descriptor else f"{toBindingNamespace(member.name)}::"
            this = "this" if member is descriptor else f"this.upcast::<D::{member.name}>()"
            collects += (
                f"if !{namespace}CollectJSONAttributes::<D>(cx, {this}, result.handle()) {{\n    return false;\n}}\n"
            )
        body = (
            "rooted!(&in(cx) let result = js::dom::interface::json_object(cx));\n"
            f"{collects}"
            "rval.set(ObjectValue(*result));\n"
            "true"
        )
        return (
            f"fn {entry_name(self.method)}<D: DomTypes>{ENTRY_SIGNATURE} {{\n"
            f"    generic_method::<{descriptor.concreteType}>(this, args, context, 0, |cx, this, args, mut rval| {{\n"
            f"{CGIndenter(CGGeneric(body), 8).define()}\n"
            f"    }})\n"
            f"}}\n"
        )


class CGBoaCollectJSONAttributes(CGThing):
    """`CollectJSONAttributes` of an interface that has the default `toJSON`: for each attribute with a JSON type,
    in the order of the interface's members, and if the attribute is exposed where the object is, its value
    (what its getter converts: the same text) is defined on `result` as an enumerable, writable, configurable
    property."""

    def __init__(self, descriptor: Descriptor) -> None:
        CGThing.__init__(self)
        self.descriptor = descriptor

    def define(self) -> str:
        descriptor = self.descriptor
        parts = ""
        for attr in json_attributes(descriptor):
            native = CGSpecializedGetter.makeNativeName(descriptor, attr)
            getter = BoaPerSignatureCall(
                attr.type, [], [], native, False, descriptor, attr, methodType=MethodType.Getter
            ).define()
            conditions = ", ".join(MemberCondition(None, None, attr.exposureSet, None))
            name = attr.identifier.name
            parts += (
                f"if json_attribute_exposed::<D, _>(cx, this, &[{conditions}]) {{\n"
                "    rooted!(&in(cx) let mut temp = UndefinedValue());\n"
                "    let ok = (|cx: &mut JSContext, rval: MutableHandleValue| -> bool {\n"
                f"{CGIndenter(CGGeneric(getter), 8).define()}\n"
                "    })(cx, temp.handle_mut());\n"
                "    if !ok {\n"
                "        return false;\n"
                "    }\n"
                f'    if !js::dom::interface::define_json_attribute(cx, result, "{name}", temp.handle()) {{\n'
                "        return false;\n"
                "    }\n"
                "}\n"
            )
        return (
            "/// The attributes of the interface that `toJSON` collects, in the order of its members.\n"
            "pub fn CollectJSONAttributes<D: DomTypes>(\n"
            "    cx: &mut JSContext,\n"
            f"    this: &{descriptor.concreteType},\n"
            "    result: HandleObject,\n"
            ") -> bool {\n"
            f"{CGIndenter(CGGeneric(parts + 'true'), 4).define()}\n"
            "}\n"
        )


def member_condition(descriptor: Descriptor, member: IDLInterfaceMember) -> list[str] | None:
    """The `Condition`s (as the text of SpiderMonkey's tables has them) that decide whether a member is defined in
    a realm, or `None` if the member has none beyond its interface's own."""
    if member_trivial_condition(descriptor, member):
        return None
    return PropertyDefiner.getControllingCondition(member, descriptor)


class BoaConditions:
    """The conditions of the members and constants of one interface. Each different list of `Condition`s is an
    associated constant of `BindingTables` (what `Guard::new` is given, as in SpiderMonkey's tables) and a function
    that a row of a table points at: `js::dom::interface::Condition` is a function pointer, and the function asks
    `Guard::expose`, which is `guard.rs`'s code for `Pref`, `Func`, `SecureContext` and `Exposed`."""

    def __init__(self) -> None:
        self.lists: list[str] = []

    def reference(self, conditions: list[str] | None) -> str:
        """The text of the `condition` field for a list of conditions (`None` for no condition)."""
        if conditions is None:
            return "None"
        text = ", ".join(conditions)
        if text not in self.lists:
            self.lists.append(text)
        return f"Some(condition_{self.lists.index(text)}::<D>)"

    def functions(self) -> list[str]:
        return [
            f"// Whether what has these conditions is defined in a realm: [{text}].\n"
            f"fn condition_{index}<D: DomTypes>(cx: &mut JSContext, obj: HandleObject, global: HandleObject) -> bool {{\n"
            f"    Guard::new(BindingTables::<D>::CONDITIONS_{index}, ()).expose::<D>(cx, obj, global).is_some()\n"
            f"}}\n"
            for index, text in enumerate(self.lists)
        ]

    def constants(self) -> str:
        return "".join(
            f"    const CONDITIONS_{index}: &'static [Condition] = &[{text}];\n"
            for index, text in enumerate(self.lists)
        )


def constant_value(constant: IDLConst) -> str:
    """A constant's value as `js::dom::interface::ConstantValue` writes it."""
    text = convertConstIDLValueToJSVal(constant.value)
    assert text is not None
    # `convertConstIDLValueToJSVal` names the variants of `ConstantVal`, two of them as the engine-neutral type
    # has no way to compile (`NullVal`, `BoolVal`): they are written as they are meant.
    text = text.replace("ConstantVal::NullVal", "ConstantVal::Null").replace("BoolVal(", "Bool(")
    return text.replace("ConstantVal::", "js::dom::interface::ConstantValue::")


def has_interface_objects(descriptor: Descriptor) -> bool:
    """Whether the Boa back end writes `CreateInterfaceObjects` for an interface: every interface and namespace
    but an inline one (an iterator interface has a prototype object and no interface object), and the callback
    interfaces that have an interface object (the ones with constants)."""
    interface = descriptor.interface
    if interface.getExtendedAttribute("Inline"):
        return False
    if interface.isCallback():
        return interface.hasInterfaceObject()
    return True


def has_proxy_glue(descriptor: Descriptor) -> bool:
    """Whether the Boa back end writes the traps of an interface: it is a proxy (it declares an indexed or a named
    getter, setter or deleter, or inherits them) and what its traps need is not other origins' (`Location`, whose
    traps are `js::dom`'s own)."""
    return bool(descriptor.proxy) and not descriptor.isMaybeCrossOriginObject()


CONTEXT = "js::dom::interface::Context"
JS_OBJECT = "js::dom::interface::JsObject"
JS_VALUE = "js::dom::interface::JsValue"
JS_RESULT = "js::dom::interface::JsResult"
JS_STRING = "js::dom::proxy::JsString"


class BoaProxy:
    """The indexed and named properties of an interface (issue 20, decision D6): for each of the getter, setter and
    deleter that the interface declares, a function over the interface's own operation (the call and the
    conversions are `CGProxySpecialOperation`'s text, which SpiderMonkey's traps use, less what is the engine's:
    the unwrapping of the proxy and the name read from the `jsid`), and `BindingTables::<D>::PROXY`, the table of
    them that `js::dom::proxy` reads, which `CreateInterfaceObjects` gives to the realm.

    What the object does with them (the order of keys, `[LegacyOverrideBuiltIns]`, `[LegacyUnenumerableNamedProperties]`, the
    expando object) is the library's, written once (`preck/js/src/boa/dom/proxy.rs`)."""

    def __init__(self, descriptor: Descriptor) -> None:
        self.descriptor = descriptor

    def operation(self, operation: Any) -> tuple[str, str]:
        """The call of a special operation as `CGProxySpecialOperation` writes it (`CGPerSignatureCall`'s own
        `define`: the classes for the named operations put the `jsid` code in front), and the name of the first
        argument, which the operation's text reads."""
        text = CGPerSignatureCall.define(operation)
        return operation.arguments[0].identifier.name, text

    def function(
        self,
        name: str,
        parameters: list[str],
        result: str,
        helper: str,
        passed: str,
        closure: str,
        prelude: str,
        body: str,
    ) -> str:
        """One function of the table: `helper` is the library's wrapper (`generic_proxy_getter` and the like), which
        unwraps the target, makes the `JSContext` and gives `closure` its arguments. `passed` is what the helper
        takes besides the context and the target (the value of a setter)."""
        inner = CGIndenter(CGGeneric(prelude + body), 8).define()
        extra = "".join(f"    {parameter},\n" for parameter in parameters)
        return (
            f"fn {name}<D: DomTypes>(\n"
            f"    context: &mut {CONTEXT},\n"
            f"    target: &{JS_OBJECT},\n"
            f"{extra}"
            f") -> {JS_RESULT}<{result}> {{\n"
            f"    {helper}::<{self.descriptor.concreteType}>(context, target, {passed}|{closure}| {{\n"
            f"{inner}\n"
            f"    }})\n"
            f"}}\n"
        )

    def functions(self) -> list[str]:
        descriptor = self.descriptor
        operations = descriptor.operations
        found = {"jsvalRef": "rval.reborrow()", "successCode": "*found = true;", "pre": ""}
        functions: list[str] = []
        value = f"value: &{JS_VALUE}"
        name = f"name: &{JS_STRING}"
        # The operations' text reads the index and the name under the names that the WebIDL gives them.
        name_text = "let {} = DOMString::from(name.to_std_string_lossy());\n"
        if operations["IndexedGetter"]:
            argument, call = self.operation(CGProxyIndexedGetter(descriptor, dict(found)))
            functions.append(
                self.function(
                    "proxy_indexed_getter",
                    ["index: u32"],
                    f"Option<{JS_VALUE}>",
                    "generic_proxy_getter",
                    "",
                    "cx, this, mut rval, found",
                    f"let {argument} = index;\n" if argument != "index" else "",
                    f"{call}\ntrue",
                )
            )
        if operations["IndexedSetter"]:
            argument, call = self.operation(CGProxyIndexedSetter(descriptor))
            functions.append(
                self.function(
                    "proxy_indexed_setter",
                    ["index: u32", value],
                    "()",
                    "generic_proxy_setter",
                    "value, ",
                    "cx, this, value_in",
                    f"let {argument} = index;\n" if argument != "index" else "",
                    f"{call.replace('desc.value_', 'value_in.get()')}\ntrue",
                )
            )
        if operations["NamedGetter"]:
            argument, call = self.operation(CGProxyNamedGetter(descriptor, dict(found)))
            functions.append(
                self.function(
                    "proxy_named_getter",
                    [name],
                    f"Option<{JS_VALUE}>",
                    "generic_proxy_getter",
                    "",
                    "cx, this, mut rval, found",
                    name_text.format(argument),
                    f"{call}\ntrue",
                )
            )
        if operations["NamedSetter"]:
            argument, call = self.operation(CGProxyNamedSetter(descriptor))
            functions.append(
                self.function(
                    "proxy_named_setter",
                    [name, value],
                    "()",
                    "generic_proxy_setter",
                    "value, ",
                    "cx, this, value_in",
                    name_text.format(argument),
                    f"{call.replace('desc.value_', 'value_in.get()')}\ntrue",
                )
            )
        if operations["NamedDeleter"]:
            argument, call = self.operation(CGProxyNamedDeleter(descriptor))
            functions.append(
                self.function(
                    "proxy_named_deleter",
                    [name],
                    "()",
                    "generic_proxy_deleter",
                    "",
                    "cx, this",
                    name_text.format(argument),
                    f"{call}\ntrue",
                )
            )
        if operations["IndexedGetter"]:
            length = "this.Length(cx)" if descriptor.lengthGetterNeedsCx() else "this.Length()"
            functions.append(
                f"fn proxy_length<D: DomTypes>(\n"
                f"    context: &mut {CONTEXT},\n"
                f"    target: &{JS_OBJECT},\n"
                f") -> {JS_RESULT}<u32> {{\n"
                f"    generic_proxy_length::<{descriptor.concreteType}>(context, target, |cx, this| {length})\n"
                f"}}\n"
            )
        if descriptor.supportsNamedProperties():
            functions.append(
                f"fn proxy_supported_names<D: DomTypes>(\n"
                f"    context: &mut {CONTEXT},\n"
                f"    target: &{JS_OBJECT},\n"
                f") -> {JS_RESULT}<Vec<{JS_STRING}>> {{\n"
                f"    generic_proxy_names::<{descriptor.concreteType}>(context, target, |cx, this| {{\n"
                f"        this.SupportedPropertyNames(cx.no_gc())\n"
                f"    }})\n"
                f"}}\n"
            )
        return functions

    def tables(self) -> list[str]:
        """The associated constant of `BindingTables` that holds the operations."""
        descriptor = self.descriptor
        operations = descriptor.operations
        interface = descriptor.interface

        def entry(field: str, present: bool, function: str) -> str:
            return f"            {field}: {'Some(' + function + '::<D>)' if present else 'None'},\n"

        operations_text = (
            entry("indexed_getter", bool(operations["IndexedGetter"]), "proxy_indexed_getter")
            + entry("indexed_setter", bool(operations["IndexedSetter"]), "proxy_indexed_setter")
            + entry("named_getter", bool(operations["NamedGetter"]), "proxy_named_getter")
            + entry("named_setter", bool(operations["NamedSetter"]), "proxy_named_setter")
            + entry("named_deleter", bool(operations["NamedDeleter"]), "proxy_named_deleter")
            + entry("length", bool(operations["IndexedGetter"]), "proxy_length")
            + entry("supported_names", bool(descriptor.supportsNamedProperties()), "proxy_supported_names")
            + "            unenumerable_named_properties: "
            + f"{'true' if interface.getExtendedAttribute('LegacyUnenumerableNamedProperties') else 'false'},\n"
            + "            override_builtins: "
            + f"{'true' if descriptor.overridesBuiltins() else 'false'},\n"
        )
        return [
            "    /// The indexed and named properties of the interface, as `js::dom::proxy` reads them (issue 20): the\n"
            "    /// operations, the length, the supported names, and the two extended attributes that change what the\n"
            "    /// object's internal methods do.\n"
            "    pub const PROXY: &'static js::dom::proxy::ProxyOperations = &js::dom::proxy::ProxyOperations {\n"
            f"{operations_text}"
            "    };\n",
        ]


def observable_array_constant(attr: IDLAttribute) -> str:
    """The name of the associated constant of `BindingTables` that holds the table of an observable array
    attribute: `adoptedStyleSheets` is `OBSERVABLE_ADOPTED_STYLE_SHEETS`."""
    words = re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", MakeNativeName(attr.identifier.name))
    return f"OBSERVABLE_{words.upper()}"


class BoaObservableArrays:
    """The attributes of an observable array type of an interface (issue 20, decision D6): for each, the two
    algorithms that WebIDL has the interface give (*set an indexed value*, *delete an indexed value*) as
    functions over the interface's own `OnSet…` and `OnDelete…` (the conversion of an item and the call are the
    text that SpiderMonkey's `CGObservableArrayProxyHandler_callback` writes, less what is the engine's: the
    proxy and its reserved slot), and `BindingTables::<D>::OBSERVABLE_…`, the table of them that
    `js::dom::observable_array` reads.

    What the array does (the eight traps, the backing list, the length, the order of the steps) is the library's,
    written once (`preck/js/src/boa/dom/observable_array.rs`)."""

    def __init__(self, descriptor: Descriptor) -> None:
        self.descriptor = descriptor
        interface_attrs = [m for m in descriptor.interface.members if m.isAttr() and m.type.isObservableArray()]
        _, attrs = prototype_members(descriptor)
        self.attrs = [
            (interface_attrs.index(a), a)
            for a in attrs
            if a.type.isObservableArray() and attribute_issue(descriptor, a) is None
        ]

    def conversion(self, attr: IDLAttribute, fatal: bool) -> str:
        """The conversion of the value that the list holds into `decl`, of the element type. In the delete steps
        a value that does not convert cannot be: the list holds what the set steps made of a value."""
        element = innerContainerType(attr.type)
        exception_code = (
            'debug_assert!(false, "ObservableArray backing list element had the wrong type");\nreturn false;\n'
            if fatal
            else None
        )
        info = getJSToNativeConversionInfo(
            element,
            self.descriptor,
            sourceDescription="Element in ObservableArray backing list",
            exceptionCode=exception_code,
        )
        return (
            instantiateJSToNativeConversionTemplate(
                info.template,
                {"val": "value"},
                info.declType,
                "decl",
                needsAutoRoot=type_needs_auto_root(element),
            )
            .define()
            .rstrip()
            + "\n"
        )

    def call(self, attr: IDLAttribute, kind: str) -> str:
        """The call of `OnSet…` or `OnDelete…` on the converted item, and the exception that it returns."""
        native = MakeNativeName(attr.identifier.name)
        return (
            f"if let Err(e) = this.On{kind}{native}(cx, decl, index) {{\n"
            "    let global = &D::GlobalScope::from_current_realm(&mut CurrentRealm::assert(cx));\n"
            "    <D as DomHelpers<D>>::throw_dom_exception(cx, global, e);\n"
            "    return false;\n"
            "}\n"
        )

    def functions(self) -> list[str]:
        descriptor = self.descriptor
        concrete = descriptor.concreteType
        functions: list[str] = []
        for _, attr in self.attrs:
            stem = f"observable_{descriptor.internalNameFor(attr.identifier.name)}"

            def indented(text: str, level: int) -> str:
                return CGIndenter(CGGeneric(text), level).define().rstrip("\n")

            delete_body = self.conversion(attr, True) + self.call(attr, "Delete") + "true\n"
            functions.append(
                f"fn {stem}_delete_steps<D: DomTypes>(\n"
                "    cx: &mut JSContext,\n"
                f"    this: &{concrete},\n"
                "    value: HandleValue,\n"
                "    index: u32,\n"
                ") -> bool {\n"
                f"{indented(delete_body, 4)}\n"
                "}\n"
            )
            functions.append(
                f"fn {stem}_delete<D: DomTypes>(\n"
                f"    context: &mut {CONTEXT},\n"
                f"    owner: &{JS_OBJECT},\n"
                f"    value: &{JS_VALUE},\n"
                "    index: u32,\n"
                f") -> {JS_RESULT}<()> {{\n"
                f"    crate::observablearray::generic_observable_delete::<{concrete}>(context, owner, value, |cx, this, value| {{\n"
                f"        {stem}_delete_steps::<D>(cx, this, value, index)\n"
                "    })\n"
                "}\n"
            )
            set_body = (
                self.conversion(attr, False) + "if let Some(old) = replaced\n"
                f"    && !{stem}_delete_steps::<D>(cx, this, old, index)\n"
                "{\n"
                "    return false;\n"
                "}\n"
                "decl.to_jsval(cx, stored.reborrow());\n" + self.call(attr, "Set") + "true\n"
            )
            functions.append(
                f"fn {stem}_set<D: DomTypes>(\n"
                f"    context: &mut {CONTEXT},\n"
                f"    owner: &{JS_OBJECT},\n"
                f"    value: &{JS_VALUE},\n"
                "    index: u32,\n"
                f"    replaced: Option<&{JS_VALUE}>,\n"
                f") -> {JS_RESULT}<{JS_VALUE}> {{\n"
                f"    crate::observablearray::generic_observable_set::<{concrete}>(\n"
                "        context,\n"
                "        owner,\n"
                "        value,\n"
                "        replaced,\n"
                "        |cx, this, value, replaced, mut stored| {\n"
                f"{indented(set_body, 12)}\n"
                "        },\n"
                "    )\n"
                "}\n"
            )
        return functions

    def tables(self) -> list[str]:
        """The associated constants of `BindingTables`: one table for each attribute."""
        descriptor = self.descriptor
        name = descriptor.interface.identifier.name
        tables = []
        for index, attr in self.attrs:
            stem = f"observable_{descriptor.internalNameFor(attr.identifier.name)}"
            tables.append(
                f"    /// The observable array `{attr.identifier.name}` (issue 20): the two algorithms of the attribute and the\n"
                "    /// key of the world's cache of its arrays.\n"
                f"    pub const {observable_array_constant(attr)}: &'static js::dom::observable_array::ObservableArrayOperations =\n"
                "        &js::dom::observable_array::ObservableArrayOperations {\n"
                f"            prototype_id: PrototypeList::ID::{name} as u16,\n"
                f"            index: {index},\n"
                f"            on_set: {stem}_set::<D>,\n"
                f"            on_delete: {stem}_delete::<D>,\n"
                "        };\n"
            )
        return tables


class CGBoaMembers(CGThing):
    """The entry points and the tables of one interface: one `NativeFunctionPointer` for each getter, each setter
    and each operation that step a writes (issue 9); `BindingTables::<D>::MEMBERS`, the table that
    `js::dom::interface::prototype_object` makes a prototype from, in the order of SpiderMonkey's tables (the
    operations in the order of the interface, then the attributes; an alias of an attribute is another row for the
    same functions); `BindingTables::<D>::CONSTANTS`, the constants in groups that share a condition; and the
    functions that the conditions of rows and groups point at (issue 10)."""

    def __init__(self, descriptor: Descriptor) -> None:
        CGThing.__init__(self)
        self.descriptor = descriptor

    def method_rows(self, method: IDLMethod, conditions: BoaConditions, attributes: str, functions: list[str]) -> str:
        """The row of an operation, and its entry point in `functions`."""
        functions.append(CGBoaMethod(self.descriptor, method).define())
        return self.method_row(method, conditions, attributes, entry_name(method))

    def method_row(self, method: IDLMethod, conditions: BoaConditions, attributes: str, entry: str) -> str:
        """The row of an operation whose entry point is `entry`: `toString` for a stringifier."""
        condition = conditions.reference(member_condition(self.descriptor, method))
        return (
            "        js::dom::interface::Member {\n"
            f'            name: "{property_name(method)}",\n'
            f"            length: {methodLength(method)},\n"
            f"            function: js::dom::interface::Function::Method({entry}::<D>),\n"
            f"            attributes: js::dom::interface::Attributes::{attributes},\n"
            f"            condition: {condition},\n"
            "        },\n"
        )

    def static_method_rows(self, method: IDLMethod, conditions: BoaConditions, functions: list[str]) -> str:
        """The row of a static operation, and its entry point in `functions`."""
        functions.append(CGBoaStaticMethod(self.descriptor, method).define())
        return self.method_row(method, conditions, "OPERATION", static_entry_name(self.descriptor, method))

    def attribute_rows(
        self, attr: IDLAttribute, conditions: BoaConditions, attributes: str, functions: list[str]
    ) -> str:
        """The rows of an attribute (one for each of its names), and its entry points in `functions`."""
        descriptor = self.descriptor
        static = attr.isStatic()
        internal = attr.identifier.name if static else descriptor.internalNameFor(attr.identifier.name)
        functions.append((CGBoaStaticGetter(descriptor, attr) if static else CGBoaGetter(descriptor, attr)).define())
        setter = "None"
        if has_setter(attr):
            functions.append(
                (CGBoaStaticSetter(descriptor, attr) if static else CGBoaSetter(descriptor, attr)).define()
            )
            setter = f"Some(set_{internal}::<D>)"
        condition = conditions.reference(member_condition(descriptor, attr))
        return "".join(
            "        js::dom::interface::Member {\n"
            f'            name: "{name}",\n'
            "            length: 0,\n"
            "            function: js::dom::interface::Function::Accessor {\n"
            f"                getter: get_{internal}::<D>,\n"
            f"                setter: {setter},\n"
            "            },\n"
            f"            attributes: js::dom::interface::Attributes::{attributes},\n"
            f"            condition: {condition},\n"
            "        },\n"
            for name in [attr.identifier.name, *attr.bindingAliases]
        )

    def iteration_rows(self, conditions: BoaConditions) -> tuple[list[str], list[str]]:
        """The rows that make an interface iterable besides its own operations (issue 21): `Array.prototype`'s
        `[Symbol.iterator]` for an interface with an indexed getter and its `keys`, `values`, `entries` and
        `forEach` for a value iterable (SpiderMonkey's self-hosted `$ArrayValues`, `ArrayKeys`, ...), which go
        before the stringifier, and the aliases of operations (`entries` or `values` as `[Symbol.iterator]`),
        which come after every operation."""
        return (
            [self.iteration_row(row, conditions) for row in array_methods(self.descriptor)],
            [self.iteration_row(row, conditions) for row in method_aliases(self.descriptor)],
        )

    def iteration_row(self, row: IterationRow, conditions: BoaConditions) -> str:
        function = f'js::dom::interface::Function::{"ArrayMethod" if row.array else "Alias"}("{row.target}")'
        condition = conditions.reference(member_condition(self.descriptor, row.member) if row.member else None)
        return (
            "        js::dom::interface::Member {\n"
            f'            name: "{row.name}",\n'
            f"            length: {row.length},\n"
            f"            function: {function},\n"
            f"            attributes: js::dom::interface::Attributes::{row.attributes},\n"
            f"            condition: {condition},\n"
            "        },\n"
        )

    def define(self) -> str:
        descriptor = self.descriptor
        conditions = BoaConditions()
        functions: list[str] = []
        rows: list[str] = []
        unforgeable_rows: list[str] = []
        static_rows: list[str] = []
        if has_entry_points(descriptor):
            methods, attrs = prototype_members(descriptor)
            array_rows, alias_rows = self.iteration_rows(conditions)
            stringifier = descriptor.operations["Stringifier"]
            for method in methods:
                if method_issue(descriptor, method) is None:
                    if method is stringifier:
                        # `toString` is the last of the operations; what makes the interface iterable comes first.
                        rows.extend(array_rows)
                        array_rows = []
                    rows.append(self.method_rows(method, conditions, "OPERATION", functions))
            rows.extend(array_rows)
            rows.extend(alias_rows)
            for attr in attrs:
                if attribute_issue(descriptor, attr) is None:
                    rows.append(self.attribute_rows(attr, conditions, "ATTRIBUTE", functions))
            # The holder's table (issue 16): the attributes, then the operations, as `InitLegacyUnforgeable
            # PropertiesOnHolder` defines them.
            unforgeable_methods, unforgeable_attrs = written_unforgeable_members(descriptor)
            for attr in unforgeable_attrs:
                unforgeable_rows.append(self.attribute_rows(attr, conditions, "UNFORGEABLE_ATTRIBUTE", functions))
            for method in unforgeable_methods:
                unforgeable_rows.append(self.method_rows(method, conditions, "UNFORGEABLE_OPERATION", functions))
            # The static members, which are properties of the interface object (issue 13): the operations, then
            # the attributes, as `static_methods` and `static_attrs` of SpiderMonkey's `create_interface_object`.
            static_methods, static_attrs = static_members(descriptor)
            for method in static_methods:
                if method_issue(descriptor, method) is None:
                    static_rows.append(self.static_method_rows(method, conditions, functions))
            for attr in static_attrs:
                if attribute_issue(descriptor, attr) is None:
                    static_rows.append(self.attribute_rows(attr, conditions, "ATTRIBUTE", functions))
            # The default `toJSON` collects the attributes of the interface, which `CollectJSONAttributes` reads
            # (also for a descendant, whose own `toJSON` calls its ancestors').
            if descriptor.hasDefaultToJSON and collect_json_issue(descriptor) is None:
                functions.append(CGBoaCollectJSONAttributes(descriptor).define())
        groups: list[str] = []
        proxy = BoaProxy(descriptor) if has_proxy_glue(descriptor) else None
        if proxy is not None:
            # The indexed and named properties (issue 20): the operations as functions, and the traps over them.
            functions.extend(proxy.functions())
        observables = BoaObservableArrays(descriptor) if has_entry_points(descriptor) else None
        if observables is not None:
            # The attributes of an observable array type (issue 20): the two algorithms of each, as functions.
            functions.extend(observables.functions())
        if has_interface_objects(descriptor):
            constants = [m for m in descriptor.interface.members if m.isConst()]
            for group, members in groupby(constants, key=lambda m: member_condition(descriptor, m)):
                values = "".join(
                    f'                js::dom::interface::Constant {{ name: "{m.identifier.name}", '
                    f"value: {constant_value(m)} }},\n"
                    for m in members
                )
                groups.append(
                    "        js::dom::interface::ConstantGroup {\n"
                    f"            condition: {conditions.reference(group)},\n"
                    f"            constants: &[\n{values}            ],\n"
                    "        },\n"
                )
        factories: list[str] = []
        for ctor in written_constructors(descriptor):
            functions.append(CGBoaConstructor(descriptor, ctor).define())
            if ctor.identifier.name != "constructor":
                factories.append(
                    "        js::dom::interface::FactoryFunction {\n"
                    f'            name: "{ctor.identifier.name}",\n'
                    f"            length: {methodLength(ctor)},\n"
                    f"            function: {constructor_name(ctor)}::<D>,\n"
                    "        },\n"
                )
        items = []
        if rows:
            items.append(
                "    /// The members of the interface's prototype object that step a writes, in the order of\n"
                "    /// SpiderMonkey's tables (`js::dom::interface::prototype_object` makes the object).\n"
                "    pub const MEMBERS: &'static [js::dom::interface::Member] = &[\n"
                f"{''.join(rows)}"
                "    ];\n"
            )
        if unforgeable_rows:
            items.append(
                "    /// The `[LegacyUnforgeable]` members: the properties that every wrapper of the interface has as its own,\n"
                "    /// not configurable, copied from the holder that each realm makes once\n"
                "    /// (`create_unforgeable_holder`), or, on a global, defined on the global object by `Wrap`. The\n"
                "    /// attributes, then the operations.\n"
                "    pub const UNFORGEABLE_MEMBERS: &'static [js::dom::interface::Member] = &[\n"
                f"{''.join(unforgeable_rows)}"
                "    ];\n"
            )
        if static_rows:
            items.append(
                "    /// The static operations, then the static attributes: properties of the interface object, as\n"
                "    /// SpiderMonkey's `static_methods` and `static_attrs`.\n"
                "    pub const STATIC_MEMBERS: &'static [js::dom::interface::Member] = &[\n"
                f"{''.join(static_rows)}"
                "    ];\n"
            )
        if groups:
            items.append(
                "    /// The constants, in groups that share a condition, as SpiderMonkey's `sConstants`.\n"
                "    pub const CONSTANTS: &'static [js::dom::interface::ConstantGroup] = &[\n"
                f"{''.join(groups)}"
                "    ];\n"
            )
        if factories:
            items.append(
                "    /// The `[LegacyFactoryFunction]`s, which are defined on the global by their own names.\n"
                "    pub const FACTORY_FUNCTIONS: &'static [js::dom::interface::FactoryFunction] = &[\n"
                f"{''.join(factories)}"
                "    ];\n"
            )
        crossorigin = cross_origin_members(descriptor) if has_entry_points(descriptor) else []
        # A `Location`'s handler takes the table, also when the test set's has nothing in it.
        if crossorigin or (descriptor.name == "Location" and has_entry_points(descriptor)):
            rows_text = "".join(cross_origin_row(descriptor, member) for member in crossorigin)
            items.append(
                "    /// What a realm of another origin reaches of an object (HTML's `CrossOriginProperties`).\n"
                "    pub const CROSS_ORIGIN_PROPERTIES: &'static [js::dom::CrossOriginProperty] = &[\n"
                f"{rows_text}"
                "    ];\n"
            )
        if conditions.lists:
            items.append(conditions.constants())
        if proxy is not None:
            items.extend(proxy.tables())
        if observables is not None:
            items.extend(observables.tables())
        if not (functions or has_interface_objects(descriptor)):
            return ""
        table = "pub struct BindingTables<D: DomTypes>(std::marker::PhantomData<D>);\n"
        if items:
            table += "\nimpl<D: DomTypes> BindingTables<D> {\n" + "\n".join(items) + "}\n"
        return "\n".join([*functions, *conditions.functions(), table])


class CGBoaConstructorEnabled(CGConstructorEnabled):
    """`ConstructorEnabled`, as SpiderMonkey's text has it, with the one difference that Boa's `is_exposed_in` needs
    the context (it asks the realm's world what it is exposed as)."""

    def define(self) -> str:
        return super().define().replace("is_exposed_in(aObj, ", "is_exposed_in(cx, aObj, ")


class CGBoaCreateInterfaceObjects(CGThing):
    """`CreateInterfaceObjects`: makes the objects of one interface in the realm of `global`, and that is all that
    SpiderMonkey's text of that name does, less the classes, the cache in the global's reserved slot and the
    hooks. The tables are `BindingTables::<D>`'s (`CGBoaMembers`); the parent's prototype object and interface
    object are made first, by the parent's own `GetProtoObject` and `GetConstructorObject`; what is made, and where
    it is kept, is `js::dom::interface::create_interface`'s (the world's tables)."""

    def __init__(self, descriptor: Descriptor) -> None:
        CGThing.__init__(self)
        self.descriptor = descriptor

    def interfaces_in_namespace(self) -> str:
        """The interfaces with `[LegacyNamespace]` that belong to this namespace. They are no names of the global, so
        nothing else makes them, and they are made with the namespace, before a script can ask it for them."""
        config = self.descriptor.config
        name = self.descriptor.interface.identifier.name
        descriptors = config.getDescriptors(hasInterfaceObject=True, isInline=False)
        inside = sorted((d for d in descriptors if d.legacyNamespace == name), key=lambda d: d.name)
        return "".join(f"    {d.bindingPath}::DefineDOMInterface::<D>(cx, global);\n" for d in inside)

    def define(self) -> str:
        descriptor = self.descriptor
        interface = descriptor.interface
        name = interface.identifier.name
        head = "fn CreateInterfaceObjects<D: DomTypes>(cx: &mut JSContext, global: HandleObject) {\n"
        constants = "BindingTables::<D>::CONSTANTS" if interface.hasConstants() else "&[]"
        if interface.isNamespace():
            # The members of a namespace are all static: its table is `STATIC_MEMBERS` (issue 22).
            members = "BindingTables::<D>::STATIC_MEMBERS" if has_static_members(descriptor) else "&[]"
            on_create = (
                f"    {descriptor.onCreate}(cx, PrototypeList::Constructor::{MakeNativeName(name)} as u16);\n"
                if descriptor.onCreate
                else ""
            )
            return (
                f"{head}"
                "    create_namespace_interface_objects(\n"
                "        cx,\n"
                "        NamespaceInit {\n"
                f"            members: {members},\n"
                f"            constants: {constants},\n"
                f"            constructor_name: PrototypeList::Constructor::{MakeNativeName(name)},\n"
                f'            name: "{name}",\n'
                "        },\n"
                "        global,\n"
                "    );\n"
                f"{on_create}"
                f"{self.interfaces_in_namespace()}"
                "}\n"
            )
        if interface.isCallback():
            return (
                f"{head}"
                "    create_callback_interface_objects(\n"
                "        cx,\n"
                "        CallbackInit {\n"
                f"            constants: {constants},\n"
                f"            constructor_name: PrototypeList::Constructor::{name},\n"
                f'            name: "{name}",\n'
                "        },\n"
                "        global,\n"
                "    );\n"
                "}\n"
            )
        parent = descriptor.getParentName()
        body = ""
        parent_prototype = parent_interface = "None"
        if parent:
            namespace = toBindingNamespace(parent)
            body += (
                "    rooted!(&in(cx) let mut parent_prototype = ptr::null_mut::<JSObject>());\n"
                f"    {namespace}::GetProtoObject::<D>(cx, global, parent_prototype.handle_mut());\n"
            )
            parent_prototype = "Some(parent_prototype.handle())"
            if interface.hasInterfaceObject():
                body += (
                    "    rooted!(&in(cx) let mut parent_interface = ptr::null_mut::<JSObject>());\n"
                    f"    {namespace}::GetConstructorObject::<D>(cx, global, parent_interface.handle_mut());\n"
                )
                parent_interface = "Some(parent_interface.handle())"
        if descriptor.hasNamedPropertiesObject():
            # WebIDL's named properties object stands between the prototype object and the parent's (`Window` has
            # the names of its frames and of the named elements of its document); the embedder makes it.
            body += (
                "    rooted!(&in(cx) let mut named_properties = ptr::null_mut::<JSObject>());\n"
                f"    D::{name}::create_named_properties_object(\n"
                "        cx,\n"
                "        parent_prototype.handle(),\n"
                "        named_properties.handle_mut(),\n"
                "    );\n"
            )
            parent_prototype = "Some(named_properties.handle())"
        # An interface that inherits from an `[ExceptionClass]` one says `Error` too: its objects are errors.
        ancestor = interface
        while ancestor and not ancestor.getExtendedAttribute("ExceptionClass"):
            ancestor = ancestor.parent
        base = "Error" if ancestor else "Object"
        if interface.isIteratorInterface():
            # The prototype object of an iterator interface inherits from the realm's `%IteratorPrototype%`
            # (`InitType::RealmIteratorPrototype` of SpiderMonkey), which has `Symbol.iterator`, and its class
            # string is `Headers Iterator` (the interface's name and ` Iterator`), which is not the interface's name.
            base = "Iterator"
        ctor = interface.ctor()
        length = methodLength(ctor) if ctor else 0
        # A global's members are properties of its global object, not of its prototype object (`Wrap` defines them,
        # as SpiderMonkey's does, and `proto_properties` of `CGCreateInterfaceObjectsMethod` is empty).
        has_members = has_entry_points(descriptor) and not descriptor.isGlobal() and bool(self.members_written())
        members = "BindingTables::<D>::MEMBERS" if has_members else "&[]"
        constructor_id = (
            f"Some(PrototypeList::Constructor::{MakeNativeName(name)})"
            if interface.hasInterfaceObject() and descriptor.shouldCacheConstructor()
            else "None"
        )
        written = written_constructors(descriptor)
        constructor = f"Some({constructor_name(ctor)}::<D>)" if ctor and ctor in written else "None"
        factories = (
            "BindingTables::<D>::FACTORY_FUNCTIONS"
            if any(c.identifier.name != "constructor" for c in written)
            else "&[]"
        )
        holder = ""
        if name == "Location":
            # A `Location` is a proxy that refuses a realm of another origin (milestone 5, issue 3).
            holder += (
                "    create_window_checked_handler(\n"
                "        cx,\n"
                f"        PrototypeList::ID::{name},\n"
                "        BindingTables::<D>::CROSS_ORIGIN_PROPERTIES,\n"
                "    );\n"
            )
        if has_proxy_glue(descriptor):
            # What the interface's objects are made with in this realm: `wrap` puts an object with indexed and named
            # properties in front of the wrapper when the world has one (issue 20).
            holder += (
                "    create_proxy_handler(\n"
                "        cx,\n"
                f"        PrototypeList::ID::{name},\n"
                "        BindingTables::<D>::PROXY,\n"
                "    );\n"
            )
        if has_entry_points(descriptor) and not descriptor.isGlobal() and any(written_unforgeable_members(descriptor)):
            # After the interface's own objects, and so before a wrapper of the interface can exist: the
            # holder is the world's for this interface, and `wrap` copies its properties to each new wrapper.
            holder += (
                "    create_unforgeable_holder(\n"
                "        cx,\n"
                "        global,\n"
                f"        PrototypeList::ID::{name},\n"
                "        BindingTables::<D>::UNFORGEABLE_MEMBERS,\n"
                "    );\n"
            )
        # What is made of the objects once they are there (issue 13): `Symbol.unscopables` of the prototype
        # object, and the aliases of the interface object on a global that a window is exposed on.
        after = ""
        unscopables = unscopable_names(descriptor)
        aliases = list(interface.legacyWindowAliases) if interface.hasInterfaceObject() else []
        if unscopables:
            after += f"    define_unscopables(cx, &objects, &[{', '.join(rust_string(n) for n in unscopables)}]);\n"
        if aliases:
            after += (
                "    if is_exposed_in(cx, global, Globals::WINDOW) {\n"
                "        define_legacy_window_aliases(\n"
                "            cx,\n"
                "            global,\n"
                "            &objects,\n"
                f"            &[{', '.join(rust_string(n) for n in aliases)}],\n"
                "        );\n"
                "    }\n"
            )
        static_table = "BindingTables::<D>::STATIC_MEMBERS" if has_static_members(descriptor) else "&[]"
        create = "create_interface"
        if descriptor.legacyNamespace:
            create = "create_interface_in_namespace"
            namespace_name = descriptor.legacyNamespace
            namespace_path = descriptor.getDescriptor(namespace_name).bindingPath
            after += (
                "    rooted!(&in(cx) let mut namespace = ptr::null_mut::<JSObject>());\n"
                f"    {namespace_path}::GetConstructorObject::<D>(cx, global, namespace.handle_mut());\n"
                "    js::wasm::define_in_namespace(\n"
                "        cx,\n"
                "        namespace.get(),\n"
                f'        "{namespace_name}",\n'
                "        &objects,\n"
                f'        "{name}",\n'
                "    );\n"
            )
        return (
            f"{head}"
            f"{body}"
            f"    {'let objects = ' if after else ''}{create}(\n"
            "        cx,\n"
            "        global,\n"
            "        InterfaceInit {\n"
            f'            name: "{interface.getClassName()}",\n'
            f"            base: js::dom::interface::PrototypeBase::{base},\n"
            f"            parent_prototype: {parent_prototype},\n"
            f"            parent_interface: {parent_interface},\n"
            f"            prototype_id: PrototypeList::ID::{name},\n"
            f"            constructor_id: {constructor_id},\n"
            f"            has_interface_object: {'true' if interface.hasInterfaceObject() else 'false'},\n"
            f"            length: {length},\n"
            f"            constructor: {constructor},\n"
            f"            factory_functions: {factories},\n"
            f"            members: {members},\n"
            f"            static_members: {static_table},\n"
            f"            constants: {constants},\n"
            "        },\n"
            "    );\n"
            f"{after}"
            f"{holder}"
            "}\n"
        )

    def members_written(self) -> list[Any]:
        """The members that `CGBoaMembers` puts in the table: the operations and attributes that step a writes, and
        what makes an interface iterable besides them (`array_methods`, `method_aliases`)."""
        methods, attrs = prototype_members(self.descriptor)
        written: list[Any] = [m for m in methods if method_issue(self.descriptor, m) is None] + [
            a for a in attrs if attribute_issue(self.descriptor, a) is None
        ]
        return written + array_methods(self.descriptor) + method_aliases(self.descriptor)


class CGBoaWrap(CGThing):
    """`Wrap`: the page world's wrapper of a new DOM object, from the global it is made for. It is what
    `DomObjectWrap::WRAP` of the concrete bindings points at, and what `reflect_dom_object` calls.

    It is `js::dom::reflect_dom_object` (`utils.rs`, `wrap_dom_object_with_prototype`), which first makes the
    prototype object of the interface in the realm if it has none (an interface with no interface object, or whose
    `ConstructorEnabled` is false, is not defined with the realm), then makes the wrapper with the prototype that the
    world has for the interface's id, and nothing else yet: the class and
    the proxy handler of SpiderMonkey's `Wrap` have no counterpart. The unforgeable members are the library's too:
    `wrap` copies the properties of the world's holder for the interface (`create_unforgeable_holder`, which
    `CreateInterfaceObjects` calls), as `CopyLegacyUnforgeablePropertiesToInstance` does; and a prototype from
    `new.target` is `get_desired_proto`'s (issue 11), which `CGBoaConstructor` calls."""

    def __init__(self, descriptor: Descriptor) -> None:
        CGThing.__init__(self)
        self.descriptor = descriptor

    def define(self) -> str:
        descriptor = self.descriptor
        wrapped = f"{'Rc' if descriptor.weakReferenceable else 'Box'}<{descriptor.concreteType}>"
        global_object = "crate::reflector::DomObject::reflector(scope).get_jsobject()"
        # The prototype object is made here if the realm has none, as SpiderMonkey's `Wrap` asks `GetProtoObject`
        # for it every time. A realm makes an interface when a script first names it (`defer_all_exposed_interfaces`),
        # and its object can be wrapped before that. And some interfaces are never made by name: an
        # interface that has no interface object (an iterator interface, `[LegacyNoInterfaceObject]`: `ServoParser`,
        # the WebGL extensions), and one that the realm does not define because `ConstructorEnabled` says no (a
        # `[Pref]` that is off: `FontFaceSetLoadEvent`, which the engine itself makes and fires).
        wrapper = "wrap_dom_rc_with_prototype" if descriptor.weakReferenceable else "wrap_dom_object_with_prototype"
        call = f"crate::utils::{wrapper}(cx, {global_object}, given_proto, object, GetProtoObject::<D>)"
        return (
            "/// The wrapper of `object` in the page world, made in the realm of `scope`'s wrapper.\n"
            "///\n"
            "/// # Safety\n"
            "/// `scope` must be reflected, and `object` must be a new DOM object that nothing else points at.\n"
            "#[cfg_attr(crown, allow(crown::unrooted_must_root))]\n"
            f"pub unsafe fn Wrap<D: DomTypes>(\n"
            "    cx: &mut JSContext,\n"
            "    scope: &D::GlobalScope,\n"
            "    given_proto: Option<HandleObject>,\n"
            f"    object: {wrapped},\n"
            f") -> DomRoot<{descriptor.concreteType}> {{\n"
            f"    unsafe {{ {call} }}\n"
            "}\n"
        )


class CGBoaWrapGlobal(CGThing):
    """`Wrap` of a global interface (`CGWrapGlobalMethod`): the same signature, and the same steps as SpiderMonkey's,
    over the library's (issue 22). `create_global_object` makes a realm whose global object is the wrapper of the DOM
    object, a world with its exposure; then, in that realm, the global gets the names of the interfaces, each of which
    is made when a script first names it (`defer_all_exposed_interfaces`: the resolve hook, issue 2679), the global's
    prototype is its interface's prototype object, and the global's own properties are defined on it: the members
    of the interface, its constants and its `[LegacyUnforgeable]` members, which are not on the prototype object of
    a global and not in a holder. `origin` is not kept (Boa has no principals)."""

    def __init__(self, descriptor: Descriptor) -> None:
        CGThing.__init__(self)
        self.descriptor = descriptor

    def define(self) -> str:
        descriptor = self.descriptor
        members = "BindingTables::<D>::MEMBERS" if CGBoaCreateInterfaceObjects(descriptor).members_written() else "&[]"
        constants = "BindingTables::<D>::CONSTANTS" if descriptor.interface.hasConstants() else "&[]"
        unforgeable = (
            "BindingTables::<D>::UNFORGEABLE_MEMBERS" if any(written_unforgeable_members(descriptor)) else "&[]"
        )
        globals = f"Globals::{camel_to_upper_snake(descriptor.name)}"
        access_check = (
            "    js::dom::set_window_access_check(crate::window_access::check::<D>);\n"
            if descriptor.name == "Window"
            else ""
        )
        # The second world of a page (issue 2752), which only a window has. It gets no cross-origin properties: they
        # are for the window proxy, which is the page's.
        isolated = (
            "\n"
            "/// Makes the realm of a new isolated world beside the page of `window`, and gives `global` its global\n"
            "/// object, another wrapper of `window`. It has no principals and no policy: the caller sets them.\n"
            "pub fn WrapInIsolatedWorld<D: DomTypes>(\n"
            "    cx: &mut JSContext,\n"
            f"    window: &{descriptor.concreteType},\n"
            "    mut global: MutableHandleObject,\n"
            ") {\n"
            f"    create_isolated_global_object(cx, window, {globals}, global.reborrow());\n"
            "    let mut cx = AutoRealm::new_from_handle(cx, global.handle());\n"
            "    FillGlobal::<D>(&mut cx, global.handle());\n"
            "}\n"
            if descriptor.name == "Window"
            else ""
        )
        # In the new realm: what it keeps the functions in has that realm's prototypes, not the creator's, which
        # would keep the creator alive as long as the window.
        cross_origin = (
            "    js::dom::set_cross_origin_properties(\n"
            "        cx,\n"
            "        obj.handle(),\n"
            "        BindingTables::<D>::CROSS_ORIGIN_PROPERTIES,\n"
            "    );\n"
            if cross_origin_members(descriptor)
            else ""
        )
        return (
            "#[allow(clippy::boxed_local)]\n"
            "#[cfg_attr(crown, allow(crown::unrooted_must_root))]\n"
            "pub fn Wrap<D: DomTypes>(\n"
            "    cx: &mut JSContext,\n"
            "    origin: &servo_url::MutableOrigin,\n"
            f"    object: Box<{descriptor.concreteType}>,\n"
            f") -> DomRoot<{descriptor.concreteType}> {{\n"
            "    rooted!(&in(cx) let mut obj = ptr::null_mut::<JSObject>());\n"
            f"    let root = create_global_object(cx, object, {globals}, obj.handle_mut());\n"
            "    assert!(!obj.is_null());\n"
            f"{access_check}"
            "\n"
            "    let mut cx = AutoRealm::new_from_handle(cx, obj.handle());\n"
            "    let cx = &mut cx;\n"
            f"{cross_origin}"
            "    FillGlobal::<D>(cx, obj.handle());\n"
            "\n"
            "    root\n"
            "}\n"
            f"{isolated}"
            "\n"
            "/// Gives `global`, the global object of the current realm, its interfaces, prototype and own properties.\n"
            "fn FillGlobal<D: DomTypes>(cx: &mut JSContext, global: HandleObject) {\n"
            "    defer_all_exposed_interfaces::<D>(cx, global);\n"
            "\n"
            "    rooted!(&in(cx) let mut canonical_proto = ptr::null_mut::<JSObject>());\n"
            "    GetProtoObject::<D>(cx, global, canonical_proto.handle_mut());\n"
            "    set_global_prototype(cx, global, canonical_proto.handle());\n"
            "\n"
            "    define_global_properties(\n"
            "        cx,\n"
            "        global,\n"
            f"        {members},\n"
            f"        {constants},\n"
            f"        {unforgeable},\n"
            "    );\n"
            "}\n"
        )


def has_boa_wrap(descriptor: Descriptor) -> bool:
    """Whether the Boa back end writes `Wrap` for an interface: a concrete interface that is not a global (issue
    22), an iterator interface included (issue 21)."""
    interface = descriptor.interface
    return descriptor.concrete and not interface.isCallback() and not descriptor.isGlobal()


class CGBoaDomTypes(CGThing):
    """`DomTypes.rs` with one more bound on the type of each interface that has an identity: the three traits of
    `js::dom` that the generated glue needs of `D::Node` (the generic accessors unwrap a `this` by the prototype
    id of `js::dom::HasPrototype`, ask `derives` of `js::dom::DomObject`, and `Wrap` reflects through
    `js::dom::PrototypeInitializer`). The crate's own traits of the same names are in the bound already, and are
    not the same traits (milestone 3, issue 6: `bridge!`); the generated identity of each concrete interface
    (issue 8) implements both."""

    BOUND = re.compile(r"^(\s*type (\w+): )(.*)(crate::reflector::HasPrototype)(.*;)$", re.MULTILINE)

    def __init__(self, thing: CGThing, config: Configuration) -> None:
        CGThing.__init__(self)
        self.thing = thing
        self.config = config

    def define(self) -> str:
        def add(match: re.Match[str]) -> str:
            if not has_identity(self.config.getDescriptor(match.group(2))):
                return match.group(0)
            return (
                f"{match.group(1)}{match.group(3)}{match.group(4)} + js::dom::DomObject + js::dom::HasPrototype"
                f" + js::dom::PrototypeInitializer{match.group(5)}"
            )

        return self.BOUND.sub(add, self.thing.define())


class BoaBackend(Backend):
    name = "boa"
    import_module = "crate::import::module"

    def __init__(self) -> None:
        self.missing = load_missing_names()

    def identity_in_bindings(self, generic: bool) -> bool:
        # The identity of an interface is in `ConcreteInheritTypes.rs`, where the test build can compile it (the
        # files of `ConcreteBindings/` need `Wrap`, which is issue 9), and so is the sub-crates' (`generic`): the
        # `CGIDLInterface` that the bindings of a sub-crate would have names the interface's `Class`, which Boa does
        # not have (milestone 4, issue 2).
        return False

    def iterator_derives_required(self) -> bool:
        return False

    def iterator_derives(self, descriptor: Descriptor, generic: bool) -> CGThing | None:
        # An iterator is told by the prototype id of its own interface (`PrototypeList::iterator_id`, issue 21), not
        # by its class: there is no `Class` of the interface to compare with.
        return None

    def prototype_list_things(
        self, config: Configuration, protos: list[str], proto_ranges: dict[str, tuple[int, int]]
    ) -> list[CGThing]:
        return [CGAncestors(config, protos, proto_ranges), CGBoaIteratorIds(config, protos)]

    def concrete_inherit_types(
        self,
        config: Configuration,
        only_interfaces: set[str],
        generic: bool,
        imports: Sequence[CGThing],
        typeIdCode: Sequence[CGThing],
        allprotos: Sequence[CGThing],
    ) -> list[CGThing]:
        """`ConcreteInheritTypes.rs` for Boa: the identity of each interface, the impls that SpiderMonkey's file has
        for `Castable` and `DerivedFrom`, and `Inherits` for each pair of an interface and one of its ancestors."""
        descriptors = [
            d
            for d in config.getDescriptors(register=True, isCallback=False)
            if d.name in only_interfaces and has_identity(d)
        ]
        things: list[CGThing] = [
            CGGeneric(
                "use crate::dom::bindings::conversions::{DerivedFrom, IDLInterface};\n"
                "use crate::dom::bindings::inheritance::{Castable, HasParent};\n"
                "use crate::dom::types::*;\n"
                "use script_bindings::codegen::PrototypeList;\n"
                "use script_bindings::reflector::Reflector;\n"
                "use script_bindings::utils::DOMClass;\n\n"
            )
        ]
        if generic:
            # A sub-crate includes this file in the module of its generated bindings (`script_webgpu/lib.rs`), which
            # already has `IDLInterface`, `PrototypeList`, `Reflector` and `DOMClass`, so a second import of any of them
            # is an error (E0252). What it lacks is what `Castable` and `DerivedFrom` are.
            things = [
                CGGeneric(
                    "use crate::dom::bindings::conversions::DerivedFrom;\n"
                    "use crate::dom::bindings::inheritance::Castable;\n"
                    "use crate::dom::types::*;\n\n"
                )
            ]
        if typeIdCode:
            things.insert(0, CGGeneric("use script_bindings::codegen::InheritTypes::*;\n"))
            things += boa_type_ids(config, only_interfaces, generic)
        for descriptor in descriptors:
            things.append(CGBoaIdentity(descriptor, generic))
        things += list(allprotos)
        for descriptor in descriptors:
            things.append(CGBoaInherits(descriptor, generic))
        return things

    def descriptor_root(
        self, cgDescriptor: CGThing, descriptor: Descriptor, config: Configuration, soleDescriptor: bool
    ) -> CGThing:
        """What `CGDescriptor` writes for SpiderMonkey, less everything that is the engine's glue: the constants,
        the `...Methods` trait, and a note for each piece of glue that is not written yet."""
        assert not descriptor.concrete or not descriptor.interface.isCallback()
        reexports = []
        notes = "\n".join(f"// boa: not yet written: {what} ({issue})" for what, issue in glue_not_written(descriptor))
        things: list[CGThing] = [CGGeneric(notes)]

        # Step a (issues 9 and 10 of the milestone's document): the entry points of the members, the tables that the
        # prototype object and the interface object are made from, `Wrap`, and the objects of the interface.
        things.append(CGBoaMembers(descriptor))
        if has_boa_wrap(descriptor):
            things.append(CGBoaWrap(descriptor))
            reexports.append("Wrap")
        elif descriptor.concrete and descriptor.isGlobal() and not descriptor.interface.isCallback():
            things.append(CGBoaWrapGlobal(descriptor))
            reexports.append("Wrap")

        # The same as `CGDescriptor` does: no module for constants if there are none.
        constMembers = [CGConstant(m) for m in descriptor.interface.members if m.isConst()]
        if constMembers:
            things.append(
                CGNamespace.build([f"{descriptor.name}Constants"], CGIndenter(CGList(constMembers)), public=True)
            )
            reexports.append(f"{descriptor.name}Constants")

        if not descriptor.interface.isCallback():
            interfaceTrait = CGInterfaceTrait(descriptor, config.getDescriptorProvider())
            things.append(interfaceTrait)
            if not interfaceTrait.empty:
                reexports.append(f"{descriptor.name}Methods")
        elif constMembers:
            # A callback interface with constants (`NodeFilter`) ends with their module, whose last line is a
            # comment: without a line after it, the namespace's closing brace is part of the comment.
            things.append(CGGeneric("\n"))

        # The objects of the interface (issue 10): `GetProtoObject`, `GetConstructorObject`, `DefineDOMInterface`
        # and `ConstructorEnabled` are SpiderMonkey's text, over the world's tables; `CreateInterfaceObjects` is
        # Boa's.
        if has_interface_objects(descriptor):
            interface = descriptor.interface
            if not interface.isCallback() and not interface.isNamespace():
                things.append(CGGetProtoObjectMethod(descriptor))
                reexports.append("GetProtoObject")
            if interface.hasInterfaceObject():
                if descriptor.shouldHaveGetConstructorObjectMethod():
                    things.append(CGGetConstructorObjectMethod(descriptor))
                    reexports.append("GetConstructorObject")
                if descriptor.register:
                    things.append(CGDefineDOMInterfaceMethod(descriptor))
                    reexports.append("DefineDOMInterface")
                    things.append(CGBoaConstructorEnabled(descriptor))
            things.append(CGBoaCreateInterfaceObjects(descriptor))

        root: CGThing = CGImports(
            CGList(things, "\n"),
            descriptors=[descriptor],
            callbacks=[],
            dictionaries=[],
            enums=[],
            typedefs=[],
            imports=[f"{self.import_module}::*"],
            config=config,
        )
        root = CGWrapper(CGNamespace(toBindingNamespace(descriptor.name), root, public=True), post="\n")

        if reexports:

            def reexportedName(name: str) -> str:
                if name.startswith(descriptor.name):
                    return name
                if not soleDescriptor:
                    return f"{name} as {descriptor.name}{name}"
                return name

            names = ", ".join([reexportedName(name) for name in reexports])
            namespace = toBindingNamespace(descriptor.name)
            root = CGList([CGGeneric(f"pub use self::{namespace}::{{{names}}};"), root], "\n")
        return root

    def shared(self, kind: str, name: str, thing: CGThing) -> CGThing:
        return BoaConversions(kind, name, thing, self)

    def registration_things(self, config: Configuration) -> list[CGThing]:
        # Boa has no static tables to set up and no proxy handlers to register before an interface is defined:
        # interface objects are made in each realm (D7, issue 10), and so is the handler of each proxy
        # (`create_proxy_handler`, issue 20).
        return [
            CGGeneric(
                "// Boa has no handlers to register: each interface that has indexed or named properties makes its\n"
                "// own in each realm (`create_proxy_handler`, issue 20).\n"
                "pub fn RegisterProxyHandlers<D: DomTypes>() {}\n\n"
                "/// Boa has no static data to set up: interface objects are made in each realm (decision D7).\n"
                "pub fn InitAllStatics<D: DomTypes>() {}\n"
            ),
            CGBoaPrototypeMakers(config),
        ]

    def global_root(self, name: str, config: Configuration) -> CGThing | None:
        if name == "UnionTypes":
            from codegen import GlobalGenRoots

            return WithoutMissingImports(GlobalGenRoots.UnionTypes(config), self.missing)
        if name == "DomTypes":
            from codegen import GlobalGenRoots

            return CGBoaDomTypes(GlobalGenRoots.DomTypes(config), config)
        return None
