// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a draw reads, and what transform feedback writes of it, checked before the draw reaches
//! the graphics driver (#1064 and #1580,
//! `docs/design/process-broker/1064-what-a-webgl-draw-reads.md`).
//!
//! WebGL says which draws are an error because of the buffers that they read, and the same draws
//! are to be refused with every driver. So this file knows, for each context, how long every
//! buffer is, what is bound where and what the program in use reads. It has its own copy of the
//! indices, because the highest index of a draw says which vertices the draw reads.
//!
//! The commands come from a content process, so nothing here relies on what the script checks. A
//! command that GL would refuse must not change what is known here either: such a command is not
//! passed on, or GL is asked whether it took it.
#![expect(unsafe_code)]

use std::cell::Cell;
use std::num::NonZeroU32;
use std::rc::Rc;

use glow::{
    self as gl, Context as Gl, HasContext, NativeBuffer, NativeTransformFeedback, NativeVertexArray,
};
use log::{debug, warn};
use rustc_hash::FxHashMap;
use servo_canvas_traits::webgl::{
    GLLimits, ProgramLinkInfo, WebGLBufferId, WebGLProgramId, WebGLVersion, WebGLVertexArrayId,
    attribute_columns, is_webgl_buffer_target, vertex_bytes, vertices_in_buffer,
};

/// How many ranges of one index buffer are remembered. A page that draws more of them than this
/// between two changes of the buffer has them read again.
const MOST_REMEMBERED_RANGES: usize = 16_384;

/// The longest buffer. GL is given the offsets of a draw as signed 32-bit numbers, so an offset
/// further on would be another place there than here.
const MOST_BYTES: usize = i32::MAX as usize;

/// The attributes that a program reads are a set of 64 bits. No driver has as many.
const MOST_ATTRIBUTES: u32 = 64;

/// What the indices of one draw name.
#[derive(Clone, Copy, Debug, PartialEq)]
struct IndexRange {
    /// The highest index that is not the restart index.
    highest: Option<u32>,
    /// The restart index, the highest number of the type, if it is among them.
    restart: Option<u32>,
}

/// The bytes of an index buffer, as GL has them.
#[derive(Debug, Default)]
struct IndexData {
    bytes: Vec<u8>,
    /// By count, type and offset. Emptied by every change of the bytes.
    ranges: FxHashMap<(i32, u32, u32), IndexRange>,
}

impl IndexData {
    fn replace(&mut self, bytes: &[u8]) {
        self.ranges.clear();
        self.bytes = bytes.to_vec();
    }

    fn write(&mut self, offset: usize, bytes: &[u8]) {
        self.ranges.clear();
        if let Some(room) = offset
            .checked_add(bytes.len())
            .and_then(|end| self.bytes.get_mut(offset..end))
        {
            room.copy_from_slice(bytes);
        }
    }

    /// What `count` indices of `type_` at `offset` name; `None` if they are not in the buffer.
    fn range(&mut self, count: i32, type_: u32, offset: u32) -> Option<IndexRange> {
        let key = (count, type_, offset);
        if let Some(range) = self.ranges.get(&key) {
            return Some(*range);
        }
        let size = match type_ {
            gl::UNSIGNED_BYTE => 1,
            gl::UNSIGNED_SHORT => 2,
            gl::UNSIGNED_INT => 4,
            _ => return None,
        };
        // GL takes the offset as a signed 32-bit number.
        let start = usize::try_from(i32::try_from(offset).ok()?).ok()?;
        if !start.is_multiple_of(size) {
            return None;
        }
        let len = usize::try_from(count).ok()?.checked_mul(size)?;
        let bytes = self.bytes.get(start..start.checked_add(len)?)?;
        let range = match size {
            1 => read_indices(bytes.iter().map(|byte| u32::from(*byte)), u8::MAX.into()),
            2 => read_indices(
                bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|index| u32::from(u16::from_ne_bytes(*index))),
                u16::MAX.into(),
            ),
            _ => read_indices(
                bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|index| u32::from_ne_bytes(*index)),
                u32::MAX,
            ),
        };
        if self.ranges.len() >= MOST_REMEMBERED_RANGES {
            self.ranges.clear();
        }
        self.ranges.insert(key, range);
        Some(range)
    }
}

/// One pass over the indices of a range.
fn read_indices(indices: impl Iterator<Item = u32>, restart: u32) -> IndexRange {
    let (highest, restarts, others) =
        indices.fold((0, false, false), |(highest, restarts, others), index| {
            let is_restart = index == restart;
            (
                highest.max(if is_restart { 0 } else { index }),
                restarts | is_restart,
                others | !is_restart,
            )
        });
    IndexRange {
        highest: others.then_some(highest),
        restart: restarts.then_some(restart),
    }
}

/// The WebGL buffer type: a buffer that has held indices never holds anything else, and the other
/// way round (<https://registry.khronos.org/webgl/specs/latest/2.0/#5.1>). So the indices of a
/// draw change only through the commands that this file sees, and never by what GL itself writes
/// (the pixels of a read, or transform feedback).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Indices,
    OtherData,
}

#[derive(Debug)]
struct Buffer {
    native: NativeBuffer,
    /// Set by the first target that the buffer is bound to.
    kind: Option<Kind>,
    len: u64,
    /// Empty for [`Kind::OtherData`].
    indices: IndexData,
}

impl Buffer {
    /// Whether the buffer may be bound to `target`. The first target decides what it is.
    fn may_be_bound_to(&mut self, target: u32) -> bool {
        let asked = match target {
            gl::ELEMENT_ARRAY_BUFFER => Kind::Indices,
            gl::COPY_READ_BUFFER | gl::COPY_WRITE_BUFFER => self.kind.unwrap_or(Kind::OtherData),
            _ => Kind::OtherData,
        };
        *self.kind.get_or_insert(asked) == asked
    }
}

/// One attribute of a vertex array.
#[derive(Clone, Copy, Debug, Default)]
struct Attribute {
    enabled: bool,
    buffer: Option<WebGLBufferId>,
    bytes: u32,
    stride: u32,
    offset: u32,
    divisor: u32,
}

#[derive(Debug, Default)]
struct VertexArray {
    elements: Option<WebGLBufferId>,
    attributes: Vec<Attribute>,
}

