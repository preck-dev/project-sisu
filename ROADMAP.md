<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Browser Roadmap

Preck.Dev · 9 December 2026 · working name still open

A general-use web browser built on a fork of the Servo engine, with every part of the stack in Rust. It aims to rival Brave, Chrome and Firefox over time. Its core audience is people who put privacy and security first.

What sets it apart from Chromium-based browsers:

- **Independence:** an engine controlled by neither Google nor Mozilla.
- **Memory safety:** a Rust core, which removes a whole class of security bugs from the engine's own code.
- **A new-engine story:** something no Chromium reskin can claim.

Servo cannot carry a daily-driver browser yet, so early versions handle a narrower set of sites and widen as the engine matures.

## First steps

1. Choose the name and register the domain (see Open questions).
2. Create the public GitHub repository and the Gitea mirror.
3. Fork Servo into it and set up the automated checks.
4. Start phase 1 with the headless mode, so the engine can be tested from the first day.
5. Measure Boa against SpiderMonkey on the target sites.
6. Open the conversation that takes longest: Google about Widevine.

## Phases

No dates are set. The full browser is not released publicly until it is stable; the headless version can be released earlier.

| Phase | What is built | Gate to pass |
| --- | --- | --- |
| 0. Engine choice (done) | Measurement of Servo's source and a trial port to Boa | Servo fork confirmed |
| 1. All-Rust prototype | Fork Servo, swap every non-Rust part, split into processes, add a headless mode and a minimal interface | Real pages load, scroll and navigate on the all-Rust stack |
| 2. Usable browser | Tabs, bookmarks, settings, downloads, built-in ad blocking, the Windows sandbox lockdown | Stable for daily use on the target sites |
| 3. Faster JavaScript | A Cranelift baseline JIT for Boa | Heavy web apps run at usable speed |
| 4. Extensions and protected video | Extension support with our own store; DRM through PlayReady | Not yet set |
| 5. Calls and screen sharing (proposed) | WebRTC | Not yet set |

Every Rust swap happens in phase 1, so nothing is built on parts that would later be replaced. This has two costs: no page that uses JavaScript runs until the engine swap is finished, and the fork diverges from Servo from the first day.

Not yet placed in a phase: site isolation, other platforms, automatic updates, accessibility, sync, importing from other browsers, developer tools, PDF viewing, phishing protection and fingerprinting protection.

## Engine

### Choice

The browser forks Servo. It does not assemble an engine from components or write one from scratch. The project maintains its own fork and does not contribute the swaps to Servo. Servo's licence still requires publishing changes to its files, and Servo's monthly improvements can still be merged, with more work as the fork diverges.

A measurement of Servo's source (commit 0ed16f7, 8 December 2026) and a trial against Boa 0.22 support this:

- **Size:** about 572,000 lines of Rust in Servo's own components. The scripting layer is about 340,000 of them.
- **Contained:** only 4 crates depend on SpiderMonkey, all in the scripting layer. Layout, networking, graphics, media, fonts and process management never touch it.
- **Shallow:** 713 of 879 scripting files mention SpiderMonkey types, but in under 3% of their lines. Most code is written against Servo's own wrapper types.
- **Trial port:** a 570-line Rust program hosting simplified Node, Element and Document objects on Boa passed all 18 checks, covering inheritance, wrapper identity, events, memory collection, jobs, realms and proxies.

The hard work in phase 1 is concentrated in three places:

- **Wrappers and memory management:** rebuilt on Boa's garbage collector.
- **The binding generator:** about 44,000 lines of Python covering 589 interface definitions, rewritten to emit Boa glue.
- **A small set of difficult files:** window proxies, streams, promises, modules and typed arrays.

Boa lacks three things that fall to us: structured cloning, WebAssembly (covered by Wasmtime), and a security boundary between realms, which has to be built from proxies.

The trial does not cover speed, the 589 real interfaces or the binding generator. If phase 1 hits a wall, the fallback is to assemble an engine from Servo's reusable components.

### Rust swaps

| Component | Today | Replacement | Feasibility |
| --- | --- | --- | --- |
| Text shaping | HarfBuzz (C++). Servo's default build has shaped with HarfRust since 21 November 2026; HarfBuzz has been out of the tree since issue #70 (11 December 2026) | HarfRust, not rustybuzz, which is archived ([plan](docs/design/shaping-harfrust.md)) | Done: HarfRust is the only shaper; what is left is to take its new releases at the monthly merge |
| Fonts | FreeType (C). Fonts are read and drawn with Skrifa; FreeType has been out of the tree since issue #108 (12 December 2026) | Skrifa ([plan](docs/design/fonts-skrifa.md)) | Done: what is left is to take its new releases at the monthly merge |
| Graphics | ANGLE (C++) | wgpu, already used by Servo | Plausible; much work to match WebGL exactly |
| Media | GStreamer (C) | A Rust pipeline with Symphonia and rav1d, plus system decoders | Partial |
| JavaScript and Wasm | SpiderMonkey (C++) | Boa and Wasmtime | The largest job in the project |

