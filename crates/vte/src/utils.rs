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

pub fn find_non_utf8(data: &[u8], start: usize) -> usize {
    let len = data.len();
    let mut i = start;
    while i < len {
        let b = data[i];
        if (0x20..=0x7e).contains(&b) {
            i += 1;
            continue;
        }
        if (0xc2..=0xf4).contains(&b) {
            let seq_len = if b < 0xe0 {
                2
            } else if b < 0xf0 {
                3
            } else {
                4
            };
            if i + seq_len > len {
                break;
            }
            let mut valid = true;
            let j_end = i + seq_len;
            let mut j = i + 1;
            while j < j_end {
                if (data[j] & 0xc0) != 0x80 {
                    valid = false;
                    break;
                }
                j += 1;
            }
            if valid {
                i = j_end;
                continue;
            }
        }
        break;
    }
    i
}
