// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Whether a WebM or Matroska file has an index (`Cues`), as far as its start says.
//!
//! `matroskademux`, fed as we feed it, cannot seek without one, yet answers that it can. GstPlay
//! makes a fatal error of the seek that then fails, so such a file must not be told to seek.
//!
//! An index is either before the first `Cluster`, or a `SeekHead` there says where it is.

const EBML: u32 = 0x1A45_DFA3;
const SEGMENT: u32 = 0x1853_8067;
const SEEK_HEAD: u32 = 0x114D_9B74;
const SEEK: u32 = 0x4DBB;
const SEEK_ID: u32 = 0x53AB;
const CUES: u32 = 0x1C53_BB6B;
const CLUSTER: u32 = 0x1F43_B675;

/// A `SeekHead` is some tens of bytes. A larger one is not read.
const MAX_SEEK_HEAD: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Index {
    /// Not enough of the file has been seen.
    #[default]
    Unknown,
    /// The file has an index, is not Matroska, or is one that is not understood here.
    Possible,
    Missing,
}

/// Reads the start of a file as it arrives.
#[derive(Debug, Default)]
pub(crate) struct IndexSniffer {
    index: Index,
    /// How many bytes of the file have been seen.
    seen: u64,
    /// How many bytes to come belong to an element that is passed over.
    skip: u64,
    /// The bytes of an element that are not all there yet.
    pending: Vec<u8>,
    /// Whether the file has begun as a Matroska file does.
    begun: bool,
}

impl IndexSniffer {
    pub(crate) fn lacks_index(&self) -> bool {
        self.index == Index::Missing
    }

    /// Takes the bytes of the file at `offset`. Those that do not follow what has been seen are
    /// of no use here: the demuxer has asked for another place.
    pub(crate) fn feed(&mut self, offset: u64, data: &[u8]) {
        if self.index != Index::Unknown || offset != self.seen {
            return;
        }
        self.seen += data.len() as u64;
        let skipped = self.skip.min(data.len() as u64);
        self.skip -= skipped;
        self.pending.extend_from_slice(&data[skipped as usize..]);

        let mut at = 0;
        while self.index == Index::Unknown {
            let rest = &self.pending[at..];
            let Some((used, id, size)) = element(rest) else {
                // Eight bytes of each are the longest there are.
                if rest.len() >= 16 {
                    self.index = Index::Possible;
                }
                break;
            };
            // Anything but Matroska starts with something else.
            if !self.begun && id != EBML {
                self.index = Index::Possible;
                break;
            }
            self.begun = true;
            match (id, size) {
                (CUES, _) => self.index = Index::Possible,
                (CLUSTER, _) => self.index = Index::Missing,
                // Its children follow.
                (SEGMENT, _) => at += used,
                (SEEK_HEAD, Some(size)) if size <= MAX_SEEK_HEAD => {
                    let Some(content) = rest[used..].get(..size as usize) else {
                        break;
                    };
                    // A second `SeekHead` may name the index.
                    if names(content, &[CUES, SEEK_HEAD]) {
                        self.index = Index::Possible;
                    }
                    at += used + size as usize;
                },
                (SEEK_HEAD, _) | (_, None) => self.index = Index::Possible,
                (_, Some(size)) => {
                    let there = (rest.len() - used) as u64;
                    if size > there {
                        self.skip = size - there;
                        at = self.pending.len();
                        break;
                    }
                    at += used + size as usize;
                },
            }
        }
        if self.index == Index::Unknown {
            self.pending.drain(..at);
        } else {
            self.pending = Vec::new();
        }
    }
}

/// A number of EBML's variable length: its length, and itself with the length marker.
fn number(data: &[u8], longest: usize) -> Option<(usize, u64)> {
    let length = data.first()?.leading_zeros() as usize + 1;
    if length > longest {
        return None;
    }
    let value = data
        .get(..length)?
        .iter()
        .fold(0, |value, byte| (value << 8) | u64::from(*byte));
    Some((length, value))
}

/// The head of an element: its length, its ID and the size of its content, `None` if unknown.
fn element(data: &[u8]) -> Option<(usize, u32, Option<u64>)> {
    let (id_length, id) = number(data, 4)?;
    let (size_length, size) = number(&data[id_length..], 8)?;
    let marker = 1 << (7 * size_length);
    let size = size - marker;
    Some((
        id_length + size_length,
        id as u32,
        (size != marker - 1).then_some(size),
    ))
}

