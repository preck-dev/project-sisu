// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reads a window through UI Automation, the interface that screen readers on Windows read
//! through, and prints what it finds. It is the stand-in for a screen reader where nobody can
//! listen to one: it sees what NVDA or Narrator would be given, though not what they would say.
//!
//! This is the client of the trial of `docs/design/accessibility-route.md` (its source is
//! `docs/design/accessibility-route/probe/src/bin/uia-dump.rs`, kept as the trial left it),
//! made permanent by issue #120: the step "Read the window through UI Automation" of
//! `Windows build and test` runs it on `preck-shell.exe` (`docs/checks.md`).
//!
//! ```text
//! uia-dump --pid PROCESS [--wait SECONDS] COMMAND...
//! ```
//!
//! The commands run in order:
//!
//! - `dump`: print every element of the window, one to a line.
//! - `check-tree FILE`: fail unless the names and types of the window's own controls are those
//!   of the expected-tree file (`preck/shell/uia-expected-tree.txt`), and say which control
//!   differs. Positions and sizes are not compared. The elements that Windows itself adds (the
//!   title bar and the system menu, which name no UI framework) are left out. What is below the
//!   group `Page` is the page's own tree, and is left out too (issue #119), except the window's
//!   own pages of settings, bookmarks and history, documents named "Settings" (issue #285),
//!   "Bookmarks" (issue #345) and "History" (issue #358). A tree that is
//!   still being built is read again for up to ten seconds before it is judged.
//! - `forbid TEXT`: fail if the name, value or text of any element (Windows' own included)
//!   holds TEXT. It is the hook for the census rule of issue #72: no password characters and
//!   no hidden text in the tree. See `docs/checks.md`.
//! - `expect TYPE NAME`: fail unless an element has this control type (`Button`, `Edit`,
//!   `Text`…) and this name. Prints the name and the type as a screen reader pairs them. It
//!   looks again for up to ten seconds, because the window hands over the page's tree after the
//!   page has loaded (issue #119).
//! - `expect-place TYPE NAME POSITION SIZE`: fail unless the element with this type and name
//!   says it is entry POSITION of SIZE (UI Automation counts from one: the first of seven is
//!   `1 7`), which is what a screen reader says as "1 of 7" (issue #285).
//! - `expect-bounds TYPE NAME`: fail unless the element with this type and name has a place on
//!   the screen: a rectangle that is not empty and is not at the corner, which is where
//!   Narrator's focus rectangle and Magnifier's tracking go for an element that has none
//!   (issue #285).
//! - `expect-bounds-inside TYPE NAME`: as `expect-bounds`, and the rectangle is also inside the
//!   group `Page` and smaller than it: an element of the settings page has the place of the
//!   whole page until the window has found where it is, and this waits for the real one.
//! - `expect-heading NAME`: fail unless an element with this name says it is a heading (the
//!   same wait).
//! - `expect-focused TYPE NAME`: fail unless the element that has the keyboard has this control
//!   type and this name. The keyboard is asked for again for up to three seconds, because the
//!   window answers a request for it on its own thread (issue #117, `docs/checks.md`).
//! - `expect-focused-in NAME`: fail unless the element that has the keyboard is below the
//!   element called NAME, as an element of the page is below the group `Page` (issue #119). The
//!   same wait.
//! - `invoke NAME`: press it (the Invoke pattern).
//! - `select NAME`: choose it (the SelectionItem pattern), a radio button of a group (issue #291)
//!   or an entry of a list that keeps which one is chosen, such as a category of the settings
//!   page (issue #285).
//! - `expand NAME`, `collapse NAME`: open or close it (the ExpandCollapse pattern), for a
//!   control that keeps a state of open or closed and so has no Invoke pattern, such as the site
//!   button that opens its panel (issue #278).
//! - `set-value NAME VALUE`: type into it (the Value pattern).
//! - `select-text NAME START END`: select its text from the character numbered START up to
//!   the one numbered END (the Text pattern), as a screen reader does to move the caret.
//! - `expect-value NAME VALUE`: fail unless the text field says it holds exactly VALUE, both
//!   as its value (the Value pattern) and as its text (the Text pattern). It asks again for up
//!   to three seconds, because the window answers on its own thread (issue #118).
//! - `expect-value-ends NAME ENDING`: fail unless the text field's value (the Value pattern)
//!   ends with ENDING; for an address that depends on where the checkout is.
//! - `expect-value-has NAME PART`: fail unless the field's value holds PART; for a report that
//!   says what a person wrote among lines that depend on the version and the system.
//! - `expect-caret NAME N`: fail unless the text field's caret is after the Nth character and
//!   nothing is selected (the Text pattern; the same wait).
//! - `expect-selection NAME START END`: fail unless the characters from START up to END are
//!   selected in the text field (the Text pattern; the same wait).
//! - `focus NAME`: give it the keyboard.
//! - `focused`: print the element that has the keyboard.
//! - `resize WIDTH HEIGHT`: change the size of the window, as a person dragging its edge
//!   does. This is not UI Automation; it gives the window an event to answer.
//! - `sleep MILLISECONDS`.
//!
//! The process ends with 1 if an `expect` failed or an element was not found.

#[cfg(not(windows))]
fn main() {
    eprintln!("uia-dump: UI Automation exists on Windows only");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    match client::run() {
        Ok(true) => {},
        Ok(false) => std::process::exit(1),
        Err(error) => {
            eprintln!("uia-dump: {error}");
            std::process::exit(2);
        },
    }
}

// The names of UI Automation's constants are Windows' own, and are matched on below.
#[cfg(windows)]
#[allow(non_upper_case_globals)]
mod client {
    use std::time::{Duration, Instant};

