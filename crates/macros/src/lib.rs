use proc_macro::TokenStream;

mod std140;

#[proc_macro_derive(Std140)]
pub fn std140_derive(input: TokenStream) -> TokenStream {
    std140::derive(input)
}
