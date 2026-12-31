/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::borrow::ToOwned;
use std::{f32, thread};

use crossbeam_channel::{Sender, select, unbounded};
use euclid::default::{Rect, Size2D, Transform2D};
use log::warn;
use paint_api::CrossProcessPaintApi;
use pixels::Snapshot;
use profile_traits::mem::{
    ProcessReports, ProfilerChan, Report, ReportsChan, perform_memory_report,
};
use rustc_hash::FxHashMap;
use servo_base::generic_channel::GenericSender;
use servo_base::{Epoch, generic_channel};
use servo_canvas_traits::ConstellationCanvasMsg;
use servo_canvas_traits::canvas::*;
use webrender_api::ImageKey;

use crate::canvas_data::*;

/// How many messages wait for the thread at the most (the rest wait in the kernel's buffer of
/// the channel, which costs this process nothing; see `GenericReceiver::route_bounded`).
const MOST_QUEUED_CANVAS_MESSAGES: usize = 256;

pub struct CanvasPaintThread {
    canvases: FxHashMap<CanvasId, Canvas>,
    next_canvas_id: CanvasId,
    paint_api: CrossProcessPaintApi,
}

impl CanvasPaintThread {
    fn new(paint_api: CrossProcessPaintApi) -> CanvasPaintThread {
        CanvasPaintThread {
            canvases: FxHashMap::default(),
            next_canvas_id: CanvasId(0),
            paint_api,
        }
    }

    /// Creates a new `CanvasPaintThread` and returns an `IpcSender` to
    /// communicate with it. `None` if no channel to it can be made.
    pub fn start(
        paint_api: CrossProcessPaintApi,
        mem_profiler_chan: ProfilerChan,
    ) -> Option<(Sender<ConstellationCanvasMsg>, GenericSender<CanvasMsg>)> {
        let Some((ipc_sender, ipc_receiver)) = generic_channel::channel::<CanvasMsg>() else {
            warn!("No canvas: no channel to its thread could be made");
            return None;
        };
        // Read one message at a time and not through the IPC router, whose queue has no end: each
        // message that carries a sender (`GetImageData`) is a descriptor of this process while it
        // waits, and a content process could fill the queue of a thread that is slow or blocked
        // (docs/design/process-broker.md, check 33).
        let msg_receiver = ipc_receiver.route_bounded(MOST_QUEUED_CANVAS_MESSAGES);
        let (create_sender, create_receiver) = unbounded();
        let registration = mem_profiler_chan.prepare_memory_reporting(
            "canvas".into(),
            create_sender.clone(),
            ConstellationCanvasMsg::CollectMemoryReport,
        );
        thread::Builder::new()
            .name("Canvas".to_owned())
            .spawn(move || {
                let _registration = registration;
                let mut canvas_paint_thread = CanvasPaintThread::new(
                    paint_api);
                loop {
                    select! {
                        recv(msg_receiver) -> msg => {
                            match msg {
                                Ok(Ok((canvas_id, commands))) => {
                                    for command in commands {
                                        canvas_paint_thread.process_command(command, canvas_id);
                                    }
                                },
                                Ok(Err(e)) => {
                                    warn!("CanvasPaintThread message deserialization error: {e:?}");
                                }
                                Err(_disconnected) => {
                                    warn!("CanvasMsg receiver disconnected");
                                    break;
                                },
                            }
                        }
                        recv(create_receiver) -> msg => {
                            match msg {
                                Ok(ConstellationCanvasMsg::Create { sender: creator, size }) => {
                                    if let Err(error) = creator.send(canvas_paint_thread.create_canvas(size)) {
                                        warn!("Create canvas response failed ({error})");
                                    }
                                },
                                Ok(ConstellationCanvasMsg::CollectMemoryReport(sender)) => {
                                    canvas_paint_thread.collect_memory_reports(sender);
                                },
                                Ok(ConstellationCanvasMsg::Exit(exit_sender)) => {
                                    let _ = exit_sender.send(());
                                    break;
                                },
                                Err(e) => {
                                    warn!("Error on CanvasPaintThread receive ({})", e);
                                    break;
                                },
                            }
                        }
                    }
                }
            })
            .expect("Thread spawning failed");

        Some((create_sender, ipc_sender))
    }

