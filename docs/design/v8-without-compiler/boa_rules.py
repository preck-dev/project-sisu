# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Whose work a function of Boa is, for parts.py. The first rule that a name meets counts."""

FIRST_CALL = r"LateFunction>::(compiled|compile|read)\b|finished_code"
WHOLE = r"script::Script>::(parse|parse_with|codeblock|prepare_run)\b"

RULES = [
    ("collections", r"^<boa_gc::(Collector|Allocator>::(manage_state|collect))|boa_gc::control"),
    (
        "text of the script",
        r"into_code_units|check::utf8|^<boa_engine::read_before::ReadBefore>::(table|keep)$|to_code_points|SourceText>::(new|collect)|str::validations|from_utf8_lossy",
    ),
    (
        "SCAN",
        r"^<boa_parser::check::Checker>::(next|name|string|number|template\w*|regex\w*|comment\w*|intern|byte|skip\w*|word|escape\w*|punctuator|operator|space\w*|line\w*|digits)(::|$)|^<?boa_parser::(lexer|source)|buffered_lexer|^<boa_interner::|boa_interner::",
    ),
    ("CHECK", r"^<?boa_parser::check"),
    (
        "SCOPES",
        r"scope_analyzer|analyze_scope|^<boa_ast::scope::Scope>::(analyze|escape|reorder)|^<?boa_engine::optimizer|optimize_statement_list|visit_with",
    ),
    ("PARSE", r"^<?boa_parser::|parse_late_body"),
    ("compile", r"^<?boa_engine::bytecompiler|global_declaration_instantiation_context|same_text|codeblock"),
    ("PARSE", r"drop_glue::<boa_ast|^<boa_ast"),
    (
        "literals and closures",
        r"^<boa_engine::vm::opcode::(push::(object|array|literal|class|environment)|get::function|define)\S*::operation|create_function_object|EnvironmentStack>::(push|close)|ObjectTemplate>::create|opcode::handle_(store_(object|new_array|small_array|regexp|new_object|empty)|get_function|push_(scope|function_environment|class)|define)",
    ),
    (
        "built-ins",
        r"^<boa_engine::builtins::(?!function::(OrdinaryFunction|late))|^boa_engine::builtins::(?!function::(function_call|function_construct|finished_code))|^<?regress::|^<boa_engine::object::builtins|iteration::\S*::operation|opcode::(await|generator)\S*::operation|^<?boa_engine::job",
    ),
    (
        "caches missed",
        r"JsObject>::(__\w+__|get|set|create_data_property\w*|define_property_or_throw|has_own_property|get_method)(::|$)|^boa_engine::object::internal_methods::(ordinary_(get|set|define|delete|has|own)|read_own_property|add_at_once|validate|append_at_once)|GetName\w*>::operation|instance_of",
    ),
    (
        "interpreter",
        r"run_simple|execute_one|execute_instruction|^<?boa_engine::vm::|function_call|function_construct|native_function_call|NativeFunction>::call|^<boa_engine::context::Context>::(run|handle_|next_opcode|unchanged)|^<boa_engine::object::jsobject::JsObject>::(call|construct)|CallValue|^boa_engine::recursion",
    ),
    ("outside", r"^preck_js_measure|^main$"),
]