/// Whether WebGL has attributes of `type_`. Desktop GL has more, such as matrices of doubles.
fn is_webgl_attribute_type(type_: u32) -> bool {
    matches!(
        type_,
        gl::FLOAT |
            gl::FLOAT_VEC2 |
            gl::FLOAT_VEC3 |
            gl::FLOAT_VEC4 |
            gl::INT |
            gl::INT_VEC2 |
            gl::INT_VEC3 |
            gl::INT_VEC4 |
            gl::UNSIGNED_INT |
            gl::UNSIGNED_INT_VEC2 |
            gl::UNSIGNED_INT_VEC3 |
            gl::UNSIGNED_INT_VEC4
    ) || attribute_columns(type_) > 1
}

#[derive(Debug)]
struct UniformBlock {
    size: u64,
    binding: Cell<u32>,
}

/// What a linked program reads.
#[derive(Debug)]
struct Program {
    /// One bit for each attribute.
    attributes: u64,
    uniform_blocks: Vec<UniformBlock>,
    /// The bytes that transform feedback writes for one vertex, for each buffer that it writes
    /// to. `None` if that is not known.
    captured: Option<Rc<[u64]>>,
}

/// The bytes of a varying of `type_` that transform feedback captures. Desktop GL has more, such
/// as `gl_SkipComponents1`, which have no size here.
fn captured_bytes(type_: u32) -> Option<u64> {
    let components = match type_ {
        gl::FLOAT | gl::INT | gl::UNSIGNED_INT => 1,
        gl::FLOAT_VEC2 | gl::INT_VEC2 | gl::UNSIGNED_INT_VEC2 => 2,
        gl::FLOAT_VEC3 | gl::INT_VEC3 | gl::UNSIGNED_INT_VEC3 => 3,
        gl::FLOAT_VEC4 | gl::INT_VEC4 | gl::UNSIGNED_INT_VEC4 | gl::FLOAT_MAT2 => 4,
        gl::FLOAT_MAT2x3 | gl::FLOAT_MAT3x2 => 6,
        gl::FLOAT_MAT2x4 | gl::FLOAT_MAT4x2 => 8,
        gl::FLOAT_MAT3 => 9,
        gl::FLOAT_MAT3x4 | gl::FLOAT_MAT4x3 => 12,
        gl::FLOAT_MAT4 => 16,
        _ => return None,
    };
    Some(components * 4)
}

/// [`Program::captured`] of a program that has just been linked.
fn captured_by(gl: &Gl, id: WebGLProgramId, info: &ProgramLinkInfo) -> Option<Rc<[u64]>> {
    let varyings = (0..info.transform_feedback_length.max(0).unsigned_abs())
        .map(|index| {
            let varying = unsafe { gl.get_transform_feedback_varying(id.glow(), index) }?;
            let size = u64::try_from(varying.size).ok().filter(|size| *size > 0)?;
            captured_bytes(varying.tftype)?.checked_mul(size)
        })
        .collect::<Option<Vec<_>>>()?;
    if varyings.is_empty() {
        return None;
    }
    if info.transform_feedback_mode.unsigned_abs() == gl::SEPARATE_ATTRIBS {
        return Some(varyings.into());
    }
    Some([varyings.iter().sum()].into())
}

impl Program {
    fn new(info: &ProgramLinkInfo) -> Program {
        let mut attributes = 0;
        for attribute in &info.active_attribs {
            let Some(location) = attribute.location else {
                // GL counts these two itself. Any other input without a location is one of desktop
                // GL's own, which can stand for an attribute.
                if !attribute.name.starts_with("gl_VertexID") &&
                    !attribute.name.starts_with("gl_InstanceID")
                {
                    attributes = u64::MAX;
                }
                continue;
            };
            // How many attributes another type takes is not known here.
            if !is_webgl_attribute_type(attribute.type_) {
                attributes = u64::MAX;
                continue;
            }
            let columns = attribute_columns(attribute.type_)
                .saturating_mul(attribute.size.max(1).unsigned_abs());
            for index in location..location.saturating_add(columns).min(MOST_ATTRIBUTES) {
                attributes |= 1 << index;
            }
        }
        Program {
            attributes,
            captured: None,
            uniform_blocks: info
                .active_uniform_blocks
                .iter()
                .map(|block| UniformBlock {
                    size: block.size.max(0).unsigned_abs().into(),
                    binding: Cell::new(block.binding),
                })
                .collect(),
        }
    }

    fn reads_attribute(&self, index: usize) -> bool {
        u32::try_from(index)
            .ok()
            .and_then(|index| self.attributes.checked_shr(index))
            .is_some_and(|attributes| attributes & 1 == 1)
    }
}

/// The part of a buffer that an indexed binding of uniform buffers or of transform feedback
/// names.
#[derive(Clone, Copy, Debug)]
struct IndexedBinding {
    buffer: WebGLBufferId,
    offset: u64,
    /// `u64::MAX` for the whole buffer, however long it is when a draw uses it.
    size: u64,
}

/// What this thread knows of one transform feedback object.
#[derive(Debug, Default)]
struct TransformFeedback {
    bindings: FxHashMap<u32, IndexedBinding>,
    /// `Some` while it is active.
    capture: Option<Capture>,
}

/// An active transform feedback.
#[derive(Debug)]
struct Capture {
    paused: bool,
    /// The primitives that it was begun with.
    mode: u32,
    /// The program that it was begun with, and [`Program::captured`] of it then. The latter is
    /// `None`, and no vertex has room, once the name stands for something else.
    program: Option<WebGLProgramId>,
    captured: Option<Rc<[u64]>>,
    /// The vertices that fitted into the buffers when it was begun: a driver may have taken their
    /// sizes then.
    room: u64,
    written: u64,
}

/// The vertices that a draw names.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Vertices {
    Range { mode: u32, first: i32, count: i32 },
    Indexed { count: i32, type_: u32, offset: u32 },
}

/// `glPrimitiveRestartIndex`, which `glow` does not have.
pub(crate) type SetRestartIndex = unsafe extern "system" fn(u32);

