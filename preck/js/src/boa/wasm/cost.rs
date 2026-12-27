// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What compiling a module is likely to take, said before it is compiled
//! (`docs/design/boa-swap/milestone-8.md`, section 7).
//!
//! Cranelift cannot be stopped and does not say what it takes; an allocation that fails in it
//! ends the process. So each function is read once, and what was measured to be large is added
//! up: its bytes and declared locals, what each operator takes (a load, a conversion or a call
//! is many instructions), the values that calls pass, the values that blocks pass on and the
//! values that meet at branches.
//!
//! Wasmtime compiles more than the code section holds, so the other sections are read too:
//! trampolines for each function type and each function that can be reached from outside, one
//! function that starts an instance, and images of memories and tables.
//!
//! What a function's compiled code leaves behind until the whole module is compiled counts as
//! kept too.
//!
//! The factors are fitted to figures measured with shapes that are slow to compile. It is an
//! estimate: a shape that nobody has found may pass it.

use wasmparser::{
    AbstractHeapType, BinaryReaderError, BlockType, ConstExpr, DataKind, ElementItems, ElementKind,
    ExternalKind, FuncValidator, FuncValidatorAllocations, HeapType, Operator, Parser, Payload,
    TableInit, TypeRef, ValType, ValidPayload, Validator, WasmModuleResources,
};

use super::{FEATURES_ON, Refusal};

/// The most that compiling one function may be estimated to take, in bytes.
const FUNCTION: u64 = 512 << 20;

/// The most that the estimates of a module's functions may come to, all together. It bounds how
/// long one compile runs: compiling does not hold what a function took once the function is
/// done.
const MODULE: u64 = 12 << 30;

/// The most that the estimates for branches may come to, all functions of a module together:
/// they are the slowest to compile.
const BRANCHES: u64 = 2 << 30;

/// What one function may have for its branches without counting for [`BRANCHES`]: every
/// function of an ordinary program has this much.
const ORDINARY: u64 = 128 << 10;

/// The most functions of a module. Each leaves something behind when it is compiled, however
/// small it is.
const FUNCTIONS: u32 = 50_000;

/// The most that may be estimated to stay until the whole module is compiled: the compiled code
/// of the functions, the trampolines, and the images of memories and tables.
const KEPT: u64 = 256 << 20;

/// The part of what a function's operators are estimated to take that stays when the function is
/// done, as its code and what is kept with it: one in this many.
const CODE_PART: u64 = 32;

/// What a trampoline is estimated to leave behind: by itself, and for each of its values.
const TRAMPOLINE: u64 = 6_000;
const TRAMPOLINE_VALUE: u64 = 200;

/// What the function that starts an instance is estimated to take for each element of an
/// element segment that it applies or fills, and for each data segment that it copies.
const ACTIVE_ELEMENT: u64 = 10_500;
const PASSIVE_ELEMENT: u64 = 5_000;
const DATA_SEGMENT: u64 = 36_000;

/// As Wasmtime has them: a memory's image up to this size is always made, and no table with
/// more elements than this gets one.
const MEMORY_IMAGE: u64 = 16 << 20;
const TABLE_IMAGE_ELEMENTS: u64 = 1 << 20;

/// What an element of a table's image is estimated to take, in the compiler and in the module.
const TABLE_IMAGE_ELEMENT: u64 = 16;

/// What reading or writing an `externref` of a table or a global takes: the collector's barrier.
const REFERENCE_BARRIER: u64 = 64_000;

/// What an `externref` that is alive at a call takes, for each call: it is put on the stack
/// before and read back after.
const ALIVE_AT_CALL: u64 = 80;

/// Whether the collector follows values of this type. `funcref` is not one.
fn collected(ty: ValType) -> bool {
    let ValType::Ref(ty) = ty else {
        return false;
    };
    matches!(
        ty.heap_type(),
        HeapType::Abstract {
            ty: AbstractHeapType::Extern | AbstractHeapType::Exn,
            ..
        }
    )
}

/// What one function has of what is counted.
#[derive(Clone, Copy, Default)]
struct Function {
    bytes: u64,
    /// Locals that are declared, written or not.
    locals: u64,
    /// The estimate for what each operator takes by itself.
    operators: u64,
    /// Blocks, and places where control can go two ways.
    blocks: u64,
    branches: u64,
    /// Locals that are written, and the most values on the stack.
    values: u64,
    /// The blocks that pass values on, weighted by their kind.
    joins: u64,
    /// The values that these pass on, weighted the same way.
    joined: u64,
    /// The places at which the collector may run.
    safepoints: u64,
    /// The most `externref`s that may be alive at one.
    references: u64,
}

