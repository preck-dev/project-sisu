// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page test of the menu of the right mouse button and of a page's file field (issue #2492,
//! `docs/design/ux/page-menu.md`), and of its colour field (issue #2684): pages of a server of its own on the loopback address are
//! pressed, as the window presses them, and what they ask the window for is answered as the
//! window answers it. It needs no display. With `PRECK_SHELL_TEST_MULTIPROCESS` set it runs
//! with the pages in content processes.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/processes.rs"]
mod processes;

use dpi::PhysicalSize;
use preck_shell::download::{Action, State};
use preck_shell::download_manager::Manager;
use preck_shell::engine::{Engine, MenuAsk, PICTURE_WAIT, PageButton};
use preck_shell::file_request::FileRequest;
use preck_shell::page_message::{Kind, colour_of};
use preck_shell::window_kind::WindowKind;
use servo::{Code, ContextMenuAction, Key, KeyState, KeyboardEvent, Location, Modifiers, NamedKey};
use url::Url;

/// How often the file of [`save_waits_when_asked`] was asked for.
static WANTED: AtomicUsize = AtomicUsize::new(0);

fn serve(listener: TcpListener) {
    for stream in listener.incoming().flatten() {
        thread::spawn(move || answer(stream));
    }
}

fn answer(mut stream: TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let target = request_line.split_whitespace().nth(1).unwrap_or("/");
    let path = target.split('?').next().unwrap_or("/").to_owned();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
    }
    if path == "/wanted" {
        WANTED.fetch_add(1, Ordering::SeqCst);
    }
    if path == "/dot.gif" || path == "/wanted" {
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: image/gif\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n",
            GIF.len()
        );
        let _ = stream.write_all(GIF);
        return;
    }
    let port = stream.local_addr().expect("an address").port();
    // What the chosen files hold, as the title.
    let read = "document.querySelector('input').onchange = async e => {\
                const all = [];\
                for (const file of e.target.files) {\
                all.push(file.name + '=' + await file.text()); }\
                document.title = 'got ' + all.sort().join(','); };";
    let body = match path.as_str() {
        "/link" => page("link", "<a href='/child'>go</a>", ""),
        "/keeps" => page(
            "keeps",
            "<a href='/child'>go</a>",
            "oncontextmenu = e => { e.preventDefault(); document.title = 'asked'; };",
        ),
        "/field" => page("field", "<input value='words'>", ""),
        "/file" => page("file", "<input type=file accept='.txt,image/png'>", read),
        "/files" => page("files", "<input type=file multiple>", read),
        "/folder" => page("folder", "<input type=file webkitdirectory>", read),
        "/itself" => page(
            "itself",
            "<input type=file>",
            "document.querySelector('input').click(); document.title = 'tried';",
        ),
        "/child" => page("child", "", ""),
        // A frame with a file field, of another site and of the page's own.
        "/around" => framing_page(&format!("http://localhost:{port}/inside")),
        "/own" => framing_page("/inside"),
        "/inside" => inside_page(),
        // A frame of another site whose page is slow to let its menu come.
        "/beside" => beside_page(&format!("http://localhost:{port}/slow")),
        "/slow" => slow_page(),
        // A page that is slow to let its menu come, and counts the presses it was asked for.
        "/twice" => page(
            "twice",
            "words",
            "let asked = 0; oncontextmenu = () => { const until = Date.now() + 500; \
             while (Date.now() < until) {} document.title = String(++asked); };",
        ),
        "/chooses" => page(
            "chooses",
            "<select style='position:fixed;inset:0;width:100%;height:100%'>\
             <option>one</option><option>two</option></select><input type=file style='display:none'>",
            "document.querySelector('select').onchange = () =>\
             document.querySelector('input').click();",
        ),
        "/both" => page(
            "both",
            "<a href='#'>go</a><input type=file style='display:none'>",
            "document.querySelector('a').onclick = e => { e.preventDefault(); \
             document.querySelector('input').click(); window.open('/child'); \
             document.title = 'asked'; };",
        ),
        // A tab that the page's script asks for well after the click's file dialog.
        "/after" => page(
            "after",
            "<input type=file>",
            "document.querySelector('input').onclick = () => setTimeout(() => { \
             window.open('/child'); document.title = 'asked'; }, 2000);",
        ),
        "/colour" => page(
            "colour",
            "<input type=color value='#336699'>",
            "const field = document.querySelector('input'); let heard = '';\
             for (const type of ['input', 'change']) field.addEventListener(type, () => {\
             heard += type + ' ' + field.value + ' '; document.title = heard.trim(); });",
        ),
        "/colour-around" => framing_page(&format!("http://localhost:{port}/colour-inside"))
            .replace(
                "type=file multiple hidden",
                "type=color value='#020202' hidden",
            ),
        // The same, but the page around asks for nothing after the frame has tried.
        "/colour-alone" => framing_page(&format!("http://localhost:{port}/colour-inside"))
            .replace(" || e.data === 'tried'", ""),
        "/colour-inside" => inside_page()
            .replace("<input type=file ", "<input type=color value='#010101' ")
            .replace("say('got ' + await field.files[0].text())", "say('got')"),
        "/kinds" => page("kinds", "<input type=file accept='image/*,.pdf'>", ""),
        "/any" => page("any", "<input type=file accept='*/*'>", ""),
        // Where the event of a menu from the keyboard says it is, on a scrolled page.
        "/scrolled" => page(
            "scrolled",
            "<div style='height:3000px'></div><input>",
            "scrollTo(0, 500); oncontextmenu = e => { e.preventDefault(); \
             document.title = (e.pageY - e.clientY) + ' ' + (e.clientY < innerHeight + 50); };",
        ),
        "/picture" => picture_page("/dot.gif"),
        // Busy for longer than the window waits, shortly after the menu is asked for.
        "/busy" => {
            // A title of its own, so that `show` waits for this page.
            picture_page("/dot.gif").replace("<title>picture<", "<title>busy<") +
                "<script>oncontextmenu = () => setTimeout(() => { \
                 const end = Date.now() + 9000; while (Date.now() < end); \
                 document.title = 'free'; }, 200);</script>"
        },
        "/inline" => picture_page(&data_gif()),
        _ => String::new(),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// A picture of one pixel.
const GIF: &[u8] =
    b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";

/// The same picture as a `data:` address.
fn data_gif() -> String {
    let bytes: String = GIF.iter().map(|byte| format!("%{byte:02X}")).collect();
    format!("data:image/gif,{bytes}")
}

/// A page whose title is `picture` and that is filled by one picture.
fn picture_page(address: &str) -> String {
    format!(
        "<!doctype html><title>picture</title>\
         <img src='{address}' style='position:fixed;inset:0;width:100%;height:100%'>"
    )
}

/// A page with the frame `source` in its left half and a button of its own in the right half,
/// which tells the frame to click its file field. The page's own field takes several files, so
/// that its request is told from the frame's.
fn framing_page(source: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=utf-8><title>framing</title><style>\
         iframe, button {{ position: fixed; top: 0; width: 50%; height: 100% }}\
         iframe {{ left: 0; border: 0 }} button {{ right: 0 }}</style></head><body>\
         <iframe src='{source}'></iframe><button>go</button><input type=file multiple hidden>\
         <script>const frame = document.querySelector('iframe').contentWindow;\
         const own = document.querySelector('input');\
         document.querySelector('button').onclick = () => frame.postMessage('try', '*');\
         onmessage = e => {{ if (e.data === 'up' || e.data === 'tried') own.click();\
         if (e.data !== 'up') document.title = e.data; }};</script></body></html>"
    )
}

