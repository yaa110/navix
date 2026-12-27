use std::{fs, path::Path};

fn scan_wgsl(path: &Path) {
    let source = fs::read_to_string(path).expect("read shader source");
    let module = wgpu::naga::front::wgsl::parse_str(&source)
        .unwrap_or_else(|err| panic!("WGSL parse error in {}: {err:?}", path.display()));
    let mut validator = wgpu::naga::valid::Validator::new(
        wgpu::naga::valid::ValidationFlags::all(),
        wgpu::naga::valid::Capabilities::all(),
    );
    if let Err(err) = validator.validate(&module) {
        panic!("WGSL validation error in {}: {err:?}", path.display());
    }
    for (line_idx, line) in source.lines().enumerate() {
        for token in line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
            assert!(
                !matches!(token, "if" | "else" | "switch"),
                "branching keyword `{token}` found in {}:{}",
                path.display(),
                line_idx + 1
            );
        }
    }
}

fn scan_dir(dir: &Path) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .expect("read shader directory")
        .map(|entry| entry.expect("shader dir entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            scan_dir(&path);
        } else if path.extension().is_some_and(|ext| ext == "wgsl") {
            scan_wgsl(&path);
        }
    }
}

#[test]
fn shader_sources_are_branchless() {
    let shader_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui/shaders");
    scan_dir(&shader_dir);
}
