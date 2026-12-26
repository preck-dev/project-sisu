// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! One isolated run: start the engine, load a page, collect what is wanted, stop the engine.

use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::error::{Error, Result};
use crate::shell::{Shell, ShellOptions};
use crate::webdriver::Client;

/// What a run is told to do.
#[derive(Clone, Debug)]
pub struct LoadOptions {
    pub shell: ShellOptions,
    /// How long loading the page may take.
    pub page_load_timeout: Duration,
    /// Print the WebDriver traffic to standard error as it happens.
    pub echo_webdriver: bool,
}

impl Default for LoadOptions {
    fn default() -> Self {
        LoadOptions {
            shell: ShellOptions::default(),
            page_load_timeout: Duration::from_secs(60),
            echo_webdriver: false,
        }
    }
}

/// What a page gave.
#[derive(Debug)]
pub struct Page {
    /// The address of the page after loading (it may differ from the one asked for).
    pub url: String,
    pub title: String,
    /// The visible text of the page.
    pub text: String,
    /// The page as a PNG file.
    pub screenshot_png: Vec<u8>,
}

/// An engine process and an open WebDriver session on it. Both are closed by [`Run::finish`] and,
/// if that is not called, when the value is dropped.
pub struct Run {
    shell: Shell,
    pub client: Client,
}

impl Run {
    /// Starts a new engine process, with a profile of its own, and opens a session on it.
    pub fn start(options: &LoadOptions) -> Result<Run> {
        let shell = Shell::start(&options.shell)?;
        let mut client = Client::new(shell.address(), options.echo_webdriver);
        client.new_session(options.page_load_timeout)?;
        Ok(Run { shell, client })
    }

    /// Closes the session, stops the engine and deletes its profile. Returns the WebDriver
    /// transcript of the run.
    pub fn finish(mut self) -> Vec<String> {
        let _ = self.client.delete_session();
        let transcript = self.client.transcript().to_vec();
        self.shell.stop(&mut self.client);
        transcript
    }

    /// Kills servoshell at once, without asking it to exit, and leaves its content processes
    /// alone (see [`Shell::kill_engine_only`]). The profile is deleted when `self` is dropped.
    pub fn kill_engine(mut self) {
        self.shell.kill_engine_only();
    }

    /// The last part of what servoshell printed, for error messages.
    pub fn log_tail(&self) -> String {
        self.shell.log_tail()
    }

    /// The lines of servoshell's log that can say why a page was lost; see
    /// [`crate::shell::trouble_in`].
    pub fn trouble(&self) -> Vec<String> {
        self.shell.trouble()
    }

    /// The process ids of the engine's content processes; see [`Shell::content_processes`].
    pub fn content_processes(&self) -> Result<Vec<u32>> {
        self.shell.content_processes()
    }

    /// The process id of servoshell; see [`Shell::engine_process`].
    pub fn engine_process(&self) -> Option<u32> {
        self.shell.engine_process()
    }

    /// The content processes that have logged that the test lockdown is on; see
    /// [`Shell::content_processes_locked_down`].
    #[cfg(target_os = "linux")]
    pub fn content_processes_locked_down(&self) -> Vec<u32> {
        self.shell.content_processes_locked_down()
    }

    /// Those of `content` whose refused files are not written down; see
    /// [`Shell::without_the_log_of_files`].
    #[cfg(target_os = "linux")]
    pub fn without_the_log_of_files(&self, content: &[u32]) -> Vec<u32> {
        self.shell.without_the_log_of_files(content)
    }
}

/// Loads `url` in a new, isolated engine process and returns the page's screenshot and text.
pub fn load_page(url: &str, options: &LoadOptions) -> Result<Page> {
    let mut run = Run::start(options)?;
    let result = collect_page(&mut run, url);
    run.finish();
    result
}

/// Loads `url` in a run that is already started, and collects what the page gives, at once.
pub fn collect_page(run: &mut Run, url: &str) -> Result<Page> {
    open_page(&mut run.client, url)?;
    read_page(&mut run.client)
}

/// How long the page is left alone between two readings in [`collect_page_when`].
const READING_STEP: Duration = Duration::from_millis(100);

/// Like [`collect_page`], for a page that may finish after its load event, as a page does that
/// waits for a `fetch` or a timer. The page is read again every 100 ms until `finished` accepts a
/// reading or `patience` is over. The last reading is returned either way.
pub fn collect_page_when(
    run: &mut Run,
    url: &str,
    patience: Duration,
    finished: impl Fn(&Page) -> bool,
) -> Result<Page> {
    open_page(&mut run.client, url)?;
    read_until(
        patience,
        READING_STEP,
        || read_page(&mut run.client),
        finished,
    )
}