/// Whether the content of a `SeekHead` names one of `ids`.
fn names(seek_head: &[u8], ids: &[u32]) -> bool {
    // Each entry is a `Seek` that holds a `SeekID`. Nothing deeper is looked at, so that a
    // made-up file cannot use up the stack.
    children(seek_head)
        .filter(|(id, _)| *id == SEEK)
        .flat_map(|(_, seek)| children(seek))
        .any(|(id, content)| {
            id == SEEK_ID &&
                number(content, 4)
                    .is_some_and(|(_, named)| ids.iter().any(|id| u64::from(*id) == named))
        })
}

/// The elements in `data`, each with its ID and content, as far as they are whole.
fn children(mut data: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    std::iter::from_fn(move || {
        let (used, id, size) = element(data)?;
        let size = usize::try_from(size?).ok()?;
        let content = data[used..].get(..size)?;
        data = &data[used + size..];
        Some((id, content))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNKNOWN_SIZE: &[u8] = &[0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff];

    fn with_content(id: u32, content: &[u8]) -> Vec<u8> {
        let mut element: Vec<u8> = id
            .to_be_bytes()
            .into_iter()
            .skip_while(|b| *b == 0)
            .collect();
        element.extend((0x4000 | content.len() as u16).to_be_bytes());
        element.extend(content);
        element
    }

    /// The start of a file: a header, a segment of unknown size, `children` and a cluster.
    fn file(children: &[Vec<u8>]) -> Vec<u8> {
        let mut file = with_content(EBML, b"header");
        file.extend(SEGMENT.to_be_bytes());
        file.extend(UNKNOWN_SIZE);
        children.iter().for_each(|child| file.extend(child));
        file.extend(CLUSTER.to_be_bytes());
        file.extend(UNKNOWN_SIZE);
        file
    }

    fn seek_head(names: u32) -> Vec<u8> {
        let seek = with_content(SEEK_ID, &names.to_be_bytes());
        with_content(SEEK_HEAD, &with_content(SEEK, &seek))
    }

    /// The answer for a file that arrives whole, and that for one that arrives byte by byte.
    fn lacks(file: &[u8]) -> bool {
        let mut whole = IndexSniffer::default();
        whole.feed(0, file);
        let mut pieces = IndexSniffer::default();
        for (offset, byte) in file.iter().enumerate() {
            pieces.feed(offset as u64, &[*byte]);
        }
        assert_eq!(whole.lacks_index(), pieces.lacks_index());
        whole.lacks_index()
    }

    #[test]
    fn a_file_has_no_index_when_nothing_before_its_first_cluster_names_one() {
        let info = with_content(0x1549_A966, &[0; 300]);
        assert!(lacks(&file(&[info.clone()])));
        // `Info` here, as a `SeekHead` names it.
        assert!(lacks(&file(&[seek_head(0x1549_A966), info])));
    }

    #[test]
    fn an_index_that_is_named_or_there_counts() {
        assert!(!lacks(&file(&[seek_head(CUES)])));
        assert!(!lacks(&file(&[seek_head(SEEK_HEAD)])));
        assert!(!lacks(&file(&[with_content(CUES, &[0; 20])])));
    }

    #[test]
    fn seeks_nested_in_seeks_are_not_followed() {
        // Some 13,000 of them, as many as a `SeekHead` that is read can hold.
        let mut nested = Vec::new();
        while nested.len() + 5 <= MAX_SEEK_HEAD as usize {
            let size = 0x20_0000 | nested.len() as u32;
            let mut seek = vec![0x4d, 0xbb];
            seek.extend(&size.to_be_bytes()[1..]);
            seek.append(&mut nested);
            nested = seek;
        }
        assert!(!names(&nested, &[CUES]));
    }

    #[test]
    fn nothing_is_said_of_what_is_not_matroska_or_is_not_read_yet() {
        assert!(!lacks(b"OggS\0\x02 and so on, for more than a few bytes"));
        assert!(!lacks(&[0; 64]));
        let whole = file(&[]);
        assert!(!lacks(&whole[..whole.len() - 9]));
    }

    #[test]
    fn bytes_from_another_place_are_passed_over() {
        let whole = file(&[]);
        let mut sniffer = IndexSniffer::default();
        sniffer.feed(0, &whole[..10]);
        sniffer.feed(5000, &CUES.to_be_bytes());
        sniffer.feed(10, &whole[10..]);
        assert!(sniffer.lacks_index());
    }
}
