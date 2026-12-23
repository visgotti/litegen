//! What a finished video is, read from its bytes (PixelGenie L10): its
//! length, frame rate, size and whether it carries audio — so a caller that
//! extracts frames knows what it got without probing the file itself. Reads
//! MP4 / MOV (ISO-BMFF boxes) and GIF; anything else reports nothing.

use crate::types::VideoMedia;

/// Everything the bytes say; a field litegen cannot read stays `None`.
pub fn probe(bytes: &[u8]) -> VideoMedia {
    if bytes.starts_with(b"GIF8") {
        return gif(std::io::Cursor::new(bytes)).unwrap_or_default();
    }
    mp4(bytes).unwrap_or_default()
}

/// How far apart the parts of a clip may say its length is. H.264 stores its
/// frames out of order, so the media runs a few of them past what plays.
/// Further, and one of the parts is wrong.
const AGREE_S: f64 = 0.25;

/// A clip a price is read from: as long as it plays, by the movie's header, as
/// `ffprobe` has it, and as large as the largest of its parts says. A header
/// can lie, and the vendor bills the length its own reader finds, so every
/// other part that says one is read too (each picture and sound track's
/// header, its media's and its sample table). A clip whose parts disagree is
/// refused, as is one whose header can't say its length, each with the command
/// that rewrites it.
pub fn measure(bytes: &[u8]) -> Result<VideoMedia, String> {
    const UNREADABLE: &str = "litegen can't read the length of this clip, which this model is priced by: \
                              send a whole MP4 or MOV, as `ffmpeg -i clip whole.mp4` makes";
    if bytes.starts_with(b"GIF8") {
        return gif(std::io::Cursor::new(bytes)).filter(|m| m.duration_s > Some(0.0)).ok_or_else(|| UNREADABLE.to_string());
    }
    const FRAGMENTED: &str = "this clip is a fragmented MP4, whose header doesn't say its length, and this model is priced by it: \
                              rewrite it with `ffmpeg -i clip.mp4 -c copy whole.mp4` and send that";
    let mut movie = None;
    let mut rest = bytes;
    while !rest.is_empty() {
        let (kind, payload, size) = next_box(rest).ok_or(UNREADABLE)?;
        match kind {
            b"moof" => return Err(FRAGMENTED.into()),
            b"moov" if movie.is_some() => {
                return Err("this clip has two movie headers, and this model is priced by the length one says: \
                            rewrite it with `ffmpeg -i clip.mp4 -c copy whole.mp4` and send that"
                    .into());
            }
            b"moov" => movie = Some(payload),
            _ => {}
        }
        rest = &rest[size..];
    }
    let movie = movie.ok_or(UNREADABLE)?;
    if child(movie, b"mvex").is_some() {
        return Err(FRAGMENTED.into());
    }
    let mut media = mp4(bytes).ok_or(UNREADABLE)?;

    // The longest that each kind of part says: the movie's header, the
    // tracks' (both in the movie's clock), their media's and their samples'.
    let [mut whole, mut tracks, mut headers, mut samples] = [0.0f64; 4];
    let seconds = |duration: f64, clock: u32| if clock > 0 { duration / f64::from(clock) } else { 0.0 };
    // All ones is "the duration can't be determined".
    let said = |duration: u64| if duration == u64::from(u32::MAX) || duration == u64::MAX { 0.0 } else { duration as f64 };
    let clock = child(movie, b"mvhd").and_then(timing).map_or(0, |(clock, _)| clock);
    for (clock, duration) in within(movie, &[b"mvhd"]).into_iter().filter_map(timing) {
        whole = whole.max(seconds(said(duration), clock));
    }
    let (mut width, mut height) = (0u32, 0u32);
    for track in within(movie, &[b"trak"]) {
        let kinds: Vec<&[u8]> = within(track, &[b"mdia", b"hdlr"]).into_iter().filter_map(|h| h.get(8..12)).collect();
        let picture = kinds.contains(&&b"vide"[..]);
        if !picture && !kinds.contains(&&b"soun"[..]) {
            continue;
        }
        for header in within(track, &[b"tkhd"]) {
            // 16.16 fixed-point width and height, after the matrix.
            let (duration, size) = if header.first() == Some(&1) { (be64(header, 28), 88) } else { (be32(header, 20).map(u64::from), 76) };
            tracks = tracks.max(seconds(said(duration.unwrap_or(0)), clock));
            if picture {
                width = width.max(be32(header, size).map_or(0, |w| w >> 16));
                height = height.max(be32(header, size + 4).map_or(0, |h| h >> 16));
            }
        }
        // Each table is added up once, however many headers a file has.
        let ticks = within(track, &[b"mdia", b"minf", b"stbl", b"stts"]).into_iter().fold(0.0, |most: f64, table| {
            let runs = (be32(table, 4).unwrap_or(0) as usize).min(table.len() / 8);
            let of = |i: usize| Some(f64::from(be32(table, 8 + i * 8)?) * f64::from(be32(table, 12 + i * 8)?));
            most.max((0..runs).filter_map(of).sum())
        });
        for (clock, duration) in within(track, &[b"mdia", b"mdhd"]).into_iter().filter_map(timing) {
            headers = headers.max(seconds(said(duration), clock));
            samples = samples.max(seconds(ticks, clock));
        }
        for table in within(track, &[b"mdia", b"minf", b"stbl", b"stsd"]).into_iter().filter(|_| picture).filter_map(|t| t.get(8..)) {
            for (_, described) in boxes(table) {
                let side = |at: usize| described.get(at..at + 2).map_or(0, |b| u32::from(u16::from_be_bytes([b[0], b[1]])));
                (width, height) = (width.max(side(24)), height.max(side(26)));
            }
        }
    }
    if width == 0 || height == 0 {
        return Err("this clip has no picture litegen can find the size of".into());
    }
    let says = || [whole, tracks, headers, samples].into_iter().filter(|s| *s > 0.0);
    let longest = says().reduce(f64::max).ok_or(UNREADABLE)?;
    let shortest = says().fold(longest, f64::min);
    if longest - shortest > AGREE_S {
        let s = |seconds: f64| (seconds * 100.0).round() / 100.0;
        return Err(format!(
            "this clip says it is {} s long in one place and {} s in another, and this model is priced by its length: \
             cut it for good with `ffmpeg -i clip.mp4 -bf 0 cut.mp4` and send that",
            s(shortest),
            s(longest)
        ));
    }
    let plays = if whole > 0.0 { whole } else { longest };
    media.duration_s = Some((plays * 1000.0).round() / 1000.0);
    (media.width, media.height) = (Some(width), Some(height));
    Ok(media)
}

