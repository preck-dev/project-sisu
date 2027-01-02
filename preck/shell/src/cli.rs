// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The command line.

use std::path::PathBuf;

use crate::card_list::Asks;
use crate::check_tabs;
use crate::data_folder::Nothing;
use crate::look::{Choice, Scheme};
use crate::settings::tree::Mode;

pub const USAGE: &str = concat!(
    "\
preck-shell: a minimal browser window, with an address bar, back, forward and reload.

Usage:
  preck-shell [OPTIONS] [ADDRESS]

ADDRESS is a web address, or the path of a file. With none, the window opens on the new tab page.

Options:
  --welcome            Open the welcome page in the first tab, as the first-run screen does when
                       it is finished. It cannot be combined with an address or with --check.
  --first-run          Show the first-run screen before the window, if the profile has no record
                       of it. The screen is not yet shown without this option.
  --check-first-run    Show the first-run screen, go through it with the keys, choose \"Privacy
                       first\" and go on to the window. Needs --screenshot FILE: a picture of
                       each view of the screen is saved beside FILE. Nothing of the screen is
                       written.
  --check              Run the self-check: load two test pages, type the address of the second,
                       go back, go forward and reload, then press Tab through every control
                       and F6 between the interface and the page, and compare what the engine
                       and the window report with what each step should cause. Prints one line
                       per step. Exit code 0: every step did what it should; 1: one did not, or
                       the check timed out. Each step is printed when it starts, and a check in
                       the window that hangs is ended after 180 seconds, with the step it was in.
  --check-start-pages  Run the check that opening the window's own pages causes no network
                       request: open the welcome page, press Tab three times and Space to reach
                       and press Continue, which opens the new tab page. Exit code 0 only if the
                       engine was asked for about:blank and nothing else, and reported nothing
                       else, all the way. Cannot be combined with an address, --check or
                       --welcome.
  --check-tabs         Run the page test of the tabs: open three tabs on three pages, switch
                       between them with the keys, close one, open it again, move one, and
                       compare what the window shows with what each step should cause. It turns
                       on \"the tabs from last time\" in the profile
                       folder, which --profile must name, and writes its three pages there.
                       Exit code 0 only if every step did what it should.
  --check-tabs-again   The second half of that test, run after it with the same --profile: the
                       window starts, and the three tabs must be there, in the order they were
                       left. It then ends the engine's drawing and looks at what the window
                       says. Cannot be combined with an address or another check.
  --check-tabs-restarted
                       The third part, run after --check-tabs-again with the same --profile:
                       the three tabs must be there, none loaded until it is gone to. Cannot
                       be combined with an address or another check.
  --check-tabs-windows Run the page test of the tabs with two windows: open page one in one
                       window and pages two and three in another, wait until the tabs of both
                       are written, say that the check passed, and wait to be killed. It
                       turns on \"the tabs from last time\" in the profile folder, which
                       --profile must name. Cannot be combined with an address or another check.
  --check-tabs-windows-again
                       The second half of that test, run after it with the same --profile: both
                       windows must come back; the second is closed, then the first. With
                       --screenshot FILE it saves a picture of each window beside FILE.
  --check-tabs-windows-restarted
                       The third part, run after --check-tabs-windows-again with the same
                       --profile: only the window that was closed last must come back.
  --check-downloads    Run the page test of downloads: a small server on the loopback address
                       sends a file, the window takes it, the button appears, the panel and
                       the page `about:downloads` show it, and \"Clear the list\" empties the
                       list. Needs --profile DIR and --downloads-folder DIR. Exit code 0 only if
                       every step did what it should.
  --downloads-folder DIR
                       Put downloaded files in the folder DIR instead of the system's folder
                       for downloads.
  --check-location     Run the page test of the location: the engine, with no window, is given
                       a place, and pages of a small server on the loopback address that ask
                       for the position are told the place and nothing else. Prints one line
                       per step. Exit code 0 only if every step did what it should. Runs
                       alone.
  --check-system-location
                       Run the page test of the system's location service: the engine, with no
                       window, is given a stand-in for the service, and pages of a small
                       server on the loopback address ask for the position after the person
                       chose the service in Settings. On Windows it also asks the real
                       service once. Prints one line per step. Exit code 0 only if every step
                       did what it should. Runs alone.
  --check-place        Run the page test of the place in Settings, in the window: a small server
                       on the loopback address sends a page that watches the position; the
                       window opens Settings at the place, refuses a latitude beyond 90, keeps
                       coordinates as three decimals, and the page, told nothing while Settings
                       is in front of it, is told the place when Back shows it again. Needs
                       --profile DIR. Exit code 0 only if every step did what it should.
  --check-stop         Run the page test of stopping a load: a small server on the loopback
                       address, one of whose addresses is never answered; the load is stopped
                       with the button and with Escape. Cannot be combined with an address or
                       another check.
  --check-windows      Run the page test of a second window: a small server on the loopback
                       address sets a cookie for a page of the first window, \"New window\"
                       opens a second, whose page reads the cookie, and the windows are
                       closed one after the other. Cannot be combined with an address or
                       another check. With --screenshot FILE it saves pictures of the second
                       window and of the menu beside FILE.
  --check-private WORD
                       Run the page test of a private window: a page of one stores WORD (letters
                       and digits) wherever a site can, the window is closed, and another private
                       window and the ordinary one find nothing. --check-private-control WORD
                       stores it from the ordinary window instead, and --check-private-look
                       opens a private window and leaves it alone; with --screenshot FILE that
                       one saves pictures of it beside FILE and ends. Each runs alone, with no
                       address.
  --check-typing       Open two pages of the program's own and type in the address field, one
                       character at a time, with a bookmark and open tabs to suggest. Nothing may
                       be sent while typing; the automated checks watch that with strace. Needs
                       --profile DIR. Exit code 0 only if every step did what it should.
  --check-typing-enter TEXT
                       With --check-typing: at the end, type TEXT and press Enter.
  --screenshot FILE    Save a PNG of the window to FILE and exit, once the page has loaded (with
                       --check: once the check has finished, and also one PNG for each control
                       that has the keyboard, named for it: shell.png gives shell-back.png).
                       A run that has not ended after 180 seconds ends with an error.
  --after-notification
                       With --screenshot and an address: wait until the page has been allowed
                       to show a notification and the window shows it, then take the picture.
                       The window stays open, and the run fails when the time is up, if no
                       notification is shown.
  --lists FILE         Put every request of a page to the content blocker, with the lists file
                       FILE (the form of docs/design/blocker-lists.md). Without it nothing is
                       blocked: no lists file is shipped with the program yet.
  --check-smooth       Scroll a page for ten seconds with the wheel's steps (the page at
                       ADDRESS, or one of the program's own), open and close a tab and the
                       menu, print how smooth it was, and exit. The report holds no address.
  --profile DIR        Keep bookmarks, history, settings, the open tabs and what websites store
                       in the folder DIR instead of the account's own folder
                       (%LOCALAPPDATA%\\web-browser on Windows, ~/.local/share/web-browser or
                       $XDG_DATA_HOME/web-browser elsewhere). One window at a time uses a
                       folder: a second start hands its address to the first window.
  --no-profile         Keep nothing: all of it is gone when the window closes. A run of a check
                       or for a picture does this too, unless --profile names a folder.
  --stats              Print, on exit, how long getting each picture of the page into the window
                       took.
  --software           Draw the window on the processor. Without it the graphics card draws it,
                       and the processor where there is no card that can.
  --card-for-pages     Draw the pages on the graphics card too. Without it the processor draws
                       them, unless the card's driver is on the list of those tried, which is
                       still empty. Only on Windows does a page's WebGL survive the loss of
                       the card. On Windows the page's picture then stays on the card.
  --share-picture      With --card-for-pages. Changes nothing: the picture stays on the card
                       without it.
  --lose-card          With --check: take the graphics device away under the window, which must
                       go on with a new one; with --card-for-pages the pages' device too.
  --multiprocess       Run pages in content processes of their own, apart from the window. On
                       without it on Windows, unless Settings turn it off; off elsewhere. The
                       processes are locked down only with --sandbox, and without that the split
                       is no protection against a harmful page.
  --one-process        Run pages in the window's own process, whatever the system and Settings
                       say. It cannot be combined with --multiprocess or --sandbox. A window that
                       is open already keeps the way it was started.
  --sandbox            Lock the content processes down, as far as the lockdown is built for this
                       system; it implies --multiprocess. Off without it. The lockdown is for
                       testing and is not a security boundary: docs/shell.md says what it holds
                       and what it does not. It opens a window of its own where one is open.
  --system-title-bar   Keep the system's title bar, with the row of tabs under it. Without it
                       the tabs are in the title bar, on Windows and Linux.
  --size WxH           The size of the window in logical pixels. Default 1100x800.
  --licences           Open the window on the page of third-party licences: the licences of the
                       packages this program is built from, with the tag or commit that its source
                       is at. The page is part of the program, so this needs no network and no
                       other file. It cannot be combined with an address, --check, --welcome or
                       --check-start-pages.
  --write-licences FILE
                       Write that page (HTML) to FILE and exit. No window is opened. With `-`, the
                       page is printed on standard output. It cannot be combined with another
                       option.
  --colours NAME       The colours to draw the window in: system (the default: what Settings
                       says, or else the system, which is light or dark, or a contrast theme
                       on Windows), light,
                       dark or high-contrast. The window's own colours only; pages are not
                       changed. docs/design/ux/palette.md says more.
  --palette NAME       The palette of those colours, in place of the one chosen in Settings:
                       fjord (the usual), birch, aurora or kaamos, which is dark only. High
                       contrast is the same in every one.
  -h, --help           Print this text.
  -V, --version        Print the version.

Exit code 2: the command line was wrong, or the window could not be opened.

Source code: ",
    env!("CARGO_PKG_REPOSITORY"),
    "\n\
Licences: this program is made available by Preck.Dev under the Mozilla Public License 2.0.
`--licences` shows the licences of the packages it is built from, and the tag or commit that its
source is at.
"
);

