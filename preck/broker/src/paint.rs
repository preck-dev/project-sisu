// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The rules that the first process applies to what a content process says to painting
//! (`PaintMessage`, 23 messages, through `CrossProcessPaintApi`; issue #396, F4).
//!
//! A content process used to hold a copy of the callback that every process shares, and could
//! name any web view and any pipeline in a message that draws, scrolls or throws away what is
//! drawn. Now its callback is its own, and ends in a rule: **a message may name only a web view,
//! a pipeline and a painter of a page that the constellation put into this process**
//! ([`ProcessRecord::hold_pipeline`]), and what only the first process sends is refused.
//!
//! `check` has no wildcard arm: a new kind of message in `PaintMessage` does not compile here
//! until someone has said which of these it is.

use std::collections::{HashMap, HashSet};
use std::fmt::Debug;
use std::hash::Hash;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};
use embedder_traits::EventLoopWaker;
use paint_api::display_list::{
    DisplayListDepth, MOST_PROPERTY_UPDATES, Nesting, PaintDisplayListInfo, ScrollTreeNode,
};
use paint_api::{
    CrossProcessPaintApi, ImageUpdate, PaintMessage, SerializableDisplayListPayload,
    SerializableImageData, UNUSED_KEY_NUMBER, check_image_descriptor,
};
use servo_base::generic_channel::{SendError, TryReceiveError, measure_answer};
use servo_base::id::{ContainerTimingID, PainterId, PipelineId, ScrollTreeNodeId, WebViewId};
use servo_base::system_memory::system_memory;
use webrender_api::units::LayoutRect;
use webrender_api::{
    BuiltDisplayList, BuiltDisplayListDescriptor, DisplayItem, DisplayItemRef, DisplayListBuilder,
    DisplayListPayload, ExternalScrollId, FontInstanceKey, FontKey, IdNamespace, ImageDescriptor,
    ImageKey, PipelineId as WebRenderPipelineId,
};

use crate::budget::HeldDescriptors;
use crate::gpu::interpose;
use crate::record::{Embedding, MOST_FONT_VARIATIONS, ProcessRecord, Shown};
use crate::{Refused, display_list};

/// The channel's name in the log.
pub const CHANNEL: &str = "paint";

/// The font keys that the font service has given a process (#1028), and the fonts and font
/// instances that it has added to painting under them (#968). A key is forgotten when the process
/// deletes its font or instance, so each set holds at most as many as the process was given
/// (`MOST_FONT_KEYS`).
///
/// `drawable` is what the text of the process's display lists may name (#1238): every instance
/// that the font service gave the process, of its web fonts and of system fonts. A deleted one
/// stays in it, because a page can still draw text that it laid out before (painting leaves that
/// text out), so it holds at most `MOST_FONT_KEYS` and `MOST_FONT_INSTANCES` together.
#[derive(Default)]
pub(crate) struct Fonts {
    pub(crate) given_fonts: HashSet<FontKey>,
    pub(crate) given_instances: HashSet<FontInstanceKey>,
    fonts: HashSet<FontKey>,
    instances: HashSet<FontInstanceKey>,
    /// The fonts that did not reach painting, because the share was used up (#744). No more
    /// than `given_fonts`: only a key that the process was given gets this far.
    lost: HashSet<FontKey>,
    pub(crate) drawable: HashSet<FontInstanceKey>,
    /// How many [`KeyHolder`]s there are.
    holders: usize,
    /// Where painting hears of the process's keys when the last holder goes.
    painting: Option<Painting>,
}

type Painting = (
    Sender<Result<PaintMessage, SendError>>,
    Box<dyn EventLoopWaker>,
);

/// Held by each gate that keys reach the process or painting through: `Gate:fonts`, which notes
/// the keys that the process is given, and `Gate:paint`, which passes on what it adds under
/// them. Both go when the process's channels have closed. When the last has gone, so that no
/// key can be noted and nothing can be added any more, painting is told which keys the process
/// had not deleted, and which pages it had: it lets go of them once those are gone (#1501).
pub(crate) struct KeyHolder(Arc<ProcessRecord>);

impl KeyHolder {
    pub(crate) fn new(record: &Arc<ProcessRecord>) -> KeyHolder {
        record.fonts().holders += 1;
        KeyHolder(Arc::clone(record))
    }
}

impl Drop for KeyHolder {
    fn drop(&mut self) {
        let (keys, instances, painting) = {
            let mut fonts = self.0.fonts();
            fonts.holders -= 1;
            if fonts.holders > 0 {
                return;
            }
            (
                std::mem::take(&mut fonts.given_fonts),
                std::mem::take(&mut fonts.given_instances),
                fonts.painting.take(),
            )
        };
        let Some((painting, waker)) = painting else {
            return;
        };
        let mut windows: HashMap<IdNamespace, (Vec<FontKey>, Vec<FontInstanceKey>)> =
            HashMap::new();
        for key in keys {
            windows.entry(key.0).or_default().0.push(key);
        }
        for instance in instances {
            windows.entry(instance.0).or_default().1.push(instance);
        }
        let pipelines = self.0.pipelines_it_had();
        for (window, (keys, instances)) in windows {
            let message = PaintMessage::FontsOfEndedProcess(
                PainterId::from(window),
                pipelines.clone(),
                keys,
                instances,
            );
            // Painting that has gone holds nothing.
            let _ = painting.send(Ok(message));
            waker.wake();
        }
    }
}

/// That a key is one of the window that the message is for.
fn of_painter(message: &'static str, painter: PainterId, key: IdNamespace) -> Result<(), Refused> {
    if key == IdNamespace::from(painter) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!("it named a key of another window than {painter}"),
    ))
}

/// That a key which a font or an instance is added under is not the key of none (#1031).
fn not_unused(message: &'static str, number: u32) -> Result<(), Refused> {
    if number != UNUSED_KEY_NUMBER {
        return Ok(());
    }
    // Not one that ends the process: the font service answers with this key when a page has all
    // the keys that it may have, and the engine adds under it all the same (check 50).
    Err(Refused::asked_by_a_page(
        message,
        "it named the key of no font".to_string(),
    ))
}

/// That the font service gave the process the key that it adds a font or an instance under
/// (#1028): `held` is what it was given.
fn given<K: Eq + Hash + Debug>(
    message: &'static str,
    held: &HashSet<K>,
    key: &K,
) -> Result<(), Refused> {
    if held.contains(key) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!("it named {key:?}, a key that the font service did not give it"),
    ))
}

/// What only the first process sends: the constellation's and painting's own.
fn first_process_only(message: &'static str) -> Result<(), Refused> {
    Err(Refused::new(
        message,
        "only the first process sends this message".to_owned(),
    ))
}

fn webview(
    record: &ProcessRecord,
    message: &'static str,
    webview: WebViewId,
) -> Result<(), Refused> {
    if record.holds_webview(webview) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!("it named {webview:?}, and the first process put no page of it in it"),
    ))
}

/// The page must be the process's. A message for a page that the process had and the constellation
/// closed may come late: it is not ordered with what the process says to the constellation. It is
/// refused, and not held against the process (check 50).
fn pipeline(
    record: &ProcessRecord,
    message: &'static str,
    webview: WebViewId,
    pipeline: servo_base::id::PipelineId,
) -> Result<(), Refused> {
    if record.holds_pipeline_of(pipeline, webview) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it named {pipeline:?} of {webview:?}, a page that the first process did not put in it"
        ),
    )
    .asked_by_a_page_if(record.has_gone_from(pipeline, webview)))
}

