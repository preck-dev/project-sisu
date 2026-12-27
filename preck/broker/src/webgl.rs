// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a content process may say to the WebGL thread (check 34, F6 of
//! `docs/design/process-broker.md`).
//!
//! WebGL runs in **a thread of the first process** that owns every GL context: a page's script sends
//! `WebGLMsg`s, among them `WebGLCommand`, which is 228 commands, and each message that is for one
//! context names it by a number (`WebGLContextId`, a counter that the thread makes). The sender
//! was the same one for every process, and the thread believed the number. A content process that
//! had been taken over could:
//!
//! * **use another page's context**: draw into it, read its pixels back, resize it, remove it;
//! * **end the thread for every page**: it looks a context up with `expect("Should be called with a
//!   valid WebGLContextId")`, so a number that was never made panics it, and so does an unreadable
//!   message (`while let Ok(Ok(msg))` ended the loop);
//! * **end the WebGL thread** with `Exit`, **make it let go of a window's resources**
//!   (`ClearPainterResources`) or **free a context that WebRender is still drawing**
//!   (`FinishedRenderingToContext`): these are the first process's own;
//! * **make contexts for a window that is not its own**, and as many, and as large, as it liked:
//!   each is a GL context and a drawing buffer of the first process's GPU memory;
//! * **name any image key**, of any window's painter (`SetImageKey`);
//! * **use another page's WebXR layer manager and its contexts** (`WebXRCommand`), and **stop the
//!   thread for every page** by asking for a manager that nobody makes: only the WebXR threads of
//!   the first process send these;
//! * **stop the thread for every page** with a `ClientWaitSync` that has no end.
//!
//! Now the process's sender is a gate of its own, and a context is the process's only if the
//! WebGL thread made it in answer to the process's own request ([`interpose_context`]). What a
//! `WebGLCommand` does inside a context that the process holds is not checked (F34). Every rule
//! has no wildcard arm.

use std::sync::Arc;

use servo_base::generic_channel::GenericSender;
use servo_base::id::WebViewId;
use servo_canvas_traits::webgl::{
    MAX_CLIENT_WAIT_TIMEOUT_WEBGL, WebGLChan, WebGLCommand, WebGLContextId,
    WebGLCreateContextResult, WebGLMsg, WebGLMsgSender, WebGLPipeline, WebXRCommand,
    clear_buffer_has_its_values, is_webgl_buffer_target, is_webgl_sampler_parameter,
    tex_storage_is_sound, tex_upload_data_len,
};
use webxr_api::Error as WebXRError;

use crate::Refused;
use crate::canvas::{image_key_held, image_key_refused};
use crate::gate::{failed, gate_direct_inner};
use crate::gpu::{MOST_WEBGL_AREA, MOST_WEBGL_PIXELS, interpose};
use crate::images::ForCanvas;
use crate::record::ProcessRecord;

pub const CHANNEL: &str = "webgl";

/// **Check 34, what is not a content process's to send.**
fn first_process_only(message: &'static str) -> Result<(), Refused> {
    Err(Refused::new(
        message,
        "only the first process sends this message".to_owned(),
    ))
}

fn context_held(
    record: &ProcessRecord,
    message: &'static str,
    context: WebGLContextId,
) -> Result<(), Refused> {
    if record.holds_context(context.0) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it named the WebGL context {}, which the first process did not make for it",
            context.0
        ),
    ))
}

fn webview_held(
    record: &ProcessRecord,
    message: &'static str,
    webview: WebViewId,
) -> Result<(), Refused> {
    if record.holds_webview(webview) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!("it named {webview}, a window that it holds no page of"),
    )
    // A service worker draws for the window of the page that registered it (check 50).
    .asked_by_a_page_if(record.service_worker_outlived_window(webview)))
}

/// The pixels of a drawing buffer of `width` by `height`, within what a process may ask for.
fn pixels_of(message: &'static str, width: u32, height: u32) -> Result<u64, Refused> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MOST_WEBGL_AREA {
        return Err(Refused::asked_by_a_page(
            message,
            format!(
                "it named a drawing buffer of {width} by {height} pixels, and a context may hold \
                 at most {MOST_WEBGL_AREA} pixels"
            ),
        ));
    }
    Ok(pixels)
}

