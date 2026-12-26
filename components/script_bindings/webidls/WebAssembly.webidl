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
 * Off by default until `Memory`, `Table` and `Global` are there (section 7).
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