/// Every box at the end of `path`, inside `data`: a second one of a kind is
/// read too, since a vendor's reader may go by the last.
fn within<'a>(data: &'a [u8], path: &[&[u8; 4]]) -> Vec<&'a [u8]> {
    path.iter().fold(vec![data], |inside, kind| {
        inside.into_iter().flat_map(|d| boxes(d).filter(|(k, _)| *k == *kind).map(|(_, payload)| payload)).collect()
    })
}

/// The most of an MP4's `moov` box [`probe_file`] reads into memory: far
/// more than any real one (its sample tables), and still a bounded read.
const MAX_MOOV_BYTES: u64 = 64 * 1024 * 1024;

/// What the video file at `path` says, as [`probe`] would of its bytes,
/// without reading the file into memory: an MP4/MOV's top-level boxes are
/// walked by seeking, and only its `moov` is read (wherever it sits, before
/// or after the media); a GIF is decoded a frame at a time. Blocking: run it
/// on a blocking thread.
pub fn probe_file(path: &std::path::Path) -> VideoMedia {
    probe_path(path).unwrap_or_default()
}

fn probe_path(path: &std::path::Path) -> Option<VideoMedia> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut head = [0u8; 16];
    let mut at = 0u64;
    while at + 8 <= len {
        file.seek(SeekFrom::Start(at)).ok()?;
        let got = file.by_ref().take(16).read(&mut head).ok()?;
        if at == 0 && head.starts_with(b"GIF8") {
            file.seek(SeekFrom::Start(0)).ok()?;
            return gif(std::io::BufReader::new(file));
        }
        if got < 8 {
            return None;
        }
        let (header, size) = match u32::from_be_bytes(head[..4].try_into().ok()?) {
            0 => (8, len - at),
            1 if got >= 16 => (16, u64::from_be_bytes(head[8..16].try_into().ok()?)),
            1 => return None,
            n => (8, u64::from(n)),
        };
        if size < header || size > len - at {
            return None;
        }
        if &head[4..8] == b"moov" {
            if size > MAX_MOOV_BYTES {
                return None;
            }
            let mut moov = vec![0u8; usize::try_from(size).ok()?];
            file.seek(SeekFrom::Start(at)).ok()?;
            file.read_exact(&mut moov).ok()?;
            return mp4(&moov);
        }
        at += size;
    }
    None
}

