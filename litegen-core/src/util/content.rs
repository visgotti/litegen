//! Content helpers every layer uses on stored and fetched bytes (moved from
//! proxy/router.rs, docs/superpowers/specs/2026-11-07-engine-boundary-design.md D6):
//! what an image is ([`image_content_type`]), what a `data:` URI holds, and
//! the one decoder for an image a caller or a vendor sent ([`decode_image`]).

use std::io::{BufRead, Seek};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use image::ImageDecoder as _;

use crate::mesh::webp;

/// An image's content type read from its first bytes (PixelGenie L9): PNG,
/// JPEG, WebP or GIF, else `None` and the adapter's label stands.
pub fn image_content_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

/// The memory a picture may take beside its pixels, for a file of `len` bytes:
/// a MiB, and three times the file. Its decoder holds what the file has beside
/// them, a colour profile or a text, as it comes, in a buffer that doubles as
/// it fills, and once more as what it is.
pub fn beside_the_pixels(len: u64) -> u64 {
    len.saturating_mul(3).saturating_add(1 << 20)
}

/// A picture, opened: how large it is, with none of its pixels read yet. Every
/// place that opens one does it here, for its size as to decode it, since what
/// its file says of the size is no bound on what opening it takes. Half a
/// megabyte of PNG can hold a colour profile of half a gigabyte, and a WebP of
/// 64 x 64 a frame of 16,383 x 16,383. So a profile that unpacks to more than
/// there is `room` for is left out, which nobody here reads anyway, and a WebP
/// whose parts aren't what its head says is no picture. The file is `len` bytes.
fn open<'a>(file: impl BufRead + Seek + 'a, room: u64, len: u64) -> image::ImageResult<impl image::ImageDecoder + 'a> {
    use image::ImageFormat::WebP;
    let mut reader = image::ImageReader::new(file).with_guessed_format()?;
    if reader.format() == Some(WebP) {
        let mut file = reader.into_inner();
        if !webp::holds_together(&mut file, len)? {
            let why = "its parts are not what its head says";
            return Err(image::ImageError::Decoding(image::error::DecodingError::new(WebP.into(), why)));
        }
        file.rewind()?;
        reader = image::ImageReader::with_format(file, WebP);
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(room);
    reader.limits(limits);
    reader.into_decoder()
}

/// [`open`], of a picture that is held here. A PNG is unpacked line by line,
/// so it has room for a line of its picture too.
fn open_held(bytes: &[u8]) -> image::ImageResult<impl image::ImageDecoder + '_> {
    let line = png_size(bytes).filter(is_decoded).map_or(0, |(width, _)| 8 * u64::from(width));
    open(std::io::Cursor::new(bytes), beside_the_pixels(bytes.len() as u64) + line, bytes.len() as u64)
}

