<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: the members of an interface are made at first use (issue 2485)

With Boa every realm (page, frame, worker) made a function object for every member of every DOM interface that
its global exposes. A page uses few interfaces.

## What SpiderMonkey does

The global object has a resolve hook (`resolve_global`, `components/script_bindings/utils.rs`): an interface's
constructor and prototype object are made when script first names it, and then with all their members.

## What Boa does now

The unit is the interface's **prototype object**. All its members are made together, when it is first asked for a
property. The constructor, the prototype object and the chain between them are made with the realm, as before.

- **Not the whole interface.** Lazy names on the global would need a hook on the global object and on every way
  that the engine reads it. The members are the larger part, but the two objects per interface are not small, as
  was written here first: by a heap profile at position 78 they take about 99 MiB. A trial of making them late is
  in [`late-interfaces.md`](late-interfaces.md).
- **Not the single member.** That needs a property value that is not made yet, which every read of a property
  slot, the inline caches' too, would have to look for.

## How nothing changes for script

Such an object has its own internal methods until the members are made (`boa_engine::object::late`, in our fork).
Then it gets the ordinary ones. Every short way and inline cache of the engine asks for the ordinary methods
before it looks at an object's storage, so none sees it half made.

| Script does | What happens |
| --- | --- |
| `Object.getOwnPropertyNames`, `Reflect.ownKeys`, `for`-`in`, `in`, a read, a write, `delete`, `defineProperty`, `freeze`, `preventExtensions` | The members are made first, then the ordinary method runs. |
| Order of the keys | The members go **before** what the object already has (constants, `constructor`, `Symbol.toStringTag`), as when all were made at once. |
| `Object.getPrototypeOf`, `setPrototypeOf`, `instanceof`, `isExtensible` | Nothing is made: the members do not depend on the prototype. |
| Changes `Array.prototype.forEach` (and the like) before it first uses `NodeList` | No difference: the functions that an iterable takes from `%Array.prototype%` are taken when the realm is made. |
| Changes a preference between | No difference: each member's condition is asked when the realm is made. |
| Changes `length` of `NodeList.prototype` before it first reads the `length` of a list | The list sees the change. The short way for `length` (`js::dom::proxy`) is only for the getter that the members were made with, and gets that getter as they are made: to read it with the realm would make them all (issue 2649). |
| Reads a member from another realm first | The function objects belong to the realm of the prototype object, which the pending members keep. |

## What is made with the realm, as before

Members of constructors (static), namespaces and global objects, `[LegacyUnforgeable]` members and constants.
An interface with `[Unscopable]` members (`Element`, `Document` and a few more) makes its members at once, because
`Symbol.unscopables` is defined on the prototype object afterwards; nearly every page uses these.

## Cost

The first read that reaches a prototype object makes all its members. A property that no object has makes the
members of the whole chain of that object, once.
