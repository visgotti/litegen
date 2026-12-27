//! Opt-in pixel preservation (PixelGenie 3D doc §4, P2): litegen pastes the
//! init image back outside the edit area, so untouched pixels come back
//! byte-identical from any vendor; `feather_px` blends from the init at the
//! area's edge to the vendor's pixels that far inside it.

/// What preservation needs, fixed when the edit was prepared.
#[derive(Debug, Clone, PartialEq)]
pub struct Preserve {
    /// The init image as sent.
    pub init: bytes::Bytes,
    pub width: u32,
    pub height: u32,
    /// The edit area at the init's size, row by row: true where the vendor's
    /// pixels stand.
    pub area: Vec<bool>,
    pub feather_px: u32,
    /// Encode the result as lossless WebP rather than PNG.
    pub webp: bool,
}

/// The vendor's image with the init pasted back outside the edit area. One of
/// another size is first resized to the init's.
pub fn composite(vendor: &[u8], p: &Preserve) -> Result<Vec<u8>, image::ImageError> {
    let mut out = crate::util::content::decode_image(vendor)?.into_rgba8();
    if out.dimensions() != (p.width, p.height) {
        out = image::imageops::resize(&out, p.width, p.height, image::imageops::FilterType::Lanczos3);
    }
    put_back(&mut out, p)?;
    let mut bytes = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut bytes);
    if p.webp {
        out.write_with_encoder(image::codecs::webp::WebPEncoder::new_lossless(&mut cursor))?;
    } else {
        out.write_to(&mut cursor, image::ImageFormat::Png)?;
    }
    Ok(bytes)
}

/// The init's pixels over `out`'s outside the area, and blended into them
/// within `feather_px` of its edge. What that takes is gone before the result
/// is encoded.
fn put_back(out: &mut image::RgbaImage, p: &Preserve) -> Result<(), image::ImageError> {
    let init = crate::util::content::decode_image(&p.init)?.into_rgba8();
    let depths = depths(&p.area, p.width, p.height);
    for ((o, s), depth) in out.pixels_mut().zip(init.pixels()).zip(depths) {
        // How much of the vendor's pixel stands.
        let w = if p.feather_px == 0 { f32::from(depth.min(1)) } else { (f32::from(depth) / p.feather_px as f32).min(1.0) };
        if w <= 0.0 {
            *o = *s;
        } else if w < 1.0 {
            for k in 0..4 {
                o.0[k] = (w * f32::from(o.0[k]) + (1.0 - w) * f32::from(s.0[k])).round() as u8;
            }
        }
    }
    Ok(())
}