/// A PNG's size, which its first bytes say.
pub(crate) fn png_size(head: &[u8]) -> Option<(u32, u32)> {
    let head = head.strip_prefix(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR")?;
    let side = |at: usize| Some(u32::from_be_bytes(head.get(at..at + 4)?.try_into().ok()?));
    Some((side(0)?, side(4)?)).filter(|(width, height)| *width > 0 && *height > 0)
}

/// Whether a picture of this size is decoded here.
fn is_decoded((width, height): &(u32, u32)) -> bool {
    u64::from(*width) * u64::from(*height) <= MAX_IMAGE_PIXELS
}

/// An image's width and height in pixels, as its header has them. Off the
/// async workers when the file is large: some are read whole to be opened.
pub fn image_size(bytes: &[u8]) -> Option<(u32, u32)> {
    png_size(bytes).or_else(|| crate::util::blocking::cpu_heavy(bytes.len(), || open_held(bytes).ok().map(|image| image.dimensions())))
}

/// [`image_size`] of a file on the disk. Work for
/// [`image_work`](super::blocking::image_work), with room
/// [`beside_the_pixels`].
pub fn image_size_on_disk(path: &std::path::Path) -> Option<(u32, u32)> {
    let mut file = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    if let Some(size) = png_size(file.fill_buf().ok()?) {
        return Some(size);
    }
    let len = file.get_ref().metadata().ok()?.len();
    open(file, beside_the_pixels(len), len).ok().map(|image| image.dimensions())
}

/// The most pixels an image may have for litegen to decode it: 8192 × 8192,
/// above any phone's usual photo and what any vendor makes or takes. The
/// bytes say nothing of it: 500 KB of PNG can hold 500 million pixels, which
/// take gigabytes once decoded.
pub const MAX_IMAGE_PIXELS: u64 = 8192 * 8192;

/// The most memory work on a picture takes for each of its pixels, beside the
/// files it reads: as measured (tests/payload_memory.rs). A picture decodes to
/// three to nine bytes a pixel; the most is to scale one to nearly the size it
/// has, which goes through four numbers of four bytes for each.
pub const BYTES_A_PIXEL: u64 = 24;

/// What [`max_sent_pixels`] is at the least, however small the machine: more
/// than a vendor's 4K image has, so that whatever was made here can be edited.
const LEAST_SENT_PIXELS: u64 = 20_000_000;

/// The most pixels a picture may have that somebody sends to be worked on: as
/// many as fit into the memory set aside for such work (`util::heavy`), and
/// never more than [`MAX_IMAGE_PIXELS`].
pub fn max_sent_pixels() -> u64 {
    largest_in(crate::util::heavy::in_all())
}

/// The largest picture that is worked on in so much `memory`.
fn largest_in(memory: Option<u64>) -> u64 {
    memory.map_or(MAX_IMAGE_PIXELS, |bytes| (bytes / BYTES_A_PIXEL).clamp(LEAST_SENT_PIXELS, MAX_IMAGE_PIXELS))
}

/// Why a picture that somebody sent is too large to be worked on here, by the
/// size its header gives, in words that go after "the image". What a vendor
/// made isn't held to this: it has been paid for.
pub fn too_many_pixels(bytes: &[u8]) -> Option<String> {
    let most = max_sent_pixels();
    let (width, height) = image_size(bytes)?;
    (u64::from(width) * u64::from(height) > most).then(|| over(most))
}

fn over(most: u64) -> String {
    format!("is over {} megapixels, the most litegen reads", most / 1_000_000)
}

/// The memory that work on a picture of this size takes ([`BYTES_A_PIXEL`]).
/// None is decoded that is larger than [`MAX_IMAGE_PIXELS`].
pub fn memory_for(width: u32, height: u32) -> u64 {
    (u64::from(width) * u64::from(height)).min(MAX_IMAGE_PIXELS) * BYTES_A_PIXEL
}

/// The memory that work on these pictures takes, by the one that takes the
/// most: [`BYTES_A_PIXEL`] for each that its header says it has, and what it may
/// take beside them, the tables of a lossless WebP too. One that has no header,
/// or that litegen refuses to decode ([`decode_image`]), takes the second alone.
pub fn picture_memory<'a>(pictures: impl IntoIterator<Item = &'a [u8]>) -> u64 {
    let pixels = |bytes: &[u8]| image_size(bytes).filter(is_decoded).map_or(0, |(width, height)| memory_for(width, height));
    let tables = |bytes: &[u8]| if webp::has_tables(bytes) { webp::MOST_TABLES } else { 0 };
    pictures.into_iter().map(|bytes| pixels(bytes) + beside_the_pixels(bytes.len() as u64) + tables(bytes)).max().unwrap_or(0)
}

/// An image a caller or a vendor sent, decoded, in no more memory than it is
/// counted for ([`picture_memory`]). One over [`MAX_IMAGE_PIXELS`] is refused
/// from its header, before memory is taken for it, and one that would take
/// more than its size does, as [`image::ImageError::Limits`]. Every place that
/// decodes such an image does it here. CPU work, and memory:
/// `util::blocking::image_work`.
pub fn decode_image(bytes: &[u8]) -> image::ImageResult<image::DynamicImage> {
    use image::error::{LimitError, LimitErrorKind};
    let too_large = || Err(image::ImageError::Limits(LimitError::from_kind(LimitErrorKind::DimensionError)));
    if png_size(bytes).is_some_and(|size| !is_decoded(&size)) {
        return too_large();
    }
    let mut decoder = open_held(bytes)?;
    let (width, height) = decoder.dimensions();
    if !is_decoded(&(width, height)) {
        return too_large();
    }
    // Before the decoder makes them: a few MB may have it make gigabytes.
    if webp::has_tables(bytes) && webp::tables(&mut std::io::Cursor::new(bytes), bytes.len() as u64)? > webp::MOST_TABLES {
        return Err(image::ImageError::Limits(LimitError::from_kind(LimitErrorKind::InsufficientMemory)));
    }
    let pixels = u64::from(width) * u64::from(height);
    // A GIF's first frame may be larger than its picture, and is unpacked
    // whole: a byte for each pixel of it, and the four that are counted here.
    let mut limits = image::Limits::default();
    limits.max_alloc = Some((5 * pixels + beside_the_pixels(bytes.len() as u64)) / 5 * 4);
    decoder.set_limits(limits)?;
    image::DynamicImage::from_decoder(decoder)
}

