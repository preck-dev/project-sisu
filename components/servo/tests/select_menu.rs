// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a `<select>` shows the embedder, and what its answer sets (issue #2509).

use std::rc::Rc;
use std::time::{Duration, Instant};

use euclid::Point2D;
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{
    EmbedderControl, JSValue, MouseButton, SelectElement, SelectElementOption,
    SelectElementOptionOrOptgroup, WebView, WebViewBuilder,
};
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, click_at_point, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready, wait_for_webview_scene_to_be_up_to_date,
};

/// A page with one `<select>` whose content `script` builds. It writes each `input` and
/// `change` event of the list, with the value at that moment, into `log`.
fn select_page(servo_test: &ServoTest, script: &str) -> (WebView, Rc<WebViewDelegateImpl>) {
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let page = format!(
        "<!DOCTYPE html>\
        <select id=select style='position: absolute; top: 0; left: 0; width: 100px; height: 100px'></select>\
        <script>\
            function make(parent, tag, name) {{\
                const element = parent.appendChild(document.createElement(tag));\
                if (tag == 'option') {{ element.value = element.textContent = name; }}\
                if (tag == 'optgroup') {{ element.label = name; }}\
                return element;\
            }}\
            var log = [];\
            for (const type of ['input', 'change']) {{\
                select.addEventListener(type, () => log.push(type + ':' + select.value));\
            }}\
            {script}\
        </script>"
    );
    let mut url = Url::parse("data:text/html,").unwrap();
    url.set_path(&format!("text/html,{page}"));
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url)
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(servo_test, &webview, &delegate);
    (webview, delegate)
}

fn open_select(
    servo_test: &ServoTest,
    webview: &WebView,
    delegate: &WebViewDelegateImpl,
) -> SelectElement {
    // A press goes to what is drawn. A frame can still be missing there when its page has
    // loaded: the press then goes to the page around it, and no list ever opens (issue #2588).
    wait_for_webview_scene_to_be_up_to_date(servo_test, webview);
    click_at_point(webview, Point2D::new(50., 50.), MouseButton::Primary);
    servo_test.spin(|| delegate.controls_shown.borrow().is_empty());
    match delegate.controls_shown.borrow_mut().pop() {
        Some(EmbedderControl::SelectElement(select_element)) => select_element,
        _ => panic!("The control of a list was expected"),
    }
}

fn choose(mut menu: SelectElement, ids: &[usize]) {
    menu.select(ids.to_vec());
    menu.submit();
}

