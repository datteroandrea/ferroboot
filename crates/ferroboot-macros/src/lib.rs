//! Derive macros for ferroboot. Use them through the `ferroboot` crate.

use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::spanned::Spanned;
use syn::{parse_macro_input, Data, DeriveInput, Fields, GenericArgument, LitStr, PathArguments, Type};

/// Implements `ferroboot::Component`.
///
/// Field attributes:
///
/// * `#[inject]` on `Arc<T>`: the component `T` from the container (`T` may be `dyn Trait`).
/// * `#[inject]` on `Option<Arc<T>>`: the component if something provides it, else `None`.
/// * `#[config]` on a `ConfigSection` type: the bound section.
/// * `#[config("dotted.key")]`: one value. On an `Option<_>` field a missing key gives `None`.
/// * `#[context]` on `Context`: the application context itself.
/// * no attribute: `Default::default()`.
#[proc_macro_derive(Component, attributes(inject, config, context))]
pub fn derive_component(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    expand_component(input).unwrap_or_else(syn::Error::into_compile_error).into()
}

fn expand_component(input: DeriveInput) -> syn::Result<TokenStream2> {
    let name = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new(input.span(), "#[derive(Component)] supports structs only"));
    };

    let body = match &data.fields {
        Fields::Unit => quote!(Self),
        Fields::Named(fields) => {
            let inits = fields
                .named
                .iter()
                .map(|f| {
                    let ident = f.ident.as_ref().expect("named field");
                    let value = field_value(f)?;
                    Ok(quote!(#ident: #value))
                })
                .collect::<syn::Result<Vec<_>>>()?;
            quote!(Self { #(#inits),* })
        }
        Fields::Unnamed(fields) => {
            let inits = fields.unnamed.iter().map(field_value).collect::<syn::Result<Vec<_>>>()?;
            quote!(Self( #(#inits),* ))
        }
    };

    Ok(quote! {
        impl #impl_generics ::ferroboot::Component for #name #ty_generics #where_clause {
            fn build(ctx: &::ferroboot::Context) -> ::ferroboot::Result<Self> {
                ::core::result::Result::Ok(#body)
            }
        }
    })
}

fn field_value(field: &syn::Field) -> syn::Result<TokenStream2> {
    let ty = &field.ty;
    let mut value = None;
    for attr in &field.attrs {
        let path = attr.path();
        let this = if path.is_ident("inject") {
            if let Some(inner) = generic_arg(ty, "Option").and_then(|t| generic_arg(t, "Arc")) {
                quote!(ctx.get::<#inner>()?)
            } else if let Some(inner) = generic_arg(ty, "Arc") {
                quote!(ctx.require::<#inner>()?)
            } else {
                return Err(syn::Error::new(
                    ty.span(),
                    "#[inject] fields must be `Arc<T>` or `Option<Arc<T>>`",
                ));
            }
        } else if path.is_ident("config") {
            match &attr.meta {
                syn::Meta::Path(_) => quote!(ctx.config().bind::<#ty>()?),
                syn::Meta::List(_) => {
                    let key: LitStr = attr.parse_args()?;
                    if generic_arg(ty, "Option").is_some() {
                        quote!(ctx.config().get_or::<#ty>(#key, ::core::option::Option::None)?)
                    } else {
                        quote!(ctx.config().get::<#ty>(#key)?)
                    }
                }
                syn::Meta::NameValue(nv) => {
                    return Err(syn::Error::new(nv.span(), "use #[config] or #[config(\"key\")]"));
                }
            }
        } else if path.is_ident("context") {
            quote!(::core::clone::Clone::clone(ctx))
        } else {
            continue;
        };
        if value.replace(this).is_some() {
            return Err(syn::Error::new(attr.span(), "use only one of #[inject], #[config], #[context]"));
        }
    }
    Ok(value.unwrap_or_else(|| quote!(::core::default::Default::default())))
}

/// Returns `T` when `ty` is `Wrapper<T>` (matching the last path segment).
fn generic_arg<'a>(ty: &'a Type, wrapper: &str) -> Option<&'a Type> {
    let Type::Path(p) = ty else { return None };
    let seg = p.path.segments.last()?;
    if seg.ident != wrapper {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &seg.arguments else { return None };
    args.args.iter().find_map(|a| match a {
        GenericArgument::Type(t) => Some(t),
        _ => None,
    })
}

/// Implements `ferroboot::ConfigSection`. Requires `#[config(prefix = "dotted.key")]`.
/// The type must also implement `serde::Deserialize` and `Default`.
#[proc_macro_derive(ConfigSection, attributes(config))]
pub fn derive_config_section(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    expand_config_section(input).unwrap_or_else(syn::Error::into_compile_error).into()
}

fn expand_config_section(input: DeriveInput) -> syn::Result<TokenStream2> {
    let name = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let mut prefix: Option<LitStr> = None;
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("config")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("prefix") {
                prefix = Some(meta.value()?.parse()?);
                Ok(())
            } else {
                Err(meta.error("expected `prefix = \"...\"`"))
            }
        })?;
    }
    let prefix =
        prefix.ok_or_else(|| syn::Error::new(input.ident.span(), "missing #[config(prefix = \"...\")]"))?;
    Ok(quote! {
        impl #impl_generics ::ferroboot::ConfigSection for #name #ty_generics #where_clause {
            const PREFIX: &'static str = #prefix;
        }
    })
}