impl Function {
    /// The estimate for the values that meet at branches.
    fn meeting(&self) -> u64 {
        let pairs = self.branches.saturating_mul(self.values);
        let alive = self.branches.min(self.values);
        pairs
            .saturating_mul(150)
            .saturating_add(alive.saturating_mul(alive).saturating_mul(680))
    }

    fn all(&self) -> u64 {
        // What blocks pass on costs with the square: each block with all the values.
        let passed_on = self.joins.saturating_mul(self.joined).saturating_mul(5);
        [
            self.meeting(),
            passed_on,
            self.operators,
            self.safepoints
                .saturating_mul(self.references)
                .saturating_mul(ALIVE_AT_CALL),
            self.bytes.saturating_mul(25),
            self.locals.saturating_mul(400),
            (self.blocks + self.branches).saturating_mul(1_500),
            10_000,
        ]
        .into_iter()
        .fold(0, u64::saturating_add)
    }

    /// A block, `if` or loop that takes or gives `values`. An `if` has two ways into its end,
    /// and a loop has its values at its start and at its end.
    fn join(&mut self, weight: u64, values: u64) {
        if values > 0 {
            self.joins += weight;
            self.joined = self.joined.saturating_add(weight * values);
        }
    }
}

/// What an operator takes by itself. Calls are counted apart.
fn weight(operator: &Operator) -> u64 {
    use Operator::*;
    match operator {
        // No instruction of their own, or counted with the branches.
        LocalGet { .. } |
        LocalSet { .. } |
        LocalTee { .. } |
        Drop |
        Nop |
        End |
        Else |
        Block { .. } |
        If { .. } |
        Br { .. } |
        BrIf { .. } |
        BrTable { .. } |
        BrOnNull { .. } |
        BrOnNonNull { .. } |
        Return |
        Unreachable |
        I32Const { .. } |
        I64Const { .. } |
        F32Const { .. } |
        F64Const { .. } |
        RefNull { .. } |
        TryTable { .. } => 0,
        // Calls into the runtime, which allocates the exception.
        Throw { .. } | ThrowRef => 24_000,
        // Each looks for an interrupt. Many of them in one function are slow.
        Loop { .. } => 14_000,
        I32Add |
        I32Sub |
        I32Mul |
        I32And |
        I32Or |
        I32Xor |
        I32Shl |
        I32ShrS |
        I32ShrU |
        I32Rotl |
        I32Rotr |
        I64Add |
        I64Sub |
        I64Mul |
        I64And |
        I64Or |
        I64Xor |
        I64Shl |
        I64ShrS |
        I64ShrU |
        I64Rotl |
        I64Rotr |
        Select |
        TypedSelect { .. } |
        I32WrapI64 |
        I64ExtendI32S |
        I64ExtendI32U |
        I32Extend8S |
        I32Extend16S |
        I64Extend8S |
        I64Extend16S |
        I64Extend32S => 200,
        I32Eqz | I32Eq | I32Ne | I32LtS | I32LtU | I32GtS | I32GtU | I32LeS | I32LeU | I32GeS |
        I32GeU | I64Eqz | I64Eq | I64Ne | I64LtS | I64LtU | I64GtS | I64GtU | I64LeS | I64LeU |
        I64GeS | I64GeU | I32Clz | I32Ctz | I32Popcnt | I64Clz | I64Ctz | I64Popcnt => 500,
        I32DivS | I32DivU | I32RemS | I32RemU | I64DivS | I64DivU | I64RemS | I64RemU => 700,
        GlobalGet { .. } | GlobalSet { .. } => 600,
        MemorySize { .. } | TableSize { .. } => 1_200,
        // Each has its bounds check.
        I32Load { .. } |
        I64Load { .. } |
        F32Load { .. } |
        F64Load { .. } |
        I32Load8S { .. } |
        I32Load8U { .. } |
        I32Load16S { .. } |
        I32Load16U { .. } |
        I64Load8S { .. } |
        I64Load8U { .. } |
        I64Load16S { .. } |
        I64Load16U { .. } |
        I64Load32S { .. } |
        I64Load32U { .. } |
        I32Store { .. } |
        I64Store { .. } |
        F32Store { .. } |
        F64Store { .. } |
        I32Store8 { .. } |
        I32Store16 { .. } |
        I64Store8 { .. } |
        I64Store16 { .. } |
        I64Store32 { .. } |
        V128Load { .. } |
        V128Store { .. } => 3_000,
        DataDrop { .. } | ElemDrop { .. } => 2_000,
        RefFunc { .. } => 5_000,
        // Calls into the runtime.
        TableSet { .. } => 8_000,
        TableGet { .. } => 20_000,
        MemoryGrow { .. } => 24_000,
        MemoryFill { .. } => 32_000,
        MemoryCopy { .. } | MemoryInit { .. } => 40_000,
        TableGrow { .. } | TableFill { .. } | TableCopy { .. } | TableInit { .. } => 128_000,
        // Floats, conversions, vectors and whatever is not named here.
        _ => 6_000,
    }
}