/// How GL is told that the highest number of the type of the indices names no vertex but starts a
/// new primitive.
#[derive(Debug, Default)]
enum Restart {
    /// It is not told: in WebGL 1 that number is an index like the others.
    #[default]
    Never,
    /// `PRIMITIVE_RESTART_FIXED_INDEX` is enabled.
    Fixed,
    /// A desktop GL older than 4.3 has only `PRIMITIVE_RESTART`, for one number whatever the type
    /// of the indices. It is enabled for the draws that have the number, and for no other: 255
    /// starts nothing among indices of 16 bits.
    ByNumber {
        set_index: SetRestartIndex,
        enabled: bool,
    },
}

impl Restart {
    /// For a new WebGL 2 context, which must be current.
    fn new(gl: &Gl, set_index: Option<SetRestartIndex>) -> Restart {
        let has_fixed = unsafe {
            succeeds(gl, "Enable(PRIMITIVE_RESTART_FIXED_INDEX)", || {
                gl.enable(gl::PRIMITIVE_RESTART_FIXED_INDEX)
            })
        };
        match set_index {
            _ if has_fixed => Restart::Fixed,
            Some(set_index) => Restart::ByNumber {
                set_index,
                enabled: false,
            },
            None => Restart::Never,
        }
    }

    /// Make GL ready for a draw that has the restart index `index` among its indices, or has none.
    /// Returns whether GL starts a new primitive there; if not, the number names a vertex.
    fn prepare(&mut self, gl: &Gl, index: Option<u32>) -> bool {
        match self {
            Restart::Never => false,
            // Another process can disable it.
            Restart::Fixed => {
                index.is_some() && unsafe { gl.is_enabled(gl::PRIMITIVE_RESTART_FIXED_INDEX) }
            },
            Restart::ByNumber { set_index, enabled } => {
                if let Some(index) = index {
                    unsafe {
                        set_index(index);
                        gl.enable(gl::PRIMITIVE_RESTART);
                    }
                } else if *enabled {
                    unsafe { gl.disable(gl::PRIMITIVE_RESTART) };
                }
                *enabled = index.is_some();
                *enabled
            },
        }
    }
}

/// What this thread knows of the buffers, vertex arrays and programs of one context.
#[derive(Debug, Default)]
pub(crate) struct DrawState {
    /// By numbers that this thread hands out. GL uses the name of a deleted buffer again, also
    /// while a vertex array still holds the old buffer; none of these numbers is used twice.
    buffers: FxHashMap<WebGLBufferId, Buffer>,
    last_buffer: u32,
    /// What is bound to each target but `ELEMENT_ARRAY_BUFFER`, which each vertex array has.
    bound: FxHashMap<u32, WebGLBufferId>,
    uniform_bindings: FxHashMap<u32, IndexedBinding>,
    /// By GL's name; 0 is the default one.
    transform_feedbacks: FxHashMap<u32, TransformFeedback>,
    transform_feedback: u32,
    /// Whether GL says if transform feedback is active. A desktop GL older than 4.0 may not.
    knows_active_feedback: bool,
    /// `None` is GL's own vertex array 0.
    vertex_arrays: FxHashMap<Option<NativeVertexArray>, VertexArray>,
    default_vertex_array: Option<NativeVertexArray>,
    vertex_array: Option<NativeVertexArray>,
    programs: FxHashMap<WebGLProgramId, Rc<Program>>,
    program_in_use: Option<WebGLProgramId>,
    /// What the program in use reads. `None` after a link of it that failed: WebGL refuses the
    /// draws then, where GL goes on with what was linked before.
    executable: Option<Rc<Program>>,
    max_attributes: u32,
    max_uniform_bindings: u32,
    uniform_offset_alignment: u32,
    max_element_index: u32,
    restart: Restart,
    refused: bool,
}

/// Make `call`, and say whether GL took it.
///
/// # Safety
/// The context of `gl` must be current, and `call` sound.
pub(crate) unsafe fn succeeds(gl: &Gl, name: &str, call: impl FnOnce()) -> bool {
    // An error that is still there would be taken for one of this call. GL can keep several, and
    // a context that is lost answers with one for ever.
    for _ in 0..8 {
        if unsafe { gl.get_error() } == gl::NO_ERROR {
            break;
        }
    }
    call();
    let error = unsafe { gl.get_error() };
    if error != gl::NO_ERROR {
        warn!("{name}: GL refused it with error {error:#x}");
    }
    error == gl::NO_ERROR
}

impl DrawState {
    /// For a new context, which must be current. `default_vertex_array` is bound in it, and
    /// `set_restart_index` is a function of it.
    pub(crate) fn new(
        gl: &Gl,
        version: WebGLVersion,
        limits: &GLLimits,
        default_vertex_array: Option<NativeVertexArray>,
        set_restart_index: Option<SetRestartIndex>,
    ) -> DrawState {
        let is_webgl2 = version == WebGLVersion::WebGL2;
        // WebGL 2 behaves as if it were always enabled, and GL starts with it disabled.
        let restart = if is_webgl2 {
            Restart::new(gl, set_restart_index)
        } else {
            Restart::Never
        };
        let knows_active_feedback = is_webgl2 &&
            unsafe {
                succeeds(gl, "GetBooleanv(TRANSFORM_FEEDBACK_ACTIVE)", || {
                    gl.get_parameter_bool(gl::TRANSFORM_FEEDBACK_ACTIVE);
                })
            };
        let max_element_index = if is_webgl2 {
            u32::try_from(limits.max_element_index).unwrap_or(u32::MAX)
        } else {
            u32::MAX
        };
        let mut state = DrawState {
            default_vertex_array,
            vertex_array: default_vertex_array,
            max_attributes: limits.max_vertex_attribs.min(MOST_ATTRIBUTES),
            max_uniform_bindings: limits.max_uniform_buffer_bindings,
            uniform_offset_alignment: limits.uniform_buffer_offset_alignment.max(1),
            max_element_index,
            restart,
            knows_active_feedback,
            ..Default::default()
        };
        state.add_vertex_array(None);
        state.add_vertex_array(default_vertex_array);
        state
    }

    // Buffers

    pub(crate) fn create_buffer(&mut self, gl: &Gl) -> Option<WebGLBufferId> {
        let number = self.last_buffer.checked_add(1)?;
        let id = WebGLBufferId::maybe_new(number)?;
        let native = unsafe { gl.create_buffer() }.ok()?;
        self.last_buffer = number;
        self.buffers.insert(
            id,
            Buffer {
                native,
                kind: None,
                len: 0,
                indices: IndexData::default(),
            },
        );
        Some(id)
    }