/// That the scroll node which a message names is one of the page that it names. Painting moves
/// what is drawn by the node's id, whichever page's tree it looked the node up in.
fn node_of(
    message: &'static str,
    page: WebRenderPipelineId,
    node: ExternalScrollId,
) -> Result<(), Refused> {
    if node.1 == page {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!("it named {node:?}, a node of another page than {page:?}"),
    ))
}

/// The same for a pipeline that painting names as WebRender does: a namespace and an index. A
/// process may name any number, so this compares and does not convert (the conversion to a
/// pipeline of the engine panics for an index of 0).
fn numbered_pipeline(
    record: &ProcessRecord,
    message: &'static str,
    webview: WebViewId,
    namespace: u32,
    index: u32,
) -> Result<(), Refused> {
    if record.holds_numbered_pipeline_of(namespace, index, webview) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it named the pipeline {namespace}:{index} of {webview:?}, a page that the first process did not put in it"
        ),
    )
    .asked_by_a_page_if(record.has_gone_numbered_from(namespace, index, webview)))
}

fn painter(
    record: &ProcessRecord,
    message: &'static str,
    painter: PainterId,
) -> Result<(), Refused> {
    if record.holds_painter(painter) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!("it named {painter}, and the first process put no page of its window in it"),
    )
    // A service worker's fonts are of the window of the page that registered it (check 50). The
    // other messages that name only a painter share this rule, and the excuse with it.
    .asked_by_a_page_if(record.service_worker_outlived_painter(painter)))
}

/// Whether painting may be given an image that a content process describes with `descriptor`,
/// with `length` bytes of pixels.
fn image_of(descriptor: &ImageDescriptor, length: usize) -> Result<(), Refused> {
    check_image_descriptor(descriptor, length).map_err(|reason| {
        Refused::new(
            "UpdateImages",
            format!("of an image, {descriptor:?} with {length} bytes: {reason}"),
        )
    })
}

/// The same for an image in either of the forms that a message carries it in. An external image
/// is a number for something that a thread of the first process owns. Only the first process makes
/// these numbers and uses them: the images of WebGL and WebGPU are given to painting by their
/// threads, and a content process draws its video from raw frames (check 35).
fn image(descriptor: &ImageDescriptor, data: &SerializableImageData) -> Result<(), Refused> {
    match data {
        SerializableImageData::Raw(pixels) => image_of(descriptor, pixels.len()),
        SerializableImageData::External(external) => Err(Refused::new(
            "UpdateImages",
            format!(
                "it named the external image {}, and only the first process may",
                external.id.0
            ),
        )),
    }
}

/// **Check 18, the pixels of the images.** Whose the images are is `crate::images`'s to say.
fn image_update(update: &ImageUpdate) -> Result<(), Refused> {
    match update {
        ImageUpdate::AddImage(_, descriptor, data, _) => image(descriptor, data),
        ImageUpdate::UpdateImage(_, descriptor, data, _) => image(descriptor, data),
        // An image whose pixels are not all there ends the bundle, for painting as well.
        ImageUpdate::AddImages(bundle) => bundle
            .iter()
            .try_for_each(|(_, descriptor, pixels)| image_of(&descriptor, pixels.len())),
        // It describes a part of an image that painting has already. The painter compares the two.
        ImageUpdate::UpdateImageForAnimation(..) => Ok(()),
        ImageUpdate::DeleteImage(_) => Ok(()),
    }
}

/// **Check 44, what the window shows now**, for the messages that draw or scroll: the page that
/// one names, or some page of the process if it names none. `None` for what shows nothing: the
/// keys, pictures and fonts that a page keeps while it is in the session history, the empty first
/// list of a page, and the word that a page is gone.
///
/// The viewport (how the page is zoomed, and the keys that scroll it) is the top page's to say. Of the windows that a
/// `GenerateFrame` names this is the one that is shown the least: [`rule`] takes out those that show
/// no page of the process now, and passes the message on for the others.
///
/// No wildcard arm, as in [`check`].
fn shown(record: &ProcessRecord, message: &PaintMessage) -> Option<Shown> {
    match message {
        PaintMessage::ScrollNodeToOffset(view, named, ..) => {
            Some(record.shown_numbered_page(named.0, named.1, *view))
        },
        PaintMessage::ScrollNodeByKey(view, named, ..) |
        PaintMessage::SmoothScrollNode(view, named, ..) |
        PaintMessage::StopScrollGlide(view, named, ..) => Some(record.shown_page(*named, *view)),
        PaintMessage::UpdateEpoch {
            webview_id,
            pipeline_id,
            ..
        } |
        PaintMessage::UpdateProperties {
            webview_id,
            pipeline_id,
            ..
        } => Some(record.shown_page(*pipeline_id, *webview_id)),
        PaintMessage::DelayNewFrameForCanvas(view, named, ..) => {
            Some(record.shown_page(*named, *view))
        },
        // The page that the list is for comes with its data: `with_its_data` asks about it.
        PaintMessage::SendDisplayList { webview_id, .. } => Some(record.shown_in(*webview_id)),
        PaintMessage::ScrollViewportByKey(view, ..) | PaintMessage::Viewport(view, _) => {
            Some(record.shown_at_the_top_of(*view))
        },
        PaintMessage::GenerateFrame(painters) => painters
            .iter()
            .map(|named| record.shown_in_painter(*named))
            .min(),
        PaintMessage::PipelineExited(..) |
        PaintMessage::SendInitialTransaction(..) |
        PaintMessage::GenerateImageKey(..) |
        PaintMessage::GenerateImageKeysForPipeline(..) |
        PaintMessage::UpdateImages(..) |
        PaintMessage::GenerateFontKeys(..) |
        PaintMessage::AddFont(..) |
        PaintMessage::AddSystemFont(..) |
        PaintMessage::AddFontInstance(..) |
        PaintMessage::RemoveFonts(..) |
        PaintMessage::FontsOfEndedProcess(..) |
        PaintMessage::TakenByPainting(..) => None,
        // The first process's own, which `check` refuses.
        PaintMessage::ChangeRunningAnimationsState(..) |
        PaintMessage::SetFrameTreeForWebView(..) |
        PaintMessage::SetThrottled(..) |
        PaintMessage::NewWebRenderFrameReady(..) |
        PaintMessage::CollectMemoryReport(..) |
        PaintMessage::DisplayListReceived { .. } |
        PaintMessage::ScreenshotReadinessReponse(..) => None,
    }
}

fn not_shown(message: &'static str) -> Refused {
    Refused::new(
        message,
        "it drew for a window that does not show the page now (it was left, and is in the session history)"
            .to_owned(),
    )
}

/// Whether the process that `record` stands for may send `message`.
pub fn check(record: &ProcessRecord, message: &PaintMessage) -> Result<(), Refused> {
    check_what_it_names(record, message)?;
    if shown(record, message) == Some(Shown::No) {
        return Err(not_shown(message.into()));
    }
    Ok(())
}

