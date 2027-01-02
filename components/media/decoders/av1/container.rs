// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The container of AVIF (ISO/IEC 23008-12 and 14496-12): where the coded picture and its
//! transparency are in the file, and how the picture is cropped, turned and mirrored.
//!
//! Every count and offset is the file's own word. Nothing here takes more memory than the file
//! has bytes, and no list is walked once for each entry of another.

use std::borrow::Cow;

pub(crate) type Result<T> = std::result::Result<T, &'static str>;

const SHORT: &str = "a box is shorter than its fields";

/// Auxiliary pictures of one file that are looked at for the transparency.
const MAX_AUXILIARIES: usize = 16;

/// What an auxiliary picture that holds transparency calls itself.
const ALPHA: [&[u8]; 2] = [
    b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha\0",
    b"urn:mpeg:hevc:2015:auxid:1\0",
];

/// Properties that may be passed over, or are read below. Of another one that the file calls
/// essential we do not know what the picture is without it.
const KNOWN_PROPERTIES: [&[u8; 4]; 13] = [
    b"av1C", b"ispe", b"pixi", b"colr", b"auxC", b"irot", b"imir", b"clap", b"pasp", b"clli",
    b"mdcv", b"cclv", b"a1lx",
];

/// The fields of a `clap` box: width, height, and the offsets of the middle, each a numerator
/// and a denominator. The numerators of the offsets are signed.
pub(crate) type CleanAperture = [u32; 8];

#[derive(Default)]
pub(crate) struct Properties {
    /// The matrix (ITU-T H.273) and whether the samples use the full range.
    pub colour: Option<(u32, bool)>,
    pub crop: Option<CleanAperture>,
    /// Quarter turns against the clock.
    pub turns: u8,
    /// 0: top and bottom change places. 1: left and right do.
    pub mirror: Option<u8>,
    alpha: bool,
}

/// A picture as it is in the file.
pub(crate) struct File<'a> {
    pub colour: Cow<'a, [u8]>,
    pub alpha: Option<Cow<'a, [u8]>>,
    /// The colours are already multiplied with the transparency.
    pub premultiplied: bool,
    pub properties: Properties,
}

/// The fields of a box, read from the front.
#[derive(Clone, Copy)]
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn bytes(&mut self, length: usize) -> Result<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(length).ok_or(SHORT)?;
        self.0 = rest;
        Ok(head)
    }

    /// A number of up to 8 bytes. One of no bytes is 0.
    fn number(&mut self, length: usize) -> Result<u64> {
        Ok(self
            .bytes(length)?
            .iter()
            .fold(0, |number, byte| (number << 8) | u64::from(*byte)))
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.number(1)? as u8)
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(self.number(2)? as u16)
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(self.number(4)? as u32)
    }

    fn kind(&mut self) -> Result<[u8; 4]> {
        self.u32().map(u32::to_be_bytes)
    }

    /// The version and the flags of a full box.
    fn version(&mut self) -> Result<(u8, u32)> {
        let word = self.u32()?;
        Ok(((word >> 24) as u8, word & 0x00ff_ffff))
    }

    /// A field that is 4 bytes wide if `wide`, else 2.
    fn id(&mut self, wide: bool) -> Result<u32> {
        Ok(self.number(if wide { 4 } else { 2 })? as u32)
    }
}

/// The boxes in `input`, in order. It ends at one that is broken or has not arrived whole.
fn boxes(input: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut rest = Fields(input);
    std::iter::from_fn(move || {
        let whole = rest.0.len() as u64;
        let mut fields = rest;
        let size = fields.u32().ok()?;
        let kind = fields.kind().ok()?;
        let size = match size {
            0 => whole,
            1 => fields.number(8).ok()?,
            size => u64::from(size),
        };
        let header = whole - fields.0.len() as u64;
        let body = fields.bytes(size.checked_sub(header)?.try_into().ok()?);
        rest = fields;
        Some((kind, body.ok()?))
    })
}

fn child<'a>(input: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(input).find_map(|(found, body)| (&found == kind).then_some(body))
}

/// Whether the bytes start as an AVIF file does, a moving one included.
pub fn is_avif(input: &[u8]) -> bool {
    let Some((kind, body)) = boxes(input).next() else {
        return false;
    };
    // The main brand, its version, and the brands that the file is compatible with.
    &kind == b"ftyp" &&
        body.as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .any(|(at, brand)| at != 1 && (brand == b"avif" || brand == b"avis"))
}

pub(crate) fn parse(input: &[u8]) -> Result<File<'_>> {
    let meta = child(input, b"meta").and_then(|meta| meta.get(4..));
    if let Some(meta) = meta &&
        let Some(primary) = child(meta, b"pitm")
    {
        return still(input, meta, primary);
    }
    let moov = child(input, b"moov").ok_or("there is no picture in the file")?;
    moving(input, moov)
}