The feasibility ratings are approximate and were not checked against each project.

The smaller parts (compression, the font check, the database, the cryptography of HTTPS) are in [docs/design/rust-swaps.md](docs/design/rust-swaps.md), with what could replace each and in which order.

### JavaScript

SpiderMonkey is replaced in phase 1 by Boa for JavaScript and Wasmtime for Wasm.

- **Interpreter first:** Boa has no JIT compiler, so simple pages run acceptably and heavy web apps run slowly until phase 3. Measured on the 200 target sites ([report](docs/measurements/boa-vs-spidermonkey.md), 20 December 2026), Boa runs the scripts of a page about 12 times slower than SpiderMonkey's interpreter and 17 times slower than its JIT. On Boa, 80 of 188 sites run their scripts once in under a second; 108 take longer, 42 of them over three seconds.
- **Baseline JIT in phase 3:** translate Boa's bytecode straight to machine code with Cranelift, with inline caching. This tier typically runs a few times faster than an interpreter, enough for most ordinary sites, though short of V8 and SpiderMonkey's top tiers.
- **Joining the two engines:** websites call Wasm through JavaScript, so Boa and Wasmtime need a bridge for calls, shared memory and shared objects.
- **Conformance:** track Boa's score on Test262, the official JavaScript test suite.

### Architecture

A browser is two parts: the engine that renders pages and the interface around it.

1. **Interface (ours to build):** tabs, address bar, bookmarks, settings and downloads, written in Iced, a native Rust toolkit that needs no browser engine. The shell is written from scratch. servoshell, Servo's demo browser, is a reference and a phase 1 test tool.
2. **Servo embedding API:** how the interface drives the engine. It exists but is still changing.
3. **Engine (Rust):** layout and styling, page objects, networking, rendering.
4. **Swapped dependencies:** the parts in the table above.

### Sandboxing

Untrusted page code runs in content processes with almost no permissions. A small trusted broker process handles files, network and graphics for them.

1. **Phase 1, process split:** run multi-process from day one. This is the part that is hard to add later.
2. **Phase 2, Windows lockdown:** AppContainer, restricted tokens, job objects and mitigation policies, called through Microsoft's `windows` library. Chromium's open-source sandbox is the reference design.
3. **Later, site isolation:** one content process per website.

While Boa has no JIT, content processes can also forbid creating new machine code. The phase 3 JIT must be designed around this, possibly in its own process.

The sandbox needs an independent security audit before the browser is described publicly as security-first. Each later platform needs its own lockdown layer.

## Features

### Video and audio

A shared Rust pipeline, with each operating system's built-in decoders for the patent-covered formats.

1. **Rust pipeline:** file parsing, Media Source Extensions for streaming sites, audio decoding with Symphonia, audio output, and drawing frames through wgpu.
2. **AV1 in Rust:** the rav1d decoder.
3. **System decoders:** H.264, H.265, AAC and VP9 go to the operating system through one common decoder interface.
4. **Media process:** decoders run in their own locked-down process.

| Platform | System decoder | Built-in DRM |
| --- | --- | --- |
| Windows | Media Foundation | PlayReady |
| macOS | VideoToolbox | None open to other engines |
| Linux | VA-API; system FFmpeg if installed, never bundled | None |
| Android | MediaCodec | Widevine, through the system |
| iOS | VideoToolbox | FairPlay, through Apple's own engine |

### Built-in ad blocking

Brave's [adblock-rust](https://github.com/brave/adblock-rust) library blocks ads and trackers from phase 2. It is under MPL 2.0. The filter lists it reads carry their own licences and need checking.

### Extensions (phase 4)

The standard WebExtensions format, built as a prioritised subset.

1. **Groundwork in phase 1:** content scripts need two isolated JavaScript worlds on one page. Design this into the wiring between Boa and the page objects.
2. **Core:** loading and permissions, content scripts, background scripts, messaging, storage, tabs and the toolbar popup.
3. **Password managers first:** what Bitwarden, Proton Pass and 1Password need, including the channel to a desktop app.
4. **Content blockers:** the network-filtering functions uBlock Origin relies on. The older filtering feature that Chrome removed is kept, as in Firefox.
5. **The long tail:** driven by which extensions users ask for.

