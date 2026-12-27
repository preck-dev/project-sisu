// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The translation of a page's shader into the language of the driver, with ANGLE (#1216,
//! `docs/design/process-broker/1216-shaders-translated-by-the-thread.md`).
//!
//! It is made twice, in the same way. The script needs to know at once whether a shader is valid,
//! and what its log says. The WebGL thread hands its own translation to the driver, because the
//! script runs in a content process: what ANGLE does to make a shader safe has to be done where
//! that process cannot leave it out.

use std::os::raw::c_int;
use std::sync::Once;
use std::time::Duration;

use log::warn;
use mozangle::shaders::{BuiltInResources, CompileOptions, Output, ShaderValidator, initialize};

use crate::shader_macros::MacroWork;
use crate::thread_time::thread_time;
use crate::webgl::{
    GLLimits, GlType, ShaderExtensions, WebGLCommand, WebGLSLVersion, WebGLShaderId, WebGLVersion,
};

static INITIALIZATION: Once = Once::new();

/// The most bytes of one variable or uniform block, in the `std140` layout (#1579,
/// `docs/design/process-broker/1579-bounds-for-the-translation.md`). ANGLE has the same limit for
/// variables that are no uniforms. A page is told no larger size for a uniform block.
pub const LARGEST_VARIABLE: usize = 1024 * 1024;

/// The most steps that ANGLE may take for one shader: allocations, visits of nodes and written text.
/// It counts the same for the same source, so the script and the thread refuse the same shaders.
/// That is about 50 times the longest shader of three.js.
const MOST_WORK: u64 = 10_000_000;

/// The most processor time that the translation of one shader may take the script.
pub const LONGEST_TRANSLATION: Duration = Duration::from_secs(1);

/// What the shaders of a context are translated for.
#[derive(Clone, Copy, Debug)]
pub struct ShaderTarget<'a> {
    pub webgl_version: WebGLVersion,
    pub api_type: GlType,
    /// The version that the driver has.
    pub glsl_version: WebGLSLVersion,
    pub limits: &'a GLLimits,
}

/// What ANGLE made of a shader.
#[derive(Debug)]
pub struct Translation {
    /// The source for the driver, or `None` if the shader is not valid.
    pub source: Option<String>,
    /// The log that the page can read. A valid shader can have one too.
    pub info_log: String,
}

/// What the script does with a shader that a page compiles.
#[derive(Debug)]
pub struct Compilation {
    /// The command for the WebGL thread, or `None` if the shader is refused. Then the thread is
    /// told nothing.
    pub command: Option<WebGLCommand>,
    /// The log that the page can read.
    pub info_log: String,
}