/// Check 18: the message names only what is the process's.
fn check_what_it_names(record: &ProcessRecord, message: &PaintMessage) -> Result<(), Refused> {
    match message {
        // The first process's own: the constellation's messages about pipelines and web views, and
        // painting's about itself.
        PaintMessage::ChangeRunningAnimationsState(..) => {
            first_process_only("ChangeRunningAnimationsState")
        },
        PaintMessage::SetFrameTreeForWebView(..) => first_process_only("SetFrameTreeForWebView"),
        PaintMessage::SetThrottled(..) => first_process_only("SetThrottled"),
        PaintMessage::NewWebRenderFrameReady(..) => first_process_only("NewWebRenderFrameReady"),
        PaintMessage::CollectMemoryReport(_) => first_process_only("CollectMemoryReport"),
        // Made here, from a `SendDisplayList`, once its data is read.
        PaintMessage::DisplayListReceived { .. } => first_process_only("DisplayListReceived"),
        PaintMessage::ScreenshotReadinessReponse(..) => {
            first_process_only("ScreenshotReadinessReponse")
        },
        // The font service's, which is in the first process: it asks for keys in batches and
        // gives them to the processes through its own gate (check 32).
        PaintMessage::GenerateFontKeys(..) => first_process_only("GenerateFontKeys"),
        PaintMessage::FontsOfEndedProcess(..) => first_process_only("FontsOfEndedProcess"),
        PaintMessage::TakenByPainting(..) => first_process_only("TakenByPainting"),

        // A pipeline of a web view.
        PaintMessage::PipelineExited(view, named, _) => {
            pipeline(record, "PipelineExited", *view, *named)
        },
        PaintMessage::SendInitialTransaction(view, named) => {
            numbered_pipeline(record, "SendInitialTransaction", *view, named.0, named.1)
        },
        PaintMessage::ScrollNodeToOffset(view, named, _, node) => {
            numbered_pipeline(record, "ScrollNodeToOffset", *view, named.0, named.1)?;
            node_of("ScrollNodeToOffset", *named, *node)
        },
        PaintMessage::ScrollNodeByKey(view, named, node, ..) => {
            pipeline(record, "ScrollNodeByKey", *view, *named)?;
            node_of("ScrollNodeByKey", (*named).into(), *node)
        },
        PaintMessage::SmoothScrollNode(view, named, node, ..) => {
            pipeline(record, "SmoothScrollNode", *view, *named)?;
            node_of("SmoothScrollNode", (*named).into(), *node)
        },
        PaintMessage::StopScrollGlide(view, named, node, _) => {
            pipeline(record, "StopScrollGlide", *view, *named)?;
            node_of("StopScrollGlide", (*named).into(), *node)
        },
        PaintMessage::UpdateEpoch {
            webview_id,
            pipeline_id,
            ..
        } => pipeline(record, "UpdateEpoch", *webview_id, *pipeline_id),
        PaintMessage::UpdateProperties {
            webview_id,
            pipeline_id,
            update,
            ..
        } => {
            pipeline(record, "UpdateProperties", *webview_id, *pipeline_id)?;
            let most = update
                .transforms
                .len()
                .max(update.opacities.len())
                .max(update.scrolling_areas.len());
            if most > MOST_PROPERTY_UPDATES {
                return Err(Refused::new(
                    "UpdateProperties",
                    format!("it named {most} values, and may name {MOST_PROPERTY_UPDATES}"),
                ));
            }
            Ok(())
        },
        PaintMessage::GenerateImageKeysForPipeline(view, named, _) => {
            pipeline(record, "GenerateImageKeysForPipeline", *view, *named)
        },
        PaintMessage::DelayNewFrameForCanvas(view, named, _, keys) => {
            pipeline(record, "DelayNewFrameForCanvas", *view, *named)?;
            record
                .images_to_wait_for(PainterId::from(*view), keys)
                .map(|_| ())
        },

        // A web view. `SendDisplayList` names the pipeline that it draws in the information that
        // it sends after the message, on a channel that the message carries: `with_its_data`
        // checks it once it is read.
        PaintMessage::ScrollViewportByKey(view, ..) => {
            webview(record, "ScrollViewportByKey", *view)
        },
        PaintMessage::SendDisplayList { webview_id, .. } => {
            webview(record, "SendDisplayList", *webview_id)
        },
        PaintMessage::GenerateImageKey(view, _) => webview(record, "GenerateImageKey", *view),
        PaintMessage::Viewport(view, _) => webview(record, "Viewport", *view),

        // A painter (the one of a window, which its web views share).
        PaintMessage::GenerateFrame(painters) => {
            for named in painters {
                painter(record, "GenerateFrame", *named)?;
            }
            Ok(())
        },
        PaintMessage::UpdateImages(named, updates) => {
            painter(record, "UpdateImages", *named)?;
            updates.iter().try_for_each(image_update)?;
            record.may_update_images(*named, updates)
        },
        PaintMessage::AddFont(named, key, ..) => {
            painter(record, "AddFont", *named)?;
            of_painter("AddFont", *named, key.0)?;
            not_unused("AddFont", key.1)?;
            given("AddFont", &record.fonts().given_fonts, key)
        },
        // The handle names a file of the system's fonts, which painting opens: the font service
        // of the first process adds these (check 32).
        PaintMessage::AddSystemFont(..) => first_process_only("AddSystemFont"),
        // The variations are read by the glyph rasteriser of the first process: as few as the
        // font service takes (check 32). WebRender `assert!`s that it knows the font (#968).
        PaintMessage::AddFontInstance(named, instance, font, .., variations) => {
            painter(record, "AddFontInstance", *named)?;
            of_painter("AddFontInstance", *named, instance.0)?;
            of_painter("AddFontInstance", *named, font.0)?;
            not_unused("AddFontInstance", instance.1)?;
            {
                let held = record.fonts();
                if !held.fonts.contains(font) {
                    // A font under the key of none was refused, as above.
                    return Err(Refused::new(
                        "AddFontInstance",
                        format!("it named {font:?}, a font that it has not added or has deleted"),
                    )
                    .asked_by_a_page_if(font.1 == UNUSED_KEY_NUMBER));
                }
                given("AddFontInstance", &held.given_instances, instance)?;
            }
            if variations.len() > MOST_FONT_VARIATIONS {
                return Err(Refused::asked_by_a_page(
                    "AddFontInstance",
                    format!(
                        "it named {} variations of a font, and may name {MOST_FONT_VARIATIONS}",
                        variations.len()
                    ),
                ));
            }
            Ok(())
        },
        PaintMessage::RemoveFonts(named, ..) => painter(record, "RemoveFonts", *named),
    }
}

/// The name of a message's variant, for the log.
pub fn variant_name(message: &PaintMessage) -> &'static str {
    message.into()
}

/// The descriptors of the first process that a `SendDisplayList` carries: the receivers of its
/// information and of its data.
const DESCRIPTORS_OF_A_DISPLAY_LIST: usize = 2;

/// Each region of shared memory in a message is a descriptor of the first process while it is
/// held, and the messages for painting wait in a queue that has no end. So the regions are taken
/// from the process's share of the descriptors (#744), and given back when painting has taken
/// them and dropped them, or when the message is dropped. Why not, if the share is used up.
fn hold_memory(record: &ProcessRecord, message: &mut PaintMessage) -> Result<(), String> {
    let regions = match message {
        PaintMessage::UpdateImages(_, updates) => updates
            .iter_mut()
            .filter_map(|update| update.memory_mut())
            .count(),
        PaintMessage::AddFont(..) => 1,
        _ => 0,
    };
    // Nothing is not asked for: a budget that is used up would refuse it.
    if regions == 0 {
        return Ok(());
    }
    let held = Arc::new(record.answers().hold_descriptors(regions)?);
    match message {
        PaintMessage::UpdateImages(_, updates) => {
            for memory in updates.iter_mut().filter_map(|update| update.memory_mut()) {
                memory.hold(held.clone());
            }
        },
        PaintMessage::AddFont(_, _, data, _) => Arc::make_mut(data).hold(held),
        _ => {},
    }
    Ok(())
}

/// How long the data of a display list may take to arrive, each of its two parts. A process that
/// keeps to the rules sends them right after the message; one that does not send them loses the
/// display list, and what it sends afterwards waits, and nothing else does.
const DISPLAY_LIST_WAIT: Duration = Duration::from_secs(5);