/// Which page test of a private window (`app/windows/private_check.rs`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PrivateCheck {
    /// The word is stored by a page of a private window.
    Private(String),
    /// The same in the ordinary window, so that the search for the word is seen to work.
    Control(String),
    /// The mark, title, tree and pictures of a private window.
    Look,
}

/// What the command line asks for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Options {
    /// The page to open, as typed.
    pub address: Option<String>,
    pub check: bool,
    /// Open the welcome page in the first tab.
    pub welcome: bool,
    /// Show the first-run screen if the profile has no record of it.
    pub first_run: bool,
    /// Show the first-run screen and go through it with the keys (`first_run_window.rs`).
    pub check_first_run: bool,
    /// This program is the first-run screen. The program adds the option when it starts itself.
    pub first_run_screen: bool,
    /// The addresses that waited for the first-run screen, to be opened each in a tab in front,
    /// in this order: the one given at the start where it goes behind the welcome page (rule
    /// FR8), and those of later starts (rule FR12). Set at the start.
    pub then_open: Vec<String>,
    /// The mode that the first-run screen ended with, for a run that keeps nothing. Set at the
    /// start.
    pub mode: Option<Mode>,
    /// Run the check that opening the window's own pages causes no network request.
    pub check_start_pages: bool,
    /// Run the page test of the tabs, or its second half, which is the start after it
    /// (`check_tabs.rs`).
    pub check_tabs: bool,
    pub check_tabs_again: bool,
    pub check_tabs_restarted: bool,
    /// Run one of the three parts of the page test of the tabs with two windows
    /// (`app/windows/tabs_check.rs`).
    pub check_tabs_windows: Option<check_tabs::Run>,
    /// Run the page test of typing in the address field (`check_typing.rs`), and, as its
    /// control, send this text with Enter at the end.
    pub check_typing: bool,
    pub check_typing_enter: Option<String>,
    pub screenshot: Option<PathBuf>,
    /// With a screenshot of a page: wait until a notification is shown before taking it (issue
    /// #333).
    pub after_notification: bool,
    pub stats: bool,
    /// A lists file for the content blocker (issue #248). With none, nothing is blocked.
    pub lists: Option<PathBuf>,
    /// The folder where what a person does is kept (`data_folder.rs`): what `--profile` names,
    /// and, when the window starts, the folder that is in use; none where nothing is kept.
    pub profile: Option<PathBuf>,
    /// Keep nothing (`--no-profile`).
    pub no_profile: bool,
    /// Why nothing is kept, set at the start, and not by the command line.
    pub keeps_nothing: Option<Nothing>,
    /// Not an option: what the window says at the start of why the processor draws the pages
    /// after the program ended early (`card_start.rs`).
    pub say_of_card: Option<&'static str>,
    /// The window holds its folder, and takes what a second start hands over. Set at the start.
    pub takes_second_starts: bool,
    /// The size of the window, in logical pixels.
    pub size: (u32, u32),
    /// Keep the system's title bar (`--system-title-bar`), and do not draw one.
    pub system_title_bar: bool,
    /// Which colours to draw the window in: the system's choice, or one of the three variants.
    pub colours: Choice,
    /// Which of the four palettes (`--palette`).
    pub palette: Option<Scheme>,
    /// Open the window on the page of third-party licences (`licences.rs`).
    pub licences: bool,
    /// Write that page to this file, or to standard output for `-`, and exit with no window.
    pub write_licences: Option<String>,
    /// The folder that downloads go to, instead of the system's (`--downloads-folder`).
    pub downloads_folder: Option<PathBuf>,
    /// Run the page test of downloads in the window (`check_downloads.rs`).
    pub check_downloads: bool,
    /// Run the page test of the location on the engine, with no window (`check_location.rs`).
    pub check_location: bool,
    /// Run the page test of the system's location service on the engine, with a stand-in for the
    /// service (`check_system_location.rs`); on Windows it also asks the real service once.
    pub check_system_location: bool,
    /// Run the page test of the place in Settings in the window (`check_place.rs`).
    pub check_place: bool,
    /// Scroll a page, open and close a tab and the menu, and print how smooth it was
    /// (`smooth.rs`).
    pub check_smooth: bool,
    /// Run the page test of stopping a load in the window (`check_stop.rs`).
    pub check_stop: bool,
    /// Run the page test of a second window (`app/windows/check.rs`).
    pub check_windows: bool,
    /// The page test of a private window that was asked for (`--check-private`,
    /// `--check-private-control`, `--check-private-look`).
    pub check_private: Option<PrivateCheck>,
    /// Run pages in content processes (`content_process.rs`).
    pub multiprocess: bool,
    /// `--one-process`: pages run in the window's process, whatever the setting says.
    pub one_process: bool,
    /// Lock the content processes down; `multiprocess` is then set too.
    pub sandbox: bool,
    /// `--software`: the processor draws the window (`drawing.rs`).
    pub software: bool,
    /// `--card-for-pages`: the engine draws the pages on the system's graphics adapter.
    pub card_for_pages: bool,
    /// `--share-picture`: changes nothing; wherever the card draws, the picture is handed to
    /// the window as a shared texture (Windows).
    pub share_picture: bool,
    /// `--lose-card`: with `--check`, the graphics device is destroyed under the window, which
    /// must go on with a new one.
    pub lose_card: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            address: None,
            check: false,
            welcome: false,
            first_run: false,
            check_first_run: false,
            first_run_screen: false,
            then_open: Vec::new(),
            mode: None,
            check_start_pages: false,
            check_tabs: false,
            check_tabs_again: false,
            check_tabs_restarted: false,
            check_tabs_windows: None,
            check_typing: false,
            check_typing_enter: None,
            screenshot: None,
            after_notification: false,
            stats: false,
            lists: None,
            profile: None,
            no_profile: false,
            keeps_nothing: None,
            say_of_card: None,
            takes_second_starts: false,
            size: (1100, 800),
            system_title_bar: false,
            colours: Choice::System,
            palette: None,
            licences: false,
            write_licences: None,
            downloads_folder: None,
            check_downloads: false,
            check_location: false,
            check_system_location: false,
            check_place: false,
            check_smooth: false,
            check_stop: false,
            check_windows: false,
            check_private: None,
            multiprocess: false,
            one_process: false,
            sandbox: false,
            software: false,
            card_for_pages: false,
            share_picture: false,
            lose_card: false,
        }
    }
}

