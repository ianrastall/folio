//! Inspection data and region rendering shared by Browse's format adapters.

use crate::book::TextRect;
use crate::{Error, ErrorKind, Result, pdf, scale};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    pub label: String,
    pub value: String,
}

impl Fact {
    pub(crate) fn new(label: &str, value: impl ToString) -> Self {
        Self { label: label.into(), value: value.to_string() }
    }
}

#[derive(Debug, Default)]
pub struct Inspection {
    pub facts: Vec<Fact>,
    /// Source pixels per displayed page, extrapolating from a scan's image bounds.
    pub native_size: Option<(f32, f32)>,
    pub center: Option<(f32, f32)>,
}

pub(crate) fn center(rects: impl IntoIterator<Item = TextRect>) -> Option<(f32, f32)> {
    let mut bounds: Option<TextRect> = None;
    for rect in rects {
        let rect = TextRect {
            left: rect.left.clamp(0.0, 1.0),
            top: rect.top.clamp(0.0, 1.0),
            right: rect.right.clamp(0.0, 1.0),
            bottom: rect.bottom.clamp(0.0, 1.0),
        };
        if rect.left < rect.right && rect.top < rect.bottom {
            bounds = Some(bounds.map_or(rect, |b| TextRect {
                left: b.left.min(rect.left),
                top: b.top.min(rect.top),
                right: b.right.max(rect.right),
                bottom: b.bottom.max(rect.bottom),
            }));
        }
    }
    bounds.map(|b| ((b.left + b.right) / 2.0, (b.top + b.bottom) / 2.0))
}

#[derive(Debug, Clone, Copy)]
pub struct Region {
    pub bounds: TextRect,
    pub width: u32,
    pub height: u32,
}

impl Region {
    pub(crate) fn check(self) -> Result<()> {
        let b = self.bounds;
        let (w, h) = self.full_size();
        if !(0.0 <= b.left && b.left < b.right && b.right <= 1.0 && 0.0 <= b.top && b.top < b.bottom && b.bottom <= 1.0)
            || self.width == 0
            || self.height == 0
            || self.width > pdf::MAX_SIDE
            || self.height > pdf::MAX_SIDE
            || u64::from(self.width) * u64::from(self.height) > pdf::MAX_PIXELS
            || !w.is_finite()
            || !h.is_finite()
            || w > 1_000_000.0
            || h > 1_000_000.0
        {
            return Err(Error::new(ErrorKind::InvalidArgument, "The page region or output size is out of range."));
        }
        Ok(())
    }

    pub(crate) fn full_size(self) -> (f64, f64) {
        let b = self.bounds;
        (f64::from(self.width) / f64::from(b.right - b.left), f64::from(self.height) / f64::from(b.bottom - b.top))
    }

    /// Crop either RGBA or opaque BGRA. The resizer treats the first three
    /// channels identically and preserves alpha weighting for RGBA.
    pub(crate) fn crop(self, pixels: &[u8], size: (u32, u32), opaque: bool) -> Result<Vec<u8>> {
        let b = self.bounds;
        let (w, h) = (f64::from(size.0), f64::from(size.1));
        let (left, top) = (f64::from(b.left) * w, f64::from(b.top) * h);
        let crop = (left, top, f64::from(b.right) * w - left, f64::from(b.bottom) * h - top);
        let filter =
            if f64::from(self.width) < crop.2 { scale::FilterType::Bilinear } else { scale::FilterType::CatmullRom };
        scale::crop_rgba(pixels, size, (self.width, self.height), filter, opaque, crop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crops_at_source_pixel_size_without_changing_colours() {
        let rgba: Vec<u8> = (0..16).flat_map(|value| [value, 0, 0, 255]).collect();
        let region =
            Region { bounds: TextRect { left: 0.25, top: 0.5, right: 0.75, bottom: 1.0 }, width: 2, height: 2 };
        region.check().unwrap();
        let crop = region.crop(&rgba, (4, 4), true).unwrap();
        assert_eq!(crop, [9, 10, 13, 14].into_iter().flat_map(|value| [value, 0, 0, 255]).collect::<Vec<u8>>());
    }

    #[test]
    fn rejects_invalid_bounds_and_extreme_scale() {
        let region =
            Region { bounds: TextRect { left: 0.0, top: 0.0, right: 0.00001, bottom: 1.0 }, width: 600, height: 600 };
        assert_eq!(region.check().unwrap_err().kind, ErrorKind::InvalidArgument);
        let bounds = TextRect { right: f32::NAN, ..region.bounds };
        assert_eq!(Region { bounds, ..region }.check().unwrap_err().kind, ErrorKind::InvalidArgument);
    }
}