fn gif<R: std::io::BufRead + std::io::Seek>(reader: R) -> Option<VideoMedia> {
    use image::{AnimationDecoder, ImageDecoder};
    let decoder = image::codecs::gif::GifDecoder::new(reader).ok()?;
    let (width, height) = decoder.dimensions();
    let (mut frames, mut ms) = (0u32, 0f64);
    for frame in decoder.into_frames() {
        let frame = frame.ok()?;
        let (n, d) = frame.delay().numer_denom_ms();
        frames += 1;
        ms += f64::from(n) / f64::from(d.max(1));
    }
    let seconds = ms / 1000.0;
    Some(VideoMedia {
        duration_s: Some(seconds),
        fps: (seconds > 0.0).then(|| f64::from(frames) / seconds),
        width: Some(width),
        height: Some(height),
        has_audio: Some(false),
    })
}

/// The box `data` starts with, unless it runs past the end: its type, its
/// payload and its whole size.
fn next_box(data: &[u8]) -> Option<(&[u8; 4], &[u8], usize)> {
    let size = u64::from(be32(data, 0)?);
    let kind = data.get(4..8)?.try_into().ok()?;
    let (header, size) = match size {
        0 => (8, data.len() as u64),
        1 => (16, be64(data, 8)?),
        _ => (8, size),
    };
    let size = usize::try_from(size).ok().filter(|s| *s >= header && *s <= data.len())?;
    Some((kind, &data[header..size], size))
}

/// The boxes directly inside `data`: (type, payload).
fn boxes(mut data: &[u8]) -> impl Iterator<Item = (&[u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let (kind, payload, size) = next_box(data)?;
        data = &data[size..];
        Some((kind, payload))
    })
}

fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(data).find(|(k, _)| *k == kind).map(|(_, p)| p)
}

fn be32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn be64(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(data.get(at..at + 8)?.try_into().ok()?))
}

/// (timescale, duration) of an `mvhd` or `mdhd` payload, by its version.
fn timing(header: &[u8]) -> Option<(u32, u64)> {
    match header.first()? {
        1 => Some((be32(header, 20)?, be64(header, 24)?)),
        _ => Some((be32(header, 12)?, u64::from(be32(header, 16)?))),
    }
}

