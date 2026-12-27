use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{Data, DeriveInput, Lit, Meta};

pub fn derive(input: TokenStream) -> TokenStream {
    let ast: DeriveInput = match syn::parse(input) {
        Ok(v) => v,
        Err(e) => return e.to_compile_error().into(),
    };
    let name = ast.ident.clone();

    if let Data::Enum(e) = ast.data {
        return derive_enum(&name, &ast.attrs, &e);
    }

    let fields = match ast.data {
        Data::Struct(s) => s.fields,
        _ => {
            return syn::Error::new_spanned(
                name,
                "ConfigMeta only supports structs and fieldless enums",
            )
            .to_compile_error()
            .into();
        },
    };

    let mut push_stmts = Vec::new();

    for field in fields.iter() {
        let Some(ident) = field.ident.clone() else {
            continue;
        };
        let field_str = ident.to_string();

        let mut display_name: Option<String> = None;
        let mut description: Option<String> = None;
        let mut skip = false;
        let mut secret = false;
        let mut placeholder: Option<String> = None;
        let mut min_lit: Option<String> = None;
        let mut max_lit: Option<String> = None;
        let mut explicit_kind: Option<String> = None;

        for attr in field.attrs.iter().filter(|a| a.path().is_ident("config")) {
            let Ok(list) = attr.parse_args_with(
                syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated,
            ) else {
                continue;
            };
            for meta in list {
                match meta {
                    Meta::Path(p) if p.is_ident("skip") => skip = true,
                    Meta::Path(p) if p.is_ident("secret") => secret = true,
                    Meta::NameValue(nv) => {
                        let key = nv
                            .path
                            .get_ident()
                            .map(|i| i.to_string())
                            .unwrap_or_default();
                        let val = match &nv.value {
                            syn::Expr::Lit(l) => match &l.lit {
                                Lit::Str(s) => s.value(),
                                Lit::Bool(b) => b.value.to_string(),
                                Lit::Float(f) => f.to_string(),
                                Lit::Int(i) => i.to_string(),
                                _ => String::new(),
                            },
                            _ => String::new(),
                        };
                        match key.as_str() {
                            "display_name" => display_name = Some(val),
                            "description" => description = Some(val),
                            "placeholder" => placeholder = Some(val),
                            "min" => min_lit = Some(val),
                            "max" => max_lit = Some(val),
                            "kind" => explicit_kind = Some(val),
                            _ => {},
                        }
                    },
                    _ => {},
                }
            }
        }

        if skip {
            continue;
        }

        let ty = &field.ty;
        let ty_name = quote!(#ty).to_string().replace(' ', "");
        let display = display_name.unwrap_or_else(|| title_case(&field_str));
        let desc = description.unwrap_or_default();
        let placeholder_str = placeholder.unwrap_or_default();

        // Nested structs flatten via their own `ConfigMeta::fields()`.
        // `Option<Nested>` unwraps to `Nested` so `terminal.shell.command`
        // style paths work even when the option is `None` (TUI shows defaults).
        let nested_inner = nested_inner_ty(ty, &ty_name);
        if explicit_kind.is_none()
            && let Some(inner) = nested_inner
        {
            push_stmts.push(quote! {
                for mut f in <#inner as ::navix_schema::ConfigMeta>::fields() {
                    f.path = ::navix_schema::__private::join_path(#field_str, f.path);
                    out.push(f);
                }
            });
            continue;
        }

        let kind = kind_tokens(
            &ty_name,
            min_lit,
            max_lit,
            &placeholder_str,
            secret,
            explicit_kind,
        );
        push_stmts.push(quote! {
            out.push(::navix_schema::FieldMeta {
                path: #field_str,
                display_name: #display,
                description: #desc,
                kind: #kind,
            });
        });
    }

    let expanded = quote! {
        impl ::navix_schema::ConfigMeta for #name {
            fn fields() -> Vec<::navix_schema::FieldMeta> {
                let mut out = Vec::new();
                #(#push_stmts)*
                out
            }
        }
    };
    expanded.into()
}