/// The labels in the order shown, a group as `name[..]`. Each option has its number after it.
fn shown(menu: &SelectElement) -> String {
    let option = |option: &SelectElementOption| format!("{}={}", option.label, option.id);
    menu.options()
        .iter()
        .map(|entry| match entry {
            SelectElementOptionOrOptgroup::Option(entry) => option(entry),
            SelectElementOptionOrOptgroup::Optgroup { label, options } => format!(
                "{label}[{}]",
                options.iter().map(option).collect::<Vec<_>>().join(" ")
            ),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The selected values, then the events since the last call.
fn selection_and_events(servo_test: &ServoTest, webview: &WebView) -> String {
    let result = evaluate_javascript(
        servo_test,
        webview.clone(),
        "Array.from(select.selectedOptions, option => option.value).join() + ' | ' + \
         log.splice(0).join()",
    );
    match result {
        Ok(JSValue::String(result)) => result,
        other => panic!("Unexpected result: {other:?}"),
    }
}

/// Wait for the two events of a choice, which come as a task of their own.
fn wait_for_events(servo_test: &ServoTest, webview: &WebView) {
    servo_test.spin(|| {
        evaluate_javascript(servo_test, webview.clone(), "log.length") != Ok(JSValue::Number(2.))
    });
}

fn run_script(servo_test: &ServoTest, webview: &WebView, script: &str) {
    evaluate_javascript(servo_test, webview.clone(), script).expect("The script should run");
}

#[test]
fn test_select_shows_every_option_and_sets_the_chosen_one() {
    let servo_test = ServoTest::new();
    let (webview, delegate) = select_page(
        &servo_test,
        "make(select, 'option', 'a');\
         make(make(select, 'div'), 'option', 'b');\
         const group = make(select, 'optgroup', 'G');\
         make(group, 'option', 'c');\
         make(make(group, 'div'), 'option', 'd');\
         make(make(group, 'optgroup', 'Inner'), 'option', 'never');\
         make(group, 'option', 'e');\
         make(make(make(select, 'div'), 'optgroup', 'H'), 'option', 'f');\
         make(select, 'optgroup', 'Empty');\
         make(select, 'option', 'g');",
    );

    let menu = open_select(&servo_test, &webview, &delegate);
    assert_eq!(shown(&menu), "a=0 b=1 G[c=2 d=3 e=4] H[f=5] Empty[] g=6");
    assert_eq!(menu.selected_options(), vec![0]);
    choose(menu, &[3]);
    wait_for_events(&servo_test, &webview);
    assert_eq!(
        selection_and_events(&servo_test, &webview),
        "d | input:d,change:d"
    );

    let menu = open_select(&servo_test, &webview, &delegate);
    assert_eq!(menu.selected_options(), vec![3]);
    choose(menu, &[6]);
    wait_for_events(&servo_test, &webview);
    assert_eq!(
        selection_and_events(&servo_test, &webview),
        "g | input:g,change:g"
    );
}

#[test]
fn test_select_options_added_and_removed_while_open() {
    let servo_test = ServoTest::new();
    let (webview, delegate) = select_page(
        &servo_test,
        "for (const name of ['a', 'b', 'c']) { make(select, 'option', name); }",
    );

    // An option is added while the list is open: the choice is still `c`.
    let menu = open_select(&servo_test, &webview, &delegate);
    run_script(&servo_test, &webview, "select.prepend(new Option('new'))");
    choose(menu, &[2]);
    wait_for_events(&servo_test, &webview);
    assert_eq!(
        selection_and_events(&servo_test, &webview),
        "c | input:c,change:c"
    );

    // The chosen option is removed: nothing else is chosen in its place.
    let menu = open_select(&servo_test, &webview, &delegate);
    assert_eq!(shown(&menu), "new=0 a=1 b=2 c=3");
    run_script(&servo_test, &webview, "select.options[1].remove()");
    choose(menu, &[1]);
    assert_eq!(selection_and_events(&servo_test, &webview), "c | ");

    // An option before the chosen one is removed: the choice is still `b`.
    let menu = open_select(&servo_test, &webview, &delegate);
    assert_eq!(shown(&menu), "new=0 b=1 c=2");
    run_script(&servo_test, &webview, "select.options[0].remove()");
    choose(menu, &[1]);
    wait_for_events(&servo_test, &webview);
    assert_eq!(
        selection_and_events(&servo_test, &webview),
        "b | input:b,change:b"
    );
}

#[test]
fn test_select_answer_after_the_page_changed_the_list() {
    let servo_test = ServoTest::new();
    let (webview, delegate) = select_page(
        &servo_test,
        "for (const name of ['a', 'b', 'c']) { make(select, 'option', name); }",
    );

    // What the user chose now reads otherwise, or cannot be chosen.
    for change in [
        "select.options[1].textContent = 'other'",
        "select.options[1].disabled = true",
        "select.multiple = true",
    ] {
        run_script(
            &servo_test,
            &webview,
            "select.multiple = false; select.options[1].textContent = 'b'; \
             select.options[1].disabled = false; select.value = 'a'",
        );
        let menu = open_select(&servo_test, &webview, &delegate);
        run_script(&servo_test, &webview, change);
        choose(menu, &[1]);
        assert_eq!(
            selection_and_events(&servo_test, &webview),
            "a | ",
            "{change}"
        );
    }

    // Closed without a choice: what the page has set meanwhile stays.
    run_script(
        &servo_test,
        &webview,
        "select.multiple = false; select.value = 'a'",
    );
    let menu = open_select(&servo_test, &webview, &delegate);
    run_script(&servo_test, &webview, "select.value = 'c'");
    drop(menu);
    assert_eq!(selection_and_events(&servo_test, &webview), "c | ");
}

#[test]
fn test_select_multiple_keeps_what_the_page_selected_while_open() {
    let servo_test = ServoTest::new();
    let (webview, delegate) = select_page(
        &servo_test,
        "select.multiple = true;\
         for (const name of ['a', 'b', 'c', 'd']) { make(select, 'option', name); }\
         select.options[0].selected = true;",
    );

    // The user takes `a` out and `c` in; the page selects `b` and adds a selected option.
    let menu = open_select(&servo_test, &webview, &delegate);
    run_script(
        &servo_test,
        &webview,
        "select.options[1].selected = true; select.add(new Option('e', 'e', true, true))",
    );
    choose(menu, &[2]);
    wait_for_events(&servo_test, &webview);
    assert_eq!(
        selection_and_events(&servo_test, &webview),
        "b,c,e | input:b,change:b"
    );
}

/// What `script` returns, which has to be a string.
fn text_of(servo_test: &ServoTest, webview: &WebView, script: &str) -> String {
    match evaluate_javascript(servo_test, webview.clone(), script) {
        Ok(JSValue::String(result)) => result,
        other => panic!("Unexpected result: {other:?}"),
    }
}

/// Whether the list matches `:open`.
fn is_open(servo_test: &ServoTest, webview: &WebView) -> bool {
    text_of(servo_test, webview, "String(select.matches(':open'))") == "true"
}

/// Issue #2518: a choice brings the validity up to date before `input` and `change` are sent.
#[test]
fn test_select_validity_is_right_after_a_choice() {
    let servo_test = ServoTest::new();
    let (webview, delegate) = select_page(
        &servo_test,
        "const form = document.body.appendChild(document.createElement('form'));\
         form.append(select);\
         select.required = true;\
         make(select, 'option', '');\
         make(select, 'option', 'a');\
         var states = [];\
         for (const type of ['input', 'change']) {\
             select.addEventListener(type, () => states.push([\
                 select.matches(':valid'), select.matches(':invalid'), select.validity.valid,\
                 select.checkValidity(), select.matches(':user-valid'),\
                 select.matches(':user-invalid'), form.matches(':invalid')].map(Number).join('')));\
         }",
    );

    for (id, expected) in [(1, "1011100"), (0, "0100011"), (1, "1011100")] {
        let menu = open_select(&servo_test, &webview, &delegate);
        choose(menu, &[id]);
        wait_for_events(&servo_test, &webview);
        assert_eq!(
            text_of(
                &servo_test,
                &webview,
                "log.splice(0); states.splice(0).join()"
            ),
            format!("{expected},{expected}")
        );
    }
}

/// Issue #2518: however a list closes, `:open` ends and the embedder hides what it shows.
#[test]
fn test_select_is_not_open_after_its_list_closes() {
    let servo_test = ServoTest::new();
    servo_test.set_deadline(Duration::from_secs(120));
    // `window.select` keeps the name while the list is out of the document.
    let (webview, delegate) = select_page(
        &servo_test,
        "window.select = select;\
         make(select, 'option', 'a'); make(select, 'option', 'b');\
         const box = document.body.appendChild(document.createElement('div'));\
         box.append(select);\
         const fields = document.body.appendChild(document.createElement('fieldset'));\
         fields.style.border = fields.style.margin = fields.style.padding = 0;\
         fields.append(box);",
    );

    // The answers: a choice, and closing without one, as with Escape.
    for choice in [true, false] {
        let menu = open_select(&servo_test, &webview, &delegate);
        assert!(is_open(&servo_test, &webview));
        if choice {
            choose(menu, &[1]);
        } else {
            drop(menu);
        }
        assert!(!is_open(&servo_test, &webview), "choice: {choice}");
    }

    // The page closes it: the embedder is told, and need not answer.
    for (close, undo) in [
        ("select.blur()", ""),
        ("select.remove()", "box.append(select)"),
        ("box.remove()", "fields.append(box)"),
        ("select.disabled = true", "select.disabled = false"),
        ("fields.disabled = true", "fields.disabled = false"),
        ("select.hidden = true", "select.hidden = false"),
        ("select.style.display = 'none'", "select.style.display = ''"),
        ("box.style.display = 'none'", "box.style.display = ''"),
        (
            "select.style.visibility = 'hidden'",
            "select.style.visibility = ''",
        ),
        (
            "box.style.visibility = 'hidden'",
            "box.style.visibility = ''",
        ),
    ] {
        let menu = open_select(&servo_test, &webview, &delegate);
        assert!(is_open(&servo_test, &webview), "{close}");
        let hidden = delegate.number_of_controls_hidden.get();
        run_script(&servo_test, &webview, close);
        servo_test.spin_for(
            || format!("the list to be hidden after {close}"),
            || delegate.number_of_controls_hidden.get() == hidden,
        );
        assert!(!is_open(&servo_test, &webview), "{close}");
        drop(menu);
        run_script(&servo_test, &webview, undo);
    }

    // Hidden by the press that opens it, so that it never gets the focus and no `blur`.
    run_script(
        &servo_test,
        &webview,
        "select.blur(); \
         select.addEventListener('mousedown', () => select.style.display = 'none')",
    );
    let hidden = delegate.number_of_controls_hidden.get();
    let menu = open_select(&servo_test, &webview, &delegate);
    servo_test.spin_for(
        || "the list of a select that the press hid".to_owned(),
        || delegate.number_of_controls_hidden.get() == hidden,
    );
    assert!(!is_open(&servo_test, &webview));
    drop(menu);
}

/// A second press asks for the list anew: the answer to the first request closes nothing.
#[test]
fn test_select_stays_open_when_an_earlier_request_is_answered() {
    let servo_test = ServoTest::new();
    let (webview, delegate) = select_page(&servo_test, "make(select, 'option', 'a');");

    let first = open_select(&servo_test, &webview, &delegate);
    let second = open_select(&servo_test, &webview, &delegate);
    drop(first);
    assert!(is_open(&servo_test, &webview));
    drop(second);
    assert!(!is_open(&servo_test, &webview));
}

/// Issue #2518: a page that is left has no open list, and neither have its frames, when one
/// comes back to them.
#[test]
fn test_select_is_not_open_after_the_page_is_left() {
    let servo_test = ServoTest::new();
    servo_test.set_deadline(Duration::from_secs(120));
    let list = "<select id=select style='position: absolute; top: 0; left: 0; width: 100px; \
                height: 100px'><option>a</option></select>";
    let frame = format!(
        "<iframe style='position: absolute; top: 0; left: 0; width: 200px; height: 200px; \
         border: 0' srcdoc=\"{list}\"></iframe>"
    );
    for (page, document) in [(list.to_owned(), "document"), (frame, "frames[0].document")] {
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let mut url = Url::parse("data:text/html,").unwrap();
        url.set_path(&format!("text/html,<!DOCTYPE html>{page}"));
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(url.clone())
            .build();
        show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
        let matches = format!("String({document}.querySelector('select').matches(':open'))");

        let menu = open_select(&servo_test, &webview, &delegate);
        assert_eq!(text_of(&servo_test, &webview, &matches), "true");
        let next = Url::parse("data:text/html,next").unwrap();
        webview.load(next.clone());
        servo_test.spin_for(
            || format!("the next page and the list to be hidden ({document})"),
            || webview.url() != Some(next.clone()) || delegate.number_of_controls_hidden.get() == 0,
        );
        webview.go_back(1);
        servo_test.spin_for(
            || format!("the page that was left ({document})"),
            || webview.url() != Some(url.clone()),
        );
        servo_test.spin_for(
            || format!("`:open` to end ({document})"),
            || text_of(&servo_test, &webview, &matches) != "false",
        );
        drop(menu);
    }
}

/// Issue #2518: the list of a frame that is removed closes, also for who still holds the `<select>`.
#[test]
fn test_select_is_not_open_after_its_frame_is_removed() {
    let servo_test = ServoTest::new();
    servo_test.set_deadline(Duration::from_secs(120));
    let (webview, delegate) = select_page(
        &servo_test,
        "select.remove();\
         const frame = document.body.appendChild(document.createElement('iframe'));\
         frame.style = 'position: absolute; top: 0; left: 0; width: 200px; height: 200px; border: 0';\
         const inner = frame.contentDocument.body.appendChild(\
             frame.contentDocument.createElement('select'));\
         inner.style = 'position: absolute; top: 0; left: 0; width: 100px; height: 100px';\
         inner.add(new frame.contentWindow.Option('a'));\
         window.held = inner;",
    );

    let menu = open_select(&servo_test, &webview, &delegate);
    let open = "String(held.matches(':open'))";
    assert_eq!(text_of(&servo_test, &webview, open), "true");
    run_script(&servo_test, &webview, "frame.remove()");
    servo_test.spin_for(
        || "the list of the removed frame to be hidden".to_owned(),
        || delegate.number_of_controls_hidden.get() == 0,
    );
    assert_eq!(text_of(&servo_test, &webview, open), "false");
    drop(menu);
}

/// Issue #2551: setting `selectedIndex` brings the validity up to date.
#[test]
fn test_select_validity_is_right_after_setting_selected_index() {
    let servo_test = ServoTest::new();
    let (webview, _delegate) = select_page(
        &servo_test,
        "const form = document.body.appendChild(document.createElement('form'));\
         form.append(select);\
         select.required = true;\
         make(select, 'option', '');\
         make(select, 'option', 'a');",
    );

    for (index, expected) in [(1, "10110"), (0, "01001"), (1, "10110"), (-1, "01001")] {
        let states = text_of(
            &servo_test,
            &webview,
            &format!(
                "select.selectedIndex = {index}; [select.matches(':valid'), \
                 select.matches(':invalid'), select.validity.valid, select.checkValidity(), \
                 form.matches(':invalid')].map(Number).join('')"
            ),
        );
        assert_eq!(states, expected, "selectedIndex = {index}");
    }
}

/// A page with a frame over the whole list, filled by `frame` (the attribute that says what
/// the frame holds).
fn frame_of(frame: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body {{ margin: 0 }}</style><div><iframe style='position: \
         absolute; top: 0; left: 0; width: 200px; height: 200px; border: 0' {frame}></iframe></div>"
    )
}

/// Issue #2551: a list that is open in a frame closes when a page around it hides the frame,
/// whether that page runs in the same script thread as the list or in another.
#[test]
fn test_select_closes_when_its_frame_is_hidden() {
    const LIST: &str = "<!DOCTYPE html><style>body { margin: 0 }</style><select style='width: \
                        100px; height: 100px'><option>a</option></select>";

    let handler =
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let port = request.headers()["host"]
                .to_str()
                .unwrap()
                .rsplit(':')
                .next()
                .unwrap()
                .to_owned();
            let body = match request.uri().path() {
                // A frame of another site in a frame of another site.
                "/remote" => frame_of(&format!("src='http://127.0.0.1:{port}/list'")),
                // A frame of the same site in a frame of another site.
                "/local" => frame_of(&format!("srcdoc=\"{LIST}\"")),
                _ => LIST.to_owned(),
            };
            *response.body_mut() = make_body(body.into_bytes());
        };
    // Servo comes first: it starts the async runtime, which the server then shares.
    let servo_test = ServoTest::new();
    servo_test.set_deadline(Duration::from_secs(120));
    let (server, url) = make_server(handler);
    let port = url.port().unwrap();
    let site = format!("http://localhost:{port}");

    let same_site = format!("srcdoc=\"{LIST}\"");
    let other_site = format!("src='{site}/list'");
    let other_site_twice = format!("src='{site}/remote'");
    let below_other_site = format!("src='{site}/local'");
    // The outer quotes are of the other kind than those inside.
    let other_site_below = format!(
        "srcdoc=\"{}\"",
        frame_of(&format!("src='{site}/list'")).replace('"', "&quot;")
    );
    for frame in [
        same_site,
        other_site,
        other_site_twice,
        below_other_site,
        other_site_below,
    ] {
        let delegate = Rc::new(WebViewDelegateImpl::default());
        let mut page = Url::parse("data:text/html,").unwrap();
        page.set_path(&format!(
            "text/html,{}",
            frame_of(&frame).replace('#', "%23")
        ));
        let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
            .delegate(delegate.clone())
            .url(page)
            .build();
        show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);
        run_script(
            &servo_test,
            &webview,
            "window.frame = document.querySelector('iframe')",
        );

        for (hide, undo) in [
            ("frame.style.display = 'none'", "frame.style.display = ''"),
            (
                "frame.style.visibility = 'hidden'",
                "frame.style.visibility = ''",
            ),
            (
                "frame.parentNode.hidden = true",
                "frame.parentNode.hidden = false",
            ),
        ] {
            let menu = open_select(&servo_test, &webview, &delegate);

            // The list of a shown frame stays open while the page is drawn again.
            let hidden = delegate.number_of_controls_hidden.get();
            for _ in 0..3 {
                wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
            }
            assert_eq!(
                delegate.number_of_controls_hidden.get(),
                hidden,
                "{frame}: closed before {hide}"
            );

            run_script(&servo_test, &webview, hide);
            servo_test.spin_for(
                || format!("the list to be hidden after {hide} ({frame})"),
                || delegate.number_of_controls_hidden.get() == hidden,
            );
            drop(menu);
            run_script(&servo_test, &webview, undo);
            wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);
        }
    }
    drop(server);
}