/// How many of one process's messages that carry a channel may wait for its `Gate:paint` at a
/// time: display lists ([`PaintMessage::SendDisplayList`], two channels each) and requests for
/// image keys (one each). A waiting list holds two descriptors of the first process, and a
/// waiting request for a key three, because its sender is already replaced (`interpose`). The
/// message at the head may wait for [`DISPLAY_LIST_WAIT`] twice. That holds for an unfinished one
/// on Windows; elsewhere it waits as long as the process lives.
///
/// The bound is far above what a process that keeps to the rules has waiting: it sends a list for
/// each of its documents that changed, one after the other, and may be well ahead of the thread.
/// A list that is refused is lost, and its page shows the old one until it changes again. One
/// process can make the first process hold about 2,100 of its 8,192 descriptors here
/// (`docs/design/process-broker.md`, 5.7a).
pub const MOST_WAITING_WITH_CHANNELS: usize = 1024;

/// The most bytes, shared memory counted, of one content process's messages that may wait for
/// its `Gate:paint` (#719). One message that is larger is taken if nothing waits. Over it, what
/// the process sends is dropped, except what gives something back: it loses its own pictures,
/// and nothing else is held up or ended. The most that an honest page was seen to leave waiting
/// for painting is 30 MiB.
pub const MOST_BYTES_WAITING_FOR_PAINTING: usize = 1 << 30;

/// The same in messages. An honest page was seen with 128.
pub const MOST_MESSAGES_WAITING_FOR_PAINTING: usize = 65_536;

/// The most bytes of all content processes' messages that may wait for painting, counted as for
/// one process (#719). One process cannot fill it alone.
pub const MOST_BYTES_WAITING_FOR_PAINTING_OF_ALL: usize = 2 << 30;

/// What one process may have waiting for painting whatever the others have: twice the most that
/// an honest page was seen to leave there. One message that is larger is taken if nothing of
/// the process waits.
pub const LEAST_BYTES_WAITING_FOR_PAINTING_OF_A_PROCESS: usize = 64 << 20;

/// What waits for painting of all processes' messages together.
#[derive(Debug)]
pub struct PaintingTotal {
    bytes: AtomicUsize,
    most: usize,
    most_of_a_process: usize,
    least_of_a_process: usize,
}

impl PaintingTotal {
    /// At most `most` bytes for all, of which each process may always use
    /// `least_of_a_process`.
    pub fn of(most: usize, least_of_a_process: usize) -> Arc<PaintingTotal> {
        Arc::new(PaintingTotal {
            bytes: AtomicUsize::new(0),
            most,
            most_of_a_process: MOST_BYTES_WAITING_FOR_PAINTING,
            least_of_a_process,
        })
    }

    /// A total with the engine's bounds for this computer.
    pub(crate) fn with_the_engines_bounds() -> Arc<PaintingTotal> {
        PaintingTotal::for_a_computer_with(system_memory().map(|memory| memory.total))
    }

    /// The engine's bounds on a computer with `memory` bytes: all together at most a quarter of
    /// it and [`MOST_BYTES_WAITING_FOR_PAINTING_OF_ALL`], one process at most half of that and
    /// [`MOST_BYTES_WAITING_FOR_PAINTING`]. `None`, the system does not say: the two constants.
    pub fn for_a_computer_with(memory: Option<u64>) -> Arc<PaintingTotal> {
        let most = memory
            .and_then(|memory| usize::try_from(memory / 4).ok())
            .map_or(MOST_BYTES_WAITING_FOR_PAINTING_OF_ALL, |quarter| {
                quarter.min(MOST_BYTES_WAITING_FOR_PAINTING_OF_ALL)
            });
        Arc::new(PaintingTotal {
            bytes: AtomicUsize::new(0),
            most,
            most_of_a_process: (most / 2).min(MOST_BYTES_WAITING_FOR_PAINTING),
            least_of_a_process: LEAST_BYTES_WAITING_FOR_PAINTING_OF_A_PROCESS,
        })
    }

    /// The most of all processes together, and of one.
    pub fn bounds_for_testing(&self) -> (usize, usize) {
        (self.most, self.most_of_a_process)
    }

    /// The one that the content processes of this process, the first, share.
    pub(crate) fn of_this_process() -> Arc<PaintingTotal> {
        static TOTAL: OnceLock<Arc<PaintingTotal>> = OnceLock::new();
        Arc::clone(TOTAL.get_or_init(PaintingTotal::with_the_engines_bounds))
    }

    /// The bytes that are counted as waiting.
    pub fn waiting_for_testing(&self) -> usize {
        self.bytes.load(Ordering::Relaxed)
    }
}

/// The messages that may wait over a full bound because something waits for their answer, or
/// because painting would keep something for ever without them ([`is_awaited`]). Each is small.
/// They are bounded in number: when the bound is full by its bytes, as many may wait as
/// [`MOST_MESSAGES_WAITING_FOR_PAINTING`] and this together.
const MOST_AWAITED_BEYOND_THE_BOUND: usize = 4096;

/// The most of it that `Gate:paint` has passed on and painting has not taken, before it waits:
/// bytes and messages. One message may be more.
const UNTAKEN_BYTES_BY_PAINTING: usize = 16 << 20;
const UNTAKEN_MESSAGES_BY_PAINTING: usize = 8192;

/// What waits for painting of one process's messages: put up by the router thread, down by the
/// `Gate:paint` that passes them on.
pub(crate) struct Waiting {
    bytes: AtomicUsize,
    messages: AtomicUsize,
    most_bytes: AtomicUsize,
    most_messages: AtomicUsize,
    most_beyond: AtomicUsize,
    all: Arc<PaintingTotal>,
}

impl Drop for Waiting {
    /// What still waits of a process that has gone, painting having gone before it.
    fn drop(&mut self) {
        self.all
            .bytes
            .fetch_sub(*self.bytes.get_mut(), Ordering::Relaxed);
    }
}

impl Waiting {
    /// Nothing waits yet; what will is counted into `all` too.
    pub(crate) fn of(all: Arc<PaintingTotal>) -> Waiting {
        Waiting {
            bytes: AtomicUsize::new(0),
            messages: AtomicUsize::new(0),
            most_bytes: AtomicUsize::new(all.most_of_a_process),
            most_messages: AtomicUsize::new(MOST_MESSAGES_WAITING_FOR_PAINTING),
            most_beyond: AtomicUsize::new(MOST_AWAITED_BEYOND_THE_BOUND),
            all,
        }
    }

    /// Whether a message of `size` bytes is one too many.
    fn is_full(&self, size: usize) -> bool {
        let bytes = self.bytes.load(Ordering::Relaxed);
        self.messages.load(Ordering::Relaxed) >= self.most_messages.load(Ordering::Relaxed) ||
            (bytes != 0 && bytes.saturating_add(size) > self.most_bytes.load(Ordering::Relaxed)) ||
            (bytes != 0 &&
                bytes.saturating_add(size) > self.all.least_of_a_process &&
                self.all.bytes.load(Ordering::Relaxed).saturating_add(size) > self.all.most)
    }

    /// Whether one more of what is awaited may wait over a full bound.
    fn has_room_beyond(&self) -> bool {
        self.messages.load(Ordering::Relaxed) <
            self.most_messages
                .load(Ordering::Relaxed)
                .saturating_add(self.most_beyond.load(Ordering::Relaxed))
    }

    fn add(&self, size: usize) {
        self.bytes.fetch_add(size, Ordering::Relaxed);
        self.all.bytes.fetch_add(size, Ordering::Relaxed);
        self.messages.fetch_add(1, Ordering::Relaxed);
    }

