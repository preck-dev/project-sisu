// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a content process may say to the canvas thread (check 33, F6 of
//! `docs/design/process-broker.md`).
//!
//! A 2D canvas lives in the **canvas thread of the first process**: the page's script sends it
//! drawing commands, each with the number of its canvas (`CanvasMsg` is `(CanvasId, Vec<CanvasCommand>)`),
//! and the thread draws into a pixel buffer that it keeps. The constellation makes the thread, and a
//! canvas, when a page asks (`CreateCanvasPaintThread`), and answers with the sender to the thread,
//! which was one for every process. The numbers are a counter. So a content process that had been
//! taken over could:
//!
//! * **draw into, clear and destroy another page's canvas** by naming its number, and **read its
//!   pixels** (`GetImageData`, `DrawImageInOther` into a canvas of its own and then read that);
//! * **end the canvas thread for every page**: the thread looks a number up with `expect("Bogus
//!   canvas id")`, so a number that was never made (or that was destroyed) panics it;
//! * **fill the first process's memory** with canvases (the script's own limit on a canvas is 2^28
//!   pixels, a process that has been taken over keeps none), or with one canvas made larger by
//!   `Recreate`;
//! * **name any image key** with `SetImageKey`: the thread then updates that key of WebRender's
//!   with the canvas's pixels, whichever painter's it is.
//!
//! Now the process's sender is a gate of its own, and the first process learns which canvases
//! the process has by the answer to its own request ([`creation`]); a number is its only if it
//! was made for it. Every rule has no wildcard arm.

use std::collections::HashMap;
use std::sync::Arc;

use servo_base::generic_channel::GenericSender;
use servo_base::id::PainterId;
use servo_canvas_traits::canvas::{CanvasCommand, CanvasId, CanvasMsg};
use webrender_api::ImageKey;

use crate::Refused;
use crate::gate::try_gate_direct_then;
use crate::gpu::{MOST_CANVAS_AREA, MOST_CANVAS_PIXELS, MOST_CANVAS_SIDE, interpose};
use crate::images::ForCanvas;
use crate::record::ProcessRecord;

pub const CHANNEL: &str = "canvas";

/// The answer to a request for a canvas: the thread's sender and the canvas's number, or `None`.
pub type CreateReply = GenericSender<Option<(GenericSender<CanvasMsg>, CanvasId)>>;

/// The pixels of a canvas of `width` by `height`, which a process may name only if it is within
/// what the script itself allows (`adjust_canvas_size`).
fn pixels_of(message: &'static str, width: u64, height: u64) -> Result<u64, Refused> {
    if width > MOST_CANVAS_SIDE ||
        height > MOST_CANVAS_SIDE ||
        width.saturating_mul(height) > MOST_CANVAS_AREA
    {
        return Err(Refused::asked_by_a_page(
            message,
            format!(
                "it named a canvas of {width} by {height} pixels, and a canvas may be at most \
                 {MOST_CANVAS_SIDE} wide or high and {MOST_CANVAS_AREA} pixels in all"
            ),
        ));
    }
    Ok(width * height)
}

/// **Check 33, a new canvas.** A process may ask for one more canvas of a size that the script
/// allows, while it has fewer than [`crate::gpu::MOST_CANVASES`] and they hold at most
/// [`MOST_CANVAS_PIXELS`] together. Returns the pixels of the canvas.
pub fn creation(record: &ProcessRecord, width: u64, height: u64) -> Result<u64, Refused> {
    let pixels = pixels_of("CreateCanvasPaintThread", width, height)?;
    record.may_have_canvas(pixels).map_err(|reason| {
        Refused::asked_by_a_page(
            "CreateCanvasPaintThread",
            format!("it asked for a canvas, and {reason}"),
        )
    })?;
    Ok(pixels)
}

/// Make the answer to a request for a canvas go through the first process once more: the number
/// of the canvas is then the process's, and the sender in the answer is the process's gate and
/// not the canvas thread's own. The gate is made at the first answer, because the constellation
/// makes the canvas thread when the first canvas is asked for.
pub fn interpose_creation(
    record: &Arc<ProcessRecord>,
    pixels: u64,
    reply: CreateReply,
) -> Result<CreateReply, Refused> {
    interpose(
        record,
        "CreateCanvasPaintThread",
        reply,
        move |record, answer| {
            let Some((thread, id)) = answer else {
                return Some(None);
            };
            // A canvas that the process may not have (it is gone, or has more than it may by now)
            // is let go of at once, and the process is told that there is none.
            let gate = if record.grant_canvas(id.0, pixels) {
                record.canvas_gate(|| admit(record, thread.clone()))
            } else {
                None
            };
            match gate {
                Some(gate) => Some(Some((gate, id))),
                None => {
                    record.release_canvas(id.0);
                    let _ = thread.send((id, vec![CanvasCommand::Destroy]));
                    Some(None)
                },
            }
        },
    )
}