    #[servo_tracing::instrument(skip_all)]
    pub fn create_canvas(&mut self, size: Size2D<u64>) -> Option<CanvasId> {
        let canvas_id = self.next_canvas_id;
        self.next_canvas_id.0 += 1;

        let canvas = Canvas::new(size, self.paint_api.clone())?;
        self.canvases.insert(canvas_id, canvas);

        Some(canvas_id)
    }

    fn collect_memory_reports(&self, sender: ReportsChan) {
        perform_memory_report(|ops| {
            let reports = self
                .canvases
                .iter()
                .flat_map(|(canvas_id, canvas)| canvas.collect_memory_report(*canvas_id, ops))
                .collect();
            sender.send(ProcessReports::new(reports));
        });
    }

    #[servo_tracing::instrument(
        skip_all,
        fields(message = message.to_string())
    )]
    fn process_command(&mut self, message: CanvasCommand, canvas_id: CanvasId) {
        if !command_is_sound(&message) {
            // A command of a page's script is always sound; one that a process that has been
            // taken over sent is not, and would panic this thread, which every page shares
            // (check 36, F39 (d)).
            warn!("A canvas command was refused: its images do not hold the pixels they name");
            return;
        }
        match message {
            CanvasCommand::Recreate(size) => self.canvas(canvas_id).recreate(size),
            CanvasCommand::Destroy => {
                self.canvases.remove(&canvas_id);
            },
            CanvasCommand::SetImageKey(image_key) => {
                self.canvas(canvas_id).set_image_key(image_key);
            },
            CanvasCommand::FillText(
                text_bounds,
                text_runs,
                fill_or_stroke_style,
                shadow_options,
                composition_options,
                transform,
            ) => {
                self.canvas(canvas_id).fill_text(
                    text_bounds,
                    text_runs,
                    fill_or_stroke_style,
                    shadow_options,
                    composition_options,
                    transform,
                );
            },
            CanvasCommand::StrokeText(
                text_bounds,
                text_runs,
                fill_or_stroke_style,
                line_options,
                shadow_options,
                composition_options,
                transform,
            ) => {
                self.canvas(canvas_id).stroke_text(
                    text_bounds,
                    text_runs,
                    fill_or_stroke_style,
                    line_options,
                    shadow_options,
                    composition_options,
                    transform,
                );
            },
            CanvasCommand::FillRect(
                rect,
                style,
                shadow_options,
                composition_options,
                transform,
            ) => {
                self.canvas(canvas_id).fill_rect(
                    &rect,
                    style,
                    shadow_options,
                    composition_options,
                    transform,
                );
            },
            CanvasCommand::StrokeRect(
                rect,
                style,
                line_options,
                shadow_options,
                composition_options,
                transform,
            ) => {
                self.canvas(canvas_id).stroke_rect(
                    &rect,
                    style,
                    line_options,
                    shadow_options,
                    composition_options,
                    transform,
                );
            },
            CanvasCommand::ClearRect(ref rect, transform) => {
                self.canvas(canvas_id).clear_rect(rect, transform)
            },
            CanvasCommand::FillPath(
                style,
                path,
                fill_rule,
                shadow_options,
                composition_options,
                transform,
            ) => {
                self.canvas(canvas_id).fill_path(
                    &path,
                    fill_rule,
                    style,
                    shadow_options,
                    composition_options,
                    transform,
                );
            },
            CanvasCommand::StrokePath(
                path,
                style,
                line_options,
                shadow_options,
                composition_options,
                transform,
            ) => {
                self.canvas(canvas_id).stroke_path(
                    &path,
                    style,
                    line_options,
                    shadow_options,
                    composition_options,
                    transform,
                );
            },
            CanvasCommand::ClipPath(path, fill_rule, transform) => {
                self.canvas(canvas_id)
                    .clip_path(&path, fill_rule, transform);
            },
            CanvasCommand::DrawImage(
                snapshot,
                dest_rect,
                source_rect,
                smoothing_enabled,
                shadow_options,
                composition_options,
                transform,
            ) => self.canvas(canvas_id).draw_image(
                snapshot.to_owned(),
                dest_rect,
                source_rect,
                smoothing_enabled,
                shadow_options,
                composition_options,
                transform,
            ),
            CanvasCommand::DrawEmptyImage(
                image_size,
                dest_rect,
                source_rect,
                shadow_options,
                composition_options,
                transform,
            ) => self.canvas(canvas_id).draw_image(
                Snapshot::cleared(image_size),
                dest_rect,
                source_rect,
                false,
                shadow_options,
                composition_options,
                transform,
            ),
            CanvasCommand::DrawImageInOther(
                other_canvas_id,
                dest_rect,
                source_rect,
                smoothing,
                shadow_options,
                composition_options,
                transform,
            ) => {
                // The script clips the source rectangle to the canvas; a rectangle that is
                // negative, not a number or too large for 32 bits was a panic of euclid's
                // `to_u32` in this thread, which every page shares (check 36, F39 (d)).
                let Some(source_in_pixels) = source_rect.try_cast::<u32>() else {
                    warn!("DrawImageInOther was refused: its source rectangle is not in pixels");
                    return;
                };
                let snapshot = self.canvas(canvas_id).read_pixels(Some(source_in_pixels));
                self.canvas(other_canvas_id).draw_image(
                    snapshot,
                    dest_rect,
                    source_rect,
                    smoothing,
                    shadow_options,
                    composition_options,
                    transform,
                );
            },
            CanvasCommand::GetImageData(dest_rect, sender) => {
                let snapshot = self.canvas(canvas_id).read_pixels(dest_rect);
                if let Err(error) = sender.send(snapshot.into_shared()) {
                    warn!("GetImageData response failed ({error})");
                }
            },
            CanvasCommand::PutImageData(rect, snapshot) => {
                self.canvas(canvas_id)
                    .put_image_data(snapshot.to_owned(), rect);
            },
            CanvasCommand::UpdateImage(canvas_epoch) => {
                self.canvas(canvas_id).update_image_rendering(canvas_epoch);
            },
            CanvasCommand::PopClips(clips) => self.canvas(canvas_id).pop_clips(clips),
        }
    }

    fn canvas(&mut self, canvas_id: CanvasId) -> &mut Canvas {
        self.canvases.get_mut(&canvas_id).expect("Bogus canvas id")
    }
}

