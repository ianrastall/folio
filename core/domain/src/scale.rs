//! Resizing page images. Scanned and comic pages are often several times
//! the size they are shown at; fast_image_resize's SIMD convolution resizes
//! a 20-megapixel page in tens of milliseconds where the image crate's
//! resize took over half a second.

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{PixelType, ResizeAlg, ResizeOptions, Resizer};

pub use fast_image_resize::FilterType;

use crate::{Error, ErrorKind, Result};

/// Resizes RGBA pixels of `width` × `height` to `to_width` × `to_height`.
/// `opaque` says every alpha is 255, so colours need not be weighted by it.
pub fn resize_rgba(
    rgba: &[u8],
    (width, height): (u32, u32),
    (to_width, to_height): (u32, u32),
    filter: FilterType,
    opaque: bool,
) -> Result<Vec<u8>> {
    if (width, height) == (to_width, to_height) {
        return Ok(rgba.to_vec());
    }
    crop_rgba(rgba, (width, height), (to_width, to_height), filter, opaque, (0.0, 0.0, width.into(), height.into()))
}

pub(crate) fn crop_rgba(
    rgba: &[u8],
    (width, height): (u32, u32),
    (to_width, to_height): (u32, u32),
    filter: FilterType,
    opaque: bool,
    (left, top, crop_width, crop_height): (f64, f64, f64, f64),
) -> Result<Vec<u8>> {
    let failed =
        |e: &dyn std::fmt::Display| Error::new(ErrorKind::Internal, format!("A page could not be resized: {e}."));
    let source = ImageRef::new(width, height, rgba, PixelType::U8x4).map_err(|e| failed(&e))?;
    let mut target = Image::new(to_width, to_height, PixelType::U8x4);
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(filter)).use_alpha(!opaque).crop(
        left,
        top,
        crop_width,
        crop_height,
    );
    Resizer::new().resize(&source, &mut target, &options).map_err(|e| failed(&e))?;
    Ok(target.into_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flat_colour_stays_the_same_at_any_size() {
        let pixel = [200u8, 100, 50, 255];
        let source = pixel.repeat(40 * 30);
        for (size, opaque) in [((17, 13), true), ((90, 70), true), ((20, 15), false)] {
            let out = resize_rgba(&source, (40, 30), size, FilterType::CatmullRom, opaque).unwrap();
            assert_eq!(out.len(), (size.0 * size.1 * 4) as usize);
            assert!(out.as_chunks::<4>().0.iter().all(|p| *p == pixel), "{size:?}");
        }
    }

    #[test]
    fn transparent_pixels_do_not_darken_their_neighbours() {
        // Half opaque red, half fully transparent black: the red must stay red.
        let mut source = Vec::new();
        for x in 0..8 {
            source.extend_from_slice(if x < 4 { &[255, 0, 0, 255] } else { &[0, 0, 0, 0] });
        }
        let out = resize_rgba(&source, (8, 1), (4, 1), FilterType::Bilinear, false).unwrap();
        let first = &out[..4];
        assert_eq!(first[..3], [255, 0, 0]);
    }
}
