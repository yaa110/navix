# Navix Macros

Procedural macros for the Navix terminal emulator.

## Features

- **Std140**: A derive macro that ensures a struct's size is a multiple of 16 bytes, satisfying the `std140` layout requirements common in GLSL uniform blocks.

## Getting Started

```rust
use navix_macros::Std140;

#[derive(Std140)]
struct MyUniform {
    color: [f32; 4], // 16 bytes
}
```