/// How far inside the area each pixel is, in steps to any of its eight
/// neighbours: 0 outside it. From the top left and then from the bottom right,
/// a pixel is at most a step further in than each neighbour already done, which
/// in this measure is exact. The picture's own edge is no edge of the area.
fn depths(area: &[bool], w: u32, h: u32) -> Vec<u16> {
    let (w, h) = (w as usize, h as usize);
    let mut depth: Vec<u16> = area.iter().map(|&inside| if inside { u16::MAX } else { 0 }).collect();
    let mut settle = |x: usize, y: usize, neighbours: [(isize, isize); 4]| {
        for (dx, dy) in neighbours {
            let (Some(nx), Some(ny)) = (x.checked_add_signed(dx), y.checked_add_signed(dy)) else { continue };
            if nx < w && ny < h {
                depth[y * w + x] = depth[y * w + x].min(depth[ny * w + nx].saturating_add(1));
            }
        }
    };
    for y in 0..h {
        for x in 0..w {
            settle(x, y, [(-1, -1), (0, -1), (1, -1), (-1, 0)]);
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            settle(x, y, [(1, 1), (0, 1), (-1, 1), (1, 0)]);
        }
    }
    depth
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn png(img: &RgbaImage) -> Vec<u8> {
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    fn plan(feather_px: u32) -> (RgbaImage, Preserve) {
        let init = RgbaImage::from_fn(12, 8, |x, y| Rgba([(x * 20) as u8, (y * 30) as u8, 5, 255]));
        let area = (0..8).flat_map(|y| (0..12).map(move |x| (2..10).contains(&x) && (1..7).contains(&y))).collect();
        (init.clone(), Preserve { init: png(&init).into(), width: 12, height: 8, area, feather_px, webp: false })
    }

    fn decode(bytes: &[u8]) -> RgbaImage {
        image::load_from_memory(bytes).unwrap().to_rgba8()
    }

    #[test]
    fn outside_the_area_is_the_init_exactly_and_inside_is_the_vendors() {
        let (init, p) = plan(0);
        let vendor = RgbaImage::from_pixel(12, 8, Rgba([9, 9, 9, 255]));
        let out = decode(&composite(&png(&vendor), &p).unwrap());
        for (x, y, px) in out.enumerate_pixels() {
            let inside = (2..10).contains(&x) && (1..7).contains(&y);
            assert_eq!(*px, if inside { Rgba([9, 9, 9, 255]) } else { *init.get_pixel(x, y) }, "{x},{y}");
        }
    }

    #[test]
    fn a_feather_ramps_from_the_init_at_the_edge_to_the_vendor_inside() {
        let (init, p) = plan(2);
        let vendor = RgbaImage::from_pixel(12, 8, Rgba([250, 250, 250, 255]));
        let out = decode(&composite(&png(&vendor), &p).unwrap());
        assert_eq!(out.get_pixel(0, 0), init.get_pixel(0, 0));
        let edge = out.get_pixel(2, 3).0[0];
        assert!(edge > init.get_pixel(2, 3).0[0] && edge < 250, "half way at the edge: {edge}");
        assert_eq!(out.get_pixel(5, 3).0, [250, 250, 250, 255], "2 px in it is all vendor");
    }

    /// Whatever shape the area has, a pixel in it is blended by its distance
    /// from the nearest one outside, the longer of across and down; an area
    /// without an outside is all the vendor's.
    #[test]
    fn a_feather_follows_an_area_of_any_shape() {
        let (w, h, feather_px) = (40u32, 30u32, 5u32);
        // A ring with a notch, a lone pixel, and one that touches the picture's edge.
        let inside = |x: u32, y: u32| {
            let r = f64::from((x as i32 - 14).pow(2) + (y as i32 - 14).pow(2)).sqrt();
            ((4.0..13.0).contains(&r) && !(x > 14 && y == 14)) || (x, y) == (35, 3) || (x > 30 && y > 20)
        };
        for whole in [false, true] {
            let area: Vec<bool> = (0..h).flat_map(|y| (0..w).map(move |x| whole || inside(x, y))).collect();
            let init = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 255]));
            let p = Preserve { init: png(&init).into(), width: w, height: h, area: area.clone(), feather_px, webp: false };
            let out = decode(&composite(&png(&RgbaImage::from_pixel(w, h, Rgba([200, 200, 200, 255]))), &p).unwrap());
            for (x, y, px) in out.enumerate_pixels() {
                let outside = (0..h).flat_map(|oy| (0..w).map(move |ox| (ox, oy))).filter(|(ox, oy)| !area[(oy * w + ox) as usize]);
                let nearest = outside.map(|(ox, oy)| ox.abs_diff(x).max(oy.abs_diff(y))).min().unwrap_or(u32::MAX);
                let want = (200.0 * (nearest as f32 / feather_px as f32).min(1.0)).round() as u8;
                assert_eq!(px.0, [want, want, want, 255], "{x},{y}, {nearest} from the outside");
            }
        }
    }

    #[test]
    fn a_vendor_image_of_another_size_is_scaled_to_the_init_first() {
        let (init, p) = plan(0);
        let out = decode(&composite(&png(&RgbaImage::from_pixel(24, 16, Rgba([1, 2, 3, 255]))), &p).unwrap());
        assert_eq!(out.dimensions(), (12, 8));
        assert_eq!((out.get_pixel(0, 0), out.get_pixel(5, 3).0), (init.get_pixel(0, 0), [1, 2, 3, 255]));
    }
}