impl Options {
    /// Whether this start keeps to itself and hands no address to a window that is open: a run
    /// that ends by itself, a page that belongs to this start, and `--sandbox`, as the window
    /// that is open may have no lockdown.
    pub fn stays_here(&self) -> bool {
        self.has_time_limit() ||
            self.check_private.is_some() ||
            self.licences ||
            self.welcome ||
            self.sandbox
    }

    /// Whether this start runs pages in content processes. What the command line asks for holds;
    /// without either option they are used where they are the default (`default_on`), unless
    /// Settings turn them off (`turned_off`, which is read only then).
    pub fn runs_content_processes(
        &self,
        default_on: bool,
        turned_off: impl FnOnce() -> bool,
    ) -> bool {
        self.multiprocess || (default_on && !self.one_process && !turned_off())
    }

    /// Whether this start locks its content processes down (`--sandbox`). `main` turns the
    /// lockdown on by this and [`Options::card_asks`] holds the card back by it, so a lockdown
    /// that becomes a default is decided here, for both.
    pub fn locks_down_content_processes(&self) -> bool {
        self.sandbox
    }

    /// What this start asks of the card (`card_list.rs`). What is known of earlier ends is
    /// filled in once the profile is held (`card_start.rs`).
    pub fn card_asks(&self, turned_off: bool) -> Asks {
        Asks {
            software: self.software,
            card_for_pages: self.card_for_pages,
            turned_off,
            ended_early: false,
            ended_often: false,
            sandbox: self.locks_down_content_processes(),
        }
    }

    /// Whether the run has a time limit (`limit.rs`): a check in the window, or a run that
    /// ends by itself once it has saved a picture.
    pub fn has_time_limit(&self) -> bool {
        self.screenshot.is_some() ||
            self.check_windows ||
            matches!(
                self.check_private,
                Some(PrivateCheck::Private(_) | PrivateCheck::Control(_))
            ) ||
            self.check_tabs_windows.is_some() ||
            self.has_another_check()
    }

    /// Whether a check other than that of a second window was asked for.
    fn has_another_check(&self) -> bool {
        self.check ||
            self.check_start_pages ||
            self.check_tabs ||
            self.check_tabs_again ||
            self.check_tabs_restarted ||
            self.check_typing ||
            self.check_downloads ||
            self.check_place ||
            self.check_smooth ||
            self.check_stop ||
            self.check_first_run
    }
}

#[derive(Debug, Eq, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "one value, made once at the start of the program"
)]
pub enum Command {
    Run(Options),
    Help,
    Version,
}

impl Options {
    /// The options of a window that "New window" opens (rule WN1): those of the program, without
    /// what only its first window does: the address it was given, a check or a picture.
    pub fn for_another_window(&self) -> Options {
        Options {
            address: None,
            then_open: Vec::new(),
            welcome: false,
            check: false,
            check_start_pages: false,
            check_tabs: false,
            check_tabs_again: false,
            check_tabs_restarted: false,
            check_tabs_windows: None,
            check_typing: false,
            check_typing_enter: None,
            screenshot: None,
            after_notification: false,
            stats: false,
            check_downloads: false,
            check_place: false,
            check_smooth: false,
            check_stop: false,
            check_windows: false,
            check_private: None,
            lose_card: false,
            // The first window has said it.
            say_of_card: None,
            ..self.clone()
        }
    }
}

