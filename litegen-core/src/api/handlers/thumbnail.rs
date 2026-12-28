//! A kept picture, small enough for the row of a list (`GET /v1/generations/{id}/assets/{index}?thumbnail=true`). A page
//! of them is a few hundred kilobytes, where the pictures themselves are tens of megabytes.

use std::io::Cursor;
use std::sync::LazyLock;

use futures::TryStreamExt;
use tokio::sync::Semaphore;

use super::files::{own_origin_file_headers, FileAnswer, FOR_ITS_CALLER};
use super::*;
use crate::util::blocking::image_work;
use crate::util::content::{decode_image, picture_memory};

/// The most pixels it is wide and high: twice what a row shows, for a screen with as many to a point.
const EDGE: u32 = 96;

/// The largest file one is made of.
const MOST_READ: u64 = 32 << 20;

/// How many files are read for it at once: each is in memory for as long.
static READING: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(2, 4)));

#[derive(Clone)]
struct Small {
    bytes: bytes::Bytes,
    content_type: &'static str,
}

/// Those made lately, by their generation and their place in it: 8 MB of them, thousands of JPEGs or hundreds of PNGs.
static MADE: LazyLock<moka::future::Cache<(String, usize), Small>> =
    LazyLock::new(|| moka::future::Cache::builder().weigher(|_, small: &Small| small.bytes.len() as u32).max_capacity(8 << 20).build());

/// `asset`, which stands at `index` of `gen`, made small, for a caller who may have it. None for what has no small
/// picture: a clip, a mesh, a picture that is as small already, one that litegen didn't keep or can't read.
pub(super) async fn thumbnail(
    state: &Arc<AppState>,
    gen: &crate::types::Generation,
    index: usize,
    asset: &GenerationAsset,
) -> Option<axum::response::Response> {
    let a_picture = ["png", "jpg", "jpeg", "webp", "gif"].contains(&asset.format.as_str());
    let small_already = asset.width.zip(asset.height).is_some_and(|(width, height)| width.max(height) <= EDGE);
    if !a_picture || small_already || !asset.kept || gen.files_deleted_at.is_some() {
        return None;
    }
    // A page of them is asked for by everybody who looks at it, at once.
    let small = MADE.optionally_get_with((gen.id.clone(), index), made_of(state, gen, asset)).await?;
    let mut answer = small.bytes.into_response();
    answer.extensions_mut().insert(FileAnswer);
    for (name, value) in own_origin_file_headers(small.content_type.to_string(), FOR_ITS_CALLER) {
        answer.headers_mut().insert(name, axum::http::HeaderValue::from_str(&value).ok()?);
    }
    Some(answer)
}

async fn made_of(state: &Arc<AppState>, gen: &crate::types::Generation, asset: &GenerationAsset) -> Option<Small> {
    let _reading = READING.acquire().await.ok()?;
    let stores = crate::proxy::retention::stores_for(&crate::access::present::Presenting::of(state), gen.app_id.as_deref()).await;
    let (store, key) = stores.find(&gen.id, &crate::store::KeptFile::of(gen, &asset.url)).await.ok()??;
    let reading = async {
        let file = store.open(&key, None).await.ok()??;
        let (mut body, mut bytes) = (file.body, Vec::with_capacity(file.len.unwrap_or(0).min(MOST_READ) as usize));
        while let Some(piece) = body.try_next().await.ok()? {
            if (bytes.len() + piece.len()) as u64 > MOST_READ {
                return None;
            }
            bytes.extend_from_slice(&piece);
        }
        Some(bytes)
    };
    // The store may be anybody's bucket, and slow.
    let bytes = tokio::time::timeout(crate::util::ssrf::time_for(0), reading).await.ok()??;
    image_work(picture_memory([&bytes[..]]), move || shrunk(&bytes)).await.ok()?
}

/// The picture of `bytes` within [`EDGE`]: a JPEG, or a PNG where something shows through it.
fn shrunk(bytes: &[u8]) -> Option<Small> {
    let picture = decode_image(bytes).ok()?;
    if picture.width().max(picture.height()) <= EDGE {
        return None;
    }
    let small = picture.thumbnail(EDGE, EDGE);
    let mut out = Cursor::new(Vec::new());
    // A vendor's 254 for 255 shows nothing.
    let content_type = if small.has_alpha() && small.to_rgba8().pixels().any(|pixel| pixel[3] < 250) {
        small.to_rgba8().write_to(&mut out, image::ImageFormat::Png).ok()?;
        "image/png"
    } else {
        small.to_rgb8().write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)).ok()?;
        "image/jpeg"
    };
    Some(Small { bytes: out.into_inner().into(), content_type })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, Rgba, RgbaImage};

    fn png(width: u32, height: u32, of: Rgba<u8>) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        DynamicImage::from(RgbaImage::from_pixel(width, height, of)).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn a_picture_keeps_its_shape_and_what_shows_through_it() {
        let read = |small: Small| (image::load_from_memory(&small.bytes).unwrap(), small.content_type);
        let (wide, kind) = read(shrunk(&png(1600, 900, Rgba([200, 40, 40, 255]))).unwrap());
        assert_eq!((wide.width(), wide.height(), kind), (96, 54, "image/jpeg"));
        let (glass, kind) = read(shrunk(&png(300, 600, Rgba([200, 40, 40, 90]))).unwrap());
        assert_eq!((glass.width(), glass.height(), kind, glass.to_rgba8().get_pixel(5, 5)[3]), (48, 96, "image/png", 90));
        assert_eq!(read(shrunk(&png(300, 300, Rgba([9, 9, 9, 254]))).unwrap()).1, "image/jpeg", "nearly nothing shows through");
        assert!(shrunk(&png(96, 64, Rgba([9, 9, 9, 255]))).is_none(), "as small already");
        assert!(shrunk(b"glTF").is_none(), "no picture");
    }
}
