// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which shader sources reach the graphics driver (#1158, #1216,
//! `docs/design/process-broker/1216-shaders-translated-by-the-thread.md`).
//!
//! The sender of a shader is a content process. So the thread takes the page's own source, and
//! only what ANGLE makes of it here goes to the driver.

use std::sync::Arc;

use glow::NativeShader;
use rustc_hash::FxHashMap;
use servo_canvas_traits::shader_translation::ShaderTarget;
use servo_canvas_traits::webgl::{
    GLLimits, GlType, ShaderExtensions, WebGLSLVersion, WebGLVersion,
};

/// So many shaders are kept in mind before GL is asked which ones are gone.
const LEAST_KEPT: usize = 64;

/// What the shaders of one context are translated for.
#[derive(Debug)]
struct Target {
    webgl_version: WebGLVersion,
    api_type: GlType,
    glsl_version: WebGLSLVersion,
    limits: GLLimits,
}

/// A page's shader that is to be translated, with all that this needs, so that any thread can.
#[derive(Debug)]
pub(crate) struct ShaderSource {
    target: Arc<Target>,
    kind: u32,
    source: String,
    extensions: ShaderExtensions,
}

impl ShaderSource {
    /// How many bytes the page's source has.
    pub(crate) fn len(&self) -> usize {
        self.source.len()
    }

    /// What the driver gets, or `None` if the source is not valid in the languages of the
    /// context's version of WebGL.
    pub(crate) fn translate(self) -> Option<String> {
        let target = ShaderTarget {
            webgl_version: self.target.webgl_version,
            api_type: self.target.api_type,
            glsl_version: self.target.glsl_version,
            limits: &self.target.limits,
        };
        target
            .translate(self.kind, &self.source, self.extensions)
            .source
    }
}

/// The shaders of one context, and what they are translated for. Nothing of this is asked of the
/// content process.
#[derive(Debug)]
pub(crate) struct Shaders {
    target: Arc<Target>,
    /// `VERTEX_SHADER` or `FRAGMENT_SHADER`, for each shader that the thread made.
    kinds: FxHashMap<NativeShader, u32>,
    /// With so many of them, the thread asks GL which ones are gone.
    look_again_at: usize,
}

impl Default for Shaders {
    fn default() -> Shaders {
        Shaders::new(
            WebGLVersion::WebGL1,
            GlType::Gl,
            WebGLSLVersion { major: 1, minor: 0 },
            GLLimits::default(),
        )
    }
}

impl Shaders {
    pub(crate) fn new(
        webgl_version: WebGLVersion,
        api_type: GlType,
        glsl_version: WebGLSLVersion,
        limits: GLLimits,
    ) -> Shaders {
        Shaders {
            target: Arc::new(Target {
                webgl_version,
                api_type,
                glsl_version,
                limits,
            }),
            kinds: FxHashMap::default(),
            look_again_at: LEAST_KEPT,
        }
    }

    /// `exists` is whether GL has a shader of this name. A deleted shader that is attached to a
    /// program exists until the program lets it go, and can still be compiled. So the thread does
    /// not forget a shader when it is deleted, but now and then those that are gone.
    pub(crate) fn created(
        &mut self,
        shader: NativeShader,
        kind: u32,
        exists: impl Fn(NativeShader) -> bool,
    ) {
        if self.kinds.len() >= self.look_again_at {
            self.kinds.retain(|shader, _| exists(*shader));
            self.look_again_at = LEAST_KEPT.max(self.kinds.len() * 2);
        }
        self.kinds.insert(shader, kind);
    }

    /// The page's `source` for this shader, or `None` if the thread did not make the shader.
    pub(crate) fn source(
        &self,
        shader: NativeShader,
        source: String,
        extensions: ShaderExtensions,
    ) -> Option<ShaderSource> {
        Some(ShaderSource {
            target: self.target.clone(),
            kind: *self.kinds.get(&shader)?,
            source,
            extensions,
        })
    }

