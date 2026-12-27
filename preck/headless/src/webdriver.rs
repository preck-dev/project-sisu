// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A small WebDriver client for servoshell's WebDriver server.
//!
//! It speaks the W3C WebDriver protocol, so it works against any server that does, but it only has
//! the commands this crate needs.

use std::time::Duration;

use base64::Engine;
use serde_json::{Value, json};

use crate::error::{Error, Result, ResultExt};
use crate::http;

/// The key under which WebDriver names an element in a JSON answer.
const ELEMENT_KEY: &str = "element-6066-11e4-a52e-4f735466cecf";

/// How long one request may take before it is given up. Navigation has its own, shorter, limit set
/// with the page load timeout; this one only has to be longer.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(600);

/// A client for one WebDriver server and, once [`Client::new_session`] has been called, one session.
pub struct Client {
    address: String,
    session_id: Option<String>,
    last_session_id: Option<String>,
    transcript: Vec<String>,
    echo: bool,
}

impl Client {
    /// A client for the server at `address` (`host:port`). With `echo`, every request and answer is
    /// also printed to standard error as it happens.
    pub fn new(address: impl Into<String>, echo: bool) -> Self {
        Client {
            address: address.into(),
            session_id: None,
            last_session_id: None,
            transcript: Vec::new(),
            echo,
        }
    }

    /// Every request sent and every answer received so far, one line each.
    pub fn transcript(&self) -> &[String] {
        &self.transcript
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    fn log(&mut self, line: String) {
        if self.echo {
            eprintln!("{line}");
        }
        self.transcript.push(line);
    }

    /// Sends one command and returns the `value` of the answer.
    fn command(&mut self, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
        let payload = body.as_ref().map(|body| body.to_string());
        match &payload {
            Some(payload) => self.log(format!("> {method} {path} {}", shorten(payload))),
            None => self.log(format!("> {method} {path}")),
        }
        let response = http::request(
            &self.address,
            method,
            path,
            payload.as_deref().map(str::as_bytes),
            REQUEST_TIMEOUT,
        )?;
        let text = String::from_utf8_lossy(&response.body).into_owned();
        self.log(format!("< {} {}", response.status, shorten(&text)));
        let mut answer: Value = serde_json::from_str(&text).context(format!(
            "{method} {path}: the server's answer is not JSON (status {})",
            response.status
        ))?;
        let value = answer
            .get_mut("value")
            .map(Value::take)
            .ok_or_else(|| Error::new(format!("{method} {path}: the answer has no \"value\"")))?;
        if response.status >= 400 {
            let kind = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("error");
            let message = value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default();
            return Err(Error::new(format!(
                "{method} {path}: {kind} (status {}): {message}",
                response.status
            )));
        }
        Ok(value)
    }

    fn session_path(&self, rest: &str) -> Result<String> {
        let id = self
            .session_id
            .as_deref()
            .ok_or_else(|| Error::new("there is no open WebDriver session"))?;
        Ok(format!("/session/{id}{rest}"))
    }

    /// Whether the server is ready for a new session.
    pub fn ready(&mut self) -> Result<bool> {
        let value = self.command("GET", "/status", None)?;
        Ok(value.get("ready").and_then(Value::as_bool).unwrap_or(false))
    }

    /// Opens a session. The page load timeout is set to `page_load_timeout`.
    pub fn new_session(&mut self, page_load_timeout: Duration) -> Result<()> {
        let value = self.command(
            "POST",
            "/session",
            Some(json!({ "capabilities": { "alwaysMatch": {} } })),
        )?;
        let id = value
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::new("the answer to New Session has no sessionId"))?;
        self.session_id = Some(id.to_owned());
        self.last_session_id = Some(id.to_owned());
        let path = self.session_path("/timeouts")?;
        self.command(
            "POST",
            &path,
            Some(json!({ "pageLoad": page_load_timeout.as_millis() as u64 })),
        )?;
        Ok(())
    }

    /// Loads `url` and returns when the page has loaded.
    pub fn navigate(&mut self, url: &str) -> Result<()> {
        let path = self.session_path("/url")?;
        self.command("POST", &path, Some(json!({ "url": url })))?;
        Ok(())
    }

