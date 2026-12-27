// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The engine's picture handed to the window as a shared texture, on Windows (issue #1225,
//! `--share-picture`). All the `unsafe` code of it is in this file.
//!
//! The engine draws with ANGLE, on a Direct3D 11 device; the window with `wgpu`, on a Direct3D 12
//! device. ANGLE's own surfaces have the older kind of share handle, which Direct3D 12 cannot
//! open, so [`Sender`] copies each picture, on the card, into a texture of its own that has a
//! handle that it can. [`Picture`] is what both sides hold, and is the window's `wgpu` primitive
//! that draws it. Two shared fences are the lock (`picture_slots.rs`).
//!
//! Where any step fails, [`Picture::way`] says why and the engine copies the picture through
//! memory as before.

#![allow(unsafe_code)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use iced_wgpu::graphics::Viewport;
use iced_wgpu::wgpu::hal::api::Dx12;
use iced_wgpu::{primitive, wgpu};
use windows_d3d::Win32::Foundation::{HANDLE, LUID, S_OK};
use windows_d3d::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_FENCE_FLAG_SHARED,
    D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, ID3D11Device, ID3D11Device5, ID3D11DeviceContext4, ID3D11Fence,
    ID3D11Texture2D,
};
use windows_d3d::Win32::Graphics::Direct3D12::{ID3D12Fence, ID3D12Resource};
use windows_d3d::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows_d3d::Win32::Graphics::Dxgi::{
    DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIDevice, IDXGIKeyedMutex,
    IDXGIResource1,
};
use windows_d3d::core::{HRESULT, Interface, PCWSTR};

use crate::picture_slots::{SLOTS, Slots};

/// How the picture reaches the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Way {
    /// The window has not yet drawn a shared picture: the engine copies it as well.
    Untried,
    Shared,
    /// Sharing does not work here, for this reason, and is not tried again.
    Copy(String),
}

/// What the engine's context lends for one picture.
pub struct Lent {
    /// An `ID3D11Device`, with a reference that whoever takes this releases.
    pub device: *mut c_void,
    /// The DXGI share handle of the surface that holds the picture, on that device.
    pub share: *mut c_void,
}

/// What draws the engine's pictures.
///
/// # Safety
///
/// [`Source::lend`] gives only pointers that are what [`Lent`] says, and nothing draws into the
/// surface until `take` has returned.
pub unsafe trait Source {
    /// The size of the picture in pixels.
    fn picture_size(&self) -> (u32, u32);
    fn lend(&self, take: &mut dyn FnMut(Lent)) -> Result<(), String>;
}

// SAFETY: `with_unbound_surface` gives the context's own device, with a reference, and the
// share handle of its surface, which is not bound while `take` runs.
#[cfg(feature = "window")]
unsafe impl Source for servo::SoftwareRenderingContext {
    fn picture_size(&self) -> (u32, u32) {
        let size = servo::RenderingContext::size(self);
        (size.width, size.height)
    }

    fn lend(&self, take: &mut dyn FnMut(Lent)) -> Result<(), String> {
        self.with_unbound_surface(&mut |device, share| take(Lent { device, share }))
            .map_err(|error| format!("the engine's surface is not to be had: {error:?}"))
    }
}

/// The textures of one size, as the handles that the window opens them by.
struct Ring {
    number: u64,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    /// The graphics adapter that they are on.
    adapter: (u32, i32),
    textures: [OwnedHandle; SLOTS],
    written: OwnedHandle,
    released: OwnedHandle,
}

struct State {
    way: Way,
    ring: Option<Arc<Ring>>,
    slots: Slots,
    /// The window can no longer draw a shared picture, and has none copied: the engine is to
    /// give it one.
    wants_copy: bool,
}

/// What the engine and the window share.
pub struct Picture {
    state: Mutex<State>,
    /// Has the window look at the engine again.
    wake: Box<dyn Fn() + Send + Sync>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.debug_struct("Picture").finish_non_exhaustive()
    }
}

