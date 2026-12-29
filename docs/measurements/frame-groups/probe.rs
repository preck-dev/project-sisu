/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Measures the time of a picture while a page is scrolled (issue #1568). Not a test of the suite:
//! copy it to `components/servo/tests/`, give it a `[[test]]` in `components/servo/Cargo.toml` (as
//! `job.sh` does) and run it with `PROBE_URL` set, see `README.md`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use servo::{
    DeviceIntRect, JSValue, LoadStatus, RenderingContext, Scroll, ServoBuilder,
    SoftwareRenderingContext, WebView, WebViewBuilder, WebViewDelegate, WebViewPoint,
    WebViewVector,
};
use url::Url;
use webrender_api::units::{DevicePoint, DeviceVector2D};

#[derive(Default)]
struct Delegate {
    new_frame: Cell<bool>,
}

impl WebViewDelegate for Delegate {
    // The picture is painted by the measuring loop, not here.
    fn notify_new_frame_ready(&self, _: WebView) {
        self.new_frame.set(true);
    }
}

/// Processor time of the whole process, all threads.
fn processor_time() -> Duration {
    // SAFETY: getrusage only writes into the structure that it is given.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut usage);
        usage
    };
    let of = |time: libc::timeval| {
        Duration::from_secs(time.tv_sec as u64) + Duration::from_micros(time.tv_usec as u64)
    };
    of(usage.ru_utime) + of(usage.ru_stime)
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

#[test]
fn probe() {
    let Ok(address) = std::env::var("PROBE_URL") else {
        return;
    };
    let context = Rc::new(
        SoftwareRenderingContext::new(PhysicalSize {
            width: 1280,
            height: 800,
        })
        .expect("Could not create SoftwareRenderingContext"),
    );
    context.make_current().unwrap();
    let servo = ServoBuilder::default().build();
    let delegate = Rc::new(Delegate::default());
    let webview = WebViewBuilder::new(&servo, context.clone())
        .delegate(delegate.clone())
        .url(Url::parse(&address).unwrap())
        .build();

    let spin = |time: Duration, until: &dyn Fn() -> bool| {
        let end = Instant::now() + time;
        while Instant::now() < end && !until() {
            servo.spin_event_loop();
            if delegate.new_frame.take() {
                webview.paint();
                context.present();
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    spin(Duration::from_secs(45), &|| {
        webview.load_status() == LoadStatus::Complete
    });
    let loaded = webview.load_status() == LoadStatus::Complete;
    spin(Duration::from_secs(8), &|| false);

    let frames = Rc::new(RefCell::new(None));
    let result = frames.clone();
    webview.evaluate_javascript("document.querySelectorAll('iframe').length", move |value| {
        *result.borrow_mut() = Some(value);
    });
    spin(Duration::from_secs(10), &|| frames.borrow().is_some());
    let frames = match &*frames.borrow() {
        Some(Ok(JSValue::Number(number))) => *number as i64,
        _ => -1,
    };

    let whole = DeviceIntRect::from_size(context.size2d().to_i32().cast_unit());
    // A picture before the first scroll, to see what the build draws.
    if let Ok(path) = std::env::var("PROBE_PICTURE") {
        webview.paint();
        let picture = context.read_to_image(whole).unwrap();
        picture.save(path.replace(".png", "-start.png")).unwrap();
    }
    let one = DeviceIntRect::from_size((1, 1).into());
    let mut times = Vec::new();
    let mut new_frames = 0;
    let mut processor = Duration::ZERO;
    for step in 0..340 {
        if step == 40 {
            processor = processor_time();
        }
        // Down for 20 steps of 16 pixels, then up again.
        let delta = if (step / 20) % 2 == 0 { 16. } else { -16. };
        delegate.new_frame.set(false);
        webview.notify_scroll_event(
            Scroll::Delta(WebViewVector::Device(DeviceVector2D::new(0., delta))),
            WebViewPoint::Device(DevicePoint::new(640., 790.)),
        );
        let end = Instant::now() + Duration::from_millis(100);
        while !delegate.new_frame.get() && Instant::now() < end {
            servo.spin_event_loop();
            std::thread::sleep(Duration::from_micros(100));
        }
        let got = delegate.new_frame.take();
        let start = Instant::now();
        webview.paint();
        // Reading a pixel waits until the picture is drawn.
        context.read_to_image(one);
        let time = start.elapsed().as_secs_f64() * 1000.;
        context.present();
        if step >= 40 {
            times.push(time);
            new_frames += usize::from(got);
        }
    }
    let processor = (processor_time() - processor).as_secs_f64() * 1000. / 300.;

    if let Ok(path) = std::env::var("PROBE_PICTURE") {
        webview.paint();
        context.read_to_image(whole).unwrap().save(path).unwrap();
    }
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    println!(
        "RESULT loaded={loaded} frames={frames} new={new_frames} median_ms={:.3} mean_ms={mean:.3} cpu_ms={processor:.3}",
        median(times)
    );
}