/// The process's own channel to the canvas thread. When the process is gone, the canvases that it
/// still held are destroyed, which the thread would never do (it keeps a canvas until it is told).
/// `None`, refused and recorded, if the first process cannot make it.
fn admit(
    record: &Arc<ProcessRecord>,
    target: GenericSender<CanvasMsg>,
) -> Option<GenericSender<CanvasMsg>> {
    try_gate_direct_then(
        record,
        CHANNEL,
        target,
        rule,
        |record, target| {
            for id in record.take_canvases() {
                let _ = target.send((CanvasId(id), vec![CanvasCommand::Destroy]));
            }
        },
        Some(Box::new(|record, message| check(record, message).is_ok())),
    )
    .map_err(|reason| record.refuse_asked(CHANNEL, "CreateCanvasPaintThread", reason))
    .ok()
}

/// What the commands of one message do to the canvases that the process holds, worked out before
/// anything is passed on, in order (a batch may destroy a canvas and name it again).
#[derive(Default)]
struct Plan {
    /// The pixels of each canvas that this message makes a different size, or `None` if it
    /// destroys it.
    sizes: HashMap<u64, Option<u64>>,
    /// The pixels of all the canvases, as this message leaves them.
    total: Option<u64>,
    /// The canvases that this message gives an image key, with the key.
    image_keys: Vec<(u64, ImageKey)>,
}

impl Plan {
    fn size_of(&self, record: &ProcessRecord, id: u64) -> Option<u64> {
        match self.sizes.get(&id) {
            Some(size) => *size,
            None => record.canvas_pixels_of(id),
        }
    }

    fn total(&mut self, record: &ProcessRecord) -> u64 {
        *self
            .total
            .get_or_insert_with(|| record.canvas_pixels_held())
    }

    fn held(
        &self,
        record: &ProcessRecord,
        message: &'static str,
        id: CanvasId,
    ) -> Result<(), Refused> {
        if self.size_of(record, id.0).is_some() {
            return Ok(());
        }
        Err(Refused::new(
            message,
            format!(
                "it named the canvas {}, which the first process did not make for it",
                id.0
            ),
        ))
    }

    fn command(
        &mut self,
        record: &ProcessRecord,
        id: CanvasId,
        command: &CanvasCommand,
    ) -> Result<(), Refused> {
        let name: &'static str = command_name(command);
        self.held(record, name, id)?;
        match command {
            CanvasCommand::Recreate(None) => Ok(()),
            CanvasCommand::Recreate(Some(size)) => {
                let pixels = pixels_of("Recreate", size.width, size.height)?;
                let before = self.size_of(record, id.0).unwrap_or(0);
                let total = self.total(record);
                let after = total.saturating_sub(before).saturating_add(pixels);
                if after > MOST_CANVAS_PIXELS {
                    return Err(Refused::asked_by_a_page(
                        "Recreate",
                        format!("its canvases would hold more than {MOST_CANVAS_PIXELS} pixels"),
                    ));
                }
                self.total = Some(after);
                self.sizes.insert(id.0, Some(pixels));
                Ok(())
            },
            CanvasCommand::Destroy => {
                let before = self.size_of(record, id.0).unwrap_or(0);
                let total = self.total(record);
                self.total = Some(total.saturating_sub(before));
                self.sizes.insert(id.0, None);
                Ok(())
            },
            CanvasCommand::SetImageKey(key) => {
                image_key_held(record, "SetImageKey", *key)?;
                if self.image_keys.iter().any(|(_, given)| given == key) {
                    return Err(image_key_refused("SetImageKey", *key));
                }
                self.image_keys.push((id.0, *key));
                Ok(())
            },
            CanvasCommand::DrawImageInOther(other, ..) => {
                self.held(record, "DrawImageInOther", *other)
            },
            // What these name is the canvas that the message is for, which is held. What they
            // draw, and the memory that the commands carry, are the process's own (F34).
            CanvasCommand::DrawImage(..) |
            CanvasCommand::DrawEmptyImage(..) |
            CanvasCommand::ClearRect(..) |
            CanvasCommand::ClipPath(..) |
            CanvasCommand::PopClips(_) |
            CanvasCommand::FillPath(..) |
            CanvasCommand::FillText(..) |
            CanvasCommand::StrokeText(..) |
            CanvasCommand::FillRect(..) |
            CanvasCommand::GetImageData(..) |
            CanvasCommand::PutImageData(..) |
            CanvasCommand::StrokeRect(..) |
            CanvasCommand::StrokePath(..) |
            CanvasCommand::UpdateImage(_) => Ok(()),
        }
    }

