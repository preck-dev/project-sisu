// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The media process of a locked-down content process (issue #460).

#![cfg(all(target_os = "linux", feature = "media-gstreamer"))]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use http::header::{CONTENT_TYPE, HeaderValue};
use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{Server, make_body, make_server};
use servo::{JSValue, WebView, WebViewBuilder};
use servo_config::{opts, prefs};
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};
use crate::{
    CONTENT_PROCESS_LIST_VARIABLE, comes_true, content_processes, kill, spin_for_at_most,
    wait_for_title,
};

tests![
    test_media_in_a_content_process_ends_at_its_duration,
    test_media_process,
    test_media_process_ends_a_clip_at_its_duration,
    test_media_process_idle,
    test_media_process_sound,
    test_media_process_without_a_device,
    test_media_process_whose_device_fails,
    test_media_process_that_does_not_answer,
    test_media_process_of_the_other_page,
    test_media_process_that_ends_by_itself,
    test_media_process_ends_once,
];

/// Send a signal to a process.
fn signal(pid: u32, signal: &str) {
    let status = Command::new("kill")
        .args([signal, &pid.to_string()])
        .status();
    assert!(
        status.is_ok_and(|status| status.success()),
        "Could not send {signal} to process {pid}"
    );
}

/// The sockets that a process holds, as the names that `/proc` gives them.
fn sockets(process: u32) -> std::collections::BTreeSet<PathBuf> {
    std::fs::read_dir(format!("/proc/{process}/fd"))
        .expect("The descriptors of the process should be readable")
        .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
        .filter(|target| target.to_string_lossy().starts_with("socket:"))
        .collect()
}

/// The numbers (`st_ino`) of the memory files that `process` has mapped or open.
fn memory_files(process: u32) -> std::collections::BTreeSet<u64> {
    use std::os::unix::fs::MetadataExt;
    let maps = std::fs::read_to_string(format!("/proc/{process}/maps"))
        .expect("The memory maps of the process should be readable");
    let mapped = maps
        .lines()
        .filter(|line| line.contains("/memfd:"))
        .filter_map(|line| line.split_whitespace().nth(4)?.parse().ok());
    let open = std::fs::read_dir(format!("/proc/{process}/fd"))
        .expect("The descriptors of the process should be readable")
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let name = std::fs::read_link(&path).ok()?;
            name.to_string_lossy()
                .starts_with("/memfd:")
                .then(|| Some(std::fs::metadata(&path).ok()?.ino()))?
        });
    mapped.chain(open).collect()
}

/// A page that can play a clip, in a locked-down content process whose players run in a media
/// process.
pub(crate) struct MediaPage {
    pub(crate) servo_test: ServoTest,
    pub(crate) webview: WebView,
    pub(crate) delegate: Rc<WebViewDelegateImpl>,
    pub(crate) server: Server,
    /// The address of the page.
    pub(crate) url: Url,
    /// Where the content processes write down their process ids.
    pub(crate) list: PathBuf,
}

pub(crate) fn media_page() -> MediaPage {
    media_page_with(true, "")
}

