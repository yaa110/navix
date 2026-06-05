use crate::term::ScrollbackBuffer;

#[test]
fn test_dirty_bits_packed() {
    let buf = ScrollbackBuffer::new(80, 130);
    assert_eq!(buf.dirty_rows_len(), 3);
    assert_eq!(buf.flush_dirty_row(0), 0);

    buf.mark_row_dirty(0);
    buf.mark_row_dirty(63);
    buf.mark_row_dirty(64);

    assert_eq!(buf.flush_dirty_row(0), 1u64 | (1u64 << 63));
    assert_eq!(buf.flush_dirty_row(1), 1u64);
    assert_eq!(buf.flush_dirty_row(0), 0);
}