/// The values that a function of the type `index` takes, and that it gives.
fn signature(resources: &impl WasmModuleResources, index: u32) -> (u64, u64) {
    resources.sub_type_at(index).map_or((0, 0), |ty| {
        let function = ty.composite_type.unwrap_func();
        (
            function.params().len() as u64,
            function.results().len() as u64,
        )
    })
}

/// Reads one function, of the type `ty`, and counts what it has.
fn count<R: WasmModuleResources>(
    function: &mut FuncValidator<R>,
    ty: u32,
    body: &wasmparser::FunctionBody,
) -> Result<Function, wasmparser::BinaryReaderError> {
    let (params, results) = signature(function.resources(), ty);
    let mut counted = Function {
        bytes: body.range().len() as u64,
        operators: (params + results) * 200,
        ..Function::default()
    };
    function.read_locals(&mut body.get_binary_reader())?;
    counted.locals = u64::from(function.len_locals()).saturating_sub(params);
    let mut written = vec![false; function.len_locals() as usize];
    let mut highest = 0;
    let mut stacked = false;
    let mut operators = body.get_operators_reader()?;
    // The handlers of each block that is open, and of all of them. A call or a throw inside
    // may go to each: that is a branch.
    let mut open: Vec<u64> = Vec::new();
    let mut handlers = 0_u64;
    while !operators.eof() {
        let (operator, offset) = operators.read_with_offset()?;
        function.op(offset, &operator)?;
        highest = highest.max(function.operand_stack_height());
        stacked |= function
            .get_operand_type(0)
            .flatten()
            .is_some_and(collected);
        let resources = function.resources();
        let global = |index| {
            resources
                .global_at(index)
                .is_some_and(|global| collected(global.content_type))
        };
        let table = |index| {
            resources
                .table_at(index)
                .is_some_and(|table| collected(ValType::Ref(table.element_type)))
        };
        let barrier = match operator {
            Operator::GlobalGet { global_index } | Operator::GlobalSet { global_index } => {
                global(global_index)
            },
            Operator::TableGet { table: index } | Operator::TableSet { table: index } => {
                table(index)
            },
            _ => false,
        };
        // Calls, the check for an interrupt, and what calls into the runtime.
        if barrier ||
            matches!(
                operator,
                Operator::Call { .. } |
                    Operator::ReturnCall { .. } |
                    Operator::CallIndirect { .. } |
                    Operator::ReturnCallIndirect { .. } |
                    Operator::CallRef { .. } |
                    Operator::ReturnCallRef { .. } |
                    Operator::Loop { .. } |
                    Operator::MemoryGrow { .. } |
                    Operator::MemoryFill { .. } |
                    Operator::MemoryCopy { .. } |
                    Operator::MemoryInit { .. } |
                    Operator::TableGrow { .. } |
                    Operator::TableFill { .. } |
                    Operator::TableCopy { .. } |
                    Operator::TableInit { .. } |
                    Operator::Throw { .. } |
                    Operator::ThrowRef
            )
        {
            counted.safepoints += 1;
        }
        let passed = |blockty| match blockty {
            BlockType::Empty => 0,
            BlockType::Type(_) => 1,
            BlockType::FuncType(index) => {
                let (params, results) = signature(resources, index);
                params.max(results)
            },
        };
        let takes = match operator {
            Operator::Call { function_index } | Operator::ReturnCall { function_index } => {
                let values = resources
                    .type_id_of_function(function_index)
                    .map_or(0, |id| {
                        let ty = resources.sub_type_at_id(id).composite_type.unwrap_func();
                        (ty.params().len() + ty.results().len()) as u64
                    });
                4_000 + 1_000 * values
            },
            Operator::CallIndirect { type_index, .. } |
            Operator::ReturnCallIndirect { type_index, .. } |
            Operator::CallRef { type_index } |
            Operator::ReturnCallRef { type_index } => {
                counted.blocks += 1;
                let (params, results) = signature(resources, type_index);
                24_000 + 1_000 * (params + results)
            },
            _ if barrier => REFERENCE_BARRIER,
            _ => weight(&operator),
        };
        counted.operators = counted.operators.saturating_add(takes);
        match operator {
            Operator::Call { .. } |
            Operator::CallIndirect { .. } |
            Operator::CallRef { .. } |
            Operator::Throw { .. } |
            Operator::ThrowRef => counted.branches = counted.branches.saturating_add(handlers),
            _ => {},
        }
        match operator {
            Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => open.push(0),
            Operator::TryTable { ref try_table } => {
                let catches = try_table.catches.len() as u64;
                open.push(catches);
                handlers += catches;
            },
            Operator::End => handlers -= open.pop().unwrap_or(0),
            _ => {},
        }
        match operator {
            Operator::TryTable { ref try_table } => {
                counted.blocks += 1;
                counted.branches += try_table.catches.len() as u64;
                counted.join(1, passed(try_table.ty));
            },
            Operator::Block { blockty } => {
                counted.blocks += 1;
                counted.join(1, passed(blockty));
            },
            Operator::If { blockty } => {
                counted.blocks += 1;
                counted.branches += 1;
                counted.join(2, passed(blockty));
            },
            Operator::Loop { blockty } => {
                counted.blocks += 1;
                counted.join(3, passed(blockty));
            },
            Operator::Else => counted.blocks += 1,
            Operator::Br { .. } |
            Operator::BrIf { .. } |
            Operator::BrOnNull { .. } |
            Operator::BrOnNonNull { .. } => counted.branches += 1,
            Operator::BrTable { targets } => {
                counted.branches += u64::from(targets.len()) + 1;
            },
            Operator::LocalSet { local_index } | Operator::LocalTee { local_index } => {
                written[local_index as usize] = true;
            },
            _ => {},
        }
    }
    counted.values = written.iter().filter(|written| **written).count() as u64 + u64::from(highest);
    // Parameters are alive without being written.
    let locals = (0..function.len_locals())
        .filter(|index| u64::from(*index) < params || written[*index as usize])
        .filter(|index| function.get_local_type(*index).is_some_and(collected))
        .count() as u64;
    counted.references = locals + if stacked { u64::from(highest) } else { 0 };
    Ok(counted)
}