/// Like [`collect_page_when`], but reads only the page's text, for a page so heavy that its
/// screenshot takes longer than the engine gives one (10 s).
#[cfg(target_os = "linux")]
pub fn collect_text_when(
    run: &mut Run,
    url: &str,
    patience: Duration,
    finished: impl Fn(&str) -> bool,
) -> Result<String> {
    open_page(&mut run.client, url)?;
    read_until(
        patience,
        READING_STEP,
        || run.client.page_text(),
        |text| finished(text),
    )
}

/// What the page in the session gives right now.
fn read_page(client: &mut Client) -> Result<Page> {
    Ok(Page {
        url: client.current_url()?,
        title: client.title()?,
        text: client.page_text()?,
        screenshot_png: client.screenshot()?,
    })
}

/// Calls `read` until `finished` accepts what it gave or `patience` is over, with a pause of
/// `step` between two calls. Returns the last reading, accepted or not; a failed reading ends it.
fn read_until<T>(
    patience: Duration,
    step: Duration,
    mut read: impl FnMut() -> Result<T>,
    finished: impl Fn(&T) -> bool,
) -> Result<T> {
    let deadline = Instant::now() + patience;
    loop {
        let reading = read()?;
        if finished(&reading) || Instant::now() >= deadline {
            return Ok(reading);
        }
        sleep(step);
    }
}

/// Navigates to `url`. Fails when the engine ends on its "could not load" page, which WebDriver
/// itself reports as a success.
pub fn open_page(client: &mut Client, url: &str) -> Result<()> {
    client.navigate(url)?;
    match client.load_error()? {
        Some(reason) => Err(Error::new(format!(
            "the page could not be loaded: {url}: {reason}"
        ))),
        None => Ok(()),
    }
}

/// What reading one element over WebDriver gave, with the traffic that led to it.
#[derive(Debug)]
pub struct ElementReading {
    pub text: String,
    pub transcript: Vec<String>,
}

/// Opens a session on a new engine process, navigates to `url`, reads the text of the first
/// element that matches `selector`, and closes the session.
pub fn read_element(url: &str, selector: &str, options: &LoadOptions) -> Result<ElementReading> {
    let mut run = Run::start(options)?;
    let result = (|| -> Result<String> {
        open_page(&mut run.client, url)?;
        let element = run.client.find_element(selector)?;
        run.client.element_text(&element)
    })();
    let transcript = run.finish();
    Ok(ElementReading {
        text: result?,
        transcript,
    })
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    const STEP: Duration = Duration::from_millis(1);

    #[test]
    fn a_reading_that_is_accepted_at_once_is_read_once() {
        let calls = Cell::new(0);
        let read = || {
            calls.set(calls.get() + 1);
            Ok(calls.get())
        };
        let reading = read_until(Duration::from_secs(5), STEP, read, |_| true);
        assert_eq!(reading.expect("reading"), 1);
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn a_page_that_finishes_late_is_read_until_it_has() {
        let calls = Cell::new(0);
        let read = || {
            calls.set(calls.get() + 1);
            Ok(calls.get())
        };
        let reading = read_until(Duration::from_secs(5), STEP, read, |count| *count == 3);
        assert_eq!(reading.expect("reading"), 3);
    }

    #[test]
    fn a_page_that_never_finishes_gives_its_last_reading() {
        let calls = Cell::new(0);
        let read = || {
            calls.set(calls.get() + 1);
            Ok(calls.get())
        };
        let reading = read_until(Duration::from_millis(20), STEP, read, |_| false);
        assert_eq!(reading.expect("reading"), calls.get());
        assert!(calls.get() > 1, "the page was read {} time(s)", calls.get());
    }

    #[test]
    fn without_patience_the_page_is_read_once() {
        let calls = Cell::new(0);
        let read = || {
            calls.set(calls.get() + 1);
            Ok(calls.get())
        };
        let reading = read_until(Duration::ZERO, STEP, read, |_| false);
        assert_eq!(reading.expect("reading"), 1);
    }

    #[test]
    fn a_reading_that_fails_ends_the_waiting() {
        let read = || -> Result<u32> { Err(Error::new("the engine is gone")) };
        let reading = read_until(Duration::from_secs(5), STEP, read, |_| false);
        assert!(reading.is_err());
    }
}