/// Whether the process may resize the context `id` to `pixels` without its contexts holding more
/// than they may, as the record has them.
fn resize_allowed(record: &ProcessRecord, id: WebGLContextId, pixels: u64) -> Result<(), Refused> {
    let before = record.context_pixels_of(id.0).unwrap_or(0);
    let others = record.context_pixels_held().saturating_sub(before);
    if others.saturating_add(pixels) > MOST_WEBGL_PIXELS {
        return Err(Refused::asked_by_a_page(
            "ResizeContext",
            format!("its WebGL contexts would hold more than {MOST_WEBGL_PIXELS} pixels"),
        ));
    }
    Ok(())
}

/// What the rule would do with `message`, with nothing changed: [`rule`] is what passes it on.
pub fn check(record: &ProcessRecord, message: &WebGLMsg) -> Result<(), Refused> {
    match message {
        WebGLMsg::CreateContext(webview, _, size, _, _) => {
            webview_held(record, "CreateContext", *webview)?;
            let pixels = pixels_of("CreateContext", size.width, size.height)?;
            record.may_have_context(pixels).map_err(|reason| {
                Refused::asked_by_a_page(
                    "CreateContext",
                    format!("it asked for a context, and {reason}"),
                )
            })
        },
        WebGLMsg::SetImageKey(context, key) => {
            context_held(record, "SetImageKey", *context)?;
            image_key_held(record, "SetImageKey", *key)
        },
        WebGLMsg::ResizeContext(context, size, ..) => {
            context_held(record, "ResizeContext", *context)?;
            let pixels = pixels_of("ResizeContext", size.width, size.height)?;
            resize_allowed(record, *context, pixels)
        },
        WebGLMsg::RemoveContext(context) => context_held(record, "RemoveContext", *context),
        // The thread restores it at the size that the record has, also after a resize while it
        // was lost. Whether it is lost, only the thread knows.
        WebGLMsg::RestoreContext(context, _) => context_held(record, "RestoreContext", *context),
        WebGLMsg::WebGLCommand(context, command, _) => {
            context_held(record, "WebGLCommand", *context)?;
            check_command(command)
        },
        // The device of a WebXR session is in the first process, and what sends these with it
        // (`WebXRBridgeGrandManager`, which has the thread's own sender). `CreateLayerManager`
        // needs a factory that only the first process makes, and would take another session's.
        WebGLMsg::WebXRCommand(command) => first_process_only(webxr_name(command)),
        WebGLMsg::SwapBuffers(contexts, ..) => {
            for context in contexts {
                context_held(record, "SwapBuffers", *context)?;
            }
            Ok(())
        },
        WebGLMsg::FinishedRenderingToContext(_) => first_process_only("FinishedRenderingToContext"),
        WebGLMsg::ClearPainterResources(..) => first_process_only("ClearPainterResources"),
        WebGLMsg::Exit => first_process_only("Exit"),
    }
}

/// The names of `PixelStorei` that the script sends to the thread: the pack state. The unpack names
/// are not the script's to send to the thread: it lays out what it uploads itself, and
/// `UNPACK_ROW_LENGTH`, `UNPACK_IMAGE_HEIGHT` and the skips make GL read more than the data of an
/// upload holds.
const PACK_ALIGNMENT: u32 = 0x0D05;
const PACK_ROW_LENGTH: u32 = 0x0D02;
const PACK_SKIP_ROWS: u32 = 0x0D03;
const PACK_SKIP_PIXELS: u32 = 0x0D04;

