pub fn find_non_printable(data: &[u8], start: usize) -> usize {
    let slice = &data[start..];
    let len = slice.len();
    let mut i = 0;

    while i + 16 <= len {
        let chunk = &slice[i..i + 16];
        let j = chunk.iter().position(|&b| !(0x20..=0x7e).contains(&b));
        if let Some(j) = j {
            return start + i + j;
        }
        i += 16;
    }

    while i < len {
        let b = slice[i];
        if !(0x20..=0x7e).contains(&b) {
            return start + i;
        }
        i += 1;
    }

    start + len
}