/// Reads the arguments that follow the program's name.
pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut options = Options::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "-V" | "--version" => return Ok(Command::Version),
            "--check" => options.check = true,
            "--welcome" => options.welcome = true,
            "--check-start-pages" => options.check_start_pages = true,
            "--check-tabs" => options.check_tabs = true,
            "--check-tabs-again" => options.check_tabs_again = true,
            "--check-tabs-restarted" => options.check_tabs_restarted = true,
            "--check-tabs-windows" |
            "--check-tabs-windows-again" |
            "--check-tabs-windows-restarted" => {
                let which = match arg.as_str() {
                    "--check-tabs-windows" => check_tabs::Run::First,
                    "--check-tabs-windows-again" => check_tabs::Run::Again,
                    _ => check_tabs::Run::Restarted,
                };
                if options.check_tabs_windows.replace(which).is_some() {
                    return Err("the parts of --check-tabs-windows are run one by one".to_string());
                }
            },
            "--check-typing" => options.check_typing = true,
            "--check-typing-enter" => {
                let text = args.next().ok_or("--check-typing-enter needs a text")?;
                options.check_typing_enter = Some(text);
            },
            "--check-downloads" => options.check_downloads = true,
            "--check-location" => options.check_location = true,
            "--check-system-location" => options.check_system_location = true,
            "--check-place" => options.check_place = true,
            "--check-smooth" => options.check_smooth = true,
            "--check-stop" => options.check_stop = true,
            "--check-windows" => options.check_windows = true,
            "--check-private" | "--check-private-control" => {
                let word = args
                    .next()
                    .filter(|word| {
                        !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_alphanumeric())
                    })
                    .ok_or("--check-private needs a word of letters and digits")?;
                options.check_private = Some(if arg == "--check-private" {
                    PrivateCheck::Private(word)
                } else {
                    PrivateCheck::Control(word)
                });
            },
            "--check-private-look" => options.check_private = Some(PrivateCheck::Look),
            "--downloads-folder" => {
                let path = args
                    .next()
                    .ok_or("--downloads-folder needs the path of a folder")?;
                options.downloads_folder = Some(PathBuf::from(path));
            },
            "--multiprocess" => options.multiprocess = true,
            "--one-process" => options.one_process = true,
            "--sandbox" => options.sandbox = true,
            "--software" => options.software = true,
            "--card-for-pages" => options.card_for_pages = true,
            "--share-picture" => options.share_picture = true,
            "--lose-card" => options.lose_card = true,
            "--system-title-bar" => options.system_title_bar = true,
            "--stats" => options.stats = true,
            "--first-run" => options.first_run = true,
            "--check-first-run" => options.check_first_run = true,
            crate::first_run::SCREEN_OPTION => options.first_run_screen = true,
            "--after-notification" => options.after_notification = true,
            "--lists" => {
                let path = args
                    .next()
                    .ok_or("--lists needs the path of a lists file")?;
                options.lists = Some(PathBuf::from(path));
            },
            "--profile" => {
                let path = args.next().ok_or("--profile needs the path of a folder")?;
                options.profile = Some(PathBuf::from(path));
            },
            "--no-profile" => options.no_profile = true,
            "--licences" => options.licences = true,
            "--write-licences" => {
                let file = args
                    .next()
                    .ok_or("--write-licences needs a file name, or - for standard output")?;
                options.write_licences = Some(file);
            },
            "--screenshot" => {
                let path = args.next().ok_or("--screenshot needs a file name")?;
                options.screenshot = Some(PathBuf::from(path));
            },
            "--size" => {
                let size = args.next().ok_or("--size needs a size such as 1100x800")?;
                options.size = parse_size(&size)?;
            },
            "--colours" => {
                let name = args
                    .next()
                    .ok_or_else(|| format!("--colours needs one of: {}", Choice::NAMES))?;
                options.colours = Choice::parse(&name)
                    .ok_or_else(|| format!("{name:?} is not one of: {}", Choice::NAMES))?;
            },
            "--palette" => {
                let name = args
                    .next()
                    .ok_or_else(|| format!("--palette needs one of: {}", Scheme::NAMES))?;
                options.palette = Scheme::parse(&name)
                    .map(Some)
                    .ok_or_else(|| format!("{name:?} is not one of: {}", Scheme::NAMES))?;
            },
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}")),
            _ => {
                if options.address.is_some() {
                    return Err("give one address at most".to_string());
                }
                options.address = Some(arg);
            },
        }
    }
    // There is nothing to lock down without content processes.
    options.multiprocess |= options.sandbox;
    if options.one_process && options.multiprocess {
        return Err("give --one-process without --multiprocess and --sandbox".to_string());
    }
    if options.card_for_pages && options.software {
        return Err("give --card-for-pages or --software, not both".to_string());
    }
    if options.share_picture && !options.card_for_pages {
        return Err("--share-picture needs --card-for-pages".to_string());
    }
    if options.lose_card && (!options.check || options.software) {
        return Err(
            "--lose-card tries the graphics card during --check: give --check, without --software"
                .to_string(),
        );
    }
    if options.no_profile && options.profile.is_some() {
        return Err(
            "--no-profile keeps nothing and --profile names a folder: give one of them".to_string(),
        );
    }
    if options.check_first_run && options.screenshot.is_none() {
        return Err("--check-first-run ends by itself: give --screenshot".to_string());
    }
    if options.check && options.address.is_some() {
        return Err("--check uses its own pages; leave the address out".to_string());
    }
    if options.after_notification && (options.screenshot.is_none() || options.address.is_none()) {
        return Err(
            "--after-notification waits for a page to show a notification before the picture: \
             give --screenshot and an address"
                .to_string(),
        );
    }
    if options.welcome && (options.address.is_some() || options.check) {
        return Err(
            "--welcome opens the first of two tabs, and the window has one: leave the address \
             and --check out"
                .to_string(),
        );
    }
    if options.check_start_pages && (options.address.is_some() || options.check || options.welcome)
    {
        return Err(
            "--check-start-pages opens the welcome page itself: leave the address, --check and \
             --welcome out"
                .to_string(),
        );
    }
    let tab_runs = [
        options.check_tabs,
        options.check_tabs_again,
        options.check_tabs_restarted,
    ]
    .iter()
    .filter(|asked| **asked)
    .count();
    if tab_runs > 0 {
        let others = options.address.is_some() ||
            options.check ||
            options.welcome ||
            options.check_start_pages ||
            options.licences ||
            tab_runs > 1;
        if others {
            return Err(
                "--check-tabs, --check-tabs-again and --check-tabs-restarted open their own \
                 pages, and run alone: leave the address, --check, --welcome, \
                 --check-start-pages and the other two out"
                    .to_string(),
            );
        }
        if options.profile.is_none() {
            return Err(
                "--check-tabs, --check-tabs-again and --check-tabs-restarted keep the tabs in a \
                 profile: give --profile DIR"
                    .to_string(),
            );
        }
    }
    if options.check_stop {
        let others = options.address.is_some() ||
            options.check ||
            options.welcome ||
            options.check_start_pages ||
            options.check_tabs ||
            options.check_tabs_again ||
            options.check_typing ||
            options.check_downloads ||
            options.check_place ||
            options.check_location ||
            options.check_system_location ||
            options.licences;
        if others {
            return Err(
                "--check-stop opens its own pages, and runs alone: leave the address and the \
                 other checks out"
                    .to_string(),
            );
        }
    }
    if options.check_windows &&
        (options.address.is_some() ||
            options.welcome ||
            options.check_tabs_windows.is_some() ||
            options.has_another_check())
    {
        return Err("--check-windows runs alone, with no address".to_string());
    }
    if options.check_private.is_some() &&
        (options.address.is_some() ||
            options.welcome ||
            options.check_windows ||
            options.check_tabs_windows.is_some() ||
            options.has_another_check())
    {
        return Err("--check-private runs alone, with no address".to_string());
    }
    if options.check_tabs_windows.is_some() {
        if options.address.is_some() || options.welcome || options.has_another_check() {
            return Err(
                "--check-tabs-windows opens its own pages, and runs alone: leave the address and \
                 the other checks out"
                    .to_string(),
            );
        }
        if options.profile.is_none() {
            return Err(
                "--check-tabs-windows keeps the tabs in a profile: give --profile DIR".to_string(),
            );
        }
    }
    if options.check_typing_enter.is_some() && !options.check_typing {
        return Err("--check-typing-enter is a part of --check-typing".to_string());
    }
    if options.check_typing {
        let others = options.address.is_some() ||
            options.check ||
            options.welcome ||
            options.check_start_pages ||
            options.check_tabs ||
            options.check_tabs_again ||
            options.check_tabs_restarted ||
            options.check_downloads ||
            options.check_place ||
            options.check_location ||
            options.check_system_location ||
            options.licences;
        if others {
            return Err(
                "--check-typing opens its own pages, and runs alone: leave the address and the \
                 other checks out"
                    .to_string(),
            );
        }
        if options.profile.is_none() {
            return Err(
                "--check-typing keeps its bookmark in a profile: give --profile DIR".to_string(),
            );
        }
    }
    if options.check_downloads {
        let others = options.address.is_some() ||
            options.check ||
            options.welcome ||
            options.check_start_pages ||
            options.check_tabs ||
            options.check_tabs_again ||
            options.check_tabs_restarted ||
            options.licences;
        if others {
            return Err(
                "--check-downloads opens its own pages, and runs alone: leave the address, \
                 --check, --welcome, --check-start-pages, --check-tabs and --licences out"
                    .to_string(),
            );
        }
        if options.profile.is_none() || options.downloads_folder.is_none() {
            return Err(
                "--check-downloads keeps its list in a profile and its files in a folder: give \
                 --profile DIR and --downloads-folder DIR"
                    .to_string(),
            );
        }
    }
    if options.check_place {
        let others = options.address.is_some() ||
            options.check ||
            options.welcome ||
            options.check_start_pages ||
            options.check_tabs ||
            options.check_tabs_again ||
            options.check_tabs_restarted ||
            options.check_downloads ||
            options.check_location ||
            options.check_system_location ||
            options.licences;
        if others {
            return Err(
                "--check-place opens its own page, and runs alone: leave the address, --check, \
                 --welcome, --check-start-pages, --check-tabs, --check-downloads, \
                 --check-location and --licences out"
                    .to_string(),
            );
        }
        if options.profile.is_none() {
            return Err(
                "--check-place keeps the place in a profile: give --profile DIR".to_string(),
            );
        }
    }
    if options.check_location {
        let alone = Options {
            check_location: true,
            multiprocess: options.multiprocess,
            one_process: options.one_process,
            sandbox: options.sandbox,
            ..Options::default()
        };
        if options != alone {
            return Err(
                "--check-location starts the engine with no window and runs alone: leave every \
                 option but --multiprocess, --one-process, --sandbox and the address out"
                    .to_string(),
            );
        }
    }
    if options.check_system_location {
        let alone = Options {
            check_system_location: true,
            multiprocess: options.multiprocess,
            one_process: options.one_process,
            sandbox: options.sandbox,
            ..Options::default()
        };
        if options != alone {
            return Err(
                "--check-system-location starts the engine with no window and runs alone: leave \
                 every option but --multiprocess, --one-process, --sandbox and the address out"
                    .to_string(),
            );
        }
    }
    if options.check_smooth {
        let alone = Options {
            check_smooth: true,
            address: options.address.clone(),
            size: options.size,
            lists: options.lists.clone(),
            system_title_bar: options.system_title_bar,
            colours: options.colours,
            palette: options.palette,
            multiprocess: options.multiprocess,
            one_process: options.one_process,
            sandbox: options.sandbox,
            software: options.software,
            card_for_pages: options.card_for_pages,
            share_picture: options.share_picture,
            ..Options::default()
        };
        if options != alone {
            return Err(
                "--check-smooth runs alone and keeps nothing: give it at most an address, --size, \
                 --lists, --colours, --palette, --system-title-bar, --software, \
                 --card-for-pages, --share-picture, --multiprocess, --one-process and --sandbox"
                    .to_string(),
            );
        }
    }
    if options.licences &&
        (options.address.is_some() ||
            options.check ||
            options.welcome ||
            options.check_start_pages)
    {
        return Err(
            "--licences opens the page of licences itself: leave the address, --check, --welcome \
             and --check-start-pages out"
                .to_string(),
        );
    }
    if let Some(file) = &options.write_licences {
        let alone = Options {
            write_licences: Some(file.clone()),
            ..Options::default()
        };
        if options != alone {
            return Err(
                "--write-licences writes the page and exits: leave every other \
                        option and the address out"
                    .to_string(),
            );
        }
    }
    Ok(Command::Run(options))
}

fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let wrong = || format!("{text:?} is not a size such as 1100x800");
    let (width, height) = text.split_once('x').ok_or_else(wrong)?;
    let width: u32 = width.parse().map_err(|_| wrong())?;
    let height: u32 = height.parse().map_err(|_| wrong())?;
    if !(200..=16384).contains(&width) || !(200..=16384).contains(&height) {
        return Err(format!("{text:?} is outside 200x200 to 16384x16384"));
    }
    Ok((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card_list::{Asked, Driver, Entry, Maker, System, decide, needs_asking};

    #[test]
    fn the_system_title_bar_is_kept_only_when_it_is_asked_for() {
        let kept = |args: &[&str]| match parse(args.iter().map(|arg| arg.to_string())) {
            Ok(Command::Run(options)) => options.system_title_bar,
            other => panic!("{other:?}"),
        };
        assert!(!kept(&[]));
        assert!(kept(&["--system-title-bar"]));
    }

    fn parse_all(args: &[&str]) -> Result<Command, String> {
        parse(args.iter().map(|arg| arg.to_string()))
    }

    #[test]
    fn content_processes_are_not_asked_for_without_an_option() {
        let asked = |args: &[&str]| match parse_all(args) {
            Ok(Command::Run(options)) => options.multiprocess,
            other => panic!("{other:?}"),
        };
        assert!(!asked(&[]));
        assert!(asked(&["--multiprocess"]));
        assert!(asked(&["--check-location", "--multiprocess"]));
        assert!(asked(&["--multiprocess", "--check-system-location"]));
    }

    #[test]
    fn the_sandbox_is_off_unless_asked_for_and_implies_content_processes() {
        let asked = |args: &[&str]| match parse_all(args) {
            Ok(Command::Run(options)) => (options.sandbox, options.multiprocess),
            other => panic!("{other:?}"),
        };
        assert_eq!(asked(&[]), (false, false));
        assert_eq!(asked(&["--multiprocess"]), (false, true));
        assert_eq!(asked(&["--sandbox"]), (true, true));
        assert_eq!(asked(&["--check-location", "--sandbox"]), (true, true));
        assert_eq!(
            asked(&["--sandbox", "--check-system-location"]),
            (true, true)
        );
        assert_eq!(asked(&["--sandbox", "--check-smooth"]), (true, true));
    }

    #[test]
    fn the_default_for_content_processes_gives_way_to_the_setting_and_the_command_line() {
        let runs = |args: &[&str], default_on, off| match parse_all(args) {
            Ok(Command::Run(options)) => options.runs_content_processes(default_on, || off),
            other => panic!("{other:?}"),
        };
        assert!(runs(&[], true, false));
        assert!(!runs(&[], true, true));
        assert!(!runs(&[], false, false));
        assert!(!runs(&["--one-process"], true, false));
        for asked in ["--multiprocess", "--sandbox"] {
            assert!(runs(&[asked], true, true), "{asked}");
            assert!(runs(&[asked], false, false), "{asked}");
            assert!(parse_all(&["--one-process", asked]).is_err(), "{asked}");
        }
        for check in [
            "--check-location",
            "--check-system-location",
            "--check-smooth",
        ] {
            assert!(!runs(&[check, "--one-process"], true, false), "{check}");
        }
    }

    #[test]
    fn the_list_gives_the_card_in_every_mode_but_the_lockdown() {
        const LIST: &[Entry] = &[Entry {
            system: System::Windows,
            maker: Maker::Intel,
            lowest: &[1],
        }];
        let system = Some(System::Windows);
        let tried = Asked::Driver(Driver::of_windows(0x8086, [2, 0, 0, 0], "ANGLE (Intel)"));
        // The arguments, whether content processes are the default, whether they run, and
        // whether the list gives the card.
        for (args, default_on, apart, card) in [
            (&["--one-process"][..], true, false, true),
            (&[][..], true, true, true),
            (&["--multiprocess"][..], false, true, true),
            (&["--sandbox"][..], true, true, false),
        ] {
            let Ok(Command::Run(mut options)) = parse_all(args) else {
                panic!("{args:?}");
            };
            // As `main` does before it asks about the card.
            options.multiprocess = options.runs_content_processes(default_on, || false);
            assert_eq!(options.multiprocess, apart, "{args:?}");
            let asks = options.card_asks(false);
            // The card is held back by what `main` locks down by.
            assert_eq!(
                asks.sandbox,
                options.locks_down_content_processes(),
                "{args:?}"
            );
            let way = decide(LIST, system, asks, &tried);
            assert_eq!((way.card, way.by_the_list), (card, card), "{args:?}");
            assert_eq!(
                needs_asking(LIST, system, asks, false, false),
                card,
                "{args:?}"
            );
            // The option takes the card in every mode.
            options.card_for_pages = true;
            let way = decide(LIST, system, options.card_asks(false), &tried);
            assert!(way.card && !way.by_the_list, "{args:?}");
        }
    }

    #[test]
    fn a_start_with_the_sandbox_hands_no_address_to_a_window_that_is_open() {
        let stays = |args: &[&str]| match parse_all(args) {
            Ok(Command::Run(options)) => options.stays_here(),
            other => panic!("{other:?}"),
        };
        assert!(!stays(&["https://example.org/"]));
        assert!(!stays(&["--multiprocess", "https://example.org/"]));
        assert!(stays(&["--sandbox", "https://example.org/"]));
    }

    #[test]
    fn no_arguments_open_a_blank_window() {
        assert_eq!(parse_all(&[]), Ok(Command::Run(Options::default())));
    }

    #[test]
    fn an_address_and_options() {
        let command = parse_all(&["--stats", "example.org", "--size", "800x600"]).unwrap();
        let Command::Run(options) = command else {
            panic!("expected a run");
        };
        assert_eq!(options.address.as_deref(), Some("example.org"));
        assert!(options.stats);
        assert_eq!(options.size, (800, 600));
    }

    #[test]
    fn the_card_draws_the_pages_only_when_asked() {
        let Ok(Command::Run(options)) = parse_all(&["--card-for-pages"]) else {
            panic!("expected a run");
        };
        assert!(options.card_for_pages);
        assert!(!Options::default().card_for_pages);
        assert!(parse_all(&["--check-smooth", "--card-for-pages"]).is_ok());
        assert!(parse_all(&["--card-for-pages", "--software"]).is_err());
        assert!(parse_all(&["--check-smooth", "--card-for-pages", "--share-picture"]).is_ok());
        assert!(parse_all(&["--share-picture"]).is_err());
    }

    #[test]
    fn another_window_does_not_say_again_that_the_browser_ended_early() {
        let first = Options {
            say_of_card: Some("said"),
            ..Options::default()
        };
        assert_eq!(first.for_another_window().say_of_card, None);
    }

    #[test]
    fn losing_the_card_is_part_of_the_check() {
        let Ok(Command::Run(options)) = parse_all(&["--check", "--lose-card"]) else {
            panic!("expected a run");
        };
        assert!(options.lose_card);
        assert!(parse_all(&["--lose-card"]).is_err());
        assert!(parse_all(&["--check", "--lose-card", "--software"]).is_err());
    }

    #[test]
    fn the_picture_after_a_notification_needs_a_screenshot_and_an_address() {
        let Ok(Command::Run(options)) = parse_all(&[
            "--after-notification",
            "--screenshot",
            "a.png",
            "http://127.0.0.1:8731/n.html",
        ]) else {
            panic!("expected a run");
        };
        assert!(options.after_notification);
        assert!(parse_all(&["--after-notification", "http://127.0.0.1:8731/n.html"]).is_err());
        assert!(parse_all(&["--after-notification", "--screenshot", "a.png"]).is_err());
        assert!(!Options::default().after_notification);
    }

    #[test]
    fn the_check_with_a_screenshot() {
        let command = parse_all(&["--check", "--screenshot", "out.png"]).unwrap();
        let Command::Run(options) = command else {
            panic!("expected a run");
        };
        assert!(options.check);
        assert_eq!(options.screenshot, Some(PathBuf::from("out.png")));
    }

    #[test]
    fn mistakes_are_reported() {
        assert!(parse_all(&["--nothing"]).is_err());
        assert!(parse_all(&["--screenshot"]).is_err());
        assert!(parse_all(&["--size", "big"]).is_err());
        assert!(parse_all(&["--size", "10x10"]).is_err());
        assert!(parse_all(&["a.org", "b.org"]).is_err());
        assert!(parse_all(&["--check", "a.org"]).is_err());
    }

    #[test]
    fn the_welcome_page_is_asked_for_alone() {
        let Ok(Command::Run(options)) = parse_all(&["--welcome", "--size", "800x600"]) else {
            panic!("expected a run");
        };
        assert!(options.welcome);
        assert!(!Options::default().welcome);
        assert!(parse_all(&["--welcome", "a.org"]).is_err());
        assert!(parse_all(&["--welcome", "--check"]).is_err());
    }

    #[test]
    fn the_page_test_of_the_tabs_needs_a_profile_and_runs_alone() {
        let Ok(Command::Run(options)) = parse_all(&["--check-tabs", "--profile", "folder"]) else {
            panic!("--check-tabs with a profile is a run");
        };
        assert!(options.check_tabs && !options.check_tabs_again);
        let Ok(Command::Run(again)) = parse_all(&["--check-tabs-again", "--profile", "folder"])
        else {
            panic!("--check-tabs-again with a profile is a run");
        };
        assert!(again.check_tabs_again && !again.check_tabs);
        let Ok(Command::Run(third)) = parse_all(&["--check-tabs-restarted", "--profile", "folder"])
        else {
            panic!("--check-tabs-restarted with a profile is a run");
        };
        assert!(third.check_tabs_restarted && !third.check_tabs_again);
        assert!(
            parse_all(&["--check-tabs-restarted"]).is_err(),
            "no profile"
        );
        assert!(
            parse_all(&[
                "--check-tabs-again",
                "--check-tabs-restarted",
                "--profile",
                "folder"
            ])
            .is_err()
        );
        assert!(!Options::default().check_tabs && !Options::default().check_tabs_again);
        assert!(parse_all(&["--check-tabs"]).is_err(), "no profile");
        assert!(parse_all(&["--check-tabs-again"]).is_err(), "no profile");
        for other in ["--check", "--welcome", "--check-start-pages", "--licences"] {
            assert!(
                parse_all(&["--check-tabs", "--profile", "folder", other]).is_err(),
                "{other}"
            );
        }
        assert!(parse_all(&["--check-tabs", "--profile", "folder", "a.org"]).is_err());
        assert!(parse_all(&["--check-tabs", "--check-tabs-again", "--profile", "folder"]).is_err());
    }

    #[test]
    fn the_page_test_of_the_location_runs_alone() {
        let Ok(Command::Run(options)) = parse_all(&["--check-location"]) else {
            panic!("expected a run");
        };
        assert!(options.check_location);
        assert!(!Options::default().check_location);
        for other in ["--check", "--welcome", "--stats", "a.org"] {
            assert!(parse_all(&["--check-location", other]).is_err(), "{other}");
        }
    }

    #[test]
    fn the_page_test_of_the_systems_location_service_runs_alone() {
        let Ok(Command::Run(options)) = parse_all(&["--check-system-location"]) else {
            panic!("expected a run");
        };
        assert!(options.check_system_location);
        assert!(!options.check_location);
        assert!(!Options::default().check_system_location);
        for other in [
            "--check",
            "--welcome",
            "--stats",
            "--check-location",
            "a.org",
        ] {
            assert!(
                parse_all(&["--check-system-location", other]).is_err(),
                "{other}"
            );
        }
    }

    #[test]
    fn the_page_test_of_the_tabs_with_two_windows_needs_a_profile_and_runs_alone() {
        for (part, which) in [
            ("--check-tabs-windows", check_tabs::Run::First),
            ("--check-tabs-windows-again", check_tabs::Run::Again),
            ("--check-tabs-windows-restarted", check_tabs::Run::Restarted),
        ] {
            let Ok(Command::Run(options)) = parse_all(&[part, "--profile", "folder"]) else {
                panic!("{part} with a profile is a run");
            };
            assert_eq!(options.check_tabs_windows, Some(which));
            assert!(options.has_time_limit() && options.stays_here());
            assert_eq!(options.for_another_window().check_tabs_windows, None);
            assert!(parse_all(&[part]).is_err(), "no profile");
            for other in [
                "--check",
                "--check-tabs",
                "--check-windows",
                "--check-tabs-windows-again",
                "--welcome",
                "a.org",
            ] {
                assert!(
                    parse_all(&[part, "--profile", "folder", other]).is_err(),
                    "{part} {other}"
                );
            }
        }
    }

    #[test]
    fn the_page_test_of_the_place_needs_a_profile_and_runs_alone() {
        let Ok(Command::Run(options)) = parse_all(&["--check-place", "--profile", "folder"]) else {
            panic!("--check-place with a profile is a run");
        };
        assert!(options.check_place);
        assert!(!Options::default().check_place);
        let Ok(Command::Run(stopping)) = parse_all(&["--check-stop"]) else {
            panic!("--check-stop is a run");
        };
        assert!(stopping.check_stop && stopping.has_time_limit());
        assert!(parse_all(&["--check-stop", "a.org"]).is_err());
        assert!(parse_all(&["--check-stop", "--check"]).is_err());
        assert!(parse_all(&["--check-place"]).is_err(), "no profile");
        for other in [
            "--check",
            "--welcome",
            "--check-start-pages",
            "--check-tabs",
            "--check-downloads",
            "--check-location",
            "--licences",
            "a.org",
        ] {
            assert!(
                parse_all(&["--check-place", "--profile", "folder", other]).is_err(),
                "{other}"
            );
        }
    }

    #[test]
    fn the_checks_and_the_runs_for_a_picture_have_a_time_limit() {
        for args in [
            &["--check"][..],
            &["--check-start-pages"],
            &["--check-tabs", "--profile", "folder"],
            &["--check-tabs-again", "--profile", "folder"],
            &[
                "--check-downloads",
                "--profile",
                "folder",
                "--downloads-folder",
                "files",
            ],
            &["--check-place", "--profile", "folder"],
            &["about:report", "--screenshot", "a.png"],
            &["--screenshot", "a.png"],
        ] {
            let Ok(Command::Run(options)) = parse_all(args) else {
                panic!("{args:?} is a run");
            };
            assert!(options.has_time_limit(), "{args:?}");
        }
        // A person's own start is never ended by the limit.
        assert!(!Options::default().has_time_limit());
    }

    #[test]
    fn the_smoothness_check_takes_an_address_and_a_size_and_nothing_that_keeps() {
        let Ok(Command::Run(options)) =
            parse_all(&["--check-smooth", "example.org", "--size", "1920x1080"])
        else {
            panic!("expected a run");
        };
        assert!(options.check_smooth && options.has_time_limit());
        assert_eq!(options.address.as_deref(), Some("example.org"));
        assert!(parse_all(&["--check-smooth"]).is_ok());
        // To compare the two renderers on one computer.
        assert!(parse_all(&["--check-smooth", "--software"]).is_ok());
        for other in [
            &["--check"][..],
            &["--welcome"],
            &["--profile", "folder"],
            &["--screenshot", "a.png"],
            &["--stats"],
        ] {
            let mut all = vec!["--check-smooth"];
            all.extend_from_slice(other);
            assert!(parse_all(&all).is_err(), "{other:?}");
        }
    }

    #[test]
    fn the_start_page_check_is_asked_for_alone() {
        let Ok(Command::Run(options)) =
            parse_all(&["--check-start-pages", "--screenshot", "a.png"])
        else {
            panic!("expected a run");
        };
        assert!(options.check_start_pages);
        assert!(!Options::default().check_start_pages);
        assert!(parse_all(&["--check-start-pages", "a.org"]).is_err());
        assert!(parse_all(&["--check-start-pages", "--check"]).is_err());
        assert!(parse_all(&["--check-start-pages", "--welcome"]).is_err());
    }

    #[test]
    fn keeping_nothing_is_asked_for_and_is_not_a_folder_too() {
        let Ok(Command::Run(options)) = parse_all(&["--no-profile"]) else {
            panic!("--no-profile is a run");
        };
        assert!(options.no_profile);
        assert!(!Options::default().no_profile);
        assert!(parse_all(&["--no-profile", "--profile", "folder"]).is_err());
    }

    #[test]
    fn a_profile_folder_is_given_with_its_path() {
        let Ok(Command::Run(options)) = parse_all(&["--profile", "folder", "example.org"]) else {
            panic!("not a run");
        };
        assert_eq!(options.profile, Some(PathBuf::from("folder")));
        assert_eq!(Options::default().profile, None);
        assert!(parse_all(&["--profile"]).is_err());
    }

    #[test]
    fn a_lists_file_is_given_with_its_path() {
        let Ok(Command::Run(options)) = parse_all(&["--lists", "lists.gz", "example.org"]) else {
            panic!("expected a run");
        };
        assert_eq!(options.lists, Some(PathBuf::from("lists.gz")));
        assert_eq!(Options::default().lists, None);
        assert!(parse_all(&["--lists"]).is_err());
    }

    #[test]
    fn the_licence_page_is_asked_for_alone() {
        let Ok(Command::Run(options)) = parse_all(&["--licences", "--screenshot", "a.png"]) else {
            panic!("expected a run");
        };
        assert!(options.licences);
        assert!(!Options::default().licences);
        assert!(parse_all(&["--licences", "a.org"]).is_err());
        assert!(parse_all(&["--licences", "--check"]).is_err());
        assert!(parse_all(&["--licences", "--welcome"]).is_err());
        assert!(parse_all(&["--licences", "--check-start-pages"]).is_err());
    }

    #[test]
    fn writing_the_licence_page_is_asked_for_alone() {
        let Ok(Command::Run(options)) = parse_all(&["--write-licences", "out.html"]) else {
            panic!("expected a run");
        };
        assert_eq!(options.write_licences.as_deref(), Some("out.html"));
        assert_eq!(Options::default().write_licences, None);
        assert!(parse_all(&["--write-licences"]).is_err());
        assert!(parse_all(&["--write-licences", "out.html", "a.org"]).is_err());
        assert!(parse_all(&["--write-licences", "out.html", "--licences"]).is_err());
        assert!(parse_all(&["--write-licences", "out.html", "--size", "800x600"]).is_err());
    }

    #[test]
    fn the_help_names_the_address_of_the_source_and_the_licence_options() {
        assert!(USAGE.contains(crate::licences::SOURCE_ADDRESS));
        assert!(USAGE.contains("--licences"));
        assert!(USAGE.contains("--write-licences"));
    }

    #[test]
    fn the_colours_are_asked_for_by_name() {
        use crate::look::Variant;
        let Ok(Command::Run(options)) = parse_all(&["--colours", "high-contrast"]) else {
            panic!("expected a run");
        };
        assert_eq!(options.colours, Choice::Variant(Variant::HighContrast));
        assert_eq!(Options::default().colours, Choice::System);
        let Ok(Command::Run(options)) = parse_all(&["--colours", "dark", "a.org"]) else {
            panic!("expected a run");
        };
        assert_eq!(options.colours, Choice::Variant(Variant::Dark));
        assert!(parse_all(&["--colours"]).is_err());
        assert!(parse_all(&["--colours", "blue"]).is_err());
    }

    #[test]
    fn the_palette_is_chosen_by_name() {
        let palette = |words: &[&str]| match parse_all(words) {
            Ok(Command::Run(options)) => Ok(options.palette),
            Ok(other) => panic!("not a run: {other:?}"),
            Err(why) => Err(why),
        };
        assert_eq!(palette(&[]), Ok(None), "Settings chooses");
        for scheme in Scheme::ALL {
            assert_eq!(palette(&["--palette", scheme.name()]), Ok(Some(scheme)));
        }
        assert!(palette(&["--palette"]).is_err());
        assert!(palette(&["--palette", "blue"]).is_err());
    }

    #[test]
    fn help_and_version() {
        assert_eq!(parse_all(&["--help"]), Ok(Command::Help));
        assert_eq!(parse_all(&["-V"]), Ok(Command::Version));
    }
}