/// [`media_page`], with the element that the first process plays the sound on. Without a
/// media process the content process plays the clip itself, and is not locked down.
pub(crate) fn media_page_with(media_process: bool, sink: &str) -> MediaPage {
    let list = PathBuf::from(
        std::env::var(CONTENT_PROCESS_LIST_VARIABLE)
            .expect("The test program should have been started with a list of content processes"),
    );
    // Over HTTP: the picture of a clip from a `file:` URL taints the canvas, which then cannot
    // be read.
    static PAGE: &str = r#"<!doctype html><title>media</title><body><script>
        function play() {
            window.video = document.body.appendChild(document.createElement("video"));
            window.started = performance.now();
            video.onended = () => { window.seconds = (performance.now() - started) / 1000; };
            video.src = "clip.webm";
            video.play();
        }
        function drawn() {
            const canvas = document.createElement("canvas");
            canvas.width = video.videoWidth;
            canvas.height = video.videoHeight;
            const context = canvas.getContext("2d");
            context.drawImage(video, 0, 0);
            const data = context.getImageData(0, 0, canvas.width, canvas.height).data;
            return data.some((value, i) => i % 4 != 3 && value > 32);
        }
        </script>"#;
    let clip = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/wpt/tests/media/movie_5.webm"),
    )
    .expect("The clip should be read");
    // 0.1 s long: the whole of it arrives in one piece.
    let short_clip = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/wpt/tests/media/2x2-green.webm"),
    )
    .expect("The short clip should be read");

    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut opts = opts::Opts::default();
        opts.multiprocess = true;
        opts.sandbox = media_process;
        opts.hard_fail = false;
        let mut prefs = prefs::Preferences::default();
        prefs.media_process_enabled = media_process;
        prefs.media_process_audio_sink = sink.to_owned();
        builder.opts(opts).preferences(prefs)
    });
    // After Servo: the server takes its async runtime, which only Servo may start.
    let (server, url) = make_server(
        move |request: HyperRequest<Incoming>,
              response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            let (kind, body) = match request.uri().path() {
                "/clip.webm" => ("video/webm", clip.clone()),
                "/short.webm" => ("video/webm", short_clip.clone()),
                _ => ("text/html", PAGE.as_bytes().to_vec()),
            };
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(kind));
            *response.body_mut() = make_body(body);
        },
    );
    let url = url.url().into_url();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url.clone())
        .delegate(delegate.clone())
        .build();
    assert!(wait_for_title(&servo_test, &webview, "media"));

    MediaPage {
        servo_test,
        webview,
        delegate,
        server,
        url,
        list,
    }
}

/// The plug-ins of the media library that this process has in its memory.
fn mapped_plugins() -> Vec<String> {
    std::fs::read_to_string("/proc/self/maps")
        .expect("The memory maps of this process should be readable")
        .lines()
        .filter(|line| line.contains("/gstreamer-1.0/") && line.ends_with(".so"))
        .map(str::to_owned)
        .collect()
}

/// Whether a process is gone within 3 seconds.
pub(crate) fn goes_away(servo_test: &ServoTest, process: u32) -> bool {
    let process = PathBuf::from(format!("/proc/{process}"));
    let start = Instant::now();
    while process.exists() && start.elapsed() < Duration::from_secs(3) {
        spin_for_at_most(servo_test, Duration::from_millis(100), || true);
    }
    !process.exists()
}

/// The descriptors of a process: the number, what it is, and how it is open (`O_RDONLY`,
/// `O_WRONLY` or `O_RDWR`).
pub(crate) fn descriptors(process: u32) -> Vec<(u32, PathBuf, i32)> {
    std::fs::read_dir(format!("/proc/{process}/fd"))
        .expect("The descriptors of the process should be readable")
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let number = entry.file_name().to_str()?.parse().ok()?;
            let target = std::fs::read_link(entry.path()).ok()?;
            let info = std::fs::read_to_string(format!("/proc/{process}/fdinfo/{number}")).ok()?;
            let flags = info.lines().find_map(|line| line.strip_prefix("flags:"))?;
            let flags = i32::from_str_radix(flags.trim(), 8).ok()?;
            Some((number, target, flags & libc::O_ACCMODE))
        })
        .collect()
}

/// What the first process has written to the sink of
/// [`test_media_process_sound`], as samples.
pub(crate) fn samples_of(file: &Path) -> Vec<f32> {
    std::fs::read(file)
        .unwrap_or_default()
        .chunks_exact(4)
        .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
        .collect()
}

