// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the JavaScript interface asks of a module and Wasmtime does not tell: the custom
//! sections, and the index of each exported function, which is the `name` of its function object.
//!
//! It reads a module that Wasmtime has compiled, so a module is well formed here. Anything that
//! is not ends the reading.

use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Sections {
    /// Name and bytes of each custom section, in order.
    pub(super) custom: Vec<(String, Vec<u8>)>,
    /// The function index of each export of a function, by the export's name.
    pub(super) function_exports: HashMap<String, u32>,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Option<u8> {
        let (first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*first)
    }

    /// An unsigned LEB128 number of 32 bits.
    fn number(&mut self) -> Option<u32> {
        let mut value = 0u32;
        for shift in (0..35).step_by(7) {
            let byte = self.byte()?;
            value |= u32::from(byte & 0x7f).checked_shl(shift)?;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }

    fn bytes(&mut self, length: usize) -> Option<&'a [u8]> {
        let (bytes, rest) = (self.0.get(..length)?, self.0.get(length..)?);
        self.0 = rest;
        Some(bytes)
    }

    fn name(&mut self) -> Option<&'a str> {
        let length = self.number()?;
        std::str::from_utf8(self.bytes(length as usize)?).ok()
    }
}

const CUSTOM: u8 = 0;
const EXPORT: u8 = 7;
const FUNCTION: u8 = 0;

pub(super) fn read(module: &[u8]) -> Sections {
    let mut sections = Sections::default();
    // The magic number and the version.
    let mut reader = Reader(module.get(8..).unwrap_or_default());
    while let Some(id) = reader.byte() {
        let Some(body) = reader
            .number()
            .and_then(|length| reader.bytes(length as usize))
        else {
            break;
        };
        let mut body = Reader(body);
        match id {
            CUSTOM => {
                if let Some(name) = body.name() {
                    sections.custom.push((name.to_owned(), body.0.to_vec()));
                }
            },
            EXPORT => {
                for _ in 0..body.number().unwrap_or(0) {
                    let (Some(name), Some(kind), Some(index)) =
                        (body.name(), body.byte(), body.number())
                    else {
                        break;
                    };
                    if kind == FUNCTION {
                        sections.function_exports.insert(name.to_owned(), index);
                    }
                }
            },
            _ => {},
        }
    }
    sections
}
