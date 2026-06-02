use zepix_macros::Std140;

#[derive(Std140)]
struct Valid {
    _a: [f32; 4],
}

#[test]
fn test_std140_valid() {
    let _v = Valid { _a: [0.0; 4] };
}

#[derive(Std140)]
struct Mixed {
    _a: [f32; 2], // 8
    _b: u64,      // 8
}

#[test]
fn test_std140_mixed() {
    let _v = Mixed {
        _a: [0.0; 2],
        _b: 0,
    };
}