/// Waits until the clip of a page has ended, and returns how long it took.
fn seconds_to_the_end(servo_test: &ServoTest, webview: &servo::WebView) -> (f64, f64) {
    if !comes_true(servo_test, webview, "window.seconds > 0") {
        let state = evaluate_javascript(
            servo_test,
            webview.clone(),
            "`at ${video.currentTime} of ${video.duration}, readyState ${video.readyState}, \
             paused ${video.paused}, ended ${video.ended}, seeking ${video.seeking}, \
             error ${video.error && video.error.code}`",
        );
        panic!("The clip should play to its end: {state:?}");
    }
    let number = |script: &str| match evaluate_javascript(servo_test, webview.clone(), script) {
        Ok(JSValue::Number(number)) => number,
        other => panic!("{script} should be a number: {other:?}"),
    };
    (number("window.seconds"), number("video.duration"))
}

/// Issue #460: the sound goes through the first process to its device, here a file that is
/// written at the pace of a device. A muted element is silent, two tabs play at once, and each
/// clip plays at real time.
fn test_media_process_sound() {
    let directory = tempfile::tempdir().expect("A directory for the sound");
    let file = directory.path().join("sound");
    let MediaPage {
        servo_test,
        webview,
        delegate,
        server,
        url,
        ..
    } = media_page_with(
        true,
        &format!(
            "identity sync=true ! filesink append=true buffer-mode=unbuffered location={}",
            file.display()
        ),
    );
    let real_time = |(seconds, duration): (f64, f64)| {
        assert!(
            seconds > duration * 0.9 && seconds < duration * 1.2 + 1.5,
            "The clip of {duration} s should play in about that time, not in {seconds} s"
        );
        duration
    };
    // Frames of two samples, 48,000 in a second.
    let seconds_in = |samples: usize| samples as f64 / 96_000.0;

    let _ = evaluate_javascript(&servo_test, webview.clone(), "play(); video.muted = true");
    let duration = real_time(seconds_to_the_end(&servo_test, &webview));
    let muted = samples_of(&file);
    assert!(
        seconds_in(muted.len()) > duration * 0.8,
        "The device should be given the whole clip: {} s",
        seconds_in(muted.len())
    );
    // The element is muted a moment after it starts, so the first moment may be heard.
    let loud = muted.iter().filter(|sample| sample.abs() > 0.001).count();
    assert!(
        seconds_in(loud) < 0.5,
        "A muted element was heard for {loud} samples"
    );

    // Two tabs, each with its own media process, at once.
    let other = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url)
        .delegate(delegate.clone())
        .build();
    assert!(wait_for_title(&servo_test, &other, "media"));
    let before = samples_of(&file).len();
    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "window.seconds = 0; video.remove(); play(); video.volume = 0.5",
    );
    let _ = evaluate_javascript(&servo_test, other.clone(), "play()");
    real_time(seconds_to_the_end(&servo_test, &webview));
    real_time(seconds_to_the_end(&servo_test, &other));
    let both = samples_of(&file)[before..].to_vec();
    assert!(
        seconds_in(both.len()) > duration * 1.6,
        "Each tab should have a stream of its own: {} s",
        seconds_in(both.len())
    );
    assert!(
        both.iter().any(|sample| sample.abs() > 0.01),
        "The sound should be heard"
    );
    assert!(both.iter().all(|sample| sample.abs() <= 1.0));
    assert_eq!(delegate.crashes.get(), 0);
    server.close();
}

/// Issue #1455: a clip that ended is not reported as ended again, also when its page is busy
/// while it ends and the player looks for a lost end.
fn test_media_process_ends_once() {
    let MediaPage {
        servo_test,
        webview,
        server,
        ..
    } = media_page();
    // The page is busy from shortly before the end of the clip until well after it.
    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "play(); window.ends = 0; window.busy = false;
         video.addEventListener('ended', () => {
             window.ends += 1;
             setTimeout(() => { window.settled = true; }, 1000);
         });
         video.addEventListener('timeupdate', () => {
             if (!busy && !video.ended && video.currentTime > 4.5) {
                 busy = true;
                 const until = performance.now() + 2500;
                 while (performance.now() < until) {}
             }
         });",
    );
    assert!(
        comes_true(&servo_test, &webview, "window.settled === true"),
        "The clip should play to its end"
    );
    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), "`${busy} ${ends}`"),
        Ok(JSValue::String("true 1".into())),
        "The page should have been busy, and have been told of one end"
    );
    server.close();
}

