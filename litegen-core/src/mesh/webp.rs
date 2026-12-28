//! What a WebP picture says of itself, held to what it is before it is decoded.
//!
//! The `image` crate's decoder sets memory aside by what the file says, and
//! looks afterwards whether that was so: for a profile or a camera's notes as
//! much as their length says, up to 4 GB, and for a picture whose head says
//! 64 x 64 as much as the lossy frame in it says, up to 16,383 a side. And it
//! finds those in places where no encoder puts them, such as inside a frame's
//! transparency. So what is looked at here is not only the parts that the format
//! has, but that there is nothing else where the decoder looks.
//!
//! Std only, and no I/O of its own: a reader in, an answer out.
//!
//! @see <https://developers.google.com/speed/webp/docs/riff_container>

use std::io::{self, Read, Seek, SeekFrom};

use super::vp8l;

/// The most memory that a lossless picture's tables may take ([`tables`]): what
/// Google's encoder can bring its decoder to, 2,600 sets of some 20 KB.
pub const MOST_TABLES: u64 = 64 << 20;

/// Whether a file is a WebP that may have tables ([`tables`]), by its first bytes.
/// One that is a lossy picture and nothing else has none.
pub fn has_tables(file: &[u8]) -> bool {
    file.starts_with(b"RIFF") && file.get(8..12) == Some(b"WEBP") && file.get(12..16) != Some(b"VP8 ")
}

/// The memory that the decoder takes for the tables of the WebP `file`, `len`
/// bytes long, before it reads a pixel of its lossless picture, or of the
/// lossless transparency of a lossy one (`vp8l.rs`). It is counted no further
/// than what is over [`MOST_TABLES`]. Of an animation the first frame counts,
/// which is the one that is decoded.
pub fn tables(file: &mut (impl Read + Seek), len: u64) -> io::Result<u64> {
    let mut head = [0; 30];
    if len < head.len() as u64 {
        return Ok(0);
    }
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut head)?;
    if !has_tables(&head) {
        return Ok(0);
    }
    if &head[12..16] == b"VP8L" {
        file.seek(SeekFrom::Start(20))?;
        return vp8l::tables(file, None, MOST_TABLES);
    }
    let head_len = u32::from_le_bytes([head[16], head[17], head[18], head[19]]);
    let mut at = 20 + padded(head_len);
    let (mut takes, mut seen) = (0, Vec::new());
    while at + 8 <= len && takes <= MOST_TABLES {
        let mut part = [0; 8];
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(&mut part)?;
        let name = [part[0], part[1], part[2], part[3]];
        // The decoder goes by the first of a kind.
        if !seen.contains(&name) && [*b"VP8L", *b"ALPH", *b"ANMF"].contains(&name) {
            seen.push(name);
            takes += match &name {
                // Where the frame goes and how large it is, then a part in it.
                b"ANMF" => {
                    let mut frame = [0; 24];
                    file.read_exact(&mut frame)?;
                    tables_of(file, &frame[16..20], sides(&frame, 6))?
                }
                name => tables_of(file, name, sides(&head, 24))?,
            };
        }
        at += 8 + padded(u32::from_le_bytes([part[4], part[5], part[6], part[7]]));
    }
    Ok(takes)
}

/// The tables of the part `name`, whose body `file` is at, of a picture of this
/// `size`.
fn tables_of(file: &mut impl Read, name: &[u8], size: (u32, u32)) -> io::Result<u64> {
    match name {
        b"VP8L" => vp8l::tables(file, Some(size), MOST_TABLES),
        b"ALPH" => {
            let mut how = [0];
            file.read_exact(&mut how)?;
            // Its pixels as they are, or as a lossless picture.
            if how[0] & 3 == 1 {
                vp8l::tables_of_transparency(file, size, MOST_TABLES)
            } else {
                Ok(0)
            }
        }
        _ => Ok(0),
    }
}

/// The two sides that stand at `at`, less one each, in three bytes.
fn sides(bytes: &[u8], at: usize) -> (u32, u32) {
    let side = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], 0]) + 1;
    (side(at), side(at + 3))
}

