<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# 0007: Code made from `blur.xml`, which is under the LGPL

- **Status:** proposed; it becomes the decision when its pull request is merged
- **Date:** 1 January 2027
- **Issue:** [#2734](https://github.com/preck-dev/project-sisu/issues/2734), from the licence review of 0.9.0 ([licences-review-0.9.0.md](../licences-review-0.9.0.md))

## What is there

The crate `wayland-protocols-plasma` calls itself MIT. When it is built, it makes Rust code from protocol files of KDE's [Plasma Wayland Protocols](https://github.com/KDE/plasma-wayland-protocols). One of them, `blur.xml` (2015 Martin Gräßlin, 2015 Marco Martin), is under the LGPL 2.1 or later. The Linux program holds the code made from it, the interfaces `org_kde_kwin_blur_manager` and `org_kde_kwin_blur`, which `winit` uses. The Windows program does not. `cargo deny` sees only the licence of the crate.

## Decision

**The code stays, and the notice, the licence text and the source travel with it.**

- The licence page names the file, its authors and its licence, with the text of the LGPL 2.1.
- The Linux download holds `blur.xml`, unchanged, in `licences/wayland/`, and the text in `licences/LGPL-2.1.txt`. The release build fails without them.
- The source of the whole program, and `Cargo.lock` with the version of every crate, are public at the tag of the build, so a person can change `blur.xml` and build the program again with it (section 6 of the LGPL). The program's own licence, the MPL 2.0, forbids neither that change nor looking into the program to mend it; terms of use added later must not forbid them either.

## The other way

A build without the code. The browser window does not ask for blur, but `winit`'s feature `wayland` always brings the crate, so this needs a changed `winit`, which we would have to keep up to date. Rejected for now. If a later `winit` no longer brings the crate, the notice, the file and the text go.

## What holds it

`licence_pages.py check` fails on a file of a program's packages that names a licence of the GPL family and is not on a reviewed list, and on a page without a copyright line of a protocol file in use. The Linux release build also fails when the program holds an interface of a protocol file that the list of files in use does not name.
