# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# The README.txt of the Linux archive. build.sh leaves out these lines and puts in the version.
The browser window, version @VERSION@, for Linux (x86-64)

This is an unsigned test build of an unfinished browser. It cannot yet run real web sites well.

It starts on Ubuntu 22.04 and newer, Debian 12 and 13, and Fedora (the release that was current
when it was built). Unpack it, keep the files together, and start it in a desktop session
(X11 or Wayland):

    ./preck-shell
    ./preck-shell --software      draws the window on the processor, without the graphics card

What must be installed. A desktop installation usually has all of it.

Ubuntu and Debian:

    sudo apt install ca-certificates fontconfig fonts-dejavu-core libstdc++6 libx11-6 \
        libx11-xcb1 libxcursor1 libxrandr2 libxi6 libxkbcommon0 libxkbcommon-x11-0 \
        libwayland-client0 libwayland-cursor0 libwayland-egl1 libegl1 libgl1 libegl-mesa0 \
        libgl1-mesa-dri

Fedora:

    sudo dnf install ca-certificates fontconfig dejavu-sans-fonts libstdc++ libX11 libX11-xcb \
        libXcursor libXrandr libXi libxkbcommon libxkbcommon-x11 libwayland-client \
        libwayland-cursor libwayland-egl libglvnd-egl libglvnd-glx mesa-libEGL mesa-dri-drivers

Vulkan (libvulkan1 or vulkan-loader, with the card's driver) is used to draw the window where it
is there.

Optional; the browser starts without them:

- The button that chooses a bookmarks file, and a page that asks for a file, use the desktop's file
  portal, through libdbus-1.so.3 (libdbus-1-3 on Ubuntu and Debian, dbus-libs on Fedora), or else
  zenity. With neither, type the place of the bookmarks file; a page cannot be given a file then.
- Opening a download or its folder needs xdg-open (the package xdg-utils).

preck-shell        looks for the libraries and starts the program
preck-shell.bin    the browser window, with tabs, bookmarks, history, downloads and settings
LICENCES.html      the licences of the parts it is built from, and the tag its source is at;
                   the program shows the same page: ./preck-shell --licences
resources          files that the program uses
licences           the libraries that it expects from the system, and their licences
SOURCE.txt         which commit it was built from and where its source is

How to run it, and what is known not to work: docs/shell.md in the repository.

This program is built without a media library: it plays no audio or video.

The program is under the Mozilla Public Licence 2.0 (LICENSE).
