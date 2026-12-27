// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The engine's picture handed to the window as a shared texture (issue #1225): the engine's
//! context and the window's primitive, without a window and without the engine, both on the
//! system's software adapter. The window's device is `wgpu`'s, on Direct3D 12.

#![cfg(windows)]

use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use dpi::PhysicalSize;
use iced_wgpu::graphics::Viewport;
use iced_wgpu::primitive::{Pipeline as _, Primitive as _};
use iced_wgpu::wgpu;
use preck_shell::shared_picture::{Drawing, Picture, Pipeline, Sender, Way};
use servo::{DeviceIntRect, DeviceIntSize, RenderingContext, SoftwareRenderingContext};

/// The upper half of the page (shade, 0, 0), the lower half (0, 0, shade).
fn draw(context: &SoftwareRenderingContext, shade: u8) {
    context.make_current().expect("the engine's context");
    context.prepare_for_rendering();
    let gl = context.gleam_gl_api();
    let size = context.size();
    let (width, half) = (size.width as i32, size.height as i32 / 2);
    let shade = f32::from(shade) / 255.0;
    gl.enable(gleam::gl::SCISSOR_TEST);
    // OpenGL counts rows from the bottom.
    gl.scissor(0, half, width, half);
    gl.clear_color(shade, 0.0, 0.0, 1.0);
    gl.clear(gleam::gl::COLOR_BUFFER_BIT);
    gl.scissor(0, 0, width, half);
    gl.clear_color(0.0, 0.0, shade, 1.0);
    gl.clear(gleam::gl::COLOR_BUFFER_BIT);
    gl.disable(gleam::gl::SCISSOR_TEST);
}

/// What the copy through memory gives: RGBA, top row first.
fn copied(context: &SoftwareRenderingContext) -> Vec<u8> {
    let size = context.size();
    let area = DeviceIntRect::from_size(DeviceIntSize::new(size.width as i32, size.height as i32));
    context.read_to_image(area).expect("a picture").into_raw()
}

fn block_on<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
        std::thread::yield_now();
    }
}

struct Window {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: Pipeline,
}

impl Window {
    fn new() -> Window {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            ..Default::default()
        });
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            force_fallback_adapter: true,
            ..Default::default()
        }))
        .expect("Direct3D 12's software adapter");
        let (device, queue) =
            block_on(adapter.request_device(&Default::default())).expect("a device");
        let pipeline = Pipeline::new(&device, &queue, wgpu::TextureFormat::Bgra8Unorm);
        Window {
            device,
            queue,
            pipeline,
        }
    }

    /// As at the end of a frame, until only `opened` sets of textures and no old fence are
    /// left.
    fn let_go(&mut self, opened: usize) {
        let asked = std::time::Instant::now();
        loop {
            self.pipeline.trim();
            if self.pipeline.held() == (opened, 0) {
                return;
            }
            assert!(
                asked.elapsed() < Duration::from_secs(30),
                "still held: {:?}",
                self.pipeline.held()
            );
            std::thread::yield_now();
        }
    }

    /// Draws the picture as the window does and reads it back: RGBA, top row first.
    fn draw(&mut self, picture: &Arc<Picture>, size: PhysicalSize<u32>) -> Vec<u8> {
        let extent = wgpu::Extent3d {
            width: size.width,
            height: size.height,
            depth_or_array_layers: 1,
        };
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let drawing = Drawing(picture.clone());
        let bounds = iced::Rectangle {
            x: 0.0,
            y: 0.0,
            width: size.width as f32,
            height: size.height as f32,
        };
        let viewport = Viewport::with_physical_size(iced::Size::new(size.width, size.height), 1.0);
        drawing.prepare(
            &mut self.pipeline,
            &self.device,
            &self.queue,
            &bounds,
            &viewport,
        );

        let row = (size.width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * size.height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::GREEN),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            drawing.draw(&self.pipeline, &mut pass);
        }
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            extent,
        );
        self.queue.submit([encoder.finish()]);
        let mapped = Arc::new(AtomicBool::new(false));
        let set = mapped.clone();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            result.expect("the picture can be read");
            set.store(true, Ordering::SeqCst);
        });
        // A lock that never opens ends here, not in a hang.
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(Duration::from_secs(30)),
            })
            .expect("the picture is drawn within 30 seconds");
        assert!(mapped.load(Ordering::SeqCst));
        let data = buffer.get_mapped_range(..);
        data.chunks(row as usize)
            .flat_map(|line| line[..size.width as usize * 4].chunks(4))
            .flat_map(|pixel| [pixel[2], pixel[1], pixel[0], pixel[3]])
            .collect()
    }
}

