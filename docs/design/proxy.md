<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Design: proxy settings

- **Status:** a specification. Of section 8, steps 2 to 7 and 9 to 11 are built ([#580](https://github.com/Preckster/project-sisu/issues/580), [#581](https://github.com/Preckster/project-sisu/issues/581), [#584](https://github.com/Preckster/project-sisu/issues/584), [#582](https://github.com/Preckster/project-sisu/issues/582), [#583](https://github.com/Preckster/project-sisu/issues/583), [#587](https://github.com/Preckster/project-sisu/issues/587), [#586](https://github.com/Preckster/project-sisu/issues/586), [#588](https://github.com/preck-dev/project-sisu/issues/588), [#589](https://github.com/preck-dev/project-sisu/issues/589)); what section 1 measured is from before them
- **Date:** 22 December 2026
- **Issue:** [#539](https://github.com/Preckster/project-sisu/issues/539), part 1
- **Builds on:** [settings](ux/settings.md) (the group "Network" of General is its half of this design) and [own requests](own-requests.md), rules UR2 and UC7

A person can send the browser's traffic through a proxy of their choice. **While a proxy is set, every request and every name lookup of the browser goes through it or does not happen.** There is no Tor mode: the reasons are in the issue and in [the relay note](relay.md), section 4.3. A proxy hides the computer's internet address from sites. It does not make a person anonymous, and no text of the browser says that it does.

## 1. What the browser did when this was written

Measured on a Linux debug build of servoshell from `dev` at commit `6d5e81e60d8`, with GStreamer. [`proxy/measure.py`](proxy/measure.py) is a fake proxy and a second server that stands for "anywhere else"; it runs the browser under `strace` and lists every connection and every name sent to the system's resolver. [Its README](proxy/README.md) says how to run it.

The issue says that the browser has no proxy support at all. **It has some, inherited from Servo, and it leaks.** `Preferences::default` reads `http_proxy`, `https_proxy` and `no_proxy` (or the capital forms) from the environment into three preferences, and `ProxyConnector` in `components/net/connector.rs` uses them. The window sets no preferences of its own for this, so it follows them too.

| # | Question | Found |
| --- | --- | --- |
| M1 | Are `HTTP_PROXY` and the like read? | Yes, both spellings, and `NO_PROXY`. `ALL_PROXY` is not |
| M2 | Does WebSocket use the same connector? | **No.** `websocket_loader.rs` opens its own TCP connection. With a proxy set, a `ws://` connection went directly, and the server's name went to the system's resolver |
| M3 | Who looks up names? | With a proxy: the proxy, for requests of the HTTP connector; the system's resolver for WebSocket (M2), and for every request of a scheme that has no proxy (only `http_proxy` set: the `https:` name was looked up and the request went directly). Without a proxy: the system's resolver |
| M4 | What is an HTTP proxy asked? | `CONNECT` for every request, plain `http:` too. An `http:` address without a port asks for port **443**, because the tunnel takes that as the default |
| M5 | SOCKS? | **None.** A `socks5://` address is accepted and the SOCKS server is sent HTTP `CONNECT` |
| M6 | A proxy address that cannot be read | `socks://…` was ignored **without a word: every request went directly** |
| M7 | An `https://` proxy address | No TLS to the proxy. The `CONNECT` and the password went as clear text |
| M8 | A proxy that is down | The load failed and nothing went directly (requests of the HTTP connector only; M2 and M9 are not covered) |
| M9 | Video and audio | **GStreamer has an HTTP client of its own.** For an HLS playlist that lists other playlists, its `hlsdemux2` fetched the second playlist and the segment itself. With the browser's proxy preference set they went **directly**; with the environment variable it used the variable. Those requests carried no `User-Agent`, and they do not pass the engine's cookies, its request interception or a content blocker, **with or without a proxy** |
| M10 | Is WebRTC in our builds? | Not in the downloads: they are built without GStreamer (`--media-stack dummy`). In a Linux build with GStreamer the code is there and `dom_webrtc_enabled` is off. Turned on, `createOffer` worked, `setLocalDescription` always rejects with `NotSupportedError`, the page's STUN server is never given to GStreamer, and no datagram and no candidate was seen |
| M11 | `preconnect`, `dns-prefetch` | Nothing is connected to or looked up |

Read and not run: WebTransport and HTTP/3 are not in the engine. On Windows the certificate library asks the system to check revocation and lets it fetch over the network, outside the browser's proxy ([own requests](own-requests.md#36-requests-the-system-makes-for-the-browser)). The system's location service sends what its maker says it sends.

## 2. The settings, as the engine sees them

The three preferences `network_http_proxy_uri`, `network_https_proxy_uri` and `network_http_no_proxy` are replaced by one configuration, held by the first process only. It holds **two values, one for `http:` and `ws:` and one for `https:` and `wss:`**, and one list of exceptions. Each of the two values is one of:

| Value | Meaning |
| --- | --- |
| `Direct` | No proxy |
| `Proxy(kind, host, port, user, password)` | `kind` is HTTP or SOCKS5. User and password may be absent; the password is in memory only (XP9) |
| `Refuse(reason)` | A proxy was asked for and cannot be used. Nothing of these schemes leaves |

The preferences are `network_proxy_mode`, `network_proxy_url` and `network_proxy_bypass`:

| `network_proxy_mode` | The two values |
| --- | --- |
| `none` | Both `Direct` |
| `manual` | Both the same, from `network_proxy_url` (kind, user, host, port) with the exceptions of `network_proxy_bypass`. An address that holds a password is `Refuse` |
| `system` (the usual value of the engine) | The first process reads what [section 5](#5-the-systems-settings) says and fills each value, and the exceptions, on its own. `network_proxy_url` and `network_proxy_bypass` are not used |
| `refuse`, and any value that is not known | Both `Refuse`. The window sets it when its settings cannot be read (XP3) |

So no preference has to carry a value for each scheme. The settings page offers "none", "the system's" and "one you set" ([settings, section 5.1](ux/settings.md#51-general)).

A part of the engine that asks whether "the connection is direct" (XP10 to XP16) means that both values are `Direct`.

## 3. Rules

**XP1. One door.** One module of `components/net` opens every connection to another computer and makes every name lookup: the HTTP connector and WebSocket call it, and nothing else in the engine opens a socket. It is the only code that reads the configuration.

**XP2. No fallback.** While the configuration is not `Direct`, a failure of the proxy (not there, refuses, wrong password, broken answer) fails the request. Nothing is tried another way, then or later. A proxy that does not open the tunnel (`CONNECT` or SOCKS5) within the time limit of a connection (`network_connection_timeout`, 15 seconds), counted from when the connection has its place among the open ones, fails the request too. An `http:` request that an HTTP proxy forwards needs no tunnel, and waits for the proxy as it would for a server.

**XP3. What cannot be read is `Refuse`.** An unknown scheme, a missing host, a port out of range, system settings that cannot be read or that need what the browser cannot do: all give `Refuse`, never `Direct`. An address in an environment variable or in the system's settings that names no scheme (`host:3128`) is an HTTP proxy, as it is read today.

The same holds for the window's own settings file. **A file that is there and cannot be read** (no permission, not JSON, a form that is not known), **or a value of `network.proxy` that is not known, is `Refuse`**, whatever the environment says. Only a missing file, or a readable one without the value, is "no choice". (Today `Store::open` gives the usual values for such a file, and the usual value of `network.proxy` is `none`.) The page says why pages do not load. A choice made there holds for that run only, since the file is left as it is; "No proxy" asks the question of [settings, rule EG6](ux/settings.md#51-general) first.

**XP4. One proxy for everything.** `http:`, `https:`, `ws:` and `wss:` all use it. There is no setting that leaves one scheme direct.

**XP5. The proxy looks up the names.** With a proxy, the browser never asks the system's resolver for the name of a destination. SOCKS5 is given the name (address type 3), an HTTP proxy gets it in the request line. An address typed as numbers is passed on as numbers. The one lookup the browser makes is of the proxy's own host, when it is written as a name.

**XP6. HTTP and SOCKS5, spoken correctly.** To an HTTP proxy, `http:` is sent in absolute form (`GET http://host/path`), and `https:`, `ws:` and `wss:` through `CONNECT` with the destination's own port (80 or 443 when the address names none). SOCKS5 carries all four. SOCKS4 and TLS to the proxy (`https://` proxy addresses) are not offered and are `Refuse` until they are built.

**XP7. Nothing bypasses the proxy unless the person wrote it.** That includes `localhost` and addresses of the local network. An exception is a host name (which covers the names under it; a leading `.` or `*.` is dropped), an address, or a range of addresses. A name is matched as text; it is never looked up to see whether it falls in a range. A listed destination is connected to directly, and its name goes to the system's resolver. `*` is not accepted. An entry that is none of these forms is ignored, so the request goes to the proxy.

**XP8. `.onion` names never go to the system's resolver.** Without a proxy, a `.onion` address fails at once with its own message. With one, it goes to the proxy, and an exception never matches it.[^rfc7686]

**XP9. The password is kept in memory only.** The address and user name are stored in the settings file; the password is asked for when the proxy first wants it in a run of the browser. A password written in an environment variable (`http://user:password@host`), which works today, is used from there and not asked for; it is never shown or stored. No password is given to pages, content processes, the developer tools or the log. A `407` asks for it only when it comes from the proxy itself; a `407` from a site is an ordinary failed request. In the answer to `CONNECT` (and in SOCKS5) the refusal is the proxy's own. In the answer to a forwarded request it may be a site's that the proxy passed on, so it asks only while the proxy has not yet served a request that was sent with the typed password. A request that it served without one does not count: a proxy may let some sites through freely. Until a password is known, none is sent for a user name of the settings. After a question that was not answered, only a navigation asks again. A WebSocket uses the password and does not ask for it.

**XP10. A change closes the old road first.** When the configuration changes, idle connections are dropped, requests in flight and WebSockets are closed, and media stops, before anything is sent under the new one. No restart. A load that is cut off this way fails; the part of it that had arrived is not taken for the whole answer and is not served from the cache. The HTTP client and the certificate verifier are made anew (XP14). A change of the preferences that names the same configuration closes nothing.

**XP11. Content processes are not told.** The configuration stays in the first process, as the three preferences do today. A content process may be told one thing: that the connection is not direct (for XP12). The environment is a second road: today every content process inherits `http_proxy` and the rest, password included. [#570](https://github.com/Preckster/project-sisu/issues/570) closes it with a list of the variables that a content process is given; no proxy variable belongs on that list.

**XP12. WebRTC is off while the connection is not direct.** `new RTCPeerConnection` fails with `NotSupportedError`, whatever `dom_webrtc_enabled` says, so there is no candidate and no datagram. This holds in pages that are already open when a proxy is set, and a connection that is open then is closed. There is no way yet to carry it through a proxy. A later design may allow TURN over TCP through the door.

**XP13. GStreamer does not use the network.** The criterion: **nothing that media can reach may open a connection or listen.** At start, the registry keeps only the plugins on a written list and drops every other one, so a plugin that a later GStreamer adds does not slip in. A plugin goes on the list when its elements open no connection; an element of a listed plugin that does is dropped by name. That rules out, among others, the adaptive streaming demuxers, `soup`, `curl`, `neon`, RTSP, RTMP, SRT, RIST, RFB, SDP, UDP and TCP. No URI handler for a network protocol remains. The one exception is what WebRTC itself needs to send (the plugin `nice`), which only `RTCPeerConnection` reaches and XP12 closes. The browser then does not say that it can play the types it lost. This holds **with and without a proxy**, because of M9. Media gets its bytes from `servosrc`, which the engine feeds. The test starts the browser, walks the registry and fails on a plugin that is not on the list and on any URI handler of a network protocol.

**XP14. Certificates are checked without fetching anything.** While the connection is not direct, on Windows and macOS the engine's own verifier is used with the built-in roots and the roots the system holds locally (so a workplace's root still works). On Windows the certificates that the system, a workplace or the person has put into the `Disallowed` store are read locally as well, and a chain that holds one of them is refused, also when its root is built in. A distrusted certificate that names itself as its issuer (a root) is also refused by its name and key, so a cross-certificate of it leads nowhere; any other distrusted certificate distrusts only itself. If the `Disallowed` store cannot be read, every certificate is refused (XP3). No revocation request and no fetch of a missing certificate is made. On Linux nothing changes. The cost: a revoked certificate is not noticed, and a site that sends an incomplete chain fails. The system's roots are read once in a run (`verifier_for` and `local_roots` in `components/net/connector.rs`), so a root that is installed while the browser runs is seen after a restart. On Windows, of the certificate stores only `ROOT` and `Disallowed` are read: an intermediate certificate that the system holds is not used. What is matched is the signed part of the certificate in the store, so another signature on the same content changes nothing; a built-in root is matched by the name and key of its own certificate. On Windows the list of distrusted certificates that Microsoft publishes and Windows downloads is read too ([below](#31-microsofts-list-on-windows)). On macOS the trust setting "deny" is not applied to the built-in roots or to what a server sends: macOS is not shipped, and no check builds or tests it.

**XP15. The system is not asked where the computer is** while the connection is not direct: the system's location service sends on its own, outside any proxy of ours. A request or a watch that is under way when a proxy is set is ended; an answer of the system that arrives after that is dropped. A place the person chose is still given to sites they allow.

**XP16. A `file:` address with a host name is refused** while the connection is not direct: on Windows it would make the system connect to that host. A drive letter that is mapped to a server, or a link on a local disk that leads to one, cannot be seen in the address and is not refused.

**XP17. The browser's own requests use the same door** (rule UC7 of own requests), and so does anything added later: update checks, list updates, reports.

### 3.1 Microsoft's list on Windows

**Where it is.** Windows downloads the list by itself and keeps it in the registry: the binary value `DisallowedCertEncodedCtl` of `HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\SystemCertificates\AuthRoot\AutoUpdate` ([Microsoft, Certificates and trust management](https://learn.microsoft.com/en-us/windows-server/identity/ad-cs/certificate-trust)). It is read there without the network. Reading needs no administrator: the keys below `HKEY_LOCAL_MACHINE\SOFTWARE` are readable by every user unless a permission was changed. The browser downloads nothing for it, and asks Windows for nothing that would make Windows download it.

**By what it names a certificate.** The list says `szOID_DISALLOWED_HASH` (1.3.6.1.4.1.311.10.11.15), and its entries are of two kinds, told apart by their length. This was checked against the certificates that Microsoft publishes beside the list (`disallowedcert.sst`, December 2026):

* Most (90 of 96) name a **key**: the MD5 hash (16 bytes) of the content of `subjectPublicKey`. A listed key is refused wherever it is met: as the server's certificate, as one that the server sends, and as a root (built in, the system's or the person's), whatever certificate carries it.
* The others (6, all SHA-384) name **one certificate**: the hash of its signed part, made with the hash of its signature. Lengths of SHA-1 and SHA-2 hashes (20, 32, 48 and 64 bytes) are read so. Such a certificate is refused as the server's, as one that the server sends and as a root of the system's or the person's; another certificate with the same key is not. A built-in root is held without its certificate and cannot be matched this way; none of the six is one.

**What is checked before it is used.** It is a signed trust list (PKCS #7). Its signature must be good, and the certificate of its signer must be for signing such lists (1.3.6.1.4.1.311.10.3.9) and lead to a Microsoft root that the system trusts. The chain is judged at the time the list says it was made, because the signer's certificate is valid for a year or so, and it is built from the list and the system's stores only. The list must say that it is the list of distrusted certificates (1.3.6.1.4.1.311.10.3.30) and name them by the hashes above.

**Missing, old, broken.**

| The list | What happens |
| --- | --- |
| Missing (a new installation that was never online, or the download switched off) | Nothing is distrusted by it; the `Disallowed` store still holds. Refusing everything would stop such a computer for good |
| Old | Used, however old. What was distrusted stays distrusted, and the browser does not fetch a newer one |
| There and broken: cannot be read, not such a list, a bad signature, a signer that is not trusted, a way of naming certificates that is not known | Every certificate is refused while the connection is not direct (XP3), and the log says why. Without a proxy the system's own check is used, as before |

An entry of a length that is none of the above is a kind that this browser does not know. It cannot be matched, so it is skipped and written to the log, and the other entries count: a new kind of entry in a list that Microsoft has signed must not lock everybody out.

The list is read once in a run, like the system's roots. If Windows writes a longer one while it is read, it is read again.

**What the person is told.** A certificate that is refused because it is distrusted, by this list or by the `Disallowed` store, or because either cannot be used, is never offered for an exception ("Allow certificate temporarily"), and an exception made earlier does not let it through. The page says in words which of the two it is: that Windows distrusts this certificate, or that Windows' list of distrusted certificates could not be used and nothing is accepted while a proxy is set.

## 4. Every way out

"Door" means: through XP1, so through the proxy, or refused if there is none to use.

| Way out | Today | With a proxy set |
| --- | --- | --- |
| Pages, frames, scripts, styles, images, fonts, `fetch`, XHR, preflights, redirects | HTTP connector | Door (XP4 to XP6) |
| Downloads, favicons, read-ahead and `prefetch`/`preload`, reports to a page's policy, `sendBeacon`, `EventSource`, workers, background revalidation | HTTP connector | Door |
| WebSocket | **Direct** | Door |
| Name lookup for a destination | System's resolver (direct, WebSocket) | The proxy (XP5) |
| `.onion` | System's resolver | Proxy only (XP8) |
| `preconnect`, `dns-prefetch` | Nothing | Nothing; if built, through the door |
| HLS, DASH and other fetching inside GStreamer | **Direct** | Not possible (XP13) |
| WebRTC | Off, and incomplete | Refused (XP12) |
| WebTransport, HTTP/3 | Not in the engine | Must use the door or be refused |
| Certificate revocation and missing certificates (Windows, macOS) | The system | Not made (XP14) |
| The system's location service | The system | Not asked (XP15) |
| `file://host/…` | The system (Windows) | Refused (XP16) |
| Update and list checks, crash and site reports | Not built | Door (XP17) |
| Developer tools server, WebDriver, the headless program's control port | They listen, or talk to this computer only | Not requests; unchanged |
| Another program that the person opens a file or link with | That program | Outside the browser; the settings sentence says "this browser", and a line under the choice says it of downloads that are opened ([#1664](https://github.com/preck-dev/project-sisu/issues/1664)) |
| The system's own traffic (time, its updates) | The system | Outside the browser |

## 5. The system's settings

| System | Read | Result |
| --- | --- | --- |
| Environment, on every system | `http_proxy`, `https_proxy`, `all_proxy`, `no_proxy`, either case | No proxy variable (only `no_proxy` set, or an empty one such as `http_proxy=`, counts as none): see the next rows. Any variable: `http:` and `ws:` take `http_proxy` or else `all_proxy`, `https:` and `wss:` take `https_proxy` or else `all_proxy`, and a value with neither is `Refuse` |
| Linux, no variable | Nothing more. Desktop settings (GNOME, KDE) are **not** read, and the page says so | Both `Direct`, and the page says that the system names no proxy |
| Windows, no variable | The user's proxy settings (`WinHttpGetIEProxyConfigForCurrentUser`), watched for changes | A fixed proxy: used, for each scheme it is named for; a scheme it names none for is `Refuse`. A setup script or "detect automatically" switched on: both `Refuse`, with a message that says which, since the browser runs no script and does no discovery. Neither and no proxy: both `Direct`, said on the page |
| macOS | Not shipped. Not offered | |

The exceptions:

- `no_proxy` and the Windows list are read in the forms of XP7.
- `no_proxy=*` sends everything directly today. It is **ignored**, so the proxy is used, and the page (or the log, where there is no page) says so.
- On Windows two more forms are understood: `<local>`, which is every host name without a dot (so also `localhost`), and an IPv4 address whose last parts are `*` (`192.168.*`), which is that range.
- Any other entry is ignored, and the request goes to the proxy.

This is the one place where XP4 and XP7 give way: the system may name a proxy for each scheme and has exceptions of its own. The page shows what was read.

"Detect automatically" is on in many Windows installations where no proxy exists. Those people see the message and choose another setting. That is the safe side: a network that does hand out a proxy this way would otherwise be bypassed without a word.

**Existing behaviour is kept unless it sends something around a proxy.** A profile that holds no choice (XP3) is "none", except where the environment names a proxy: there it behaves as "the system's" and the page shows that. Today such a person's requests use the proxy, and an update must not stop that. A choice that the person makes is written to the file, **"No proxy" included**, although it is the usual value: otherwise the environment would win over it at the next start. servoshell and the headless program, which have no settings page, stay at `system` and read the environment, and on Linux and Windows alike nothing else; they take the preferences of section 2 for scripts and tests.

## 6. What the person sees

A page that fails because of the proxy gets the ordinary error page with one of these (words of [settings, section 12.1](ux/settings.md#121-the-words-of-this-document)): the proxy did not answer, refused the password, or cannot be used. Each says that nothing was sent around the proxy, and offers "Open settings". The browser never offers to "connect without the proxy" from the error page.

## 7. Tests: how we know that nothing leaves directly

A fake proxy only shows what reaches it. A leak is what does **not** reach it, so the proof has to watch the process from outside.

**XT1. The leak test (Linux).** `etc/ci/check_proxy_leaks.py`, grown from `proxy/measure.py`, runs the built browser under `strace -f` (`connect`, `sendto`, `sendmsg`, `sendmmsg`), so libraries are seen too. A page does every row of section 4 that a page can: each element and API, WebSocket, an HLS video with a second playlist, WebRTC, `.onion`, `preconnect`. It runs once with a SOCKS5 proxy and once with an HTTP proxy. **It fails if any process connects or sends to an internet address that is not the proxy's, or if a resolver is asked anything.** Destination names end in `.invalid`, so that only the fake proxy can answer them.

**XT2. The test must be able to fail, row by row.** Each row has a destination name of its own. A control run with no proxy must show a direct lookup or connection **for every row** that can make one; a silent row fails the test, because it would pass the other runs without having been tried. The rows that make none by design (`.onion`, `preconnect`, `dns-prefetch`, WebRTC, the second playlist of HLS after XP13) are listed in the script, each with its reason. The page comes from an ordinary `http:` name, not from `127.0.0.1`: from a trustworthy origin the `http:` requests are blocked as mixed content before any lookup. In the control run `HOST_FILE` maps the page's name, and no other, to the local server.

**XT3. Proxy down.** Nothing but connections to the proxy's address. The window also shows the error page's text.

**XT4. Unreadable configuration** (`socks://`, `https://`, an empty host, an unknown `network_proxy_mode`): no connection at all. In the window also a settings file that is not JSON, and one with an unknown value of `network.proxy`.

**XT5. A change while running:** an open WebSocket and a slow download under one proxy are closed when the configuration changes, and the old proxy gets nothing afterwards.

**XT6. Unit tests** in `components/net` with in-process fake proxies: what each proxy is asked (XP6), the exceptions (XP7), `.onion` (XP8), the password and `407` (XP9), WebSocket, and the browser's own requests once they exist. These run on Linux and Windows.

**XT7. No second door.** The Style check fails if `components/`, `ports/` or `preck/` gain a `TcpStream::connect`, `HttpConnector` (it looks up names and connects), `connect_async`, `TcpSocket`, `UdpSocket`, `to_socket_addrs`, `lookup_host` or `GaiResolver` outside the door and a written list of exceptions (connections to servers on this computer, tests). It is `etc/ci/check_one_door.py`; [the checks](../checks.md#style) say what it counts as each. It cannot see inside dependencies; XT1 is for them.

**On Windows:** XT1 does not run there, which has no `strace`. XP14 to XP16 are tested there by unit tests of which code path is chosen. What the computer sends is observed before a release, by [step 17 of the release checklist](../releasing.md#17-windows-a-packet-capture-shows-that-with-a-proxy-set-nothing-goes-past-it): `etc/ci/check_proxy_windows.py`, a job started by hand and no check of a pull request.

## 8. Build issues

Each is one pull request. 1 is a fault of `dev` today and needs none of the others.

| # | Title | What | Needs |
| --- | --- | --- | --- |
| 1 | Media: GStreamer fetches nothing by itself ([#569](https://github.com/Preckster/project-sisu/issues/569)) | XP13 and its test; the HLS case of `measure.py` reaches only the engine's requests | |
| 2 | Proxy: one configuration, one door, fail closed | Sections 2 and 5 (environment rows), XP1 to XP5, XP7, the password of a variable (XP9); SOCKS5 is `Refuse` until 5; unit tests | |
| 3 | Proxy: speak to an HTTP proxy correctly | The HTTP half of XP6; unit tests | 2 |
| 4 | Proxy: WebSocket through the door, and no second door | WebSocket, XT7 | 3 |
| 5 | Proxy: SOCKS5 | The SOCKS5 half of XP6 (hyper-util's `SocksV5`, names not looked up locally) | 2 |
| 6 | Proxy: the leak test | XT1, XT2, and the connections of XT3 and XT4, in `build-linux.yml` | 1, 3, 4, 5, 7 |
| 7 | Proxy: refuse what cannot go through it | XP8, XP12, XP15, XP16 | 2 |
| 8 | Proxy: certificates without fetching | XP14 | 2 |
| 9 | Proxy: change without a restart | XP10, XT5 | 4, 5 |
| 10 | Proxy: user name and password | XP9, the question for the password and the user name field | 5, 11 |
| 11 | Settings: Network | The group of [settings](ux/settings.md#51-general) with its three choices and its words; "the system's" from the environment, on Linux and Windows, with the kept behaviour of section 5; the settings file of XP3; the error page of section 6 and its text in XT3; the window's cases of XT4 | 1, 7, 8, 9, and 6 green |
| 12 | Settings: Network, the Windows settings | The Windows row of section 5 and its exceptions; "the system's" is then offered there without a variable too | 11 |

The window offers the setting (11) only when the leak test passes, so that it never promises what it does not hold. #570 (XP11) is an issue of its own and waits for none of these.

[^rfc7686]: RFC 7686, "The `.onion` Special-Use Domain Name", asks that such names are not looked up in the ordinary DNS.