/// Issue #460: a device that cannot be opened. The clip plays to its end at real time all the
/// same.
fn test_media_process_without_a_device() {
    plays_at_real_time_on("filesink location=/nonexistent/sound");
}

/// Issue #460: a device that fails while a clip plays.
fn test_media_process_whose_device_fails() {
    plays_at_real_time_on("identity error-after=20 ! fakesink sync=true");
}

fn plays_at_real_time_on(sink: &str) {
    let MediaPage {
        servo_test,
        webview,
        delegate,
        server,
        ..
    } = media_page_with(true, sink);
    let _ = evaluate_javascript(&servo_test, webview.clone(), "play()");
    let (seconds, duration) = seconds_to_the_end(&servo_test, &webview);
    assert!(
        seconds > duration * 0.9 && seconds < duration * 1.2 + 1.5,
        "With the sink {sink:?} the clip of {duration} s took {seconds} s"
    );
    assert_eq!(delegate.crashes.get(), 0);
    server.close();
}

/// Issue #460: with the preference, the players of a locked-down content process run in a media
/// process. `canPlayType` is answered without one; a clip with sound plays to its end, with its
/// picture in the page; the first process holds no end of the channel; and after the media
/// process is killed the element gets an error and the next one a new process.
fn test_media_process() {
    let MediaPage {
        servo_test,
        webview,
        delegate,
        server,
        list,
        ..
    } = media_page();

    let can_play = evaluate_javascript(
        &servo_test,
        webview.clone(),
        r#"document.createElement("video").canPlayType('video/webm; codecs="vp8, vorbis"')"#,
    );
    assert_eq!(can_play, Ok(JSValue::String("probably".into())));
    // The table it is answered from was made without loading a plug-in.
    assert_eq!(mapped_plugins(), Vec::<String>::new());
    let before = content_processes(&list);
    let held: Vec<_> = before.iter().map(|process| sockets(*process)).collect();

    let _ = evaluate_javascript(&servo_test, webview.clone(), "play()");
    assert!(comes_true(&servo_test, &webview, "video.currentTime > 0"));
    let started: Vec<u32> = content_processes(&list)
        .into_iter()
        .filter(|process| !before.contains(process))
        .collect();
    assert_eq!(
        started.len(),
        1,
        "One media process should have been started"
    );
    let media = started[0];
    // Section 8.7 (B): the blocks of the frames go no further than the content process.
    let blocks = memory_files(media);
    assert!(!blocks.is_empty(), "The media process should hold frames");
    let held_here = memory_files(std::process::id());
    assert!(
        blocks.is_disjoint(&held_here),
        "The first process holds {:?} of the media process's memory",
        blocks.intersection(&held_here).collect::<Vec<_>>()
    );
    let mine = sockets(std::process::id());
    let theirs = sockets(media);
    // The sound's pipe: the media process writes it, this process only reads it, and nobody
    // else has it (check 19).
    let pipes: Vec<_> = descriptors(media)
        .into_iter()
        .filter(|(number, target, _)| *number > 2 && target.to_string_lossy().starts_with("pipe:"))
        .collect();
    assert_eq!(pipes.len(), 1, "The media process should have one pipe");
    let (_, pipe, access) = &pipes[0];
    assert_eq!(*access, libc::O_WRONLY);
    let held_of_it: Vec<_> = descriptors(std::process::id())
        .into_iter()
        .filter(|(_, target, _)| target == pipe)
        .map(|(_, _, access)| access)
        .collect();
    assert_eq!(held_of_it, [libc::O_RDONLY]);
    for process in &before {
        assert!(
            descriptors(*process)
                .iter()
                .all(|(_, target, _)| target != pipe),
            "A content process holds the pipe of the sound"
        );
    }
    assert!(!theirs.is_empty());
    assert!(
        mine.is_disjoint(&theirs),
        "The first process holds {:?} of the media process",
        mine.intersection(&theirs).collect::<Vec<_>>()
    );
    // The other ends of the channel are the page's content process's: the two ends of a pair
    // of sockets are two sockets, so the media process has neither. Taken before the page makes
    // a canvas, whose channel the first process rightly holds too.
    let gained: std::collections::BTreeSet<PathBuf> = before
        .iter()
        .zip(&held)
        .flat_map(|(process, held)| &sockets(*process) - held)
        .collect();
    assert!(!gained.is_empty());
    assert!(
        mine.is_disjoint(&gained),
        "The first process holds {:?} of what the content process was given",
        mine.intersection(&gained).collect::<Vec<_>>()
    );

    assert!(
        // The `ended` event, not the attribute: the clip's container names a duration that is a
        // little longer than its last sample.
        comes_true(&servo_test, &webview, "window.seconds > 0"),
        "The clip should play to its end: {:?}",
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            "`error ${video.error && video.error.message}, readyState ${video.readyState}, \
             at ${video.currentTime} of ${video.duration}, ended ${video.ended}`"
        )
    );
    let seconds = evaluate_javascript(&servo_test, webview.clone(), "window.seconds");
    let duration = evaluate_javascript(&servo_test, webview.clone(), "video.duration");
    let (Ok(JSValue::Number(seconds)), Ok(JSValue::Number(duration))) = (seconds, duration) else {
        panic!("The end and the duration should be known");
    };
    assert!(
        seconds > duration * 0.9 && seconds < duration * 1.2 + 1.5,
        "The clip of {duration} s should play at the clock's pace, not in {seconds} s"
    );
    assert!(
        comes_true(&servo_test, &webview, "drawn()"),
        "The picture should be in the page: {:?}",
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            "`${video.videoWidth}x${video.videoHeight}, readyState ${video.readyState}, drawn ${\
             (() => { try { return drawn(); } catch (error) { return error; } })()}`"
        )
    );

    kill(media);
    assert!(
        comes_true(&servo_test, &webview, "video.error !== null"),
        "The element should get an error when its media process is killed"
    );
    let _ = evaluate_javascript(&servo_test, webview.clone(), "window.seconds = 0; play()");
    assert!(
        comes_true(&servo_test, &webview, "video.currentTime > 0.5"),
        "The next element should play in a new media process"
    );
    assert_eq!(delegate.crashes.get(), 0);
    server.close();
}

