// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a private window keeps apart (`docs/design/ux/windows.md`, PV2, PV3, PV5 and PV6), one
//! row of the table of PV2 after the other. What the window keeps itself is asked of two windows
//! of one profile with no engine. What a page can find is asked with the engine, with a server on
//! the loopback address: the engine can be started once in a process, so that run is this test
//! program again, told by a variable what to do. It needs no display.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command as Process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::*;
use crate::bookmarks::store::Store as Bookmarked;
use crate::close_question::Stop;
use crate::commands::{Key, Shortcut};
use crate::data_folder;
use crate::download::Action as DownloadAction;
use crate::history::clear::{Data, Range, Request};
use crate::history::store::Store as HistoryStore;
use crate::permission::world::GUARD_MS;
use crate::permission::{Answer, Feature, Kind, Remembered};
use crate::settings::profile::change;
use crate::settings::store::Store;
use crate::tab::Visited;
use crate::zoom::store::Store as ZoomStore;

const PAGE: &str = "https://example.org/a";

fn system() -> look::System {
    look::System {
        dark: false,
        contrast: None,
    }
}

/// Puts a page of the web in the shown tab, without an engine.
fn show(app: &mut App, address: &str) {
    let tab = app.tabs.active_mut();
    tab.content = Content::Web;
    tab.address = address.to_owned();
    tab.page.url = Some(address.to_owned());
}

fn set(app: &mut App, id: &str, value: &str) {
    let profile = change(&app.context, &app.loaded.borrow().profile, id, value).after;
    app.apply_profile(&profile);
}

/// Blocks the location for the page of the shown tab, as a person does, and says what the
/// question said.
fn block_location(app: &mut App) -> Vec<String> {
    let _ = app.permissions.show(Some(PAGE));
    app.permissions.click_on_page();
    let _ = app.permissions.request(Feature::Geolocation);
    let lines = app.permissions.question().expect("a question").lines;
    app.permissions.hold_clock();
    app.permissions.release_clock(GUARD_MS);
    let _ = app.permissions.press(Answer::Block);
    app.keep_permissions();
    lines
}

