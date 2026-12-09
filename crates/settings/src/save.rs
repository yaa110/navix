use std::{collections::BTreeMap, io::Write, path::Path};

/// Applies dotted-path string edits to the config YAML, preserving unknown keys.
///
/// Values are parsed as YAML scalars when possible (`true`, `18.0`, `dark`);
/// anything else is stored as a string. The result is written atomically
/// (tmp file + fsync + rename) so concurrent `zepix` windows never observe
/// a truncated file.
pub fn save_config(path: &str, edits: &BTreeMap<String, String>) -> anyhow::Result<()> {
    let raw = std::fs::read_to_string(path)
        .unwrap_or_else(|_| "version: \"1.0\"\nkind: Config\nspec: {}\n".to_owned());
    let mut doc: serde_json::Value =
        serde_saphyr::from_str(&raw).unwrap_or_else(|_| serde_json::json!({}));

    if !doc.is_object() {
        doc = serde_json::json!({});
    }
    let root = doc.as_object_mut().expect("object checked above");
    root.insert(
        "version".to_owned(),
        serde_json::Value::String("1.0".to_owned()),
    );
    root.insert(
        "kind".to_owned(),
        serde_json::Value::String("Config".to_owned()),
    );
    if !root.get("spec").is_some_and(|v| v.is_object()) {
        root.insert("spec".to_owned(), serde_json::json!({}));
    }

    for (path, val) in edits {
        let value = parse_scalar(val);
        set_dotted(root, path, value);
    }

    let out = serde_saphyr::to_string(&doc)?;
    write_atomic(path, out.as_bytes())?;
    Ok(())
}

fn parse_scalar(s: &str) -> serde_json::Value {
    serde_saphyr::from_str::<serde_json::Value>(s)
        .unwrap_or_else(|_| serde_json::Value::String(s.to_owned()))
}

fn set_dotted(
    root: &mut serde_json::Map<String, serde_json::Value>,
    path: &str,
    value: serde_json::Value,
) {
    let mut parts: Vec<&str> = path.split('.').collect();
    if parts.is_empty() {
        return;
    }
    // All edits apply under `spec:`; accept both `appearance` and `spec.appearance`.
    if parts.first().is_some_and(|p| *p == "spec") {
        parts.remove(0);
    }
    if parts.is_empty() {
        return;
    }
    let mut node = root
        .entry("spec".to_owned())
        .or_insert_with(|| serde_json::json!({}));
    for part in &parts[..parts.len() - 1] {
        if !node.is_object() {
            *node = serde_json::json!({});
        }
        node = node
            .as_object_mut()
            .expect("object checked above")
            .entry((*part).to_owned())
            .or_insert_with(|| serde_json::json!({}));
    }
    if !node.is_object() {
        *node = serde_json::json!({});
    }
    node.as_object_mut()
        .expect("object checked above")
        .insert(parts[parts.len() - 1].to_owned(), value);
}

fn write_atomic(path: &str, bytes: &[u8]) -> anyhow::Result<()> {
    let path = Path::new(path);
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)?;
    Ok(())
}
