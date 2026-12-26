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
//! values that meet at branches. The factors are fitted to figures measured with shapes that
//! are slow to compile. It is an estimate: a shape that nobody has found may pass it.

use wasmparser::{
    BlockType, FuncValidator, FuncValidatorAllocations, Operator, Parser, ValidPayload, Validator,
    WasmModuleResources,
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
        Return |
        Unreachable |
        I32Const { .. } |
        I64Const { .. } |
        F32Const { .. } |
        F64Const { .. } |
        RefNull { .. } => 0,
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
    let mut operators = body.get_operators_reader()?;
    while !operators.eof() {
        let (operator, offset) = operators.read_with_offset()?;
        function.op(offset, &operator)?;
        highest = highest.max(function.operand_stack_height());
        let resources = function.resources();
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
            Operator::ReturnCallIndirect { type_index, .. } => {
                counted.blocks += 1;
                let (params, results) = signature(resources, type_index);
                24_000 + 1_000 * (params + results)
            },
            _ => weight(&operator),
        };
        counted.operators = counted.operators.saturating_add(takes);
        match operator {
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
            Operator::Br { .. } | Operator::BrIf { .. } => counted.branches += 1,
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
    Ok(counted)
}

const TOO_COMPLEX: Refusal = Refusal::Limit("the module is too complex to be compiled");

/// Refuses a module that is estimated to take too much to compile.
///
/// The functions are validated here too: Wasmtime validates each as it comes to it, so a fault
/// in a later one must not leave an earlier one unlooked at.
pub(super) fn check(bytes: &[u8]) -> Result<(), Refusal> {
    let invalid = |error: wasmparser::BinaryReaderError| Refusal::Invalid(error.to_string());
    let mut validator = Validator::new_with_features(FEATURES_ON);
    let mut allocations = FuncValidatorAllocations::default();
    let (mut functions, mut module, mut branches) = (0_u32, 0_u64, 0_u64);
    for payload in Parser::new(0).parse_all(bytes) {
        let payload = payload.map_err(invalid)?;
        let ValidPayload::Func(function, body) = validator.payload(&payload).map_err(invalid)?
        else {
            continue;
        };
        let ty = function.ty;
        let mut function = function.into_validator(allocations);
        let counted = count(&mut function, ty, &body).map_err(invalid)?;
        allocations = function.into_allocations();
        functions += 1;
        module = module.saturating_add(counted.all());
        branches = branches.saturating_add(counted.meeting().saturating_sub(ORDINARY));
        if functions > FUNCTIONS ||
            counted.all() > FUNCTION ||
            module > MODULE ||
            branches > BRANCHES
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