/// What [`decode_image`]'s refusal means, in words that go after "the image".
pub fn image_error(e: &image::ImageError) -> String {
    use image::error::LimitErrorKind;
    match e {
        image::ImageError::Limits(limit) if limit.kind() == LimitErrorKind::DimensionError => over(MAX_IMAGE_PIXELS),
        image::ImageError::Limits(_) => "holds far more than a picture of its size does: save it again as a PNG or a JPEG".into(),
        e => format!("could not be read: {e}"),
    }
}

/// `text` without the `data:` URI's head, when it has one: its base64.
pub fn strip_data_prefix(text: &str) -> &str {
    text.strip_prefix("data:").and_then(|rest| rest.split_once(',')).map_or(text, |(_, data)| data)
}

/// The media type a `data:` URI declares, when `text` is one.
pub fn data_uri_mime(text: &str) -> Option<&str> {
    let meta = text.strip_prefix("data:")?.split(',').next()?;
    meta.split(';').next().filter(|mime| !mime.is_empty())
}

/// The bytes of base64 `text`, with or without a `data:` URI's head. Off the
/// async workers when it is large.
pub fn decode_base64(text: &str) -> Result<Vec<u8>, base64::DecodeError> {
    let data = strip_data_prefix(text).trim();
    crate::util::blocking::cpu_heavy(data.len(), || B64.decode(data))
}

/// `bytes` in base64. Off the async workers when it is large.
pub fn encode_base64(bytes: &[u8]) -> String {
    crate::util::blocking::cpu_heavy(bytes.len(), || B64.encode(bytes))
}

/// [`image_content_type`] of an image in base64 (standard alphabet, no
/// prefix). Only its first 16 characters are decoded, enough for every
/// signature that checks.
pub fn base64_image_type(b64: &str) -> Option<&'static str> {
    let head: String = b64.chars().take(16).collect();
    B64.decode(head).ok().and_then(|head| image_content_type(&head))
}

/// `bytes` as a `data:` URI of type `mime`: how a file litegen holds goes to a
/// vendor inside a JSON body. Off the async workers when it is large.
pub fn data_uri(mime: &str, bytes: &[u8]) -> String {
    crate::util::blocking::cpu_heavy(bytes.len(), || {
        let mut uri = format!("data:{mime};base64,");
        B64.encode_string(bytes, &mut uri);
        uri
    })
}

/// An inline `data:` URI for base64 image content (standard alphabet, no
/// prefix) — the form a URL-taking vendor accepts for an uploaded image.
///
/// The media type comes from the bytes themselves; a caller-declared `hint`
/// is used only when the bytes are not a recognised image, and only if it
/// names one.
pub fn base64_data_uri(b64: &str, hint: Option<&str>) -> String {
    // A vendor may take a kind of picture that litegen doesn't know, by the name it is sent under.
    let named = |mime: &&str| {
        mime.strip_prefix("image/").is_some_and(|kind| !kind.is_empty() && kind.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b)))
    };
    let hint = hint.and_then(|mime| image_mime(mime).or(Some(mime).filter(named)));
    let mime = base64_image_type(b64).or(hint).unwrap_or("application/octet-stream");
    format!("data:{mime};base64,{b64}")
}

/// `declared` when it is one of the types [`image_content_type`] knows: a
/// caller's claim is only trusted as far as a vendor will.
pub fn image_mime(declared: &str) -> Option<&'static str> {
    match declared.split(';').next().unwrap_or("").trim().to_ascii_lowercase().as_str() {
        "image/png" => Some("image/png"),
        "image/jpeg" | "image/jpg" => Some("image/jpeg"),
        "image/gif" => Some("image/gif"),
        "image/webp" => Some("image/webp"),
        _ => None,
    }
}