/// Whether the parts of the WebP `file`, which is `len` bytes long, are what
/// its head says: its profile and its notes lie within the file, no lossy
/// picture is larger than it says, and there are frames in an animation alone,
/// each of them one picture. (The decoder asks a lossless one for its size
/// before it takes memory.) A file with no head of its own is as large as its
/// one picture says, so there is nothing to compare; but a lossless one may say
/// 16,384 a side, which the decoder takes for none.
pub fn holds_together(file: &mut (impl Read + Seek), len: u64) -> io::Result<bool> {
    // RIFF, a length, WEBP, then the first part's name and length. The head
    // (VP8X) says in ten bytes what is there and how large the picture is.
    let mut head = [0; 30];
    if len < head.len() as u64 {
        return Ok(true);
    }
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut head)?;
    if &head[12..16] == b"VP8L" {
        // Behind a byte that says what it is: 14 bits a side, less one each.
        let sides = u32::from_le_bytes([head[21], head[22], head[23], head[24]]);
        return Ok([sides, sides >> 14].iter().all(|side| side & 0x3fff != 0x3fff));
    }
    if &head[12..16] != b"VP8X" {
        return Ok(true);
    }
    let head_len = u32::from_le_bytes([head[16], head[17], head[18], head[19]]);
    let mut parts = Parts { file, at: head.len() as u64, len };
    parts.fit(20 + padded(head_len), sides(&head, 24), head[20] & 2 != 0)
}

/// A part's length with the byte that fills it up to an even one.
fn padded(len: u32) -> u64 {
    u64::from(len) + u64::from(len % 2)
}

struct Parts<'a, R> {
    file: &'a mut R,
    /// Where in it the next byte is read.
    at: u64,
    len: u64,
}

