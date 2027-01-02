// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! H.264 as MP4 holds it, and as Windows' decoder takes it. A file keeps the parameter sets
//! apart (the `avcC` box, the "AVC decoder configuration record" of ISO/IEC 14496-15) and writes
//! the length of each unit before it; the decoder takes a stream where each unit begins with a
//! start code (Annex B).

const START_CODE: [u8; 4] = [0, 0, 0, 1];
/// The type of a unit that holds a picture which no earlier one is needed for.
const IDR: u8 = 5;

/// What the `avcC` box says.
#[derive(Debug, PartialEq)]
pub struct Config {
    /// How many bytes hold the length of a unit: 1, 2 or 4.
    length_size: usize,
    /// The parameter sets, each after a start code.
    parameter_sets: Vec<u8>,
}

impl Config {
    /// `None` if the box is not as the standard says.
    pub fn parse(avcc: &[u8]) -> Option<Config> {
        let [1, _, _, _, lengths, count, rest @ ..] = avcc else {
            return None;
        };
        let length_size = usize::from(lengths & 3) + 1;
        if length_size == 3 {
            return None;
        }
        let mut parameter_sets = Vec::new();
        // The sequence sets, then the number of picture sets and those.
        let rest = units(rest, usize::from(count & 31), &mut parameter_sets)?;
        let (count, rest) = rest.split_first()?;
        units(rest, usize::from(*count), &mut parameter_sets)?;
        Some(Config {
            length_size,
            parameter_sets,
        })
    }

    /// One sample of the file as the decoder takes it. The parameter sets go before it if
    /// `with_parameter_sets` says so, and before every IDR picture: decoding can start there.
    /// `None` if a length in it goes beyond its end.
    pub fn annex_b(&self, sample: &[u8], with_parameter_sets: bool) -> Option<Vec<u8>> {
        let mut units = Vec::with_capacity(sample.len() + 16);
        let mut idr = false;
        let mut rest = sample;
        while !rest.is_empty() {
            let length = rest.get(..self.length_size)?;
            let length = length
                .iter()
                .fold(0, |length, byte| length << 8 | usize::from(*byte));
            rest = &rest[self.length_size..];
            let unit = rest.get(..length)?;
            rest = &rest[length..];
            if let Some(header) = unit.first() {
                idr |= header & 31 == IDR;
                units.extend_from_slice(&START_CODE);
                units.extend_from_slice(unit);
            }
        }
        if with_parameter_sets || idr {
            units.splice(0..0, self.parameter_sets.iter().copied());
        }
        Some(units)
    }
}

/// Takes `count` units, each after its length in 2 bytes, and gives what follows them.
fn units<'a>(mut data: &'a [u8], count: usize, into: &mut Vec<u8>) -> Option<&'a [u8]> {
    for _ in 0..count {
        let (length, rest) = data.split_first_chunk::<2>()?;
        let length = usize::from(u16::from_be_bytes(*length));
        into.extend_from_slice(&START_CODE);
        into.extend_from_slice(rest.get(..length)?);
        data = &rest[length..];
    }
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::Config;

    /// Lengths of 4 bytes, one sequence set `67 AA` and one picture set `68`.
    const AVCC: &[u8] = &[1, 100, 0, 30, 0xff, 0xe1, 0, 2, 0x67, 0xaa, 1, 0, 1, 0x68];
    const SETS: &[u8] = &[0, 0, 0, 1, 0x67, 0xaa, 0, 0, 0, 1, 0x68];

    #[test]
    fn units_get_start_codes_and_an_idr_picture_the_parameter_sets() {
        let config = Config::parse(AVCC).expect("a box");
        assert_eq!(
            config.annex_b(&[0, 0, 0, 2, 0x41, 7], false),
            Some(vec![0, 0, 0, 1, 0x41, 7])
        );
        let idr = [SETS, &[0, 0, 0, 1, 0x65, 7]].concat();
        assert_eq!(config.annex_b(&[0, 0, 0, 2, 0x65, 7], false), Some(idr));
        let first = [SETS, &[0, 0, 0, 1, 0x41]].concat();
        assert_eq!(config.annex_b(&[0, 0, 0, 1, 0x41], true), Some(first));
    }

    #[test]
    fn a_length_beyond_the_end_is_refused() {
        let config = Config::parse(AVCC).expect("a box");
        for sample in [
            &[0, 0, 0, 3, 0x41, 7][..],
            &[0, 0, 0][..],
            &[0xff, 0xff, 0xff, 0xff, 0x41][..],
        ] {
            assert_eq!(config.annex_b(sample, false), None, "{sample:?}");
        }
    }

    #[test]
    fn a_box_that_is_cut_off_or_of_another_version_is_refused() {
        for length in 0..AVCC.len() {
            assert_eq!(Config::parse(&AVCC[..length]), None, "{length} bytes");
        }
        let mut other = AVCC.to_vec();
        other[0] = 2;
        assert_eq!(Config::parse(&other), None);
        // Lengths of 3 bytes do not exist.
        other[0] = 1;
        other[4] = 0xfe;
        assert_eq!(Config::parse(&other), None);
    }
}
