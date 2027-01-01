// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `<select>` whose list a page of a tab waits for (`docs/design/ux/select.md`): the
//! engine's request is kept here until the window answers it, or until it has no one to answer.
//!
//! A request that is dropped is answered by the engine's own `Drop` with the choice as it was, so
//! every way out of the list is: take it, and let it go.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use servo::{EmbedderControlId, SelectElement, SelectElementOptionOrOptgroup};

use super::{Engine, InputArea};
use crate::new_tab::Leave;
use crate::select::{Choice, Group, changes};

/// Counts the requests of all tabs of all windows, so that a number names one of them.
pub(super) static ASKED: AtomicU64 = AtomicU64::new(0);

/// What the window has to know to draw the list.
pub struct SelectAsk {
    /// Which request this is: the answer names it.
    pub number: u64,
    /// Where the `<select>` is, in physical pixels from the page's top left corner.
    pub area: InputArea,
    pub groups: Vec<Group>,
    pub selected: Vec<usize>,
    pub multiple: bool,
    /// Set for the menu of the right mouse button (`engine/page_menu.rs`), which is shown and
    /// moved in as a list is, and has no options of a page.
    pub menu: Option<crate::page_menu::Facts>,
}

/// The request of one tab.
#[derive(Default)]
pub(super) struct Selects {
    open: RefCell<Option<(u64, SelectElement)>>,
}

impl Selects {
    pub(super) fn show(&self, select: SelectElement) {
        let number = ASKED.fetch_add(1, Ordering::Relaxed) + 1;
        // One that was open is answered as it was.
        *self.open.borrow_mut() = Some((number, select));
    }

    pub(super) fn hide(&self, control: EmbedderControlId) {
        let mut open = self.open.borrow_mut();
        if open
            .as_ref()
            .is_some_and(|(_, select)| select.id() == control)
        {
            *open = None;
        }
    }

    pub(super) fn drop_all(&self) {
        *self.open.borrow_mut() = None;
    }
}

fn groups(options: &[SelectElementOptionOrOptgroup]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for entry in options {
        match entry {
            SelectElementOptionOrOptgroup::Option(option) => {
                let choice = Choice {
                    label: option.label.clone(),
                    disabled: option.is_disabled,
                };
                match groups.last_mut() {
                    Some(group) if group.label.is_none() => group.options.push(choice),
                    _ => groups.push(Group {
                        label: None,
                        options: vec![choice],
                    }),
                }
            },
            SelectElementOptionOrOptgroup::Optgroup { label, options } => groups.push(Group {
                label: Some(label.clone()),
                options: options
                    .iter()
                    .map(|option| Choice {
                        label: option.label.clone(),
                        disabled: option.is_disabled,
                    })
                    .collect(),
            }),
        }
    }
    groups
}

impl Engine {
    /// The number of the request of the shown tab for a list or a menu, if it has one.
    pub fn select_number(&self) -> Option<u64> {
        let open = self.view().shared.select.open.borrow();
        open.as_ref()
            .map(|(number, _)| *number)
            .or_else(|| self.view().shared.menu.number())
    }

    /// The request of the shown tab for a list, with all that the list holds.
    pub fn select_ask(&self) -> Option<SelectAsk> {
        let open = self.view().shared.select.open.borrow();
        let Some((number, select)) = open.as_ref() else {
            return self.menu_ask().map(|ask| SelectAsk {
                number: ask.number,
                area: ask.area,
                groups: Vec::new(),
                selected: Vec::new(),
                multiple: false,
                menu: Some(ask.facts),
            });
        };
        let area = select.position();
        Some(SelectAsk {
            number: *number,
            area: self.in_window(InputArea {
                x: area.min.x as f32,
                y: area.min.y as f32,
                width: area.width() as f32,
                height: area.height() as f32,
                secret: false,
            }),
            groups: groups(select.options()),
            selected: select.selected_options(),
            multiple: select.allow_select_multiple(),
            menu: None,
        })
    }

    /// Answers the request with this number, of whichever tab: with these options chosen, or,
    /// with `None`, with the choice as it was. A choice that changes what was selected is the
    /// person's act on that page and may open one tab, `behind` it if Ctrl was held (rule NT5).
    pub fn answer_select(&self, asked: u64, chosen: Option<Vec<usize>>, behind: bool) {
        for view in &self.views {
            let mut open = view.shared.select.open.borrow_mut();
            if !open.as_ref().is_some_and(|(number, _)| *number == asked) {
                continue;
            }
            let Some((_, mut select)) = open.take() else {
                continue;
            };
            drop(open);
            if let Some(chosen) = chosen {
                let options = groups(select.options())
                    .iter()
                    .map(|group| group.options.len())
                    .sum();
                let changed = changes(&select.selected_options(), &chosen, options);
                select.select(chosen);
                if changed {
                    let input = select.submit_for_user().into();
                    // A file field that the page's `change` handler clicks has its dialog.
                    view.shared.pressed.set(Some((Instant::now(), input)));
                    view.shared.leave.set(Leave::Given {
                        at: Instant::now(),
                        behind,
                        input,
                    });
                } else {
                    select.submit();
                }
            }
            return;
        }
    }
}