Extensions are distributed through a store we run. It needs a review process for submitted extensions.

### Protected video (phase 4)

1. **Standard interface:** Encrypted Media Extensions in the engine. Its unprotected test mode allows development without a licence.
2. **PlayReady on Windows:** through Media Foundation.
3. **Widevine on Android, later:** built into the system.
4. **Widevine application to Google:** the only route for macOS and Linux. Apply once a working Windows browser exists. It needs official signed builds, so community builds cannot play Widevine video. Nothing else depends on it being granted.
5. **Outreach to services:** each major streaming service must be contacted to get the browser recognised.

DRM is off until the user agrees, runs in the media process, and can be reset and turned off. Expect 1080p at best to begin with.

### Calls and screen sharing (phase 5, proposed)

1. **Data connections:** on webrtc-rs or str0m, after evaluating both.
2. **Audio calls:** microphone capture, Opus audio, and Windows' built-in echo cancellation.
3. **Video calls:** camera capture and H.264 through Windows' hardware encoders.
4. **Screen sharing:** Windows' screen capture, with a picker.
5. **Compatibility testing:** against Meet, Discord, Zoom and Jitsi.

- **Encoders stay in Rust:** test the published pure-Rust encoders first (opus-rs, opus-pure and rusty-opus for Opus; vp8-encoder for VP8). They are young and untested here.
- **Noise suppression:** test DeepFilterNet first. If it is too heavy, use nnnoiseless or Windows' built-in processing.
- **IP protection on by default:** local addresses hidden, default network route only, proxy-only when a proxy is set, with a per-site override. Blocking every direct connection is an opt-in strict mode.
- **Main risk:** every major browser uses Google's WebRTC library, so call services are tuned to its behaviour.

### Headless version for AI agents

The same engine with no interface, driven by AI agents and scripts. It starts in phase 1 as the test harness and can be released before the full browser. Cloudflare's [Kitesurf](https://blog.cloudflare.com/kitesurf/) is the design reference.

1. **Headless engine:** a command-line program and a library, one fresh isolated session per task.
2. **Control protocols:** WebDriver, which Servo supports, and the Chrome DevTools Protocol. Servo does not speak the Chrome protocol, so we write a Rust server for it, starting with the subset Puppeteer and Playwright use.
3. **Agent interface:** a Model Context Protocol server on top.
4. **Agent-friendly output:** page text as Markdown, the accessibility tree, screenshots and PDF.
5. **Well-behaved defaults:** an honest user-agent name, robots.txt respected, and rate limits.

It is built from the same code with features switched off at build time: no media, WebGL or interface.

### Passwords and passkeys

- **No built-in manager at first:** existing managers work once extensions are supported.
- **Passkeys:** supported by the browser itself, through Windows Hello on Windows.
- **Fallback manager, later:** secrets kept in the system's secure storage and unlocked with Windows Hello.

## Platforms

Windows first; Linux, macOS and Android follow. The engine core carries over with little change. Five layers are written per platform: the sandbox lockdown, media decoders, DRM, system integration, and installers and updates. iOS is limited by Apple's rule that browsers use its own engine outside a few regions.

## Project

### Repository and review

- **Hosting:** GitHub, public from the start, mirrored to a local Gitea server as a backup.
- **Builds:** GitHub Actions while the free usage lasts, then Gitea runners on our own server. Windows builds there need a Windows machine or virtual machine.
- **Protected main branch:** nothing lands without a pull request.
- **Automated checks:** build, tests, code style, and dependency and licence checks on every pull request.
- **Contributors:** welcome. The repository carries a contribution guide, a code of conduct and a contributor sign-off.
- **Security policy:** a private way to report vulnerabilities. After a public release, Preck.Dev watches for vulnerabilities and ships fixes.

Review has three layers:

1. **Every change:** a Claude Opus 5.5 agent does QA and review.
2. **Security-critical code and new dependencies:** a second review from a separate Claude Fable 5.2 session. Security-critical means the sandbox, networking and updates.
3. **Before a public release:** an independent human security audit. Fable 5.2 writes most of the code, so this is the outside check.

### Licence and credit

The project's own files are under MPL 2.0, the same licence as Servo. Every new file of ours carries a Preck.Dev copyright notice; Servo's files keep their own. A few files come from other projects and keep their own licences; [docs/licences.md](docs/licences.md) lists them. The licence covers the code and not the name or the logo; once the browser has a name, a trademark policy will say how it may be used. The trademark side needs a lawyer's check before release.

