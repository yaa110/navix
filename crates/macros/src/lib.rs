//! Procedural macros for the Navix terminal emulator.
//!
//! This crate provides macros for automating repetitive tasks and ensuring
//! compile-time safety for memory layouts, particularly for GPU-related structures.

mod std140;

use proc_macro::TokenStream;

/// Derives the `Std140` trait and enforces GLSL std140 layout requirements.
///
/// This macro performs a compile-time check to ensure that the total size of the
/// struct is a multiple of 16 bytes, which is a common requirement for uniform
/// blocks in GLSL.
#[proc_macro_derive(Std140)]
pub fn std140_derive(input: TokenStream) -> TokenStream {
    std140::derive(input)
}

#[cfg(test)]
mod tests {
    mod std140;
}