    fn take(&self, size: usize) {
        self.bytes.fetch_sub(size, Ordering::Relaxed);
        self.all.bytes.fetch_sub(size, Ordering::Relaxed);
        self.messages.fetch_sub(1, Ordering::Relaxed);
    }
}

impl ProcessRecord {
    /// Lower the bounds on what waits for painting, which a test cannot fill.
    pub fn bound_painting_waits_for_testing(&self, bytes: usize, messages: usize) {
        self.painting_waits
            .most_bytes
            .store(bytes, Ordering::Relaxed);
        self.painting_waits
            .most_messages
            .store(messages, Ordering::Relaxed);
    }

    /// Lower the bound on what may wait over a full bound.
    pub fn bound_painting_waits_beyond_for_testing(&self, messages: usize) {
        self.painting_waits
            .most_beyond
            .store(messages, Ordering::Relaxed);
    }

    /// The most bytes that may wait for painting.
    pub fn painting_bound_for_testing(&self) -> usize {
        self.painting_waits.most_bytes.load(Ordering::Relaxed)
    }

    /// The bytes and messages that are counted as waiting for painting.
    pub fn painting_waits_for_testing(&self) -> (usize, usize) {
        (
            self.painting_waits.bytes.load(Ordering::Relaxed),
            self.painting_waits.messages.load(Ordering::Relaxed),
        )
    }
}

/// Whether `message` is not to be dropped for the bound. The page's image cache waits for its
/// batch of keys and asks for no other; a document that has asked to delay its frame is not
/// rendered again until painting has answered, which it does when a frame is asked for; a page
/// takes no scroll offset of a node until its stop is answered; and painting keeps a page until
/// it hears that it is gone.
fn is_awaited(message: &PaintMessage) -> bool {
    matches!(
        message,
        PaintMessage::GenerateImageKeysForPipeline(..) |
            PaintMessage::DelayNewFrameForCanvas(..) |
            PaintMessage::GenerateFrame(..) |
            PaintMessage::StopScrollGlide(..) |
            PaintMessage::PipelineExited(..)
    )
}

/// Make a message that goes on over a full bound as small as it can be.
fn trim_awaited(message: &mut PaintMessage) {
    match message {
        // The canvases' new pictures were dropped, or may be: painting waits for none, and
        // answers with the next frame.
        PaintMessage::DelayNewFrameForCanvas(_, _, _, keys) => *keys = Vec::new(),
        // A window that is named twice gets one frame.
        PaintMessage::GenerateFrame(painters) => {
            let mut named = HashSet::new();
            painters.retain(|painter| named.insert(*painter));
            painters.shrink_to_fit();
        },
        _ => {},
    }
}

/// The bytes of memory that `message` holds beside what its serialized form and its shared memory
/// count: a value that has been read can be many times as large as it was written (a deletion of
/// an image is 3 bytes and an [`ImageUpdate`] about 100).
fn held_in_memory(message: &PaintMessage) -> usize {
    fn of<T>(vector: &Vec<T>) -> usize {
        vector.capacity() * size_of::<T>()
    }
    let beside = match message {
        PaintMessage::UpdateImages(_, updates) => {
            let own = if updates.spilled() {
                updates.capacity() * size_of::<ImageUpdate>()
            } else {
                0
            };
            let bundled: usize = updates
                .iter()
                .map(|update| match update {
                    ImageUpdate::AddImages(bundle) => {
                        bundle.iter().count() * size_of::<(ImageKey, ImageDescriptor, usize)>()
                    },
                    _ => 0,
                })
                .sum();
            own + bundled
        },
        PaintMessage::DelayNewFrameForCanvas(_, _, _, keys) => of(keys),
        PaintMessage::GenerateFrame(painters) => of(painters),
        PaintMessage::RemoveFonts(_, keys, instances) => of(keys) + of(instances),
        PaintMessage::AddFontInstance(.., variations) => of(variations),
        PaintMessage::UpdateProperties { update, .. } => {
            of(&update.transforms) + of(&update.opacities) + of(&update.scrolling_areas)
        },
        _ => 0,
    };
    size_of::<PaintMessage>() + beside
}

fn carries_channels(message: &PaintMessage) -> bool {
    matches!(
        message,
        PaintMessage::SendDisplayList { .. } | PaintMessage::GenerateImageKey(..)
    )
}

/// The way to `Paint` of the process that `record` stands for. Each message passes [`rule`] on
/// the router thread, then waits in a queue of the process's own for its thread (`Gate:paint`),
/// which reads the data of its display lists and passes everything to `painting`, in the order
/// that the process sent it.
///
/// The thread is the process's own, because what it waits for, the data of a display list, is the
/// process's to hold back. It takes the messages from the router and does not read the channel
/// itself: a thread that did made screenshots time out on a loaded machine
/// (`docs/design/process-broker.md`, 5.7a). The rule runs before the queue, so that a refused
/// message is dropped, with what it holds, as soon as it arrives.
pub(crate) fn gate(
    record: &Arc<ProcessRecord>,
    painting: Sender<Result<PaintMessage, SendError>>,
    waker: Box<dyn EventLoopWaker>,
) -> CrossProcessPaintApi {
    let (queue, queued) = unbounded();
    // The descriptors of the display lists in `queue`, in their order.
    let (hold, held) = unbounded::<HeldDescriptors>();
    // The sizes of the messages in `queue`, in their order (#719).
    let (size_of_next, sizes) = unbounded::<usize>();
    // Counted up by the router thread, down by the process's own.
    let waiting = Arc::new(AtomicUsize::new(0));
    let writer = record.unreadable_report();
    let api = {
        let record = Arc::clone(record);
        let waiting = Arc::clone(&waiting);
        let watch = move || writer.end_at_panic();
        CrossProcessPaintApi::new_checked(
            queue,
            waker.clone_box(),
            writer.group(),
            watch,
            move |message| {
                // As in `gate.rs` (#1334).
                if record.broke_the_rules() {
                    return None;
                }
                let message = match message {
                    Ok(message) => message,
                    Err(error) => {
                        // As a gate does (`gate.rs`): the process that sent it is at fault.
                        record.refuse(CHANNEL, "(unreadable)", error.to_string());
                        return None;
                    },
                };
                if carries_channels(&message) &&
                    waiting.load(Ordering::Relaxed) >= MOST_WAITING_WITH_CHANNELS
                {
                    // Dropping the message closes its channels.
                    record.refuse_asked(
                    CHANNEL,
                    variant_name(&message),
                    format!(
                        "{MOST_WAITING_WITH_CHANNELS} of its messages that carry a channel wait already"
                    ),
                );
                    return None;
                }
                let written = measure_answer(&message).bytes;
                let full = record
                    .painting_waits
                    .is_full(written + held_in_memory(&message));
                let message = rule_with_room(&record, message, full)?;
                // What the rule has left of it.
                let size = written + held_in_memory(&message);
                if matches!(message, PaintMessage::SendDisplayList { .. }) {
                    match record
                        .answers()
                        .hold_descriptors(DESCRIPTORS_OF_A_DISPLAY_LIST)
                    {
                        // The thread has gone only if painting has.
                        Ok(descriptors) => drop(hold.send(descriptors)),
                        Err(reason) => {
                            record.refuse_asked(CHANNEL, variant_name(&message), reason);
                            return None;
                        },
                    }
                }
                if carries_channels(&message) {
                    waiting.fetch_add(1, Ordering::Relaxed);
                }
                record.painting_waits.add(size);
                // The thread has gone if painting has, or it was never started: then nothing
                // would take this off the count.
                if size_of_next.send(size).is_err() {
                    record.painting_waits.take(size);
                }
                Some(message)
            },
        )
    };
    let api = match api {
        Ok(api) => api,
        Err(error) => {
            record.fail_start(format!("no way to painting could be made: {error}"));
            return CrossProcessPaintApi::dead();
        },
    };
    let holder = KeyHolder::new(record);
    record.fonts().painting = Some((painting.clone(), waker.clone_box()));
    let spawned = thread::Builder::new()
        .name(format!("Gate:{CHANNEL}"))
        .spawn({
            let record = Arc::clone(record);
            move || {
                serve(&record, queued, &held, &sizes, &waiting, &painting, &*waker);
                // After the last message of the process has been passed on.
                drop(holder);
            }
        });
    if let Err(error) = spawned {
        record.fail_start(format!(
            "no thread for the {CHANNEL} gate could be started: {error}"
        ));
    }
    api
}