fn mp4(bytes: &[u8]) -> Option<VideoMedia> {
    let moov = child(bytes, b"moov")?;
    let (timescale, duration) = timing(child(moov, b"mvhd")?)?;
    let mut media = VideoMedia {
        duration_s: (timescale > 0).then(|| duration as f64 / f64::from(timescale)),
        has_audio: Some(false),
        ..Default::default()
    };
    for (_, trak) in boxes(moov).filter(|(k, _)| *k == b"trak") {
        let Some(mdia) = child(trak, b"mdia") else { continue };
        let Some(hdlr) = child(mdia, b"hdlr") else { continue };
        match hdlr.get(8..12) {
            Some(b"soun") => media.has_audio = Some(true),
            Some(b"vide") if media.width.is_none() => {
                if let Some(tkhd) = child(trak, b"tkhd") {
                    // 16.16 fixed-point width and height, after the matrix.
                    let at = if tkhd.first() == Some(&1) { 88 } else { 76 };
                    media.width = be32(tkhd, at).map(|w| w >> 16);
                    media.height = be32(tkhd, at + 4).map(|h| h >> 16);
                }
                let stts = child(mdia, b"minf").and_then(|m| child(m, b"stbl")).and_then(|s| child(s, b"stts"));
                if let (Some((ts, dur)), Some(stts)) = (child(mdia, b"mdhd").and_then(timing), stts) {
                    let entries = be32(stts, 4).unwrap_or(0) as usize;
                    let frames: u64 = (0..entries).filter_map(|i| be32(stts, 8 + i * 8)).map(u64::from).sum();
                    let seconds = dur as f64 / f64::from(ts.max(1));
                    media.fps = (seconds > 0.0 && frames > 0).then(|| frames as f64 / seconds);
                }
            }
            _ => {}
        }
    }
    Some(media)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        out
    }

    fn full(version: u8, rest: &[u8]) -> Vec<u8> {
        let mut out = vec![version, 0, 0, 0];
        out.extend_from_slice(rest);
        out
    }

    fn header(timescale: u32, duration: u32) -> Vec<u8> {
        let mut rest = vec![0; 8];
        rest.extend_from_slice(&timescale.to_be_bytes());
        rest.extend_from_slice(&duration.to_be_bytes());
        rest.extend_from_slice(&[0; 80]);
        full(0, &rest)
    }

    fn trak(handler: &[u8; 4], size: Option<(u32, u32)>, timescale: u32, duration: u32, frames: Option<(u32, u32)>) -> Vec<u8> {
        let mut tkhd = vec![0; 72];
        let (w, h) = size.unwrap_or((0, 0));
        tkhd.extend_from_slice(&(w << 16).to_be_bytes());
        tkhd.extend_from_slice(&(h << 16).to_be_bytes());
        let mut hdlr = vec![0; 4];
        hdlr.extend_from_slice(handler);
        hdlr.extend_from_slice(&[0; 12]);
        let mut stbl = Vec::new();
        if let Some((count, delta)) = frames {
            let mut stts = 1u32.to_be_bytes().to_vec();
            stts.extend_from_slice(&count.to_be_bytes());
            stts.extend_from_slice(&delta.to_be_bytes());
            stbl = bx(b"stbl", &bx(b"stts", &full(0, &stts)));
        }
        let mdia = [bx(b"mdhd", &header(timescale, duration)), bx(b"hdlr", &full(0, &hdlr)), bx(b"minf", &stbl)].concat();
        bx(b"trak", &[bx(b"tkhd", &full(0, &tkhd)), bx(b"mdia", &mdia)].concat())
    }

    // ─── A clip a price is read from ────────────────────────────────────────

    /// One track of a clip, by what each of its parts says: its own header (in
    /// the movie's clock, 1000 a second), its media's header and its sample
    /// table, in seconds.
    #[derive(Clone, Copy)]
    struct Says {
        track: f64,
        media: f64,
        samples: f64,
        size: (u32, u32),
        described: (u16, u16),
    }

    /// A picture track of `seconds` at 1280×720, whose parts agree.
    fn picture(seconds: f64) -> Says {
        Says { track: seconds, media: seconds, samples: seconds, size: (1280, 720), described: (1280, 720) }
    }

    /// An MP4 whose movie header says `movie` seconds.
    fn clip(movie: f64, tracks: &[(&[u8; 4], Says)]) -> Vec<u8> {
        const FPS: u32 = 24;
        let ms = |seconds: f64| (seconds * 1000.0).round() as u32;
        let traks: Vec<u8> = tracks
            .iter()
            .flat_map(|(kind, says)| {
                // Version and flags, two dates, the track's number, 4 reserved, then its length.
                let mut tkhd = vec![0; 20];
                tkhd.extend_from_slice(&ms(says.track).to_be_bytes());
                tkhd.extend_from_slice(&[0; 52]);
                tkhd.extend_from_slice(&(says.size.0 << 16).to_be_bytes());
                tkhd.extend_from_slice(&(says.size.1 << 16).to_be_bytes());
                let mut hdlr = vec![0; 8];
                hdlr.extend_from_slice(*kind);
                hdlr.extend_from_slice(&[0; 12]);
                let frames = (says.samples * f64::from(FPS)).round() as u32;
                let stts = [1u32.to_be_bytes(), frames.to_be_bytes(), 1000u32.to_be_bytes()].concat();
                let mut entry = vec![0; 24];
                entry.extend_from_slice(&says.described.0.to_be_bytes());
                entry.extend_from_slice(&says.described.1.to_be_bytes());
                entry.extend_from_slice(&[0; 50]);
                let stsd = [1u32.to_be_bytes().to_vec(), bx(b"avc1", &entry)].concat();
                let stbl = bx(b"stbl", &[bx(b"stsd", &full(0, &stsd)), bx(b"stts", &full(0, &stts))].concat());
                let media = header(FPS * 1000, (says.media * f64::from(FPS * 1000)).round() as u32);
                let mdia = [bx(b"mdhd", &media), bx(b"hdlr", &hdlr), bx(b"minf", &stbl)].concat();
                bx(b"trak", &[bx(b"tkhd", &tkhd), bx(b"mdia", &mdia)].concat())
            })
            .collect();
        [bx(b"ftyp", b"isom0000"), bx(b"moov", &[bx(b"mvhd", &header(1000, ms(movie))), traks].concat()), bx(b"mdat", b"frames")].concat()
    }

    fn seconds(clip: &[u8]) -> Result<f64, String> {
        measure(clip).map(|m| m.duration_s.unwrap())
    }

    #[test]
    fn a_priced_clip_is_as_long_as_it_plays() {
        assert_eq!(seconds(&clip(5.0, &[(b"vide", picture(5.0))])), Ok(5.0));
        // What ffmpeg writes for 5 s of H.264: its frames are stored out of
        // order, so the media runs a frame past what the clip plays.
        let stored = Says { media: 5.042, samples: 5.042, ..picture(5.0) };
        assert_eq!(seconds(&clip(5.0, &[(b"vide", stored)])), Ok(5.0));
        // Sound that outlasts the picture plays too.
        assert_eq!(seconds(&clip(5.3, &[(b"vide", picture(5.0)), (b"soun", picture(5.3))])), Ok(5.3));
        // A header that says its length is unknown leaves it to the tracks.
        assert_eq!(seconds(&clip(f64::INFINITY, &[(b"vide", picture(5.0))])), Ok(5.0));
        // Neither a timecode nor a phone's metadata is footage.
        assert_eq!(seconds(&clip(5.0, &[(b"vide", picture(5.0)), (b"tmcd", picture(90.0))])), Ok(5.0));
        let media = measure(&clip(5.0, &[(b"vide", picture(5.0)), (b"soun", picture(5.0))])).unwrap();
        assert_eq!((media.fps.map(f64::round), media.width, media.height, media.has_audio), (Some(24.0), Some(1280), Some(720), Some(true)));
    }

    /// The vendor bills the length its own reader finds. A clip whose parts
    /// disagree would be sold at the one litegen happened to read: a header
    /// that says 1 s over a minute of footage, or a phone's trim, which hides
    /// footage without cutting it.
    #[test]
    fn a_priced_clip_whose_parts_disagree_is_refused_with_the_fix() {
        let whole = picture(60.0);
        for (what, clip) in [
            ("the movie's header, over the rest", clip(1.0, &[(b"vide", whole)])),
            ("both headers, as a trim leaves them", clip(1.0, &[(b"vide", Says { track: 1.0, ..whole })])),
            ("all but the samples", clip(1.0, &[(b"vide", Says { track: 1.0, media: 1.0, ..whole })])),
            ("all but the media's header", clip(1.0, &[(b"vide", Says { track: 1.0, samples: 1.0, ..whole })])),
            ("all but a second picture track", clip(1.0, &[(b"vide", picture(1.0)), (b"vide", whole)])),
            ("all but the sound", clip(1.0, &[(b"vide", picture(1.0)), (b"soun", whole)])),
        ] {
            let why = seconds(&clip).expect_err(what);
            assert!(why.contains("1 s long in one place and 60 s in another") && why.contains("ffmpeg -i"), "{what}: {why}");
        }
        // The most a header can understate a clip by, and past it.
        assert_eq!(seconds(&clip(4.8, &[(b"vide", picture(5.0))])), Ok(4.8));
        assert!(seconds(&clip(4.7, &[(b"vide", picture(5.0))])).is_err());
        // A header that claims more than there is would be over-charged.
        assert!(seconds(&clip(60.0, &[(b"vide", picture(1.0))])).unwrap_err().contains("1 s long in one place and 60 s in another"));
    }

    /// Every table is read once: a file of many media headers over a long
    /// sample table costs what it takes to read it, not one times the other.
    #[test]
    fn a_priced_clip_of_many_headers_is_read_once() {
        const MANY: usize = 40_000;
        let stts = full(0, &[(MANY as u32).to_be_bytes().to_vec(), [1u32.to_be_bytes(), 1u32.to_be_bytes()].concat().repeat(MANY)].concat());
        let mut hdlr = vec![0; 8];
        hdlr.extend_from_slice(b"vide");
        let seconds = 5;
        let mdhd = bx(b"mdhd", &header(MANY as u32 / seconds, MANY as u32));
        let mdia = [mdhd.repeat(MANY), bx(b"hdlr", &hdlr), bx(b"minf", &bx(b"stbl", &bx(b"stts", &stts)))].concat();
        let mut tkhd = vec![0; 76];
        tkhd.extend_from_slice(&[(640u32 << 16).to_be_bytes(), (480u32 << 16).to_be_bytes()].concat());
        let moov = [bx(b"mvhd", &header(1000, seconds * 1000)), bx(b"trak", &[bx(b"tkhd", &tkhd), bx(b"mdia", &mdia)].concat())].concat();
        let clip = bx(b"moov", &moov);
        let began = std::time::Instant::now();
        assert_eq!(measure(&clip).unwrap().duration_s, Some(f64::from(seconds)));
        // 40,000 entries, not the 1.6 billion of a reading for each header.
        assert!(began.elapsed() < std::time::Duration::from_secs(5), "{:?}", began.elapsed());
    }

    #[test]
    fn a_priced_clip_whose_length_its_header_cant_say_is_refused_with_the_fix() {
        let whole = clip(5.0, &[(b"vide", picture(5.0))]);
        let moov = |extra: Vec<u8>| [bx(b"ftyp", b"isom0000"), bx(b"moov", &[bx(b"mvhd", &header(1000, 5000)), extra].concat())].concat();
        for (what, clip, says) in [
            ("its footage in fragments", [whole.clone(), bx(b"moof", &[])].concat(), "-c copy"),
            ("a header that promises fragments", moov(bx(b"mvex", &[])), "-c copy"),
            ("a second movie header", [whole.clone(), moov(Vec::new())].concat(), "two movie headers"),
            ("cut short", whole[..whole.len() - 3].to_vec(), "whole MP4 or MOV"),
            ("something after it", [whole.clone(), b"what is this".to_vec()].concat(), "whole MP4 or MOV"),
            ("a WebM", vec![0x1a, 0x45, 0xdf, 0xa3, 0x01, 0, 0, 0, 0, 0, 0, 0x1f], "whole MP4 or MOV"),
            ("nothing", Vec::new(), "whole MP4 or MOV"),
            ("sound alone", clip(5.0, &[(b"soun", picture(5.0))]), "no picture"),
            ("a length of zero", clip(0.0, &[(b"vide", picture(0.0))]), "whole MP4 or MOV"),
            ("no size", clip(5.0, &[(b"vide", Says { size: (0, 0), described: (0, 0), ..picture(5.0) })]), "no picture"),
        ] {
            let why = seconds(&clip).expect_err(what);
            assert!(why.contains(says), "{what}: {why}");
        }
    }

    #[test]
    fn a_priced_clip_is_as_large_as_its_largest_part_says() {
        let size = |size, described| {
            let m = measure(&clip(5.0, &[(b"vide", Says { size, described, ..picture(5.0) })])).unwrap();
            (m.width.unwrap(), m.height.unwrap())
        };
        assert_eq!(size((640, 360), (1920, 1080)), (1920, 1080));
        assert_eq!(size((1920, 1080), (640, 360)), (1920, 1080));
    }

    #[test]
    fn an_mp4_says_its_length_rate_size_and_audio() {
        // 2 s at 24 fps, 640×360, with an audio track.
        let moov = [
            bx(b"mvhd", &header(1000, 2000)),
            trak(b"vide", Some((640, 360)), 12_288, 24_576, Some((48, 512))),
            trak(b"soun", None, 48_000, 96_000, None),
        ]
        .concat();
        let file = [bx(b"ftyp", b"isomiso2"), bx(b"moov", &moov), bx(b"mdat", &[0; 16])].concat();
        assert_eq!(
            probe(&file),
            VideoMedia { duration_s: Some(2.0), fps: Some(24.0), width: Some(640), height: Some(360), has_audio: Some(true) }
        );
        let silent = [bx(b"moov", &[bx(b"mvhd", &header(1000, 2000)), trak(b"vide", Some((64, 64)), 10, 20, Some((20, 1)))].concat())].concat();
        assert_eq!(probe(&silent).has_audio, Some(false));
        assert_eq!(probe(&silent).fps, Some(10.0));
    }

    /// Review 2026-11-11 P4: a file probes as its bytes do, an MP4 whose
    /// `moov` comes after its media included.
    #[test]
    fn a_file_probes_as_its_bytes_do() {
        let moov = bx(b"moov", &[bx(b"mvhd", &header(1000, 2000)), trak(b"vide", Some((640, 360)), 12_288, 24_576, Some((48, 512))), trak(b"soun", None, 48_000, 96_000, None)].concat());
        let fast_start = [bx(b"ftyp", b"isomiso2"), moov.clone(), bx(b"mdat", &[0; 4096])].concat();
        let moov_last = [bx(b"ftyp", b"isomiso2"), bx(b"mdat", &[0; 4096]), moov].concat();
        let gif = crate::providers::video::visual_mock::generate_sprite_gif(2.0, 4, true);
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in [("fast.mp4", &fast_start), ("last.mp4", &moov_last), ("clip.gif", &gif)] {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            assert_eq!(probe_file(&path), probe(bytes), "{name}");
            assert_ne!(probe_file(&path), VideoMedia::default(), "{name}: something was read");
        }
        assert_eq!(probe_file(&dir.path().join("last.mp4")).duration_s, Some(2.0));
        let junk = dir.path().join("junk.bin");
        std::fs::write(&junk, b"not a video").unwrap();
        assert_eq!(probe_file(&junk), VideoMedia::default());
        assert_eq!(probe_file(&dir.path().join("missing.mp4")), VideoMedia::default());
    }

    #[test]
    fn bytes_litegen_cannot_read_report_nothing() {
        assert_eq!(probe(b"not a video"), VideoMedia::default());
    }
}
