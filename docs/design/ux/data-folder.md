<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Where the window keeps what a person does

- **Status:** built (issue [#1126](https://github.com/preck-dev/project-sisu/issues/1126))
- **Builds on:** [the settings](settings.md) (EN), [history](history.md) (HI, CL), [downloads](downloads.md) (DL13), [the tabs](tabs.md) (TB11), [a second window](windows.md)

Started with no option, the window keeps bookmarks, history, settings and the data of websites in a folder of the person's own account.

## 1. Which folder

| System | Folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\web-browser` |
| Linux and others | `$XDG_DATA_HOME/web-browser`; without that variable, or with one that is not a full path, `~/.local/share/web-browser` |

- **DF1. The name says what the program is, not what it is called.** The product has no name yet. If the folder is renamed later, the new build renames the old folder when it starts, and the data goes with it.
- **DF2. `--profile FOLDER`** names another folder, laid out the same way. **`--no-profile`** keeps nothing. A run of a check or for a picture (`--check…`, `--screenshot`) without `--profile` keeps nothing, so that no test touches a person's data.
- **DF3. The folder is made for its owner only** (mode 0700 on Linux; on Windows it inherits the rights of the account's own folder).

In the folder: the window's own files at the top, as `--profile` had them; `websites/`, what the engine keeps for sites; `version`, the number of the folder's layout (1); `lock`; and `inbox/` (section 2).

## 2. Two starts on one folder

- **DF4. One window at a time uses a folder.** It holds a lock on the file `lock` until it ends; the system gives the lock up also when the program is killed.
- **DF5. A second start hands its address to the first window** and ends with exit code 0. The first window opens it in a new tab (with no address: a new tab page) and asks for the keyboard. Text that is no address is refused, as at a first start, and not searched for. The address travels as a small file in `inbox/`, written beside and renamed, and removed by the window that takes it. Nothing goes over a network, and only the account that owns the folder can write there.
- **DF6. If nothing takes the address within 10 seconds,** the second window opens, keeps nothing and says so. The same for a second start with `--licences` or `--welcome`, whose page belongs to that start.

When the window gets [more than one window](windows.md), a second start opens a new window here instead of a tab.

## 3. When the folder cannot be used

- **DF7. A folder that cannot be made or written:** the window starts, keeps nothing and says so, in the panel over the page and at the top of Settings.
- **DF8. A folder of a newer version** (`version` is not 1): nothing in it is read or written, the window keeps nothing and says so. A later release that changes any file in a way that an older one cannot read raises this number.
- **DF9. One file of a newer form** (settings, bookmarks, history, zoom, downloads) is left as it is; the rest of the folder is used.

## 4. What Settings shows

- **DF10.** Privacy and protection has a group "What is kept on this computer": the folder's full path and a button "Open the folder", which opens it in the system's file manager. Where nothing is kept, a sentence says why in its place.

## 5. What is kept of websites, and for how long

This is the list for the privacy notice. All of it stays on this computer.

| What | Kept | Until | "Clear browsing data" |
| --- | --- | --- | --- |
| Cookies with an expiry date | yes | that date, at most 400 days from when the site set them | "Cookies and site data" |
| Cookies without one (session cookies) | while the window is open | the window closes, also when "the tabs of last time" are opened again | the same |
| `localStorage` | yes | cleared by the person or the site | the same |
| `sessionStorage` | while its tab is open | the tab or the window closes | the same |
| The list of sites that asked for encrypted connections only | yes | the time the site gave | the same: the whole list |
| Passwords of HTTP sign-ins | while the window is open | the window closes | the same |
| The HTTP cache | in memory only | the window closes | "Cached files" |
| IndexedDB, the Cache API, service workers | the window does not turn them on | | |

**With "Delete cookies and site data on close" (the setting `site_data.clear_on_close`, which "Privacy first" turns on),** everything in `websites/` is deleted when the window closes, and again at the next start before the first page, which covers a window that was killed. The value at the close counts. There is no list of sites to keep yet, so no site is left out.

| With that setting on | Kept until |
| --- | --- |
| Cookies, `localStorage`, the list of sites that asked for encrypted connections only | the window closes (after a killed window: the next start) |

The window's own lists: history 90 days (and at most 5,000 pages); bookmarks, settings, zoom by site and the list of downloads until the person removes them; answers to sites until removed, and "Always allow" is taken back after 8 weeks without use; the open tabs only with "the tabs from last time", and once after the window stopped drawing ([rule TB12 of the tabs](tabs.md)). Downloaded files are the person's own and stay.

For the tiles of the new tab page the window keeps `sites.json` (the pinned sites, and the sites removed from the row) and `site-icons.bin` (the icons of sites that are in the history: the first that a page shows after a visit, at most 512 KiB in all, none from a private window or while the history is off). An icon goes when its site leaves the history. "Clear browsing data" with the history removes every icon and the list of removed sites; pinned sites stay until the person removes them.

The window also keeps the number of blocked requests for each of the last seven days (`blocked-count.json`), with no address and no name of a site. It is removed when "Show how much was blocked" is switched off. Days older than seven are not counted, but they leave the file only when the next blocked request is counted.

## 6. Limits

- Cookies and the list of sites that asked for encrypted connections are written within some seconds of a change (at most every 5 seconds), and when the window is closed (issue #2900). A window that is killed, or a computer that loses power, loses what changed in the last seconds before. After cookies are cleared, of one site or of all, the file is written before the window says that it is done. If it cannot be written (a full disk, a file that another program holds), or the disk does not answer within 5 seconds, the window says that the cookies may not be cleared on the disk yet; the write is tried again every 5 seconds, and pages go on loading meanwhile (issue #2931).
- After all cookies and site data are cleared, the list of sites that asked for encrypted connections is not written again before the window is closed, and then removed.
- A cookie that has expired leaves the file at the next write of the file.
- Nothing in the folder is encrypted. Whoever can read the account's files can read it.
- "Clear" removes entries; it does not overwrite the disk.