/// The most pixels of the image that `DrawEmptyImage` draws: what the script allows a canvas.
const MOST_EMPTY_IMAGE_PIXELS: u64 = 1 << 28;

/// Whether the images that a command carries are whole: a snapshot holds the pixels that its size
/// says (`SharedSnapshot::is_whole`), a pattern too, and an empty image is no larger than a
/// canvas may be. The script's commands always are; a process that has been taken over can send
/// a snapshot that names more memory than it has, and the thread, which every page shares,
/// would panic reading it (check 36, F39 (d)).
fn command_is_sound(command: &CanvasCommand) -> bool {
    let style_is_whole = |style: &FillOrStrokeStyle| match style {
        FillOrStrokeStyle::Surface(surface) => surface.surface_data.is_whole(),
        FillOrStrokeStyle::Color(_) |
        FillOrStrokeStyle::LinearGradient(_) |
        FillOrStrokeStyle::RadialGradient(_) => true,
    };
    match command {
        CanvasCommand::DrawImage(snapshot, ..) | CanvasCommand::PutImageData(_, snapshot) => {
            snapshot.is_whole()
        },
        CanvasCommand::DrawEmptyImage(size, ..) => {
            u64::from(size.width) * u64::from(size.height) <= MOST_EMPTY_IMAGE_PIXELS
        },
        CanvasCommand::FillPath(style, ..) |
        CanvasCommand::FillText(_, _, style, ..) |
        CanvasCommand::StrokeText(_, _, style, ..) |
        CanvasCommand::FillRect(_, style, ..) |
        CanvasCommand::StrokeRect(_, style, ..) |
        CanvasCommand::StrokePath(_, style, ..) => style_is_whole(style),
        CanvasCommand::Recreate(_) |
        CanvasCommand::Destroy |
        CanvasCommand::SetImageKey(_) |
        CanvasCommand::DrawImageInOther(..) |
        CanvasCommand::ClearRect(..) |
        CanvasCommand::ClipPath(..) |
        CanvasCommand::PopClips(_) |
        CanvasCommand::GetImageData(..) |
        CanvasCommand::UpdateImage(_) => true,
    }
}

