/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */
/*
 * The origin of this IDL file is
 * https://webassembly.github.io/spec/js-api/
 *
 * Boa builds only: SpiderMonkey has its own `WebAssembly` (docs/design/boa-swap/milestone-8.md,
 * section 2). The parser does not know `[LegacyNamespace]`, so `Bindings.conf` says that
 * `Module` and `Instance` belong to the namespace. The error types are not WebIDL.
 *
 * Off by default: a compile is held to an estimate only (section 7, issue 1990).
 */
// skip-unless ENGINE_BOA

dictionary WebAssemblyInstantiatedSource {
  required Module module;
  required Instance instance;
};

[Exposed=(Window,Worker), Pref="dom_webassembly_boa_enabled"]
namespace WebAssembly {
  boolean validate(BufferSource bytes);
  [NewObject, Throws] Promise<Module> compile(BufferSource bytes);

  [NewObject, Throws] Promise<WebAssemblyInstantiatedSource> instantiate(
      BufferSource bytes, optional object importObject);
  [NewObject, Throws] Promise<Instance> instantiate(
      Module moduleObject, optional object importObject);

  // <https://webassembly.github.io/spec/web-api/>
  [NewObject] Promise<Module> compileStreaming(Promise<Response> source);
  [NewObject, Throws] Promise<WebAssemblyInstantiatedSource> instantiateStreaming(
      Promise<Response> source, optional object importObject);

  // `Tag` in the standard: an object that `js::wasm` keeps.
  [Throws] readonly attribute object JSTag;
};

enum ImportExportKind {
  "function",
  "table",
  "memory",
  "global",
  "tag"
};

dictionary ModuleExportDescriptor {
  required USVString name;
  required ImportExportKind kind;
};

dictionary ModuleImportDescriptor {
  required USVString module;
  required USVString name;
  required ImportExportKind kind;
};

[Exposed=(Window,Worker), Pref="dom_webassembly_boa_enabled"]
interface Module {
  [Throws] constructor(BufferSource bytes);
  static sequence<ModuleExportDescriptor> exports(Module moduleObject);
  static sequence<ModuleImportDescriptor> imports(Module moduleObject);
  // `sequence<ArrayBuffer>` in the standard: an array that `js::wasm` makes.
  static object customSections(Module moduleObject, DOMString sectionName);
};

[Exposed=(Window,Worker), Pref="dom_webassembly_boa_enabled"]
interface Instance {
  [Throws] constructor(Module module, optional object importObject);
  // `[SameObject]` in the standard, which the parser allows on interface types only.
  readonly attribute object exports;
};

enum TableKind {
  "externref",
  "anyfunc"
};

enum ValueType {
  "i32",
  "i64",
  "f32",
  "f64",
  "v128",
  "externref",
  "anyfunc"
};

dictionary MemoryDescriptor {
  required [EnforceRange] unsigned long initial;
  [EnforceRange] unsigned long maximum;
  boolean shared = false;
};

dictionary TableDescriptor {
  required TableKind element;
  required [EnforceRange] unsigned long initial;
  [EnforceRange] unsigned long maximum;
};

dictionary GlobalDescriptor {
  required ValueType value;
  boolean mutable = false;
};

[Exposed=(Window,Worker), Pref="dom_webassembly_boa_enabled"]
interface Memory {
  [Throws] constructor(MemoryDescriptor descriptor);
  [Throws] unsigned long grow([EnforceRange] unsigned long delta);
  [Throws] readonly attribute object buffer;
  // A buffer of a memory has a fixed length: `toResizableBuffer` is not there yet.
  [Throws] object toFixedLengthBuffer();
};

// `optional any value` of the standard is two operations here: `set(0)` gives the default and
// `set(0, undefined)` is a value, which the parser's `optional any` cannot tell apart.
[Exposed=(Window,Worker), Pref="dom_webassembly_boa_enabled"]
interface Table {
  [Throws] constructor(TableDescriptor descriptor, optional any value);
  [Throws] unsigned long grow([EnforceRange] unsigned long delta);
  [Throws] unsigned long grow([EnforceRange] unsigned long delta, any value);
  [Throws] any get([EnforceRange] unsigned long index);
  [Throws] undefined set([EnforceRange] unsigned long index);
  [Throws] undefined set([EnforceRange] unsigned long index, any value);
  [Throws] readonly attribute unsigned long length;
};

[Exposed=(Window,Worker), Pref="dom_webassembly_boa_enabled"]
interface Global {
  [Throws] constructor(GlobalDescriptor descriptor, optional any v);
  [Throws] any valueOf();
  [Throws] attribute any value;
};

dictionary TagType {
  required sequence<ValueType> parameters;
};

[Exposed=(Window,Worker), Pref="dom_webassembly_boa_enabled"]
interface Tag {
  [Throws] constructor(TagType type);
};

dictionary ExceptionOptions {
  boolean traceStack = false;
};

[Exposed=(Window,Worker), Pref="dom_webassembly_boa_enabled"]
interface Exception {
  [Throws] constructor(Tag exceptionTag, sequence<any> payload,
                       optional ExceptionOptions options = {});
  [Throws] any getArg(Tag exceptionTag, [EnforceRange] unsigned long index);
  [Throws] boolean is(Tag exceptionTag);
  // `(DOMString or undefined)` in the standard.
  readonly attribute any stack;
};
