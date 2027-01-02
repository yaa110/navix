//! Scalar validation for settings values, per [`FieldKind`].
//!
//! Returns the canonical string to persist, or a human-readable reason the
//! input is rejected (shown inline, save stays blocked for that field).

use navix_schema::FieldKind;

use crate::Host;

/// Checks `input` against `kind`; `Ok(canonical)` is what gets saved.
///
/// Enum and tint names are resolved through the [`Host`] registry, so the
/// validator stays independent of the host application's manifest.
pub fn validate_scalar<H: Host>(kind: &FieldKind, input: &str) -> Result<String, String> {
    let input = input.trim();
    match kind {
        FieldKind::Bool => match input {
            "true" | "false" => Ok(input.to_owned()),
            _ => Err("expected true or false".to_owned()),
        },
        FieldKind::Int { min, max } => {
            let n: i128 = input
                .parse()
                .map_err(|_| "expected an integer".to_owned())?;
            if let Some(lo) = min
                && n < *lo
            {
                return Err(format!("minimum is {lo}"));
            }
            if let Some(hi) = max
                && n > *hi
            {
                return Err(format!("maximum is {hi}"));
            }
            Ok(n.to_string())
        },
        FieldKind::Float { min, max } => {
            let n: f64 = input.parse().map_err(|_| "expected a number".to_owned())?;
            if !n.is_finite() {
                return Err("expected a finite number".to_owned());
            }
            if let Some(lo) = min
                && n < *lo
            {
                return Err(format!("minimum is {lo}"));
            }
            if let Some(hi) = max
                && n > *hi
            {
                return Err(format!("maximum is {hi}"));
            }
            Ok(input.to_owned())
        },
        FieldKind::Duration => {
            duration_str::parse(input).map_err(|_| "expected like 530ms or 1s".to_owned())?;
            Ok(input.to_owned())
        },
        FieldKind::Color => {
            if H::enum_variants("Tint").is_some_and(|ts| ts.contains(&input)) {
                return Ok(input.to_owned());
            }
            if is_hex_color(input) {
                return Ok(input.to_owned());
            }
            Err("expected a tint name or #rrggbb[aa]".to_owned())
        },
        FieldKind::MountList => {
            let items = crate::format::parse_mounts_checked(input)?;
            Ok(crate::format::serialize_mounts(&items))
        },
        FieldKind::Str { .. } | FieldKind::StringList | FieldKind::StringMap => {
            Ok(input.to_owned())
        },
        FieldKind::KeyBinding => H::validate_key_binding(input),
        FieldKind::Enum { .. } | FieldKind::Nested(_) => {
            Err("edited through its own widget".to_owned())
        },
    }
}

fn is_hex_color(s: &str) -> bool {
    let h = s.strip_prefix('#').unwrap_or(s);
    (h.len() == 6 || h.len() == 8) && h.chars().all(|c| c.is_ascii_hexdigit())
}

/// Checks `input` against `kind`; `Ok(canonical)` is what gets saved.
///
/// This is the single entry point for the save path: scalars go through
/// [`validate_scalar`], while `Enum` values are checked against the
/// [`EnumMeta`](navix_schema::EnumMeta) registry (scalar validation
/// unconditionally rejects enums — they are set through their own widget).
pub fn validate_pending_edit<H: Host>(kind: &FieldKind, input: &str) -> Result<String, String> {
    match kind {
        FieldKind::Enum { type_name } => match H::enum_variants(type_name) {
            Some(opts) if opts.contains(&input) => Ok(input.to_owned()),
            Some(opts) => Err(format!("not one of {}", opts.join(", "))),
            None => Err(format!("unknown setting type {type_name}")),
        },
        _ => validate_scalar::<H>(kind, input),
    }
}

/// Validates a field value taking dynamic host bounds ([`Host::int_bounds`])
/// into account when present.
pub fn validate_field_edit<H: Host>(
    path: &str,
    kind: &FieldKind,
    input: &str,
) -> Result<String, String> {
    if let FieldKind::Int { min, max } = kind
        && let Some((lo, hi)) = H::int_bounds(path)
    {
        let bounded = FieldKind::Int {
            min: Some(min.map_or(lo, |static_lo| static_lo.max(lo))),
            max: Some(max.map_or(hi, |static_hi| static_hi.min(hi))),
        };
        return validate_scalar::<H>(&bounded, input);
    }
    validate_pending_edit::<H>(kind, input)
}
