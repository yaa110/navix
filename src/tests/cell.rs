use crate::term::{
    Cell, color_is_default, color_is_palette, color_palette_index, encode_palette, encode_rgb,
};

#[test]
fn cell_size_is_reasonable() {
    let s = std::mem::size_of::<Cell>();
    assert!(s <= 48, "Cell is {s} bytes — too large");
}

#[test]
fn color_encoding_roundtrip() {
    assert!(color_is_default(0));
    assert!(!color_is_palette(0));

    for i in 0u8..16 {
        let c = encode_palette(i);
        assert!(!color_is_default(c));
        assert!(color_is_palette(c));
        assert_eq!(color_palette_index(c), i);
    }

    let r = encode_rgb(128, 64, 32);
    assert!(!color_is_default(r));
    assert!(!color_is_palette(r));
}