#[test]
fn what_a_window_keeps_of_a_private_window_stays_apart() {
    let folder = tempfile::tempdir().expect("a folder");
    let options = Options {
        profile: Some(folder.path().to_owned()),
        ..Options::default()
    };
    let (mut ordinary, _) = App::without_engine(options, system());
    let private_window = |ordinary: &App| {
        App::window_as(
            ordinary.program.clone(),
            Options::default(),
            system(),
            WindowKind::Private,
        )
    };
    let mut private = private_window(&ordinary);
    set(&mut ordinary, "startup.open", "last_tabs");

    // History (and PV3: what is offered in an ordinary window comes from nothing private).
    let visit = vec![Visited::Visit {
        url: PAGE.to_owned(),
        title: Some("sesame".to_owned()),
    }];
    private.note_visits(visit);
    assert!(ordinary.history.history.borrow().is_empty());
    assert!(HistoryStore::new(folder.path()).open().history.is_empty());

    // The new tab page: nothing of a private window is kept or pinned.
    show(&mut private, PAGE);
    private.sites_follow_history();
    private.pin_tab(private.tabs.active_index());
    assert!(private.sites.borrow().sites().pinned().is_empty());
    assert_eq!(private.sites.borrow().revision(), 0);

    // The tabs of last time.
    show(&mut private, PAGE);
    private.remember_tabs();
    let kept = Store::new(folder.path()).last_tabs();
    assert!(kept.is_empty(), "{kept:?}");
    ordinary.open_panel("exam");
    let offered = ordinary.suggestions.as_ref().expect("a panel");
    assert!(offered.rows.is_empty(), "{:?}", offered.rows);

    // PV6: a bookmark is kept, because the person asked for it.
    let _ = private.bookmark_this_page();
    assert!(Bookmarked::new(folder.path()).open().bookmarks.count() == 1);

    // Answers to sites: they start empty, and neither kind reads the other's.
    let lines = block_location(&mut private);
    assert!(
        lines.iter().any(|line| line.contains("private window")),
        "{lines:?}"
    );
    assert_eq!(
        private.permissions.remembered(Kind::Location),
        Some(Remembered::Block)
    );
    let _ = ordinary.permissions.show(Some(PAGE));
    assert_eq!(ordinary.permissions.remembered(Kind::Location), None);
    assert!(ordinary.loaded.borrow().profile.lists.answers.is_empty());

    // A private window keeps no site that may open tabs (rule NT7); an ordinary one does, and
    // clearing the answers takes it away again (issue #2511).
    show(&mut private, PAGE);
    let _ = private.panel_press(crate::panel::Control::NewTabs);
    assert!(private.loaded.borrow().profile.lists.popups.is_empty());
    show(&mut ordinary, PAGE);
    let _ = ordinary.panel_press(crate::panel::Control::NewTabs);
    assert_eq!(ordinary.loaded.borrow().profile.lists.popups.len(), 1);

    // PV6: clearing the answers in an ordinary window clears the private ones too.
    // Issue #2797: no crash is written down while there is a private window, and clearing,
    // whatever is ticked, removes what was.
    assert!(crate::crash::quiet());
    let reports = folder.path().join(crate::crash::FOLDER);
    let report = reports.join(crate::crash::file_name(1));
    std::fs::create_dir(&reports).expect("the folder of the reports");
    std::fs::write(&report, "a crash").expect("a report");
    ordinary.carry_out_clearing(Request {
        range: Range::Everything,
        since: None,
        data: vec![Data::Answers],
    });
    assert!(!report.exists());
    assert!(ordinary.loaded.borrow().profile.lists.popups.is_empty());
    assert!(
        Store::new(folder.path())
            .open(&ordinary.context)
            .profile
            .lists
            .popups
            .is_empty()
    );
    let _ = private.permissions.show(Some(PAGE));
    assert_eq!(private.permissions.remembered(Kind::Location), None);
    let _ = block_location(&mut private);

    // Settings say that they are the same in every window.
    assert!(private.settings_facts().private);
    assert!(!ordinary.settings_facts().private);

    // "New window" from a private window opens an ordinary one (rule WN1).
    let (new, _) = private.another(WindowKind::Ordinary);
    assert_eq!(new.kind, WindowKind::Ordinary);
    drop(new);

    // A second private window does not end the session; the last one does.
    let second = private_window(&ordinary);
    drop(private);
    let mut third = private_window(&ordinary);
    let _ = third.permissions.show(Some(PAGE));
    assert_eq!(
        third.permissions.remembered(Kind::Location),
        Some(Remembered::Block)
    );
    drop(second);
    drop(third);
    let mut fresh = private_window(&ordinary);
    let _ = fresh.permissions.show(Some(PAGE));
    assert_eq!(fresh.permissions.remembered(Kind::Location), None);
}

/// A private window has no row among the tabs of the open windows, and the last ordinary
/// window keeps its tabs when it is closed while a private one stays open (rule WN8).
#[test]
fn a_private_window_has_no_part_in_the_tabs_of_last_time() {
    let folder = tempfile::tempdir().expect("a folder");
    let options = Options {
        profile: Some(folder.path().to_owned()),
        ..Options::default()
    };
    let (mut ordinary, _) = App::without_engine(options, system());
    set(&mut ordinary, "startup.open", "last_tabs");
    show(&mut ordinary, PAGE);
    ordinary.remember_tabs();
    let written = || {
        Store::new(folder.path())
            .last_tabs()
            .iter()
            .map(|window| window.addresses())
            .collect::<Vec<_>>()
    };
    assert_eq!(written(), [[PAGE]]);

    let mut private = App::window_as(
        ordinary.program.clone(),
        Options::default(),
        system(),
        WindowKind::Private,
    );
    show(&mut private, "https://example.com/private");
    private.keep_in_list();
    private.remember_tabs();
    assert_eq!(private.program.open_tabs.borrow().all().len(), 1);

    ordinary.put_tabs_away();
    drop(ordinary);
    assert_eq!(written(), [[PAGE]]);
    private.put_tabs_away();
    assert_eq!(written(), [[PAGE]]);

    // A new ordinary window that shows a page takes the place of the one that was closed.
    let (mut next, _) = private.another(WindowKind::Ordinary);
    show(&mut next, "https://example.net/next");
    next.remember_tabs();
    assert_eq!(written(), [["https://example.net/next"]]);
}

