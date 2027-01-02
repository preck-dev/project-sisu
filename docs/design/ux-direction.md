<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# UX direction: how the major browsers work, and a direction for ours

- **Status:** the owner answered the seven decisions of [section 7](#7-decisions-for-the-owner) on 10 December 2026. The sections that follow were written as recommendations; where an answer changed one, it says "(changed by decision N)" and, where it helps, quotes the earlier recommendation as such
- **Date:** 10 December 2026
- **Issue:** [#63](https://github.com/Preckster/project-sisu/issues/63)
- **Changed:** 11 December 2026, after [the specification of the requests the browser makes on its own](own-requests.md) (#176) was merged: principle 4 of [section 5.1](#51-principles) now names those requests, and item 13 of [section 8](#8-what-the-minimal-window-of-55-should-already-respect) has a note that it speaks of the minimal window. Issue [#218](https://github.com/Preckster/project-sisu/issues/218) asks for the first, and both places are marked "(changed after the specification of own requests)"
- **Looked at again:** 20 December 2026, for issue [#480](https://github.com/Preckster/project-sisu/issues/480). [A fresh look at the big browsers](ux/fresh-look.md) found nothing that changes this direction, and [sketches of the whole window](ux/sketches.md) draw it. Neither changes a sentence of this document
- **Builds on:** the roadmap's [Architecture](../../ROADMAP.md#architecture), [Features](../../ROADMAP.md#features), [Platforms](../../ROADMAP.md#platforms) and [Privacy commitments](../../ROADMAP.md#privacy-commitments), and issue [#55](https://github.com/Preckster/project-sisu/issues/55) (the minimal window)

The roadmap has the interface written from scratch in Iced, and phase 2 adds tabs, bookmarks, settings and downloads. Almost none of it exists yet. This document looks at how nine browsers handle the things a person does every day, sorts what they do into what serves the person and what serves the maker's business, and recommends a direction for ours, with two alternatives. It ends with the decisions that only the owner could take, and their answers, what the minimal window of #55 should already respect, and the follow-up issues this work suggests.

It is a study of other products and a proposal, adjusted to the owner's answers. It is not a specification, and nothing in it has been tested with users of this browser, because there are none yet.

## In brief

| Question | Answer |
| --- | --- |
| What should it feel like? | A familiar browser that is quiet. Tabs along the top, one toolbar, one address field, one menu. A person who has used Firefox, Chrome, Brave or Edge should be able to use it without being taught anything. |
| Why not something bolder, like Arc or Zen? | The engine is already the new thing, and early versions will not open every site. The Browser Company wrote that Arc was "simply too different, with too many new things to learn, for too little reward" for most people, and Arc is being switched off on 22 December 2026.[53][54] Firefox, Chrome and Brave now offer vertical tabs, each as a choice with tabs along the top as the default,[1][16][26] and so does Edge.[44] We will not: sidebars are ruled out and vertical tabs are no longer planned (changed by decision 1). Tabs stay along the top. |
| What do we leave out that the others have? | Everything that is there for a business we do not have: an account button, sponsored tiles and suggestions, a news feed, a rewards programme, an assistant button, a VPN button, a first-run request to become the default browser, and choices that are ticked in the maker's favour. Section 4.1 lists where each was seen. |
| How is privacy shown? | In one place. One button at the left of the address field opens one panel for this site: whether the connection is encrypted, whether blocking is on and what was blocked, what the site has been allowed to do, and what to try if the site is broken. |
| When does the browser speak first? | Only when the person has to decide something: a site asks for a permission after the person has clicked, a download looks dangerous, a certificate is wrong, an update is waiting. It never asks to be the default, to sign in, to rate it, or to donate. |
| What is the largest risk found? | Accessibility. Iced has no support for screen readers; its issue for it has been open since October 2020.[68] The roadmap lists WCAG 2.2 and EN 301 549 as standards the project follows, and leaves accessibility unplaced. The route has to be found before much interface is written ([section 9](#9-findings-about-the-plan), finding 1). Screen-reader support on Windows does not gate the first public release (changed by decision 5). |
| What did the owner decide? | Seven things, answered on 10 December 2026 in [section 7](#7-decisions-for-the-owner): familiar and quiet, with no sidebars and no vertical tabs; Brave Search as the default search engine (changed on 1 January 2027, issue #2711), Qwant until then; two protection modes, User-friendly and Privacy first, chosen at installation; no mention of donations anywhere in the browser; screen-reader support on Windows does not gate the first public release; a privacy notice and terms before first use; English only for the first release. |

## 1. What issue #63 asks for, and where it is

| Issue #63 asks for | Where |
| --- | --- |
| The major browsers compared on everyday flows, with sources, saying which were seen running | [Section 2](#2-what-was-looked-at-and-how) and [section 3](#3-the-browsers-flow-by-flow) |
| What fits this project, and which patterns serve a business model we do not have | [Section 4](#4-what-fits-this-project) |
| A recommended direction with reasons, and one or two alternatives | [Section 5](#5-the-recommended-direction) and [section 6](#6-two-alternatives) |
| Decisions for the owner, listed separately | [Section 7](#7-decisions-for-the-owner) |
| What phase 1's minimal window (#55) should already respect | [Section 8](#8-what-the-minimal-window-of-55-should-already-respect) |
| No invented quotes or figures; assumptions marked | [Section 11](#11-assumptions-and-limits); every assumption in the text is marked "Assumption" |

## 2. What was looked at, and how

Everything was looked at on 10 December 2026. Browsers change every few weeks, so a claim here is a claim about that day.

| Browser | Version | How it was looked at |
| --- | --- | --- |
| Firefox | 162.0 | **Seen running** on Linux, and Mozilla's help pages |
| Chrome | no version: help pages only | **Sources only** for Chrome itself. **Chromium 156.0.8078.129 was seen running** as Debian packages it, which is not Google Chrome: it has no first-run flow and Debian sets its start page |
| Brave | 1.101.63 | **Seen running** on Linux, and Brave's help pages |
| Safari | the Safari User Guide for Mac as published that day | **Sources only.** Safari runs only on Apple's systems |
| Edge | 158.0.4370.61 | **Seen running** on Linux, except its first-run screen, which did not draw; and Microsoft's help pages |
| Vivaldi | 8.3.4191.55 | **Seen running** on Linux, and Vivaldi's help pages |
| Zen | 1.25.1b | **Seen running** on Linux, and Zen's documentation |
| Mullvad Browser | 16.0.4 | **Seen running** on Linux, and Mullvad's pages |
| Arc | no version | **Sources only**, and only two pages: its help centre refused to be read by a program, and Arc does not run on Linux |

**How the browsers were run.** Each was downloaded from its maker (Chromium was the package Debian provides), started with a new, empty profile in a virtual display of 1366 by 860 pixels, used without signing in to anything, and closed. The steps taken and what each screen showed are written down in [ux/observations.md](ux/observations.md). In this document, **(seen)** after a statement means it comes from that record and not from a source.

**What this does not cover.** Nothing was run on Windows, which is the first platform; where a browser differs between Windows and Linux, this document does not know. Nothing was run on macOS. Pages opened in the browsers were few (one news site and one permissions test page). No person was watched using any of these browsers, and no interviews were held.

**How to read the references.** A number in square brackets, such as [5], points to the list of [sources](#sources) at the end. Each was fetched on 10 December 2026. For all but two, the sentences this document relies on were copied from the page and compared with the page's text by a program; [ux/evidence.md](ux/evidence.md) gives those sentences and says which two have none. That check shows the sentence was on the page. Whether it supports what is said here is the author's reading, and a reviewer can check it against the same file.

**Screenshots of the other browsers are not in the repository.** They show other makers' logos and artwork. Assumption: adding them to a repository under MPL 2.0 would need each maker's permission, which nobody has asked for. The written record stands in for them.

## 3. The browsers, flow by flow

### 3.1 First run and import

| Browser | What happens the first time it starts |
| --- | --- |
| Firefox | A box over the window: "By continuing, you agree to the Firefox Terms of Use and our Privacy Notice", with one button, Continue. A closed row, "Manage diagnostic and interaction data", holds two boxes: sending technical and interaction data is ticked, sending crash reports is not. Four more steps follow: default browser (ticked), theme, extensions, and "Sign up or sign in". Each of those four can be skipped (seen). Passwords cannot be brought from Chrome directly on Windows or Linux; they go through a CSV file.[6] |
| Chrome | Not seen. Chrome brings in bookmarks from other browsers as an HTML file that the other browser exports.[14] Signing in is described as the way to get bookmarks and passwords on all devices.[17] Chromium as Debian packages it has no first-run flow at all (seen). |
| Brave | Four steps in a tab: "Set Brave as default browser" or Skip; theme; an invitation to share search data, answered with "Sure, I'll help" or "Maybe later", with no plain "No"; and two boxes, both ticked, for crash reports and for "private and anonymous product insights" (seen). Brave's help describes its product analytics, which it calls P3A, as collecting no personal information.[27] Bookmarks can be imported from another browser or from an HTML file.[29] |
| Safari | If Chrome or Firefox is the default browser, Safari can import bookmarks, history and passwords by itself "when you first start using Safari".[32] |
| Edge | Not seen: the first screen stayed empty in the virtual display. On the next start the new tab page showed a cookie-consent banner of its own (section 3.4). |
| Vivaldi | Ten steps. The first has two switches, both off: set up for keyboard use and assistive technology, and share crash reports, with a plain note of what a crash report contains. Then: an account (the only button is Skip), default browser and import (both ticked), where to import from, the level of blocking, the layout (six, with pictures), the theme, the panels, web panels, and mail and calendar (off) (seen). |
| Zen | Seven steps, each with a Back link: import, colours, search engine, "Block ads and trackers?" (yes is chosen), favourite apps, "Make Zen your default?" (no is chosen), done. It asks for no account and asks nothing about data collection (seen); its privacy policy says "We don't collect data".[59] |
| Mullvad Browser | Nothing. It opens on its start page (seen). |
| Arc | Not looked at. |

What this tells us:

- **The length of the first run follows what the maker wants from the person.** Mullvad Browser and Debian's Chromium ask for nothing, and show no first-run flow (seen).
- **Defaults are set in the maker's favour in three of the four first-run flows seen.** Firefox ticks "default browser" and data sharing; Brave ticks both kinds of data sharing; Vivaldi ticks "default browser" (seen). Zen chooses "no" for default browser, and Vivaldi leaves crash reports off (seen). A choice made for the person in order to steer them is a named deceptive pattern, preselection.[64]
- **Importing is how a person arrives.** Every flow seen that asks anything asks about import or shows a link to it (seen), and the common format between browsers is a bookmarks file in HTML.[14][29][32]

### 3.2 The window: tabs, address bar, toolbar, menus

| Browser | Layout |
| --- | --- |
| Firefox | Tabs on top. One toolbar: sidebar button, back, forward, reload, a shield, the address field, bookmark star, a "VPN" button, an account button, extensions, menu (seen). Vertical tabs are a choice, reached by right-clicking the toolbar or the tab strip; the sidebar can sit left or right.[1] Tab groups are made by dragging one tab onto another, and are kept on the device only.[2] |
| Chrome / Chromium | Tabs on top, with a tab-search button; one toolbar: back, forward, reload, home, address field, profile, menu (seen in Chromium). "Show tabs vertically" is in the menu of the tab strip and took effect at once; the toolbar moved up beside the window buttons (seen in Chromium). Chrome announced vertical tabs on 7 April 2026 as an option.[16][15] Tabs can be pinned and grouped.[15] |
| Brave | Tabs on top. Toolbar: back, forward, reload, bookmark, address field with the Shields and Rewards buttons inside its right end, then Wallet, the assistant, menu; and a strip down the right edge with the assistant, calls, wallet, bookmarks and reading list (seen). Vertical tabs are a choice in the tab's menu.[26] |
| Safari | Tabs either in their own bar below the toolbar ("Separate") or moved up into the toolbar ("Compact"), where the active tab is the address field.[33] Tab Groups live in a sidebar, and Safari can sort tabs into topics by itself.[34] Profiles keep work and personal browsing apart.[39] |
| Edge | Tabs on top with a tab-actions button; toolbar: back, reload, address field, favourites, profile, menu, and a "Chat" button for the assistant (seen). Vertical tabs are a choice from the tab-actions button.[44] |
| Vivaldi | The layout is chosen at first run from six: Simple, Classic, Vertical Left, Vertical Right, Auto-hide, Bottom. "Classic" has tabs on top, a toolbar, a bar of panels down the left edge and a status bar along the bottom (seen). Tabs can be stacked in groups, shown in a second row, compactly, or as an accordion.[48] |
| Zen | No tab strip and no toolbar row. A sidebar on the left holds the navigation buttons, the address field, pinned tabs in folders, and the tab list; the page is a card beside it (seen). Workspaces group tabs; a compact mode hides the bars.[56][57] |
| Mullvad Browser | Tabs on top; toolbar: back, forward, reload, address field, three buttons (by their icons: reset, Mullvad's extension, the blocker), menu. No account, sidebar, assistant or VPN button (seen). |
| Arc | A sidebar with Spaces, Folders and Pinned Tabs, as its farewell page names them.[53] |

What this tells us:

- **Tabs on top with one toolbar is the shared default.** Firefox, Chromium, Brave, Edge and Mullvad Browser start that way (seen); Safari documents it as one of two layouts.[33] Only Zen starts with a sidebar, and Arc did.[53]
- **Vertical tabs have become an ordinary option.** Firefox, Chrome and Brave have them.[1][16][26] So does Edge.[44] All four offer them as a choice.
- **The toolbar is where the business shows.** Firefox carries a VPN and an account button, Brave carries Rewards, Wallet and an assistant, Edge carries a profile button with a red dot and a "Chat" button (seen). Brave sells a separate edition, Brave Origin, described as "A minimalist browser that lets you manage (or totally remove) features found in the free version of Brave", as a one-time purchase.[30] People will pay to have these things taken away.
- **Arc's maker measured how little its new ideas were used.** "Only 5.52% of DAUs use more than one Space regularly", in its own letter; DAUs are its daily users.[54]

### 3.3 Search and the address bar's suggestions

| Browser | What the address field suggests |
| --- | --- |
| Firefox | Typing four letters in a new profile brought eight suggestions from Google, in the language of the country the test machine's network is in (seen). Firefox Suggest can add suggestions from the web "including some sponsored suggestions".[3] |
| Chrome | Suggestions "based on your web and app activity" may appear while typing.[23] Not seen. |
| Brave | Suggestions from Brave Search appeared without being switched on, and a last row offered to send the text to the assistant (seen). |
| Safari | Not looked at beyond the name of the field: Smart Search field.[33] |
| Edge | Not looked at. |
| Vivaldi | The start page's search box named its engine, Startpage (seen). Vivaldi earns from the search engines it installs.[52] |
| Zen | Asks for the search engine at first run, with Google chosen (seen). Opening a new tab brings up the address field as a floating box over the current page.[55] |
| Mullvad Browser | One row only: the typed text and "Search with DuckDuckGo" (seen). Its maker says why: there are "No search suggestions when you start typing" because turning them on sends what is typed to the search engine.[61] |
| Arc | Not looked at. |

What this tells us:

- **Suggestions from a search engine send every keystroke to it,** before the person has pressed Enter. Of the three browsers typed into, Firefox and Brave did this with a new profile (seen); the third, Mullvad Browser, does not, and its maker says why.[61]
- **The address field is sold.** Sponsored suggestions in Firefox,[3] and search deals as income in Vivaldi.[52]

### 3.4 New tab page

| Browser | What a new tab shows |
| --- | --- |
| Firefox | A search box; shortcuts, of which the first three were sponsored (Temu, AliExpress, adidas); a card asking for location for weather; clock, timer and checklist widgets (seen). Mozilla says the first two or three shortcuts are sponsored by default in some regions, to support the development of Firefox.[4] |
| Chrome | Shortcuts to often-visited sites; customising the page needs a Google account and Google as the search engine, and its "Cards" need sign-in.[20] Not seen. Debian's Chromium opens a search engine's page (seen). |
| Brave | A photograph, a search box, and three cards: counts of trackers and ads blocked, an invitation to turn on Brave News, and Brave Rewards, "Get paid for private ads you see in Brave" (seen). |
| Safari | A start page the person arranges: Favourites, frequently visited sites, a Privacy Report summary and more.[35] |
| Edge | A search box, preset tiles (Microsoft 365, Booking.com, Temu, Aliexpress, eBay, Facebook, Linkedin, Microsoft Store), a "Sign in" button, a news feed from MSN, and, the first time, a cookie-consent banner inside the browser's own page that stated the number of partners as 1019 (seen). |
| Vivaldi | A search box, five tiles of which two were shopping and travel sites, a weather card that already showed a town, and a "Privacy Report" card with counts (seen). Vivaldi earns from bookmark partners.[52] |
| Zen | None. The address field opens over the current page.[55] |
| Mullvad Browser | Its logo and two lines of text. No tiles, no search box, no feed (seen). |
| Arc | Not looked at. |

What this tells us:

- **The new tab page is the most-sold surface in a browser.** Sponsored tiles in Firefox,[4] preset shopping tiles in Vivaldi and Edge (seen), a rewards programme in Brave (seen), a news feed with an advertising consent banner in Edge (seen). Vivaldi says that it earns from bookmark partners.[52]
- **Two pages asked the network for something before the person did anything:** Vivaldi's weather card showed a town without a question, and Edge's page was in the local language (seen).
- **The one idea worth keeping is the count of what was blocked,** which Brave, Vivaldi and Safari all put on this page (seen).[35] It shows the browser working.

### 3.5 Privacy: indicators, permission prompts, private windows

| Browser | How protection and permissions are shown |
| --- | --- |
| Firefox | A shield at the left of the address field.[5] Its panel on a news site: the site's name, "Connection secure", a switch "Enhanced Tracking Protection is on", "If something looks broken on this site, try turning off protections", and a way to clear the site's data (seen). A count beside the shield is being introduced gradually.[5] The same news site showed its cookie-consent wall (seen). A location request appears as a small panel hanging from the address field, with Block and Allow, Allow being the coloured one (seen). A private window is dark purple with a mask, and says what is erased and that protections stay on (seen); Mozilla adds that it "does not make you anonymous on the Internet".[11] |
| Chrome / Chromium | A site can be allowed "this time", "while visiting the site", or never; and Chrome takes permissions back from sites not used recently.[18] The Incognito page says in two short lists what the browser will not save and who may still see the activity (seen in Chromium); third-party cookies are blocked there.[19] |
| Brave | A lion in the address field with a small number on it. Its panel: "Shields up for this site" with a large switch, "11 trackers, ads, and more blocked", advanced options folded away, and "If this site seems broken, try Shields down". The news site's cookie wall did not appear (seen). Shields are on for every site by default.[25] A location request shows a label in the address field, "Use your location?", and a panel with a list for how long the answer holds, set to the shortest, "until I close this site", and Block and Allow drawn alike (seen). A private window can also route through Tor, so that sites do not learn the real IP address.[28] |
| Safari | "Prevent cross-site tracking" in settings; a Privacy Report from the menu lists who was blocked; Safari shows sites a simplified description of the machine to make fingerprinting harder.[37][36] Private Browsing does not save the details of browsing.[38] |
| Edge | Three levels of tracking prevention, Basic, Balanced and Strict, with Balanced recommended.[43] The InPrivate page lists what it does and what it "doesn't do", including "Give you additional protection from tracking by default" (seen). |
| Vivaldi | Blocking has four levels, chosen at first run with "Light" selected, each with a plain note: "Sites might break" for Strong, "Sites will break" for Aggressive (seen).[49] |
| Zen | Offers to install a separate blocker, uBlock Origin, at first run (seen). |
| Mullvad Browser | Described by its maker as "a browser designed to minimize tracking and fingerprints".[60] Private browsing all the time, a blocker included, a fixed window size so that screens look alike, and telemetry "entirely disabled in the browser at compile time".[61] Cookies are cleared at every close and the setting is locked (seen). |
| Arc | Not looked at. |

What this tells us:

- **Blocking that is on by default changes what a person sees at once.** The same page had a consent wall in Firefox and none in Brave (seen). The roadmap builds in the same blocking library Brave uses.[31]
- **A number makes protection visible; a switch for this site makes breakage recoverable.** Brave shows both in one small panel, and Firefox is adding the number (seen).[5]
- **Prompts that hang from the address field do not stop the page,** and both browsers tested draw them that way (seen). Brave's goes further in two ways that favour the person: the shortest lifetime is the default, and the two answers look alike (seen).
- **Sites ask for permissions people do not want.** Mozilla measured that "about 99% of notification prompts go unaccepted, with 48% being actively denied", and then required a click or key press before a site may ask.[12] Chrome moved people who keep refusing to a quieter prompt.[13]
- **The honest private window says what it does not do.** Chromium and Edge both give the two lists side by side (seen).

### 3.6 Settings

| Browser | How settings are organised and found |
| --- | --- |
| Firefox | A tab. A search field on top. The first category, opened first, is "Account and synchronisation", and its first panel is "Psst, Firefox isn't your default" (seen). |
| Chromium | A tab, with search. The first category is "You and Google" (seen). |
| Brave | A tab, with search. "Get started" first, then Appearance, Content, Shields, Privacy and security, Web3, Leo, Sync and more (seen). |
| Safari | A settings window with panes; only the Tabs, Privacy and Profiles panes were read.[33][37][39] |
| Edge | A tab, with search and "Most searched" shortcuts. "Profiles" first, opening on three sign-in buttons, then Sync and Microsoft Rewards (seen). |
| Vivaldi | Its own window, with search; about twenty categories in groups, and a "Donate!" label in the corner (seen). |
| Zen | Not looked at. |
| Mullvad Browser | Firefox's settings without the account, password and assistant categories (seen). |
| Arc | Not looked at. |

What this tells us: settings as a tab with a search field is the common form, in five of the six seen. **The first thing in settings is what the maker most wants:** an account, in Firefox, Chromium and Edge (seen).

### 3.7 Downloads, bookmarks, history

| Browser | What was found |
| --- | --- |
| Firefox | A toolbar button whose arrow turns blue for unseen downloads; a panel with the last five; and a separate "Library" window holding downloads, history and bookmarks.[10] The Library opened as its own window (seen). |
| Chrome / Chromium | An icon appears beside the address field while a file downloads, and a tray opens when it finishes.[22] The menu holds Downloads, History, and "Bookmarks and lists" (seen in Chromium). |
| Safari | A downloads button that "isn't shown if the downloads list is empty".[42] |
| Brave, Edge, Vivaldi, Zen, Mullvad Browser, Arc | Not looked at for downloads, bookmarks or history, beyond what section 3.1 says about import. |

What this tells us: a downloads button that appears only when there is something to show, and a short list hanging from it, is common to the three looked at.[10][22][42] Firefox's separate Library window is the odd one out.

### 3.8 Keyboard use and accessibility

| Browser | What was found |
| --- | --- |
| Firefox | A long published list of shortcuts,[8] and, since version 147, a page for changing them.[9] |
| Chrome | A published list.[24] |
| Safari | A published list; whether Tab moves to buttons depends on a setting of the system.[40] |
| Edge | A published list,[47] and a page of accessibility features: reading aloud, caret browsing, high contrast.[46] |
| Vivaldi | Shortcuts can be edited,[51] and "Quick Commands", a box opened with F2 that searches the web, open tabs and history and can find and run a command.[50] Its first question at first run is whether to set up for keyboard and assistive technology (seen). |
| Brave, Zen, Mullvad Browser, Arc | Not looked at. Assumption: Brave follows Chromium's shortcuts, and Zen and Mullvad Browser follow Firefox's, since they are built from them. |

What this tells us: the common shortcuts are a standard in all but name. Ctrl+T opened a tab and Ctrl+L went to the address field in every browser where they were tried; a private window is Ctrl+Shift+P in Firefox and Ctrl+Shift+N in Brave, Chromium and Edge (seen). None of the browsers was tested with a screen reader, so this document says nothing about how well any of them does.

### 3.9 Updates, and how the browser asks for attention

| Browser | What was found |
| --- | --- |
| Firefox | Updates by itself in most cases; "Updates are applied after restarting Firefox".[7] |
| Chrome | Updates in the background when the browser is closed and reopened; if it has been open a long time, a pending update is shown and a "Relaunch" applies it.[21] |
| Safari | Comes with the operating system and is updated with it.[41] |
| Edge | Updates by itself when the browser restarts.[45] |
| Brave, Vivaldi, Zen, Mullvad Browser | Not looked at beyond what was on screen. Vivaldi's settings say updates bring "the latest security fixes" (seen). |
| Arc | Being switched off by its maker: "You will no longer be able to access or use Arc on macOS or Windows. Arc accounts will be deactivated".[53] |

What the browsers used their own voice for, in one session each, on a new profile (seen). "No" means it was not seen in that session:

| Asked for | Firefox | Brave | Edge | Vivaldi | Zen | Mullvad Browser |
| --- | --- | --- | --- | --- | --- | --- |
| To be the default browser | first run (ticked), and first panel of settings | first step of first run | not seen | first run (ticked) | first run ("no" chosen) | no |
| To sign in or make an account | first run, menu banner, settings | no | new tab page, settings | first run | no | no |
| To share data | first run (ticked, folded away) | first run, twice (ticked) | consent banner on new tab page | first run (off) | no | no |
| To use the maker's other services, or sponsored content | VPN button, sponsored tiles | Rewards, News, wallet, assistant | feed, tiles, assistant | shopping and travel tiles, "Donate!" | no | one line about its maker's VPN |

What this tells us: the quiet update, downloaded in the background and applied at the next start, is what Firefox, Chrome and Edge document.[7][21][45] Most of what a browser says unasked is said for the maker.

## 4. What fits this project

The roadmap commits the browser to telling sites honestly what it is, to no telemetry by default, to crash reports only if the person opts in, and to no advertising and no paid features (the roadmap said "donations are the only income" when this study was written; changed by decisions 2 and 4).[^roadmap] It builds in ad and tracker blocking from phase 2. It says early versions will "handle a narrower set of sites". Those sentences decide most of what follows.

[^roadmap]: [ROADMAP.md](../../ROADMAP.md), "Privacy commitments", "Built-in ad blocking", and the opening section.

### 4.1 Patterns that serve a business we do not have

| Pattern | Where it was found | Whom it serves | For us |
| --- | --- | --- | --- |
| Sponsored tiles on the new tab page | Firefox;[4] preset shopping tiles in Vivaldi and Edge (seen); Vivaldi earns from bookmark partners[52] | The maker's income | Never. Nothing is on the page that the person did not put there. |
| Sponsored suggestions in the address field | Firefox[3] | The maker's income | Never. |
| A news feed, with advertising | Edge (seen) | The maker's advertising business | Never. |
| A search engine chosen by contract | Vivaldi says so;[52] others not checked | The maker's income | Brave Search is the default engine (changed on 1 January 2027, issue #2711) ([decision 2](#7-decisions-for-the-owner)). A search arrangement with it is not ruled out (changed by decision 2), but it buys nothing in the browser: no sponsored suggestions, nothing on the new tab page, and suggestions stay off until asked for. |
| Account and sign-in requests | Firefox, Edge, Vivaldi (seen); Chrome's page needs sign-in to customise[20] | Keeping the person, and their data, with the maker | No account exists. If sync is ever built, it is found in settings and never advertised. |
| Buttons for the maker's other products | VPN in Firefox; Rewards, Wallet and assistant in Brave; "Chat" in Edge (seen) | Selling the other product | None. The toolbar holds only things for the page in front of the person. |
| Asking to be the default browser, already ticked, or again in settings | Firefox, Brave, Vivaldi (seen) | Market share | Asked once, on the welcome page, not ticked, never again. It stays available in settings. |
| Data sharing that is on unless switched off | Firefox, Brave (seen) | The maker's knowledge of its users | Off, by the roadmap's commitment. Crash reports are asked about when a crash happens. |
| A refusal worded as a delay: "Maybe later" | Brave (seen) | Getting a later yes | Every question has a plain "No". Being talked into something by its wording is a named deceptive pattern.[64] |
| Suggestions sent to a search engine as the person types | Firefox, Brave (seen); Chrome[23] | Convenience for the person; data for the engine | Off by default; one clear switch ([section 5.4](#54-the-address-field)). This one does serve people, so it is offered, not removed. |
| A browser that its maker can switch off | Arc: its accounts are being deactivated and it will stop working[53] | Control | The browser works with no network connection to us at all, and its data is in files the person owns. |

### 4.2 Patterns that fit

| Pattern | Where it was found | Why it fits |
| --- | --- | --- |
| One panel for this site: protection, with a switch and a count | Brave (seen); Firefox[5] | It shows the blocking the roadmap builds in, and makes a broken site recoverable in one click. |
| Prompts that hang from the address field and do not stop the page | Firefox, Brave (seen) | The person stays in control of the page.[63] |
| Permission for the shortest time by default; equal buttons | Brave (seen); "Allow this time" in Chrome[18] | Privacy first: a yes should not last longer than the need. |
| Taking back permissions that are not used | Chrome[18] | The same. |
| Sites may ask for notifications only after a click | Firefox, on its own measurements[12] | Fewer interruptions nobody wants. |
| A private window that lists what it does and what it does not | Chromium, Edge (seen) | Honesty, and it prevents a false sense of safety.[11] |
| A plain warning that a stronger setting breaks sites | Vivaldi (seen)[49] | The person can make an informed trade. |
| No first-run flow, or a very short one with no ticked boxes | Mullvad Browser, Debian's Chromium, Zen's default-browser step (seen) | Respect for attention. |
| A count of what was blocked on the new tab page | Brave, Vivaldi (seen); Safari[35] | It is the one honest thing a new tab page can say about the browser. |
| Vertical tabs as a choice | Firefox, Chrome, Brave, Edge[1][16][26][44] | Not taken (changed by decision 1: sidebars are ruled out and vertical tabs are no longer planned). The earlier recommendation was: people with many tabs ask for it, and it costs little if the tab list is built for it. |
| Settings as a tab, with search | Five of six seen | Nobody has to learn where a setting lives.[63] |
| Shortcuts that can be changed, and a box that runs any command by name | Firefox,[9] Vivaldi[50][51] | Keyboard users, and people whose assistive tools clash with a shortcut. |
| A downloads button that is there only when needed | Safari,[42] Chrome,[22] Firefox[10] | A quieter toolbar. |
| Quiet updates applied at the next start | Firefox, Chrome, Edge[7][21][45] | Security without interruption. |

### 4.3 What is particular to this project

Three things have no close match in the browsers studied.

1. **Sites will fail for our reasons, not the site's.** The roadmap says early versions handle a narrower set of sites, heavy web applications run slowly until phase 3, and protected video and calls come in phases 4 and 5. Every other browser here can assume the page works. Ours has to say plainly when it cannot do something yet, and give the person a way to report it.
2. **The browser tells sites what it is.** Some sites will refuse an unknown browser or send it a lesser page. The roadmap's answer is to contact such sites and list them publicly, not to pretend. The interface needs a place for that.
3. **There are no extensions until phase 4,** so nothing can be left for an extension to fix. Blocking, the per-site switch, clearing a site's data and changing shortcuts have to be in the browser itself.

### 4.4 Who it is for

Assumption: nobody has been interviewed. These four sketches are working guesses, built from the roadmap's phrase "people who put privacy and security first", and they hold until research replaces them ([follow-up 10](#10-proposed-follow-up-issues)). The plan for that research is [the research plan](research-plan.md) (#81). It has not been carried out yet, so the sketches stand as they were written.

| Sketch | Comes from | Needs first |
| --- | --- | --- |
| The person who switched once already for privacy | Brave or Firefox | To see that blocking works, to bring bookmarks, and not to be asked for anything |
| The person who is careful by profession | Any browser, hardened by hand | To see and control what leaves the machine; no surprises after an update |
| The person who lives on the keyboard | Vivaldi, or Firefox with extensions | Every command on a key, keys that can be changed |
| The person who uses a screen reader, magnifier or high-contrast mode | Whatever works with their tools | The interface and the page readable by those tools, on Windows |

## 5. The recommended direction

**A familiar frame, quiet by default, honest about what it does and cannot do.**

### 5.1 Principles

1. **Nothing to learn.** Where the large browsers agree, we do the same. Consistency with what people already know is one of the oldest rules of usable design.[63] Our differences are in what is absent and in how protection is shown, not in where the tabs are.
2. **The interface serves the person in front of it and nobody else.** No part of it exists to earn, to keep, or to count.
3. **Quiet.** The browser speaks first only when the person must decide. [Section 5.12](#512-updates-and-attention) lists every case.
4. **The interface itself sends nothing.** Opening a window, a new tab, the settings or the address field causes no network request. What the person asks for goes out, with whatever the pages they open ask for. Beyond that, three requests of the browser's own go out unasked, and no others: for a small signed file that says what is newest, for the blocker's lists, and for a newer version of the browser. A clock sets them off, about once a day and never at the moment of a start. No act in the interface does, but for one button with which the person asks for a check at once, and that check is then something the person asked for. The three hold nothing about the person, and two switches in the settings turn them off. [Their specification](own-requests.md#32-the-three-own-requests) lists them in its section 3.2, and [its rules UR1 and UR6](own-requests.md#4-the-rules-about-the-list) keep the list to three and the interface silent. This can be tested, and should be. (Changed after the specification of own requests: this principle used to say, after its second sentence, "Only what the person asks for goes out." Read by itself, that ruled out any check made by a clock, while [section 5.12](#512-updates-and-attention) plans updates that are fetched in the background.)
5. **Show the protection, in one place.** Blocking that cannot be seen is not believed, and blocking that cannot be switched off for one site makes people leave.
6. **Say what it cannot do.** An unsupported feature gets a plain sentence, not a blank page.
7. **No choice is made for the person in our favour.** Nothing is ticked that benefits the project; every question has a "No" that is as easy as the "Yes".
8. **Usable without a mouse and without sight.** WCAG 2.2 level AA, which the roadmap already names, is the measure: everything works from the keyboard, focus is always visible and never hidden, targets are at least 24 by 24 pixels, text contrast is at least 4.5 to 1.[62]

### 5.2 Layout

```text
+------------------------------------------------------------------------------+
| [ Example Domain   x ][ The Rust Book  x ][ + ]                   _   []   X |  tabs
+------------------------------------------------------------------------------+
|  <   >   R  | (S) example.org/guide/start                      * |   v    =  |  toolbar
+------------------------------------------------------------------------------+
|                                                                              |
|                                   the page                                   |
|                                                                              |
+------------------------------------------------------------------------------+

 <  >  R   back, forward, reload (it becomes "stop" while a page loads)
 (S)       the site button: connection, blocking, permissions (section 5.6)
 *         bookmark this page
 v         downloads; shown only when there is a download to show
 =         the menu
```

- **One row of tabs, one toolbar, the page.** No status bar, no sidebar, no side panel, no second toolbar (changed by decision 1: sidebars and side panels are ruled out, not only absent by default). The bookmarks bar is shown on the new tab page only, unless the person asks for it always; Firefox and Brave both showed theirs that way on a new profile (seen).
- **The toolbar holds seven things at most,** all about the page: back, forward, reload, the site button, the address field with the bookmark star inside it, downloads when there are any, the menu.
- **One menu,** at the right, short: new tab, new window, new private window; bookmarks, history, downloads; zoom, find, print; settings; about. Both menus seen put the same things in nearly the same order (seen). **The menu is not built yet. Until it is (issue #472, W1 of [the research plan](research-plan.md#74-what-a-walk-through-the-window-showed)),** three buttons stand at the right end of the toolbar for the three pages that the walk found nobody could reach without knowing the keys: "Bookmarks", "History" and "Settings". They go into the menu when it comes, and the toolbar is then back to its seven things.
- **On Windows the tabs sit in the title bar,** as in every browser seen that draws its own window frame. Windows lets an application draw in the title bar while the system keeps the minimise, maximise and close buttons,[65] and warns that a customised title bar can stop the snap layouts menu from appearing.[66] This needs trying on Windows 11 ([follow-up 9](#10-proposed-follow-up-issues)); until then, an ordinary title bar with the tabs below it is correct and safe.

### 5.3 The tab model

- **A window holds an ordered list of tabs; a tab may be pinned.** That is all in phase 2.
- **The list is drawn along the top, and only there** (changed by decision 1). The earlier recommendation, to build the list so that it could also be drawn down the side and to offer vertical tabs as a setting soon after tabs exist, is withdrawn: vertical tabs are no longer planned. Nothing in the code needs to assume that a tab has a width; that costs nothing. People with very many tabs are served by searching open tabs (below) and, later, by groups.
- **Each tab can carry a group later.** Groups with a name and a colour are what Firefox and Chrome both have,[2][15] and Firefox makes one by dragging a tab onto another.[2] They can wait; the room for them in the data should not.
- **Finding and recovering:** a way to search open tabs, and "reopen closed tab", from the start. Both are cheap and both rescue people.[63]
- **No workspaces or spaces.** Arc's own figure, 5.52% of daily users using more than one Space, argues against building them early.[54]
- **Tabs are kept across a restart that the browser itself causes,** an update or a crash. Otherwise people put off updates. Whether an ordinary start reopens yesterday's tabs is a setting; the default is a small matter for the specification.

### 5.4 The address field

- **One field for addresses and for searching.**
- **What it shows:** the site's name always in full and in the strongest colour, the rest of the address dimmer, as Firefox draws it (seen). The whole address appears when the field has focus. A page without encryption is marked in words, "Not secure", not by a missing icon.
- **What it suggests by default:** only what is already on the machine: history, bookmarks, open tabs. Nothing is sent anywhere while the person types.
- **Suggestions from the search engine are off, and offered once in plain words:** "Show suggestions from your search engine as you type. Each letter you type is sent to it." Mullvad Browser leaves them off for exactly this reason.[61]
- **Never sponsored, and no row that sends the text to an assistant.**
- **Brave Search is the default engine** (changed on 1 January 2027, issue #2711; [decision 2](#7-decisions-for-the-owner)). The person can change it in settings (section 5.9). A search arrangement with it is not ruled out, and it changes nothing in this list: suggestions from the engine stay off until asked for, and nothing in the field is sponsored.

### 5.5 The new tab page

```text
+------------------------------------------------------------------------------+
|  <   >   R  | Search or enter an address_                        |        =  |
+------------------------------------------------------------------------------+
|                                                           [Customise]        |
|                    [ G ]  [ W ]  [ M ]  [ + ]                                |
|                                                                              |
|              [ Search with <engine> or enter an address       ]              |
|                                                                              |
|         +- Blocked in the last 7 days -+  +- Recently closed ------+         |
|         | 214                          |  | A page                 |         |
|         +------------------------------+  +------------------------+         |
+------------------------------------------------------------------------------+
```

The numbers in this drawing, and in the drawing of section 5.6, are made up to show the layout.

- **Opens at once, with the cursor in the address field.**
- **Shows only what is the person's own:** the sites they pinned and visit often, the pages they closed last (three at most) and the count of what was blocked. Nothing is preset, no advertising, no news. A card with nothing to say is not there.
- **Makes no network request.** No icons fetched from a service, no weather, no feed, no "what's new". The three backgrounds (Night, Dusk, Forest) are drawn by the program, and text keeps a contrast of at least 4.5 to 1 on each. Where the processor draws the window, and no graphics card, the page has one plain colour of the chosen background instead, because the picture made a new tab and typing slower there. Even so, a new tab and a key in the address field take a little longer than with the empty page that came before (at the median up to about 20 ms and 10 ms), because the page does more.
- **Has a search field**, by the owner's decision of 1 January 2027, which takes the place of "no search box in the page". It is the address field in another place: what is typed is the tab's address, with the same suggestions and the same Enter.
- **Every part can be taken off:** "Customise this page" and Settings have the same switches (sites, sites visited often, search field, cards) and the choice of the background.
- **A private window's page** is plain and dark and only says what the window keeps ([private windows](ux/windows.md), section 4). In high contrast there is no picture.

### 5.6 How protection is shown

One button, at the left of the address field, where Firefox puts its shield.[5] It has three states that differ by shape as well as colour: blocking on, blocking off for this site, and connection not encrypted. When something was blocked, a small number sits beside it; it does not move or flash.

```text
+--------------------------------------------------+
| example.org                                      |
| The connection is encrypted.                     |
|--------------------------------------------------|
| Blocking ads and trackers on this site   [ on ]  |
| 11 requests blocked                     Show  >  |
|--------------------------------------------------|
| This site may                                    |
|   Use your location     until you close the tab  |
|--------------------------------------------------|
| Site not working?                                |
|   1. Turn blocking off for this site and reload  |
|   2. Still not working? Tell us about it         |
|--------------------------------------------------|
| Clear this site's cookies and data               |
+--------------------------------------------------+
```

- **Everything about this site is here,** so the person has one place to look instead of a shield, a padlock and a permissions icon.
- **"Site not working?" has two steps on purpose.** The first is the familiar one, used by Firefox and Brave in almost the same words (seen). The second is ours: if the site still fails with blocking off, the cause is probably the engine, and the report feeds the public list of sites the roadmap promises.
- **There are two protection modes, User-friendly and Privacy first** (changed by decision 3). The person chooses one at installation, or at first start where there is no installer, and can switch in "Privacy and protection" (section 5.9). The mode applies in every window. A mode that may break sites says so in plain words, as Vivaldi does.[49] What each mode does, and how the choice is worded and shown, is specified in [#129](https://github.com/Preckster/project-sisu/issues/129), not here. The earlier recommendation, one protection with no level to choose at first run and a stricter mode only in settings, is withdrawn.

### 5.7 Permission prompts

```text
 (S) Use your location?   example.org/guide/start
  +------------------------------------------------------+
  | example.org wants to know your location.             |
  |                                                      |
  | [ Block ]    [ Allow this time ]    [ Always allow ] |
  +------------------------------------------------------+
```

- **Hangs from the site button; never covers the middle of the page; never blocks the page.**
- **Appears only after the person has clicked or pressed a key on the page,** for every permission, following Mozilla's rule for notifications.[12]
- **Three answers of equal weight,** Chrome's three in other words.[18] Pressing Escape or clicking elsewhere means "not now" and is not remembered.
- **An allowance not used for some weeks is taken back,** as Chrome does.[18]
- **While the camera, microphone or location is in use, the site button shows it,** and one click stops it.
- **The same component asks for protected video** in phase 4, since the roadmap keeps DRM off until the person agrees.

### 5.8 Private windows

- **The whole window looks different,** not one icon: every browser seen does this (seen).
- **Its first page says, in two short lists, what is not kept and who can still see,** on the model of Chromium and Edge (seen), and it does not promise anonymity.[11]
- **Protection is the same as in an ordinary window.** The private window adds forgetting, not blocking.
- **Routing through Tor, as Brave offers,[28] is not proposed.** It is a large promise for a new engine to make.

### 5.9 Settings

A tab, with a search field that finds any setting by its words. Seven categories, in the order of how often they are likely to matter to the people in [section 4.4](#44-who-it-is-for) (assumption):

1. **General:** start-up, default browser, downloads folder. (The first release is English only, so there is no language setting yet; changed by decision 7.)
2. **Privacy and protection:** the protection mode, User-friendly or Privacy first, which the person can switch later (changed by decision 3); blocking, cookies and site data, permissions by kind, what to clear and when.
3. **Search:** the engine, which is Brave Search until the person changes it (changed on 1 January 2027, issue #2711), and suggestions.
4. **Appearance:** light, dark or the system's; text size. (No setting for where the tabs are; changed by decision 1.)
5. **Keyboard:** every command and its keys.
6. **Accessibility:** motion, focus, contrast, zoom.
7. **About:** version, updates, licences, how to report a problem. ("How to help" is gone; changed by decision 4.)

Rules for every setting: it says in one sentence what it does; if turning it on makes anything leave the computer, that sentence says what and to whom; it can be put back to its default. There is no account category, and nothing in settings advertises or mentions donations (decision 4).

### 5.10 Downloads, bookmarks, history

- **Downloads:** the button appears with the first download and shows progress; its panel lists the recent ones; the full list is a tab, not a window. A file is never opened by itself. The panel shows which site the file came from.
- **Bookmarks:** the star in the address field adds and edits; the manager is a tab. **Import and export as an HTML file arrive together with bookmarks,** because that file is what Chrome, Brave and Safari all read and write,[14][29][32] and because a person must be able to leave as easily as arrive. Passwords can follow as a CSV file, the route Firefox had to take.[6]
- **History:** a tab, searchable, with "forget this site" and "forget the last hour".

### 5.11 Keyboard and accessibility

- **The common keys, unchanged.** A table of every command and its keys on Windows and Linux is a follow-up; where Firefox and the Chromium family differ, both keys work when they do not clash.[8][24]
- **Every command has a name and lives in one list,** so that buttons, menus, keys, a settings page for changing keys,[9][51] and later a box that runs a command by name[50] all draw on the same thing.
- **F6 moves between the toolbar and the page,** and focus never gets stuck in either. Passing focus between an interface and an embedded page is a likely place for an embedded browser to go wrong (assumption: no source was looked for, and it has not been tried here).
- **Focus is always visible and never covered** by a panel of ours.[62]
- **Colour is never the only signal,** and all colours come from one palette that is checked by a script for contrast, with a variant for Windows' high-contrast themes.
- **Screen readers:** see [finding 1](#9-findings-about-the-plan). Screen-reader support on Windows does not gate the first public release (changed by decision 5); the work goes on, and the trial of follow-up 1 is still wanted. The earlier recommendation, that it gate the release, is withdrawn. On Windows, assistive tools read applications through UI Automation.[67] Servo can now hand an embedder the accessibility tree of each page;[71][73] the missing half is our own interface, which Iced does not expose.[68] Servo's pages gained movement with the Tab key in March 2026.[72]
- **Text entry in every script:** Iced gained input-method support in its release of December 2025,[69] which the address field and the page both depend on. It needs testing with a real input method.

### 5.12 Updates and attention

Automatic updates are not yet placed in a phase of the roadmap. When they are:

- **Downloaded in the background, applied at the next start,** as Firefox, Chrome and Edge do.[7][21][45] Tabs come back afterwards.
- **A waiting update is shown as a dot on the menu button** after a few days, and as a line in the menu. Nothing else, unless the update fixes a flaw that is being attacked.
- **No page opens after an update.** What changed is in "About".

The complete list of times the browser speaks first:

| When | How |
| --- | --- |
| A site asks for a permission, after the person has acted on the page | The prompt of section 5.7 |
| A download looks dangerous, or a certificate is wrong | A warning in the panel or the page, with the safe choice first |
| An update is waiting | A dot on the menu button |
| The browser crashed | On the next start: tabs restored, and one question, "Send a report of this crash?", with what the report contains |
| First start | The privacy notice and terms, the choice of protection mode, then one welcome page (section 5.13; changed by decisions 3 and 6) |

It never asks to be the default browser a second time, never asks for an account, a rating or a survey, never shows a tour, and never mentions donations, anywhere ([decision 4](#7-decisions-for-the-owner)). (Changed by decision 4: this replaces "never asks for money by interrupting", which left room for a quiet line about donations.)

### 5.13 First run

(Changed by decisions 2, 3, 4 and 6; the first-run screen is specified in [#129](https://github.com/Preckster/project-sisu/issues/129).)

The first start has two parts, then a welcome page.

1. **Before first use:** the person sees the privacy notice and accepts the terms (decision 6). The wording of both is for a lawyer and the owner; this document leaves only the place for it. The person also chooses the protection mode, User-friendly or Privacy first (decision 3); that choice is made at installation, or here where there is no installer.
2. **A welcome page in a tab that can simply be closed.** The page has:
   - Four sentences on what the browser does without being asked: it blocks ads and trackers; it sends nothing about the person to its makers; it tells sites honestly what it is; some sites will not work yet, and here is how to report one.
   - Two optional things, none chosen in advance: bring bookmarks from a file; make this the default browser.

No account, no theme chooser, no tour. **The page has no donation line** (decision 4) **and no choice of search engine** (decision 2): Brave Search is the default (changed on 1 January 2027, issue #2711), and the person can change it in settings. The choice is made before it: since 1 January 2027 the owner has a new profile choose the engine on [the first-run screen](first-run.md#changed-for-the-choice-of-the-search-engine), with the default engine chosen in advance ([#2667](https://github.com/preck-dev/project-sisu/issues/2667)). The earlier recommendation, a choice of engine on the welcome page with none chosen in advance and a line about donations, is withdrawn.

### 5.14 Saying what it cannot do

- **A feature the engine lacks** (protected video before phase 4, calls before phase 5) shows one line under the toolbar: "This browser cannot play protected video yet." Not a silent blank.
- **A site that refuses the browser by name** gets the same line, with a way to report it. The browser does not offer to pretend to be another, which the roadmap rules out.
- **A page that fails to load** gets a page of ours that says what failed in plain words, with "Try again".
- **A slow page** always shows that it is still working: the reload button is a stop button and a thin line under the toolbar moves. Showing that the system is busy is the first rule on Nielsen's list,[63] and it matters more here because JavaScript runs slowly until phase 3.

## 6. Two alternatives

### A. Sidebar first

**Rejected (changed by decision 1).** The owner has ruled out sidebars: no sidebar-first layout, no side panels, and vertical tabs are no longer planned. The description below is kept as the study of what was set aside.

```text
+----------------+-------------------------------------------------------------+
| <  >  R     =  |                                                             |
| (S) example.org|                                                             |
|----------------|                                                             |
| Pinned         |                         the page                            |
|   Mail         |                                                             |
|   Calendar     |                                                             |
|----------------|                                                             |
| + New tab      |                                                             |
|   Example Dom..|                                                             |
|   The Rust Book|                                                             |
+----------------+-------------------------------------------------------------+
```

Everything lives in a panel on the left, as in Zen (seen) and Arc.[53] Tab titles can be read in full, wide screens are used well, and the browser looks unlike the others at a glance. The cost is that a newcomer has to find the address field and the tabs again, on top of meeting a new engine; Arc's maker named this cost and measured it.[54] The page also loses width on small laptops.

### B. Workbench

**Not chosen (decision 1).** The owner took the recommended direction. Workbench was not ruled out by name, but its panels down the side conflict with the ruling on side panels, so it is not planned.

```text
+------------------------------------------------------------------------------+
| [ Tab ][ Tab ][ Tab ][ + ]                                        _   []   X |
| <  >  R  | (S) example.org                               * |  panels   v  =  |
+----+-------------------------------------------------------------------------+
| B  |                                                                         |
| H  |                              the page                                   |
| D  |                                                                         |
| N  |                                                                         |
+----+-------------------------------------------------------------------------+
| status: link under the pointer                             zoom  100%        |
+------------------------------------------------------------------------------+
```

Everything can be moved and everything is on screen: panels for bookmarks, history, downloads and notes, a status bar, layouts chosen at first run, as in Vivaldi (seen). People who live in the browser all day get a tool they can shape. The cost is the largest amount of interface to build, to test and to make accessible, a first run with many questions, and settings that run to twenty categories (seen).

### Compared

| | Recommended and decided: familiar and quiet | A: sidebar first (rejected) | B: workbench (not chosen) |
| --- | --- | --- | --- |
| What a newcomer must learn | Nothing | Where tabs and the address are | A good deal |
| Work to build for phase 2 | Least | More: the sidebar is the whole interface | Most |
| Work to make accessible | Least | More | Most |
| Looks different from other browsers | No | Yes | Somewhat |
| Serves people with very many tabs | Searching open tabs, and groups later (changed by decision 1; the earlier answer was vertical tabs) | From the start | From the start |
| Can become the other later | Not planned: sidebars, side panels and vertical tabs are ruled out (changed by decision 1; the earlier answer was that vertical tabs and panels could be added) | Hard to go back | Can be simplified |

Alternative A is rejected, and with it vertical tabs, which were A's main gain (changed by decision 1). From B, the recommended direction keeps a command list and changeable keys ([section 5.11](#511-keyboard-and-accessibility)), which need no side panel.

## 7. Decisions for the owner

These are choices about what the product is and what it may say, which no amount of research settles. Each had a recommendation. The owner answered all seven on 10 December 2026; the answers are in the Decided column. The Recommendation column is kept as it was written, as the earlier recommendation, and where an answer differs from it the sections above say "changed by decision N".

| # | Decision | Options | Recommendation (earlier) | Decided (10 December 2026) |
| --- | --- | --- | --- | --- |
| 1 | **The direction itself** | Familiar and quiet; A, sidebar first; B, workbench | Familiar and quiet, for the reasons in sections 5 and 6. | **Familiar and quiet.** Sidebars are ruled out: no sidebar-first layout, no side panels, and vertical tabs are no longer planned. Workbench was not ruled out by name, but the recommended direction is taken. |
| 2 | **The search engine,** and whether money may ever come from one | (a) one fixed engine chosen on merit; (b) a choice on the welcome page, with none chosen in advance; (c) a choice with one engine put first. And separately: confirm that a paid search deal is ruled out by "donations are the only income". | (b), with a short honest line under each engine, and no paid deal. If one must be put first, it is one that keeps no record of searches. Which engines are on the list needs its own look. | **Brave Search is the default search engine** (the owner, 1 January 2027, issue #2711). A paid search arrangement is not ruled out. Changed on 1 January 2027 also in this: a new profile chooses the engine at its first start, with the default engine chosen in advance ([section 5.13](#513-first-run)). Before that, from 10 December 2026, the answer was: "Qwant is the default search engine." |
| 3 | **How strict the browser is out of the box** | (a) blocking on, cookies kept, like Brave; (b) also clear everything at every close, like Mullvad Browser; (c) ask at first run, like Vivaldi | (a). Strictness that logs people out every day conflicts with "general use". (b) is offered as one switch in settings. | **Two modes, User-friendly and Privacy first,** chosen by the person at installation (or at first start where there is no installer). The detail is in [#129](https://github.com/Preckster/project-sisu/issues/129). |
| 4 | **Whether the browser itself ever mentions donations,** and where | (a) never, only on the website; (b) one line in "About" and on the welcome page; (c) a reminder now and then | (b). Vivaldi keeps a "Donate!" label in settings (seen); anything that interrupts breaks principle 3. | **Never.** The browser does not mention donations anywhere: not in About, not on the welcome page, not in settings. |
| 5 | **Whether screen-reader support on Windows gates the first public release** | (a) yes; (b) no, it follows later | (a). The roadmap already names WCAG 2.2 and EN 301 549, and asks a lawyer about the European Accessibility Act. Leaving it for later is the expensive order. The cost is not known until the spike in follow-up 1 is done. | **No.** It does not gate the first public release. The accessibility work continues; it is not a release gate. |
| 6 | **Whether a person must accept terms or be shown a privacy notice before first use** | (a) nothing to accept, a link to the privacy policy; (b) a notice to acknowledge; (c) terms to accept, as Firefox now has (seen) | (a), subject to the lawyer the roadmap already plans to consult. | **Yes.** A person sees the privacy notice and accepts the terms before first use. The wording of both is for a lawyer and the owner; this document only leaves the place for it. |
| 7 | **The languages of the first release** | English only; or a named set | A decision is needed early, not a particular answer: text in other languages is longer, and some run right to left, which the layout has to allow for from the start. | **English only.** Text still lives in one module ([section 8](#8-what-the-minimal-window-of-55-should-already-respect), item 14), so translation stays possible later. |

The name, the logo, the colours and the tone of voice are also the owner's. Nothing here proposes them. The interface should take them from one place so that they can be set late.

## 8. What the minimal window of #55 should already respect

Issue #55 builds a window with an address field, back, forward and reload. None of the following asks it to build more. Each is a way of building that small thing so that phase 2 does not have to take it apart.

1. **No name in the code's text.** The window title is the page's title, then an application name that comes from one constant. No codename and no product name in any label.
2. **Commands, not button handlers.** Back, forward, reload, stop, "go to the address", "focus the address field" are named commands in one list, each with a label and a key. The button and the key both send the same command. Iced's messages suit this.
3. **Keys from the first day:** Ctrl+L, Alt+D and F6 focus the address field; Alt+Left and Alt+Right go back and forward; F5 and Ctrl+R reload; Escape stops loading, or restores the address if the field is being edited; Enter goes. These are the keys Firefox and Chrome publish.[8][24]
4. **The window holds a list of tabs, of length one.** The page, its address, its title, whether it is loading, and whether back and forward are possible belong to a tab, not to the window. The toolbar shows "the active tab". Nothing assumes a tab has a width.
5. **The interface must be able to draw on top of the page.** The address field's list, the site panel, permission prompts and menus all cover part of the page. Issue #55 chooses how Servo's picture reaches the Iced window: a shared texture, a child surface, or a copy. A child surface that always sits above Iced's own drawing would make every one of those panels impossible. Whichever is chosen, show one Iced element drawn over a live page, and say so in `docs/shell.md`.
6. **Focus moves cleanly between the interface and the page.** Tab goes through the toolbar and then into the page; F6 jumps between the two; typing in the address field never reaches the page; clicking the page takes focus out of the field. A visible ring shows where focus is, on every control.
7. **Every control has a name and a role in the code,** even though nothing reads them yet: "Back", button; "Address", text field. Buttons that are only an icon also have a tooltip. This is what an accessibility tree will be built from ([finding 1](#9-findings-about-the-plan)).
8. **The page is never silent.** While loading, reload becomes stop and something moves. A failed load shows a readable page of ours with the reason and "Try again".
9. **The address field behaves as people expect:** focusing it selects everything; it shows the site's name in full; a page without encryption is marked in words; text that is not an address gives a clear message for now, since search comes later.
10. **Sizes and colours come from one place.** A small set of named sizes and four palettes of twelve colours each ([the palette](ux/palette.md)). Targets are at least 24 by 24 logical pixels, and preferably 32.[62] The window is correct at 100%, 150% and 200% scaling.
11. **The system's title bar, for now.** Do not draw a custom one yet. Keep the row where tabs will go as its own part of the layout, so that moving it into the title bar on Windows later is one contained change.[65][66]
12. **Text entry is tested with an input method** in the address field, since Iced's support for it is one release old.[69]
13. **The interface sends nothing.** No request leaves the program except for the page the person asked for: no icon service, no suggestions, no check for updates. Say so in `docs/shell.md`. (Changed after the specification of own requests: a note. This item speaks of the minimal window of #55, which has no updater and no blocker, and of that window it still holds. The three requests that [principle 4](#51-principles) names come with the updater and the blocker, and not with #55.)
14. **Text in one module,** not scattered through the widgets, so that translation is possible later (the first release is English only; decision 7).
15. **The screenshot the issue asks for shows a focused control,** so that the focus ring is on record.

## 9. Findings about the plan

| # | Problem | Where | Who is affected | Severity | Recommendation |
| --- | --- | --- | --- | --- | --- |
| 1 | **The chosen toolkit cannot be read by a screen reader.** Iced's issue "Implement accessibility support" is open, opened in October 2020,[68] and its main manifest names no accessibility library.[74] The page half exists: Servo gives each page's accessibility tree to the embedder, through AccessKit,[71][73] and AccessKit is made for toolkits that draw their own interface.[70] Nobody has joined the two inside Iced for us. | Roadmap, Architecture; and "Not yet placed in a phase: … accessibility" | People who use screen readers and other assistive tools; and the project, if the European Accessibility Act applies | **Critical** | A short trial in phase 1 (follow-up 1): the toolbar and one page read aloud by a Windows screen reader. Decide the route, or reconsider the toolkit, before phase 2 builds on it. Screen-reader support does not gate the first public release (changed by decision 5), so the trial is about choosing the route early, not about a release date. |
| 2 | **Panels over the page depend on a choice #55 is about to make.** | Issue #55, scope item 2 | Everyone: no suggestions list, prompts or menus over the page | **Major** | Section 8, item 5. |
| 3 | **Nothing in the plan says what a person sees when a site does not work,** though the roadmap expects it often. | Roadmap, opening section; Compatibility target | Every early user | **Major** | Sections 5.6 and 5.14; follow-up 6. |
| 4 | **Import and automatic updates are unplaced.** Without import a person cannot arrive; without updates a browser sold on security is not safe to keep. | Roadmap, "Not yet placed in a phase" | Every user at first public release | **Major** | Bookmarks import and export as HTML with bookmarks in phase 2. Updates before any public release of the full browser. |
| 5 | **The search engine is not mentioned anywhere,** yet it is the browser's most-used feature and, elsewhere, its main income. | Roadmap | Every user; the project's promise of no commercial pressure | **Major** | Answered by decision 2 (changed by decision 2): Brave Search is the default search engine (changed on 1 January 2027, issue #2711); Qwant until then. |
| 6 | **No user research exists or is planned.** | The whole plan | The direction itself | **Minor** now, major by phase 2 | Follow-up 10. |

## 10. Proposed follow-up issues

For the maintainers to file. Each can be taken as it stands.

1. **Trial: a screen reader reads the Iced window and a page, on Windows.**
   *Goal:* find out how the interface and Servo's page tree reach UI Automation, and what it costs.
   *Acceptance:* a prototype in which NVDA or Narrator announces "Back, button" and "Address, edit" in the toolbar and reads a heading inside a page; a written recommendation of the route, with an estimate; the limits found. If it cannot be done in Iced, the document says what would have to change.

2. **Commands and keys: one table for the shell.**
   *Goal:* every action of the interface is a named command with a default key on Windows and Linux.
   *Acceptance:* a document listing each command, its key, and the key Firefox and Chrome use for the same thing; no two commands share a key; F6 and focus order described; the code reads the same table.

3. **Specification: the address field.**
   *Goal:* settle what it shows, what it suggests, and what it sends.
   *Acceptance:* rules for showing an address, with examples including a long and a misleading one; suggestions from history, bookmarks and open tabs only by default; a test that typing with default settings causes no network request; the wording of the switch for search suggestions.

4. **Specification: the site button and its panel.**
   *Goal:* one place for connection, blocking, permissions and site data.
   *Acceptance:* the three states of the button, distinguishable without colour; the panel's contents and wording; what the count counts; the per-site switch and what it reloads; the list behind "Show".

5. **Specification: permission prompts.**
   *Goal:* one component for every permission, and for the consent to protected video in phase 4.
   *Acceptance:* the three answers and what each remembers; that a prompt needs a click or key press on the page first; when an unused allowance is taken back; the indicator while camera, microphone or location is in use; keyboard use and focus described.

6. **The broken-site flow and the "cannot do this yet" messages.**
   *Goal:* a person always learns why a site failed and can report it.
   *Acceptance:* the wording for each case in section 5.14; what a report contains, shown to the person before it is sent, and where it goes; how reports relate to the public list of sites in the roadmap; nothing is sent without a click.

7. **The new tab page and the welcome page.**
   *Goal:* both as in sections 5.5 and 5.13.
   *Acceptance:* a test that opening either causes no network request; nothing preset; nothing chosen in advance on the welcome page; no donation line and no choice of search engine on it (decisions 2 and 4); both usable by keyboard alone. The privacy notice, the terms and the choice of protection mode before first use are specified in [#129](https://github.com/Preckster/project-sisu/issues/129) (decisions 3 and 6).

8. **Settings: structure, search and wording.**
   *Goal:* the seven categories of section 5.9.
   *Acceptance:* every setting has a one-sentence description, a default, and, where it applies, a statement of what leaves the computer; search finds a setting by any word of its name or description; a way to put everything back.

9. **Tabs in the title bar on Windows 11.**
   *Goal:* find out whether Iced can put the tab row in the title bar and keep what Windows gives for free.
   *Acceptance:* tried on Windows 11: dragging the window, double-click to maximise, the snap layouts menu on the maximise button, the system menu, and high-contrast themes all work; or a written reason to keep the system title bar.

10. **Research plan: who the first users are, and a first usability test.**
    *Goal:* replace the assumptions of section 4.4 with evidence.
    *Acceptance:* an interview guide for eight to ten people who chose a browser for privacy; a test script of five tasks for the phase 2 browser (open a site, find out what was blocked, let a site use the location once, bring bookmarks in, find a setting) with a success measure for each; where the people come from and how their consent is recorded.

11. **Palette and sizes, checked by a script.**
    *Goal:* one source for colours and sizes, with light, dark and high-contrast variants.
    *Acceptance:* a script in the checks fails if any pair of text and background is under 4.5 to 1, or any control edge under 3 to 1.[62]

12. **Bookmarks import and export as an HTML file,** in the same phase as bookmarks.
    *Acceptance:* a file exported by Firefox and one by Chrome import with folders kept; our export imports into both.

## 11. Assumptions and limits

- **Nothing was seen on Windows or macOS.** Layouts, title bars and first-run flows may differ there.
- **One session each.** A browser may show different things on another day, in another country, or to another profile; sponsored content in particular varies by region.[4]
- **Edge's first run was not seen,** and Chrome itself was not run.
- **Arc was read about on two pages only.**
- **"Seen" means seen by the author once,** not measured. No counts of people or of behaviour in this document are the author's; every figure has a source beside it.
- **Assumptions are marked where they stand:** on screenshots and licences (section 2), on shortcuts in browsers built from others (section 3.8), on who the users are (section 4.4), on the order of settings (section 5.9), and on focus in embedded pages (section 5.11).
- **The makers' pages describe their own products** and were taken at their word for what a feature does, not for how well it works.

## Sources

Each page was fetched on 10 December 2026. The sentences that were checked on each page are in [ux/evidence.md](ux/evidence.md).

- [1] https://support.mozilla.org/en-US/kb/use-sidebar-access-tools-and-vertical-tabs — Mozilla Support: Use the sidebar to access tools and vertical tabs
- [2] https://support.mozilla.org/en-US/kb/tab-groups — Mozilla Support: Tab groups in Firefox
- [3] https://support.mozilla.org/en-US/kb/firefox-suggest — Mozilla Support: Customize Firefox Suggest settings
- [4] https://support.mozilla.org/en-US/kb/sponsor-privacy — Mozilla Support: Sponsors on the home page and New Tab page
- [5] https://support.mozilla.org/en-US/kb/enhanced-tracking-protection-firefox-desktop — Mozilla Support: Enhanced Tracking Protection in Firefox for desktop
- [6] https://support.mozilla.org/en-US/kb/import-bookmarks-google-chrome — Mozilla Support: Import bookmarks and other data from Google Chrome
- [7] https://support.mozilla.org/en-US/kb/update-firefox-latest-release — Mozilla Support: Update Firefox to the latest release
- [8] https://support.mozilla.org/en-US/kb/keyboard-shortcuts-perform-firefox-tasks-quickly — Mozilla Support: Keyboard shortcuts - Perform common Firefox tasks quickly
- [9] https://support.mozilla.org/en-US/kb/customize-keyboard-shortcuts-firefox — Mozilla Support: Customize keyboard shortcuts in Firefox
- [10] https://support.mozilla.org/en-US/kb/where-find-and-manage-downloaded-files-firefox — Mozilla Support: Where to find and manage downloaded files in Firefox
- [11] https://support.mozilla.org/en-US/kb/private-browsing-use-firefox-without-history — Mozilla Support: Private Browsing - Use Firefox without saving history
- [12] https://blog.mozilla.org/futurereleases/2019/11/04/restricting-notification-permission-prompts-in-firefox — Mozilla Future Releases blog: Restricting Notification Permission Prompts in Firefox (4 November 2019)
- [13] https://blog.chromium.org/2020/01/introducing-quieter-permission-ui-for.html — Chromium Blog: Introducing quieter permission UI for notifications (7 January 2020)
- [14] https://support.google.com/chrome/answer/96816?hl=en — Google Chrome Help: Import Chrome bookmarks & settings
- [15] https://support.google.com/chrome/answer/2391819?hl=en&co=GENIE.Platform%3DDesktop — Google Chrome Help: Manage tabs in Chrome (Computer)
- [16] https://blog.google/products-and-platforms/products/chrome/new-chrome-productivity-features — Google blog: Get more done with new vertical tabs and immersive reading mode in Chrome (7 April 2026)
- [17] https://support.google.com/chrome/answer/185277?hl=en&co=GENIE.Platform%3DDesktop — Google Chrome Help: Sign in to Chrome (Computer)
- [18] https://support.google.com/chrome/answer/114662?hl=en — Google Chrome Help: Change site settings permissions
- [19] https://support.google.com/chrome/answer/95464?hl=en — Google Chrome Help: Browse in Incognito mode
- [20] https://support.google.com/chrome/answer/11032183?hl=en&co=GENIE.Platform%3DDesktop — Google Chrome Help: Customize your New Tab page in Chrome (Computer)
- [21] https://support.google.com/chrome/answer/95414?hl=en&co=GENIE.Platform%3DDesktop — Google Chrome Help: Update Google Chrome (Computer)
- [22] https://support.google.com/chrome/answer/95759?hl=en&co=GENIE.Platform%3DDesktop — Google Chrome Help: Download a file (Computer)
- [23] https://support.google.com/chrome/answer/95440?hl=en&co=GENIE.Platform%3DDesktop — Google Chrome Help: Search the web in Chrome (Computer)
- [24] https://support.google.com/chrome/answer/157179?hl=en&co=GENIE.Platform%3DDesktop — Google Chrome Help: Chrome keyboard shortcuts (Computer)
- [25] https://brave.com/shields — Brave: Brave Shields
- [26] https://brave.com/blog/vertical-tabs — Brave blog: Brave browser now features vertical tabs for desktop users
- [27] https://support.brave.app/hc/en-us/articles/9140465918093-What-is-P3A-in-Brave — Brave Help Center: What is P3A in Brave?
- [28] https://support.brave.app/hc/en-us/articles/360018121491-What-is-a-Private-Window-with-Tor-Connectivity — Brave Help Center: What is a Private Window with Tor Connectivity?
- [29] https://support.brave.app/hc/en-us/articles/360019782291-How-do-I-import-or-export-browsing-data — Brave Help Center: How do I import or export browsing data?
- [30] https://brave.com/origin — Brave: Brave Origin
- [31] https://github.com/brave/adblock-rust — GitHub: brave/adblock-rust
- [32] https://support.apple.com/guide/safari/import-bookmarks-and-passwords-ibrw1015/mac — Apple Support: Import bookmarks and history directly from another browser in Safari on Mac
- [33] https://support.apple.com/guide/safari/change-tabs-settings-ibrw1045/mac — Apple Support: Change Tabs settings in Safari on Mac
- [34] https://support.apple.com/guide/safari/group-tabs-ibrwa2d73908/mac — Apple Support: Group tabs in Safari on Mac
- [35] https://support.apple.com/guide/safari/customize-the-start-page-ibrw01514823/mac — Apple Support: Customize your start page in Safari on Mac
- [36] https://support.apple.com/guide/safari/see-who-tried-to-track-you-ibrw35004465/mac — Apple Support: See who was blocked from tracking you in Safari on Mac
- [37] https://support.apple.com/guide/safari/prevent-cross-site-tracking-sfri40732/mac — Apple Support: Prevent cross-site tracking in Safari on Mac
- [38] https://support.apple.com/guide/safari/browse-privately-ibrw1069/mac — Apple Support: Browse privately in Safari on Mac
- [39] https://support.apple.com/guide/safari/create-profiles-ibrwf3a9e7d6/mac — Apple Support: Create distinct browsing profiles in Safari on Mac
- [40] https://support.apple.com/guide/safari/keyboard-and-other-shortcuts-cpsh003/mac — Apple Support: Keyboard shortcuts and gestures in Safari on Mac
- [41] https://support.apple.com/en-us/102665 — Apple Support: Update to the latest version of Safari
- [42] https://support.apple.com/guide/safari/download-items-from-the-web-sfri40598/mac — Apple Support: Download items from the web using Safari on Mac
- [43] https://support.microsoft.com/en-us/edge/learn-about-tracking-prevention-in-microsoft-edge — Microsoft Support: Learn about tracking prevention in Microsoft Edge
- [44] https://explore.microsoft.com/en-us/edge/features/vertical-tabs — Microsoft Edge: Stay Organized with Vertical Tabs
- [45] https://support.microsoft.com/en-us/edge/microsoft-edge-update-settings — Microsoft Support: Microsoft Edge update settings
- [46] https://support.microsoft.com/en-us/accessibility/edge/accessibility-features-in-microsoft-edge — Microsoft Support: Accessibility features in Microsoft Edge
- [47] https://support.microsoft.com/en-us/edge/keyboard-shortcuts-in-microsoft-edge — Microsoft Support: Keyboard shortcuts in Microsoft Edge
- [48] https://help.vivaldi.com/desktop/tabs/tab-stacks — Vivaldi Browser Help: Tab Stacks
- [49] https://help.vivaldi.com/desktop/privacy/tracking-and-ad-blocking — Vivaldi Browser Help: Block Trackers and Ads on desktop
- [50] https://help.vivaldi.com/desktop/shortcuts/quick-commands — Vivaldi Browser Help: Quick Commands
- [51] https://help.vivaldi.com/desktop/shortcuts/keyboard-shortcuts — Vivaldi Browser Help: Keyboard Shortcuts
- [52] https://vivaldi.com/blog/vivaldi-business-model — Vivaldi blog: What's Vivaldi's business model?
- [53] https://arc.net — The Browser Company: A farewell to Arc (read 10 December 2026)
- [54] https://browsercompany.substack.com/p/letter-to-arc-members-2025 — The Browser Company: Letter to Arc members 2025
- [55] https://docs.zen-browser.app/user-manual/urlbar — Zen Browser docs: URL Bar & Search Functions
- [56] https://docs.zen-browser.app/user-manual/workspaces — Zen Browser docs: Workspaces
- [57] https://docs.zen-browser.app/user-manual/compact-mode — Zen Browser docs: Compact Mode
- [59] https://zen-browser.app/privacy-policy — Zen Browser: Privacy Policy
- [60] https://mullvad.net/en/browser — Mullvad: Mullvad Browser
- [61] https://mullvad.net/en/browser/hard-facts — Mullvad: The Mullvad Browser hard facts
- [62] https://www.w3.org/TR/WCAG22 — W3C: Web Content Accessibility Guidelines (WCAG) 2.2
- [63] https://www.nngroup.com/articles/ten-usability-heuristics — Nielsen Norman Group: 10 Usability Heuristics for User Interface Design
- [64] https://www.deceptive.design/types — Deceptive Patterns: Types of deceptive pattern
- [65] https://learn.microsoft.com/en-us/windows/apps/develop/title-bar — Microsoft Learn: Title bar customization
- [66] https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/ui/apply-snap-layout-menu — Microsoft Learn: Support snap layouts for desktop apps on Windows 11
- [67] https://learn.microsoft.com/en-us/windows/win32/winauto/entry-uiauto-win32 — Microsoft Learn: UI Automation
- [68] https://github.com/iced-rs/iced/issues/552 — GitHub: iced-rs/iced issue 552, Implement accessibility support (open; read 10 December 2026)
- [69] https://github.com/iced-rs/iced/releases/tag/0.14.0 — GitHub: iced-rs/iced release 0.14.0 (7 December 2025)
- [70] https://github.com/AccessKit/accesskit — GitHub: AccessKit/accesskit
- [71] https://servo.org/blog/2026/03/31/february-in-servo — Servo blog: February in Servo (31 March 2026)
- [72] https://servo.org/blog/2026/04/30/march-in-servo — Servo blog: March in Servo (30 April 2026)
- [73] https://www.igalia.com/2026/11/11/Sovereign-Tech-Fund-and-Servo.html — Igalia: Sovereign Tech Fund and Servo (11 November 2026)
- [74] https://github.com/iced-rs/iced/blob/master/Cargo.toml — GitHub: iced-rs/iced, Cargo.toml on master (read 10 December 2026)