/// **Check 34, what a command does with the first process's memory.** A command for a context
/// that the process holds is passed on, except a `ClientWaitSync` that would hold the thread for
/// longer than the page is told that it may (F39 (h)), and the kinds that make GL in the first
/// process read memory that the process sizes (F34 covers the rest): `PixelStorei` for any name but the
/// four pack names, and an upload (`TexImage2D`, `TexImage3D`, `TexSubImage2D`) whose data is
/// shorter than what it names: GL reads as many bytes as the size, depth, format, type and
/// alignment call for, however long the data is.
///
/// Refused as well (#910) is what says too little or the wrong thing about memory by itself: a
/// `ClearBuffer…` with fewer values than GL reads, a `GetSamplerParameter…` of a parameter that
/// WebGL does not have, a `BindBuffer` to a target that WebGL does not have, and a `TexStorage…`
/// of sizes or levels that no texture has. What depends on the state of the context (which
/// buffer is bound, and how long it is) only the WebGL thread can check, and does.
///
/// A wildcard arm is right here: 228 commands, and what these do inside a context that the
/// process holds is for F34. Which of them hand the driver an address, an offset or a length,
/// and what checks each, is listed in
/// `docs/design/process-broker/910-what-a-webgl-command-needs.md`.
fn check_command(command: &WebGLCommand) -> Result<(), Refused> {
    match command {
        WebGLCommand::ClientWaitSync(_, _, timeout, _) => {
            if u128::from(*timeout) <= MAX_CLIENT_WAIT_TIMEOUT_WEBGL.as_nanos() {
                return Ok(());
            }
            Err(Refused::new(
                "ClientWaitSync",
                format!(
                    "it asked for a wait of {timeout} ns, and the longest is \
                     {MAX_CLIENT_WAIT_TIMEOUT_WEBGL:?}"
                ),
            ))
        },
        WebGLCommand::PixelStorei(name, _) => {
            if matches!(
                *name,
                PACK_ALIGNMENT | PACK_ROW_LENGTH | PACK_SKIP_ROWS | PACK_SKIP_PIXELS
            ) {
                return Ok(());
            }
            Err(Refused::new(
                "PixelStorei",
                format!(
                    "it set {name:#x}, and only the pack state is the script's to send (the \
                     unpack state makes GL read more than an upload holds)"
                ),
            ))
        },
        WebGLCommand::TexImage2D {
            format,
            size,
            effective_data_type,
            unpacking_alignment,
            pixel_format,
            data,
            ..
        } => upload_held(
            "TexImage2D",
            tex_upload_data_len(
                *format,
                *effective_data_type,
                size.width,
                size.height,
                1,
                *unpacking_alignment,
                *pixel_format,
            ),
            (size.width, size.height, 1),
            data.len(),
        ),
        WebGLCommand::TexSubImage2D {
            format,
            size,
            effective_data_type,
            unpacking_alignment,
            pixel_format,
            data,
            ..
        } => upload_held(
            "TexSubImage2D",
            tex_upload_data_len(
                *format,
                *effective_data_type,
                size.width,
                size.height,
                1,
                *unpacking_alignment,
                *pixel_format,
            ),
            (size.width, size.height, 1),
            data.len(),
        ),
        WebGLCommand::TexImage3D {
            format,
            size,
            depth,
            effective_data_type,
            unpacking_alignment,
            pixel_format,
            data,
            ..
        } => upload_held(
            "TexImage3D",
            tex_upload_data_len(
                *format,
                *effective_data_type,
                size.width,
                size.height,
                *depth,
                *unpacking_alignment,
                *pixel_format,
            ),
            (size.width, size.height, *depth),
            data.len(),
        ),
        WebGLCommand::BindBuffer(target, _) => {
            if is_webgl_buffer_target(*target) {
                return Ok(());
            }
            Err(Refused::new(
                "BindBuffer",
                format!("it named the target {target:#x}, which WebGL does not have"),
            ))
        },
        WebGLCommand::ClearBufferfv(buffer, _, values) => {
            clear_buffer_held("ClearBufferfv", *buffer, values.len())
        },
        WebGLCommand::ClearBufferiv(buffer, _, values) => {
            clear_buffer_held("ClearBufferiv", *buffer, values.len())
        },
        WebGLCommand::ClearBufferuiv(buffer, _, values) => {
            clear_buffer_held("ClearBufferuiv", *buffer, values.len())
        },
        WebGLCommand::GetSamplerParameterInt(_, name, _) => {
            sampler_parameter("GetSamplerParameterInt", *name)
        },
        WebGLCommand::GetSamplerParameterFloat(_, name, _) => {
            sampler_parameter("GetSamplerParameterFloat", *name)
        },
        WebGLCommand::TexStorage2D(target, levels, _, width, height) => {
            tex_storage("TexStorage2D", 2, *target, *levels, (*width, *height, 1))
        },
        WebGLCommand::TexStorage3D(target, levels, _, width, height, depth) => tex_storage(
            "TexStorage3D",
            3,
            *target,
            *levels,
            (*width, *height, *depth),
        ),
        _ => Ok(()),
    }
}

fn clear_buffer_held(message: &'static str, buffer: u32, held: usize) -> Result<(), Refused> {
    if clear_buffer_has_its_values(buffer, held) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it sent {held} values for the buffer {buffer:#x}, and GL reads more or takes none"
        ),
    ))
}