impl Picture {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Arc<Picture> {
        Arc::new(Picture {
            state: Mutex::new(State {
                way: Way::Untried,
                ring: None,
                slots: Slots::default(),
                wants_copy: false,
            }),
            wake: Box::new(wake),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn way(&self) -> Way {
        self.state().way.clone()
    }

    /// Whether the engine is to copy a picture although it has drawn nothing new. Says so once.
    pub fn take_wants_copy(&self) -> bool {
        std::mem::take(&mut self.state().wants_copy)
    }

    /// The engine has gone to another adapter: what failed before may work now.
    pub fn try_again(&self) {
        // Also where nothing has failed yet: the textures are the old adapter's, and a window
        // that opened them now would give up with nothing to try it again.
        let mut state = self.state();
        state.way = Way::Untried;
        state.ring = None;
        state.slots = Slots::default();
        state.wants_copy = true;
    }

    /// Sharing does not work: the copy is used from now on.
    pub fn give_up(&self, why: String) {
        {
            let mut state = self.state();
            if matches!(state.way, Way::Copy(_)) {
                return;
            }
            eprintln!("preck-shell: the page's picture is copied to the window: {why}");
            state.wants_copy = state.way == Way::Shared;
            state.way = Way::Copy(why);
            state.ring = None;
        }
        (self.wake)();
    }
}

/// The engine's side: Direct3D 11.
struct Device {
    device: ID3D11Device,
    context: ID3D11DeviceContext4,
    adapter: (u32, i32),
    /// The engine's surfaces, opened as textures, by their share handles.
    surfaces: HashMap<usize, ID3D11Texture2D>,
    size: (u32, u32),
    ring: Option<Textures>,
}

struct Textures {
    number: u64,
    format: DXGI_FORMAT,
    textures: Vec<ID3D11Texture2D>,
    written: ID3D11Fence,
    released: ID3D11Fence,
}

/// Copies the engine's pictures into the shared textures.
#[derive(Default)]
pub struct Sender {
    device: Option<Device>,
}

impl Sender {
    /// Hands the picture that `source` has drawn to the window. `false` if the window will not
    /// get it this way; the caller then copies it.
    pub fn send(&mut self, source: &dyn Source, picture: &Picture) -> bool {
        if matches!(picture.way(), Way::Copy(_)) {
            self.device = None;
            return false;
        }
        let size = source.picture_size();
        let mut result = Err("the engine lent no picture".to_string());
        let lent = source.lend(&mut |lent| result = self.copy(lent, size, picture));
        match lent.and(result) {
            Ok(()) => true,
            Err(why) => {
                picture.give_up(why);
                false
            },
        }
    }

    fn copy(&mut self, lent: Lent, size: (u32, u32), picture: &Picture) -> Result<(), String> {
        if lent.device.is_null() {
            return Err("the engine has no Direct3D 11 device".to_string());
        }
        // SAFETY: `Source` says that this is an `ID3D11Device` with a reference for us.
        let device = unsafe { ID3D11Device::from_raw(lent.device) };
        // A new device, after the old one was lost: everything of the old one goes. The old one
        // is held until then, so a new one has another address.
        if self.device.as_ref().is_none_or(|old| old.device != device) {
            self.device = Some(Device::new(device)?);
        }
        let device = self.device.as_mut().expect("just made");
        // A new size gives new surfaces, which can have the handles of old ones.
        if device.size != size {
            device.surfaces.clear();
            device.ring = None;
            device.size = size;
        }
        device.copy(lent.share, picture)
    }
}

impl Device {
    fn new(device: ID3D11Device) -> Result<Device, String> {
        let failed = |what, error: windows_d3d::core::Error| format!("{what}: {error}");
        // SAFETY: calls on a device that we hold; the results are checked.
        unsafe {
            let context = device
                .GetImmediateContext()
                .and_then(|context| context.cast::<ID3D11DeviceContext4>())
                .map_err(|error| failed("Direct3D 11 has no fences here", error))?;
            let adapter = device
                .cast::<IDXGIDevice>()
                .and_then(|device| device.GetAdapter())
                .and_then(|adapter| adapter.GetDesc())
                .map_err(|error| failed("the engine's adapter is not known", error))?;
            Ok(Device {
                adapter: identity(adapter.AdapterLuid),
                device,
                context,
                surfaces: HashMap::new(),
                size: (0, 0),
                ring: None,
            })
        }
    }

    fn copy(&mut self, share: *mut c_void, picture: &Picture) -> Result<(), String> {
        let failed = |what, error: windows_d3d::core::Error| format!("{what}: {error}");
        if !self.surfaces.contains_key(&(share as usize)) {
            let mut surface: Option<ID3D11Texture2D> = None;
            // SAFETY: `share` is the share handle of a surface on this device (`Source`).
            unsafe {
                self.device
                    .OpenSharedResource(HANDLE(share), &mut surface)
                    .map_err(|error| failed("the engine's surface cannot be opened", error))?;
            }
            let surface = surface.ok_or("the engine's surface cannot be opened")?;
            self.surfaces.insert(share as usize, surface);
        }
        let surface = self.surfaces[&(share as usize)].clone();
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `desc` is a local that the call fills.
        unsafe { surface.GetDesc(&mut desc) };

        // Also when the window dropped the textures' handles.
        let current = picture.state().ring.as_ref().map(|ring| ring.number);
        if self
            .ring
            .as_ref()
            .is_none_or(|ring| ring.format != desc.Format || Some(ring.number) != current)
        {
            self.new_ring(&desc, picture)?;
        }

        let (mut slot, free_after) = picture.state().slots.to_write();
        // ANGLE's surfaces are under a keyed mutex, which the engine has let go of.
        let mutex = surface.cast::<IDXGIKeyedMutex>().ok();
        // Waited for here and not on the card: a window that lost its device never sets its
        // fence, and a wait in the card's queue would then hang whatever reads from it. New
        // textures have nothing to wait for; a window that cannot open them gives up.
        let released = &self.ring.as_ref().expect("just made").released;
        if !window_lets_go(
            free_after,
            // SAFETY: a call that only reads.
            || unsafe { released.GetCompletedValue() },
            Duration::from_secs(1),
        ) {
            self.new_ring(&desc, picture)?;
            slot = picture.state().slots.to_write().0;
        }
        let ring = self.ring.as_ref().expect("just made");
        // SAFETY: all of these are objects of this device, which this thread alone uses (the
        // engine draws on it, and is not drawing now). The textures have one size and format.
        unsafe {
            if let Some(mutex) = &mutex {
                // The call's own answer: a time-out is a success code, which `?` would pass.
                lock_taken((Interface::vtable(mutex).AcquireSync)(
                    Interface::as_raw(mutex),
                    0,
                    1000,
                ))?;
            }
            self.context.CopyResource(&ring.textures[slot], &surface);
            if let Some(mutex) = &mutex {
                mutex
                    .ReleaseSync(0)
                    .map_err(|error| failed("the engine's surface cannot be let go", error))?;
            }
            let value = picture.state().slots.written(slot);
            self.context
                .Signal(&ring.written, value)
                .map_err(|error| failed("the engine's fence cannot be set", error))?;
            self.context.Flush();
        }
        Ok(())
    }

    /// Puts new textures and fences in the place of the old ones, for both sides.
    fn new_ring(
        &mut self,
        surface: &D3D11_TEXTURE2D_DESC,
        picture: &Picture,
    ) -> Result<(), String> {
        let (textures, ring) = self.make_ring(surface)?;
        let mut state = picture.state();
        state.ring = Some(Arc::new(ring));
        state.slots = Slots::default();
        self.ring = Some(textures);
        Ok(())
    }

    /// New textures like `surface`, and new fences.
    fn make_ring(&self, surface: &D3D11_TEXTURE2D_DESC) -> Result<(Textures, Ring), String> {
        static NUMBER: AtomicU64 = AtomicU64::new(1);
        let failed = |what, error: windows_d3d::core::Error| format!("{what}: {error}");
        let format = match surface.Format {
            DXGI_FORMAT_B8G8R8A8_UNORM => wgpu::TextureFormat::Bgra8Unorm,
            DXGI_FORMAT_R8G8B8A8_UNORM => wgpu::TextureFormat::Rgba8Unorm,
            other => return Err(format!("the engine's surface has the format {}", other.0)),
        };
        let desc = D3D11_TEXTURE2D_DESC {
            Width: surface.Width,
            Height: surface.Height,
            MipLevels: 1,
            ArraySize: 1,
            Format: surface.Format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0)
                as u32,
        };
        let mut textures = Vec::new();
        let mut handles = Vec::new();
        for _ in 0..SLOTS {
            let mut texture = None;
            // SAFETY: the description and the result are locals.
            unsafe {
                self.device
                    .CreateTexture2D(&desc, None, Some(&mut texture))
                    .map_err(|error| failed("no shared texture", error))?;
            }
            let texture = texture.ok_or("no shared texture")?;
            // SAFETY: the handle is a new one, which nothing else closes.
            let handle = unsafe {
                texture
                    .cast::<IDXGIResource1>()
                    .and_then(|resource| {
                        resource.CreateSharedHandle(
                            None,
                            DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0,
                            PCWSTR::null(),
                        )
                    })
                    .map(|handle| OwnedHandle::from_raw_handle(handle.0 as _))
                    .map_err(|error| failed("no handle for a shared texture", error))?
            };
            textures.push(texture);
            handles.push(handle);
        }
        let (written, written_handle) = self.fence()?;
        let (released, released_handle) = self.fence()?;
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        Ok((
            Textures {
                number,
                format: surface.Format,
                textures,
                written,
                released,
            },
            Ring {
                number,
                width: surface.Width,
                height: surface.Height,
                format,
                adapter: self.adapter,
                textures: handles.try_into().map_err(|_| "not three textures")?,
                written: written_handle,
                released: released_handle,
            },
        ))
    }

    fn fence(&self) -> Result<(ID3D11Fence, OwnedHandle), String> {
        const GENERIC_ALL: u32 = 0x1000_0000;
        let failed = |error: windows_d3d::core::Error| format!("no shared fence: {error}");
        let device = self.device.cast::<ID3D11Device5>().map_err(failed)?;
        let mut fence: Option<ID3D11Fence> = None;
        // SAFETY: the result is a local, and the handle a new one, which nothing else closes.
        unsafe {
            device
                .CreateFence(0, D3D11_FENCE_FLAG_SHARED, &mut fence)
                .map_err(failed)?;
            let fence = fence.ok_or("no shared fence")?;
            let handle = fence
                .CreateSharedHandle(None, GENERIC_ALL, PCWSTR::null())
                .map_err(failed)?;
            Ok((fence, OwnedHandle::from_raw_handle(handle.0 as _)))
        }
    }
}

/// What `IDXGIKeyedMutex::AcquireSync` answered: the lock is held after `S_OK` only.
fn lock_taken(answer: HRESULT) -> Result<(), String> {
    if answer == S_OK {
        Ok(())
    } else {
        Err(format!(
            "the engine's surface is not free: {:#010x}",
            answer.0
        ))
    }
}

/// Waits until `completed`, the value of the window's fence, has reached `value`. `false` if it
/// has not after `limit`.
fn window_lets_go(value: u64, completed: impl Fn() -> u64, limit: Duration) -> bool {
    let asked = Instant::now();
    while completed() < value {
        if asked.elapsed() >= limit {
            return false;
        }
        std::thread::yield_now();
    }
    true
}

fn identity(luid: LUID) -> (u32, i32) {
    (luid.LowPart, luid.HighPart)
}

fn handle(owned: &OwnedHandle) -> HANDLE {
    HANDLE(owned.as_raw_handle() as _)
}

/// The window's side of one [`Ring`]: Direct3D 12.
struct Opened {
    number: u64,
    /// The engine's side: gone when its window has closed or has new textures.
    ring: Weak<Ring>,
    textures: Vec<wgpu::BindGroup>,
    written: ID3D12Fence,
    released: ID3D12Fence,
}

/// The window's side: what `wgpu` keeps for [`Picture`] on one device. A new device, after a
/// lost one, gets a new one of these, which opens the textures again.
pub struct Pipeline {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    /// One for each window's textures: the windows share this.
    opened: Vec<Opened>,
    device: wgpu::Device,
    /// The fences of textures that are gone, which the card's queue may still have a wait or
    /// a signal on: kept until it has passed the value that was put behind them.
    retired: Vec<(ID3D12Fence, ID3D12Fence)>,
}

const SHADER: &str = r"
@group(0) @binding(0) var picture: texture_2d<f32>;

struct Corner {
    @builtin(position) position: vec4<f32>,
    @location(0) place: vec2<f32>,
}

// One triangle over all of the page's place. ANGLE writes the lowest row of the page first, so
// the picture is read from its bottom.
@vertex
fn corner(@builtin(vertex_index) index: u32) -> Corner {
    let x = f32((index << 1u) & 2u);
    let y = f32(index & 2u);
    return Corner(vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0), vec2<f32>(x, y));
}

@fragment
fn colour(corner: Corner) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(picture));
    let at = vec2<i32>(corner.place * size);
    return vec4<f32>(textureLoad(picture, at, 0).rgb, 1.0);
}
";