### Privacy commitments

- **Honest identification:** the browser names itself to websites and never poses as Chrome or Firefox. Sites that block it are contacted and listed publicly.
- **No telemetry by default:** crash reports are sent only if the user opts in.
- **No commercial pressure:** no advertising and no paid features. The default search engine is Brave Search; a search arrangement with it is not ruled out.
- **Protection modes:** User-friendly or Privacy first, chosen at installation.
- **First release:** English only. Screen-reader support does not gate it. Terms and a privacy notice are shown before first use.
- **DRM off until the user agrees.**
- **WebRTC hides the user's IP addresses by default.**

### Compatibility target

The 200 highest-traffic websites, kept in `docs/measurements/compatibility-target-sites.csv`. Positions 1 to 50 come from published traffic rankings; 51 to 200 are leading sites by category, because no free source ranks that far by measured traffic. The Tranco research ranking can replace the list once it is downloaded.

## Compliance

A working map checked on 9 December 2026. It is not legal advice, and a lawyer should confirm it before a public release. Rows marked "unverified" were not checked against a source.

| Rule | Does it apply? | What we do |
| --- | --- | --- |
| GDPR (EU) | Yes, wherever personal data is handled: opt-in crash reports, donations, the website, extension store accounts. | Collect nothing by default, ask consent for anything optional, publish a privacy policy. |
| ePrivacy cookie rules (EU) | Yes, for the website and anything the browser sends from the device. Unverified. | No tracking cookies; update checks carry no identifiers. |
| Cyber Resilience Act (EU) | Standalone browsers are ["important products", class I](https://cms.law/en/aut/legal-updates/does-the-eu-cyber-resilience-act-apply-to-your-product-scope-definitions-and-the-product-classification-system-explained). Software its maker does not monetise is [outside the scope](https://digital-strategy.ec.europa.eu/pt/node/14960), or its maker may be a light-duty ["steward"](https://cms.law/en/hun/legal-updates/eu-commission-clarifies-how-cyber-resilience-act-applies-to-software-open-source-and-cloud). The Commission's [guidance](https://eur-lex.europa.eu/eli/C/2026/6013) covers donations. Applies in full from 11 December 2027. | Have a lawyer confirm which applies. Build to its requirements either way: vulnerability handling, security updates, a component list for every build, secure defaults. |
| eIDAS, Article 45 (EU) | Browsers must recognise qualified website certificates. Micro and small enterprises are [exempt for their first five years](https://www.internetgovernance.org/?p=8995). | Exempt at first. Design the certificate interface so it can be added. |
| Digital Services Act (EU) | The extension store hosts other people's content. Unverified. | A way to report an extension, a contact point, clear store terms. |
| COPPA (US) | It covers [services that knowingly collect personal information from children under 13](https://ftc.gov/tips-advice/business-center/guidance/complying-coppa-frequently-asked-questions). | Never knowingly collect data from children. Revisit when accounts or sync exist. |
| Encryption export rules | The browser contains cryptography. Open-source code is generally exempt. Unverified. | Confirm, and file the US notification if needed. |

Also to check with a lawyer: the European Accessibility Act, and age-assurance laws that may reach browsers.

Standards the project follows:

- **ETSI EN 304 617 (draft):** the Cyber Resilience Act's standard for browsers.
- **ISO/IEC 29147 and 30111:** receiving and handling vulnerability reports.
- **SPDX or CycloneDX:** a component list generated on every build.
- **WCAG 2.2 and EN 301 549:** accessibility.
- **Web Platform Tests and Test262:** conformance to web and JavaScript standards.

## Open questions

- [ ] What is the browser called, and which domain do we register? Mettle is liked but shared with several existing apps. Stoat is ruled out because a privacy-focused chat app already uses the name.
- [ ] Why is Boa about 12 times slower than SpiderMonkey's interpreter on page scripts, and how much of that is parsing, which is 45% of Boa's time? A baseline JIT alone may not close the gap: SpiderMonkey's own compilers speed these scripts up by only 1.4 times. Part answered ([section 13 of the report](docs/measurements/boa-vs-spidermonkey.md), issue #496): Boa never calls 90.6% of the functions it compiles on these scripts; lazy compile would take 18% off its time and a pre-parse 26% to 46%, and parsing and compiling are 83% of Boa's time, which a baseline JIT does not touch. Open: how much of that holds for a real page, not the stand-in.