/// The loop of the thread of [`gate`], until the process or painting has gone.
fn serve(
    record: &ProcessRecord,
    queued: Receiver<Result<PaintMessage, SendError>>,
    held: &Receiver<HeldDescriptors>,
    sizes: &Receiver<usize>,
    waiting: &AtomicUsize,
    painting: &Sender<Result<PaintMessage, SendError>>,
    waker: &dyn EventLoopWaker,
) {
    // Whether the process has sent a display list that cannot be read.
    let mut unreadable = false;
    // What has been passed on since the last marker, and the marker before it.
    let (mut bytes, mut messages) = (0usize, 0);
    let mut marker: Option<Receiver<()>> = None;
    // The loop ends when the router has dropped the rule, which it does when every copy of the
    // process's sender is gone, and the queue is empty. The rule queues no errors.
    for message in queued.into_iter().flatten() {
        let size = sizes.try_recv().unwrap_or(0);
        let passed = pass_on(record, message, held, waiting, &mut unreadable);
        let mut painting_has_gone = false;
        if let Some(message) = passed {
            // The information and the data of a display list came after the message, and were
            // not in its size.
            bytes = bytes
                .saturating_add(size)
                .saturating_add(data_length(&message));
            messages += 1;
            painting_has_gone = painting.send(Ok(message)).is_err();
            waker.wake();
        }
        record.painting_waits.take(size);
        if painting_has_gone {
            // The first process is shutting down.
            break;
        }
        // Wait while painting is behind, so that the process's messages stay in `queued`,
        // where they are counted (#719).
        if bytes < UNTAKEN_BYTES_BY_PAINTING / 2 && messages < UNTAKEN_MESSAGES_BY_PAINTING / 2 {
            continue;
        }
        (bytes, messages) = (0, 0);
        let (taken, until_taken) = crossbeam_channel::bounded(0);
        let previous = marker.replace(until_taken);
        if painting
            .send(Ok(PaintMessage::TakenByPainting(taken)))
            .is_err()
        {
            break;
        }
        waker.wake();
        // Nothing is sent into it: this returns when the sender is dropped.
        if let Some(previous) = previous {
            let _ = previous.recv();
        }
    }
}

/// What of the message at the head of the queue goes to painting, if anything.
fn pass_on(
    record: &ProcessRecord,
    message: PaintMessage,
    held: &Receiver<HeldDescriptors>,
    waiting: &AtomicUsize,
    unreadable: &mut bool,
) -> Option<PaintMessage> {
    let counted = carries_channels(&message);
    // Its receivers are gone when `with_its_data` returns, and then their count is too.
    let descriptors =
        matches!(message, PaintMessage::SendDisplayList { .. }).then(|| held.try_recv());
    let message = with_its_data(record, message, unreadable);
    drop(descriptors);
    if counted {
        waiting.fetch_sub(1, Ordering::Relaxed);
    }
    let message = message?;
    // What waited in the queue is dropped once the process is to be ended (#1334), also if
    // the decision fell while its data was read, or because of it.
    // What the rule has taken off the record still goes (as `gives_back` in `gate.rs`).
    if record.broke_the_rules() {
        only_what_is_given_back(message)
    } else {
        Some(message)
    }
}

fn data_length(message: &PaintMessage) -> usize {
    match message {
        PaintMessage::DisplayListReceived {
            display_list_info,
            display_list_data,
            ..
        } => {
            information_in_memory(display_list_info) +
                display_list_data.items_data.len() +
                display_list_data.spatial_tree.len()
        },
        _ => 0,
    }
}

/// The bytes of memory that the information of a display list holds: the process sends it, and
/// painting is given it.
fn information_in_memory(information: &PaintDisplayListInfo) -> usize {
    let nodes = &information.scroll_tree.nodes;
    let children: usize = nodes
        .iter()
        .map(|node| node.children.capacity() * size_of::<ScrollTreeNodeId>())
        .sum();
    size_of::<PaintDisplayListInfo>() +
        nodes.capacity() * size_of::<ScrollTreeNode>() +
        children +
        information.iframes.capacity() * size_of::<(PipelineId, (ScrollTreeNodeId, LayoutRect))>() +
        information.container_timing_candidates.capacity() * size_of::<ContainerTimingID>() +
        information.depth.embedded.capacity() * size_of::<(PipelineId, Nesting)>()
}

/// What of `message` gives something back: the deletion of fonts and of images, which the rule
/// has taken off the record. Nothing that adds or changes goes with it: what it changes may have
/// been dropped, and WebRender panics at an update of an image that it does not have.
fn only_what_is_given_back(message: PaintMessage) -> Option<PaintMessage> {
    match message {
        PaintMessage::RemoveFonts(..) => Some(message),
        PaintMessage::UpdateImages(painter, mut updates) => {
            updates.retain(|update| matches!(update, ImageUpdate::DeleteImage(_)));
            updates.shrink_to_fit();
            (!updates.is_empty()).then_some(PaintMessage::UpdateImages(painter, updates))
        },
        _ => None,
    }
}