fn sampler_parameter(message: &'static str, name: u32) -> Result<(), Refused> {
    if is_webgl_sampler_parameter(name) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!("it asked for the parameter {name:#x}, which a sampler of WebGL does not have"),
    ))
}

fn tex_storage(
    message: &'static str,
    dimensions: u8,
    target: u32,
    levels: u32,
    (width, height, depth): (u32, u32, u32),
) -> Result<(), Refused> {
    if tex_storage_is_sound(dimensions, target, levels, width, height, depth) {
        return Ok(());
    }
    Err(Refused::new(
        message,
        format!(
            "it named a texture of {width} by {height} by {depth} texels with {levels} levels for \
             the target {target:#x}, and there is none"
        ),
    ))
}

/// An upload of `(width, height, depth)` texels, for which GL reads `named` bytes (`None`: it would
/// not take the upload, because of its type, its alignment or its pixel format), is passed on only
/// if its `held` bytes of data are as many.
fn upload_held(
    message: &'static str,
    named: Option<u64>,
    (width, height, depth): (u32, u32, u32),
    held: usize,
) -> Result<(), Refused> {
    let Some(named) = named else {
        return Err(Refused::new(
            message,
            "it named an upload that GL would not take: a type, an alignment or a pixel format \
             that it has no conversion for"
                .to_owned(),
        ));
    };
    if named > held as u64 {
        return Err(Refused::new(
            message,
            format!(
                "its data holds {held} bytes, and an upload of {width} by {height} by {depth} \
                 texels of this format and type names {named}"
            ),
        ));
    }
    Ok(())
}

/// The name of a WebXR command, for the log.
fn webxr_name(command: &WebXRCommand) -> &'static str {
    match command {
        WebXRCommand::CreateLayerManager(..) => "CreateLayerManager",
        WebXRCommand::DestroyLayerManager(..) => "DestroyLayerManager",
        WebXRCommand::CreateLayer(..) => "CreateLayer",
        WebXRCommand::DestroyLayer(..) => "DestroyLayer",
        WebXRCommand::BeginFrame(..) => "BeginFrame",
        WebXRCommand::EndFrame(..) => "EndFrame",
    }
}

/// What a refused message that waits for an answer is answered with, so that the page goes on
/// where it can. A command's own reply senders are the process's (F9): they are dropped with the
/// message.
fn answer_refusal(message: WebGLMsg) {
    match message {
        WebGLMsg::CreateContext(.., reply) => {
            let _ = reply.send(Err("refused by the broker".to_owned()));
        },
        WebGLMsg::ResizeContext(_, _, reply, size_returner) => {
            let _ = reply.send(Err("refused by the broker".to_owned()));
            let _ = size_returner.send(euclid::default::Size2D::new(0, 0));
        },
        WebGLMsg::RestoreContext(_, reply) => {
            let _ = reply.send(Err("refused by the broker".to_owned()));
        },
        WebGLMsg::WebXRCommand(WebXRCommand::CreateLayerManager(reply)) => {
            let _ = reply.send(Err(WebXRError::CommunicationError));
        },
        WebGLMsg::WebXRCommand(WebXRCommand::CreateLayer(.., reply)) => {
            let _ = reply.send(Err(WebXRError::CommunicationError));
        },
        WebGLMsg::WebXRCommand(WebXRCommand::BeginFrame(.., reply)) => {
            let _ = reply.send(Err(WebXRError::CommunicationError));
        },
        WebGLMsg::WebXRCommand(WebXRCommand::EndFrame(.., reply)) => {
            let _ = reply.send(Err(WebXRError::CommunicationError));
        },
        // Nothing waits for these, or what waits is the process's own sender in a command.
        WebGLMsg::SetImageKey(..) |
        WebGLMsg::RemoveContext(_) |
        WebGLMsg::WebGLCommand(..) |
        WebGLMsg::WebXRCommand(WebXRCommand::DestroyLayerManager(_)) |
        WebGLMsg::WebXRCommand(WebXRCommand::DestroyLayer(..)) |
        WebGLMsg::SwapBuffers(..) |
        WebGLMsg::FinishedRenderingToContext(_) |
        WebGLMsg::ClearPainterResources(..) |
        WebGLMsg::Exit => {},
    }
}

