//! A common optical backdrop for every dock, independent of capture, layout and monitor coordinates.
//! The existing glass shader still does all the bending, highlights, cursor lens and drop animation.

use std::sync::OnceLock;

use crate::ui::theme;

// Six levels of the blur pyramid fit even at maximum frost. Identical columns keep the light
// profile the same for a very short dock and a wide one, at any horizontal offset.
pub const SIZE: (u32, u32) = (128, 96);
pub const LUMINANCE: f32 = 0.22;

pub fn backdrop() -> &'static [u8] {
    static PIXELS: OnceLock<Vec<u8>> = OnceLock::new();
    PIXELS.get_or_init(|| {
        let (width, height) = SIZE;
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for row in 0..height {
            // A soft light above, a darker core and a narrow reflection below. This variation
            // gives the lens and refracted rim something to distort even with an empty desktop.
            let v = (row as f32 + 0.5) / height as f32;
            let band = |center: f32, spread: f32| (-0.5 * ((v - center) / spread).powi(2)).exp();
            let light = 35.0 + 28.0 * band(0.11, 0.19) + 17.0 * band(0.84, 0.077) + 8.0 * (1.0 - v);
            let gray = light.round() as u8;
            for _ in 0..width {
                pixels.extend_from_slice(&[gray + 8, gray + 3, gray, 255]);
            }
        }
        pixels
    })
}

/// Use one representative hue rather than sweeping from the first swatch to the last.
/// This also keeps the two ends facing each other at the monitor seam the same color.
pub fn tint(name: &str) -> Option<[[f32; 3]; 3]> {
    let [left, middle, right] = theme::tint_palette(name)?;
    let color = std::array::from_fn(|i| (left[i] + 2.0 * middle[i] + right[i]) * 0.25);
    Some([color; 3])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backdrop_is_shared_opaque_and_has_vertical_detail_for_refraction() {
        let data = backdrop();
        assert!(std::ptr::eq(data, backdrop()));
        assert_eq!(data.len(), (SIZE.0 * SIZE.1 * 4) as usize);
        let rows: Vec<_> = data.chunks_exact(SIZE.0 as usize * 4).collect();
        for row in &rows {
            assert!(row.chunks_exact(4).all(|px| px == &row[..4] && px[3] == 255));
        }
        assert!(rows[10][0] > rows[48][0] + 20);
        assert!(rows[80][0] > rows[48][0] + 10);
    }

    #[test]
    fn ends_and_center_share_the_same_tint() {
        assert_eq!(tint("clear"), None);
        for name in ["ocean", "azure", "violet", "mint", "rose", "smoke", "amber"] {
            let [left, mid, right] = tint(name).unwrap();
            assert_eq!(left, mid);
            assert_eq!(left, right);
        }
        assert_ne!(tint("ocean"), tint("rose"));
    }
}