/// The same message with what it announces read, if it announces anything. `None`, with a
/// refusal, if that does not arrive, or if it is for a page that is not the process's or embeds one
/// that it may not. `None` with no refusal if the page that it is for is gone.
fn with_its_data(
    record: &ProcessRecord,
    message: PaintMessage,
    unreadable: &mut bool,
) -> Option<PaintMessage> {
    let PaintMessage::SendDisplayList {
        webview_id,
        display_list_descriptor,
        display_list_info_receiver,
        display_list_data_receiver,
    } = message
    else {
        return Some(message);
    };
    let lost = |part: &str, error: TryReceiveError| {
        let reason = match error {
            TryReceiveError::Empty => format!(
                "the {part} of its display list did not arrive in {DISPLAY_LIST_WAIT:?}; the list is dropped"
            ),
            TryReceiveError::ReceiveError(error) => {
                format!("the {part} of its display list could not be read: {error:?}")
            },
        };
        record.refuse_asked(CHANNEL, "SendDisplayList", reason);
    };
    let display_list_info = display_list_info_receiver
        .try_recv_timeout(DISPLAY_LIST_WAIT)
        .map_err(|error| lost("information", error))
        .ok()?;
    // Painting draws the list at the pipeline that the information names (F19 (a)).
    let named = display_list_info.pipeline_id;
    if let Err(refused) = numbered_pipeline(record, "SendDisplayList", webview_id, named.0, named.1)
    {
        record.turn_away(CHANNEL, &refused);
        display_list_data_receiver.discard_within(DISPLAY_LIST_WAIT);
        return None;
    }
    let display_list_data = display_list_data_receiver
        .try_recv_timeout(DISPLAY_LIST_WAIT)
        .map_err(|error| lost("data", error))
        .ok()?;
    let checked = display_list::information(&display_list_info)
        .map_err(|what| not_whole("the information of its display list", what))
        .and_then(|()| {
            read_list(
                record,
                named,
                display_list_data,
                display_list_descriptor,
                unreadable,
            )
        })
        .and_then(|list| {
            may_embed(record, &display_list_info, &list.depth)
                .map(|may| may.then_some(list))
                .map_err(|reason| Refused::new("SendDisplayList", reason))
        });
    let list = match checked {
        Ok(list) => list?,
        Err(refused) => {
            record.turn_away(CHANNEL, &refused);
            return None;
        },
    };
    // The list goes on without them: one refusal for the list, however many there are.
    if list.texts_left_out > 0 {
        record.refuse(
            CHANNEL,
            "SendDisplayList",
            format!(
                "its display list draws {} pieces of text with a font instance that it was not \
                 given; they are left out",
                list.texts_left_out
            ),
        );
    }
    let display_list_data = list.data;
    let display_list_depth = list.depth;
    // Asked last: the page may have been left while its list was on its way (check 44).
    match record.shown_numbered_page(named.0, named.1, webview_id) {
        Shown::Now => {},
        Shown::Lately | Shown::MadeOutOfTab => return None,
        Shown::No => {
            let refused = not_shown("SendDisplayList");
            record.refuse(CHANNEL, refused.message, refused.reason);
            return None;
        },
    }
    Some(PaintMessage::DisplayListReceived {
        webview_id,
        display_list_descriptor,
        display_list_info: Box::new(display_list_info),
        display_list_data,
        display_list_depth,
    })
}

/// The refusal of a display list for `what` is wrong with a `part` of it. A page's script can nest
/// as deeply as it likes, so a list that is too deep is not one that ends the process (check 50).
/// Nor is one whose scene is too large, although layout keeps to that bound.
fn not_whole(part: &str, what: &'static str) -> Refused {
    Refused::new("SendDisplayList", format!("{part} {what}")).asked_by_a_page_if(matches!(
        what,
        display_list::TOO_DEEP | display_list::TOO_LARGE
    ))
}

/// What [`read_list`] found in a display list.
struct ReadList {
    /// How deep it goes, and the pages that its items embed. WebRender takes them from the items
    /// and from nowhere else.
    depth: DisplayListDepth,
    /// The data to pass on.
    data: SerializableDisplayListPayload,
    /// How many text items were taken out of it.
    texts_left_out: usize,
}

/// Read a display list for `page`. One that is not as layout makes it is refused
/// ([`crate::display_list`]), or that names an image that the process was not given (#1421).
/// **Check 18, the text**: an item that draws text with a font instance
/// that the process was not given is taken out of the data (#1238). The key of no font, which a
/// refused request is answered with, may stay: it draws nothing.
///
/// Layout never sends a list that cannot be read: once a process has sent one (`unreadable`), no
/// other is read.
fn read_list(
    record: &ProcessRecord,
    page: WebRenderPipelineId,
    data: SerializableDisplayListPayload,
    descriptor: BuiltDisplayListDescriptor,
    unreadable: &mut bool,
) -> Result<ReadList, Refused> {
    if *unreadable {
        return Err(Refused::new(
            "SendDisplayList",
            "it has sent a display list before that cannot be read".to_owned(),
        ));
    }
    let mut list = BuiltDisplayList::from_data(
        DisplayListPayload {
            items_data: data.items_data,
            spatial_tree: data.spatial_tree,
        },
        descriptor,
    );
    let mut items_read = 0;
    // Where in the data the text items are that are to be taken out, in their order.
    let mut left_out = Vec::new();
    let start_of_data = list.items_data().as_ptr() as usize;
    // Also an image that the process has deleted: a list can be on its way when it does.
    let has_image = |key| record.knows_image_key(key);
    let mut depth = read_whole(&list, page, &has_image, unreadable, |item| {
        items_read += 1;
        if let DisplayItem::Text(text) = item.item() &&
            text.font_key.1 != UNUSED_KEY_NUMBER &&
            !record.may_draw_with(&text.font_key)
        {
            // In the data: the item, the length of its glyphs in bytes, the glyphs.
            let glyphs = item.glyphs();
            let glyphs = glyphs.bytes();
            let start_of_glyphs = glyphs.as_ptr() as usize - start_of_data;
            let start = start_of_glyphs - size_of::<usize>() - written_length(item.item());
            left_out.push(start..start_of_glyphs + glyphs.len());
        }
    })?;
    if !left_out.is_empty() {
        let (mut payload, _) = list.into_data();
        payload.items_data = without(&payload.items_data, &left_out);
        list = BuiltDisplayList::from_data(payload, descriptor);
        // The gate reads the list again as painting will read it, and by every rule: an array that
        // stood before a text belongs to the item after it now.
        let mut items_left = 0;
        depth = read_whole(&list, page, &has_image, unreadable, |_| items_left += 1)?;
        if items_left != items_read - left_out.len() {
            *unreadable = true;
            return Err(not_whole("its display list", "cannot be read"));
        }
    }
    let (payload, _) = list.into_data();
    Ok(ReadList {
        depth,
        data: SerializableDisplayListPayload {
            items_data: payload.items_data,
            spatial_tree: payload.spatial_tree,
        },
        texts_left_out: left_out.len(),
    })
}

/// [`display_list::read`], which has no way to answer with an error where the bytes make no list,
/// so a panic of it is caught.
fn read_whole(
    list: &BuiltDisplayList,
    page: WebRenderPipelineId,
    has_image: &dyn Fn(ImageKey) -> bool,
    unreadable: &mut bool,
    each: impl FnMut(&DisplayItemRef<'_, '_>),
) -> Result<DisplayListDepth, Refused> {
    catch_unwind(AssertUnwindSafe(|| {
        display_list::read(list, page, has_image, each)
    }))
    .map_err(|_| {
        *unreadable = true;
        not_whole("its display list", "cannot be read")
    })?
    .map_err(|what| not_whole("its display list", what))
}

/// How many bytes `item` takes in the data of a display list: WebRender does not say where an
/// item starts, so it is written once more and measured. Only for an item that is taken out.
fn written_length(item: &DisplayItem) -> usize {
    let length = |item: Option<&DisplayItem>| {
        let mut builder = DisplayListBuilder::new(WebRenderPipelineId::dummy());
        builder.begin();
        if let Some(item) = item {
            builder.push_item(item);
        }
        builder.end().1.items_data().len()
    };
    length(Some(item)) - length(None)
}

/// `data` without the parts `left_out`, which are in their order and do not overlap.
fn without(data: &[u8], left_out: &[Range<usize>]) -> Vec<u8> {
    let mut kept = Vec::with_capacity(data.len());
    let mut from = 0;
    for part in left_out {
        kept.extend_from_slice(&data[from..part.start]);
        from = part.end;
    }
    kept.extend_from_slice(&data[from..]);
    kept
}