/// The size an image is shown at, from its header: its own, turned as its
/// camera says. A phone stores a portrait on its side, with a note to turn it.
/// Off the async workers when the file is large.
pub fn shown_size(bytes: &[u8]) -> Option<(u32, u32)> {
    use image::metadata::Orientation;
    crate::util::blocking::cpu_heavy(bytes.len(), || {
        let mut image = open_held(bytes).ok()?;
        let (w, h) = image.dimensions();
        let on_its_side =
            matches!(image.orientation(), Ok(Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH));
        Some(if on_its_side { (h, w) } else { (w, h) })
    })
}

/// Lowercase hex SHA-256: what every stored asset reports, so a client can
/// check what it downloaded.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PNG of `width` × `height` by its header, with no picture after it.
    fn png_header(width: u32, height: u32) -> Vec<u8> {
        let mut ihdr = b"IHDR".to_vec();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 0, 0, 0, 0]);
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(&ihdr);
        png.extend_from_slice(&crc32(&ihdr).to_be_bytes());
        png.extend_from_slice(&[0, 0, 0, 0]);
        png.extend_from_slice(b"IDAT");
        png.extend_from_slice(&crc32(b"IDAT").to_be_bytes());
        png
    }

    fn crc32(data: &[u8]) -> u32 {
        !data.iter().fold(u32::MAX, |crc, byte| (0..8).fold(crc ^ u32::from(*byte), |c, _| if c & 1 == 1 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 }))
    }

    /// An image is refused by the size its header gives, so what it
    /// would decode to costs nothing.
    #[test]
    fn an_image_over_the_limit_is_refused_from_its_header() {
        for (w, h) in [(8193, 8192), (30_000, 30_000), (u32::MAX / 2, 3)] {
            let refused = decode_image(&png_header(w, h)).expect_err("too many pixels");
            assert!(matches!(refused, image::ImageError::Limits(_)), "{w}x{h}: {refused:?}");
            assert!(image_error(&refused).contains("67 megapixels"), "{}", image_error(&refused));
        }
        let cut_short = decode_image(&png_header(8192, 8192)).expect_err("no picture after the header");
        assert!(!matches!(cut_short, image::ImageError::Limits(_)), "a size litegen takes is read on: {cut_short:?}");
    }

    /// A picture is worked on for a caller only when that fits: at 2 GB, where
    /// 1 GB is for such work, one of 41 megapixels. Everybody's 4K images do,
    /// however small the machine.
    #[test]
    fn the_largest_picture_fits_the_memory_there_is() {
        const MB: u64 = 1_000_000;
        assert_eq!(largest_in(None), MAX_IMAGE_PIXELS, "nobody knows how much there is");
        assert_eq!(largest_in(Some(1_000 * MB)) / MB, 41);
        for memory in [1_620 * MB, 32_000 * MB] {
            assert_eq!(largest_in(Some(memory)), MAX_IMAGE_PIXELS, "no more than is ever decoded");
        }
        assert_eq!(largest_in(Some(MB)), 20 * MB);
        assert!(largest_in(Some(MB)) > 5504 * 3072, "the most pixels a vendor's 4K image has");
        // Here nobody has said how much there is.
        assert_eq!(too_many_pixels(&png_header(8192, 8192)), None);
        assert_eq!(too_many_pixels(&png_header(8193, 8192)).as_deref(), Some("is over 67 megapixels, the most litegen reads"));
        assert_eq!(too_many_pixels(b"no picture"), None, "decoding it says what is wrong");
    }

    /// Work on pictures takes its memory by the largest of them, known before
    /// any is decoded.
    #[test]
    fn the_memory_for_pictures_goes_by_the_largest() {
        let (small, large) = (png_header(640, 480), png_header(4000, 3000));
        let beside = |bytes: &[u8]| (1 << 20) + 3 * bytes.len() as u64;
        assert_eq!(picture_memory([&small[..], &large, b"no picture"]), 12_000_000 * BYTES_A_PIXEL + beside(&large));
        assert_eq!(picture_memory([&small[..]]), memory_for(640, 480) + beside(&small));
        let refused = png_header(30_000, 30_000);
        assert_eq!(picture_memory([&refused[..], b"no picture"]), beside(&refused), "neither is decoded, and both are opened");
        assert_eq!(picture_memory([]), 0);
        assert_eq!(memory_for(30_000, 30_000), MAX_IMAGE_PIXELS * BYTES_A_PIXEL, "nothing is made larger than what is read");
    }

    /// A PNG of 24 x 16 with a colour profile of so many bytes, and with this
    /// text beside it.
    fn with_profile(profile: usize, text: usize) -> Vec<u8> {
        let mut png = Vec::new();
        image::RgbImage::from_fn(24, 16, |x, y| image::Rgb([x as u8, y as u8, 7]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let mut chunk = |name: &[u8; 4], body: &[u8]| {
            let named = [name, body].concat();
            let chunk = [&(body.len() as u32).to_be_bytes()[..], &named, &crc32(&named).to_be_bytes()].concat();
            // Behind the header, before the picture.
            drop(png.splice(33..33, chunk));
        };
        chunk(b"iCCP", &[&b"a profile\0\0"[..], &miniz_oxide::deflate::compress_to_vec_zlib(&vec![0; profile], 6)].concat());
        chunk(b"tEXt", &[&b"Comment\0"[..], &vec![b'x'; text]].concat());
        png
    }

    /// A picture's file says nothing of what its profile unpacks to: a few KB
    /// may be megabytes. An honest one is read with the picture; one that is
    /// longer than the file is worth is left out, and the picture is the same.
    #[test]
    fn a_colour_profile_is_unpacked_no_further_than_its_file_is_worth() {
        let kept = |png: &[u8]| open_held(png).unwrap().icc_profile().unwrap().map(|profile| profile.len());
        let plain = decode_image(&with_profile(0, 0)).unwrap();
        for (profile, text, read) in [(3_000, 40, true), (600_000, 0, true), (900_000, 400_000, true), (3 << 20, 0, false), (4 << 20, 40, false)] {
            let png = with_profile(profile, text);
            assert_eq!(kept(&png), read.then_some(profile), "a profile of {profile} bytes in a file of {}", png.len());
            assert_eq!((image_size(&png), shown_size(&png)), (Some((24, 16)), Some((24, 16))));
            assert_eq!(decode_image(&png).unwrap(), plain, "the picture with a profile of {profile} bytes");
        }
        // A picture may be all one line.
        let mut wide = Vec::new();
        let line = image::ImageBuffer::<image::Rgba<u16>, _>::new(300_000, 1);
        line.write_to(&mut std::io::Cursor::new(&mut wide), image::ImageFormat::Png).unwrap();
        assert_eq!((decode_image(&wide).unwrap().width(), shown_size(&wide)), (300_000, Some((300_000, 1))), "in a file of {} bytes", wide.len());
        // Whatever the file has beside the picture is no reason to refuse it.
        for text in [100_000, 3 << 20, 5_000_000] {
            assert_eq!(decode_image(&with_profile(9, text)).unwrap(), plain, "with a text of {text} bytes");
        }
    }

    /// A GIF of `screen`, whose one frame has another size.
    fn gif_of(screen: (u16, u16), frame: (u16, u16)) -> Vec<u8> {
        let mut gif = Vec::new();
        let mut encoder = gif::Encoder::new(&mut gif, screen.0, screen.1, &[9, 90, 200, 0, 0, 0]).unwrap();
        let pixels = vec![0; usize::from(frame.0) * usize::from(frame.1)];
        encoder.write_frame(&gif::Frame { width: frame.0, height: frame.1, buffer: pixels.into(), ..Default::default() }).unwrap();
        drop(encoder);
        gif
    }

    /// A GIF's frame may be larger than the picture it is on, and is unpacked
    /// whole. A little larger is what careless programs make.
    #[test]
    fn a_frame_far_larger_than_its_picture_is_refused() {
        for (screen, frame) in [((64, 64), (64, 64)), ((64, 64), (70, 65)), ((64, 64), (400, 400)), ((1500, 1500), (1500, 1501))] {
            let read = decode_image(&gif_of(screen, frame)).unwrap();
            assert_eq!((read.width(), read.height()), (screen.0.into(), screen.1.into()), "{frame:?} on {screen:?}");
        }
        let large = gif_of((64, 64), (1024, 1024));
        assert_eq!(image_size(&large), Some((64, 64)), "what it says it is");
        let refused = decode_image(&large).expect_err("four megabytes for a picture of 64 x 64");
        assert!(matches!(refused, image::ImageError::Limits(_)), "{refused:?}");
        assert!(image_error(&refused).contains("far more than a picture of its size"), "{}", image_error(&refused));
    }

    /// A lossless WebP of 400 KB may name 13,456 sets of codes, for each of
    /// which its decoder builds tables, whatever the picture's size.
    #[test]
    fn a_picture_with_more_tables_than_an_encoder_makes_is_refused() {
        use crate::mesh::fixtures::lossless_webp;
        let large = lossless_webp(464, 13_456);
        assert_eq!(image_size(&large), Some((464, 464)));
        let refused = decode_image(&large).expect_err("67 MB of tables for a picture of 464 x 464");
        assert!(matches!(refused, image::ImageError::Limits(_)), "{refused:?}");
        assert!(image_error(&refused).contains("far more than a picture of its size"), "{}", image_error(&refused));
        // As many as an encoder may make are counted, and left to the decoder: these pixels are missing.
        let honest = lossless_webp(464, 2_600);
        assert!(!matches!(decode_image(&honest).expect_err("it has no pixels"), image::ImageError::Limits(_)));
        assert_eq!(picture_memory([&honest[..]]), memory_for(464, 464) + (1 << 20) + 3 * honest.len() as u64 + (64 << 20));
        assert_eq!(picture_memory([&b"RIFF\0\0\0\0WEBPVP8 "[..]]), (1 << 20) + 3 * 16, "a lossy picture has none");
    }

    fn webp(b64: &str) -> Vec<u8> {
        B64.decode(b64).unwrap()
    }

    /// Four of 24 x 16 as Google's tools make them: a photo with a profile and
    /// a camera's note to turn it, one with a transparent part, one that isn't
    /// lossy, and an animation.
    const PHOTO: &str = "UklGRjgBAABXRUJQVlA4WAoAAAAoAAAAFwAADwAASUNDUKAAAABwcm9maWxlIHByb2ZpbGUgcHJvZmlsZSBwcm9maWxlIHByb2ZpbGUgcHJvZmlsZSBwcm9maWxlIHByb2ZpbGUgcHJvZmlsZSBwcm9maWxlIHByb2ZpbGUgcHJvZmlsZSBwcm9maWxlIHByb2ZpbGUgcHJvZmlsZSBwcm9maWxlIHByb2ZpbGUgcHJvZmlsZSBwcm9maWxlIHByb2ZpbGUgVlA4IFAAAADwAwCdASoYABAAPtE4sFMoIiWjmAEAGglsAJ0yhHA3oABhBcgbWQFgAP70U3vdS7ysElgMuJeDo3TtZP6X7Wtd1uo4Q4JZtMEhwErIRuIUAEVYSUYaAAAATU0AKgAAAAgAAQESAAMAAAABAAYAAAAAAAA=";
    const CUT_OUT: &str = "UklGRowAAABXRUJQVlA4WAoAAAAQAAAAFwAADwAAQUxQSBMAAAABD/Ce/4iIIBBIMtlfdYKI/kfMAFZQOCBSAAAA8AMAnQEqGAAQAD7ROLBTKCIlo5gBABoJbACdMoRwN6AAYQXDr9yTAAD+9FN73Uu8rBJYDLiXg6N07WT+mGSpmbWHcuywXYNMEhE3Mix4vYAAAA==";
    const DRAWING: &str = "UklGRvIAAABXRUJQVlA4WAoAAAAwAAAAFwAADwAASUNDUKAAAABwcm9maWxlIHByb2ZpbGUgcHJvZmlsZSBwcm9maWxlIHByb2ZpbGUgcHJvZmlsZSBwcm9maWxlIHByb2ZpbGUgcHJvZmlsZSBwcm9maWxlIHByb2ZpbGUgcHJvZmlsZSBwcm9maWxlIHByb2ZpbGUgcHJvZmlsZSBwcm9maWxlIHByb2ZpbGUgcHJvZmlsZSBwcm9maWxlIHByb2ZpbGUgVlA4TCsAAAAvF8ADELkyRPQ/dhHR/wCRtk0d3L/jwcNRGBSBQJLY9ItNABMR0RIOUP8JAA==";
    const ANIMATION: &str = "UklGRvAAAABXRUJQVlA4WAoAAAACAAAAFwAADwAAQU5JTQYAAAD/////AABBTk1GaAAAAAAAAAAAABcAAA8AAGQAAABWUDggUAAAAPADAJ0BKhgAEAA+0TiwUygiJaOYAQAaCWwAnTKEcDegAGEFyBtZAWAA/vRTe91LvKwSWAy4l4OjdO1k/pfta13W6jhDglm0wSHASshG4hQAQU5NRlQAAAACAAACAAALAAAHAABkAAAAVlA4IDwAAAAwAgCdASoMAAgAAsBMJbACdLoB+AADIC+/wAD+9d1urE3Qj/ikom+mWgShn+n30tXiDMpXrM7n7gX0AAA=";

    /// A WebP's head says how large it is, and the frame in it says so again.
    /// The decoder unpacks the frame before it compares the two, and takes as
    /// much memory for a camera's notes as they say they are long.
    #[test]
    fn a_webp_is_no_picture_unless_its_parts_are_what_its_head_says() {
        for (name, file) in [("a photo", PHOTO), ("a cut-out", CUT_OUT), ("a drawing", DRAWING), ("an animation", ANIMATION)] {
            let read = decode_image(&webp(file)).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!((image_size(&webp(file)), (read.width(), read.height())), (Some((24, 16)), (24, 16)), "{name}");
        }
        assert_eq!(shown_size(&webp(PHOTO)), Some((16, 24)), "turned, as its camera says");

        for (name, file) in [("a photo", PHOTO), ("a cut-out", CUT_OUT), ("an animation", ANIMATION)] {
            let mut large = webp(file);
            let frame = large.windows(3).position(|code| code == [0x9d, 0x01, 0x2a]).expect("a lossy frame") + 3;
            large[frame..frame + 4].copy_from_slice(&[0, 4, 0, 4]); // 1024 x 1024
            assert_eq!((image_size(&large), shown_size(&large)), (None, None), "{name}");
            let refused = decode_image(&large).expect_err("a frame of 1024 x 1024 in a picture of 24 x 16");
            assert!(image_error(&refused).contains("not what its head says"), "{name}: {}", image_error(&refused));
        }
        // It has 14 bits for a side of this one, so 16,384 is none to it.
        let none = b"RIFF\x1a\0\0\0WEBPVP8L\x0a\0\0\0\x2f\xff\xff\xff\x0f\0\0\0\0\0".to_vec();
        assert_eq!((image_size(&none), shown_size(&none)), (None, None), "a picture of no pixels");
        let mut long = webp(PHOTO);
        let notes = long.windows(4).position(|part| part == b"EXIF").expect("the camera's notes") + 4;
        long[notes..notes + 4].copy_from_slice(&(64u32 << 20).to_le_bytes());
        assert_eq!((image_size(&long), shown_size(&long)), (None, None), "notes of 64 MiB in a file of 320 bytes");
    }

    /// An upload is measured where it lies.
    #[test]
    fn a_picture_on_the_disk_is_measured_as_one_that_is_held() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str, bytes: &[u8]| {
            let path = folder.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            image_size_on_disk(&path)
        };
        assert_eq!(at("a", &with_profile(4 << 20, 9)), Some((24, 16)));
        assert_eq!(at("b", &webp(ANIMATION)), Some((24, 16)));
        assert_eq!((at("c", b"no picture"), image_size_on_disk(folder.path())), (None, None));
    }

    /// A phone's portrait is stored on its side with a note to turn it: its
    /// shape is the one people see.
    #[test]
    fn an_image_is_measured_as_it_is_shown() {
        let mut jpeg = Vec::new();
        image::GrayImage::new(40, 30).write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg).unwrap();
        // An Exif segment with one tag, Orientation (0x0112) = 6: turn it a quarter clockwise.
        let exif = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let mut turned = jpeg[..2].to_vec();
        turned.extend([0xFF, 0xE1]);
        turned.extend((exif.len() as u16 + 2).to_be_bytes());
        turned.extend(exif);
        turned.extend(&jpeg[2..]);
        assert_eq!((shown_size(&jpeg), shown_size(&turned)), (Some((40, 30)), Some((30, 40))));
        assert_eq!(shown_size(b"not an image"), None);
    }

    #[test]
    fn a_data_uris_head_is_taken_off_once() {
        assert_eq!(strip_data_prefix("data:image/png;base64,QUJD"), "QUJD");
        assert_eq!(strip_data_prefix("QUJD"), "QUJD");
        assert_eq!(strip_data_prefix("data:no comma"), "data:no comma");
        assert_eq!(data_uri_mime("data:image/png;base64,QUJD"), Some("image/png"));
        assert_eq!((data_uri_mime("data:;base64,QUJD"), data_uri_mime("QUJD")), (None, None));
        assert_eq!(decode_base64(" data:image/png;base64,QUJD".trim()).unwrap(), b"ABC");
        assert_eq!(decode_base64("QUJD\n").unwrap(), b"ABC");
        assert!(decode_base64("not base64").is_err());
    }
}