/// The picture that the file calls its primary one. A moving file has one too, as a rule.
fn still<'a>(input: &'a [u8], meta: &'a [u8], primary: &[u8]) -> Result<File<'a>> {
    let mut primary = Fields(primary);
    let (version, _) = primary.version()?;
    let id = primary.id(version > 0)?;

    let properties = properties(meta, id)?;
    let colour = item(input, meta, id)?;
    let references = child(meta, b"iref").unwrap_or_default();
    let mut alpha = None;
    for from in references_to(references, b"auxl", id).take(MAX_AUXILIARIES) {
        // A depth map is an auxiliary picture too. What cannot be read is none of ours.
        if self::properties(meta, from).is_ok_and(|properties| properties.alpha) {
            alpha = Some(from);
            break;
        }
    }
    let premultiplied =
        alpha.is_some_and(|alpha| references_to(references, b"prem", alpha).any(|from| from == id));
    Ok(File {
        colour,
        alpha: alpha.map(|alpha| item(input, meta, alpha)).transpose()?,
        premultiplied,
        properties,
    })
}

/// The items that have a reference of this kind to the item `to`.
fn references_to<'a>(
    references: &'a [u8],
    kind: &'a [u8; 4],
    to: u32,
) -> impl Iterator<Item = u32> + 'a {
    let wide = references.first().is_some_and(|version| *version > 0);
    boxes(references.get(4..).unwrap_or_default())
        .filter(move |(found, _)| found == kind)
        .filter_map(move |(_, body)| {
            let mut fields = Fields(body);
            let from = fields.id(wide).ok()?;
            let count = fields.u16().ok()?;
            (0..count)
                .map_while(|_| fields.id(wide).ok())
                .any(|found| found == to)
                .then_some(from)
        })
}

/// The bytes of an AV1 item.
fn item<'a>(input: &'a [u8], meta: &'a [u8], id: u32) -> Result<Cow<'a, [u8]>> {
    if &item_kind(meta, id)? != b"av01" {
        // `grid`: a picture put together from others.
        return Err("the picture is not one AV1 picture");
    }
    let mut table = Fields(child(meta, b"iloc").ok_or("there is no iloc box")?);
    let (version, _) = table.version()?;
    let sizes = table.u16()?;
    let size = |shift: u16| usize::from((sizes >> shift) & 15);
    let (offset_size, length_size, base_size) = (size(12), size(8), size(4));
    let index_size = if version > 0 { size(0) } else { 0 };
    if [offset_size, length_size, base_size, index_size]
        .iter()
        .any(|size| ![0, 4, 8].contains(size))
    {
        return Err("a number in the iloc box has a wrong size");
    }
    let extent_size = index_size + offset_size + length_size;
    for _ in 0..table.id(version > 1)? {
        let found = table.id(version > 1)?;
        let place = if version > 0 { table.u16()? & 15 } else { 0 };
        let other_file = table.u16()? != 0;
        let base = table.number(base_size)?;
        let count = usize::from(table.u16()?);
        // Skipped at once: extents of no bytes would cost time and nothing in the file.
        let mut extents = Fields(table.bytes(count * extent_size)?);
        if found != id {
            continue;
        }
        let source = match place {
            0 => input,
            1 => child(meta, b"idat").ok_or("there is no idat box")?,
            _ => return Err("the picture is made of another item"),
        };
        if other_file {
            return Err("the picture is in another file");
        }
        if count > 1 && extent_size == 0 {
            return Err("the parts of the picture have no place");
        }
        let mut data = Cow::Borrowed(&source[..0]);
        for _ in 0..count {
            extents.number(index_size)?;
            let offset = base
                .checked_add(extents.number(offset_size)?)
                .and_then(|offset| usize::try_from(offset).ok())
                .ok_or(SHORT)?;
            let length = extents.number(length_size)?;
            let mut part = source.get(offset..).ok_or(SHORT)?;
            if length > 0 {
                part = Fields(part).bytes(length.try_into().map_err(|_| SHORT)?)?;
            }
            // The same bytes may not be named again and again.
            if data.len() + part.len() > source.len() {
                return Err("the picture is longer than the file");
            }
            if count == 1 {
                data = Cow::Borrowed(part);
            } else {
                data.to_mut().extend_from_slice(part);
            }
        }
        return Ok(data);
    }
    Err("the picture has no place in the file")
}

fn item_kind(meta: &[u8], id: u32) -> Result<[u8; 4]> {
    let mut list = Fields(child(meta, b"iinf").ok_or("there is no iinf box")?);
    let (version, _) = list.version()?;
    list.id(version > 0)?;
    for (kind, body) in boxes(list.0) {
        let mut entry = Fields(body);
        let (version, _) = entry.version()?;
        if &kind != b"infe" || version < 2 || entry.id(version > 2)? != id {
            continue;
        }
        if entry.u16()? != 0 {
            return Err("the picture is encrypted");
        }
        return entry.kind();
    }
    Err("the picture is not in the iinf box")
}