/// Make the answer to a request for a context go through the first process once more: the
/// context's number is then the process's, and the sender in the answer is the process's gate and
/// not the WebGL thread's own.
fn interpose_context(
    record: &Arc<ProcessRecord>,
    reply: GenericSender<Result<WebGLCreateContextResult, String>>,
) -> Result<GenericSender<Result<WebGLCreateContextResult, String>>, Refused> {
    interpose(record, "CreateContext", reply, move |record, answer| {
        let mut result = match answer {
            Ok(result) => result,
            error => return Some(error),
        };
        let id = result.sender.context_id();
        let pixels = u64::from(result.size.width) * u64::from(result.size.height);
        // A context that the process may not have (it is gone, or has more than it may by now) is
        // removed at once.
        match record.webgl_gate() {
            Some(gate) if record.grant_context(id.0, pixels) => {
                result.sender = WebGLMsgSender::new(id, WebGLChan(gate));
                Some(Ok(result))
            },
            _ => {
                let _ = result.sender.send_remove();
                Some(Err("refused by the broker".to_owned()))
            },
        }
    })
}

/// **Check 34, the rule of the gate**: the message goes on if [`check`] allows it; what is
/// answered by the WebGL thread (a context) is made the process's own. A refusal
/// is kept on the record and a message that waits for an answer gets one.
pub fn rule(record: &Arc<ProcessRecord>, message: WebGLMsg) -> Option<WebGLMsg> {
    // A swap of buffers names the contexts of a page; the contexts that it holds are swapped and
    // the others are refused. The page's script keeps the list, and a context that it removed
    // may still be on it for a moment.
    let message = match message {
        WebGLMsg::SwapBuffers(contexts, epoch, time) => {
            let (held, refused): (Vec<_>, Vec<_>) = contexts
                .into_iter()
                .partition(|context| record.holds_context(context.0));
            for context in refused {
                let refused = context_held(record, "SwapBuffers", context)
                    .expect_err("a context that is not held is refused");
                record.refuse(CHANNEL, refused.message, refused.reason);
            }
            return Some(WebGLMsg::SwapBuffers(held, epoch, time));
        },
        message => message,
    };
    match check(record, &message) {
        Ok(()) => {},
        Err(refused) => {
            record.turn_away(CHANNEL, &refused);
            answer_refusal(message);
            return None;
        },
    }
    let passed = match message {
        WebGLMsg::CreateContext(webview, version, size, attributes, reply) => {
            // The page's `recv().unwrap()` must be answered, with an error.
            let spare = reply.clone();
            match interpose_context(record, reply) {
                Ok(reply) => WebGLMsg::CreateContext(webview, version, size, attributes, reply),
                Err(refused) => {
                    record.turn_away(CHANNEL, &refused);
                    let _ = spare.send(Err("refused by the broker".to_owned()));
                    return None;
                },
            }
        },
        WebGLMsg::SetImageKey(context, key) => {
            match record.give_key_to_context(context.0, key) {
                ForCanvas::Free => WebGLMsg::SetImageKey(context, key),
                // The process has ended, or its window is gone (check 33).
                ForCanvas::Late => return None,
                // Another of the process's gates has used it up since the check.
                ForCanvas::No => {
                    let refused = image_key_refused("SetImageKey", key);
                    record.refuse(CHANNEL, refused.message, refused.reason);
                    return None;
                },
            }
        },
        WebGLMsg::ResizeContext(context, size, reply, size_returner) => {
            let pixels = u64::from(size.width) * u64::from(size.height);
            let _ = record.resize_context(context.0, pixels);
            WebGLMsg::ResizeContext(context, size, reply, size_returner)
        },
        WebGLMsg::RemoveContext(context) => {
            record.release_context(context.0);
            WebGLMsg::RemoveContext(context)
        },
        message => message,
    };
    Some(passed)
}

/// The process's own channel to the WebGL thread. The gate is kept on the record, so that the
/// answer to a request for a context can hold it. When the process is gone, the contexts that it
/// still held are removed (the thread would keep them until it ends).
pub fn admit(record: &Arc<ProcessRecord>, target: &WebGLPipeline) -> WebGLPipeline {
    let gate = gate_direct_inner(
        record,
        CHANNEL,
        target.0.0.clone(),
        rule,
        |record, target| {
            for id in record.take_contexts() {
                let _ = target.send(WebGLMsg::RemoveContext(WebGLContextId(id)));
            }
        },
        || {},
        None,
        Some(Box::new(|record, message| check(record, message).is_ok())),
        None,
    )
    .unwrap_or_else(|why| failed(record, why));
    record.set_webgl_gate(gate.clone());
    WebGLPipeline(WebGLChan(gate))
}