    /// What still names the buffer afterwards (a binding, an attribute) names nothing: its number
    /// is not used again.
    pub(crate) fn delete_buffer(&mut self, gl: &Gl, id: WebGLBufferId) {
        if let Some(buffer) = self.buffers.remove(&id) {
            unsafe { gl.delete_buffer(buffer.native) };
        }
    }

    /// The buffer that is bound to `target`.
    fn bound_to(&self, target: u32) -> Option<WebGLBufferId> {
        let id = if target == gl::ELEMENT_ARRAY_BUFFER {
            self.vertex_arrays.get(&self.vertex_array)?.elements?
        } else {
            *self.bound.get(&target)?
        };
        self.buffers.contains_key(&id).then_some(id)
    }

    fn note_bound(&mut self, target: u32, id: Option<WebGLBufferId>) {
        if target == gl::ELEMENT_ARRAY_BUFFER {
            if let Some(vertex_array) = self.vertex_arrays.get_mut(&self.vertex_array) {
                vertex_array.elements = id;
            }
        } else if let Some(id) = id {
            self.bound.insert(target, id);
        } else {
            self.bound.remove(&target);
        }
    }

    /// GL's name of the buffer `id` if it may be bound to `target`. `Some(None)` is no buffer.
    fn native_for(
        &mut self,
        target: u32,
        id: Option<WebGLBufferId>,
    ) -> Option<Option<NativeBuffer>> {
        if !is_webgl_buffer_target(target) {
            warn!("WebGL binds no buffer to {target:#x}");
            return None;
        }
        let Some(id) = id else {
            return Some(None);
        };
        if let Some(buffer) = self.buffers.get_mut(&id) &&
            buffer.may_be_bound_to(target)
        {
            return Some(Some(buffer.native));
        }
        warn!("{id:?} is no buffer that can be bound to {target:#x}");
        None
    }

    pub(crate) fn bind_buffer(&mut self, gl: &Gl, target: u32, id: Option<WebGLBufferId>) {
        let Some(native) = self.native_for(target, id) else {
            return;
        };
        unsafe { gl.bind_buffer(target, native) };
        self.note_bound(target, id);
    }

    /// `BindBufferBase`, and `BindBufferRange` if there is a `range`: an offset and a size.
    pub(crate) fn bind_indexed_buffer(
        &mut self,
        gl: &Gl,
        target: u32,
        index: u32,
        id: Option<WebGLBufferId>,
        range: Option<(i64, i64)>,
    ) {
        if !matches!(target, gl::UNIFORM_BUFFER | gl::TRANSFORM_FEEDBACK_BUFFER) {
            warn!("WebGL has no indexed buffers at {target:#x}");
            return;
        }
        // GL takes both as 32-bit numbers. No buffer is longer than that, so a larger size means
        // the same as the largest; another offset would be another place.
        let range = match range {
            Some((offset, size)) => {
                let size = i32::try_from(size.min(i32::MAX.into()));
                let (Ok(offset), Ok(size)) = (i32::try_from(offset), size) else {
                    warn!("BindBufferRange: no buffer has a range at {offset}");
                    return;
                };
                Some((offset, size))
            },
            None => None,
        };
        if target == gl::UNIFORM_BUFFER {
            // GL refuses the rest, and would then keep a binding that is not the one noted below.
            let is_taken = index < self.max_uniform_bindings &&
                range.is_none_or(|(offset, size)| {
                    offset >= 0 &&
                        offset
                            .unsigned_abs()
                            .is_multiple_of(self.uniform_offset_alignment) &&
                        (size > 0 || id.is_none())
                });
            if !is_taken {
                warn!("GL has no uniform buffer binding {index} with the range {range:?}");
                return;
            }
        }
        let Some(native) = self.native_for(target, id) else {
            return;
        };
        // https://searchfox.org/mozilla-central/rev/13b081a62d3f3e3e3120f95564529257b0bf451c/dom/canvas/WebGLContextBuffers.cpp#208-210
        // BindBufferBase/Range will fail (on some drivers) if the buffer name has
        // never been bound. (GenBuffers makes a name, but BindBuffer initializes
        // that name as a real buffer object)
        let is_taken = unsafe {
            succeeds(gl, "BindBufferBase or BindBufferRange", || {
                gl.bind_buffer(target, native);
                gl.bind_buffer(target, None);
                match range {
                    Some((offset, size)) => {
                        gl.bind_buffer_range(target, index, native, offset, size)
                    },
                    None => gl.bind_buffer_base(target, index, native),
                }
            })
        };
        // A desktop GL older than 4.2 refuses a range that goes beyond the buffer, for example.
        // No draw is made then that reads the binding that it still has.
        let id = id.filter(|_| is_taken);
        self.note_bound(target, id);
        let bindings = if target == gl::UNIFORM_BUFFER {
            &mut self.uniform_bindings
        } else {
            &mut self
                .transform_feedbacks
                .entry(self.transform_feedback)
                .or_default()
                .bindings
        };
        let Some(buffer) = id else {
            bindings.remove(&index);
            return;
        };
        let (offset, size) = range.map_or((0, u64::MAX), |(offset, size)| {
            (offset.unsigned_abs().into(), size.unsigned_abs().into())
        });
        bindings.insert(
            index,
            IndexedBinding {
                buffer,
                offset,
                size,
            },
        );
    }

    pub(crate) fn buffer_data(&mut self, gl: &Gl, target: u32, data: &[u8], usage: u32) {
        let Some(buffer) = self
            .bound_to(target)
            .and_then(|id| self.buffers.get_mut(&id))
        else {
            warn!("BufferData: no buffer is bound to {target:#x}");
            return;
        };
        let native = buffer.native;
        let is_taken = data.len() <= MOST_BYTES &&
            unsafe {
                succeeds(gl, "BufferData", || {
                    // Drivers differ in whether a transform feedback object has a binding of its
                    // own.
                    gl.bind_buffer(target, Some(native));
                    gl.buffer_data_u8_slice(target, data, usage)
                })
            };
        // Where GL had no memory for it, it does not say what the buffer holds.
        let data = if is_taken { data } else { &[] };
        buffer.len = data.len() as u64;
        if buffer.kind == Some(Kind::Indices) {
            buffer.indices.replace(data);
        }
    }