enum Canvas {
    VelloCPU(CanvasData<crate::vello_cpu_backend::VelloCPUDrawTarget>),
}

impl Canvas {
    fn new(size: Size2D<u64>, paint_api: CrossProcessPaintApi) -> Option<Self> {
        match servo_config::pref!(dom_canvas_backend)
            .to_lowercase()
            .as_str()
        {
            "vello_cpu" => Some(Self::VelloCPU(CanvasData::new(size, paint_api))),
            // Preserve the historical behavior of falling back to vello_cpu
            // for empty or unknown values.
            _ => Some(Self::VelloCPU(CanvasData::new(size, paint_api))),
        }
    }

    fn collect_memory_report(
        &self,
        canvas_id: CanvasId,
        ops: &mut malloc_size_of::MallocSizeOfOps,
    ) -> Vec<Report> {
        match self {
            Canvas::VelloCPU(canvas_data) => canvas_data.collect_memory_report(canvas_id, ops),
        }
    }

    fn set_image_key(&mut self, image_key: ImageKey) {
        match self {
            Canvas::VelloCPU(canvas_data) => canvas_data.set_image_key(image_key),
        }
    }

    fn pop_clips(&mut self, clips: usize) {
        match self {
            Canvas::VelloCPU(canvas_data) => canvas_data.pop_clips(clips),
        }
    }

    fn stroke_text(
        &mut self,
        text_bounds: Rect<f64>,
        text_runs: Vec<TextRun>,
        fill_or_stroke_style: FillOrStrokeStyle,
        line_options: LineOptions,
        shadow_options: ShadowOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        match self {
            Canvas::VelloCPU(canvas_data) => canvas_data.stroke_text(
                text_bounds,
                text_runs,
                fill_or_stroke_style,
                line_options,
                shadow_options,
                composition_options,
                transform,
            ),
        }
    }

    fn fill_text(
        &mut self,
        text_bounds: Rect<f64>,
        text_runs: Vec<TextRun>,
        fill_or_stroke_style: FillOrStrokeStyle,
        shadow_options: ShadowOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        match self {
            Canvas::VelloCPU(canvas_data) => canvas_data.fill_text(
                text_bounds,
                text_runs,
                fill_or_stroke_style,
                shadow_options,
                composition_options,
                transform,
            ),
        }
    }

    fn fill_rect(
        &mut self,
        rect: &Rect<f32>,
        style: FillOrStrokeStyle,
        shadow_options: ShadowOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        match self {
            Canvas::VelloCPU(canvas_data) => {
                canvas_data.fill_rect(rect, style, shadow_options, composition_options, transform)
            },
        }
    }

    fn stroke_rect(
        &mut self,
        rect: &Rect<f32>,
        style: FillOrStrokeStyle,
        line_options: LineOptions,
        shadow_options: ShadowOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        match self {
            Canvas::VelloCPU(canvas_data) => canvas_data.stroke_rect(
                rect,
                style,
                line_options,
                shadow_options,
                composition_options,
                transform,
            ),
        }
    }

    fn fill_path(
        &mut self,
        path: &Path,
        fill_rule: FillRule,
        style: FillOrStrokeStyle,
        shadow_options: ShadowOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        match self {
            Canvas::VelloCPU(canvas_data) => canvas_data.fill_path(
                path,
                fill_rule,
                style,
                shadow_options,
                composition_options,
                transform,
            ),
        }
    }