/// A table, as far as Wasmtime's image of it goes.
struct Table {
    /// Its length when the module is instantiated; `None` if it gets no image.
    length: Option<u64>,
    /// The elements of the image.
    image: u64,
}

/// A memory that the module defines: its bytes at the start, and what its data segments span.
struct Memory {
    bytes: u64,
    first: u64,
    end: u64,
}

/// What is read of the sections around the code.
#[derive(Default)]
struct Outside {
    /// The values that a function of each type takes and gives, together.
    types: Vec<u64>,
    /// The type of each function, the imported ones first.
    functions: Vec<u32>,
    imported: usize,
    /// The functions that can be reached from outside the module: each has a trampoline.
    escaped: Vec<bool>,
    tables: Vec<Table>,
    /// `None` for an imported memory.
    memories: Vec<Option<Memory>>,
    /// Set from the first element segment that Wasmtime applies in code: so are all after it.
    elements_in_code: bool,
    /// The estimate for the function that starts an instance.
    startup: u64,
    /// The estimate for what stays of compiled code, trampolines and memories' images.
    kept: u64,
}

/// The value of an expression that is one `i32.const`.
fn constant(expression: &ConstExpr) -> Option<u64> {
    let mut operators = expression.get_operators_reader();
    match (operators.read(), operators.read()) {
        (Ok(Operator::I32Const { value }), Ok(Operator::End)) => {
            Some(u64::from(value.cast_unsigned()))
        },
        _ => None,
    }
}