/// One picture of the engine's, sent as `Engine::take_frame` sends it. Returns what the copy
/// through memory would have given.
fn send(
    context: &SoftwareRenderingContext,
    sender: &mut Sender,
    picture: &Picture,
    shade: u8,
) -> Vec<u8> {
    draw(context, shade);
    assert!(sender.send(context, picture), "{:?}", picture.way());
    let copy = copied(context);
    context.present();
    // The upper row is red and the lower one blue, so that a picture upside down differs.
    assert_eq!(&copy[..4], [shade, 0, 0, 255]);
    assert_eq!(&copy[copy.len() - 4..], [0, 0, shade, 255]);
    copy
}

#[test]
fn the_window_draws_what_the_engine_drew() {
    let small = PhysicalSize::new(64, 32);
    let context = SoftwareRenderingContext::new(small).expect("the engine's context");
    let woken = Arc::new(AtomicBool::new(false));
    let wake = woken.clone();
    let picture = Picture::new(move || wake.store(true, Ordering::SeqCst));
    let mut sender = Sender::default();
    let mut window = Window::new();

    // More pictures than there are textures.
    for shade in [10, 20, 30, 40, 50, 60, 70] {
        let copy = send(&context, &mut sender, &picture, shade);
        assert_eq!(window.draw(&picture, small), copy, "shade {shade}");
        assert_eq!(picture.way(), Way::Shared);
    }
    // Several of the engine's pictures for one of the window's: the newest is drawn.
    send(&context, &mut sender, &picture, 80);
    send(&context, &mut sender, &picture, 90);
    let copy = send(&context, &mut sender, &picture, 100);
    assert_eq!(window.draw(&picture, small), copy);
    // The window draws again with nothing new.
    assert_eq!(window.draw(&picture, small), copy);

    // A new size.
    let large = PhysicalSize::new(200, 120);
    context.resize(large);
    for shade in [110, 120, 130, 140] {
        let copy = send(&context, &mut sender, &picture, shade);
        assert_eq!(window.draw(&picture, large), copy, "shade {shade}");
    }

    // A second window: an engine context, sender and picture of its own, drawn by the same
    // pipeline. Each keeps its picture.
    let second_context = SoftwareRenderingContext::new(small).expect("a second context");
    let second = Picture::new(|| {});
    let mut second_sender = Sender::default();
    let second_copy = send(&second_context, &mut second_sender, &second, 145);
    assert_eq!(window.draw(&second, small), second_copy);
    context.make_current().expect("the first context");
    let copy = send(&context, &mut sender, &picture, 146);
    assert_eq!(window.draw(&picture, large), copy);
    assert_eq!(window.draw(&second, small), second_copy);
    // It closes; the first goes on.
    drop((second, second_sender, second_context));
    context.make_current().expect("the first context");

    // The textures of the first size and of the closed window are gone, and so are their
    // fences once the card is past them.
    window.let_go(1);

    // A new window device, as after a lost one: it opens the textures again.
    let mut window = Window::new();
    let copy = send(&context, &mut sender, &picture, 150);
    assert_eq!(window.draw(&picture, large), copy);

    // A new engine device, as after a lost one.
    context.lose_for_testing();
    context.renew().expect("a new device");
    for shade in [160, 170, 180] {
        let copy = send(&context, &mut sender, &picture, shade);
        assert_eq!(window.draw(&picture, large), copy, "shade {shade}");
    }
    assert_eq!(picture.way(), Way::Shared);
    assert!(!woken.load(Ordering::SeqCst));

    // Where sharing fails, the window is told to look, and a copy is wanted once.
    picture.give_up("for the test".to_string());
    assert!(woken.load(Ordering::SeqCst));
    assert!(picture.take_wants_copy());
    assert!(!picture.take_wants_copy());
    draw(&context, 190);
    assert!(!sender.send(&context, &picture));
    assert_eq!(picture.way(), Way::Copy("for the test".to_string()));
}

#[test]
fn a_picture_that_is_given_up_leaves_nothing_open() {
    let size = PhysicalSize::new(64, 32);
    let context = SoftwareRenderingContext::new(size).expect("the engine's context");
    let picture = Picture::new(|| {});
    let mut sender = Sender::default();
    let mut window = Window::new();
    let copy = send(&context, &mut sender, &picture, 10);
    assert_eq!(window.draw(&picture, size), copy);
    assert_eq!(window.pipeline.held(), (1, 0));

    picture.give_up("for the test".to_string());
    window.let_go(0);

    // The engine has gone to another adapter: it is tried again.
    picture.try_again();
    let copy = send(&context, &mut sender, &picture, 20);
    assert_eq!(window.draw(&picture, size), copy);
    assert_eq!(picture.way(), Way::Shared);
}