fn properties(meta: &[u8], id: u32) -> Result<Properties> {
    let mut properties = Properties::default();
    let Some(all) = child(meta, b"iprp") else {
        return Ok(properties);
    };
    let Some((mut entries, wide)) = associations(all, id)? else {
        return Ok(properties);
    };
    let list: Vec<_> = boxes(child(all, b"ipco").unwrap_or_default()).collect();
    while !entries.0.is_empty() {
        let (essential, index) = if wide {
            let entry = entries.u16()?;
            (entry >> 15 != 0, usize::from(entry & 0x7fff))
        } else {
            let entry = entries.u8()?;
            (entry >> 7 != 0, usize::from(entry & 0x7f))
        };
        // They are counted from 1; 0 is none.
        let Some(index) = index.checked_sub(1) else {
            continue;
        };
        let (kind, body) = list.get(index).ok_or("a property is missing")?;
        if essential && !KNOWN_PROPERTIES.contains(&kind) {
            return Err("the picture needs a property that is not known");
        }
        properties.read(kind, body)?;
    }
    Ok(properties)
}

/// The numbers of the properties of an item, and whether each takes two bytes.
fn associations(all: &[u8], id: u32) -> Result<Option<(Fields<'_>, bool)>> {
    for (kind, body) in boxes(all) {
        if &kind != b"ipma" {
            continue;
        }
        let mut fields = Fields(body);
        let (version, flags) = fields.version()?;
        let wide = flags & 1 != 0;
        for _ in 0..fields.u32()? {
            let found = fields.id(version > 0)?;
            let count = usize::from(fields.u8()?);
            let entries = fields.bytes(if wide { 2 * count } else { count })?;
            if found == id {
                return Ok(Some((Fields(entries), wide)));
            }
        }
    }
    Ok(None)
}

impl Properties {
    fn read(&mut self, kind: &[u8; 4], body: &[u8]) -> Result<()> {
        let mut fields = Fields(body);
        match kind {
            b"colr" if body.starts_with(b"nclx") => {
                // The kind, the primaries and the transfer function.
                fields.bytes(8)?;
                self.colour = Some((fields.u16()?.into(), fields.u8()? >> 7 != 0));
            },
            b"clap" => {
                let mut crop = CleanAperture::default();
                for number in &mut crop {
                    *number = fields.u32()?;
                }
                self.crop = Some(crop);
            },
            b"irot" => self.turns = fields.u8()? & 3,
            b"imir" => self.mirror = Some(fields.u8()? & 1),
            b"auxC" => self.alpha = is_alpha(body),
            _ => {},
        }
        Ok(())
    }
}

/// Whether an `auxC` or `auxi` box names transparency.
fn is_alpha(body: &[u8]) -> bool {
    body.get(4..)
        .is_some_and(|name| ALPHA.iter().any(|alpha| name.starts_with(alpha)))
}

/// The first picture of a file that holds only a film: that of its first track of pictures, and
/// of its first track of transparency.
fn moving<'a>(input: &'a [u8], moov: &'a [u8]) -> Result<File<'a>> {
    let mut colour = None;
    let mut alpha = None;
    let mut premultiplied = false;
    for (kind, trak) in boxes(moov) {
        if &kind != b"trak" {
            continue;
        }
        let Some(mdia) = child(trak, b"mdia") else {
            continue;
        };
        let handler = child(mdia, b"hdlr").and_then(|body| body.get(8..12));
        let Some(stbl) = child(mdia, b"minf").and_then(|minf| child(minf, b"stbl")) else {
            continue;
        };
        // The entry of a picture has 78 bytes of fields before its boxes.
        let Some(entry) = child(stbl, b"stsd")
            .and_then(|body| child(body.get(8..)?, b"av01"))
            .and_then(|entry| entry.get(78..))
        else {
            continue;
        };
        if handler == Some(b"pict") && colour.is_none() {
            let mut properties = Properties::default();
            if let Some(body) = child(entry, b"colr") {
                properties.read(b"colr", body)?;
            }
            premultiplied = child(trak, b"tref").is_some_and(|tref| child(tref, b"prem").is_some());
            colour = Some((first_sample(input, stbl)?, properties));
        } else if handler == Some(b"auxv") &&
            alpha.is_none() &&
            child(entry, b"auxi").is_some_and(is_alpha)
        {
            alpha = Some(Cow::Borrowed(first_sample(input, stbl)?));
        }
    }
    let (colour, properties) = colour.ok_or("there is no AV1 picture in the file")?;
    Ok(File {
        colour: Cow::Borrowed(colour),
        premultiplied: premultiplied && alpha.is_some(),
        alpha,
        properties,
    })
}

fn first_sample<'a>(input: &'a [u8], stbl: &[u8]) -> Result<&'a [u8]> {
    let mut sizes = Fields(child(stbl, b"stsz").ok_or("there is no stsz box")?);
    sizes.version()?;
    // One size for all, or 0, the number of samples, and a size for each.
    let mut size = sizes.u32()?;
    if size == 0 {
        sizes.u32()?;
        size = sizes.u32()?;
    }
    let (places, width) = match child(stbl, b"stco") {
        Some(places) => (places, 4),
        None => (child(stbl, b"co64").ok_or("there is no stco box")?, 8),
    };
    let mut places = Fields(places);
    places.version()?;
    places.u32()?;
    let offset = usize::try_from(places.number(width)?).map_err(|_| SHORT)?;
    Fields(input.get(offset..).ok_or(SHORT)?).bytes(size as usize)
}