    pub fn title(&mut self) -> Result<String> {
        let path = self.session_path("/title")?;
        Ok(as_string(self.command("GET", &path, None)?))
    }

    pub fn current_url(&mut self) -> Result<String> {
        let path = self.session_path("/url")?;
        Ok(as_string(self.command("GET", &path, None)?))
    }

    /// Finds the first element that matches a CSS selector and returns its id.
    pub fn find_element(&mut self, css_selector: &str) -> Result<String> {
        let path = self.session_path("/element")?;
        let value = self.command(
            "POST",
            &path,
            Some(json!({ "using": "css selector", "value": css_selector })),
        )?;
        value
            .get(ELEMENT_KEY)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| Error::new("the answer to Find Element has no element"))
    }

    /// Clicks an element as a person does: the page gets a user activation from it.
    pub fn click_element(&mut self, element: &str) -> Result<()> {
        let path = self.session_path(&format!("/element/{element}/click"))?;
        self.command("POST", &path, Some(json!({})))?;
        Ok(())
    }

    /// The rendered text of an element.
    pub fn element_text(&mut self, element: &str) -> Result<String> {
        let path = self.session_path(&format!("/element/{element}/text"))?;
        Ok(as_string(self.command("GET", &path, None)?))
    }

    /// Runs a script as the body of a function and returns what it returns.
    pub fn execute(&mut self, script: &str) -> Result<Value> {
        let path = self.session_path("/execute/sync")?;
        self.command("POST", &path, Some(json!({ "script": script, "args": [] })))
    }

    /// Every cookie of the page, as WebDriver's Get All Cookies gives them (a JSON array).
    pub fn cookies(&mut self) -> Result<Value> {
        let path = self.session_path("/cookie")?;
        self.command("GET", &path, None)
    }

    /// The cookie of the page with this name, as Get Named Cookie gives it. A cookie that is not
    /// there is an error (`no such cookie`).
    pub fn cookie(&mut self, name: &str) -> Result<Value> {
        let path = self.session_path(&format!("/cookie/{name}"))?;
        self.command("GET", &path, None)
    }

    /// Adds a cookie to the page: `cookie` is the object that Add Cookie takes (`name`, `value`,
    /// and `httpOnly`, `path`, ...).
    pub fn add_cookie(&mut self, cookie: Value) -> Result<()> {
        let path = self.session_path("/cookie")?;
        self.command("POST", &path, Some(json!({ "cookie": cookie })))?;
        Ok(())
    }

    /// Deletes the cookie of the page with this name.
    pub fn delete_cookie(&mut self, name: &str) -> Result<()> {
        let path = self.session_path(&format!("/cookie/{name}"))?;
        self.command("DELETE", &path, None)?;
        Ok(())
    }

    /// Deletes every cookie of the page.
    pub fn delete_all_cookies(&mut self) -> Result<()> {
        let path = self.session_path("/cookie")?;
        self.command("DELETE", &path, None)?;
        Ok(())
    }

    /// The visible text of the page, as the browser would give it to `innerText`.
    pub fn page_text(&mut self) -> Result<String> {
        let value = self
            .execute("return (document.body || document.documentElement || {}).innerText || '';")?;
        Ok(as_string(value))
    }

    /// If the page the session is on is the engine's own "could not load" page, the reason it
    /// gives. Servo does not tell WebDriver that a load failed: it navigates to an error page
    /// and reports success, so the page itself has to be recognised (see [`LOAD_ERROR_SCRIPT`]).
    pub fn load_error(&mut self) -> Result<Option<String>> {
        Ok(interpret_load_error(self.execute(LOAD_ERROR_SCRIPT)?))
    }

    /// A screenshot of the page as the bytes of a PNG file.
    pub fn screenshot(&mut self) -> Result<Vec<u8>> {
        let path = self.session_path("/screenshot")?;
        let encoded = as_string(self.command("GET", &path, None)?);
        Ok(base64::engine::general_purpose::STANDARD.decode(encoded.trim())?)
    }

    /// The handle of the window that the session is on.
    pub fn window(&mut self) -> Result<String> {
        let path = self.session_path("/window")?;
        Ok(as_string(self.command("GET", &path, None)?))
    }

    /// Opens a new tab and returns its handle. The session stays on the window it is on.
    pub fn new_window(&mut self) -> Result<String> {
        let path = self.session_path("/window/new")?;
        let value = self.command("POST", &path, Some(json!({ "type": "tab" })))?;
        value
            .get("handle")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| Error::new("the answer to New Window has no handle"))
    }

    /// Puts the session on the window with this handle.
    pub fn switch_to_window(&mut self, handle: &str) -> Result<()> {
        let path = self.session_path("/window")?;
        self.command("POST", &path, Some(json!({ "handle": handle })))?;
        Ok(())
    }

    /// Closes the window that the session is on. The session is on no open window then, until
    /// [`Client::switch_to_window`].
    pub fn close_window(&mut self) -> Result<()> {
        let path = self.session_path("/window")?;
        self.command("DELETE", &path, None)?;
        Ok(())
    }

    /// Closes the session. The server keeps running and can open another one.
    pub fn delete_session(&mut self) -> Result<()> {
        let path = self.session_path("")?;
        self.command("DELETE", &path, None)?;
        self.session_id = None;
        Ok(())
    }

    /// Asks servoshell to exit (a Servo extension to WebDriver). Needs a session to have been
    /// opened, and works after it has been closed.
    pub fn shutdown_server(&mut self) -> Result<()> {
        let session_id = self
            .last_session_id
            .clone()
            .ok_or_else(|| Error::new("no session was opened, so there is no session id to use"))?;
        let path = format!("/session/{session_id}/servo/shutdown");
        self.command("DELETE", &path, None)?;
        Ok(())
    }
}