impl Outside {
    fn escape(&mut self, function: u32) {
        let index = function as usize;
        if index < self.imported || self.escaped.get(index) == Some(&true) {
            return;
        }
        if index >= self.escaped.len() {
            self.escaped.resize(index + 1, false);
        }
        self.escaped[index] = true;
        let values = self
            .functions
            .get(index)
            .and_then(|ty| self.types.get(*ty as usize))
            .map_or(0, |values| *values);
        self.trampoline(values);
    }

    fn trampoline(&mut self, values: u64) {
        self.kept = self
            .kept
            .saturating_add(TRAMPOLINE + TRAMPOLINE_VALUE * values);
    }

    fn starts(&mut self, takes: u64) {
        self.startup = self.startup.saturating_add(takes);
    }

    /// What the operators of a constant expression take in code. The functions that it names
    /// can be reached from outside.
    fn expression(&mut self, expression: &ConstExpr) -> Result<u64, BinaryReaderError> {
        let mut takes = 0_u64;
        let mut operators = expression.get_operators_reader();
        while !operators.eof() {
            let operator = operators.read()?;
            match operator {
                Operator::End => continue,
                Operator::RefFunc { function_index } => self.escape(function_index),
                _ => {},
            }
            takes = takes.saturating_add(weight(&operator).max(200));
        }
        Ok(takes)
    }

    fn read(&mut self, payload: &Payload) -> Result<(), BinaryReaderError> {
        match payload {
            Payload::TypeSection(types) => {
                for ty in types.clone().into_iter_err_on_gc_types() {
                    let ty = ty?;
                    let values = (ty.params().len() + ty.results().len()) as u64;
                    self.types.push(values);
                    self.trampoline(values);
                }
            },
            Payload::ImportSection(imports) => {
                for import in imports.clone().into_imports() {
                    match import?.ty {
                        TypeRef::Func(ty) | TypeRef::FuncExact(ty) => {
                            self.functions.push(ty);
                            self.imported += 1;
                        },
                        TypeRef::Table(_) => self.tables.push(Table {
                            length: None,
                            image: 0,
                        }),
                        TypeRef::Memory(_) => self.memories.push(None),
                        TypeRef::Global(_) | TypeRef::Tag(_) => {},
                    }
                }
            },
            Payload::FunctionSection(functions) => {
                for ty in functions.clone() {
                    self.functions.push(ty?);
                }
            },
            Payload::TableSection(tables) => {
                for table in tables.clone() {
                    let table = table?;
                    let ty = table.ty;
                    // A table with an initial value is filled when the instance starts,
                    // and gets no image.
                    let mut image = ty.element_type.is_func_ref();
                    if let TableInit::Expr(value) = &table.init {
                        let takes = self.expression(value)?;
                        self.starts(
                            takes.saturating_add(weight(&Operator::TableFill { table: 0 })),
                        );
                        image = false;
                    }
                    self.tables.push(Table {
                        length: image.then_some(ty.initial),
                        image: 0,
                    });
                }
            },
            Payload::MemorySection(memories) => {
                for memory in memories.clone() {
                    self.memories.push(Some(Memory {
                        bytes: memory?.initial.saturating_mul(1 << 16),
                        first: u64::MAX,
                        end: 0,
                    }));
                }
            },
            Payload::GlobalSection(globals) => {
                for global in globals.clone() {
                    let global = global?;
                    let mut takes = self.expression(&global.init_expr)?;
                    if collected(global.ty.content_type) {
                        takes = takes.saturating_add(REFERENCE_BARRIER);
                    }
                    self.starts(
                        takes.saturating_add(weight(&Operator::GlobalSet { global_index: 0 })),
                    );
                }
            },
            Payload::ExportSection(exports) => {
                for export in exports.clone() {
                    let export = export?;
                    if matches!(export.kind, ExternalKind::Func | ExternalKind::FuncExact) {
                        self.escape(export.index);
                    }
                }
            },
            Payload::ElementSection(elements) => {
                for element in elements.clone() {
                    self.element(element?)?;
                }
            },
            Payload::DataSection(data) => self.data(data.clone())?,
            _ => {},
        }
        Ok(())
    }

