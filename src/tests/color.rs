use std::str::FromStr;

use crate::utils::color::Color;

#[test]
fn test_color_new() {
    // Test pure red in sRGB
    let c = Color::new(255, 0, 0, 1.0);
    assert_eq!(c.red, 1.0);
    assert_eq!(c.green, 0.0);
    assert_eq!(c.blue, 0.0);
    assert_eq!(c.alpha, 1.0);
}

#[test]
fn test_color_from_hex() {
    // White
    let c = Color::from_str("#FFFFFF").unwrap();
    assert_eq!(c.red, 1.0);
    assert_eq!(c.green, 1.0);
    assert_eq!(c.blue, 1.0);

    // Black
    let c = Color::from_str("000000").unwrap();
    assert_eq!(c.red, 0.0);
    assert_eq!(c.green, 0.0);
    assert_eq!(c.blue, 0.0);

    // Invalid
    assert!(Color::from_str("#FFF").is_err());
    assert!(Color::from_str("GGGGGG").is_err());
}

#[test]
fn test_color_conversion() {
    let c = Color::new(255, 128, 0, 0.5);
    let arr: [f32; 4] = c.into();
    assert_eq!(arr[0], 1.0);
    assert!(arr[1] > 0.0 && arr[1] < 1.0); // 128/255 -> gamma corrected
    assert_eq!(arr[2], 0.0);
    assert_eq!(arr[3], 0.5);
}