    fn stroke_path(
        &mut self,
        path: &Path,
        style: FillOrStrokeStyle,
        line_options: LineOptions,
        shadow_options: ShadowOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        match self {
            Canvas::VelloCPU(canvas_data) => canvas_data.stroke_path(
                path,
                style,
                line_options,
                shadow_options,
                composition_options,
                transform,
            ),
        }
    }

    fn clear_rect(&mut self, rect: &Rect<f32>, transform: Transform2D<f64>) {
        match self {
            Canvas::VelloCPU(canvas_data) => canvas_data.clear_rect(rect, transform),
        }
    }

    #[expect(clippy::too_many_arguments)]
    fn draw_image(
        &mut self,
        snapshot: Snapshot,
        dest_rect: Rect<f64>,
        source_rect: Rect<f64>,
        smoothing_enabled: bool,
        shadow_options: ShadowOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        match self {
            Canvas::VelloCPU(canvas_data) => canvas_data.draw_image(
                snapshot,
                dest_rect,
                source_rect,
                smoothing_enabled,
                shadow_options,
                composition_options,
                transform,
            ),
        }
    }

    fn read_pixels(&mut self, read_rect: Option<Rect<u32>>) -> Snapshot {
        match self {
            Canvas::VelloCPU(canvas_data) => canvas_data.read_pixels(read_rect),
        }
    }

    fn clip_path(&mut self, path: &Path, fill_rule: FillRule, transform: Transform2D<f64>) {
        match self {
            Canvas::VelloCPU(canvas_data) => canvas_data.clip_path(path, fill_rule, transform),
        }
    }

    fn put_image_data(&mut self, snapshot: Snapshot, rect: Rect<u32>) {
        match self {
            Canvas::VelloCPU(canvas_data) => canvas_data.put_image_data(snapshot, rect),
        }
    }

    fn update_image_rendering(&mut self, canvas_epoch: Option<Epoch>) {
        match self {
            Canvas::VelloCPU(canvas_data) => canvas_data.update_image_rendering(canvas_epoch),
        }
    }

    fn recreate(&mut self, size: Option<Size2D<u64>>) {
        match self {
            Canvas::VelloCPU(canvas_data) => canvas_data.recreate(size),
        }
    }
}

#[cfg(test)]
mod tests {
    use euclid::default::{Point2D, Rect, Size2D, Transform2D};
    use paint_api::CrossProcessPaintApi;
    use pixels::{SharedSnapshot, Snapshot, SnapshotAlphaMode, SnapshotPixelFormat};
    use style::color::AbsoluteColor;

    use super::*;

    fn snapshot(width: u32, height: u32, bytes: usize) -> SharedSnapshot {
        Snapshot::from_vec(
            Size2D::new(width, height),
            SnapshotPixelFormat::RGBA,
            SnapshotAlphaMode::Transparent {
                premultiplied: true,
            },
            vec![255; bytes],
        )
        .into_shared()
    }

    fn rect() -> Rect<f64> {
        Rect::new(Point2D::new(0., 0.), Size2D::new(8., 8.))
    }

    fn shadow() -> ShadowOptions {
        ShadowOptions {
            offset_x: 0.,
            offset_y: 0.,
            blur: 0.,
            color: AbsoluteColor::TRANSPARENT_BLACK,
        }
    }

    fn composition() -> CompositionOptions {
        CompositionOptions {
            alpha: 1.,
            composition_operation: CompositionOrBlending::default(),
        }
    }

    fn draw_image(snapshot: SharedSnapshot) -> CanvasCommand {
        CanvasCommand::DrawImage(
            snapshot,
            rect(),
            rect(),
            false,
            shadow(),
            composition(),
            Transform2D::identity(),
        )
    }

    fn pattern(snapshot: SharedSnapshot) -> FillOrStrokeStyle {
        FillOrStrokeStyle::Surface(SurfaceStyle::new(
            snapshot,
            Size2D::new(8, 8),
            true,
            true,
            euclid::Transform2D::identity(),
        ))
    }