impl primitive::Pipeline for Pipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shared picture"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shared picture"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shared picture"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("shared picture"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("corner"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("colour"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            multiview: None,
            cache: None,
        });
        Pipeline {
            pipeline,
            layout,
            opened: Vec::new(),
            device: device.clone(),
            retired: Vec::new(),
        }
    }

    fn trim(&mut self) {
        self.retire_gone();
    }
}

impl Pipeline {
    fn open(&self, device: &wgpu::Device, ring: &Arc<Ring>) -> Result<Opened, String> {
        let failed = |what, error: windows_d3d::core::Error| format!("{what}: {error}");
        // SAFETY: the guard is only used for a reference of our own, and is gone before `wgpu`
        // is called again.
        let raw = unsafe { device.as_hal::<Dx12>() }
            .ok_or("the window is not drawn with Direct3D 12")?
            .raw_device()
            .clone();
        // SAFETY: a call that only reads.
        if identity(unsafe { raw.GetAdapterLuid() }) != ring.adapter {
            return Err("the window and the pages are on different graphics adapters".to_string());
        }
        let size = wgpu::Extent3d {
            width: ring.width,
            height: ring.height,
            depth_or_array_layers: 1,
        };
        let mut textures = Vec::new();
        for shared in &ring.textures {
            let mut resource: Option<ID3D12Resource> = None;
            // SAFETY: the handle is open, held by `ring`, and names a texture.
            unsafe {
                raw.OpenSharedHandle(handle(shared), &mut resource)
                    .map_err(|error| failed("Direct3D 12 cannot open a texture", error))?;
            }
            let resource = resource.ok_or("Direct3D 12 cannot open a texture")?;
            // SAFETY: the resource is a two-dimensional texture of this format and size, with
            // one level and one sample, made on this adapter, and the engine writes it before
            // the fence that the window waits for.
            let texture = unsafe {
                let texture = wgpu::hal::dx12::Device::texture_from_raw(
                    resource,
                    ring.format,
                    wgpu::TextureDimension::D2,
                    size,
                    1,
                    1,
                );
                device.create_texture_from_hal::<Dx12>(
                    texture,
                    &wgpu::TextureDescriptor {
                        label: Some("shared picture"),
                        size,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: ring.format,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    },
                )
            };
            // The bind group keeps the view, and the view the texture.
            textures.push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("shared picture"),
                layout: &self.layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &texture.create_view(&Default::default()),
                    ),
                }],
            }));
        }
        let fence = |shared: &OwnedHandle| {
            let mut fence: Option<ID3D12Fence> = None;
            // SAFETY: the handle is open, held by `ring`, and names a fence.
            unsafe { raw.OpenSharedHandle(handle(shared), &mut fence) }
                .map_err(|error| failed("Direct3D 12 cannot open a fence", error))?;
            fence.ok_or_else(|| "Direct3D 12 cannot open a fence".to_string())
        };
        Ok(Opened {
            number: ring.number,
            ring: Arc::downgrade(ring),
            textures,
            written: fence(&ring.written)?,
            released: fence(&ring.released)?,
        })
    }

    /// Lets go of the textures of engines that no longer have them.
    fn retire_gone(&mut self) {
        let mut index = 0;
        while index < self.opened.len() {
            if self.opened[index].ring.strong_count() > 0 {
                index += 1;
                continue;
            }
            // `wgpu` keeps the textures for as long as the card reads them; the fences are ours.
            let old = self.opened.swap_remove(index);
            // SAFETY: the guard is only used for the queue, and `wgpu` is not called meanwhile.
            let Some(dx12) = (unsafe { self.device.as_hal::<Dx12>() }) else {
                continue;
            };
            // SAFETY: a fence that we opened; this thread alone submits to the queue.
            if unsafe { dx12.raw_queue().Signal(&old.released, u64::MAX) }.is_ok() {
                self.retired.push((old.written, old.released));
            }
        }
        // A removed device answers with the same value.
        // SAFETY: a call that only reads.
        self.retired
            .retain(|(_, released)| unsafe { released.GetCompletedValue() } != u64::MAX);
    }

    /// How many sets of textures are open, and how many old fences are still kept.
    #[doc(hidden)]
    pub fn held(&self) -> (usize, usize) {
        (self.opened.len(), self.retired.len())
    }

    fn of(&self, number: u64) -> Option<&Opened> {
        self.opened.iter().find(|opened| opened.number == number)
    }

    /// Goes over to the newest picture, with the lock: what `wgpu` submits after this waits for
    /// the engine, and the engine waits for what was submitted before.
    fn take(&mut self, device: &wgpu::Device, picture: &Picture) -> Result<(), String> {
        let failed = |what, error: windows_d3d::core::Error| format!("{what}: {error}");
        self.retire_gone();
        let Some(ring) = picture.state().ring.clone() else {
            return Ok(());
        };
        if self.of(ring.number).is_none() {
            let opened = self.open(device, &ring)?;
            // A device that was lost may have taken with it a value that the engine waits for.
            let released = picture.state().slots.released();
            // SAFETY: a fence that we opened.
            unsafe { opened.released.Signal(released) }
                .map_err(|error| failed("the window's fence cannot be set", error))?;
            self.opened.push(opened);
        }
        let opened = self.of(ring.number).expect("just made");
        let Some(taken) = picture.state().slots.take() else {
            return Ok(());
        };
        // SAFETY: as above; nothing else submits to the queue meanwhile, as `wgpu` and this
        // are on the window's thread.
        unsafe {
            let dx12 = device
                .as_hal::<Dx12>()
                .ok_or("the window is not drawn with Direct3D 12")?;
            let queue = dx12.raw_queue();
            if let Some(value) = taken.release {
                queue
                    .Signal(&opened.released, value)
                    .map_err(|error| failed("the window's fence cannot be set", error))?;
            }
            queue
                .Wait(&opened.written, taken.wait_for)
                .map_err(|error| failed("the engine's fence cannot be waited for", error))?;
        }
        Ok(())
    }
}

