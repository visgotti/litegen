//! What a lossless WebP has its decoder build, counted before it is decoded.
//!
//! A lossless picture is cut into blocks, and each block names the set of
//! prefix codes that its pixels are written in. The decoder makes a table for
//! each code of every set before it reads a pixel: some KB, for some bytes of
//! the file. There may be 65,536 sets, so a file of 4 MB takes gigabytes for a
//! picture of 1024 x 1024. Google's encoder makes 2,600 at the most.
//!
//! How many there are is said by a small picture in the picture, behind those
//! that its transforms go by. So this reads them as the decoder does, and then
//! the codes of every set, and builds nothing.
//!
//! Std only, and no I/O of its own: a reader in, a number out.
//!
//! @see <https://developers.google.com/speed/webp/docs/webp_lossless_bitstream_specification>

use std::io::{self, Read};

/// How many symbols each code of a set has: for a pixel's green, or how long a
/// copy is; its red, its blue and its alpha; and how far back a copy begins.
const SYMBOLS: [usize; 5] = [256 + 24, 256, 256, 256, 40];

/// The most pixels a side of a lossless picture has: the 14 bits of its head.
const MOST_A_SIDE: u32 = 1 << 14;

/// What a set takes beside its tables, while the list of them doubles.
const A_SET: u64 = 900;

/// The memory that the tables of the lossless picture take, which begins where
/// `file` is read: all of them, or the first that are over `most` bytes
/// together. Where it stands in something that `says` a size, its own head has
/// to say the same, or the decoder reads no further, and neither does this.
pub(super) fn tables(file: &mut impl Read, says: Option<(u32, u32)>, most: u64) -> io::Result<u64> {
    let mut bits = Bits { file, held: 0, many: 0 };
    let size = bits.head()?;
    if says.is_some_and(|says| says != size) {
        return Err(broken());
    }
    count(&mut bits, size, most)
}

/// The same for the transparency of a lossy picture. It has no head: it is as
/// large as the picture, `size`.
pub(super) fn tables_of_transparency(file: &mut impl Read, size: (u32, u32), most: u64) -> io::Result<u64> {
    if size.0.max(size.1) > MOST_A_SIDE {
        return Err(broken());
    }
    count(&mut Bits { file, held: 0, many: 0 }, size, most)
}

/// What both have behind their size.
fn count(bits: &mut Bits<impl Read>, (mut width, height): (u32, u32), most: u64) -> io::Result<u64> {
    let mut seen = [false; 4];
    while bits.take(1)? == 1 {
        let kind = bits.take(2)?;
        if std::mem::replace(&mut seen[kind as usize], true) {
            return Err(broken());
        }
        match kind {
            // What each block's pixels are told from, and how its colours go together.
            0 | 1 => {
                let side = bits.take(3)? + 2;
                bits.picture(blocks(width, side), blocks(height, side))?;
            }
            // The picture's colours by number: of few, several in a pixel.
            3 => {
                let colours = bits.take(8)? + 1;
                bits.picture(colours, 1)?;
                width = blocks(
                    width,
                    match colours {
                        0..=2 => 3,
                        3..=4 => 2,
                        5..=16 => 1,
                        _ => 0,
                    },
                );
            }
            _ => {}
        }
    }
    let recent = bits.recent_colours()?;
    let mut sets = 1;
    if bits.take(1)? == 1 {
        let side = bits.take(3)? + 2;
        let named = bits.picture(blocks(width, side), blocks(height, side))?;
        sets = 1 + named.iter().map(|[red, green, ..]| (u32::from(*red) << 8) | u32::from(*green)).max().unwrap_or(0);
    }
    let mut takes = 0;
    for _ in 0..sets {
        takes += A_SET + bits.set(recent)?.iter().map(Code::takes).sum::<u64>();
        if takes > most {
            break;
        }
    }
    Ok(takes)
}

/// How many blocks of `1 << side` pixels a side has.
fn blocks(pixels: u32, side: u32) -> u32 {
    pixels.div_ceil(1 << side)
}

fn broken() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "its lossless picture is broken")
}

