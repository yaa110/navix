#[cfg(target_arch = "x86_64")]
use std::arch::is_x86_feature_detected;
/// Returns the index of the first byte in `data[start..]` that is NOT printable
/// ASCII (`0x20..=0x7e`), using unrolled hardware SIMD (ARM64 NEON /
/// x86_64 AVX2 with SSE2 fallback) and a portable 64-bit SWAR fallback.
#[inline]
pub fn find_non_printable(data: &[u8], start: usize) -> usize {
    let slice = &data[start..];
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is mandatory on all AArch64 targets.
        start + unsafe { find_non_printable_neon(slice) }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 availability verified at runtime above.
            start + unsafe { find_non_printable_avx2(slice) }
        } else {
            // SAFETY: SSE2 is mandatory on all x86_64 targets.
            start + unsafe { find_non_printable_sse2(slice) }
        }
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        start + find_non_printable_swar(slice)
    }
}

/// Returns the index of the first C0 control (`< 0x20`) or DEL (`0x7f`) byte
/// in `data[start..]`, accelerated with SIMD for bulk UTF-8 scanning.
#[inline]
pub fn find_control_or_del(data: &[u8], start: usize) -> usize {
    let slice = &data[start..];
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is mandatory on all AArch64 targets.
        start + unsafe { find_control_or_del_neon(slice) }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 availability verified at runtime above.
            start + unsafe { find_control_or_del_avx2(slice) }
        } else {
            // SAFETY: SSE2 is mandatory on all x86_64 targets.
            start + unsafe { find_control_or_del_sse2(slice) }
        }
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        start + find_control_or_del_scalar(slice)
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn find_non_printable_neon(slice: &[u8]) -> usize {
    use core::arch::aarch64::*;

    let len = slice.len();
    let ptr = slice.as_ptr();
    let mut i = 0usize;

    let v20 = vdupq_n_u8(0x20);
    let v5f = vdupq_n_u8(0x5f); // 0x7e - 0x20 + 1

    // 4x unrolled 64-byte SIMD loop: checks 64 bytes with a single horizontal min.
    while i + 64 <= len {
        let m0 = vcltq_u8(vsubq_u8(unsafe { vld1q_u8(ptr.add(i)) }, v20), v5f);
        let m1 = vcltq_u8(vsubq_u8(unsafe { vld1q_u8(ptr.add(i + 16)) }, v20), v5f);
        let m2 = vcltq_u8(vsubq_u8(unsafe { vld1q_u8(ptr.add(i + 32)) }, v20), v5f);
        let m3 = vcltq_u8(vsubq_u8(unsafe { vld1q_u8(ptr.add(i + 48)) }, v20), v5f);
        let all = vandq_u8(vandq_u8(m0, m1), vandq_u8(m2, m3));
        if vminvq_u8(all) == 0xff {
            i += 64;
            continue;
        }
        break;
    }

    // 16-byte SIMD loop.
    while i + 16 <= len {
        let v = unsafe { vld1q_u8(ptr.add(i)) };
        let m = vcltq_u8(vsubq_u8(v, v20), v5f);
        if vminvq_u8(m) == 0xff {
            i += 16;
            continue;
        }
        // Locate exact lane in this 16-byte vector.
        let mut k = 0;
        while k < 16 {
            let b = unsafe { *ptr.add(i + k) };
            if b.wrapping_sub(0x20) >= 0x5f {
                return i + k;
            }
            k += 1;
        }
    }

    // Scalar tail.
    while i < len {
        let b = unsafe { *ptr.add(i) };
        if b.wrapping_sub(0x20) >= 0x5f {
            return i;
        }
        i += 1;
    }
    len
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn find_control_or_del_neon(slice: &[u8]) -> usize {
    use core::arch::aarch64::*;

    let len = slice.len();
    let ptr = slice.as_ptr();
    let mut i = 0usize;

    let v20 = vdupq_n_u8(0x20);
    let v7f = vdupq_n_u8(0x7f);

    while i + 64 <= len {
        let v0 = unsafe { vld1q_u8(ptr.add(i)) };
        let v1 = unsafe { vld1q_u8(ptr.add(i + 16)) };
        let v2 = unsafe { vld1q_u8(ptr.add(i + 32)) };
        let v3 = unsafe { vld1q_u8(ptr.add(i + 48)) };
        let b0 = vorrq_u8(vcltq_u8(v0, v20), vceqq_u8(v0, v7f));
        let b1 = vorrq_u8(vcltq_u8(v1, v20), vceqq_u8(v1, v7f));
        let b2 = vorrq_u8(vcltq_u8(v2, v20), vceqq_u8(v2, v7f));
        let b3 = vorrq_u8(vcltq_u8(v3, v20), vceqq_u8(v3, v7f));
        let any_bad = vorrq_u8(vorrq_u8(b0, b1), vorrq_u8(b2, b3));
        if vmaxvq_u8(any_bad) == 0 {
            i += 64;
            continue;
        }
        break;
    }

    while i + 16 <= len {
        let v = unsafe { vld1q_u8(ptr.add(i)) };
        let bad = vorrq_u8(vcltq_u8(v, v20), vceqq_u8(v, v7f));
        if vmaxvq_u8(bad) == 0 {
            i += 16;
            continue;
        }
        break;
    }

    while i < len {
        let b = unsafe { *ptr.add(i) };
        if b < 0x20 || b == 0x7f {
            return i;
        }
        i += 1;
    }
    len
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn find_non_printable_avx2(slice: &[u8]) -> usize {
    use core::arch::x86_64::*;

    let len = slice.len();
    let ptr = slice.as_ptr();
    let mut i = 0usize;

    // Unsigned [0x20, 0x7e]: subtract 0xa0 (-96i8) -> signed [-128, -34], i.e. < -33.
    let bias = _mm256_set1_epi8(-96i8);
    let limit = _mm256_set1_epi8(-33i8);

    // 4x unrolled 128-byte AVX2 loop.
    while i + 128 <= len {
        let m0 = _mm256_cmpgt_epi8(
            limit,
            _mm256_sub_epi8(
                unsafe { _mm256_loadu_si256(ptr.add(i) as *const __m256i) },
                bias,
            ),
        );
        let m1 = _mm256_cmpgt_epi8(
            limit,
            _mm256_sub_epi8(
                unsafe { _mm256_loadu_si256(ptr.add(i + 32) as *const __m256i) },
                bias,
            ),
        );
        let m2 = _mm256_cmpgt_epi8(
            limit,
            _mm256_sub_epi8(
                unsafe { _mm256_loadu_si256(ptr.add(i + 64) as *const __m256i) },
                bias,
            ),
        );
        let m3 = _mm256_cmpgt_epi8(
            limit,
            _mm256_sub_epi8(
                unsafe { _mm256_loadu_si256(ptr.add(i + 96) as *const __m256i) },
                bias,
            ),
        );
        let all = _mm256_and_si256(_mm256_and_si256(m0, m1), _mm256_and_si256(m2, m3));
        if _mm256_movemask_epi8(all) == -1i32 {
            i += 128;
            continue;
        }
        break;
    }

    while i + 32 <= len {
        let v = unsafe { _mm256_loadu_si256(ptr.add(i) as *const __m256i) };
        let m = _mm256_cmpgt_epi8(limit, _mm256_sub_epi8(v, bias));
        let mask = _mm256_movemask_epi8(m) as u32;
        if mask == u32::MAX {
            i += 32;
            continue;
        }
        return i + (!mask).trailing_zeros() as usize;
    }

    while i < len {
        let b = unsafe { *ptr.add(i) };
        if b.wrapping_sub(0x20) >= 0x5f {
            return i;
        }
        i += 1;
    }
    len
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn find_control_or_del_avx2(slice: &[u8]) -> usize {
    use core::arch::x86_64::*;

    let len = slice.len();
    let ptr = slice.as_ptr();
    let mut i = 0usize;

    let v80 = _mm256_set1_epi8(-128i8);
    let v20_biased = _mm256_set1_epi8(-96i8); // 0x20 ^ 0x80
    let v7f = _mm256_set1_epi8(0x7fi8);

    while i + 128 <= len {
        let v0 = unsafe { _mm256_loadu_si256(ptr.add(i) as *const __m256i) };
        let v1 = unsafe { _mm256_loadu_si256(ptr.add(i + 32) as *const __m256i) };
        let v2 = unsafe { _mm256_loadu_si256(ptr.add(i + 64) as *const __m256i) };
        let v3 = unsafe { _mm256_loadu_si256(ptr.add(i + 96) as *const __m256i) };
        let b0 = _mm256_or_si256(
            _mm256_cmpgt_epi8(v20_biased, _mm256_xor_si256(v0, v80)),
            _mm256_cmpeq_epi8(v0, v7f),
        );
        let b1 = _mm256_or_si256(
            _mm256_cmpgt_epi8(v20_biased, _mm256_xor_si256(v1, v80)),
            _mm256_cmpeq_epi8(v1, v7f),
        );
        let b2 = _mm256_or_si256(
            _mm256_cmpgt_epi8(v20_biased, _mm256_xor_si256(v2, v80)),
            _mm256_cmpeq_epi8(v2, v7f),
        );
        let b3 = _mm256_or_si256(
            _mm256_cmpgt_epi8(v20_biased, _mm256_xor_si256(v3, v80)),
            _mm256_cmpeq_epi8(v3, v7f),
        );
        let any = _mm256_or_si256(_mm256_or_si256(b0, b1), _mm256_or_si256(b2, b3));
        if _mm256_movemask_epi8(any) == 0 {
            i += 128;
            continue;
        }
        break;
    }

    while i + 32 <= len {
        let v = unsafe { _mm256_loadu_si256(ptr.add(i) as *const __m256i) };
        let is_ctrl = _mm256_cmpgt_epi8(v20_biased, _mm256_xor_si256(v, v80));
        let is_del = _mm256_cmpeq_epi8(v, v7f);
        let mask = _mm256_movemask_epi8(_mm256_or_si256(is_ctrl, is_del)) as u32;
        if mask == 0 {
            i += 32;
            continue;
        }
        return i + mask.trailing_zeros() as usize;
    }

    while i < len {
        let b = unsafe { *ptr.add(i) };
        if b < 0x20 || b == 0x7f {
            return i;
        }
        i += 1;
    }
    len
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn find_non_printable_sse2(slice: &[u8]) -> usize {
    use core::arch::x86_64::*;

    let len = slice.len();
    let ptr = slice.as_ptr();
    let mut i = 0usize;

    // Unsigned range [0x20, 0x7e]: subtract 0x20 -> [0x00, 0x5e], then XOR 0x80
    // (equivalently subtract 0xa0 = -96i8) so printable maps to signed [-128, -34],
    // i.e., signed < -33.
    let bias = _mm_set1_epi8(-96i8); // 0xa0
    let limit = _mm_set1_epi8(-33i8); // -128 + 0x5f

    while i + 64 <= len {
        let m0 = _mm_cmplt_epi8(
            _mm_sub_epi8(
                unsafe { _mm_loadu_si128(ptr.add(i) as *const __m128i) },
                bias,
            ),
            limit,
        );
        let m1 = _mm_cmplt_epi8(
            _mm_sub_epi8(
                unsafe { _mm_loadu_si128(ptr.add(i + 16) as *const __m128i) },
                bias,
            ),
            limit,
        );
        let m2 = _mm_cmplt_epi8(
            _mm_sub_epi8(
                unsafe { _mm_loadu_si128(ptr.add(i + 32) as *const __m128i) },
                bias,
            ),
            limit,
        );
        let m3 = _mm_cmplt_epi8(
            _mm_sub_epi8(
                unsafe { _mm_loadu_si128(ptr.add(i + 48) as *const __m128i) },
                bias,
            ),
            limit,
        );
        let all = _mm_and_si128(_mm_and_si128(m0, m1), _mm_and_si128(m2, m3));
        if _mm_movemask_epi8(all) == 0xffff {
            i += 64;
            continue;
        }
        break;
    }

    while i + 16 <= len {
        let v = unsafe { _mm_loadu_si128(ptr.add(i) as *const __m128i) };
        let m = _mm_cmplt_epi8(_mm_sub_epi8(v, bias), limit);
        let mask = _mm_movemask_epi8(m) as u32;
        if mask == 0xffff {
            i += 16;
            continue;
        }
        return i + (!mask & 0xffff).trailing_zeros() as usize;
    }

    while i < len {
        let b = unsafe { *ptr.add(i) };
        if b.wrapping_sub(0x20) >= 0x5f {
            return i;
        }
        i += 1;
    }
    len
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn find_control_or_del_sse2(slice: &[u8]) -> usize {
    use core::arch::x86_64::*;

    let len = slice.len();
    let ptr = slice.as_ptr();
    let mut i = 0usize;

    let v80 = _mm_set1_epi8(-128i8);
    let v20_biased = _mm_set1_epi8(-96i8); // 0x20 ^ 0x80
    let v7f = _mm_set1_epi8(0x7fi8);

    while i + 16 <= len {
        let v = unsafe { _mm_loadu_si128(ptr.add(i) as *const __m128i) };
        let is_ctrl = _mm_cmplt_epi8(_mm_xor_si128(v, v80), v20_biased);
        let is_del = _mm_cmpeq_epi8(v, v7f);
        let mask = _mm_movemask_epi8(_mm_or_si128(is_ctrl, is_del)) as u32;
        if mask == 0 {
            i += 16;
            continue;
        }
        return i + mask.trailing_zeros() as usize;
    }

    while i < len {
        let b = unsafe { *ptr.add(i) };
        if b < 0x20 || b == 0x7f {
            return i;
        }
        i += 1;
    }
    len
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
#[inline]
fn find_non_printable_swar(slice: &[u8]) -> usize {
    const LO: u64 = 0x2020_2020_2020_2020;
    const HI: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    const MSB: u64 = 0x8080_8080_8080_8080;

    let len = slice.len();
    let mut i = 0;
    while i + 8 <= len {
        let word = u64::from_ne_bytes(slice[i..i + 8].try_into().unwrap());
        let has_hi = word & MSB;
        let has_lt_20 = word.wrapping_sub(LO) & !word & MSB;
        let has_7f = (word ^ HI).wrapping_sub(0x0101_0101_0101_0101) & !(word ^ HI) & MSB;
        if (has_hi | has_lt_20 | has_7f) == 0 {
            i += 8;
            continue;
        }
        break;
    }
    while i < len {
        if slice[i].wrapping_sub(0x20) >= 0x5f {
            return i;
        }
        i += 1;
    }
    len
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
#[inline]
fn find_control_or_del_scalar(slice: &[u8]) -> usize {
    for (i, &b) in slice.iter().enumerate() {
        if b < 0x20 || b == 0x7f {
            return i;
        }
    }
    slice.len()
}