    use preck_uia_check as tree;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos,
    };
    use windows::core::{BOOL, BSTR, Interface, Result as ComResult};

    type Element = IUIAutomationElement;

    fn text(value: ComResult<BSTR>) -> String {
        value.map(|text| text.to_string()).unwrap_or_default()
    }

    fn flag(value: ComResult<BOOL>) -> bool {
        value.map(|flag| flag.as_bool()).unwrap_or(false)
    }

    fn control_type_name(id: UIA_CONTROLTYPE_ID) -> String {
        let name = match id {
            UIA_ButtonControlTypeId => "Button",
            UIA_CheckBoxControlTypeId => "CheckBox",
            UIA_ComboBoxControlTypeId => "ComboBox",
            UIA_CustomControlTypeId => "Custom",
            UIA_DocumentControlTypeId => "Document",
            UIA_EditControlTypeId => "Edit",
            UIA_GroupControlTypeId => "Group",
            UIA_HyperlinkControlTypeId => "Hyperlink",
            UIA_ImageControlTypeId => "Image",
            UIA_ListControlTypeId => "List",
            UIA_ListItemControlTypeId => "ListItem",
            UIA_MenuBarControlTypeId => "MenuBar",
            UIA_MenuControlTypeId => "Menu",
            UIA_MenuItemControlTypeId => "MenuItem",
            UIA_PaneControlTypeId => "Pane",
            UIA_RadioButtonControlTypeId => "RadioButton",
            UIA_ScrollBarControlTypeId => "ScrollBar",
            UIA_StatusBarControlTypeId => "StatusBar",
            UIA_TabControlTypeId => "Tab",
            UIA_TabItemControlTypeId => "TabItem",
            UIA_TextControlTypeId => "Text",
            UIA_TitleBarControlTypeId => "TitleBar",
            UIA_ToolBarControlTypeId => "ToolBar",
            UIA_WindowControlTypeId => "Window",
            other => return format!("ControlType{}", other.0),
        };
        name.to_owned()
    }

    struct Client {
        automation: IUIAutomation,
        walker: IUIAutomationTreeWalker,
    }

    impl Client {
        fn children(&self, element: &Element) -> Vec<Element> {
            let mut found = Vec::new();
            let mut next = unsafe { self.walker.GetFirstChildElement(element) }.ok();
            while let Some(child) = next {
                next = unsafe { self.walker.GetNextSiblingElement(&child) }.ok();
                found.push(child);
            }
            found
        }

        /// The first element under `root`, itself included, that `wanted` accepts.
        fn find(&self, root: &Element, wanted: &dyn Fn(&Element) -> bool) -> Option<Element> {
            if wanted(root) {
                return Some(root.clone());
            }
            self.children(root)
                .iter()
                .find_map(|child| self.find(child, wanted))
        }

        fn find_named(&self, root: &Element, name: &str) -> Option<Element> {
            self.find(root, &|element| {
                text(unsafe { element.CurrentName() }) == name
            })
        }

        fn describe(&self, element: &Element) -> String {
            let name = text(unsafe { element.CurrentName() });
            let control_type = unsafe { element.CurrentControlType() }.unwrap_or_default();
            let localized = text(unsafe { element.CurrentLocalizedControlType() });
            let mut line = format!(
                "{} {name:?} said-as={localized:?}",
                control_type_name(control_type)
            );

            let automation_id = text(unsafe { element.CurrentAutomationId() });
            if !automation_id.is_empty() {
                line.push_str(&format!(" id={automation_id:?}"));
            }
            let aria_role = text(unsafe { element.CurrentAriaRole() });
            if !aria_role.is_empty() {
                line.push_str(&format!(" aria-role={aria_role:?}"));
            }
            let aria_properties = text(unsafe { element.CurrentAriaProperties() });
            if !aria_properties.is_empty() {
                line.push_str(&format!(" aria-properties={aria_properties:?}"));
            }
            let level = unsafe { element.GetCurrentPropertyValue(UIA_LevelPropertyId) }
                .ok()
                .and_then(|value| i32::try_from(&value).ok())
                .unwrap_or(0);
            if level != 0 {
                line.push_str(&format!(" level={level}"));
            }
            let in_set = |property: UIA_PROPERTY_ID| {
                unsafe { element.GetCurrentPropertyValue(property) }
                    .ok()
                    .and_then(|value| i32::try_from(&value).ok())
                    .unwrap_or(0)
            };
            let position = in_set(UIA_PositionInSetPropertyId);
            let size = in_set(UIA_SizeOfSetPropertyId);
            if position != 0 || size != 0 {
                line.push_str(&format!(" item={position}-of-{size}"));
            }
            let help = text(unsafe { element.CurrentHelpText() });
            if !help.is_empty() {
                line.push_str(&format!(" help={help:?}"));
            }

            if !flag(unsafe { element.CurrentIsEnabled() }) {
                line.push_str(" disabled");
            }
            if flag(unsafe { element.CurrentIsKeyboardFocusable() }) {
                line.push_str(" focusable");
            }
            if flag(unsafe { element.CurrentHasKeyboardFocus() }) {
                line.push_str(" HAS-KEYBOARD");
            }
            if let Ok(element2) = element.cast::<IUIAutomationElement2>() {
                match unsafe { element2.CurrentLiveSetting() } {
                    Ok(Polite) => line.push_str(" live=polite"),
                    Ok(Assertive) => line.push_str(" live=assertive"),
                    _ => {},
                }
            }

            let mut patterns = Vec::new();
            if unsafe {
                element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
            }
            .is_ok()
            {
                patterns.push("Invoke".to_owned());
            }
            if let Ok(value) = unsafe {
                element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            } {
                let current = text(unsafe { value.CurrentValue() });
                patterns.push(format!("Value={current:?}"));
            }
            if let Ok(pattern) = unsafe {
                element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            } {
                patterns.push(format!("Text{}", text_pattern_note(&pattern)));
            }
            if let Ok(toggle) = unsafe {
                element.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
            } {
                let state = match unsafe { toggle.CurrentToggleState() } {
                    Ok(ToggleState_On) => "on",
                    Ok(ToggleState_Off) => "off",
                    Ok(ToggleState_Indeterminate) => "mixed",
                    _ => "unknown",
                };
                patterns.push(format!("Toggle={state}"));
            }
            if let Ok(item) = unsafe {
                element.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                    UIA_SelectionItemPatternId,
                )
            } {
                let selected = flag(unsafe { item.CurrentIsSelected() });
                patterns.push(format!("SelectionItem={selected}"));
            }
            if let Ok(range) = unsafe {
                element
                    .GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId)
            } {
                let value = unsafe { range.CurrentValue() }.unwrap_or(f64::NAN);
                let minimum = unsafe { range.CurrentMinimum() }.unwrap_or(f64::NAN);
                let maximum = unsafe { range.CurrentMaximum() }.unwrap_or(f64::NAN);
                patterns.push(format!("RangeValue={value} in {minimum}..{maximum}"));
            }
            if let Ok(expand) = unsafe {
                element.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                    UIA_ExpandCollapsePatternId,
                )
            } {
                let state = match unsafe { expand.CurrentExpandCollapseState() } {
                    Ok(ExpandCollapseState_Collapsed) => "collapsed",
                    Ok(ExpandCollapseState_Expanded) => "expanded",
                    Ok(ExpandCollapseState_PartiallyExpanded) => "partly",
                    Ok(ExpandCollapseState_LeafNode) => "leaf",
                    _ => "unknown",
                };
                patterns.push(format!("ExpandCollapse={state}"));
            }
            if !patterns.is_empty() {
                line.push_str(&format!(" patterns=[{}]", patterns.join(", ")));
            }

            if let Ok(rect) = unsafe { element.CurrentBoundingRectangle() } {
                line.push_str(&format!(
                    " at=({},{}) size={}x{}",
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top
                ));
            }
            let framework = text(unsafe { element.CurrentFrameworkId() });
            if !framework.is_empty() {
                line.push_str(&format!(" framework={framework:?}"));
            }
            if !flag(unsafe { element.CurrentIsControlElement() }) {
                line.push_str(" (raw view only)");
            }
            line
        }

        fn dump(&self, element: &Element, depth: usize) {
            println!("{}{}", "  ".repeat(depth), self.describe(element));
            for child in self.children(element) {
                self.dump(&child, depth + 1);
            }
        }

        /// The window's own controls as the expected-tree file writes them: type and name, and
        /// the controls in each. An element that names no UI framework is Windows' own (the
        /// title bar, the system menu and their buttons) and is left out with what is in it.
        /// What is below the group named "Page" is the page's own tree, Servo's, which the
        /// window only hangs there (issue #119): it is not a control of the window, and the
        /// commands `expect`, `expect-heading` and `forbid` are how the page's tree is checked.
        fn controls(&self, element: &Element) -> tree::Control {
            let kind =
                control_type_name(unsafe { element.CurrentControlType() }.unwrap_or_default());
            let name = text(unsafe { element.CurrentName() });
            let children = if tree::is_the_page(&kind, &name) {
                // Servo's tree is left out; the window's own pages are not, which the window
                // marks with an automation id (issue #386).
                self.children(element)
                    .iter()
                    .filter(|child| {
                        let child_kind = control_type_name(
                            unsafe { child.CurrentControlType() }.unwrap_or_default(),
                        );
                        let child_id = text(unsafe { child.CurrentAutomationId() });
                        tree::is_own_page(&child_kind, &child_id)
                    })
                    .map(|child| self.controls(child))
                    .collect()
            } else {
                self.children(element)
                    .iter()
                    .filter(|child| !text(unsafe { child.CurrentFrameworkId() }).is_empty())
                    .map(|child| self.controls(child))
                    .collect()
            };
            let value = unsafe {
                element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            }
            .ok()
            .map(|pattern| text(unsafe { pattern.CurrentValue() }));
            tree::Control {
                kind,
                name,
                value,
                children,
            }
        }

        /// Whether `element` is below an element called `name`, which is not the element itself.
        fn is_inside(&self, element: &Element, name: &str) -> bool {
            let mut current = unsafe { self.walker.GetParentElement(element) }.ok();
            while let Some(parent) = current {
                if text(unsafe { parent.CurrentName() }) == name {
                    return true;
                }
                current = unsafe { self.walker.GetParentElement(&parent) }.ok();
            }
            false
        }

        /// Like [`Client::find`], asked again for up to ten seconds: the window hands over the
        /// page's tree after the page has loaded, and a person's screen reader waits for it too.
        fn find_waiting(
            &self,
            root: &Element,
            wanted: &dyn Fn(&Element) -> bool,
        ) -> Option<Element> {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(found) = self.find(root, wanted) {
                    return Some(found);
                }
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        }

        /// The element called `name` that is about to be pressed, asked for again for up to
        /// thirty seconds: a button of a panel is there once the window knows what to offer,
        /// which on a busy machine can be seconds after the panel opened (issue #2800).
        fn find_to_press(&self, root: &Element, name: &str) -> Option<Element> {
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                if let Some(found) = self.find_named(root, name) {
                    return Some(found);
                }
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        }

        /// Asks the text field called `name` what it holds, again and again for up to three
        /// seconds, until `holds` accepts the answer: the window answers a request made through
        /// UI Automation on its own thread, a moment after the request returns. Gives the
        /// field and what it said last, and whether that was accepted; `None` if no element
        /// has the name.
        fn read_field_until(
            &self,
            window: &Element,
            name: &str,
            holds: &dyn Fn(&Field) -> bool,
        ) -> Option<(Element, Field, bool)> {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                let element = self.find_named(window, name)?;
                let field = read_field(&element);
                let accepted = holds(&field);
                if accepted || Instant::now() >= deadline {
                    return Some((element, field, accepted));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }

        /// Prints whether the text field called `name` says what `holds` wants, and what a
        /// screen reader is given when it does. `label` is the command as the log shows it,
        /// `wanted` says what was wanted, in words.
        fn check_field(
            &self,
            window: &Element,
            label: &str,
            name: &str,
            wanted: &str,
            holds: &dyn Fn(&Field) -> bool,
        ) -> bool {
            match self.read_field_until(window, name, holds) {
                Some((element, _, true)) => {
                    println!("uia-dump: PASS {label}: {wanted}");
                    println!("uia-dump:      {}", self.describe(&element));
                    true
                },
                Some((_, field, false)) => {
                    println!(
                        "uia-dump: FAIL {label}: wanted {wanted}; it says {}",
                        field.said()
                    );
                    false
                },
                None => {
                    println!("uia-dump: FAIL {label}: no element named {name:?}");
                    false
                },
            }
        }

        /// Adds a sentence to `found` for each element, under `element` and itself included,
        /// whose name, help text, value or text holds `word`. The sentence says where the
        /// element is and which of its parts holds the word; it does not repeat the text, so a
        /// password that leaked is not copied into the log a second time.
        fn find_word(&self, element: &Element, path: &str, word: &str, found: &mut Vec<String>) {
            let name = text(unsafe { element.CurrentName() });
            let shown = if name.contains(word) {
                "(a name that holds it)".to_owned()
            } else {
                format!("{name:?}")
            };
            let kind =
                control_type_name(unsafe { element.CurrentControlType() }.unwrap_or_default());
            let here = if path.is_empty() {
                format!("{kind} {shown}")
            } else {
                format!("{path} > {kind} {shown}")
            };

            let mut holders = Vec::new();
            if name.contains(word) {
                holders.push("name");
            }
            if text(unsafe { element.CurrentHelpText() }).contains(word) {
                holders.push("help text");
            }
            let in_value = unsafe {
                element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            }
            .is_ok_and(|value| text(unsafe { value.CurrentValue() }).contains(word));
            if in_value {
                holders.push("value");
            }
            let in_text = unsafe {
                element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            }
            .ok()
            .and_then(|pattern| unsafe { pattern.DocumentRange() }.ok())
            .is_some_and(|range| text(unsafe { range.GetText(-1) }).contains(word));
            if in_text {
                holders.push("text");
            }
            if !holders.is_empty() {
                found.push(format!(
                    "{here}: its {} holds it",
                    holders.join(" and its ")
                ));
            }
            for child in self.children(element) {
                self.find_word(&child, &here, word, found);
            }
        }

        /// The window of the process, once it has one with a name.
        fn window_of(&self, pid: u32, wait: Duration) -> Result<Element, String> {
            let root = unsafe { self.automation.GetRootElement() }
                .map_err(|error| format!("no desktop element: {error}"))?;
            let pid_value = VARIANT::from(pid.cast_signed());
            let condition = unsafe {
                self.automation
                    .CreatePropertyCondition(UIA_ProcessIdPropertyId, &pid_value)
            }
            .map_err(|error| format!("no condition: {error}"))?;
            let started = Instant::now();
            loop {
                if let Ok(windows) = unsafe { root.FindAll(TreeScope_Children, &condition) } {
                    let count = unsafe { windows.Length() }.unwrap_or(0);
                    for index in 0..count {
                        let Ok(window) = (unsafe { windows.GetElement(index) }) else {
                            continue;
                        };
                        if !text(unsafe { window.CurrentName() }).is_empty() {
                            return Ok(window);
                        }
                    }
                }
                if started.elapsed() > wait {
                    return Err(format!(
                        "process {pid} showed no window with a name within {} s",
                        wait.as_secs()
                    ));
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }

    /// What a text field says it holds: through the Value pattern and through the Text pattern,
    /// and where the selection is in the Text pattern's text, as a count of characters from its
    /// start (the caret is a selection that starts and ends at the same place).
    struct Field {
        value: Option<String>,
        text: Option<String>,
        selection: Option<(usize, usize)>,
    }

    impl Field {
        /// For a message: what the field said, in words.
        fn said(&self) -> String {
            let shown = |text: &Option<String>| match text {
                Some(text) => format!("{text:?}"),
                None => "nothing".to_owned(),
            };
            let place = match self.selection {
                None => "no caret or selection".to_owned(),
                Some((start, end)) if start == end => format!("the caret after character {start}"),
                Some((start, end)) => format!("characters {start} to {end} selected"),
            };
            format!(
                "value {}, text {}, {place}",
                shown(&self.value),
                shown(&self.text)
            )
        }
    }

    /// The number of characters of the document before one end of `selection`: the document is
    /// copied and its end is moved to that end of the selection.
    fn characters_before(
        document: &IUIAutomationTextRange,
        selection: &IUIAutomationTextRange,
        end: TextPatternRangeEndpoint,
    ) -> Option<usize> {
        let range = unsafe { document.Clone() }.ok()?;
        unsafe { range.MoveEndpointByRange(TextPatternRangeEndpoint_End, selection, end) }.ok()?;
        Some(text(unsafe { range.GetText(-1) }).chars().count())
    }

    fn read_field(element: &Element) -> Field {
        let value =
            unsafe { element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
                .ok()
                .map(|pattern| text(unsafe { pattern.CurrentValue() }));
        let pattern =
            unsafe { element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) }
                .ok();
        let document = pattern
            .as_ref()
            .and_then(|pattern| unsafe { pattern.DocumentRange() }.ok());
        let all = document
            .as_ref()
            .map(|document| text(unsafe { document.GetText(-1) }));
        let selection = pattern
            .as_ref()
            .zip(document.as_ref())
            .and_then(|(pattern, document)| {
                let ranges = unsafe { pattern.GetSelection() }.ok()?;
                if unsafe { ranges.Length() }.unwrap_or(0) == 0 {
                    return None;
                }
                let selection = unsafe { ranges.GetElement(0) }.ok()?;
                Some((
                    characters_before(document, &selection, TextPatternRangeEndpoint_Start)?,
                    characters_before(document, &selection, TextPatternRangeEndpoint_End)?,
                ))
            });
        Field {
            value,
            text: all,
            selection,
        }
    }

    /// What the Text pattern says: the text, how many characters are before the caret, and
    /// what is selected.
    fn text_pattern_note(pattern: &IUIAutomationTextPattern) -> String {
        let Ok(document) = (unsafe { pattern.DocumentRange() }) else {
            return String::new();
        };
        let mut note = format!(" text={:?}", text(unsafe { document.GetText(-1) }));
        let selection = unsafe { pattern.GetSelection() }
            .ok()
            .filter(|ranges| unsafe { ranges.Length() }.unwrap_or(0) > 0)
            .and_then(|ranges| unsafe { ranges.GetElement(0) }.ok());
        if let Some(selection) = selection {
            // The text from the start of the field to the start of the selection.
            let before = unsafe { document.Clone() }.ok().and_then(|before| {
                unsafe {
                    before.MoveEndpointByRange(
                        TextPatternRangeEndpoint_End,
                        &selection,
                        TextPatternRangeEndpoint_Start,
                    )
                }
                .ok()?;
                Some(text(unsafe { before.GetText(-1) }))
            });
            if let Some(before) = before {
                note.push_str(&format!(" caret-after={}", before.chars().count()));
            }
            note.push_str(&format!(
                " selected={:?}",
                text(unsafe { selection.GetText(-1) })
            ));
        }
        note
    }

    fn need(args: &mut dyn Iterator<Item = String>, what: &str) -> Result<String, String> {
        args.next().ok_or(format!("missing {what}"))
    }

    pub fn run() -> Result<bool, String> {
        let mut args = std::env::args().skip(1).peekable();
        let mut pid = None;
        let mut wait = Duration::from_secs(60);
        while let Some(arg) = args.peek().cloned() {
            match arg.as_str() {
                "--pid" => {
                    args.next();
                    pid = args.next().and_then(|value| value.parse::<u32>().ok());
                },
                "--wait" => {
                    args.next();
                    let seconds = args
                        .next()
                        .and_then(|value| value.parse().ok())
                        .ok_or("--wait needs a number of seconds")?;
                    wait = Duration::from_secs(seconds);
                },
                _ => break,
            }
        }
        let pid = pid.ok_or("--pid PROCESS is needed")?;

        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(|error| format!("COM did not start: {error}"))?;
        let automation: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) }
                .map_err(|error| format!("UI Automation is not available: {error}"))?;
        // The raw view: every element the window offers. Elements that the control view
        // leaves out are marked in the output.
        let walker = unsafe { automation.RawViewWalker() }
            .map_err(|error| format!("no tree walker: {error}"))?;
        let client = Client { automation, walker };

        let window = client.window_of(pid, wait)?;
        println!(
            "uia-dump: window {:?} of process {pid}",
            text(unsafe { window.CurrentName() })
        );

        let mut passed = true;
        while let Some(command) = args.next() {
            match command.as_str() {
                "dump" => {
                    println!("uia-dump: the tree");
                    client.dump(&window, 1);
                },
                "check-tree" => {
                    let file = need(&mut args, "an expected-tree file")?;
                    let expected = std::fs::read_to_string(&file)
                        .map_err(|error| format!("{file}: {error}"))
                        .and_then(|text| {
                            tree::parse(&text).map_err(|error| format!("{file}: {error}"))
                        })?;
                    // The window may still be handing over its tree: look again for a while
                    // before judging it. A tree that is right passes at the first look.
                    let started = Instant::now();
                    let differences = loop {
                        let differences = tree::compare(&expected, &client.controls(&window));
                        if differences.is_empty() || started.elapsed() > Duration::from_secs(10) {
                            break differences;
                        }
                        std::thread::sleep(Duration::from_millis(500));
                    };
                    if differences.is_empty() {
                        println!(
                            "uia-dump: PASS check-tree {file}: every control has the name and \
                             the type that the file expects"
                        );
                    } else {
                        println!(
                            "uia-dump: FAIL check-tree {file}: {} difference(s) from the \
                             expected tree",
                            differences.len()
                        );
                        for difference in differences {
                            println!("uia-dump:   {difference}");
                        }
                        passed = false;
                    }
                },
                "forbid" => {
                    let word = need(&mut args, "a text")?;
                    let mut found = Vec::new();
                    client.find_word(&window, "", &word, &mut found);
                    if found.is_empty() {
                        println!(
                            "uia-dump: PASS forbid {word:?}: no name, value or text of any \
                             element holds it"
                        );
                    } else {
                        println!(
                            "uia-dump: FAIL forbid {word:?}: {} element(s) hold it",
                            found.len()
                        );
                        for sentence in found {
                            println!("uia-dump:   {sentence}");
                        }
                        passed = false;
                    }
                },
                "expect" => {
                    let wanted_type = need(&mut args, "a control type")?;
                    let name = need(&mut args, "a name")?;
                    let found = client.find_waiting(&window, &|element| {
                        text(unsafe { element.CurrentName() }) == name &&
                            control_type_name(
                                unsafe { element.CurrentControlType() }.unwrap_or_default(),
                            ) == wanted_type
                    });
                    match found {
                        Some(element) => {
                            let said = text(unsafe { element.CurrentLocalizedControlType() });
                            println!(
                                "uia-dump: PASS expect {wanted_type} {name:?}: name and type \
                                 as a screen reader pairs them: \"{name}, {said}\""
                            );
                            println!("uia-dump:      {}", client.describe(&element));
                        },
                        None => {
                            println!("uia-dump: FAIL expect {wanted_type} {name:?}: not found");
                            passed = false;
                        },
                    }
                },
                "expect-place" => {
                    let wanted_type = need(&mut args, "a control type")?;
                    let name = need(&mut args, "a name")?;
                    let position: i32 = need(&mut args, "a position")?
                        .parse()
                        .map_err(|_| "expect-place needs two numbers")?;
                    let size: i32 = need(&mut args, "a size")?
                        .parse()
                        .map_err(|_| "expect-place needs two numbers")?;
                    let in_set = |element: &Element, property: UIA_PROPERTY_ID| {
                        unsafe { element.GetCurrentPropertyValue(property) }
                            .ok()
                            .and_then(|value| i32::try_from(&value).ok())
                            .unwrap_or(0)
                    };
                    let found = client.find_waiting(&window, &|element| {
                        text(unsafe { element.CurrentName() }) == name &&
                            control_type_name(
                                unsafe { element.CurrentControlType() }.unwrap_or_default(),
                            ) == wanted_type &&
                            in_set(element, UIA_PositionInSetPropertyId) == position &&
                            in_set(element, UIA_SizeOfSetPropertyId) == size
                    });
                    match found {
                        Some(element) => {
                            println!(
                                "uia-dump: PASS expect-place {wanted_type} {name:?} {position} {size}: \
                                 a screen reader says \"{position} of {size}\""
                            );
                            println!("uia-dump:      {}", client.describe(&element));
                        },
                        None => {
                            println!(
                                "uia-dump: FAIL expect-place {wanted_type} {name:?} {position} {size}: \
                                 no such element says it is {position} of {size}"
                            );
                            passed = false;
                        },
                    }
                },
                "expect-bounds" => {
                    let wanted_type = need(&mut args, "a control type")?;
                    let name = need(&mut args, "a name")?;
                    let found = client.find_waiting(&window, &|element| {
                        text(unsafe { element.CurrentName() }) == name &&
                            control_type_name(
                                unsafe { element.CurrentControlType() }.unwrap_or_default(),
                            ) == wanted_type &&
                            unsafe { element.CurrentBoundingRectangle() }.is_ok_and(|rect| {
                                rect.right > rect.left &&
                                    rect.bottom > rect.top &&
                                    (rect.left > 0 || rect.top > 0)
                            })
                    });
                    match found {
                        Some(element) => {
                            println!(
                                "uia-dump: PASS expect-bounds {wanted_type} {name:?}: it has a \
                                 place on the screen"
                            );
                            println!("uia-dump:      {}", client.describe(&element));
                        },
                        None => {
                            println!(
                                "uia-dump: FAIL expect-bounds {wanted_type} {name:?}: no such \
                                 element has a place that is not empty and not at the corner"
                            );
                            passed = false;
                        },
                    }
                },
                "expect-bounds-inside" => {
                    // A place of its own: not the place of the whole page, which is what an
                    // element of the settings page has before the window has found where it is.
                    let wanted_type = need(&mut args, "a control type")?;
                    let name = need(&mut args, "a name")?;
                    let found = client.find_waiting(&window, &|element| {
                        let Some(page) = client
                            .find_named(&window, "Page")
                            .and_then(|page| unsafe { page.CurrentBoundingRectangle() }.ok())
                        else {
                            return false;
                        };
                        text(unsafe { element.CurrentName() }) == name &&
                            control_type_name(
                                unsafe { element.CurrentControlType() }.unwrap_or_default(),
                            ) == wanted_type &&
                            unsafe { element.CurrentBoundingRectangle() }.is_ok_and(|rect| {
                                rect.right > rect.left &&
                                    rect.bottom > rect.top &&
                                    rect.left >= page.left &&
                                    rect.top >= page.top &&
                                    rect.right <= page.right &&
                                    rect.bottom <= page.bottom &&
                                    (rect.right - rect.left < page.right - page.left ||
                                        rect.bottom - rect.top < page.bottom - page.top)
                            })
                    });
                    match found {
                        Some(element) => {
                            println!(
                                "uia-dump: PASS expect-bounds-inside {wanted_type} {name:?}: it \
                                 has a place of its own inside the page"
                            );
                            println!("uia-dump:      {}", client.describe(&element));
                        },
                        None => {
                            println!(
                                "uia-dump: FAIL expect-bounds-inside {wanted_type} {name:?}: no \
                                 such element has a place that is inside the page and smaller \
                                 than it"
                            );
                            passed = false;
                        },
                    }
                },
                "expect-heading" => {
                    let name = need(&mut args, "a name")?;
                    let found = client.find_waiting(&window, &|element| {
                        text(unsafe { element.CurrentName() }) == name &&
                            text(unsafe { element.CurrentAriaRole() }) == "heading"
                    });
                    match found {
                        Some(element) => {
                            println!("uia-dump: PASS expect-heading {name:?}");
                            println!("uia-dump:      {}", client.describe(&element));
                        },
                        None => {
                            println!("uia-dump: FAIL expect-heading {name:?}: not found");
                            passed = false;
                        },
                    }
                },
                "expect-focused-in" => {
                    // The keyboard is on an element of the page: one below the element of this
                    // name, not that element itself. Asked for again for up to three seconds,
                    // as `expect-focused` is, and for the same reason.
                    let name = need(&mut args, "a name")?;
                    let deadline = Instant::now() + Duration::from_secs(3);
                    let outcome: Result<Element, String> = loop {
                        let focused = unsafe { client.automation.GetFocusedElement() }.ok();
                        if let Some(element) = &focused &&
                            client.is_inside(element, &name)
                        {
                            break Ok(element.clone());
                        }
                        if Instant::now() >= deadline {
                            break Err(match &focused {
                                Some(element) => client.describe(element),
                                None => "no element".to_owned(),
                            });
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    };
                    match outcome {
                        Ok(element) => {
                            println!(
                                "uia-dump: PASS expect-focused-in {name:?}: the keyboard is on an \
                                 element of the page"
                            );
                            println!("uia-dump:      {}", client.describe(&element));
                        },
                        Err(found) => {
                            println!(
                                "uia-dump: FAIL expect-focused-in {name:?}: the keyboard is not \
                                 on an element below {name:?}, it is on {found}"
                            );
                            passed = false;
                        },
                    }
                },
                "expect-focused" => {
                    // The window answers a request for the keyboard on its own thread, so the
                    // element that has the keyboard is asked for again, for up to three seconds,
                    // before it is judged.
                    let wanted_type = need(&mut args, "a control type")?;
                    let name = need(&mut args, "a name")?;
                    let deadline = Instant::now() + Duration::from_secs(3);
                    let outcome: Result<Element, String> = loop {
                        let focused = unsafe { client.automation.GetFocusedElement() }.ok();
                        let here = focused.as_ref().map(|element| {
                            (
                                control_type_name(
                                    unsafe { element.CurrentControlType() }.unwrap_or_default(),
                                ),
                                text(unsafe { element.CurrentName() }),
                            )
                        });
                        if let (Some(element), Some((found_type, found_name))) = (&focused, &here) &&
                            *found_type == wanted_type &&
                            *found_name == name
                        {
                            break Ok(element.clone());
                        }
                        if Instant::now() >= deadline {
                            break Err(match here {
                                Some((found_type, found_name)) => {
                                    format!("{found_type} {found_name:?}")
                                },
                                None => "no element".to_owned(),
                            });
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    };
                    match outcome {
                        Ok(element) => {
                            println!(
                                "uia-dump: PASS expect-focused {wanted_type} {name:?}: the \
                                 keyboard is on it"
                            );
                            println!("uia-dump:      {}", client.describe(&element));
                        },
                        Err(found) => {
                            println!(
                                "uia-dump: FAIL expect-focused {wanted_type} {name:?}: the \
                                 keyboard is on {found}"
                            );
                            passed = false;
                        },
                    }
                },
                "invoke" => {
                    let name = need(&mut args, "a name")?;
                    let done = client.find_to_press(&window, &name).and_then(|element| {
                        unsafe {
                            element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(
                                UIA_InvokePatternId,
                            )
                        }
                        .and_then(|pattern| unsafe { pattern.Invoke() })
                        .ok()
                    });
                    println!(
                        "uia-dump: invoke {name:?}: {}",
                        if done.is_some() { "done" } else { "FAILED" }
                    );
                    passed &= done.is_some();
                },
                // A choice of a group of radio buttons, or an entry of a list that keeps which one
                // is chosen (a category of the settings page), has no Invoke pattern: UI
                // Automation gives it SelectionItem, which is what a screen reader's user presses
                // it with.
                "select" => {
                    let name = need(&mut args, "a name")?;
                    let done = client.find_to_press(&window, &name).and_then(|element| {
                        unsafe {
                            element.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                                UIA_SelectionItemPatternId,
                            )
                        }
                        .and_then(|pattern| unsafe { pattern.Select() })
                        .ok()
                    });
                    println!(
                        "uia-dump: select {name:?}: {}",
                        if done.is_some() { "done" } else { "FAILED" }
                    );
                    passed &= done.is_some();
                },
                // A control that keeps a state of open or closed (the site button, which opens
                // its panel) has no Invoke pattern: UI Automation gives it ExpandCollapse.
                "expand" | "collapse" => {
                    let wanted = command.clone();
                    let name = need(&mut args, "a name")?;
                    let done = client.find_to_press(&window, &name).and_then(|element| {
                        unsafe {
                            element.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                                UIA_ExpandCollapsePatternId,
                            )
                        }
                        .and_then(|pattern| unsafe {
                            if wanted == "expand" {
                                pattern.Expand()
                            } else {
                                pattern.Collapse()
                            }
                        })
                        .ok()
                    });
                    println!(
                        "uia-dump: {command} {name:?}: {}",
                        if done.is_some() { "done" } else { "FAILED" }
                    );
                    passed &= done.is_some();
                },
                "set-value" => {
                    let name = need(&mut args, "a name")?;
                    let value = need(&mut args, "a value")?;
                    let done = client.find_named(&window, &name).and_then(|element| {
                        unsafe {
                            element.GetCurrentPatternAs::<IUIAutomationValuePattern>(
                                UIA_ValuePatternId,
                            )
                        }
                        .and_then(|pattern| unsafe {
                            pattern.SetValue(&BSTR::from(value.as_str()))
                        })
                        .ok()
                    });
                    println!(
                        "uia-dump: set-value {name:?} to {value:?}: {}",
                        if done.is_some() { "done" } else { "FAILED" }
                    );
                    passed &= done.is_some();
                },
                "select-text" => {
                    let name = need(&mut args, "a name")?;
                    let start: i32 = need(&mut args, "a start")?
                        .parse()
                        .map_err(|_| "select-text needs two numbers")?;
                    let end: i32 = need(&mut args, "an end")?
                        .parse()
                        .map_err(|_| "select-text needs two numbers")?;
                    let done = client.find_named(&window, &name).and_then(|element| {
                        let pattern = unsafe {
                            element
                                .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                        }
                        .ok()?;
                        let range = unsafe { pattern.DocumentRange() }.ok()?;
                        unsafe {
                            // Shrink the range to the start of the text, then stretch it.
                            range
                                .MoveEndpointByRange(
                                    TextPatternRangeEndpoint_End,
                                    &range,
                                    TextPatternRangeEndpoint_Start,
                                )
                                .ok()?;
                            range
                                .MoveEndpointByUnit(
                                    TextPatternRangeEndpoint_End,
                                    TextUnit_Character,
                                    end,
                                )
                                .ok()?;
                            range
                                .MoveEndpointByUnit(
                                    TextPatternRangeEndpoint_Start,
                                    TextUnit_Character,
                                    start,
                                )
                                .ok()?;
                            let wanted = text(range.GetText(-1));
                            range.Select().ok()?;
                            Some(wanted)
                        }
                    });
                    match &done {
                        Some(wanted) => println!(
                            "uia-dump: select-text {name:?} {start} {end}: asked for {wanted:?}"
                        ),
                        None => println!("uia-dump: select-text {name:?} {start} {end}: FAILED"),
                    }
                    passed &= done.is_some();
                },
                "expect-value" => {
                    let name = need(&mut args, "a name")?;
                    let wanted = need(&mut args, "a value")?;
                    let label = format!("expect-value {name:?} {wanted:?}");
                    let holds = |field: &Field| {
                        field.value.as_deref() == Some(wanted.as_str()) &&
                            field.text.as_deref() == Some(wanted.as_str())
                    };
                    passed &= client.check_field(
                        &window,
                        &label,
                        &name,
                        "its value and its text are that",
                        &holds,
                    );
                },
                "expect-value-ends" => {
                    // For an address that depends on where the checkout is on the runner.
                    let name = need(&mut args, "a name")?;
                    let suffix = need(&mut args, "an ending")?;
                    let label = format!("expect-value-ends {name:?} {suffix:?}");
                    let holds = |field: &Field| {
                        field
                            .value
                            .as_deref()
                            .is_some_and(|value| value.ends_with(suffix.as_str()))
                    };
                    passed &= client.check_field(
                        &window,
                        &label,
                        &name,
                        &format!("its value ends with {suffix:?}"),
                        &holds,
                    );
                },
                "expect-value-has" => {
                    // For a report that says what the person wrote among lines that depend on
                    // the version and the system.
                    let name = need(&mut args, "a name")?;
                    let part = need(&mut args, "a part")?;
                    let label = format!("expect-value-has {name:?} {part:?}");
                    let holds = |field: &Field| {
                        field
                            .value
                            .as_deref()
                            .is_some_and(|value| value.contains(part.as_str()))
                    };
                    passed &= client.check_field(
                        &window,
                        &label,
                        &name,
                        &format!("its value holds {part:?}"),
                        &holds,
                    );
                },
                "expect-caret" => {
                    let name = need(&mut args, "a name")?;
                    let place: usize = need(&mut args, "a number")?
                        .parse()
                        .map_err(|_| "expect-caret needs a number of characters")?;
                    let label = format!("expect-caret {name:?} {place}");
                    let holds = |field: &Field| field.selection == Some((place, place));
                    passed &= client.check_field(
                        &window,
                        &label,
                        &name,
                        &format!("the caret is after character {place}, with nothing selected"),
                        &holds,
                    );
                },
                "expect-selection" => {
                    let name = need(&mut args, "a name")?;
                    let start: usize = need(&mut args, "a start")?
                        .parse()
                        .map_err(|_| "expect-selection needs two numbers")?;
                    let end: usize = need(&mut args, "an end")?
                        .parse()
                        .map_err(|_| "expect-selection needs two numbers")?;
                    let label = format!("expect-selection {name:?} {start} {end}");
                    let holds = |field: &Field| field.selection == Some((start, end));
                    passed &= client.check_field(
                        &window,
                        &label,
                        &name,
                        &format!("characters {start} to {end} are selected"),
                        &holds,
                    );
                },
                "focus" => {
                    let name = need(&mut args, "a name")?;
                    let done = client
                        .find_named(&window, &name)
                        .and_then(|element| unsafe { element.SetFocus() }.ok());
                    println!(
                        "uia-dump: focus {name:?}: {}",
                        if done.is_some() { "done" } else { "FAILED" }
                    );
                    passed &= done.is_some();
                },
                "focused" => match unsafe { client.automation.GetFocusedElement() } {
                    Ok(element) => println!(
                        "uia-dump: the keyboard is on: {}",
                        client.describe(&element)
                    ),
                    Err(error) => println!("uia-dump: no focused element: {error}"),
                },
                "resize" => {
                    let width: i32 = need(&mut args, "a width")?
                        .parse()
                        .map_err(|_| "resize needs a width in pixels")?;
                    let height: i32 = need(&mut args, "a height")?
                        .parse()
                        .map_err(|_| "resize needs a height in pixels")?;
                    let done = unsafe { window.CurrentNativeWindowHandle() }
                        .and_then(|handle| unsafe {
                            SetWindowPos(
                                handle,
                                None,
                                0,
                                0,
                                width,
                                height,
                                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                            )
                        })
                        .ok();
                    println!(
                        "uia-dump: resize to {width}x{height}: {}",
                        if done.is_some() { "done" } else { "FAILED" }
                    );
                    passed &= done.is_some();
                },
                "sleep" => {
                    let milliseconds = need(&mut args, "a number of milliseconds")?
                        .parse()
                        .map_err(|_| "sleep needs a number of milliseconds")?;
                    std::thread::sleep(Duration::from_millis(milliseconds));
                },
                other => return Err(format!("unknown command: {other}")),
            }
        }
        Ok(passed)
    }
}
