# VTE Parser Hot Path

Implementation: `crates/vte/src/utils.rs`, `crates/vte/src/parser/context.rs`, `crates/vte/src/transitions.rs`

## Overview

`navix-vte` is a `#![no_std]` zero-copy VT100/VT220/ECMA-48 parser. Incoming PTY byte slices are scanned in bulk while in the `Ground` state, bypassing the per-byte transition table for printable ASCII, common C0 controls, UTF-8 text runs, and complete CSI sequences.

## Ground-State Fast Paths

1. **SIMD printable ASCII scanning (`find_non_printable`)**:
   - Scans for the first byte outside `0x20..=0x7e`.
   - **ARM64 (NEON)**: 64-byte unrolled loop (4 × 16-byte `vld1q_u8` loads), range-checks via unsigned subtraction `vsubq_u8(v, 0x20)` + `vcltq_u8(..., 0x5f)`, combines all 4 lanes with `vandq_u8`, and performs a single `vminvq_u8` check per 64 bytes before narrowing to the exact lane on mismatch.
   - **x86_64 (AVX2 with SSE2 fallback)**: Runtime-dispatched AVX2 (128-byte unrolled) with automatic SSE2 (64-byte unrolled) fallback using signed-bias range comparison and movemask extraction.
   - **Other targets**: 64-bit SWAR word scan, followed by a scalar tail.
   - Contiguous ASCII slices are dispatched in one call via `Handler::print_ascii_bulk(&[u8])`.

2. **Inline C0 control dispatch & LF coalescing**:
   - In `Ground`, consecutive `0x0a` (LF) bytes are coalesced and dispatched via `Handler::execute_newlines(count)` so scrollback and scroll regions advance in one O(1) rotation; `0x0d` (CR), `0x08` (BS), and `0x09` (HT) dispatch directly to `Handler::execute(byte)` without touching the transition table.

3. **Inline CSI parser (`try_fast_csi`)**:
   - When `0x1b 0x5b` (`ESC [`) appears in `Ground`, `try_fast_csi` parses private prefixes (`?`, `>`, `=`), decimal parameters (`;`), colon subparameters (`:`), and final bytes (`0x40..=0x7e`) directly in registers with a stack `[u16; 16]` buffer.
   - Sequences that are truncated across PTY chunks, contain intermediate bytes (`0x20..=0x2f`), or exceed 16 parameters fall back transparently to the full state machine.

4. **SIMD UTF-8 run scanning (`find_control_or_del`)**:
   - When a lead byte `>= 0x80` is encountered in `Ground`, `find_control_or_del` locates the end of the UTF-8 + printable run (stopping at `< 0x20` or `0x7f`) using NEON/AVX2/SSE2/SWAR loops, validates with `core::str::from_utf8`, and dispatches the validated `&str` in one call via `Handler::print_bulk(&str)`.

## Transition Table Fallback

Non-fast-path bytes use `TRANSITIONS[state][byte]`, a packed `u16` lookup table encoding `(next_state, action)` in a single array index with no bounds-check chaining.
