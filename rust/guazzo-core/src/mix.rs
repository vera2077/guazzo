//! Linear mix of two RGB colours.

pub type Rgb = [u8; 3];

/// `t` is clamped to 0..1 and each channel is rounded independently.
pub fn mix_colour(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let k = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 {
        ((x as f64 + (y as f64 - x as f64) * k).round()).clamp(0.0, 255.0) as u8
    };
    [mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2])]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ends_are_exact_and_middle_is_half() {
        assert_eq!(mix_colour([0, 10, 255], [255, 20, 0], 0.0), [0, 10, 255]);
        assert_eq!(mix_colour([0, 10, 255], [255, 20, 0], 1.0), [255, 20, 0]);
        assert_eq!(mix_colour([0, 10, 254], [255, 20, 0], 0.5), [128, 15, 127]);
    }

    #[test]
    fn t_is_clamped() {
        assert_eq!(mix_colour([1, 2, 3], [4, 5, 6], -1.0), [1, 2, 3]);
        assert_eq!(mix_colour([1, 2, 3], [4, 5, 6], 2.0), [4, 5, 6]);
    }
}