/// The page in the frame, in three rows: a button that only takes the press, one after which the
/// page around clicks its field, and the frame's own file field.
fn inside_page() -> String {
    "<!doctype html><html><head><meta charset=utf-8><style>\
     button, input { position: fixed; left: 0; width: 100%; height: 33% }\
     input::file-selector-button { width: 100%; height: 100% }</style></head><body>\
     <button id=hold style='top:0'>hold</button><button id=up style='top:33%'>up</button>\
     <input type=file style='top:66%'><script>\
     const field = document.querySelector('input');\
     const say = word => parent.postMessage(word, '*');\
     document.querySelector('#hold').onclick = () => say('held');\
     document.querySelector('#up').onclick = () => say('up');\
     onmessage = () => { field.click(); say('tried'); };\
     field.onchange = async () => say('got ' + await field.files[0].text());\
     onload = () => say('ready');</script></body></html>"
        .to_owned()
}

/// A page with the frame `source` in its left half and a button of its own in the right half.
fn beside_page(source: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=utf-8><title>beside</title><style>\
         iframe, button {{ position: fixed; top: 0; width: 50%; height: 100% }}\
         iframe {{ left: 0; border: 0 }} button {{ right: 0 }}</style></head><body>\
         <iframe src='{source}'></iframe><button>go</button>\
         <script>document.querySelector('button').onclick = () => document.title = 'pressed';\
         onmessage = e => document.title = e.data;</script></body></html>"
    )
}

