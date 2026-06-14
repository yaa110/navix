# Zepix Terminal

A high-performance, GPU-accelerated, modern terminal emulator in Rust.

## Extracted Reusable Design Patterns

All foundational lock-free patterns have been unified and extracted under `src/patterns/`:

- **`DirtySet` (`src/patterns/dirty_set.rs`)**: High-performance, atomic, zero-allocation bitset for dirty row tracking.
- **`SeqLock` (`src/patterns/seqlock.rs`)**: Lock-free, non-blocking single-writer multi-reader synchronization.
- **`RingBuffer` (`src/patterns/ring_buffer.rs`)**: Fixed-capacity, generic, pre-allocated, circular queue.