/// One prefix code.
struct Code {
    /// The only symbol there is, which takes no bits.
    only: Option<u16>,
    /// How many symbols there are of each length.
    of_length: [u16; 16],
    /// The symbols, the shortest first.
    symbols: Vec<u16>,
}

impl Code {
    /// The code whose symbols are so long, 0 being for one that it lacks.
    fn of(lengths: &[u16]) -> io::Result<Code> {
        let mut code = Code { only: None, of_length: [0; 16], symbols: Vec::new() };
        for length in 1..16u16 {
            let before = code.symbols.len();
            code.symbols.extend((0u16..).zip(lengths).filter(|(_, l)| **l == length).map(|(symbol, _)| symbol));
            code.of_length[usize::from(length)] = (code.symbols.len() - before) as u16;
        }
        if let [only] = code.symbols[..] {
            code.only = Some(only);
            return Ok(code);
        }
        // Each length has half as many places as the next, and all are taken.
        let taken: u32 = (1..16).map(|length| u32::from(code.of_length[length]) << (15 - length)).sum();
        if taken == 1 << 15 {
            Ok(code)
        } else {
            Err(broken())
        }
    }

    /// The memory the decoder takes for it: a table of 1,024 places at the most,
    /// and two branches for each symbol that is longer than that has bits.
    fn takes(&self) -> u64 {
        if self.only.is_some() {
            return 0;
        }
        let longest = (1..16).rfind(|length| self.of_length[*length] > 0).unwrap_or(0);
        let longer: u64 = self.of_length[11..].iter().map(|many| u64::from(*many)).sum();
        (4 << longest.min(10)) + 32 * longer
    }

    /// The next symbol of `bits`.
    fn next(&self, bits: &mut Bits<'_, impl Read>) -> io::Result<u16> {
        if let Some(only) = self.only {
            return Ok(only);
        }
        let (mut read, mut first, mut before) = (0, 0, 0);
        for many in &self.of_length[1..] {
            read |= bits.take(1)?;
            if read < first + u32::from(*many) {
                return Ok(self.symbols[(before + read - first) as usize]);
            }
            before += u32::from(*many);
            (first, read) = ((first + u32::from(*many)) << 1, read << 1);
        }
        Err(broken())
    }
}

/// A file's bits, from the lowest of each byte up.
struct Bits<'a, R> {
    file: &'a mut R,
    held: u64,
    many: u32,
}