    /// A thread with one canvas of 16 by 16 pixels, as the broker's gate leaves it.
    fn thread_with_a_canvas() -> (CanvasPaintThread, CanvasId) {
        let paint_api = CrossProcessPaintApi::dummy();
        let mut thread = CanvasPaintThread::new(paint_api.clone());
        let id = CanvasId(1);
        let canvas = Canvas::new(Size2D::new(16, 16), paint_api).expect("a canvas");
        thread.canvases.insert(id, canvas);
        (thread, id)
    }

    /// Check 36 (#400, F39 (d)): a snapshot that a process sends names its size and a range of
    /// shared memory, and `PutImageData`, `DrawImage` and a pattern read it as they say. One
    /// that is short, or whose range is past the end of its memory, panicked the canvas thread
    /// (which every page shares) in the conversion to a pixmap.
    #[test]
    fn check_36_a_snapshot_is_whole_only_if_its_memory_holds_its_pixels() {
        assert!(snapshot(8, 8, 256).is_whole(), "the control");
        assert!(snapshot(0, 0, 0).is_whole(), "an empty image");
        assert!(!snapshot(8, 8, 255).is_whole(), "one byte short");
        assert!(!snapshot(8, 8, 257).is_whole(), "one byte long");
        assert!(
            !snapshot(65_535, 65_535, 4).is_whole(),
            "names more than it has"
        );
        assert!(
            !snapshot(u32::MAX, u32::MAX, 4).is_whole(),
            "sizes that overflow"
        );
        assert!(!snapshot(8, 8, 0).is_whole(), "no memory");
    }

    #[test]
    fn check_36_only_a_command_whose_images_are_whole_is_run() {
        let short = || snapshot(1_000, 1_000, 4);
        assert!(command_is_sound(&draw_image(snapshot(8, 8, 256))));
        assert!(!command_is_sound(&draw_image(short())));
        assert!(command_is_sound(&CanvasCommand::PutImageData(
            Rect::new(Point2D::new(0, 0), Size2D::new(8, 8)),
            snapshot(8, 8, 256)
        )));
        assert!(!command_is_sound(&CanvasCommand::PutImageData(
            Rect::new(Point2D::new(0, 0), Size2D::new(1_000, 1_000)),
            short()
        )));
        // A pattern, in each command that takes a style.
        let fill_rect = |style| {
            CanvasCommand::FillRect(
                Rect::new(Point2D::new(0., 0.), Size2D::new(8., 8.)),
                style,
                shadow(),
                composition(),
                Transform2D::identity(),
            )
        };
        assert!(command_is_sound(&fill_rect(pattern(snapshot(8, 8, 256)))));
        assert!(!command_is_sound(&fill_rect(pattern(short()))));
        assert!(command_is_sound(&fill_rect(FillOrStrokeStyle::Color(
            AbsoluteColor::BLACK
        ))));
        // The other commands that take a style look at it as well.
        let line = || LineOptions {
            width: 1.,
            cap_style: LineCapStyle::Butt,
            join_style: LineJoinStyle::Miter,
            miter_limit: 10.,
            dash: Vec::new(),
            dash_offset: 0.,
        };
        let with_style = |style: &dyn Fn() -> FillOrStrokeStyle| {
            vec![
                (
                    "FillPath",
                    CanvasCommand::FillPath(
                        style(),
                        Path::default(),
                        FillRule::Nonzero,
                        shadow(),
                        composition(),
                        Transform2D::identity(),
                    ),
                ),
                (
                    "FillText",
                    CanvasCommand::FillText(
                        rect(),
                        Vec::new(),
                        style(),
                        shadow(),
                        composition(),
                        Transform2D::identity(),
                    ),
                ),
                (
                    "StrokeText",
                    CanvasCommand::StrokeText(
                        rect(),
                        Vec::new(),
                        style(),
                        line(),
                        shadow(),
                        composition(),
                        Transform2D::identity(),
                    ),
                ),
                (
                    "StrokeRect",
                    CanvasCommand::StrokeRect(
                        Rect::new(Point2D::new(0., 0.), Size2D::new(8., 8.)),
                        style(),
                        line(),
                        shadow(),
                        composition(),
                        Transform2D::identity(),
                    ),
                ),
                (
                    "StrokePath",
                    CanvasCommand::StrokePath(
                        Path::default(),
                        style(),
                        line(),
                        shadow(),
                        composition(),
                        Transform2D::identity(),
                    ),
                ),
            ]
        };
        for (name, command) in with_style(&|| pattern(snapshot(8, 8, 256))) {
            assert!(command_is_sound(&command), "{name} with a whole pattern");
        }
        for (name, command) in with_style(&|| pattern(short())) {
            assert!(!command_is_sound(&command), "{name} with a short pattern");
        }
        // An empty image is no larger than a canvas may be.
        let empty = |width, height| {
            CanvasCommand::DrawEmptyImage(
                Size2D::new(width, height),
                rect(),
                rect(),
                shadow(),
                composition(),
                Transform2D::identity(),
            )
        };
        assert!(command_is_sound(&empty(16_384, 16_384)));
        assert!(!command_is_sound(&empty(16_385, 16_384)));
        assert!(!command_is_sound(&empty(u32::MAX, u32::MAX)));
    }