    pub(crate) fn buffer_sub_data(&mut self, gl: &Gl, target: u32, offset: isize, data: &[u8]) {
        let Some(buffer) = self
            .bound_to(target)
            .and_then(|id| self.buffers.get_mut(&id))
        else {
            warn!("BufferSubData: no buffer is bound to {target:#x}");
            return;
        };
        let is_inside = u64::try_from(offset)
            .is_ok_and(|offset| offset.saturating_add(data.len() as u64) <= buffer.len);
        let Some(place) = i32::try_from(offset).ok().filter(|_| is_inside) else {
            warn!(
                "BufferSubData: {} bytes at {offset} are not in the buffer",
                data.len()
            );
            return;
        };
        let write = || unsafe { gl.buffer_sub_data_u8_slice(target, place, data) };
        // Nothing is kept of other data, so GL is not asked about it.
        if buffer.kind != Some(Kind::Indices) {
            write();
        } else if unsafe { succeeds(gl, "BufferSubData", write) } {
            buffer.indices.write(offset.unsigned_abs(), data);
        }
    }

    pub(crate) fn copy_buffer_sub_data(
        &mut self,
        gl: &Gl,
        (source, destination): (u32, u32),
        (source_offset, destination_offset): (i64, i64),
        size: i64,
    ) {
        let (Some(from_id), Some(to_id)) = (self.bound_to(source), self.bound_to(destination))
        else {
            warn!("CopyBufferSubData: no buffer is bound to {source:#x} or {destination:#x}");
            return;
        };
        let (Ok(from), Ok(to), Ok(len)) = (
            i32::try_from(source_offset),
            i32::try_from(destination_offset),
            i32::try_from(size),
        ) else {
            warn!("CopyBufferSubData: no buffer is as long");
            return;
        };
        let kind_with = |id: WebGLBufferId, start: i32| {
            self.buffers
                .get(&id)
                .filter(|buffer| {
                    start >= 0 &&
                        len >= 0 &&
                        u64::from(start.unsigned_abs()) + u64::from(len.unsigned_abs()) <=
                            buffer.len
                })?
                .kind
        };
        let kind = kind_with(from_id, from);
        if kind.is_none() || kind != kind_with(to_id, to) {
            warn!("CopyBufferSubData: a range outside of its buffer, or indices and other data");
            return;
        }
        let is_taken = unsafe {
            succeeds(gl, "CopyBufferSubData", || {
                gl.copy_buffer_sub_data(source, destination, from, to, len)
            })
        };
        if !is_taken || kind != Some(Kind::Indices) {
            return;
        }
        let start = from.unsigned_abs() as usize;
        let copied = self
            .buffers
            .get(&from_id)
            .and_then(|buffer| {
                buffer
                    .indices
                    .bytes
                    .get(start..start + len.unsigned_abs() as usize)
            })
            .map(<[u8]>::to_vec);
        if let Some((copied, buffer)) = copied.zip(self.buffers.get_mut(&to_id)) {
            buffer.indices.write(to.unsigned_abs() as usize, &copied);
        }
    }

    // Vertex arrays

    fn add_vertex_array(&mut self, id: Option<NativeVertexArray>) {
        let attributes = vec![Attribute::default(); self.max_attributes as usize];
        self.vertex_arrays.insert(
            id,
            VertexArray {
                elements: None,
                attributes,
            },
        );
    }

    pub(crate) fn vertex_array_created(&mut self, id: WebGLVertexArrayId) {
        self.add_vertex_array(Some(id.glow()));
    }

    pub(crate) fn delete_vertex_array(&mut self, gl: &Gl, id: WebGLVertexArrayId) {
        let native = Some(id.glow());
        if native == self.default_vertex_array || self.vertex_arrays.remove(&native).is_none() {
            warn!("DeleteVertexArray: {id:?} is not the page's");
            return;
        }
        unsafe { gl.delete_vertex_array(id.glow()) };
        // GL would go on with its vertex array 0, which not every context can use.
        if self.vertex_array == native {
            self.bind_vertex_array(gl, None);
        }
    }

    pub(crate) fn bind_vertex_array(&mut self, gl: &Gl, id: Option<WebGLVertexArrayId>) {
        let native = id
            .map(WebGLVertexArrayId::glow)
            .or(self.default_vertex_array);
        if !self.vertex_arrays.contains_key(&native) {
            warn!("BindVertexArray: there is no {id:?}");
            return;
        }
        unsafe { gl.bind_vertex_array(native) };
        self.vertex_array = native;
    }

    fn attribute(&mut self, index: u32) -> Option<&mut Attribute> {
        self.vertex_arrays
            .get_mut(&self.vertex_array)?
            .attributes
            .get_mut(index as usize)
    }

    pub(crate) fn enable_attribute(&mut self, gl: &Gl, index: u32, enabled: bool) {
        let Some(attribute) = self.attribute(index) else {
            warn!("There is no vertex attribute {index}");
            return;
        };
        attribute.enabled = enabled;
        if enabled {
            unsafe { gl.enable_vertex_attrib_array(index) };
        } else {
            unsafe { gl.disable_vertex_attrib_array(index) };
        }
    }

    pub(crate) fn set_divisor(&mut self, gl: &Gl, index: u32, divisor: u32) {
        let Some(attribute) = self.attribute(index) else {
            warn!("There is no vertex attribute {index}");
            return;
        };
        attribute.divisor = divisor;
        unsafe { gl.vertex_attrib_divisor(index, divisor) };
    }