/// A page for a press that the page itself does something at (issue #2569). `window.s` is the
/// list that is pressed, `anew()` puts a new one in its place, and `done` is set after the
/// press by a timer that is queued behind every timer of the press.
fn pressed_page(servo_test: &ServoTest, script: &str) -> (WebView, Rc<WebViewDelegateImpl>) {
    select_page(
        servo_test,
        &format!(
            "make(select, 'option', 'a'); make(select, 'option', 'b');\
             const box = document.body.appendChild(document.createElement('div'));\
             box.append(select);\
             const other = document.body.appendChild(document.createElement('button'));\
             window.s = select;\
             function anew() {{\
                 const next = box.firstElementChild.cloneNode(true);\
                 box.replaceChildren(next);\
                 return next;\
             }}\
             function once(type, run) {{ s.addEventListener(type, run, {{once: true}}); }}\
             var done = false;\
             document.addEventListener('mouseup', () => setTimeout(() => done = true), true);\
             {script}"
        ),
    )
}

/// The lists that the embedder has on the screen. A hidden one was shown before.
fn lists_shown(delegate: &WebViewDelegateImpl) -> usize {
    let shown = delegate
        .controls_shown
        .borrow()
        .iter()
        .filter(|control| matches!(control, EmbedderControl::SelectElement(_)))
        .count();
    shown - delegate.number_of_controls_hidden.get()
}