impl<R: Read + Seek> Parts<'_, R> {
    /// The next `N` bytes at `at`, all of which the file has.
    fn read<const N: usize>(&mut self, at: u64) -> io::Result<[u8; N]> {
        // Relative, so that a buffered file keeps its buffer.
        self.file.seek_relative(at.cast_signed() - self.at.cast_signed())?;
        let mut bytes = [0; N];
        self.file.read_exact(&mut bytes)?;
        self.at = at + N as u64;
        Ok(bytes)
    }

    /// The name and the length of the part at `at`.
    fn head(&mut self, at: u64) -> io::Result<([u8; 4], u32)> {
        let [a, b, c, d, len @ ..]: [u8; 8] = self.read(at)?;
        Ok(([a, b, c, d], u32::from_le_bytes(len)))
    }

    /// The sides of the lossy picture at `at`, if there is one: three bytes of
    /// its tag, three that say what it is, then the two in 14 bits each.
    fn lossy(&mut self, at: u64) -> io::Result<Option<(u32, u32)>> {
        let start: [u8; 10] = self.read(at)?;
        let side = |at: usize| u32::from(u16::from_le_bytes([start[at], start[at + 1]]) & 0x3fff);
        Ok((start[3..6] == [0x9d, 0x01, 0x2a]).then(|| (side(6), side(8))))
    }

    /// Whether each part from `at` on fits the file and the `picture`, which is
    /// `animated` or not.
    fn fit(&mut self, mut at: u64, picture: (u32, u32), animated: bool) -> io::Result<bool> {
        while at + 8 <= self.len {
            let (name, len) = self.head(at)?;
            let (body, past) = (at + 8, at + 8 + u64::from(len));
            let fits = match &name {
                b"ICCP" | b"EXIF" | b"XMP " => past <= self.len,
                b"VP8 " if body + 10 <= self.len => self.lossy(body)?.is_none_or(|(width, height)| width <= picture.0 && height <= picture.1),
                b"ANMF" => animated && self.is_a_frame(body, past.min(self.len), picture)?,
                _ => true,
            };
            if !fits {
                return Ok(false);
            }
            at = body + padded(len);
        }
        Ok(true)
    }

    /// Whether what stands from `at` to `end` is a frame of the animated `picture`
    /// as the decoder reads one: sixteen bytes that say where in it the frame
    /// goes, how large it is and for how long, and then a picture of that size, a
    /// lossy one perhaps behind its transparency. The decoder takes whatever is behind that for
    /// the picture, by any name. And it takes the eight bytes behind the first
    /// part's head for the head of another: so the first part has to begin as
    /// its kind does, which is as no part's name does. (A transparency's first
    /// byte has two bits that are never set, and one of them is in every
    /// letter.)
    fn is_a_frame(&mut self, at: u64, end: u64, picture: (u32, u32)) -> io::Result<bool> {
        let first = at + 16;
        if first + 9 > end {
            return Ok(false);
        }
        let frame: [u8; 16] = self.read(at)?;
        // How far from the left and the top, by twos, and less one as the sides are.
        let (goes, size) = (sides(&frame, 0), sides(&frame, 6));
        if 2 * (goes.0 - 1) + size.0 > picture.0 || 2 * (goes.1 - 1) + size.1 > picture.1 {
            return Ok(false);
        }
        let (name, len) = self.head(first)?;
        let mut picture_at = first;
        if &name == b"ALPH" {
            picture_at += 8 + padded(len);
            if self.read::<1>(first + 8)?[0] >= 0x40 || picture_at + 8 > end || &self.head(picture_at)?.0 != b"VP8 " {
                return Ok(false);
            }
        }
        let body = picture_at + 8;
        Ok(match &name {
            b"VP8 " | b"ALPH" => body + 10 <= end && self.lossy(body)? == Some(size),
            b"VP8L" => self.read::<1>(body)? == [0x2f],
            _ => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A picture of 24 x 16 with a head: a part for each of `parts`.
    fn with_head(parts: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut file = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0\x17\0\0\x0f\0\0".to_vec();
        for (name, body) in parts {
            file.extend(part(name, body.len() as u32, body));
        }
        file
    }

    /// A part that says it is `len` long.
    fn part(name: &[u8; 4], len: u32, body: &[u8]) -> Vec<u8> {
        let mut part = name.to_vec();
        part.extend(len.to_le_bytes());
        part.extend(body);
        part.resize(part.len().next_multiple_of(2), 0);
        part
    }

    /// The start of a lossy frame of this size.
    fn frame(width: u16, height: u16) -> Vec<u8> {
        let mut frame = vec![0, 0, 0, 0x9d, 0x01, 0x2a];
        frame.extend(width.to_le_bytes());
        frame.extend(height.to_le_bytes());
        frame
    }

    fn holds(file: &[u8]) -> bool {
        holds_together(&mut Cursor::new(file), file.len() as u64).unwrap()
    }

    #[test]
    fn a_frame_larger_than_its_picture_does_not_hold_together() {
        assert!(holds(&with_head(&[(b"VP8 ", frame(24, 16))])));
        for (width, height) in [(25, 16), (24, 17), (16_383, 16_383)] {
            assert!(!holds(&with_head(&[(b"VP8 ", frame(width, height))])), "{width} x {height}");
            assert!(!holds(&with_head(&[(b"ICCP", vec![1; 7]), (b"what", vec![2; 5]), (b"VP8 ", frame(width, height))])), "behind other parts");
        }
        // The two highest bits of a side are how a player may scale it.
        assert!(holds(&with_head(&[(b"VP8 ", frame(24 | 0xc000, 16 | 0x4000))])));
    }

    /// A picture of 24 x 16 whose head says that it is an animation, of `frames`.
    fn animated(frames: &[Vec<u8>]) -> Vec<u8> {
        let mut file = with_head(&frames.iter().map(|frame| (b"ANMF", frame.clone())).collect::<Vec<_>>());
        file[20] = 2;
        file
    }

    /// One frame of it: where it goes, how large it is, for how long, and its
    /// parts.
    fn framed(width: u8, height: u8, parts: &[Vec<u8>]) -> Vec<u8> {
        [&[0, 0, 0, 0, 0, 0, width - 1, 0, 0, height - 1, 0, 0, 9, 0, 0, 0], &parts.concat()[..]].concat()
    }

    /// The decoder takes the first part of a frame for its picture, or for its
    /// transparency and whatever stands behind that for the picture. It also
    /// takes the eight bytes behind the first part's head for another's head, and
    /// looks for frames in a picture that says it has none.
    #[test]
    fn an_animations_frames_are_what_the_decoder_takes_them_for() {
        let lossy = |width, height| part(b"VP8 ", 10, &frame(width, height));
        let (clear, lossless, other) = (part(b"ALPH", 3, b"\x01bc"), part(b"VP8L", 6, b"\x2fabcde"), part(b"what", 5, b"of it"));
        for parts in [vec![lossy(8, 6)], vec![lossless.clone(), other.clone()], vec![clear.clone(), lossy(8, 6), other.clone()]] {
            assert!(holds(&animated(&[framed(8, 6, &parts), framed(8, 6, &parts)])), "{parts:?}");
        }
        let inner = framed(8, 6, &[lossy(8, 6)]);
        for (why, parts) in [
            ("a picture of another size", vec![lossy(24, 16)]),
            ("one behind its transparency", vec![clear.clone(), lossy(24, 16)]),
            ("one by another name", vec![clear.clone(), part(b"junk", 10, &frame(99, 99))]),
            ("a transparency alone", vec![clear.clone()]),
            ("something else first", vec![other.clone(), lossy(8, 6)]),
            ("a frame in a frame", vec![part(b"ANMF", inner.len() as u32, &inner)]),
            ("nothing", vec![]),
            ("notes in a transparency", vec![part(b"ALPH", 8, b"EXIF\xff\xff\xff\xff"), lossy(8, 6)]),
            ("notes in a lossy picture", vec![part(b"VP8 ", 10, b"XMP \xff\xff\xff\xff\x08\0")]),
            ("a profile in a lossless one", vec![part(b"VP8L", 8, b"ICCP\xff\xff\xff\xff")]),
        ] {
            assert!(!holds(&animated(&[framed(8, 6, &parts), framed(8, 6, &[lossy(8, 6)])])), "{why}");
        }
        // Nor is one larger than the picture it is in.
        for (width, height) in [(25, 6), (8, 17)] {
            assert!(!holds(&animated(&[framed(width, height, std::slice::from_ref(&lossless))])), "{width} x {height}");
        }
        assert!(!holds(&with_head(&[(b"VP8 ", frame(24, 16)), (b"ANMF", framed(8, 6, &[other, lossless]))])), "no animation");
    }

    /// What says it is longer than the file would be given that much memory.
    #[test]
    fn a_profile_longer_than_the_file_does_not_hold_together() {
        for name in [b"ICCP", b"EXIF", b"XMP "] {
            assert!(holds(&with_head(&[(name, vec![7; 9])])), "{name:?}");
            for says in [10, u32::MAX] {
                let mut file = with_head(&[]);
                file.extend(name);
                file.extend(says.to_le_bytes());
                file.extend([7; 9]);
                assert!(!holds(&file), "{name:?} of 9 bytes says {says}");
            }
        }
        // Nobody is given what a part of another kind says.
        let mut file = with_head(&[]);
        file.extend(part(b"what", u32::MAX, &[7; 9]));
        assert!(holds(&file));
    }

    /// The tables of a lossless picture are found wherever the decoder finds it:
    /// alone, behind a head, or in the first frame of an animation; and so are
    /// those of a transparency.
    #[test]
    fn the_tables_are_those_of_the_picture_that_is_decoded() {
        let tables = |file: &[u8]| tables(&mut Cursor::new(file), file.len() as u64).unwrap();
        let picture = |sets: u32| super::super::fixtures::lossless_webp(24, sets);
        let body = |sets: u32| picture(sets)[20..].to_vec();
        let alone = tables(&picture(7));
        assert!(alone > 7 * 4096, "{alone}");
        // The fixtures are as high as they are wide.
        let square = |parts: &[(&[u8; 4], Vec<u8>)]| {
            let mut file = with_head(parts);
            file[27] = 23;
            file
        };
        assert_eq!(tables(&square(&[(b"ICCP", vec![1; 7]), (b"VP8L", body(7)), (b"VP8L", body(20))])), alone, "the first");
        // Where it goes, 24 pixels a side, and for how long; then its part.
        let framed = |sets: u32| framed(24, 24, &[part(b"VP8L", body(sets).len() as u32, &body(sets))]);
        assert_eq!(tables(&square(&[(b"ANIM", vec![0; 6]), (b"ANMF", framed(7)), (b"ANMF", framed(20))])), alone);
        // A transparency has no head of its own, but a byte that says how it is
        // kept. This one has nothing but a set of five codes, of a symbol each.
        let clear = |how: u8| with_head(&[(b"ALPH", vec![how, 0x88, 0x88, 0x08]), (b"VP8 ", frame(24, 16))]);
        assert_eq!((tables(&clear(1)), tables(&clear(0))), (900, 0));
        assert_eq!(tables(&with_head(&[(b"VP8 ", frame(24, 16))])), 0);
        assert_eq!((tables(b"no picture, and longer than any head of one is"), tables(b"")), (0, 0));
        let kinds: Vec<bool> = [&picture(1)[..], &with_head(&[]), b"RIFF\0\0\0\0WEBPVP8 ", b"\x89PNG\r\n\x1a\n", b""].map(has_tables).to_vec();
        assert_eq!(kinds, [true, true, false, false, false]);
    }

    /// The decoder refuses a lossless picture that says another size than what
    /// it stands in, before it reads on. To count its tables all the same took a
    /// fifth of a second, for 58 bytes that say 16,384 a side, and a 3D file may
    /// have thousands of those.
    #[test]
    fn a_lossless_picture_of_another_size_is_read_no_further() {
        let tables = |file: &[u8]| tables(&mut Cursor::new(file), file.len() as u64);
        let square = super::super::fixtures::lossless_webp(24, 1)[20..].to_vec();
        assert!(tables(&with_head(&[(b"VP8L", square.clone())])).is_err(), "24 x 24 in 24 x 16");
        let frame = framed(24, 16, &[part(b"VP8L", square.len() as u32, &square)]);
        assert!(tables(&animated(&[frame])).is_err(), "and in a frame");
        // A transparency has no head, and is as large as the frame says, which may
        // be sixteen million a side. The pictures in it are what memory is taken
        // for: here it was for 70 TB, and that ended the process. This one is one
        // transform, whose blocks are of a colour that takes no bits.
        let clear = part(b"ALPH", 8, &[1, 0x81, 0x88, 0x88, 0x40, 0x44, 0x44, 0]);
        let mut frame = framed(24, 16, &[clear, part(b"VP8 ", 10, &self::frame(24, 16))]);
        assert!(holds(&animated(&[frame.clone()])));
        frame[6..12].fill(0xff);
        assert!(!holds(&animated(&[frame.clone()])) && tables(&animated(&[frame])).is_err());
        let mut far = framed(24, 16, &[part(b"VP8L", square.len() as u32, &square)]);
        assert!(holds(&animated(&[far.clone()])));
        far[0] = 1;
        assert!(!holds(&animated(&[far])), "a frame that begins two pixels from the left and is as wide as the picture");
    }

    /// The decoder has 14 bits for the sides of a file that is one lossless
    /// picture, so to it 16,384 a side is none. Whoever asks it for the size
    /// counts no pixel, and the tables of such a picture took a fifth of a
    /// second to count, for a file of 40 bytes.
    #[test]
    fn a_lossless_picture_that_the_decoder_takes_for_none_does_not_hold_together() {
        let alone = |width: u32, height: u32| {
            let mut file = b"RIFF\0\0\0\0WEBPVP8L\x0a\0\0\0\x2f".to_vec();
            file.extend(((width - 1) | (height - 1) << 14).to_le_bytes());
            file.extend([0; 5]);
            file
        };
        for (width, height, is_one) in [(16_383, 16_383, true), (1, 1, true), (16_384, 9, false), (9, 16_384, false), (16_384, 16_384, false)] {
            assert_eq!(holds(&alone(width, height)), is_one, "{width} x {height}");
        }
    }

    /// Whatever is missing or no WebP at all is for the decoder to refuse.
    #[test]
    fn a_file_cut_short_is_left_to_the_decoder() {
        let whole = with_head(&[(b"ICCP", vec![1; 7]), (b"VP8 ", frame(24, 16))]);
        let profile = 30 + 8 + 7;
        for len in (0..whole.len()).filter(|len| !(38..profile).contains(len)) {
            assert!(holds(&whole[..len]), "{len}");
        }
        assert!(holds(b"RIFF\0\0\0\0WEBPVP8L\x0a\0\0\0 a picture without a head"));
    }
}