/// The page's picture, as the window draws it.
#[derive(Debug)]
pub struct Drawing(pub Arc<Picture>);

impl primitive::Primitive for Drawing {
    type Pipeline = Pipeline;

    fn prepare(
        &self,
        pipeline: &mut Pipeline,
        device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _bounds: &iced::Rectangle,
        _viewport: &Viewport,
    ) {
        if matches!(self.0.way(), Way::Copy(_)) {
            return;
        }
        match pipeline.take(device, &self.0) {
            Ok(()) => {
                let mut state = self.0.state();
                if state.way == Way::Untried && state.slots.shown().is_some() {
                    eprintln!("preck-shell: the page's picture is shared with the window");
                    state.way = Way::Shared;
                }
            },
            Err(why) => self.0.give_up(why),
        }
    }

    fn draw(&self, pipeline: &Pipeline, pass: &mut wgpu::RenderPass<'_>) -> bool {
        let shown = {
            let state = self.0.state();
            let number = state.ring.as_ref().map(|ring| ring.number);
            state.slots.shown().zip(number)
        };
        if let Some((slot, number)) = shown &&
            let Some(opened) = pipeline.of(number)
        {
            pass.set_pipeline(&pipeline.pipeline);
            pass.set_bind_group(0, &opened.textures[slot], &[]);
            pass.draw(0..3, 0..1);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_out_is_not_a_lock() {
        use windows_d3d::Win32::Foundation::{WAIT_ABANDONED, WAIT_TIMEOUT};

        assert_eq!(lock_taken(S_OK), Ok(()));
        for answer in [WAIT_TIMEOUT.0, WAIT_ABANDONED.0] {
            assert!(lock_taken(HRESULT(answer as i32)).is_err(), "{answer:#x}");
        }
    }

    #[test]
    fn a_window_that_never_lets_go_is_not_waited_for_for_ever() {
        let limit = Duration::from_millis(20);
        assert!(window_lets_go(2, || 2, limit));
        assert!(!window_lets_go(3, || 2, limit));
    }

    fn ring_number(picture: &Picture) -> Option<u64> {
        picture.state().ring.as_ref().map(|ring| ring.number)
    }

    #[cfg(feature = "window")]
    #[test]
    fn textures_that_the_window_never_lets_go_are_replaced() {
        let context = servo::SoftwareRenderingContext::new(dpi::PhysicalSize::new(64, 32))
            .expect("the engine's context");
        let picture = Picture::new(|| {});
        let mut sender = Sender::default();
        // The window's takes, with no window: its fence is never set.
        for _ in 0..2 {
            assert!(sender.send(&context, &picture), "{:?}", picture.way());
            picture.state().slots.take();
        }
        let old = ring_number(&picture);
        assert!(sender.send(&context, &picture), "{:?}", picture.way());
        assert_ne!(ring_number(&picture), old);
        assert_eq!(picture.way(), Way::Untried);
    }

    #[cfg(feature = "window")]
    #[test]
    fn another_adapter_drops_textures_that_have_not_failed_yet() {
        let context = servo::SoftwareRenderingContext::new(dpi::PhysicalSize::new(64, 32))
            .expect("the engine's context");
        let picture = Picture::new(|| {});
        assert!(Sender::default().send(&context, &picture));
        picture.state().way = Way::Shared;
        picture.try_again();
        assert_eq!(picture.way(), Way::Untried);
        assert_eq!(ring_number(&picture), None);
        assert!(picture.take_wants_copy());
    }
}