    /// `VertexAttribPointer` and its relatives; `call` is the one that is made. Without a buffer
    /// bound to `ARRAY_BUFFER`, an offset other than 0 is an address of this process's memory in a
    /// compatibility context (check 34). The strides are the ones that WebGL allows.
    pub(crate) fn set_pointer(
        &mut self,
        gl: &Gl,
        index: u32,
        (components, type_): (i32, u32),
        stride: i32,
        offset: u32,
        call: impl FnOnce(),
    ) {
        let buffer = self.bound_to(gl::ARRAY_BUFFER);
        let bytes = vertex_bytes(type_, components);
        let stride = u8::try_from(stride).ok();
        let (Some(bytes), Some(stride), Some(attribute)) = (bytes, stride, self.attribute(index))
        else {
            warn!("WebGL has no such pointer for vertex attribute {index}");
            return;
        };
        if buffer.is_none() && offset != 0 {
            warn!("A vertex attribute pointer with no buffer bound to ARRAY_BUFFER");
            return;
        }
        // GL takes the offset as a signed 32-bit number.
        if i32::try_from(offset).is_err() {
            warn!("No buffer has vertices at {offset}");
            return;
        }
        // Not every GL has every type.
        if !unsafe { succeeds(gl, "VertexAttribPointer", call) } {
            return;
        }
        *attribute = Attribute {
            enabled: attribute.enabled,
            divisor: attribute.divisor,
            buffer,
            bytes,
            stride: stride.into(),
            offset,
        };
    }

    // Programs

    /// GL uses the name of a deleted program again.
    pub(crate) fn program_created(&mut self, id: WebGLProgramId) {
        self.programs.remove(&id);
        self.stop_captures_of(id);
    }

    /// `id` is no longer the program that a transform feedback was begun with, so nothing is known
    /// of what that one would write: until it is begun again, it allows no draw that writes. GL
    /// should refuse such a link, and should not resume with such a program, but this does not
    /// rely on it.
    fn stop_captures_of(&mut self, id: WebGLProgramId) {
        for feedback in self.transform_feedbacks.values_mut() {
            if let Some(capture) = &mut feedback.capture &&
                capture.program == Some(id)
            {
                capture.captured = None;
            }
        }
    }

    /// After a link that GL took, whether it succeeded or not. One that GL refuses, as for a program
    /// that a paused transform feedback uses, leaves the program as it was.
    pub(crate) fn program_linked(&mut self, gl: &Gl, id: WebGLProgramId, info: &ProgramLinkInfo) {
        self.stop_captures_of(id);
        let program = info.linked.then(|| {
            Rc::new(Program {
                captured: captured_by(gl, id, info),
                ..Program::new(info)
            })
        });
        if self.program_in_use == Some(id) {
            self.executable = program.clone();
        }
        match program {
            Some(program) => self.programs.insert(id, program),
            None => self.programs.remove(&id),
        };
    }

    pub(crate) fn use_program(&mut self, gl: &Gl, id: Option<WebGLProgramId>) {
        let program = id.and_then(|id| self.programs.get(&id)).cloned();
        if id.is_some() && program.is_none() {
            warn!("UseProgram: {id:?} is not linked");
            return;
        }
        // GL does not take it while transform feedback is active, for example.
        let native = id.map(WebGLProgramId::glow);
        if unsafe { succeeds(gl, "UseProgram", || gl.use_program(native)) } {
            self.program_in_use = id;
            self.executable = program;
        }
    }

    pub(crate) fn bind_uniform_block(
        &mut self,
        gl: &Gl,
        id: WebGLProgramId,
        block: u32,
        binding: u32,
    ) {
        let known = self
            .programs
            .get(&id)
            .and_then(|program| program.uniform_blocks.get(block as usize))
            .filter(|_| binding < self.max_uniform_bindings);
        let Some(known) = known else {
            warn!("UniformBlockBinding: {id:?} has no block {block}, or there is no {binding}");
            return;
        };
        unsafe { gl.uniform_block_binding(id.glow(), block, binding) };
        known.binding.set(binding);
    }

    // Transform feedback
    //
    // GL is asked what a call has done, not whether it gave an error: the error is the page's.

    fn current_transform_feedback(gl: &Gl) -> u32 {
        unsafe { gl.get_parameter_i32(gl::TRANSFORM_FEEDBACK_BINDING) }.unsigned_abs()
    }

    pub(crate) fn bind_transform_feedback(&mut self, gl: &Gl, target: u32, id: u32) {
        let native = NonZeroU32::new(id).map(NativeTransformFeedback);
        unsafe { gl.bind_transform_feedback(target, native) };
        self.transform_feedback = Self::current_transform_feedback(gl);
    }

    pub(crate) fn delete_transform_feedback(&mut self, gl: &Gl, id: u32) {
        let Some(native) = NonZeroU32::new(id).map(NativeTransformFeedback) else {
            return;
        };
        unsafe { gl.delete_transform_feedback(native) };
        // GL does not delete an active one.
        if !unsafe { gl.is_transform_feedback(native) } {
            self.transform_feedbacks.remove(&id);
        }
        self.transform_feedback = Self::current_transform_feedback(gl);
    }

    /// Where GL does not say whether it is active, it is not begun.
    pub(crate) fn begin_transform_feedback(&mut self, gl: &Gl, mode: u32) {
        if !self.knows_active_feedback {
            warn!("BeginTransformFeedback: this GL does not say whether it is active");
            return;
        }
        unsafe { gl.begin_transform_feedback(mode) };
        if !unsafe { gl.get_parameter_bool(gl::TRANSFORM_FEEDBACK_ACTIVE) } {
            return;
        }
        let captured = self
            .executable
            .as_ref()
            .and_then(|program| program.captured.clone());
        let room = self.room(captured.as_deref());
        let program = self.program_in_use;
        // One that is active already stays as it was begun.
        self.transform_feedbacks
            .entry(self.transform_feedback)
            .or_default()
            .capture
            .get_or_insert(Capture {
                paused: false,
                mode,
                program,
                captured,
                room,
                written: 0,
            });
    }

    /// `EndTransformFeedback`, `PauseTransformFeedback` or `ResumeTransformFeedback`; `call` is
    /// the one that is made.
    pub(crate) fn change_transform_feedback(&mut self, gl: &Gl, call: impl FnOnce()) {
        // It was never begun then, and such a GL may not have the last two.
        if !self.knows_active_feedback {
            return;
        }
        call();
        let Some(feedback) = self.transform_feedbacks.get_mut(&self.transform_feedback) else {
            return;
        };
        if !unsafe { gl.get_parameter_bool(gl::TRANSFORM_FEEDBACK_ACTIVE) } {
            feedback.capture = None;
        } else if let Some(capture) = &mut feedback.capture {
            capture.paused = unsafe { gl.get_parameter_bool(gl::TRANSFORM_FEEDBACK_PAUSED) };
        }
    }

