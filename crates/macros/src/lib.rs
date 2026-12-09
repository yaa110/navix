//! Procedural macros for the Zepix terminal emulator.
//!
//! This crate provides macros for automating repetitive tasks and ensuring
//! compile-time safety for memory layouts, particularly for GPU-related structures.

mod config_meta;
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

/// Derives `ConfigMeta` and reads `#[config(...)]` field attributes.
///
/// Leaf `display_name` falls back to Title Case of the field name.
/// Non-primitive field types flatten via their own `ConfigMeta::fields()`
/// with the field name as path prefix. Runtime types live in `zepix-schema`.
#[proc_macro_derive(ConfigMeta, attributes(config))]
pub fn config_meta_derive(input: TokenStream) -> TokenStream {
    config_meta::derive(input)
}

#[cfg(test)]
mod tests {
    mod std140;
}