    /// The commands themselves, run by the thread: the ones that are not sound do nothing and
    /// do not panic, in a batch too, and the next command is run.
    #[test]
    fn check_36_a_command_with_an_image_that_is_not_whole_does_not_end_the_thread() {
        let (mut thread, id) = thread_with_a_canvas();
        let short = || snapshot(1_000, 1_000, 4);
        for command in [
            draw_image(short()),
            CanvasCommand::PutImageData(
                Rect::new(Point2D::new(0, 0), Size2D::new(1_000, 1_000)),
                short(),
            ),
            // The rectangle and the image do not agree, though the memory is whole.
            CanvasCommand::PutImageData(
                Rect::new(Point2D::new(0, 0), Size2D::new(8, 8)),
                snapshot(2, 2, 16),
            ),
            CanvasCommand::FillRect(
                Rect::new(Point2D::new(0., 0.), Size2D::new(8., 8.)),
                pattern(short()),
                shadow(),
                composition(),
                Transform2D::identity(),
            ),
            CanvasCommand::DrawEmptyImage(
                Size2D::new(u32::MAX, u32::MAX),
                rect(),
                rect(),
                shadow(),
                composition(),
                Transform2D::identity(),
            ),
            draw_image(short()),
            CanvasCommand::ClearRect(
                Rect::new(Point2D::new(0., 0.), Size2D::new(1., 1.)),
                Transform2D::identity(),
            ),
        ] {
            thread.process_command(command, id);
        }
        // The controls run: a whole image is drawn, and the canvas is still there.
        thread.process_command(draw_image(snapshot(8, 8, 256)), id);
        thread.process_command(
            CanvasCommand::PutImageData(
                Rect::new(Point2D::new(0, 0), Size2D::new(2, 2)),
                snapshot(2, 2, 16),
            ),
            id,
        );
        let (sender, receiver) = generic_channel::channel().expect("a channel");
        thread.process_command(CanvasCommand::GetImageData(None, sender), id);
        let image = receiver.recv().expect("the image");
        assert_eq!(image.size(), Size2D::new(16, 16));
        assert!(image.is_whole());
        assert_eq!(thread.canvases.len(), 1);
    }