/// What a private window chose for blocking still judges what its pages send as the last
/// private window goes and after it, and a new private window starts without it (rule PV4).
#[test]
fn the_choices_for_blocking_stay_for_late_requests_until_a_new_private_window() {
    let folder = tempfile::tempdir().expect("a folder");
    let options = Options {
        profile: Some(folder.path().to_owned()),
        ..Options::default()
    };
    let (mut ordinary, _) = App::without_engine(options, system());
    ordinary.site.set_blocker(SwitchBlocker::On);
    let private_window = |ordinary: &App| {
        App::window_as(
            ordinary.program.clone(),
            Options::default(),
            system(),
            WindowKind::Private,
        )
    };
    // What the blocker of private pages asks.
    let asked = ordinary.site.shared();

    // Off in ordinary windows, and turned on again in a private one.
    let _ = ordinary.site.turn(PAGE);
    let mut private = private_window(&ordinary);
    assert!(asked.is_off_for_private(PAGE));
    let _ = private.site.turn(PAGE);
    assert!(!asked.is_off_for_private(PAGE));

    // A second private window joins the session; it does not start one.
    let second = private_window(&ordinary);
    assert!(!asked.is_off_for_private(PAGE));
    drop(private);
    drop(second);
    assert!(!asked.is_off_for_private(PAGE), "for late requests");
    assert!(asked.is_off_for(PAGE));

    let _next = private_window(&ordinary);
    assert!(
        asked.is_off_for_private(PAGE),
        "a new session has no choices"
    );
}

// ---------- with the engine ----------

const TEST: &str = "app::private_tests::what_a_page_finds_of_a_private_window_stays_apart";
const RUN: &str = "PRECK_WINDOW_PRIVATE_RUN";
/// How long one step may take.
const STEP: Duration = Duration::from_secs(60);
const LENGTH: usize = 1_000_000;

/// What the server was asked: the path, the `Cookie` header and the `Range` header.
type Asked = Arc<Mutex<Vec<(String, String, String)>>>;

const SCRIPT: &str = r#"
function motion() { return devicePixelRatio + ' ' + matchMedia('(prefers-reduced-motion: reduce)').matches; }
function database(then) {
    let fresh = false;
    const open = indexedDB.open('s', 1);
    open.onupgradeneeded = () => { fresh = true; open.result.createObjectStore('t'); };
    open.onsuccess = () => then(open.result, fresh);
}
async function write(value) {
    document.cookie = 'c=' + value + '; path=/';
    localStorage.setItem('k', value);
    await (await fetch('/cached')).text();
    if (window.caches) await (await caches.open('s')).put('/kept', new Response(value));
    if (window.indexedDB) await new Promise((done) => database((db) => {
        const work = db.transaction('t', 'readwrite');
        work.objectStore('t').put(value, 'k');
        work.oncomplete = done;
    }));
    document.title = 'set ' + motion();
}
// Asks for a file that wants a sign-in, with a name and a password or without.
function sign(user) {
    const request = new XMLHttpRequest();
    const address = '/' + location.search.slice(1) + '/auth';
    if (user) request.open('GET', address, true, user, 'word');
    else request.open('GET', address);
    request.onloadend = () => { document.title = 'auth ' + request.status; };
    request.send();
}
async function read() {
    let cached = '', stored = '';
    if (window.caches) { const found = await caches.match('/kept'); if (found) cached = await found.text(); }
    if (window.indexedDB) stored = await new Promise((done) => database((db, fresh) => {
        if (fresh) { done(''); return; }
        const get = db.transaction('t').objectStore('t').get('k');
        get.onsuccess = () => done(get.result || '');
    }));
    document.title = 'read [' + [document.cookie, localStorage.getItem('k') || '', cached, stored].join('|') + '] ' + motion();
}
"#;