fn title_case(s: &str) -> String {
    s.split('_')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn nested_inner_ty(ty: &syn::Type, ty_name: &str) -> Option<syn::Type> {
    const NESTED: &[&str] = &[
        "Terminal",
        "Window",
        "Tab",
        "QuickTerminal",
        "Pane",
        "Cursor",
        "FontFamily",
        "Shell",
        "ColorTheme",
        "ThemeSpec",
        "Palettes",
        "Palette",
        "Surface",
        "TextColor",
    ];
    // Direct `Nested` type.
    let base = ty_name
        .trim_start_matches('&')
        .split('<')
        .next()
        .unwrap_or(ty_name)
        .split("::")
        .last()
        .unwrap_or(ty_name);
    if NESTED.contains(&base) {
        return Some(ty.clone());
    }
    // `Option<Nested>` → unwrap to `Nested` for flattening.
    if let syn::Type::Path(p) = ty
        && let Some(seg) = p.path.segments.last()
        && seg.ident == "Option"
        && let syn::PathArguments::AngleBracketed(args) = &seg.arguments
        && let Some(syn::GenericArgument::Type(inner)) = args.args.first()
    {
        let inner_name = quote!(#inner).to_string().replace(' ', "");
        let inner_base = inner_name.split("::").last().unwrap_or(&inner_name);
        if NESTED.contains(&inner_base) {
            return Some(inner.clone());
        }
    }
    None
}

#[allow(dead_code)]
fn is_nested_ty(_ty: &str) -> bool {
    false
}

fn kind_tokens(
    ty: &str,
    min_lit: Option<String>,
    max_lit: Option<String>,
    placeholder: &str,
    secret: bool,
    explicit: Option<String>,
) -> proc_macro2::TokenStream {
    if let Some(k) = explicit {
        let ident = format_ident!("{}", k);
        return quote!(::navix_schema::FieldKind::#ident);
    }
    let base: String = ty
        .trim_start_matches('&')
        .split('<')
        .next()
        .unwrap_or(ty)
        .split("::")
        .last()
        .unwrap_or(ty)
        .to_string();
    match base.as_str() {
        "bool" => quote!(::navix_schema::FieldKind::Bool),
        "Theme" | "Keymap" => {
            quote!(::navix_schema::FieldKind::Str { placeholder: #placeholder, secret: #secret })
        },
        "f32" | "f64" => {
            let min = opt_f64(min_lit);
            let max = opt_f64(max_lit);
            quote!(::navix_schema::FieldKind::Float { min: #min, max: #max })
        },
        "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "i8" | "i16" | "i32" | "i64" | "i128"
        | "isize" => {
            let min = opt_i128(min_lit);
            let max = opt_i128(max_lit);
            quote!(::navix_schema::FieldKind::Int { min: #min, max: #max })
        },
        "String" | "str" => {
            quote!(::navix_schema::FieldKind::Str { placeholder: #placeholder, secret: #secret })
        },
        "Duration" => quote!(::navix_schema::FieldKind::Duration),
        "Color" | "Tint" => quote!(::navix_schema::FieldKind::Color),
        "KeyBinding" => quote!(::navix_schema::FieldKind::KeyBinding),
        _ if ty.contains("HashMap") => quote!(::navix_schema::FieldKind::StringMap),
        _ if ty.starts_with("Vec<") || ty.starts_with("Vec <") => {
            quote!(::navix_schema::FieldKind::StringList)
        },
        _ if ty.starts_with("Option<") || ty.starts_with("Option <") => {
            quote!(::navix_schema::FieldKind::Str { placeholder: #placeholder, secret: #secret })
        },
        _ => {
            quote!(::navix_schema::FieldKind::Enum { type_name: #base })
        },
    }
}

/// Derives [`EnumMeta`](::navix_schema::EnumMeta) for fieldless enums.
///
/// Only unit variants become options (tuple/struct variants like
/// `Tint::Color(Color)` are skipped). A `#[serde(rename_all = "lowercase")]`
/// attribute lowercases the names so they match YAML values.
fn derive_enum(name: &syn::Ident, attrs: &[syn::Attribute], data: &syn::DataEnum) -> TokenStream {
    let lowercase = attrs.iter().any(|a| {
        if !a.path().is_ident("serde") {
            return false;
        }
        let Ok(list) = a
            .parse_args_with(syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated)
        else {
            return false;
        };
        list.iter().any(|m| match m {
            Meta::NameValue(nv) if nv.path.is_ident("rename_all") => match &nv.value {
                syn::Expr::Lit(l) => matches!(&l.lit, Lit::Str(s) if s.value() == "lowercase"),
                _ => false,
            },
            _ => false,
        })
    });
    let mut names = Vec::new();
    for variant in &data.variants {
        if !matches!(variant.fields, syn::Fields::Unit) {
            continue;
        }
        let mut v = variant.ident.to_string();
        if lowercase {
            v = v.to_lowercase();
        }
        names.push(v);
    }
    let expanded = quote! {
        impl ::navix_schema::EnumMeta for #name {
            const VARIANTS: &'static [&'static str] = &[#(#names),*];
        }
    };
    expanded.into()
}

fn opt_f64(v: Option<String>) -> proc_macro2::TokenStream {
    match v.and_then(|s| s.parse::<f64>().ok()) {
        Some(n) => quote!(Some(#n)),
        None => quote!(None),
    }
}

fn opt_i128(v: Option<String>) -> proc_macro2::TokenStream {
    match v.and_then(|s| s.parse::<i128>().ok()) {
        Some(n) => {
            let lit = format!("{n}i128");
            let t: proc_macro2::TokenStream = lit.parse().unwrap_or(quote!(0));
            quote!(Some(#t))
        },
        None => quote!(None),
    }
}