    /// Check 36 (#400, F39 (d)): `GetImageData` of a rectangle that does not lie inside the
    /// canvas is answered with an empty image. The script clips the rectangle before it asks;
    /// a process that has been taken over does not, and the canvas thread (which every page
    /// shares) hit an assertion of the pixels crate for a rectangle that stuck out and an
    /// overflow of euclid for one whose far corner does not fit in 32 bits.
    #[test]
    fn check_36_a_read_of_a_rectangle_that_is_not_inside_the_canvas_is_answered_empty() {
        let (mut thread, id) = thread_with_a_canvas();
        let read = |thread: &mut CanvasPaintThread, x: u32, y: u32, width: u32, height: u32| {
            let (sender, receiver) = generic_channel::channel().expect("a channel");
            let rect = Rect::new(Point2D::new(x, y), Size2D::new(width, height));
            thread.process_command(CanvasCommand::GetImageData(Some(rect), sender), id);
            receiver.recv().expect("an answer")
        };
        // The controls: the whole canvas, a part of it, the last pixel.
        assert_eq!(read(&mut thread, 0, 0, 16, 16).size(), Size2D::new(16, 16));
        assert_eq!(read(&mut thread, 4, 4, 8, 8).size(), Size2D::new(8, 8));
        assert_eq!(read(&mut thread, 15, 15, 1, 1).size(), Size2D::new(1, 1));
        let max = u32::MAX;
        for (x, y, width, height) in [
            // Sticking out on one side or the other.
            (8, 8, 16, 16),
            (0, 0, 17, 16),
            (0, 0, 16, 17),
            (16, 0, 1, 1),
            (0, 16, 1, 1),
            (20, 20, 4, 4),
            // The far corner does not fit in 32 bits.
            (max - 1, 0, 16, 16),
            (0, max - 1, 16, 16),
            (max, max, max, max),
            (0, 0, max, max),
            (1, 1, max, 1),
            // Nothing is asked for.
            (4, 4, 0, 4),
            (4, 4, 4, 0),
            (4, 4, 0, 0),
        ] {
            let image = read(&mut thread, x, y, width, height);
            assert_eq!(
                image.size(),
                Size2D::new(0, 0),
                "the rectangle {x}, {y}, {width} by {height}"
            );
        }
        // The thread is still there, and so is the canvas.
        assert_eq!(read(&mut thread, 0, 0, 16, 16).size(), Size2D::new(16, 16));
        assert_eq!(thread.canvases.len(), 1);
    }

    /// Check 36 (#400, F39 (d)): the source rectangle of `DrawImageInOther` is a rectangle of
    /// numbers with a fraction that the thread turns into pixels. A negative one, one that is
    /// not a number and one too large for 32 bits panicked in euclid's `to_u32`; they are
    /// refused now, and a rectangle that does not lie inside the canvas draws nothing.
    #[test]
    fn check_36_a_source_rectangle_that_is_not_in_pixels_does_not_end_the_thread() {
        let (mut thread, id) = thread_with_a_canvas();
        let rect_of = |x: f64, y: f64, width: f64, height: f64| {
            Rect::new(Point2D::new(x, y), Size2D::new(width, height))
        };
        let draw = |source: Rect<f64>| {
            CanvasCommand::DrawImageInOther(
                id,
                rect(),
                source,
                false,
                shadow(),
                composition(),
                Transform2D::identity(),
            )
        };
        for source in [
            rect_of(-1., 0., 8., 8.),
            rect_of(0., -1., 8., 8.),
            rect_of(-100., -100., 4., 4.),
            rect_of(0., 0., -8., 8.),
            rect_of(0., 0., 8., -8.),
            rect_of(f64::NAN, 0., 8., 8.),
            rect_of(0., 0., f64::NAN, 8.),
            rect_of(f64::INFINITY, 0., 8., 8.),
            rect_of(0., 0., f64::INFINITY, 8.),
            rect_of(f64::NEG_INFINITY, 0., 8., 8.),
            rect_of(1e12, 0., 8., 8.),
            rect_of(0., 0., 1e12, 8.),
            rect_of(0., 0., f64::MAX, f64::MAX),
            // Whole numbers that do not lie inside the canvas: nothing is drawn.
            rect_of(12., 12., 8., 8.),
            rect_of(0., 0., 17., 16.),
        ] {
            thread.process_command(draw(source), id);
        }
        // The controls: the whole canvas, a part of it, a fraction.
        for source in [
            rect_of(0., 0., 16., 16.),
            rect_of(4., 4., 8., 8.),
            rect_of(0.5, 0.5, 4.5, 4.5),
        ] {
            thread.process_command(draw(source), id);
        }
        let (sender, receiver) = generic_channel::channel().expect("a channel");
        thread.process_command(CanvasCommand::GetImageData(None, sender), id);
        let image = receiver.recv().expect("the image");
        assert_eq!(image.size(), Size2D::new(16, 16));
        assert_eq!(thread.canvases.len(), 1);
    }
}
