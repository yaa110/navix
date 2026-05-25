use proc_macro::TokenStream;
use quote::quote;
use syn::{DeriveInput, parse_macro_input};

pub fn derive(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let name = input.ident;

    let expanded = quote! {
        const _: () = assert!(
            std::mem::size_of::<#name>() % 16 == 0,
            concat!("Type `", stringify!(#name), "` must be a multiple of 16 bytes for std140.")
        );
    };
    TokenStream::from(expanded)
}