/// Issue #2569: a page that moves the focus at the press, or builds its field anew. Chromium
/// and Firefox do the same in each case here but `focus`, where Firefox has no list and
/// Chromium has one; ours is Firefox's.
#[test]
fn test_select_at_a_press_that_the_page_acts_on() {
    let servo_test = ServoTest::new();
    servo_test.set_deadline(Duration::from_secs(120));
    // The last value: whether the embedder was asked for a list at all. It is not for a field
    // that is gone when the press reaches it, not even for a moment.
    for (script, expected, asked) in [
        ("", "1 true select", true),
        (
            "once('mousedown', () => other.focus())",
            "1 true select",
            true,
        ),
        (
            "once('pointerdown', () => other.focus())",
            "1 true select",
            true,
        ),
        (
            "s.focus(); once('mousedown', () => s.blur())",
            "1 true select",
            true,
        ),
        ("once('focus', () => other.focus())", "0 false other", true),
        (
            "once('mousedown', () => setTimeout(() => other.focus()))",
            "0 false other",
            true,
        ),
        ("once('mousedown', anew)", "0 false none", false),
        (
            "once('mousedown', () => anew().focus())",
            "0 false none",
            false,
        ),
        ("once('pointerdown', anew)", "0 false none", false),
        (
            "once('pointerdown', () => anew().focus())",
            "0 false none",
            false,
        ),
        ("once('focus', anew)", "0 false none", true),
        (
            "once('focus', () => anew().focus())",
            "0 false select",
            true,
        ),
        (
            "once('mousedown', () => setTimeout(anew))",
            "0 false none",
            true,
        ),
    ] {
        let (webview, delegate) = pressed_page(&servo_test, script);
        click_at_point(&webview, Point2D::new(50., 50.), MouseButton::Primary);
        servo_test.spin_for(
            || format!("the press to be over ({script})"),
            || {
                evaluate_javascript(&servo_test, webview.clone(), "done") !=
                    Ok(JSValue::Boolean(true))
            },
        );
        let state = text_of(
            &servo_test,
            &webview,
            "const now = box.firstElementChild, at = document.activeElement; \
             now.matches(':open') + ' ' + \
             (at == now ? 'select' : at == other ? 'other' : 'none')",
        );
        assert_eq!(
            format!("{} {state}", lists_shown(&delegate)),
            expected,
            "{script}"
        );
        assert_eq!(
            delegate
                .controls_shown
                .borrow()
                .iter()
                .any(|control| matches!(control, EmbedderControl::SelectElement(_))),
            asked,
            "{script}"
        );
    }
}