/// Set when the server is to answer the requests for `/held`.
static RELEASED: AtomicBool = AtomicBool::new(false);

fn page(path: &str) -> String {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let body = if path.ends_with("/sign-in") {
        return format!(
            "<!doctype html><title>sesame</title><script>{SCRIPT}</script>\
             <body><script>sign('{query}')</script>"
        );
    } else if path.ends_with("/ask") {
        "<script>sign('')</script>"
    } else if path.ends_with("/set-ordinary") {
        "<script>write('ordinary')</script>"
    } else if path.ends_with("/set-private") {
        "<script>write('private')</script>"
    } else if path.ends_with("/read") {
        "<script>read()</script>"
    } else if path.ends_with("/leave") {
        // Sends a request that goes on when its tab is closed (`keepalive`).
        "<script>fetch('held',{keepalive:true}).catch(()=>{});document.title='sent'</script>"
    } else if path.ends_with("/copy") {
        // A page copies only after a click on it.
        "<style>body{height:100vh}</style><script>onclick=()=>navigator.clipboard\
         .writeText('from a page').then(()=>document.title='copied',\
         e=>document.title='refused '+e.name)</script>"
    } else {
        // A page with a script that the list stops.
        "<script src=\"/tracker.js\" onload=\"document.title='ran'\" \
         onerror=\"document.title='stopped'\"></script>"
    };
    format!("<!doctype html><title>sesame</title><script>{SCRIPT}</script><body>{body}")
}