    /// The vertices that fit into the buffers that are bound to the current transform feedback,
    /// if `captured` is what is written to them for one vertex.
    fn room(&self, captured: Option<&[u64]>) -> u64 {
        let feedback = self.transform_feedbacks.get(&self.transform_feedback);
        let room_of = |(index, bytes): (u32, &u64)| {
            let binding = feedback?.bindings.get(&index)?;
            let len = self.buffers.get(&binding.buffer)?.len;
            len.saturating_sub(binding.offset)
                .min(binding.size)
                .checked_div(*bytes)
        };
        captured
            .and_then(|captured| {
                (0..)
                    .zip(captured)
                    .map(|buffer| room_of(buffer).unwrap_or(0))
                    .min()
            })
            .unwrap_or(0)
    }

    /// How many vertices the current transform feedback has written after a draw of `vertices`,
    /// `instances` times. `None` if it writes nothing, `Err` if WebGL refuses the draw.
    fn written_after(
        &self,
        vertices: Vertices,
        instances: u64,
    ) -> Result<Option<u64>, &'static str> {
        let Some(capture) = self
            .transform_feedbacks
            .get(&self.transform_feedback)
            .and_then(|feedback| feedback.capture.as_ref())
            .filter(|capture| !capture.paused)
        else {
            return Ok(None);
        };
        let Vertices::Range { mode, count, .. } = vertices else {
            return Err("an indexed draw while transform feedback is active");
        };
        if mode != capture.mode {
            return Err("other primitives than transform feedback was begun with");
        }
        if self.program_in_use != capture.program {
            return Err("another program than transform feedback was begun with");
        }
        let count = u64::try_from(count).map_err(|_| "a negative count")?;
        // Only whole primitives are written.
        let count = match mode {
            gl::LINES => count - count % 2,
            gl::TRIANGLES => count - count % 3,
            _ => count,
        };
        let written = capture
            .written
            .saturating_add(count.saturating_mul(instances));
        if written > capture.room.min(self.room(capture.captured.as_deref())) {
            return Err("a buffer of transform feedback is too small");
        }
        Ok(Some(written))
    }

    // Draws

    /// Whether a draw of `vertices`, `instances` times, reads and writes only what is in the
    /// buffers that it names. If not, it must not reach GL.
    pub(crate) fn allows(&mut self, gl: &Gl, vertices: Vertices, instances: i32) -> bool {
        let result = self.check(gl, vertices, instances);
        if let Err(reason) = result {
            debug!("A draw is refused: {reason}");
            self.refused = true;
        }
        result.is_ok()
    }

    /// The limit of the software driver is higher than any index of a test. Only Linux has it.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn set_max_element_index(&mut self, limit: u32) {
        self.max_element_index = limit;
    }

    /// As on a desktop GL older than 4.3, which the software driver is not.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn restart_by_number(&mut self, gl: &Gl, set_index: SetRestartIndex) {
        unsafe { gl.disable(gl::PRIMITIVE_RESTART_FIXED_INDEX) };
        self.restart = Restart::ByNumber {
            set_index,
            enabled: false,
        };
    }

    /// As on a desktop GL that does not know `TRANSFORM_FEEDBACK_ACTIVE`.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn forget_active_feedback(&mut self) {
        self.knows_active_feedback = false;
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn transform_feedback_is_default(&self) -> bool {
        self.transform_feedback == 0 && self.transform_feedbacks.keys().all(|id| *id == 0)
    }

    /// The buffer, the offset and the size of a uniform buffer binding; `u64::MAX` is the size of
    /// a whole buffer.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn uniform_binding(&self, index: u32) -> Option<(NativeBuffer, u64, u64)> {
        let binding = self.uniform_bindings.get(&index)?;
        let buffer = self.buffers.get(&binding.buffer)?;
        Some((buffer.native, binding.offset, binding.size))
    }

    /// Whether a draw was refused since this was last asked.
    pub(crate) fn take_refusal(&mut self) -> bool {
        std::mem::take(&mut self.refused)
    }

    fn check(&mut self, gl: &Gl, vertices: Vertices, instances: i32) -> Result<(), &'static str> {
        let program = self.executable.as_deref().ok_or("no program is in use")?;
        let instances = u64::try_from(instances).map_err(|_| "a negative number of instances")?;
        for block in &program.uniform_blocks {
            let held = self
                .uniform_bindings
                .get(&block.binding.get())
                .and_then(|binding| {
                    let len = self.buffers.get(&binding.buffer)?.len;
                    Some(len.saturating_sub(binding.offset).min(binding.size))
                })
                .ok_or("a uniform block has no buffer")?;
            if held < block.size {
                return Err("the buffer of a uniform block is too short");
            }
        }

        let vertex_array = self
            .vertex_arrays
            .get(&self.vertex_array)
            .ok_or("no vertex array is bound")?;
        let written = self.written_after(vertices, instances)?;

        // One more than the highest vertex that is read.
        let vertices = match vertices {
            Vertices::Range { first, count, .. } => {
                let first = u64::try_from(first).map_err(|_| "a negative first vertex")?;
                let count = u64::try_from(count).map_err(|_| "a negative count")?;
                // Some drivers restart at the number of a vertex too.
                self.restart.prepare(gl, None);
                if count == 0 { 0 } else { first + count }
            },
            Vertices::Indexed {
                count,
                type_,
                offset,
            } => {
                let range = vertex_array
                    .elements
                    .and_then(|id| self.buffers.get_mut(&id))
                    .and_then(|buffer| buffer.indices.range(count, type_, offset))
                    .ok_or("the indices are not in a buffer")?;
                let restarts = self.restart.prepare(gl, range.restart);
                match range.restart.filter(|_| !restarts).or(range.highest) {
                    Some(highest) if highest > self.max_element_index => {
                        return Err("an index is higher than MAX_ELEMENT_INDEX");
                    },
                    Some(highest) => u64::from(highest) + 1,
                    None => 0,
                }
            },
        };

        let reads_vertices = vertices > 0 && instances > 0;
        for (index, attribute) in vertex_array.attributes.iter().enumerate() {
            if !attribute.enabled {
                continue;
            }
            // Also for an attribute that the program does not read, as WebGL says.
            let buffer = attribute
                .buffer
                .and_then(|id| self.buffers.get(&id))
                .ok_or("an enabled vertex attribute has no buffer")?;
            if !reads_vertices || !program.reads_attribute(index) {
                continue;
            }
            let needed = match attribute.divisor {
                0 => vertices,
                divisor => instances.div_ceil(divisor.into()),
            };
            let held = vertices_in_buffer(
                buffer.len,
                attribute.offset.into(),
                attribute.stride.into(),
                attribute.bytes.into(),
            );
            if held < needed {
                return Err("a vertex is not in the buffer of an attribute");
            }
        }
        if let Some(written) = written &&
            let Some(capture) = self
                .transform_feedbacks
                .get_mut(&self.transform_feedback)
                .and_then(|feedback| feedback.capture.as_mut())
        {
            capture.written = written;
        }
        Ok(())
    }
}