/// Issue #2569: one press while the page's script is busy opens the list once it is free.
#[test]
fn test_select_opens_after_one_press_on_a_busy_page() {
    let servo_test = ServoTest::new();
    servo_test.set_deadline(Duration::from_secs(120));
    let (webview, delegate) = pressed_page(&servo_test, "");
    run_script(
        &servo_test,
        &webview,
        "setTimeout(() => {\
             const end = performance.now() + 5000;\
             while (performance.now() < end) {}\
         }, 100)",
    );
    // Well into the five seconds, of which the assertion below makes sure.
    std::thread::sleep(Duration::from_secs(1));
    let pressed = Instant::now();
    click_at_point(&webview, Point2D::new(50., 50.), MouseButton::Primary);
    servo_test.spin_for(
        || "the list of the busy page".to_owned(),
        || lists_shown(&delegate) == 0,
    );
    assert!(
        pressed.elapsed() > Duration::from_secs(2),
        "the page was not busy at the press: {:?}",
        pressed.elapsed()
    );
    // The release comes after the press that opened the list, and leaves it open.
    servo_test.spin_for(
        || "the release to be handled".to_owned(),
        || evaluate_javascript(&servo_test, webview.clone(), "done") != Ok(JSValue::Boolean(true)),
    );
    assert_eq!(lists_shown(&delegate), 1);
    assert!(is_open(&servo_test, &webview));
}