/// Issue #460: a media process that stops answering is reported by its content process and
/// ended by the first process. It is stopped, not killed: it keeps its ends of every channel,
/// so only the report can end it.
fn test_media_process_that_does_not_answer() {
    let MediaPage {
        servo_test,
        webview,
        delegate: _delegate,
        server,
        list,
        ..
    } = media_page();
    let before = content_processes(&list);

    let _ = evaluate_javascript(&servo_test, webview.clone(), "play()");
    assert!(comes_true(&servo_test, &webview, "video.currentTime > 0.5"));
    let media = *content_processes(&list)
        .iter()
        .find(|process| !before.contains(process))
        .expect("A media process should have been started");

    signal(media, "-STOP");
    assert!(
        comes_true(&servo_test, &webview, "video.error !== null"),
        "The element should get an error when its media process does not answer"
    );
    assert!(
        goes_away(&servo_test, media),
        "The first process should end a media process that is reported lost"
    );
    server.close();
}

/// Issue #460: the first process ends and collects a media process that has ended, also when no
/// report of it can come: the page's content process is stopped.
fn test_media_process_that_ends_by_itself() {
    let MediaPage {
        servo_test,
        webview,
        delegate: _delegate,
        server,
        list,
        ..
    } = media_page();
    let before = content_processes(&list);

    let _ = evaluate_javascript(&servo_test, webview.clone(), "play()");
    assert!(comes_true(&servo_test, &webview, "video.currentTime > 0.5"));
    let media = *content_processes(&list)
        .iter()
        .find(|process| !before.contains(process))
        .expect("A media process should have been started");

    for process in &before {
        signal(*process, "-STOP");
    }
    kill(media);
    let collected = goes_away(&servo_test, media);
    let there = before
        .iter()
        .all(|process| PathBuf::from(format!("/proc/{process}")).exists());
    for process in &before {
        signal(*process, "-CONT");
    }
    assert!(
        collected,
        "The first process should collect a media process that ended"
    );
    assert!(there, "The content process should still be there");
    server.close();
}