// The tests that need a GL context are in `webgl_thread.rs`.
#[cfg(test)]
mod tests {
    use servo_canvas_traits::webgl::{ActiveAttribInfo, ActiveUniformBlockInfo};

    use super::*;

    /// Vertices that lie apart, that overlap, and the last one that ends with the buffer.
    #[test]
    fn check_34_only_whole_vertices_are_counted() {
        for (len, offset, stride, bytes, expected) in [
            (24, 0, 0, 8, 3),
            (23, 0, 0, 8, 2),
            (24, 4, 0, 8, 2),
            (24, 0, 12, 8, 2),
            (20, 0, 12, 8, 2),
            (19, 0, 12, 8, 1),
            (24, 4, 4, 8, 4),
            (8, 0, 255, 8, 1),
            (7, 0, 0, 8, 0),
            (8, 8, 0, 8, 0),
            (8, 9, 0, 8, 0),
            (0, u32::MAX.into(), 0, 1, 0),
        ] {
            assert_eq!(
                vertices_in_buffer(len, offset, stride, bytes),
                expected,
                "{bytes} bytes each {stride} at {offset} of {len}"
            );
        }
        for (type_, components, expected) in [
            (gl::UNSIGNED_BYTE, 3, Some(3)),
            (gl::HALF_FLOAT, 3, Some(6)),
            (gl::FLOAT, 4, Some(16)),
            (gl::INT_2_10_10_10_REV, 4, Some(4)),
            (gl::INT_2_10_10_10_REV, 3, None),
            (gl::FLOAT, 0, None),
            (gl::FLOAT, 5, None),
            (gl::DOUBLE, 1, None),
        ] {
            assert_eq!(vertex_bytes(type_, components), expected);
        }
    }

    #[test]
    fn check_34_the_ranges_of_indices_that_are_remembered_are_bounded() {
        let mut indices = IndexData::default();
        indices.replace(&[1, 2, u8::MAX, 0]);
        let range = |highest, restart| Some(IndexRange { highest, restart });
        let restart = Some(u32::from(u8::MAX));
        assert_eq!(
            indices.range(4, gl::UNSIGNED_BYTE, 0),
            range(Some(2), restart)
        );
        assert_eq!(indices.range(1, gl::UNSIGNED_BYTE, 2), range(None, restart));
        assert_eq!(indices.range(1, gl::UNSIGNED_BYTE, 3), range(Some(0), None));
        assert_eq!(indices.range(0, gl::UNSIGNED_BYTE, 4), range(None, None));
        assert_eq!(indices.range(1, gl::UNSIGNED_BYTE, 4), None);

        indices.replace(&[0; 4 * MOST_REMEMBERED_RANGES]);
        for offset in 0..3 * MOST_REMEMBERED_RANGES as u32 {
            assert!(indices.range(1, gl::UNSIGNED_BYTE, offset).is_some());
            assert!(indices.ranges.len() <= MOST_REMEMBERED_RANGES);
        }
    }

    /// The memory is never touched, but for the page of the one index that is read.
    #[test]
    fn check_34_indices_are_no_further_on_than_gl_can_be_told() {
        let mut indices = IndexData {
            bytes: vec![0; (1 << 31) + 2],
            ..Default::default()
        };
        assert_ne!(indices.range(1, gl::UNSIGNED_BYTE, (1 << 31) - 2), None);
        assert_eq!(indices.range(1, gl::UNSIGNED_BYTE, 1 << 31), None);
    }

    /// Which attributes a program reads.
    #[test]
    fn check_34_a_program_reads_each_column_and_what_only_desktop_gl_has() {
        let reads = |name: &str, type_, location| {
            let program = Program::new(&ProgramLinkInfo {
                linked: true,
                active_attribs: [ActiveAttribInfo {
                    name: name.to_owned(),
                    size: 1,
                    type_,
                    location,
                }]
                .into(),
                active_uniforms: [].into(),
                active_uniform_blocks: [ActiveUniformBlockInfo {
                    name: String::new(),
                    size: 16,
                    binding: 3,
                }]
                .into(),
                transform_feedback_length: 0,
                transform_feedback_mode: 0,
            });
            assert_eq!(program.uniform_blocks[0].binding.get(), 3);
            (0..100)
                .filter(|index| program.reads_attribute(*index))
                .collect::<Vec<_>>()
        };
        assert_eq!(reads("a", gl::FLOAT_VEC4, Some(5)), [5]);
        assert_eq!(reads("a", gl::FLOAT_MAT3x2, Some(5)), [5, 6, 7]);
        assert_eq!(reads("a", gl::FLOAT_MAT4, Some(62)), [62, 63]);
        assert_eq!(reads("a", gl::FLOAT, Some(u32::MAX)), [0; 0]);
        assert_eq!(reads("a", gl::UNSIGNED_INT_VEC3, Some(5)), [5]);
        assert_eq!(reads("a", gl::DOUBLE_MAT4, Some(5)).len(), 64);
        assert_eq!(reads("gl_VertexID", gl::INT, None), [0; 0]);
        assert_eq!(reads("gl_InstanceID", gl::INT, None), [0; 0]);
        assert_eq!(reads("gl_Vertex", gl::FLOAT_VEC4, None).len(), 64);
    }
}