    fn element(&mut self, element: wasmparser::Element) -> Result<(), BinaryReaderError> {
        let (mut count, mut expressions) = (0_u64, None);
        match element.items {
            ElementItems::Functions(functions) => {
                for function in functions {
                    self.escape(function?);
                    count += 1;
                }
            },
            ElementItems::Expressions(ty, items) => {
                let barrier = if collected(ValType::Ref(ty)) {
                    REFERENCE_BARRIER
                } else {
                    0
                };
                let mut takes = 0_u64;
                for item in items {
                    takes = takes
                        .saturating_add(self.expression(&item?)?)
                        .saturating_add(barrier);
                    count += 1;
                }
                expressions = Some(takes);
            },
        }
        match element.kind {
            ElementKind::Declared => {},
            ElementKind::Passive => self.starts(
                count
                    .saturating_mul(PASSIVE_ELEMENT)
                    .saturating_add(expressions.unwrap_or(0)),
            ),
            ElementKind::Active {
                table_index,
                offset_expr,
            } => {
                // As `try_func_table_init` of `wasmtime-environ` decides.
                if !self.elements_in_code &&
                    expressions.is_none() &&
                    let Some(offset) = constant(&offset_expr) &&
                    let Some(table) = self.tables.get_mut(table_index.unwrap_or(0) as usize) &&
                    let Some(length) = table.length &&
                    offset + count <= length.min(TABLE_IMAGE_ELEMENTS)
                {
                    table.image = table.image.max(offset + count);
                } else {
                    self.elements_in_code = true;
                    let offset = self.expression(&offset_expr)?;
                    self.starts(
                        count
                            .saturating_mul(ACTIVE_ELEMENT)
                            .saturating_add(expressions.unwrap_or(0))
                            .saturating_add(offset),
                    );
                }
            },
        }
        Ok(())
    }

    /// Wasmtime makes an image of each memory, or has the start-up function copy every
    /// segment.
    fn data(&mut self, data: wasmparser::DataSectionReader) -> Result<(), BinaryReaderError> {
        let (mut image, mut segments, mut offsets) = (true, 0_u64, 0_u64);
        for segment in data {
            let segment = segment?;
            let DataKind::Active {
                memory_index,
                offset_expr,
            } = segment.kind
            else {
                continue;
            };
            segments += 1;
            offsets = offsets.saturating_add(self.expression(&offset_expr)?);
            let length = segment.data.len() as u64;
            match (
                self.memories.get_mut(memory_index as usize),
                constant(&offset_expr),
            ) {
                (Some(Some(memory)), Some(offset)) if offset + length <= memory.bytes => {
                    if length > 0 {
                        memory.first = memory.first.min(offset);
                        memory.end = memory.end.max(offset + length);
                    }
                },
                _ => image = false,
            }
        }
        let mut spanned = 0_u64;
        for memory in self.memories.iter().flatten() {
            let span = memory.end.saturating_sub(memory.first);
            image &= span <= MEMORY_IMAGE;
            spanned = spanned.saturating_add(span);
        }
        if image {
            // Made, and then copied into the module.
            self.kept = self.kept.saturating_add(spanned.saturating_mul(2));
        } else {
            self.starts(
                segments
                    .saturating_mul(DATA_SEGMENT)
                    .saturating_add(offsets),
            );
        }
        Ok(())
    }

    /// The estimate for all that stays until the module is compiled.
    fn all_kept(&self) -> u64 {
        self.tables
            .iter()
            .map(|table| table.image.saturating_mul(TABLE_IMAGE_ELEMENT))
            .fold(self.kept, u64::saturating_add)
    }
}

const TOO_COMPLEX: Refusal = Refusal::Limit("the module is too complex to be compiled");