    /// What the driver gets for the page's `source`.
    #[cfg(test)]
    pub(crate) fn translate(
        &self,
        shader: NativeShader,
        source: &str,
        extensions: ShaderExtensions,
    ) -> Option<String> {
        self.source(shader, source.to_owned(), extensions)?
            .translate()
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;
    use std::time::Duration;

    use servo_canvas_traits::shader_macros::MacroWork;
    use servo_canvas_traits::shader_translation::{
        Compilation, LARGEST_VARIABLE, LONGEST_TRANSLATION,
    };
    use servo_canvas_traits::thread_time::thread_time;
    use servo_canvas_traits::webgl::{WebGLCommand, WebGLShaderId};

    use super::*;

    type Context = (WebGLVersion, GlType, WebGLSLVersion);

    const VERTEX: u32 = glow::VERTEX_SHADER;
    const FRAGMENT: u32 = glow::FRAGMENT_SHADER;
    const GLSL_150: WebGLSLVersion = WebGLSLVersion {
        major: 1,
        minor: 50,
    };
    const GLSL_460: WebGLSLVersion = WebGLSLVersion {
        major: 4,
        minor: 60,
    };
    const NONE: ShaderExtensions = ShaderExtensions {
        standard_derivatives: false,
        shader_texture_lod: false,
        frag_depth: false,
    };

    /// Every kind of context, and how a translation of GLSL ES 1.00 and of 3.00 begins there.
    const CONTEXTS: [(Context, &str, &str); 5] = [
        ((WebGLVersion::WebGL1, GlType::Gl, GLSL_460), "", ""),
        ((WebGLVersion::WebGL1, GlType::Gles, GLSL_460), "", ""),
        (
            (WebGLVersion::WebGL2, GlType::Gl, GLSL_150),
            "#version 150\n",
            "#version 150\n",
        ),
        (
            (WebGLVersion::WebGL2, GlType::Gl, GLSL_460),
            "#version 330\n",
            "#version 330\n",
        ),
        (
            (WebGLVersion::WebGL2, GlType::Gles, GLSL_460),
            "",
            "#version 300 es\n",
        ),
    ];

    fn limits() -> GLLimits {
        GLLimits {
            max_vertex_attribs: 16,
            max_vertex_uniform_vectors: 256,
            max_fragment_uniform_vectors: 256,
            max_varying_vectors: 8,
            max_vertex_output_vectors: 16,
            max_fragment_input_vectors: 15,
            max_texture_image_units: 16,
            max_vertex_texture_image_units: 16,
            max_combined_texture_image_units: 32,
            max_draw_buffers: 4,
            max_vertex_uniform_blocks: 12,
            max_fragment_uniform_blocks: 14,
            ..Default::default()
        }
    }

    fn translate(
        (webgl_version, api_type, glsl_version): Context,
        kind: u32,
        source: &str,
        extensions: ShaderExtensions,
    ) -> Option<String> {
        let mut shaders = Shaders::new(webgl_version, api_type, glsl_version, limits());
        let shader = NativeShader(NonZeroU32::MIN);
        assert_eq!(
            shaders.translate(shader, source, extensions),
            None,
            "the thread made no such shader"
        );
        shaders.created(shader, kind, |_| true);
        shaders.translate(shader, source, extensions)
    }

    /// In the version for the context, never a newer one: that would have more than WebGL has.
    #[test]
    fn check_34_both_languages_are_translated_for_the_context() {
        let old = "attribute vec4 p; void main() { gl_Position = p; }";
        let new = "#version 300 es\nin vec4 p; void main() { gl_Position = p; }";
        for (context, old_begins, new_begins) in CONTEXTS {
            let translated = translate(context, VERTEX, old, NONE).expect("GLSL ES 1.00");
            assert!(translated.starts_with(old_begins), "{translated}");
            assert_eq!(translated.contains("#version"), !old_begins.is_empty());

            let translated = translate(context, VERTEX, new, NONE);
            assert_eq!(
                translated.is_some(),
                context.0 == WebGLVersion::WebGL2,
                "{context:?}"
            );
            if let Some(translated) = translated {
                assert!(translated.starts_with(new_begins), "{translated}");
            }
        }
    }

    /// Each of these is a language, or a word of one, that some driver takes.
    #[test]
    fn check_34_no_other_language_is_translated() {
        let body = "void main() { gl_Position = vec4(1.0); }\n";
        for (context, ..) in CONTEXTS {
            assert!(translate(context, VERTEX, body, NONE).is_some());
            for before in [
                "#version 110\n",
                "#version 120\n",
                "#version 130\n",
                "#version 150\n",
                "#version 310 es\n",
                "#version 320 es\n",
                "#version 330\n",
                "#version 330 compatibility\n",
                "#version 430\n",
                "#version 460\n",
                "#version 300 es\nnoperspective out float v;\n",
                "#version 300 es\nlayout(binding = 0, rgba8) uniform highp image2D i;\n",
                "#extension GL_ARB_compute_shader : require\n",
                "#extension GL_ARB_shader_storage_buffer_object : require\n",
                "noperspective varying float v;\n",
                "uniform sampler2DRect s;\n",
            ] {
                assert_eq!(
                    translate(context, VERTEX, &format!("{before}{body}"), NONE),
                    None,
                    "{context:?}: {before}"
                );
            }
        }
    }

    /// An index stays in its array, and a variable begins at zero, in both languages.
    #[test]
    fn check_34_a_translation_has_the_protections() {
        let vertex = "attribute float i; uniform vec4 values[7]; varying vec4 unwritten; \
             void main() { vec4 local; gl_Position = values[int(i)] + local; }";
        let vertex_300 = "#version 300 es\nin float i; uniform vec4 values[7]; \
             out vec4 unwritten; \
             void main() { vec4 local; gl_Position = values[int(i)] + local; }";
        let fragment_300 = "#version 300 es\nprecision highp float; out vec4 unwritten; \
             void main() {}";
        let assert_has = |context, kind, source, expected: &[&str]| {
            let mut translated = translate(context, kind, source, NONE)
                .unwrap_or_else(|| panic!("{context:?}: {source}"));
            // The layout does not matter.
            translated.retain(|c| !c.is_whitespace());
            for part in expected {
                assert!(
                    translated.contains(part),
                    "{context:?}: {part}: {translated}"
                );
            }
        };
        let in_a_vertex_shader = [
            "_uvalues[int(clamp(float(int(_ui)),",
            // The highest index of `values`.
            "6.0",
            "_ulocal=vec4(0.0,0.0,0.0,0.0)",
            "_uunwritten=vec4(0.0,0.0,0.0,0.0)",
        ];
        for (context, ..) in CONTEXTS {
            assert_has(context, VERTEX, vertex, &in_a_vertex_shader);
            assert_has(
                context,
                VERTEX,
                "void main() {}",
                &["gl_Position=vec4(0.0,0.0,0.0,0.0)"],
            );
            if context.0 == WebGLVersion::WebGL2 {
                assert_has(context, VERTEX, vertex_300, &in_a_vertex_shader);
                assert_has(
                    context,
                    FRAGMENT,
                    fragment_300,
                    &["_uunwritten=vec4(0.0,0.0,0.0,0.0)"],
                );
            }
        }
    }

    /// The words of an extension are there if the page has enabled it, and only then.
    #[test]
    fn check_34_an_extension_is_translated_if_it_is_enabled() {
        let derivatives = ShaderExtensions {
            standard_derivatives: true,
            ..NONE
        };
        let texture_lod = ShaderExtensions {
            shader_texture_lod: true,
            ..NONE
        };
        let frag_depth = ShaderExtensions {
            frag_depth: true,
            ..NONE
        };
        for (extensions, source) in [
            (
                derivatives,
                "#extension GL_OES_standard_derivatives : enable\nprecision mediump float; \
                 varying vec2 v; void main() { gl_FragColor = vec4(dFdx(v.x)); }",
            ),
            (
                texture_lod,
                "#extension GL_EXT_shader_texture_lod : enable\nprecision mediump float; \
                 varying vec2 v; uniform sampler2D s; \
                 void main() { gl_FragColor = texture2DLodEXT(s, v, 0.0); }",
            ),
            (
                frag_depth,
                "#extension GL_EXT_frag_depth : enable\n\
                 void main() { gl_FragDepthEXT = 0.5; gl_FragColor = vec4(1.0); }",
            ),
        ] {
            for api_type in [GlType::Gl, GlType::Gles] {
                let context = (WebGLVersion::WebGL1, api_type, GLSL_460);
                assert!(
                    translate(context, FRAGMENT, source, extensions).is_some(),
                    "{source}"
                );
                assert_eq!(translate(context, FRAGMENT, source, NONE), None, "{source}");
            }
        }
    }

    /// A page that makes and deletes shaders for ever does not fill the memory, and a shader that
    /// GL still has is not forgotten.
    #[test]
    fn shaders_that_are_gone_are_forgotten() {
        let mut shaders = Shaders::default();
        let first = NativeShader(NonZeroU32::MIN);
        for name in 1..10_000 {
            let shader = NativeShader(NonZeroU32::new(name).expect("counted from 1"));
            shaders.created(shader, VERTEX, |shader| shader == first);
            assert!(shaders.kinds.contains_key(&shader));
            assert!(shaders.kinds.contains_key(&first));
            assert!(shaders.kinds.len() <= LEAST_KEPT);
        }
    }

    /// `translate`, but a translation that does not end fails the test.
    fn translate_in_time(source: String) -> Option<String> {
        let (sender, receiver) = std::sync::mpsc::channel();
        let begins: String = source.chars().take(300).collect();
        std::thread::spawn(move || {
            let context = (WebGLVersion::WebGL2, GlType::Gl, GLSL_460);
            let _ = sender.send(translate(context, VERTEX, &source, NONE));
        });
        receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap_or_else(|_| panic!("no end, or a panic: {begins}"))
    }

    /// Macros of which each one names the one before twice.
    fn doubled(levels: usize, first: &str) -> String {
        let mut source = format!("#define A0 {first}\n");
        for level in 1..=levels {
            let before = level - 1;
            source += &format!("#define A{level} A{before} A{before}\n");
        }
        source
    }

    /// ANGLE has no limit of its own for how much macros make in all.
    #[test]
    fn check_34_macros_that_make_too_much_are_refused() {
        let main = "void main() { gl_Position = vec4(1.0); }\n";
        let chain = doubled(60, "+ 1");
        let in_directive = format!("{chain}#if A60\n#endif\n{main}");
        let in_text = format!("{}void main() {{ A60 }}\n", doubled(60, ";"));
        let empty = format!("{}#if 1 A60\n#endif\n{main}", doubled(60, ""));

        let mut with_argument = String::from("#define A0(x) x\n");
        for level in 1..=60 {
            let before = level - 1;
            with_argument += &format!("#define A{level}(x) A{before}(x x)\n");
        }
        let with_argument = format!("{with_argument}#if A60(+ 1)\n#endif\n{main}");

        let twice = "#define T(x) x x\n";
        let nested = format!("{}+ 1{}", "T(".repeat(20), ")".repeat(20));
        let nested = format!("{twice}#if {nested}\n#endif\n{main}");
        // One call that repeats a long argument, with no other call around it.
        let repeated = format!(
            "#define T(x) {}\n#if 1 T({})\n#endif\n{main}",
            "x ".repeat(200),
            "+ 1 ".repeat(100)
        );
        // `Q` alone makes more than `Q` in the expansion of `P`.
        let each_other = format!(
            "{}#define P Q A10\n#define Q P\n#if 1 P\n#endif\n{}{main}",
            doubled(10, "+ 1"),
            "#if 1 Q\n#endif\n".repeat(60)
        );
        // Without its definition `N` leaves its argument where it is.
        let not_defined = format!(
            "#define T(x) N(x) N(x)\n#if {}+ 1{}\n#endif\n#define N(x)\n{main}",
            "T(".repeat(60),
            ")".repeat(60)
        );
        // ANGLE reads only the first part of a long name.
        let long = "x".repeat(1024);
        let long_names = format!("{chain}#define {long}1 A60\n#if {long}2\n#endif\n{main}");
        // The same macros, written so that a reader could miss them.
        let disguised = [
            in_directive.replace("#define", "#def\\\nine"),
            in_directive.replace("#define", "#def\\\r\nine"),
            in_directive.replace("#define", "/* a\n */ # /* b\n */ define/**/"),
            in_directive.replace(" A", " /* \n */ A"),
            in_directive.replace('\n', "\r"),
            in_directive.replace('\n', "\r\n"),
            in_directive
                .replace(" A", " 1e+5A")
                .replace("define 1e+5A", "define A"),
            in_directive
                .replace('A', "1e+A")
                .replace("define 1e+A", "define A"),
            in_directive.replace("#if A60", "#if 0\n#elif A60"),
            in_directive.replace("#if A60\n#endif", "#line A60"),
        ];
        let sources = [
            in_directive,
            in_text,
            empty,
            with_argument,
            nested,
            repeated,
            each_other,
            not_defined,
            long_names,
        ];
        for source in sources.into_iter().chain(disguised) {
            assert_eq!(translate_in_time(source.clone()), None, "{source}");
            // Not by an error of ANGLE.
            let work = MacroWork::of(&source);
            assert!(
                work.is_none_or(|work| work.is_too_much()),
                "{work:?}: {source}"
            );
        }
    }

    /// Calls that do not begin and end in one text. What they repeat is not seen in the source.
    #[test]
    fn check_34_macros_with_unclear_calls_are_refused() {
        let twice = "#define T(x) x x\n";
        let nested = |begin: &str, end: &str| {
            let (begin, end) = (begin.repeat(20), end.repeat(20));
            format!("#if {begin}+ 1{end}\n#endif\n")
        };
        let mut parentheses = String::from("#define P0 (+ 1)\n");
        for level in 1..=20 {
            parentheses += &format!("#define P{level} (W(T P{}))\n", level - 1);
        }
        for source in [
            // It begins in a macro and ends behind it.
            format!("#define O T(\n{}", nested("O ", ")")),
            // Its name comes from an argument, or from the end of a macro.
            format!("#define C(f, x) f(x)\n{}", nested("C(T, ", ")")),
            format!("#define C(x, f) f(x)\n{}", nested("C(", ", T)")),
            format!("#define E T\n{}", nested("E(", ")")),
            // Its parentheses come from a macro or from an argument.
            format!("#define W(x) x\n{parentheses}#if W(T P20)\n#endif\n"),
            format!("#define V(x) T x\n{}", nested("V((", "))")),
            format!(
                "#define L (\n#define H(x) T(x + 1)\n{}",
                nested("H(L) ", ")")
            ),
            // Which lines are there is not known before the translation.
            format!(
                "{} T\n#if 0\n0\n#endif\n(;){}",
                "T(".repeat(20),
                ")".repeat(20)
            ),
            String::from("T\n#if 0\n0\n#endif\n(;)"),
            String::from("T(;\n#if 0\n0\n#endif\n)"),
        ] {
            let source = format!("{twice}{source}void main() {{ gl_Position = vec4(1.0); }}\n");
            assert_eq!(MacroWork::of(&source), None, "{source}");
            assert_eq!(translate_in_time(source.clone()), None, "{source}");
        }
    }

    /// Just below the limit and just above it.
    #[test]
    fn check_34_the_limit_for_macros() {
        let main = "void main() { gl_Position = vec4(1.0); }\n";
        let six = doubled(6, "+ 1");
        let eleven = doubled(11, "+ 1");
        let twelve = doubled(12, "+ 1");
        // Each call around it makes more work of the same tokens, so the source stays short.
        let in_calls = format!("#if 1 {}A6{}\n#endif\n", "T(".repeat(8), ")".repeat(8));
        let uses = |count| format!("#define T(x) x\n{six}{}{main}", in_calls.repeat(count));
        for (source, is_translated) in [
            // Many uses.
            (uses(78), true),
            (uses(79), false),
            // One use, without and with a macro that has arguments.
            (format!("{twelve}#if 1 A12\n#endif\n{main}"), true),
            (
                format!("#define T(x) x\n{eleven}#if 1 A11\n#endif\n{main}"),
                true,
            ),
            (
                format!("#define T(x) x\n{twelve}#if 1 A12\n#endif\n{main}"),
                false,
            ),
        ] {
            // None of them is refused for its length.
            let work = MacroWork::of(&source).expect("a source that is clear");
            assert!(work.tokens < 50_000, "{work:?}");
            let translated = translate_in_time(source);
            assert_eq!(translated.is_some(), is_translated, "{work:?}");
        }
    }

    /// Above it ANGLE takes too long for some sources, with macros or without.
    #[test]
    fn check_34_the_limit_for_the_length() {
        let source = |body: String| format!("void main() {{ {body} gl_Position = vec4(1.0); }}\n");
        let empty = format!("#define S {}\n", ";".repeat(1_000));
        let argument = format!("T({}) ", ";".repeat(1_000));
        let argument = |count| format!("#define T(x) x\n{}", source(argument.repeat(count)));
        let blank = format!("/*{}*/{}", ";".repeat(500_000), " \n".repeat(200_000));
        let bytes = |count| {
            let source = source(String::new());
            format!("//{}\n{source}", "-".repeat(count - source.len() - 3))
        };
        assert_eq!(bytes(1_000_000).len(), 1_000_000);
        for (source, is_translated) in [
            (source(";".repeat(99_900)), true),
            (source(";".repeat(100_001)), false),
            // What macros make counts as well.
            (format!("{empty}{}", source("S ".repeat(97))), true),
            (format!("{empty}{}", source("S ".repeat(101))), false),
            (
                format!("{empty}{}", source("S ".repeat(50) + &";".repeat(60_000))),
                false,
            ),
            (argument(10), true),
            (argument(60), false),
            // White space, comments and the ends of lines are no tokens.
            (source(blank), true),
            // But they are read, so all bytes have a limit of their own.
            (bytes(1_000_000), true),
            (bytes(1_000_001), false),
        ] {
            let work = MacroWork::of(&source);
            assert_eq!(
                work.is_some_and(|work| !work.is_too_much()),
                is_translated,
                "{work:?}"
            );
            let translated = translate_in_time(source);
            assert_eq!(translated.is_some(), is_translated, "{work:?}");
        }
    }

    /// An element of an array has 16 bytes in this layout, so the first one just fits.
    #[test]
    fn check_34_the_limit_for_the_size_of_a_variable() {
        let context = (WebGLVersion::WebGL2, GlType::Gl, GLSL_460);
        let largest = LARGEST_VARIABLE / 16;
        for (elements, is_translated) in [(largest, true), (largest + 1, false)] {
            let source = format!(
                "#version 300 es\nlayout(std140) uniform Block {{ float values[{elements}]; }}; \
                 void main() {{ gl_Position = vec4(values[1]); }}"
            );
            let translated = translate(context, VERTEX, &source, NONE);
            assert_eq!(translated.is_some(), is_translated, "{elements}");
        }
    }

    /// A shader may declare as many uniform blocks as the page is told that it may use. Each element
    /// of an array of blocks is one of them.
    #[test]
    fn check_34_the_limit_for_the_number_of_uniform_blocks() {
        let context = (WebGLVersion::WebGL2, GlType::Gl, GLSL_460);
        for (kind, largest, main) in [
            (VERTEX, 12, "void main() { gl_Position = vec4(1.0); }"),
            (
                FRAGMENT,
                14,
                "out highp vec4 color; void main() { color = vec4(1.0); }",
            ),
        ] {
            let single = |count| -> String {
                (0..count)
                    .map(|i| format!("uniform Block{i} {{ highp vec4 value{i}; }}; "))
                    .collect()
            };
            let array = |count| format!("uniform Array {{ highp vec4 value; }} blocks[{count}]; ");
            for (blocks, is_translated) in [
                (single(largest), true),
                (single(largest + 1), false),
                (array(largest), true),
                (array(largest + 1), false),
                (single(largest - 2) + &array(2), true),
                (single(largest - 2) + &array(3), false),
            ] {
                let source = format!("#version 300 es\n{blocks}{main}");
                let translated = translate(context, kind, &source, NONE);
                assert_eq!(translated.is_some(), is_translated, "{source}");
            }
        }
    }

    /// Each use of an input is looked up in the list of all, so the work grows faster than the source.
    #[test]
    fn check_34_the_limit_for_the_work() {
        let context = (WebGLVersion::WebGL2, GlType::Gl, GLSL_460);
        for (count, is_translated) in [(3_000, true), (9_000, false)] {
            let inputs: String = (0..count)
                .map(|i| format!("in highp float v{i}; "))
                .collect();
            let sum = format!("sum += v{}; ", count - 1).repeat(count);
            let source = format!(
                "#version 300 es\n{inputs} out highp vec4 color; \
                 void main() {{ highp float sum = 0.0; {sum} color = vec4(sum); }}"
            );
            let work = MacroWork::of(&source).expect("a source that is clear");
            assert!(!work.is_too_much(), "{work:?}");
            let translated = translate(context, FRAGMENT, &source, NONE);
            assert_eq!(translated.is_some(), is_translated, "{count}");
        }
    }

    /// What the script does with a vertex shader of WebGL 2.
    fn compile(source: &str, longest: Duration) -> Compilation {
        let limits = limits();
        let target = ShaderTarget {
            webgl_version: WebGLVersion::WebGL2,
            api_type: GlType::Gl,
            glsl_version: GLSL_460,
            limits: &limits,
        };
        let shader = WebGLShaderId::new(NonZeroU32::MIN);
        target.compile(shader, VERTEX, source.into(), NONE, longest)
    }

    /// It takes far longer than the 10 ms, also where the clock goes on in steps of 16 ms.
    #[test]
    fn check_34_a_shader_that_takes_the_script_too_long_is_not_sent() {
        let declarations: String = (0..19_000).map(|i| format!("float x{i}, y{i}; ")).collect();
        let source = format!("void main() {{ {declarations} gl_Position = vec4(1.0); }}\n");

        let refused = compile(&source, Duration::from_millis(10));
        assert!(refused.command.is_none(), "it is sent");
        assert_eq!(
            refused.info_log,
            "ERROR: this shader takes too long to translate"
        );

        // If it may take longer, the same source is sent as the page wrote it.
        let compiled = compile(&source, Duration::MAX);
        let Some(WebGLCommand::CompileShader(_, sent, _)) = compiled.command else {
            panic!("it is not sent: {}", compiled.info_log);
        };
        assert!(sent == source, "another source is sent");
    }

    /// The first is about as long as the longest shader of a page of three.js (34 KB).
    #[test]
    fn check_34_a_long_ordinary_shader_does_not_take_the_script_too_long() {
        for count in [100, 200] {
            let functions: String = (0..count)
                .map(|i| {
                    format!(
                        "vec3 light{i}(vec3 normal, vec3 toLight, float power) {{
                            float angle = max(dot(normalize(normal), normalize(toLight)), 0.0);
                            vec3 sum = vec3(0.0);
                            for (int j = 0; j < 4; j++) {{
                                if (angle > float(j) * 0.1) {{ sum += pow(angle, power) * colors[j]; }}
                            }}
                            return sum;
                        }}\n"
                    )
                })
                .collect();
            let calls: String = (0..count)
                .map(|i| format!("color += light{i}(p.xyz, colors[{}], 2.0);\n", i % 4))
                .collect();
            let source = format!(
                "#version 300 es\nin vec4 p; uniform vec3 colors[4]; out vec3 color;\n{functions}\
                 void main() {{ color = vec3(0.0);\n{calls} gl_Position = p; }}\n"
            );
            assert!(source.len() > 340 * count, "{}", source.len());
            let before = thread_time();
            let compiled = compile(&source, LONGEST_TRANSLATION);
            println!("{} bytes: {:?}", source.len(), thread_time() - before);
            assert!(compiled.command.is_some(), "{}", compiled.info_log);
        }
    }

    /// Otherwise a busy computer would refuse the shaders of ordinary pages.
    #[test]
    fn check_34_the_time_that_a_thread_waits_does_not_count() {
        let before = thread_time();
        std::thread::sleep(Duration::from_millis(500));
        let counted = thread_time() - before;
        assert!(counted < Duration::from_millis(250), "{counted:?}");
    }

    /// ANGLE reads bytes, and each byte of such a character is a token.
    #[test]
    fn check_34_characters_outside_ascii_count_for_each_byte() {
        for character in ["\u{e9}", "\u{20ac}", "\u{1d11e}"] {
            let work = MacroWork::of(&format!("#define A {}\nA\n", character.repeat(10)));
            let bytes = 10 * character.len() as u64;
            assert!(work.unwrap().all >= 2 * bytes, "{character}: {work:?}");

            let one_use = |bytes| {
                let body = character.repeat(bytes / character.len());
                MacroWork::of(&format!("#define A() {body}\nA()\n")).unwrap()
            };
            assert!(!one_use(9_800).is_too_much(), "{character}");
            assert!(one_use(19_600).is_too_much(), "{character}");

            // Where ANGLE does not look, such a character is fine.
            let source = format!(
                "#if 0\n{character}\n#endif\n// {character}\nvoid main() {{ gl_Position = vec4(1.0); }}\n"
            );
            assert!(translate_in_time(source).is_some(), "{character}");
        }
    }

    /// The look at the macros has an end itself, whatever they are.
    #[test]
    fn check_34_the_look_at_macros_ends() {
        let mut deep = String::from("#define A0 1\n");
        for level in 1..=20_000 {
            deep += &format!("#define A{level} A{}\n", level - 1);
        }
        deep += "#if A20000\n#endif\n";
        let names: String = (0..30).map(|name| format!(" M{name}")).collect();
        let mut knotted = String::new();
        for name in 0..30 {
            knotted += &format!("#define M{name}{names}\n");
        }
        knotted += "#if M0\n#endif\n";
        let parameters: Vec<String> = (0..=1_000).map(|name| format!("p{name}")).collect();
        let wide = format!("#define M({})\n", parameters.join(","));
        for source in [deep, knotted, wide] {
            let source = format!("{source}void main() {{ gl_Position = vec4(1.0); }}\n");
            assert_eq!(translate_in_time(source.clone()), None);
            assert_eq!(MacroWork::of(&source), None);
        }
    }

    /// Each of these is a source as pages have them, or odd but valid.
    #[test]
    fn check_34_other_macros_are_translated() {
        let main = "void main() { gl_Position = vec4(1.0); }\n";
        let long = "x".repeat(300);
        let nested = format!("{}1.0{}", "U(".repeat(12), ", 2.0)".repeat(12));
        for source in [
            format!("{}void main() {{ A10 }}\n", doubled(10, ";")),
            format!("{}#if 1 A10\n#endif\n{main}", doubled(10, "+ 1")),
            format!("#define U(a, b) min(a, b)\nvoid main() {{ gl_Position.x = {nested}; }}\n"),
            // Two names for each other, but never at one time.
            format!("#if 1\n#define p q\n#else\n#define q p\n#endif\nuniform float p;\n{main}"),
            // A macro in its own body.
            format!("#define q q\n#define f(x) f(x)\nfloat f(float q) {{ return q; }}\n{main}"),
            // A name of a macro with arguments that is not called.
            format!(
                "#define f(x) x\n#if defined(f) && defined f\n#endif\nuniform float f;\n{main}"
            ),
            // A call that begins in a macro and ends behind it.
            format!("#define m(a)\n#define a m((a)\na)\n{main}"),
            format!("#define m\\\n(a, /* b\n */ b) a\nuniform float m(c, );\n{main}"),
            format!("#version 300 es\n#define c 1\nuniform float {long};\n{main}"),
        ] {
            assert!(translate_in_time(source.clone()).is_some(), "{source}");
        }
    }

    /// A shader is translated as the kind that the driver has it as.
    #[test]
    fn check_34_a_source_is_of_the_kind_of_its_shader() {
        let context = (WebGLVersion::WebGL2, GlType::Gl, GLSL_460);
        let fragment = "precision mediump float; void main() { gl_FragColor = vec4(1.0); }";
        assert!(translate(context, FRAGMENT, fragment, NONE).is_some());
        assert_eq!(translate(context, VERTEX, fragment, NONE), None);
    }
}