/// The page in that frame: words whose menu comes two seconds after it was asked for, which
/// it tells the page around first, and again when the menu is on its way. Not a field: one
/// that loses the keyboard takes its menu away again by itself.
fn slow_page() -> String {
    "<!doctype html><html><head><meta charset=utf-8></head><body>words<script>\
     const say = word => parent.postMessage(word, '*');\
     oncontextmenu = () => { say('asked'); const until = Date.now() + 2000;\
     while (Date.now() < until) {} setTimeout(() => say('done'), 0); };\
     onload = () => say('ready');</script></body></html>"
        .to_owned()
}

/// A page whose one control fills the whole of it, so that a press anywhere is on it.
fn page(title: &str, body: &str, script: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=utf-8><title>{title}</title><style>\
         a, input {{ position: fixed; inset: 0; width: 100%; height: 100%; display: block }}\
         input::file-selector-button {{ width: 100%; height: 100% }}\
         </style></head><body>{body}<script>{script}</script></body></html>"
    )
}

fn work(engine: &Engine, time: Duration) {
    let started = Instant::now();
    while started.elapsed() < time {
        engine.spin();
        engine.take_frame();
        thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for<T>(engine: &Engine, what: &str, mut found: impl FnMut(&Engine) -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        work(engine, Duration::from_millis(20));
        if let Some(found) = found(engine) {
            return found;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "waiting for {what}; the page's title is {:?}",
            engine.page().title
        );
    }
}

fn titled(engine: &Engine, expected: &str) {
    wait_for(engine, expected, |engine| {
        (engine.page().title.as_deref() == Some(expected)).then_some(())
    });
}

fn show(engine: &Engine, url: Url, expected: &str) {
    // `load` only sends a message: the page before, which may have the same title, is still
    // there until the count of finished loads has changed.
    let loads = engine.page().loads;
    engine.load(url);
    wait_for(engine, expected, |engine| {
        let page = engine.page();
        (page.loads != loads && page.title.as_deref() == Some(expected) && page.loaded)
            .then_some(())
    });
    work(engine, Duration::from_secs(1));
}

/// A press and a release as the window passes them on.
fn press(engine: &Engine, button: PageButton) {
    press_at(engine, button, 100.0, 100.0);
}

fn press_at(engine: &Engine, button: PageButton, x: f32, y: f32) {
    let input = engine.mouse_button(true, button, x, y);
    engine.give_leave(input, false);
    engine.mouse_button(false, button, x, y);
}

fn menu(engine: &Engine) -> MenuAsk {
    wait_for(engine, "the menu", Engine::menu_ask)
}

fn no_menu(engine: &Engine) {
    work(engine, Duration::from_secs(2));
    assert!(engine.menu_ask().is_none(), "no menu");
}

fn key(engine: &Engine, key: NamedKey, code: Code, modifiers: Modifiers, state: KeyState) {
    let input = engine.key(KeyboardEvent::new_without_event(
        state,
        Key::Named(key),
        code,
        Location::Standard,
        modifiers,
        false,
        false,
    ));
    if state == KeyState::Down {
        engine.give_leave(input, false);
    }
}

fn file_request(engine: &Engine) -> FileRequest {
    wait_for(engine, "the file request", Engine::take_file_request)
}

/// Lets the engine and the downloads work until the row `id` has ended, and answers its file.
fn saved(engine: &Engine, manager: &mut Manager, id: u64) -> (String, Vec<u8>) {
    wait_for(engine, "the saved file", |_| {
        manager.tick();
        let row = manager.get(id).expect("the row");
        assert!(!row.is_failed(), "{:?}", row.state);
        (row.state == State::Finished).then(|| {
            (
                row.name.clone(),
                std::fs::read(row.path()).expect("the file"),
            )
        })
    })
}

/// "Save picture" and "Save page", with what the window gives the download list for them: from
/// an ordinary page, and from a private one into the private list alone.
fn save_picture_and_page(engine: &Engine, address: &impl Fn(&str) -> Url) {
    let profile = tempfile::tempdir().expect("a profile");
    let downloads = tempfile::tempdir().expect("a folder");
    let mut manager = Manager::new(
        Some(profile.path()),
        Some(downloads.path().to_owned()),
        false,
        Arc::new(|| {}),
    );

    show(engine, address("picture"), "picture");
    press(engine, PageButton::Right);
    let asked = menu(engine);
    engine.dismiss_menu(asked.number);
    let picture = asked.facts.picture.expect("the picture's address");
    let page = asked.facts.page.expect("the page's address");
    let id = manager.save(engine, &picture, Some(&page), None, None);
    assert_eq!(
        saved(engine, &mut manager, id),
        ("dot.gif".to_owned(), GIF.to_vec())
    );
    let id = manager.save(engine, &page, Some(&page), Some("html"), None);
    let (name, bytes) = saved(engine, &mut manager, id);
    assert_eq!(name, "picture.html");
    assert_eq!(bytes, picture_page("/dot.gif").into_bytes());

    // A `data:` picture: the file has an ending, and the list does not hold the picture.
    show(engine, address("inline"), "picture");
    press(engine, PageButton::Right);
    let asked = menu(engine);
    engine.dismiss_menu(asked.number);
    let picture = asked.facts.picture.expect("the picture's address");
    let id = manager.save(engine, &picture, asked.facts.page.as_ref(), None, None);
    assert_eq!(
        saved(engine, &mut manager, id),
        ("download.gif".to_owned(), GIF.to_vec())
    );
    assert_eq!(manager.get(id).expect("the row").url, "data:image/gif");
    let kept = std::fs::read_to_string(profile.path().join("downloads.json")).expect("the list");
    assert!(!kept.contains("%47%49%46"), "{kept}");

    let private = engine
        .another_window(
            PhysicalSize::new(800, 600),
            1.0,
            address("picture"),
            WindowKind::Private,
        )
        .expect("a private window");
    titled(&private, "picture");
    work(&private, Duration::from_secs(1));
    press(&private, PageButton::Right);
    let asked = menu(&private);
    private.dismiss_menu(asked.number);
    let session = private.shown_private_session();
    assert!(session.is_some(), "a private session");
    let ordinary = manager.list_of(WindowKind::Ordinary).all().count();
    let picture = asked.facts.picture.expect("the picture's address");
    let id = manager.save(&private, &picture, asked.facts.page.as_ref(), None, session);
    assert_eq!(saved(&private, &mut manager, id).1, GIF);
    assert_eq!(manager.list_of(WindowKind::Private).all().count(), 1);
    assert_eq!(
        manager.list_of(WindowKind::Ordinary).all().count(),
        ordinary
    );
}

/// A press counts for the frame it was made in, the frames around it and the frames of the
/// same origin below it (issue #2582, rule FF1): not for a frame of another site in the page.
fn a_press_counts_for_the_frames_that_it_reaches(
    engine: &Engine,
    address: &impl Fn(&str) -> Url,
    one: &std::path::Path,
) {
    let left = PageButton::Left;

    // The frame's own field, in a frame of another site.
    let request = |what| wait_for(engine, what, Engine::take_file_request);
    show(engine, address("around"), "ready");
    press_at(engine, left, 100.0, 500.0);
    let asked = request("the field of the frame of another site");
    assert!(!asked.multiple, "the frame's");
    engine.answer_files(asked.number, Some(vec![one.to_owned()]));
    titled(engine, "got 1");

    // A press in a frame, and the page around it asks. The frame is of the page's own site:
    // the engine gives a page no activation for a press in a frame of another one.
    show(engine, address("own"), "ready");
    press_at(engine, left, 100.0, 300.0);
    let asked = request("the field of the page around");
    assert!(asked.multiple, "the page around");
    engine.answer_files(asked.number, None);

    // The frame of another site has an activation of its own from a press in it. A press on
    // the page around it is not for the frame: its request is refused, and leaves the press
    // to the page, whose request comes after.
    show(engine, address("around"), "ready");
    press_at(engine, left, 100.0, 100.0);
    titled(engine, "held");
    press_at(engine, left, 600.0, 100.0);
    titled(engine, "tried");
    let asked = request("the page's field after the frame of another site");
    assert!(asked.multiple, "a frame of another site used the press");
    engine.answer_files(asked.number, None);

    // A frame of the same origin below the page that was pressed.
    show(engine, address("own"), "ready");
    press_at(engine, left, 600.0, 100.0);
    titled(engine, "tried");
    let asked = request("the field of the frame of the same origin");
    assert!(!asked.multiple, "the frame of the same origin");
    engine.answer_files(asked.number, None);

    // A choice in a list of the window is an act on the page that holds the list.
    show(engine, address("chooses"), "chooses");
    press(engine, left);
    let list = wait_for(engine, "the list", Engine::select_number);
    engine.answer_select(list, Some(vec![1]), false);
    let asked = request("the field that the choice in the list clicks");
    engine.answer_files(asked.number, None);
}

/// The number and the current colour of what a colour field asks for: of the system's dialog on
/// Windows, of the window's own box elsewhere.
fn colour_request(engine: &Engine) -> (u64, [u8; 3]) {
    wait_for(engine, "the colour request", |engine| {
        if cfg!(windows) {
            engine.take_colour_request()
        } else {
            let shown = engine.page_message()?;
            assert_eq!(shown.kind, Kind::Colour);
            Some((shown.number, colour_of(&shown.value).expect("a colour")))
        }
    })
}

/// A colour field opens its dialog for the frame that the press reaches, and the page hears of a
/// colour that was chosen and of nothing else.
fn a_colour_field_asks_the_window(engine: &mut Engine, address: &impl Fn(&str) -> Url) {
    show(engine, address("colour"), "colour");
    press(engine, PageButton::Left);
    let (asked, current) = colour_request(engine);
    assert_eq!(current, [0x33, 0x66, 0x99]);
    // As in the real window: the window's box takes the keyboard from the page, the system's
    // dialog takes the focus from the window, and the field gets `blur`. The request stays.
    engine.set_has_keyboard(false);
    engine.set_window_focused(false);
    work(engine, Duration::from_secs(1));
    assert!(
        engine.answer_colour(asked, Some([255, 0, 0])),
        "the request went with the field's focus"
    );
    titled(engine, "input #ff0000 change #ff0000");
    engine.set_has_keyboard(true);
    engine.set_window_focused(true);
    assert!(!engine.answer_colour(asked, None), "answered once");

    // Closed with nothing chosen: nothing. The next choice shows that nothing came between.
    press(engine, PageButton::Left);
    let (asked, current) = colour_request(engine);
    assert_eq!(current, [255, 0, 0]);
    engine.answer_colour(asked, None);
    work(engine, Duration::from_secs(1));
    press(engine, PageButton::Left);
    let (asked, _) = colour_request(engine);
    engine.answer_colour(asked, Some([0, 0, 255]));
    titled(
        engine,
        "input #ff0000 change #ff0000 input #0000ff change #0000ff",
    );

    // The frames that a press reaches are those of a file field.
    show(engine, address("colour-around"), "ready");
    press_at(engine, PageButton::Left, 100.0, 500.0);
    let (asked, current) = colour_request(engine);
    assert_eq!(current, [1, 1, 1], "the frame's");
    engine.answer_colour(asked, None);
    work(engine, Duration::from_secs(1));
    press_at(engine, PageButton::Left, 100.0, 100.0);
    titled(engine, "held");
    press_at(engine, PageButton::Left, 600.0, 100.0);
    titled(engine, "tried");
    let (asked, current) = colour_request(engine);
    assert_eq!(current, [2, 2, 2], "a frame of another site used the press");
    engine.answer_colour(asked, None);

    // A press on the page around is none for the frame: its request alone opens nothing. The
    // page around asks for nothing here, so no later request of its own can cover the frame's.
    show(engine, address("colour-alone"), "ready");
    press_at(engine, PageButton::Left, 100.0, 100.0);
    titled(engine, "held");
    press_at(engine, PageButton::Left, 600.0, 100.0);
    titled(engine, "tried");
    work(engine, Duration::from_secs(2));
    if cfg!(windows) {
        assert!(
            engine.take_colour_request().is_none(),
            "no press reaches it"
        );
    } else {
        assert!(engine.page_message().is_none(), "no press reaches it");
    }

    // A request that waits when the tab is left is gone on the way back.
    show(engine, address("colour"), "colour");
    press(engine, PageButton::Left);
    let (asked, _) = colour_request(engine);
    // The system's dialog, once open, stays; only the window's own box goes.
    if !cfg!(windows) {
        let other = engine.open_tab(address("colour"));
        engine.select_tab(other);
        assert!(!engine.answer_colour(asked, None), "it waited behind");
        engine.select_tab(0);
        assert!(engine.page_message().is_none(), "it came back");
        engine.close_tab(other, 0);
    }
}

/// A press is one file dialog or one tab, not both (rule FF1): here one click asks for both.
/// Which of the two requests reaches the window first is not fixed.
fn a_press_is_a_dialog_or_a_tab(engine: &Engine, address: &impl Fn(&str) -> Url) {
    show(engine, address("both"), "both");
    press(engine, PageButton::Left);
    titled(engine, "asked");
    work(engine, Duration::from_secs(2));
    let dialog = engine.take_file_request();
    let tabs = engine.take_new_tabs().len();
    assert_eq!(
        usize::from(dialog.is_some()) + tabs,
        1,
        "a dialog: {}, tabs: {tabs}",
        dialog.is_some()
    );
    if let Some(asked) = dialog {
        engine.answer_files(asked.number, None);
    }
}

/// A file dialog uses the click up: a script's `window.open` after it gets no tab on a site
/// that may not open them by itself (rule FF1).
fn no_tab_after_the_dialog_of_a_click(engine: &Engine, address: &impl Fn(&str) -> Url) {
    show(engine, address("after"), "after");
    press(engine, PageButton::Left);
    let asked = file_request(engine);
    titled(engine, "asked");
    work(engine, Duration::from_secs(2));
    assert_eq!(engine.take_new_tabs().len(), 0, "the dialog had the click");
    engine.answer_files(asked.number, None);
}

/// The menu is only for a frame that the press reaches (issue #2613, rule PG3): a frame of
/// another site whose menu comes after a press on the page around it does not get it.
fn a_menu_is_for_the_frames_that_the_press_reaches(
    engine: &Engine,
    address: &impl Fn(&str) -> Url,
) {
    // The frame that was pressed, and the same frame for the keyboard, which it has.
    show(engine, address("beside"), "ready");
    press_at(engine, PageButton::Right, 100.0, 100.0);
    let asked = menu(engine);
    engine.dismiss_menu(asked.number);
    titled(engine, "done");
    // The frame says `asked` again: it is the one that has the keyboard.
    let pressed_keys = |state| {
        key(
            engine,
            NamedKey::ContextMenu,
            Code::ContextMenu,
            Modifiers::empty(),
            state,
        );
    };
    pressed_keys(KeyState::Down);
    pressed_keys(KeyState::Up);
    titled(engine, "asked");
    let asked = menu(engine);
    engine.dismiss_menu(asked.number);

    // The frame asks, and the person presses the page around before its menu has come.
    show(engine, address("beside"), "ready");
    press_at(engine, PageButton::Right, 100.0, 100.0);
    titled(engine, "asked");
    press_at(engine, PageButton::Left, 600.0, 100.0);
    titled(engine, "pressed");
    titled(engine, "done");
    work(engine, Duration::from_secs(2));
    assert!(
        engine.menu_ask().is_none(),
        "a frame of another site used the press"
    );
}

/// Two presses of the right button before the page has handled the first: the page takes the
/// first menu away for the second, which is there then (rule PG3).
fn the_second_of_two_quick_presses_has_the_menu(engine: &Engine, address: &impl Fn(&str) -> Url) {
    show(engine, address("twice"), "twice");
    press(engine, PageButton::Right);
    press(engine, PageButton::Right);
    titled(engine, "2");
    work(engine, Duration::from_secs(1));
    let asked = engine.menu_ask().expect("the menu of the second press");
    engine.dismiss_menu(asked.number);
}

/// A new document while the dialog is open: what is chosen there is for nobody, whichever
/// page of whichever site is on screen by then.
fn a_new_document_ends_the_file_request(
    engine: &Engine,
    address: &impl Fn(&str) -> Url,
    one: &std::path::Path,
) {
    show(engine, address("file"), "file");
    press(engine, PageButton::Left);
    let asked = file_request(engine);
    let mut other_host = address("child");
    other_host.set_host(Some("localhost")).expect("a host");
    show(engine, other_host, "child");
    assert!(
        !engine.answer_files(asked.number, Some(vec![one.to_owned()])),
        "the request outlived its page"
    );
}

/// With "Ask where to save each file" on, the menu's Save waits in the list, and nothing is
/// asked of the server before the person's "Save" there (rule DL3).
fn save_waits_when_asked(engine: &Engine, address: &impl Fn(&str) -> Url) {
    let downloads = tempfile::tempdir().expect("a folder");
    let mut manager = Manager::new(
        None,
        Some(downloads.path().to_owned()),
        true,
        Arc::new(|| {}),
    );
    show(engine, address("picture"), "picture");
    let id = manager.save(engine, &address("wanted"), None, None, None);
    assert_eq!(manager.get(id).expect("the row").state, State::Waiting);
    work(engine, Duration::from_secs(2));
    manager.tick();
    assert_eq!(WANTED.load(Ordering::SeqCst), 0, "asked before \"Save\"");
    manager.press(engine, id, Action::Save);
    assert_eq!(saved(engine, &mut manager, id).1, GIF);
    assert_eq!(WANTED.load(Ordering::SeqCst), 1);
}

/// A page that is busy for too long gives no picture to copy, and the window is told so once
/// (issue #2619).
fn a_busy_page_gives_no_picture(engine: &Engine, address: &impl Fn(&str) -> Url) {
    show(engine, address("busy"), "busy");
    press(engine, PageButton::Right);
    let asked = menu(engine);
    assert!(asked.facts.can_copy_picture);
    // The page is busy by now, so it hears of the choice only afterwards.
    work(engine, Duration::from_secs(1));
    engine.menu_act(asked.number, ContextMenuAction::CopyImage);
    assert!(!engine.take_picture_not_copied(), "too early");
    work(engine, PICTURE_WAIT);
    assert!(engine.take_picture_not_copied());
    assert!(!engine.take_picture_not_copied(), "said twice");
    titled(engine, "free");
}

/// What the file field asks for: the kinds, one dialog for a double press, and none for a page
/// that is not on screen.
fn file_requests_and_tabs(
    engine: &mut Engine,
    address: &impl Fn(&str) -> Url,
    one: &std::path::Path,
) {
    // The engine's own endings for the kinds.
    show(engine, address("kinds"), "kinds");
    press(engine, PageButton::Left);
    let asked = file_request(engine);
    for kind in ["png", "jpg", "pdf"] {
        assert!(
            asked.kinds.iter().any(|named| named == kind),
            "{kind}: {:?}",
            asked.kinds
        );
    }
    engine.answer_files(asked.number, None);
    show(engine, address("any"), "any");
    press(engine, PageButton::Left);
    let asked = file_request(engine);
    assert!(asked.kinds.is_empty(), "no filter: {:?}", asked.kinds);
    engine.answer_files(asked.number, None);

    // A second press while the dialog is opening: the choice is still the first one's.
    show(engine, address("file"), "file");
    press(engine, PageButton::Left);
    let asked = file_request(engine);
    press(engine, PageButton::Left);
    work(engine, Duration::from_secs(2));
    assert!(engine.take_file_request().is_none());
    engine.answer_files(asked.number, Some(vec![one.to_owned()]));
    titled(engine, "got one.txt=1");

    let other = engine.open_tab(address("child"));
    // A request that waits when the tab is left is not opened on the way back.
    show(engine, address("file"), "file");
    press(engine, PageButton::Left);
    work(engine, Duration::from_secs(2));
    engine.select_tab(other);
    engine.select_tab(0);
    assert!(engine.take_file_request().is_none(), "it waited");
    // Nor one that arrives while the tab is behind.
    work(engine, Duration::from_secs(2));
    press(engine, PageButton::Left);
    engine.select_tab(other);
    work(engine, Duration::from_secs(2));
    engine.select_tab(0);
    assert!(engine.take_file_request().is_none(), "it came behind");
    // A dialog that is open keeps its request. The page is drawn again before it is pressed.
    work(engine, Duration::from_secs(2));
    press(engine, PageButton::Left);
    let asked = file_request(engine);
    engine.select_tab(other);
    work(engine, Duration::from_secs(1));
    engine.select_tab(0);
    engine.answer_files(asked.number, Some(vec![one.to_owned()]));
    titled(engine, "got one.txt=1");
}

#[test]
fn a_page_has_the_menu_of_the_right_button_and_asks_for_files() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on the loopback address");
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || serve(listener));
    let address = |name: &str| Url::parse(&format!("http://127.0.0.1:{port}/{name}")).unwrap();

    let folder = tempfile::tempdir().expect("a folder");
    let one = folder.path().join("one.txt");
    let two = folder.path().join("two.txt");
    std::fs::write(&one, "1").unwrap();
    std::fs::write(&two, "2").unwrap();

    processes::as_asked();
    let mut engine = Engine::with_blocker(
        || {},
        PhysicalSize::new(800, 600),
        1.0,
        address("link"),
        None,
        None,
        false,
    )
    .expect("the engine starts");

    // A link: the menu knows its address, and a choice opens it in a tab, behind.
    show(&engine, address("link"), "link");
    press(&engine, PageButton::Right);
    let asked = menu(&engine);
    assert_eq!(asked.facts.link, Some(address("child")));
    assert_eq!(asked.facts.page, Some(address("link")));
    assert_eq!(engine.select_number(), Some(asked.number));
    engine.menu_act(asked.number, ContextMenuAction::OpenLinkInNewWebView);
    let tab = wait_for(&engine, "the tab", |engine| engine.take_new_tabs().pop()).1;
    assert!(!tab.front, "behind");
    assert!(engine.menu_ask().is_none());

    // A page that has a menu of its own keeps it; with Shift the person's comes all the same.
    show(&engine, address("keeps"), "keeps");
    press(&engine, PageButton::Right);
    titled(&engine, "asked");
    no_menu(&engine);
    show(&engine, address("keeps"), "keeps");
    let shift = |state| {
        key(
            &engine,
            NamedKey::Shift,
            Code::ShiftLeft,
            Modifiers::SHIFT,
            state,
        );
    };
    shift(KeyState::Down);
    press(&engine, PageButton::Right);
    let asked = menu(&engine);
    shift(KeyState::Up);
    assert_eq!(engine.page().title.as_deref(), Some("keeps"), "not asked");
    engine.dismiss_menu(asked.number);
    assert!(engine.menu_ask().is_none());

    // The Menu key in a field, and Shift+F10.
    show(&engine, address("field"), "field");
    press(&engine, PageButton::Left);
    for (named, code, modifiers) in [
        (NamedKey::ContextMenu, Code::ContextMenu, Modifiers::empty()),
        (NamedKey::F10, Code::F10, Modifiers::SHIFT),
    ] {
        key(&engine, named, code, modifiers, KeyState::Down);
        key(&engine, named, code, modifiers, KeyState::Up);
        let asked = menu(&engine);
        assert!(asked.facts.editable, "{named:?}");
        engine.dismiss_menu(asked.number);
    }

    // A script's click opens no dialog.
    show(&engine, address("itself"), "tried");
    work(&engine, Duration::from_secs(2));
    assert!(engine.take_file_request().is_none());

    // The window has its own record of the person's presses, and the page's process has no say
    // in it: without one there is no dialog and no menu, also right after a press on the page
    // before.
    show(&engine, address("field"), "field");
    press(&engine, PageButton::Left);
    show(&engine, address("file"), "file");
    for button in [PageButton::Left, PageButton::Right] {
        engine.mouse_button(true, button, 100.0, 100.0);
        engine.mouse_button(false, button, 100.0, 100.0);
    }
    work(&engine, Duration::from_secs(2));
    assert!(engine.take_file_request().is_none(), "no dialog");
    assert!(engine.menu_ask().is_none(), "no menu");

    // One file: the page gets what was chosen.
    show(&engine, address("file"), "file");
    press(&engine, PageButton::Left);
    let asked = file_request(&engine);
    assert!(!asked.multiple && !asked.folder);
    assert_eq!(asked.kinds[..2], ["txt", "png"]);
    engine.answer_files(asked.number, Some(vec![one.clone()]));
    titled(&engine, "got one.txt=1");

    // Nothing chosen: the page keeps what it had.
    press(&engine, PageButton::Left);
    let asked = file_request(&engine);
    engine.answer_files(asked.number, None);
    work(&engine, Duration::from_secs(1));
    assert_eq!(engine.page().title.as_deref(), Some("got one.txt=1"));

    // Several.
    show(&engine, address("files"), "files");
    press(&engine, PageButton::Left);
    let asked = file_request(&engine);
    assert!(asked.multiple);
    engine.answer_files(asked.number, Some(vec![one.clone(), two]));
    titled(&engine, "got one.txt=1,two.txt=2");

    // A folder.
    show(&engine, address("folder"), "folder");
    press(&engine, PageButton::Left);
    let asked = file_request(&engine);
    assert!(asked.folder);
    engine.answer_files(asked.number, Some(vec![folder.path().to_owned()]));
    // The names alone: `webkitRelativePath` is behind the engine's setting for the entries API,
    // which is off.
    titled(&engine, "got one.txt=1,two.txt=2");

    // The Menu key on a scrolled page: the event's place on the page counts the scrolling.
    show(&engine, address("scrolled"), "scrolled");
    press(&engine, PageButton::Left);
    key(
        &engine,
        NamedKey::ContextMenu,
        Code::ContextMenu,
        Modifiers::empty(),
        KeyState::Down,
    );
    titled(&engine, "500 true");

    file_requests_and_tabs(&mut engine, &address, &one);
    a_colour_field_asks_the_window(&mut engine, &address);
    a_press_counts_for_the_frames_that_it_reaches(&engine, &address, &one);
    a_press_is_a_dialog_or_a_tab(&engine, &address);
    no_tab_after_the_dialog_of_a_click(&engine, &address);
    a_menu_is_for_the_frames_that_the_press_reaches(&engine, &address);
    the_second_of_two_quick_presses_has_the_menu(&engine, &address);
    a_new_document_ends_the_file_request(&engine, &address, &one);
    save_waits_when_asked(&engine, &address);
    save_picture_and_page(&engine, &address);
    a_busy_page_gives_no_picture(&engine, &address);
}