fn answer(mut stream: TcpStream, asked: &Asked) {
    let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
    let mut request = String::new();
    if reader.read_line(&mut request).unwrap_or(0) == 0 {
        return;
    }
    let (mut cookie, mut range) = (String::new(), String::new());
    let mut signed_in = false;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            match name.to_ascii_lowercase().as_str() {
                "cookie" => cookie = value.trim().to_owned(),
                "range" => range = value.trim().to_owned(),
                "authorization" => signed_in = true,
                _ => {},
            }
        }
    }
    let path = request.split(' ').nth(1).unwrap_or("/").to_owned();
    asked
        .lock()
        .expect("the list")
        .push((path.clone(), cookie, range.clone()));
    if path.ends_with("/file") {
        // A file that never ends: a few bytes, and then nothing.
        let from: usize = range
            .strip_prefix("bytes=")
            .and_then(|range| range.trim_end_matches('-').parse().ok())
            .unwrap_or(0);
        let status = if from > 0 {
            format!(
                "206 Partial Content\r\nContent-Range: bytes {from}-{}/{LENGTH}",
                LENGTH - 1
            )
        } else {
            "200 OK".to_owned()
        };
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: application/octet-stream\r\n\
             Content-Disposition: attachment; filename=\"sesame.bin\"\r\n\
             Accept-Ranges: bytes\r\nETag: \"v\"\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n",
            LENGTH - from
        );
        let _ = stream.write_all(&[7; 1000]);
        let _ = stream.flush();
        std::thread::sleep(Duration::from_secs(300));
        return;
    }
    if path.ends_with("/held") {
        // Held until the test says so, and then sent on to what the list stops.
        while !RELEASED.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = write!(
            stream,
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: tracker.js?late\r\n\
             Content-Length: 0\r\nConnection: close\r\n\r\n"
        );
        return;
    }
    if path.ends_with("/auth") && !signed_in {
        let _ = write!(
            stream,
            "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"r\"\r\n\
             Cache-Control: no-store\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        return;
    }
    let (kind, cache, body) = if path.ends_with("/auth") {
        // Cached, so that a shared cache would hand it to the other kind.
        ("text/plain", "max-age=600", "signed in".to_owned())
    } else if path.ends_with("/cached") {
        ("text/plain", "max-age=600", "kept".to_owned())
    } else if path.ends_with("/tracker.js") {
        ("text/javascript", "no-store", String::new())
    } else {
        ("text/html", "no-store", page(&path))
    };
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nCache-Control: {cache}\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// Turns the window until `done`.
fn wait_for(app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !done(app) {
        assert!(
            start.elapsed() < STEP,
            "waited for {what}; the titles are {:?}",
            app.tabs
                .iter()
                .map(|tab| tab.page.title.clone())
                .collect::<Vec<_>>()
        );
        let _ = app.update(Message::Wake);
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Opens `url` in a new tab whose page is of this kind, and waits for a title that begins with
/// `begins`.
fn open(app: &mut App, kind: WindowKind, url: &str, begins: &str) -> String {
    app.engine
        .as_mut()
        .expect("an engine")
        .set_window_kind(kind);
    let _ = app.open_tab(Some(Url::parse(url).expect("an address")), true);
    let title = |app: &App| app.tabs.active().page.title.clone().unwrap_or_default();
    wait_for(app, url, |app| title(app).starts_with(begins));
    title(app)
}

/// The formats by which Windows is told to keep a copy out of the clipboard's history and the
/// cloud (rule PV2), and a clipboard manager to leave it alone: what each holds, or none where
/// it is not there.
#[cfg(target_os = "windows")]
fn marks() -> [Option<Vec<u8>>; 3] {
    [
        "CanIncludeInClipboardHistory",
        "CanUploadToCloudClipboard",
        "ExcludeClipboardContentFromMonitorProcessing",
    ]
    .map(|name| {
        let format = clipboard_win::register_format(name).expect("a format");
        clipboard_win::is_format_avail(format.get()).then(|| {
            clipboard_win::get_clipboard(clipboard_win::formats::RawData(format.get()))
                .unwrap_or_default()
        })
    })
}

/// The text that is on the system's clipboard.
#[cfg(target_os = "windows")]
fn copied() -> String {
    clipboard_win::get_clipboard_string().unwrap_or_default()
}

/// A page of a private window copies at a click, and a Copy button of the window copies: the
/// text is there to paste, with the marks. One test uses the clipboard, which is the machine's.
#[cfg(target_os = "windows")]
fn copies_are_marked(app: &mut App, page: &str) {
    let marked = |text: &str| {
        assert_eq!(copied(), text);
        let [history, cloud, monitors] = marks();
        assert_eq!(history, Some(vec![0; 4]), "{text}");
        assert_eq!(cloud, Some(vec![0; 4]), "{text}");
        assert!(monitors.is_some(), "{text}");
    };
    clipboard_win::set_clipboard_string("before").expect("written");
    assert_eq!(marks(), [None, None, None]);

    open(app, WindowKind::Private, page, "sesame");
    // The title is there before the page can be clicked, so it is clicked until it has copied.
    let start = Instant::now();
    while app.tabs.active().page.title.as_deref() != Some("copied") {
        assert!(
            start.elapsed() < STEP,
            "the page did not copy; its title is {:?}",
            app.tabs.active().page.title
        );
        for pressed in [true, false] {
            let _ = app.update(Message::Page(PageEvent::Button {
                button: iced::mouse::Button::Left,
                pressed,
                point: iced::Point::new(20.0, 20.0),
            }));
        }
        for _ in 0..20 {
            let _ = app.update(Message::Wake);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    wait_for(app, "the text", |_| copied() == "from a page");
    marked("from a page");

    let kind = std::mem::replace(&mut app.kind, WindowKind::Private);
    let _ = app.copy("from a button".to_owned());
    app.kind = kind;
    marked("from a button");

    // "Copy picture" (issue #2575): a PNG and a bitmap of its size, marked in a private window
    // alone.
    let picture = || servo::ClipboardImage::new(2, 1, &[255, 0, 0, 255, 0, 200, 0, 128]);
    for private in [true, false] {
        crate::picture_clipboard::write(private, picture());
        crate::picture_clipboard::wait();
        let [history, cloud, monitors] = marks();
        assert_eq!(history, private.then(|| vec![0; 4]));
        assert_eq!(cloud, private.then(|| vec![0; 4]));
        assert_eq!(monitors.is_some(), private);
        assert_eq!(copied(), "", "the text is gone");
        let read = arboard::Clipboard::new()
            .expect("the clipboard")
            .get_image()
            .expect("a picture");
        assert_eq!((read.width, read.height), (2, 1));
        assert_eq!(*read.bytes, [255, 0, 0, 255, 0, 200, 0, 128]);
        let bitmap: Vec<u8> = clipboard_win::get_clipboard(clipboard_win::formats::RawData(
            clipboard_win::formats::CF_DIBV5,
        ))
        .expect("a bitmap");
        assert_eq!(bitmap[4..12], [2, 0, 0, 0, 1, 0, 0, 0]);
    }
}

fn times(asked: &Asked, end: &str) -> Vec<(String, String)> {
    asked
        .lock()
        .expect("the list")
        .iter()
        .filter(|(path, _, _)| path.ends_with(end))
        .map(|(_, cookie, range)| (cookie.clone(), range.clone()))
        .collect()
}

/// Every file under `folder`, but for what the engine keeps of ordinary websites.
fn files(folder: &Path, into: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).expect("a folder").flatten() {
        let path = entry.path();
        if path
            .file_name()
            .is_some_and(|name| name == data_folder::WEBSITES)
        {
            continue;
        }
        if path.is_dir() {
            files(&path, into);
        } else {
            into.push(path);
        }
    }
}

fn key(key: Key) -> Message {
    Message::Key(Shortcut {
        ctrl: false,
        alt: false,
        shift: false,
        key,
    })
}

fn one_run() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("the port").port();
    let asked = Asked::default();
    let seen = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let asked = seen.clone();
            std::thread::spawn(move || answer(stream, &asked));
        }
    });
    // Every address of the private window has this word, so that the files can be searched.
    let private = |path: &str| format!("http://127.0.0.1:{port}/sesame/{path}");
    let ordinary = |path: &str| format!("http://127.0.0.1:{port}/{path}");

    let folder = tempfile::tempdir().expect("a folder");
    let profile = folder.path().join("profile");
    let downloads = folder.path().join("downloads");
    // A made-up lists file (`docs/design/blocker-lists.md`, section 6) with one rule,
    // `/tracker.js`.
    let lists = folder.path().join("lists.gz");
    std::fs::write(&lists, include_bytes!("private_tests_lists.gz")).expect("written");
    // The site has a zoom of its own, and the settings ask pages for less motion.
    ZoomStore::new(&profile)
        .write(&[("127.0.0.1".to_owned(), 1.5)].into())
        .expect("written");
    let zooms = |profile: &Path| ZoomStore::new(profile).open().hosts;
    let settings = settings_window::load(Some(&profile), None, &Default::default()).profile;
    let settings = change(
        &settings_window::context(),
        &settings,
        "accessibility.motion_pages",
        "on",
    )
    .after;
    Store::new(&profile).write(&settings).expect("written");

    let options = Options {
        profile: Some(profile.clone()),
        lists: Some(lists),
        downloads_folder: Some(downloads.clone()),
        address: Some(private("set-private")),
        ..Options::default()
    };
    let (mut app, _) = App::boot_as(options, WindowKind::Private);
    assert!(app.engine.is_some(), "{:?}", app.problem);
    wait_for(&mut app, "the first page", |app| {
        app.tabs
            .active()
            .page
            .title
            .as_deref()
            .is_some_and(|title| title.starts_with("set "))
    });
    // The default zoom and not the site's (rule PV2), and less motion as the settings say.
    assert_eq!(app.tabs.active().page.title.as_deref(), Some("set 1 true"));
    // The first page was private from its first request: it was not loaded as an ordinary one.
    assert_eq!(times(&asked, "/set-private").len(), 1);

    // Cookies, storage and caches: set in one kind, not found in the other, both ways round.
    let nothing = "read [|||] ";
    let found = open(&mut app, WindowKind::Ordinary, &ordinary("read"), "read ");
    assert!(found.starts_with(nothing), "{found}");
    open(
        &mut app,
        WindowKind::Ordinary,
        &ordinary("set-ordinary"),
        "set ",
    );
    let found = open(&mut app, WindowKind::Private, &private("read"), "read ");
    assert!(found.starts_with("read [c=private|private|"), "{found}");
    assert!(!found.contains("ordinary"), "{found}");
    let found = open(&mut app, WindowKind::Ordinary, &ordinary("read"), "read ");
    assert!(found.starts_with("read [c=ordinary|ordinary|"), "{found}");
    assert!(!found.contains("private"), "{found}");
    // The HTTP cache: each kind asked the server for the file once.
    assert_eq!(times(&asked, "/cached").len(), 2);

    // The list of the blocker: a private page is blocked too, and nothing is counted.
    open(
        &mut app,
        WindowKind::Private,
        &private("blocked"),
        "stopped",
    );
    assert_eq!(app.blocked_days.borrow().total(blocked_days::today()), 0);
    assert!(times(&asked, "/tracker.js").is_empty());
    // The switch turned off for the site in the private window (rule SW6).
    assert!(app.site.turn(&private("blocked")));
    open(&mut app, WindowKind::Private, &private("blocked"), "ran");
    // An ordinary page of the same site is blocked as before.
    open(
        &mut app,
        WindowKind::Ordinary,
        &ordinary("blocked"),
        "stopped",
    );
    // Only the private page asked for the script. The count is not one: the engine may ask ahead
    // of the parser as well.
    let requests = times(&asked, "/tracker.js");
    assert!(!requests.is_empty());
    assert!(
        requests.iter().all(|(cookie, _)| cookie == "c=private"),
        "{requests:?}"
    );

    // A request that arrives after its private tab is closed is judged with what private windows
    // chose: blocking is off for the site there, and on in ordinary windows.
    open(&mut app, WindowKind::Private, &private("leave"), "sent");
    wait_for(&mut app, "the request to hold", |_| {
        !times(&asked, "/held").is_empty()
    });
    let leaving = app
        .tabs
        .iter()
        .position(|tab| tab.page.title.as_deref() == Some("sent"))
        .expect("the tab");
    let _ = app.close_tab(leaving);
    RELEASED.store(true, Ordering::SeqCst);
    wait_for(&mut app, "the late request", |_| {
        !times(&asked, "/tracker.js?late").is_empty()
    });

    // Sign-ins to a site: what one kind signed in with is not the other's, both ways. A page
    // that names nobody is refused.
    for (from, to, user) in [
        (WindowKind::Private, WindowKind::Ordinary, "private"),
        (WindowKind::Ordinary, WindowKind::Private, "ordinary"),
    ] {
        let found = open(
            &mut app,
            from,
            &ordinary(&format!("sign-in?{user}")),
            "auth ",
        );
        assert_eq!(found, "auth 200", "{user} signs in");
        let found = open(&mut app, to, &ordinary(&format!("ask?{user}")), "auth ");
        assert_eq!(found, "auth 401", "{user}, asked from the other kind");
    }

    // What is copied in a private window is marked, by a page or by a button of the window.
    // Without a display there is no clipboard on Linux, so this is asked on Windows.
    #[cfg(target_os = "windows")]
    copies_are_marked(&mut app, &private("copy"));

    // Zoom set in a private window is not written.
    open(&mut app, WindowKind::Private, &private("read"), "read ");
    let before = zooms(&profile);
    let _ = app.run_zoom_command(crate::commands::Command::ZoomIn);
    assert_eq!(app.zoom_percent(), Some(110));
    assert_eq!(zooms(&profile), before);

    // Downloads: the row is the private window's, and is asked for with its cookies.
    let engine = app.engine.as_mut().expect("an engine");
    engine.set_window_kind(WindowKind::Private);
    let _ = app.open_tab(
        Some(Url::parse(&private("file")).expect("an address")),
        true,
    );
    wait_for(&mut app, "the download", |app| {
        app.downloads
            .borrow()
            .list_of(WindowKind::Private)
            .all()
            .any(|row| row.received > 0)
    });
    assert!(app.downloads.borrow().list.is_empty());
    let id = app
        .downloads
        .borrow()
        .list_of(WindowKind::Private)
        .all()
        .next()
        .expect("a row")
        .id;
    let press = |app: &mut App, action| {
        let engine = app.engine.as_ref().expect("an engine");
        app.downloads.borrow_mut().press(engine, id, action);
    };
    press(&mut app, DownloadAction::Pause);
    wait_for(&mut app, "the pause", |app| {
        !app.downloads.borrow().is_busy()
    });
    press(&mut app, DownloadAction::Resume);
    let start = Instant::now();
    while times(&asked, "/file").len() < 2 {
        assert!(start.elapsed() < STEP, "the file was not asked for again");
        let _ = app.update(Message::Wake);
        std::thread::sleep(Duration::from_millis(10));
    }
    let requests = times(&asked, "/file");
    let (cookie, range) = requests.last().expect("the resumed request");
    assert_eq!(cookie, "c=private");
    assert!(range.starts_with("bytes="), "{range}");

    // Closing the last private window while it arrives asks first (rule PV5). The question has
    // the keyboard, also when a field had it: nothing typed gets past it.
    let _ = app.set_focus(Focus::Address);
    // An address is typed and not yet gone to.
    let typed = private("not-yet");
    let _ = app.update(Message::AddressEdited(typed.clone()));
    assert!(
        app.request_close().units() > 0,
        "the field keeps the keyboard"
    );
    let _ = app.update(Message::AddressEdited("elsewhere".to_owned()));
    let _ = app.update(Message::Command(crate::commands::Command::GoToAddress));
    assert_eq!(app.tabs.active().address, typed);
    assert!(
        app.tabs.active().address_edited,
        "Enter went to the address"
    );
    assert_eq!(app.close_question, Some(Stop::Keep));
    let _ = app.update(key(Key::Enter));
    assert_eq!(app.close_question, None);
    assert_eq!(app.focus, Focus::Address);
    let _ = app.run(crate::commands::Command::CloseWindow);
    assert_eq!(app.close_question, Some(Stop::Keep));
    let tree = access::build(&app.access_state(), &Layout::default());
    assert_eq!(tree.focus, access::CLOSE_KEEP);
    let _ = app.update(key(Key::Enter));
    assert_eq!(app.close_question, None);
    assert!(app.downloads.borrow().has_private_running());
    let _ = app.request_close();
    let _ = app.update(key(Key::Tab));
    assert_eq!(app.close_question, Some(Stop::Cancel));
    let _ = app.update(key(Key::Enter));
    let manager = app.downloads.clone();
    // A private tab is closed, then its window: no address of a private page is left.
    let engine = app.engine.as_ref().expect("an engine");
    let closed = engine.closed_pages();
    let _ = app.close_tab(0);
    assert!(closed.borrow().private_tabs() > 0);
    drop(app);
    assert_eq!(closed.borrow().private_tabs(), 0);

    // Gone with the window: the rows, the `.part` file, and every word of what it visited.
    assert!(manager.borrow().list_of(WindowKind::Private).is_empty());
    let left: Vec<_> = std::fs::read_dir(&downloads)
        .expect("the folder")
        .flatten()
        .map(|entry| entry.file_name())
        .collect();
    assert!(left.is_empty(), "{left:?}");
    let mut kept = Vec::new();
    files(&profile, &mut kept);
    assert!(!kept.is_empty());
    for file in kept {
        let bytes = std::fs::read(&file).expect("read");
        assert!(
            !bytes.windows(6).any(|word| word == b"sesame"),
            "{} holds what the private window visited",
            file.display()
        );
    }
}

#[test]
fn what_a_page_finds_of_a_private_window_stays_apart() {
    if std::env::var_os(RUN).is_some() {
        one_run();
        return;
    }
    let status = Process::new(std::env::current_exe().expect("this program"))
        .args(["--exact", TEST, "--nocapture"])
        .env(RUN, "1")
        .status()
        .expect("started");
    assert!(status.success(), "the run failed");
}