    /// The message is passed on: the record says what the process holds from now on. False if it
    /// is not to be passed on after all, because it gives a canvas a key and comes late.
    fn commit(self, record: &ProcessRecord) -> Result<bool, Refused> {
        // First, because a canvas that this message destroys as well takes its key with it. The
        // process's other gates are other threads, and use up keys too, so this looks once more.
        match record.give_keys_to_canvases(&self.image_keys) {
            ForCanvas::Free => {},
            ForCanvas::Late => return Ok(false),
            ForCanvas::No => {
                return Err(Refused::new(
                    "SetImageKey",
                    "it named an image key that another of its messages has used".to_owned(),
                ));
            },
        }
        for (id, size) in self.sizes {
            match size {
                Some(pixels) => {
                    let _ = record.resize_canvas(id, pixels);
                },
                None => {
                    record.release_canvas(id);
                },
            }
        }
        Ok(true)
    }
}

/// **Check 33, an image key.** WebRender names an image by a key, and the canvas thread updates
/// the key that a canvas was given with the canvas's pixels. A process may give a canvas only a
/// key that the first process gave **that process**: the keys of a window are shared by every
/// process that holds a page of it (a frame of another site is another process), and a key of
/// another process's would replace or delete its image. And only one that it has not used: the
/// thread deletes the image of a key with its canvas, so no other canvas and no message to
/// painting may go on to change it (`crate::images`).
pub fn image_key_held(
    record: &ProcessRecord,
    message: &'static str,
    key: ImageKey,
) -> Result<(), Refused> {
    match record.image_key_for_canvas(key) {
        // A key that the process held until it ended is one that it had the right to name: the
        // rule drops the message that comes late, and does not count it.
        ForCanvas::Free | ForCanvas::Late => Ok(()),
        ForCanvas::No => Err(image_key_refused(message, key)),
    }
}

pub(crate) fn image_key_refused(message: &'static str, key: ImageKey) -> Refused {
    Refused::new(
        message,
        format!(
            "it named the image key {key:?} ({}), which the first process did not give it, or \
             which it has used already",
            PainterId::from(key.0)
        ),
    )
}

fn command_name(command: &CanvasCommand) -> &'static str {
    match command {
        CanvasCommand::Recreate(_) => "Recreate",
        CanvasCommand::Destroy => "Destroy",
        CanvasCommand::SetImageKey(_) => "SetImageKey",
        CanvasCommand::DrawImage(..) => "DrawImage",
        CanvasCommand::DrawEmptyImage(..) => "DrawEmptyImage",
        CanvasCommand::DrawImageInOther(..) => "DrawImageInOther",
        CanvasCommand::ClearRect(..) => "ClearRect",
        CanvasCommand::ClipPath(..) => "ClipPath",
        CanvasCommand::PopClips(_) => "PopClips",
        CanvasCommand::FillPath(..) => "FillPath",
        CanvasCommand::FillText(..) => "FillText",
        CanvasCommand::StrokeText(..) => "StrokeText",
        CanvasCommand::FillRect(..) => "FillRect",
        CanvasCommand::GetImageData(..) => "GetImageData",
        CanvasCommand::PutImageData(..) => "PutImageData",
        CanvasCommand::StrokeRect(..) => "StrokeRect",
        CanvasCommand::StrokePath(..) => "StrokePath",
        CanvasCommand::UpdateImage(_) => "UpdateImage",
    }
}

/// What the rule would do with `message`, with nothing changed on the record: [`rule`] is what
/// passes it on. Returns what the message does to the canvases that the process holds.
fn plan(record: &ProcessRecord, message: &CanvasMsg) -> Result<Plan, Refused> {
    let (id, commands) = message;
    let mut plan = Plan::default();
    // One by one and in order: a message may destroy a canvas and name it again.
    for command in commands {
        plan.command(record, *id, command)?;
    }
    Ok(plan)
}

/// Whether the process may send `message`: the canvas must be one of its own, and so must any
/// other that the message names, and a size must be one that the script allows.
pub fn check(record: &ProcessRecord, message: &CanvasMsg) -> Result<(), Refused> {
    plan(record, message).map(|_| ())
}

/// The rule of the gate of a content process's channel to the canvas thread: the message goes on
/// if [`check`] allows it. A refusal is kept on the record. A refused `GetImageData` is not
/// answered: the sender in it is dropped with the message and the page that waits sees the channel
/// close (it is the process's own sender: F31).
pub fn rule(record: &Arc<ProcessRecord>, message: CanvasMsg) -> Option<CanvasMsg> {
    match plan(record, &message).and_then(|plan| plan.commit(record)) {
        Ok(true) => Some(message),
        // Late: the process has ended, or its window is gone. Nothing is to be updated for it.
        Ok(false) => None,
        Err(refused) => {
            record.turn_away(CHANNEL, &refused);
            None
        },
    }
}