/// Issue #460: after the end of a clip, `currentTime` is its duration, `ended` is true and the
/// element is paused, as the HTML standard says; `play()` begins again and ends the same way.
fn test_media_ends_at_its_duration(media_process: bool) {
    let MediaPage {
        servo_test,
        webview,
        delegate: _delegate,
        server,
        ..
    } = media_page_with(media_process, "");
    const AT_THE_END: &str = "window.seconds > 0 && video.ended && video.paused && \
                              video.currentTime === video.duration";
    const STATE: &str = "`error ${video.error && video.error.message}, at ${video.currentTime} \
                         of ${video.duration}, ended ${video.ended}, paused ${video.paused}, \
                         seeking ${video.seeking}, readyState ${video.readyState}`";
    let state = || evaluate_javascript(&servo_test, webview.clone(), STATE);
    let _ = evaluate_javascript(&servo_test, webview.clone(), "play()");
    // The first player of a process can take seconds to set up, and the clip is 5 s long.
    assert!(
        comes_true(&servo_test, &webview, "video.currentTime > 0.5"),
        "{:?}",
        state()
    );
    assert!(
        comes_true(&servo_test, &webview, AT_THE_END),
        "{:?}",
        state()
    );
    // What the player says after the end does not move the position.
    spin_for_at_most(&servo_test, Duration::from_secs(1), || true);
    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), AT_THE_END),
        Ok(JSValue::Boolean(true)),
        "{:?}",
        state()
    );
    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "window.seconds = 0; video.play()",
    );
    assert!(
        comes_true(
            &servo_test,
            &webview,
            "!video.ended && video.currentTime > 0.5 && video.currentTime < 3"
        ),
        "It should begin again: {:?}",
        state()
    );
    assert!(
        comes_true(&servo_test, &webview, AT_THE_END),
        "{:?}",
        state()
    );
    server.close();
}

fn test_media_process_ends_a_clip_at_its_duration() {
    test_media_ends_at_its_duration(true);
}

fn test_media_in_a_content_process_ends_at_its_duration() {
    test_media_ends_at_its_duration(false);
}

/// How often the threads of `process` whose names begin with `name` have gone to sleep, which is
/// once for each time they woke.
fn sleeps(process: u32, name: &str) -> u64 {
    std::fs::read_dir(format!("/proc/{process}/task"))
        .expect("The threads of the process should be readable")
        .filter_map(|task| {
            let task = task.ok()?.path();
            if !std::fs::read_to_string(task.join("comm"))
                .ok()?
                .starts_with(name)
            {
                return None;
            }
            std::fs::read_to_string(task.join("status"))
                .ok()?
                .lines()
                .find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"))?
                .trim()
                .parse::<u64>()
                .ok()
        })
        .sum()
}