/// **Check 18, the embedded pages.** Whether a display list may embed the pages that its items
/// embed: each once, each named in the information too (painting reads them there), and each in a
/// frame of the page that the list is for. `Ok(false)` if the list came too late to matter.
fn may_embed(
    record: &ProcessRecord,
    info: &PaintDisplayListInfo,
    depth: &DisplayListDepth,
) -> Result<bool, String> {
    let page = (info.pipeline_id.0, info.pipeline_id.1);
    let embedded: Vec<_> = depth
        .embedded
        .iter()
        .map(|(named, _)| (named.0, named.1))
        .collect();
    let mut once = HashSet::new();
    for named in &embedded {
        let (namespace, index) = *named;
        if *named == page {
            return Err(format!(
                "the display list of the page {namespace}:{index} embeds itself"
            ));
        }
        if !once.insert(*named) {
            return Err(format!(
                "its display list embeds the page {namespace}:{index} twice"
            ));
        }
    }
    if info.iframes.len() != once.len() ||
        !info
            .iframes
            .keys()
            .all(|named| once.contains(&(named.0, named.1)))
    {
        return Err(
            "the information of its display list names other embedded pages than the list"
                .to_owned(),
        );
    }
    if embedded.is_empty() {
        return Ok(true);
    }
    match record.may_embed(page, &embedded, DISPLAY_LIST_WAIT) {
        Embedding::Allowed => Ok(true),
        Embedding::Late => Ok(false),
        Embedding::Refused(namespace, index) => Err(format!(
            "the display list of the page {}:{} embeds {namespace}:{index}, which is in no frame of that page",
            page.0, page.1
        )),
    }
}

/// Check `message` and pass it on, or refuse it and record the refusal. What a page draws that has
/// just been left is dropped and not counted (check 44): when the page is shown again it draws
/// itself anew. One `GenerateFrame` is for all windows in which a script thread drew something, so
/// a window whose page was just left is taken out of it, and the others get their frame. What has
/// someone waiting for an answer (a blocking request for an image key) has its reply channel
/// dropped with the message, and gets an error, as it does when painting is gone.
///
/// A request for an image key is passed on with a reply of its own: the key that painting answers
/// with is recorded as the process's before the process has it (check 33: a canvas may be given
/// only a key that the process was given).
///
/// An update of an image that the process has deleted was on its way: it is taken out of its
/// message, and is no refusal. So is a deleted image that painting is asked to wait for.
pub fn rule(record: &Arc<ProcessRecord>, message: PaintMessage) -> Option<PaintMessage> {
    rule_with_room(record, message, false)
}

/// [`rule`], knowing whether too much of the process's waits for painting already (#719).
fn rule_with_room(
    record: &Arc<ProcessRecord>,
    mut message: PaintMessage,
    full: bool,
) -> Option<PaintMessage> {
    // An instance of a font that was lost is left out, and is no refusal (#744).
    if let PaintMessage::AddFontInstance(_, _, font, ..) = &message {
        let fonts = record.fonts();
        if fonts.lost.contains(font) && !fonts.fonts.contains(font) {
            return None;
        }
    }
    if let Err(refused) = check(record, &message) {
        record.turn_away(CHANNEL, &refused);
        return None;
    }
    let is_shown = match &mut message {
        PaintMessage::GenerateFrame(painters) => {
            painters.retain(|named| record.shown_in_painter(*named) == Shown::Now);
            !painters.is_empty()
        },
        message => shown(record, message).is_none_or(|shown| shown == Shown::Now),
    };
    if !is_shown {
        return None;
    }
    // Before anything is noted of the message: what is dropped here has not happened.
    if full && is_awaited(&message) && record.painting_waits.has_room_beyond() {
        trim_awaited(&mut message);
    } else if full {
        match &message {
            PaintMessage::UpdateImages(_, updates) => record.lose_images(updates),
            PaintMessage::AddFont(_, key, ..) => {
                record.fonts().lost.insert(*key);
            },
            _ => {},
        }
        record.refuse_asked(
            CHANNEL,
            variant_name(&message),
            "too much of what it sent waits for painting already".to_owned(),
        );
        // What gives something back still goes, or painting would keep it for ever. Nothing
        // empty does: the process could send that without end.
        message = only_what_is_given_back(message)?;
    }
    // Before anything is noted of the message: one that is refused here has not happened. Only
    // that what it would have added is lost, because the process goes on naming it.
    if let Err(reason) = hold_memory(record, &mut message) {
        match &message {
            PaintMessage::UpdateImages(_, updates) => record.lose_images(updates),
            PaintMessage::AddFont(_, key, ..) => {
                record.fonts().lost.insert(*key);
            },
            _ => {},
        }
        record.refuse_asked(CHANNEL, variant_name(&message), reason);
        return None;
    }
    match message {
        PaintMessage::GenerateImageKey(view, reply) => {
            // The router read the message, so nothing has counted the sender that it carries,
            // which is held until the answer is there (#532). `interpose` counts its own channel.
            let held = match record.answers().hold_descriptors(1) {
                Ok(held) => held,
                Err(reason) => {
                    record.refuse_asked(CHANNEL, "GenerateImageKey", reason);
                    return None;
                },
            };
            match interpose(
                record,
                "GenerateImageKey",
                reply,
                move |record, key: ImageKey| {
                    let _held = held;
                    record.hold_image_keys([key]);
                    Some(key)
                },
            ) {
                Ok(reply) => Some(PaintMessage::GenerateImageKey(view, reply)),
                Err(refused) => {
                    record.turn_away(CHANNEL, &refused);
                    None
                },
            }
        },
        PaintMessage::UpdateImages(painter, mut updates) => {
            // Looked at once more, because another of the process's gates may have used a key up
            // since the check.
            match record.update_images(painter, &updates) {
                Ok(passes) => {
                    let mut passes = passes.into_iter();
                    updates.retain(|_| passes.next().unwrap_or(false));
                    updates.shrink_to_fit();
                    record.note_passed(CHANNEL);
                    if full && updates.is_empty() {
                        return None;
                    }
                    Some(PaintMessage::UpdateImages(painter, updates))
                },
                Err(refused) => {
                    record.refuse(CHANNEL, refused.message, refused.reason);
                    None
                },
            }
        },
        PaintMessage::DelayNewFrameForCanvas(view, pipeline, epoch, keys) => {
            match record.images_to_wait_for(PainterId::from(view), &keys) {
                // Also with no key left: the page waits to hear that painting has them all.
                Ok(keys) => {
                    record.note_passed(CHANNEL);
                    Some(PaintMessage::DelayNewFrameForCanvas(
                        view, pipeline, epoch, keys,
                    ))
                },
                Err(refused) => {
                    record.refuse(CHANNEL, refused.message, refused.reason);
                    None
                },
            }
        },
        PaintMessage::RemoveFonts(painter, mut keys, mut instances) => {
            let named = keys.len() + instances.len();
            {
                let mut held = record.fonts();
                keys.retain(|key| held.fonts.remove(key));
                instances.retain(|instance| held.instances.remove(instance));
                keys.shrink_to_fit();
                instances.shrink_to_fit();
                for key in &keys {
                    held.given_fonts.remove(key);
                }
                for instance in &instances {
                    held.given_instances.remove(instance);
                }
            }
            let others = named - keys.len() - instances.len();
            if others > 0 {
                // Not one that ends the process: the engine also names the keys of instances that
                // were refused for a limit (check 50).
                record.refuse_asked(
                    CHANNEL,
                    "RemoveFonts",
                    format!("it named {others} fonts or instances that it has not added"),
                );
            }
            record.note_passed(CHANNEL);
            if full && keys.is_empty() && instances.is_empty() {
                return None;
            }
            Some(PaintMessage::RemoveFonts(painter, keys, instances))
        },
        message => {
            match &message {
                PaintMessage::AddFont(_, key, ..) => {
                    record.fonts().fonts.insert(*key);
                },
                PaintMessage::AddFontInstance(_, instance, ..) => {
                    record.fonts().instances.insert(*instance);
                },
                _ => {},
            }
            record.note_passed(CHANNEL);
            Some(message)
        },
    }
}