impl<R: Read> Bits<'_, R> {
    /// The next `count` bits, 16 at the most.
    fn take(&mut self, count: u32) -> io::Result<u32> {
        while self.many < count {
            let mut byte = [0];
            self.file.read_exact(&mut byte)?;
            self.held |= u64::from(byte[0]) << self.many;
            self.many += 8;
        }
        let taken = self.held & ((1 << count) - 1);
        self.held >>= count;
        self.many -= count;
        Ok(taken as u32)
    }

    /// The picture's size, behind the byte that says what it is.
    fn head(&mut self) -> io::Result<(u32, u32)> {
        let is_one = self.take(8)? == 0x2f;
        let size = (self.take(14)? + 1, self.take(14)? + 1);
        // Whether there is transparency, then the format's version.
        if is_one && self.take(4)? >> 1 == 0 {
            Ok(size)
        } else {
            Err(broken())
        }
    }

    /// How many of the colours it had last a picture can name by number.
    fn recent_colours(&mut self) -> io::Result<usize> {
        if self.take(1)? == 0 {
            return Ok(0);
        }
        match self.take(4)? {
            bits @ 1..=11 => Ok(1 << bits),
            _ => Err(broken()),
        }
    }

    /// A set of codes, for a picture that can name so many `recent` colours.
    fn set(&mut self, recent: usize) -> io::Result<[Code; 5]> {
        let [green, red, blue, alpha, back] = SYMBOLS;
        Ok([self.code(green + recent)?, self.code(red)?, self.code(blue)?, self.code(alpha)?, self.code(back)?])
    }

    /// A code of so many `symbols`.
    fn code(&mut self, symbols: usize) -> io::Result<Code> {
        if self.take(1)? == 1 {
            // One or two of them, as they are.
            let two = self.take(1)? == 1;
            let long = self.take(1)? == 1;
            let mut named = vec![self.take(if long { 8 } else { 1 })? as u16];
            if two {
                named.push(self.take(8)? as u16);
            }
            if named.iter().any(|symbol| usize::from(*symbol) >= symbols) {
                return Err(broken());
            }
            let mut of_length = [0; 16];
            of_length[1] = named.len() as u16;
            return Ok(Code { only: (!two).then_some(named[0]), of_length, symbols: named });
        }
        // How long each symbol's is, in a code whose own lengths come first.
        const ORDER: [usize; 19] = [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
        let mut lengths = [0; 19];
        let many = 4 + self.take(4)? as usize;
        for at in &ORDER[..many] {
            lengths[*at] = self.take(3)? as u16;
        }
        let said_in = Code::of(&lengths)?;
        let mut left = symbols;
        if self.take(1)? == 1 {
            let bits = 2 + 2 * self.take(3)?;
            left = 2 + self.take(bits)? as usize;
            if left > symbols {
                return Err(broken());
            }
        }
        let mut lengths = Vec::with_capacity(symbols);
        let mut last = 8;
        while lengths.len() < symbols && left > 0 {
            left -= 1;
            let (length, times) = match said_in.next(self)? {
                16 => (last, 3 + self.take(2)?),
                17 => (0, 3 + self.take(3)?),
                18 => (0, 11 + self.take(7)?),
                0 => (0, 1),
                length => {
                    last = length;
                    (length, 1)
                }
            };
            lengths.resize(lengths.len() + times as usize, length);
        }
        if lengths.len() > symbols {
            Err(broken())
        } else {
            Code::of(&lengths)
        }
    }

    /// The pixels of a picture in the picture, each red, green, blue and alpha.
    fn picture(&mut self, width: u32, height: u32) -> io::Result<Vec<[u8; 4]>> {
        let mut recent = vec![[0; 4]; self.recent_colours()?];
        let codes = self.set(recent.len())?;
        let place = |[red, green, blue, alpha]: [u8; 4], places: usize| {
            (0x1e35_a7bdu32.wrapping_mul(u32::from_be_bytes([alpha, red, green, blue])) >> (32 - places.trailing_zeros())) as usize
        };
        let all = width as usize * height as usize;
        let mut pixels: Vec<[u8; 4]> = Vec::with_capacity(all);
        while pixels.len() < all {
            let symbol = usize::from(codes[0].next(self)?);
            let (copy, mut pixel) = match symbol {
                0..256 => {
                    let [red, blue, alpha] = [codes[1].next(self)?, codes[2].next(self)?, codes[3].next(self)?];
                    (None, [red as u8, symbol as u8, blue as u8, alpha as u8])
                }
                256..280 => {
                    let times = self.number(symbol - 256)?;
                    let code = usize::from(codes[4].next(self)?);
                    (Some((times, self.back(code, width as usize)?)), [0; 4])
                }
                _ => (None, recent[symbol - 280]),
            };
            let (times, back) = copy.unwrap_or((1, 0));
            if back > pixels.len() || times > all - pixels.len() {
                return Err(broken());
            }
            for _ in 0..times {
                if back > 0 {
                    pixel = pixels[pixels.len() - back];
                }
                pixels.push(pixel);
                if !recent.is_empty() {
                    let at = place(pixel, recent.len());
                    recent[at] = pixel;
                }
            }
        }
        Ok(pixels)
    }

    /// How far back a copy begins: near by, a place around the pixel.
    fn back(&mut self, code: usize, width: usize) -> io::Result<usize> {
        // The rows up in the high half of each, and how far left of eight to
        // the right in the low.
        #[rustfmt::skip]
        const AROUND: [u8; 120] = [
            0x18, 0x07, 0x17, 0x19, 0x28, 0x06, 0x27, 0x29, 0x16, 0x1a, 0x26, 0x2a, 0x38, 0x05, 0x37, 0x39, 0x15, 0x1b, 0x36, 0x3a,
            0x25, 0x2b, 0x48, 0x04, 0x47, 0x49, 0x14, 0x1c, 0x35, 0x3b, 0x46, 0x4a, 0x24, 0x2c, 0x58, 0x45, 0x4b, 0x34, 0x3c, 0x03,
            0x57, 0x59, 0x13, 0x1d, 0x56, 0x5a, 0x23, 0x2d, 0x44, 0x4c, 0x55, 0x5b, 0x33, 0x3d, 0x68, 0x02, 0x67, 0x69, 0x12, 0x1e,
            0x66, 0x6a, 0x22, 0x2e, 0x54, 0x5c, 0x43, 0x4d, 0x65, 0x6b, 0x32, 0x3e, 0x78, 0x01, 0x77, 0x79, 0x53, 0x5d, 0x11, 0x1f,
            0x64, 0x6c, 0x42, 0x4e, 0x76, 0x7a, 0x21, 0x2f, 0x75, 0x7b, 0x31, 0x3f, 0x63, 0x6d, 0x52, 0x5e, 0x00, 0x74, 0x7c, 0x41,
            0x4f, 0x10, 0x20, 0x62, 0x6e, 0x30, 0x73, 0x7d, 0x51, 0x5f, 0x40, 0x72, 0x7e, 0x61, 0x6f, 0x50, 0x71, 0x7f, 0x60, 0x70,
        ];
        let far = self.number(code)?;
        Ok(match AROUND.get(far - 1) {
            Some(place) => (usize::from(place >> 4) * width + 8).saturating_sub(usize::from(place & 15)).max(1),
            None => far - AROUND.len(),
        })
    }

    /// A length or a distance: its code, and the bits that go with that.
    fn number(&mut self, code: usize) -> io::Result<usize> {
        if code < 4 {
            return Ok(code + 1);
        }
        let more = (code - 2) >> 1;
        Ok(((2 + (code & 1)) << more) + self.take(more as u32)? as usize + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::lossless_webp;
    use super::*;

    /// What stands behind a file's head and its part's: the picture itself.
    fn counted(webp: &[u8], most: u64) -> io::Result<u64> {
        tables(&mut &webp[20..], None, most)
    }

    /// Each set of these has four tables of 256 places, of four bytes each.
    #[test]
    fn every_set_of_codes_counts() {
        for sets in [1, 2, 300, 1024] {
            let webp = lossless_webp(128, sets);
            assert_eq!(counted(&webp, u64::MAX).unwrap(), u64::from(sets) * (A_SET + 4 * 1024), "{sets} sets in {} bytes", webp.len());
        }
    }

    /// Past what is allowed, how much more it is doesn't matter, and nobody
    /// reads on: this file breaks off soon after.
    #[test]
    fn it_is_counted_no_further_than_it_may_be() {
        let mut webp = lossless_webp(128, 1024);
        webp.truncate(webp.len() / 2);
        let most = 100_000;
        assert_eq!(counted(&webp, most).unwrap(), (most / (A_SET + 4 * 1024) + 1) * (A_SET + 4 * 1024));
        assert!(counted(&webp, u64::MAX).is_err());
    }

    /// The codes of an encoder have every length there is.
    #[test]
    fn a_code_counts_for_the_places_of_its_table_and_its_long_symbols() {
        let of = |lengths: &[u16]| Code::of(lengths).map(|code| code.takes());
        assert_eq!(of(&[0, 7, 0]).unwrap(), 0, "one symbol, however long, needs no table");
        assert_eq!(of(&[1, 2, 2]).unwrap(), 16);
        let steps: Vec<u16> = (1..=12).chain([12]).collect();
        assert_eq!(of(&steps).unwrap(), 4096 + 3 * 32, "11, 12 and 12 bits are more than the table goes by");
        for broken in [&[][..], &[0, 0], &[1, 1, 1], &[2, 2, 2]] {
            assert!(of(broken).is_err(), "{broken:?}");
        }
    }

    /// A picture that is none, or that ends early, is refused as broken.
    #[test]
    fn a_broken_picture_has_no_count() {
        let whole = lossless_webp(16, 3);
        for len in 20..whole.len() - 1 {
            assert!(counted(&whole[..len], u64::MAX).is_err(), "{len} of {} bytes", whole.len());
        }
        let mut other = whole.clone();
        other[20] ^= 1;
        assert!(counted(&other, u64::MAX).is_err(), "no lossless picture");
    }
}