/// Refuses a module that is estimated to take too much to compile.
///
/// The module is validated here too: Wasmtime validates each function as it comes to it, so a
/// fault in a later one must not leave an earlier one unlooked at.
pub(super) fn check(bytes: &[u8]) -> Result<(), Refusal> {
    let invalid = |error: wasmparser::BinaryReaderError| Refusal::Invalid(error.to_string());
    let mut validator = Validator::new_with_features(FEATURES_ON);
    let mut allocations = FuncValidatorAllocations::default();
    let (mut functions, mut module, mut branches) = (0_u32, 0_u64, 0_u64);
    let mut outside = Outside::default();
    for payload in Parser::new(0).parse_all(bytes) {
        let payload = payload.map_err(invalid)?;
        let ValidPayload::Func(function, body) = validator.payload(&payload).map_err(invalid)?
        else {
            outside.read(&payload).map_err(invalid)?;
            if outside.startup > FUNCTION ||
                module.saturating_add(outside.startup) > MODULE ||
                outside.all_kept() > KEPT
            {
                return Err(TOO_COMPLEX);
            }
            continue;
        };
        let ty = function.ty;
        let mut function = function.into_validator(allocations);
        let counted = count(&mut function, ty, &body).map_err(invalid)?;
        allocations = function.into_allocations();
        functions += 1;
        outside.kept = outside.kept.saturating_add(counted.operators / CODE_PART);
        module = module.saturating_add(counted.all());
        branches = branches.saturating_add(counted.meeting().saturating_sub(ORDINARY));
        if functions > FUNCTIONS ||
            counted.all() > FUNCTION ||
            module.saturating_add(outside.startup) > MODULE ||
            branches > BRANCHES ||
            outside.all_kept() > KEPT
        {
            return Err(TOO_COMPLEX);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn function(bytes: u64, blocks: u64, branches: u64, values: u64) -> u64 {
        Function {
            bytes,
            blocks,
            branches,
            values,
            ..Function::default()
        }
        .all()
    }

    fn number(mut value: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        while value >= 0x80 {
            bytes.push((value & 0x7f) as u8 | 0x80);
            value >>= 7;
        }
        bytes.push(value as u8);
        bytes
    }

    /// A section with `count` items.
    fn section(id: u8, count: usize, items: &[u8]) -> Vec<u8> {
        let body = [number(count), items.to_vec()].concat();
        [vec![id], number(body.len()), body].concat()
    }

    /// A module of one function without parameters. Type 0 takes `values` `i32`s, type 1 is
    /// the function's. `tables` and `elements` are whole sections, or empty.
    fn module(values: usize, tables: &[u8], elements: &[u8], body: &[u8]) -> Vec<u8> {
        let mut types = vec![0x60];
        types.extend(number(values));
        types.extend(vec![0x7f; values]);
        types.extend([0, 0x60, 0, 0]);
        let function = [body, &[0x0b]].concat();
        let function = [number(function.len()), function].concat();
        [
            b"\0asm\x01\0\0\0".to_vec(),
            section(1, 2, &types),
            section(3, 1, &[1]),
            tables.to_vec(),
            elements.to_vec(),
            section(10, 1, &function),
        ]
        .concat()
    }

    fn refused(module: &[u8]) -> bool {
        match check(module) {
            Ok(()) => false,
            Err(Refusal::Limit(_)) => true,
            Err(Refusal::Invalid(error)) => panic!("not a module: {error}"),
        }
    }

    #[test]
    fn a_call_through_a_reference_counts_as_a_call() {
        // No locals, then `unreachable`, so that the calls need no arguments.
        let body = [vec![0x00, 0x00], [0x14, 0x00].repeat(3_000)].concat();
        assert!(refused(&module(1_000, &[], &[], &body)));
    }

    /// A function with 1,000 locals that are written, and then `rest`.
    fn with_locals(rest: &[u8]) -> Vec<u8> {
        // One run of 1,000 locals of `i32`.
        let mut body = vec![0x01];
        body.extend(number(1_000));
        body.push(0x7f);
        for local in 0..1_000 {
            body.extend([0x41, 0x00, 0x21]);
            body.extend(number(local));
        }
        body.extend(rest);
        module(0, &[], &[], &body)
    }

    #[test]
    fn a_branch_on_a_reference_counts_as_a_branch() {
        // `ref.null func`, `br_on_null 0`, `drop`.
        let on_null = [0xd0, 0x70, 0xd5, 0x00, 0x1a].repeat(1_000);
        assert!(refused(&with_locals(&on_null)));
        // In a block of `(ref func)`: `ref.null func`, `br_on_non_null 0`.
        let on_non_null = [
            vec![0x02, 0x64, 0x70],
            [0xd0, 0x70, 0xd6, 0x00].repeat(1_000),
            vec![0x00, 0x0b, 0x1a],
        ]
        .concat();
        assert!(refused(&with_locals(&on_non_null)));
    }

    #[test]
    fn a_call_inside_a_handler_counts_a_branch_for_each_catch() {
        // Calls of the function itself.
        let calls = [0x10, 0x00].repeat(1_000);
        // `try_table` with 10 `catch_all` to the function's own end.
        let mut handled = vec![0x1f, 0x40, 10];
        handled.extend([0x02, 0x00].repeat(10));
        handled.extend(&calls);
        handled.push(0x0b);
        assert!(!refused(&with_locals(&calls)));
        assert!(refused(&with_locals(&handled)));
        // After the block they are calls like any other.
        let after = [&[0x1f, 0x40, 1, 0x02, 0x00, 0x0b][..], &calls].concat();
        assert!(!refused(&with_locals(&after)));
    }

    #[test]
    fn a_table_with_an_initial_value_gets_no_image() {
        let elements = [
            vec![0x00, 0x41, 0x00, 0x0b],
            number(55_000),
            vec![0x00; 55_000],
        ]
        .concat();
        let elements = section(9, 1, &elements);
        // A table of `funcref` of 60,000 elements, without an initial value and with
        // `ref.null func` as one.
        let plain = section(4, 1, &[vec![0x70, 0x00], number(60_000)].concat());
        let filled = section(
            4,
            1,
            &[
                vec![0x40, 0x00, 0x70, 0x00],
                number(60_000),
                vec![0xd0, 0x70, 0x0b],
            ]
            .concat(),
        );
        assert!(!refused(&module(0, &plain, &elements, &[0x00])));
        assert!(refused(&module(0, &filled, &elements, &[0x00])));
    }

    /// A module of one function `(externref)` with a table of one `externref`, a global of
    /// one, and the function itself to call.
    fn with_reference(body: &[u8]) -> Vec<u8> {
        let function = [&[0x00], body, &[0x0b]].concat();
        let function = [number(function.len()), function].concat();
        [
            b"\0asm\x01\0\0\0".to_vec(),
            section(1, 1, &[0x60, 1, 0x6f, 0]),
            section(3, 1, &[0]),
            section(4, 1, &[0x6f, 0x00, 0x01]),
            section(6, 1, &[0x6f, 0x01, 0xd0, 0x6f, 0x0b]),
            section(10, 1, &function),
        ]
        .concat()
    }

    #[test]
    fn a_reference_that_is_read_or_written_counts_its_barrier() {
        // `table.get`, `table.set`, `global.get` and `global.set`, each 10,000 times.
        for operators in [
            &[0x41, 0x00, 0x25, 0x00, 0x1a][..],
            &[0x41, 0x00, 0x20, 0x00, 0x26, 0x00],
            &[0x23, 0x00, 0x1a],
            &[0x20, 0x00, 0x24, 0x00],
        ] {
            assert!(!refused(&with_reference(&operators.repeat(1_000))));
            assert!(refused(&with_reference(&operators.repeat(10_000))));
        }
    }

    #[test]
    fn a_reference_that_is_alive_at_calls_counts_for_each() {
        // The parameter, and calls of the function itself with it.
        let calls = |count| [0x20, 0x00, 0x10, 0x00].repeat(count);
        // `table.get` 2,000 times, nothing dropped until the end: each is alive at all the
        // calls after it.
        let stacked = [
            [0x41, 0x00, 0x25, 0x00].repeat(2_000),
            calls(2_000),
            [0x1a].repeat(2_000),
        ]
        .concat();
        assert!(!refused(&with_reference(&calls(2_000))));
        assert!(refused(&with_reference(&stacked)));
    }

    /// The shapes that were measured, with what was counted in each.
    #[test]
    fn the_measured_shapes() {
        // A `br_table` of 50,000 targets with 100 locals: 29 s and 681 MiB.
        assert!(function(485_000, 50_000, 50_001, 102) > FUNCTION);
        // One across 10,000 live locals: 3.2 s and 907 MiB.
        assert!(function(130_000, 1_000, 1_001, 10_002) > FUNCTION);
        // 1,000 targets across 1,000 locals: 3.1 s and 821 MiB.
        assert!(function(22_000, 1_000, 1_001, 1_002) > FUNCTION);
        // 4,000 nested loops around 1,000 locals: 2.9 s and 427 MiB.
        assert!(function(40_000, 4_000, 4_000, 1_002) > FUNCTION);
        // Accepted: one long body, the locals of the largest number with no branch, and 100,000
        // nested blocks.
        assert!(function(7_654_300, 0, 0, 3) < FUNCTION);
        assert!(function(600_000, 0, 0, 50_000) < FUNCTION);
        assert!(function(700_000, 100_000, 100_000, 2) < FUNCTION);
    }
}