/// Section 8.6: a clip that has been loaded and never played wakes its media process and the
/// proxy's threads a few times a second (the ping), and a seek of it is soon done.
fn test_media_process_idle() {
    let MediaPage {
        servo_test,
        webview,
        delegate: _delegate,
        server,
        list,
        ..
    } = media_page();
    let before = content_processes(&list);
    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "window.video = document.body.appendChild(document.createElement('video')); \
         video.preload = 'auto'; video.src = 'clip.webm'",
    );
    assert!(comes_true(&servo_test, &webview, "video.readyState >= 2"));
    let media = *content_processes(&list)
        .iter()
        .find(|process| !before.contains(process))
        .expect("A media process should have been started");
    // What the loading leaves to do.
    spin_for_at_most(&servo_test, Duration::from_secs(3), || true);
    let count = || {
        let proxy: u64 = before
            .iter()
            .map(|process| sleeps(*process, "preck-media"))
            .sum();
        (sleeps(media, ""), proxy)
    };
    let start = count();
    std::thread::sleep(Duration::from_secs(10));
    let end = count();
    let (media_wakes, proxy_wakes) = (end.0 - start.0, end.1 - start.1);

    let _ = evaluate_javascript(
        &servo_test,
        webview.clone(),
        "video.onseeked = () => { window.seek = performance.now() - window.sought; }; \
         window.sought = performance.now(); video.currentTime = 3",
    );
    assert!(comes_true(&servo_test, &webview, "window.seek >= 0"));
    let seek = evaluate_javascript(&servo_test, webview.clone(), "window.seek");
    println!(
        "Idle for 10 s: {media_wakes} wakes of the media process, {proxy_wakes} of the proxy; \
         a seek of the paused clip took {seek:?} ms"
    );
    assert!(
        media_wakes <= MOST_IDLE_WAKES_OF_A_MEDIA_PROCESS,
        "{media_wakes} wakes of the media process in 10 s"
    );
    assert!(
        proxy_wakes <= MOST_IDLE_WAKES_OF_A_PROXY,
        "{proxy_wakes} wakes of the proxy in 10 s"
    );
    let Ok(JSValue::Number(seek)) = seek else {
        panic!("{seek:?}");
    };
    assert!(seek < 1000., "The seek took {seek} ms");
    server.close();
}

/// The limits of section 8.6, in 10 seconds: all threads of the media process, and the threads of
/// the content process that speak with it.
const MOST_IDLE_WAKES_OF_A_MEDIA_PROCESS: u64 = 40;
const MOST_IDLE_WAKES_OF_A_PROXY: u64 = 80;

/// Issue #460: a report ends the media process of the content process that made it, and no
/// other.
fn test_media_process_of_the_other_page() {
    let MediaPage {
        servo_test,
        webview,
        delegate,
        server,
        url,
        list,
    } = media_page();
    // A second tab has an event loop, and so a content process, of its own.
    let other = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(url)
        .delegate(delegate.clone())
        .build();
    assert!(wait_for_title(&servo_test, &other, "media"));

    let start_playing = |webview: &WebView| {
        let before = content_processes(&list);
        let _ = evaluate_javascript(&servo_test, webview.clone(), "play()");
        assert!(comes_true(&servo_test, webview, "video.currentTime > 0.5"));
        let started: Vec<u32> = content_processes(&list)
            .into_iter()
            .filter(|process| !before.contains(process))
            .collect();
        assert_eq!(started.len(), 1, "Each page should get a media process");
        started[0]
    };
    let media = start_playing(&webview);
    let other_media = start_playing(&other);
    // The clip is short: the other one waits while the first is found not to answer.
    let _ = evaluate_javascript(
        &servo_test,
        other.clone(),
        "video.pause(); window.paused = video.currentTime",
    );

    signal(media, "-STOP");
    assert!(comes_true(&servo_test, &webview, "video.error !== null"));
    assert!(goes_away(&servo_test, media));

    let _ = evaluate_javascript(&servo_test, other.clone(), "video.play()");
    assert!(
        comes_true(
            &servo_test,
            &other,
            "video.currentTime > window.paused + 0.5"
        ),
        "The other page should play on in its own media process"
    );
    assert_eq!(
        evaluate_javascript(&servo_test, other, "video.error === null"),
        Ok(JSValue::Boolean(true))
    );
    assert!(PathBuf::from(format!("/proc/{other_media}")).exists());
    server.close();
}