/// Recognises the page that Servo shows when a page cannot be loaded (`neterror.html` in its
/// resources): the title is "Error loading page" and the body is one paragraph that starts with
/// "Could not load the requested page: ". All three must match, so an ordinary page with that
/// title is not taken for it. A page made on purpose to look exactly like it would be, which
/// cannot be told apart from the inside. An HTTP error status (404, 500) is not a load error:
/// the server's own page is shown and WebDriver does not report the status.
///
/// Returns the reason, or an empty string when the page is something else.
pub const LOAD_ERROR_SCRIPT: &str = "\
    var body = document.body;\
    if (document.title !== 'Error loading page' || !body || body.children.length !== 1) { return ''; }\
    var paragraph = body.children[0];\
    var prefix = 'Could not load the requested page: ';\
    var text = paragraph.textContent || '';\
    if (paragraph.tagName !== 'P' || text.indexOf(prefix) !== 0) { return ''; }\
    return text.slice(prefix.length).trim() || '(no reason given)';";

fn interpret_load_error(value: Value) -> Option<String> {
    match value {
        Value::String(reason) if !reason.is_empty() => Some(reason),
        _ => None,
    }
}

fn as_string(value: Value) -> String {
    match value {
        Value::String(text) => text,
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Keeps a transcript line readable: a screenshot answer is a few hundred kilobytes of base64.
fn shorten(text: &str) -> String {
    const LIMIT: usize = 160;
    if text.chars().count() <= LIMIT {
        return text.to_owned();
    }
    let head: String = text.chars().take(LIMIT).collect();
    format!("{head}… ({} characters)", text.chars().count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortens_long_lines_only() {
        assert_eq!(shorten("short"), "short");
        let long = "x".repeat(1000);
        let shortened = shorten(&long);
        assert!(shortened.ends_with("(1000 characters)"));
        assert!(shortened.len() < 300);
    }

    #[test]
    fn an_empty_answer_is_no_load_error() {
        assert_eq!(interpret_load_error(json!("")), None);
        assert_eq!(interpret_load_error(Value::Null), None);
        assert_eq!(
            interpret_load_error(json!("client error (Connect)")),
            Some("client error (Connect)".to_owned())
        );
    }

    #[test]
    fn commands_need_a_session() {
        let mut client = Client::new("127.0.0.1:1", false);
        let error = client.navigate("http://example.invalid/").unwrap_err();
        assert!(error.to_string().contains("no open WebDriver session"));
    }
}