impl ShaderTarget<'_> {
    /// Compile a shader for a page, in the script. A translation that takes this thread more than
    /// `longest` of processor time is refused, because it would take the WebGL thread, which all
    /// pages share, as long again.
    ///
    /// This protects the thread only while the script can be trusted: a content process that has
    /// been taken over does not ask here.
    pub fn compile(
        &self,
        shader: WebGLShaderId,
        kind: u32,
        source: String,
        extensions: ShaderExtensions,
        longest: Duration,
    ) -> Compilation {
        let before = thread_time();
        let translation = self.translate(kind, &source, extensions);
        let took = thread_time().saturating_sub(before);
        if translation.source.is_some() && took > longest {
            warn!("A shader is refused: its translation took {took:?}");
            return Compilation {
                command: None,
                info_log: "ERROR: this shader takes too long to translate".into(),
            };
        }
        // The translation here is only for what the page is told. The WebGL thread takes none from
        // a content process: it makes its own, in the same way.
        Compilation {
            command: translation
                .source
                .map(|_| WebGLCommand::CompileShader(shader, source, extensions)),
            info_log: translation.info_log,
        }
    }

    /// Translate the page's own `source` of a shader of this `kind` (`VERTEX_SHADER` or
    /// `FRAGMENT_SHADER`).
    pub fn translate(&self, kind: u32, source: &str, extensions: ShaderExtensions) -> Translation {
        if MacroWork::of(source).is_none_or(|work| work.is_too_much()) {
            // ANGLE has no limit for either, and could be at it for ever.
            warn!("A shader is refused: it is too long, or its macros make too much");
            return Translation {
                source: None,
                info_log: "ERROR: this shader is too long, or its macros make too much".into(),
            };
        }
        INITIALIZATION.call_once(|| initialize().expect("ANGLE starts"));
        let resources = self.resources(extensions);
        let validator = match self.webgl_version {
            WebGLVersion::WebGL1 => ShaderValidator::for_webgl(kind, self.output(), &resources),
            WebGLVersion::WebGL2 => ShaderValidator::for_webgl2(kind, self.output(), &resources),
        };
        let Some(validator) = validator else {
            return Translation {
                source: None,
                info_log: String::new(),
            };
        };
        let is_valid = validator.compile(&[source], self.options()).is_ok();
        Translation {
            source: is_valid.then(|| validator.object_code()),
            info_log: validator.info_log(),
        }
    }

    fn output(&self) -> Output {
        const GLSL_330: WebGLSLVersion = WebGLSLVersion {
            major: 3,
            minor: 30,
        };
        match (self.api_type, self.webgl_version) {
            (GlType::Gles, _) => Output::Essl,
            (GlType::Gl, WebGLVersion::WebGL1) => Output::Glsl,
            // The oldest version that has all of GLSL ES 3.00. A newer one has more than WebGL
            // (`docs/design/process-broker/1158-shader-languages.md`).
            (GlType::Gl, WebGLVersion::WebGL2) if self.glsl_version >= GLSL_330 => {
                Output::Glsl330Core
            },
            // A WebGL 2 context is one of OpenGL 3.2 or later.
            (GlType::Gl, WebGLVersion::WebGL2) => Output::Glsl150Core,
        }
    }

    fn resources(&self, extensions: ShaderExtensions) -> BuiltInResources {
        let limits = self.limits;
        let mut resources = BuiltInResources {
            MaxVertexAttribs: limits.max_vertex_attribs as c_int,
            MaxVertexUniformVectors: limits.max_vertex_uniform_vectors as c_int,
            MaxVertexTextureImageUnits: limits.max_vertex_texture_image_units as c_int,
            MaxCombinedTextureImageUnits: limits.max_combined_texture_image_units as c_int,
            MaxTextureImageUnits: limits.max_texture_image_units as c_int,
            MaxFragmentUniformVectors: limits.max_fragment_uniform_vectors as c_int,

            MaxVertexOutputVectors: limits.max_vertex_output_vectors as c_int,
            MaxFragmentInputVectors: limits.max_fragment_input_vectors as c_int,
            MaxVaryingVectors: limits.max_varying_vectors as c_int,

            OES_standard_derivatives: extensions.standard_derivatives as c_int,
            EXT_shader_texture_lod: extensions.shader_texture_lod as c_int,
            EXT_frag_depth: extensions.frag_depth as c_int,

            FragmentPrecisionHigh: 1,
            MaxVariableSizeInBytes: LARGEST_VARIABLE,
            MaxTranslationWork: MOST_WORK,
            ..Default::default()
        };
        if self.webgl_version == WebGLVersion::WebGL2 {
            resources.MinProgramTexelOffset = limits.min_program_texel_offset as c_int;
            resources.MaxProgramTexelOffset = limits.max_program_texel_offset as c_int;
            resources.MaxDrawBuffers = limits.max_draw_buffers as c_int;
            resources.MaxVertexUniformBlocks = limits.max_vertex_uniform_blocks as c_int;
            resources.MaxFragmentUniformBlocks = limits.max_fragment_uniform_blocks as c_int;
        }
        resources
    }

    /// Based on
    /// <https://searchfox.org/mozilla-esr115/rev/f1fb0868dc63b89ccf9eea157960d1ec27fb55a2/dom/canvas/WebGLShaderValidator.cpp#29>
    fn options(&self) -> CompileOptions {
        let mut options = CompileOptions::mozangle();
        options.set_variables(1);
        options.set_enforcePackingRestrictions(1);
        options.set_objectCode(1);

        // What makes a shader safe: no index beyond the end of an array, and no variable that is
        // read before it has a value.
        options.set_clampIndirectArrayBounds(1);
        options.set_initGLPosition(1);
        options.set_initializeUninitializedLocals(1);
        options.set_initOutputVariables(1);

        options.set_limitExpressionComplexity(1);
        options.set_limitCallStackDepth(1);
        // Counts each block that is declared, and each element of an array of blocks (#1579).
        options.set_validatePerStageMaxUniformBlocks(1);

        if self.api_type != GlType::Gles {
            // GLSL ES 3.00 allows `invariant` in the vertex shader only. Desktop GL before 4.20,
            // and so the output chosen above, links only if both shaders have it.
            options.set_removeInvariantAndCentroidForESSL3(1);
        }

        if cfg!(target_os = "macos") {
            options.set_removeInvariantAndCentroidForESSL3(1);

            // Work around https://bugs.webkit.org/show_bug.cgi?id=124684,
            // https://chromium.googlesource.com/angle/angle/+/5e70cf9d0b1bb
            options.set_unfoldShortCircuit(1);
            // Work around that Mac drivers handle struct scopes incorrectly.
            options.set_regenerateStructNames(1);
            // TODO: Only apply this workaround to Intel hardware
            // Work around that Intel drivers on Mac OSX handle for-loop incorrectly.
            options.set_addAndTrueToLoopCondition(1);
            options.set_rewriteTexelFetchOffsetToTexelFetch(1);
        }
        options
    }
}
