use std::env;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

include!("src/manifest/theme.rs");

#[derive(serde::Deserialize)]
struct ThemeFile {
    spec: ThemeSpec,
}

fn main() {
    generate_themes();
}

fn generate_themes() {
    let out_dir = env::var("OUT_DIR").unwrap();
    let dest_path = Path::new(&out_dir).join("themes_generated.rs");
    let project_root = env::var("CARGO_MANIFEST_DIR").unwrap();
    let themes_dir = Path::new(&project_root).join("themes");

    if !themes_dir.exists() {
        panic!("Themes directory not found at: {:?}", themes_dir);
    }

    let mut themes = Vec::new();
    let entries = fs::read_dir(&themes_dir).expect("Failed to read themes directory");

    for entry in entries.flatten() {
        let path = entry.path();

        let ext = path.extension().and_then(|s| s.to_str());
        if ext == Some("yaml") {
            let original_name = path.file_stem().unwrap().to_str().unwrap().to_string();

            // Sanitize: Prefix with THEME_ to avoid identifiers starting with numbers
            // and replace non-alphanumerics with underscores
            let safe_name = format!(
                "THEME_{}",
                original_name
                    .chars()
                    .map(|c| {
                        if c.is_alphanumeric() {
                            c.to_ascii_uppercase()
                        } else {
                            '_'
                        }
                    })
                    .collect::<String>()
            );

            let yaml_content = fs::read_to_string(&path).expect("Failed to read yaml file");

            let theme_file: ThemeFile = serde_saphyr::from_str(&yaml_content)
                .expect(&format!("YAML syntax error in {:?}", path));

            themes.push((original_name, safe_name, format!("{:?}", theme_file.spec)));
        }
    }

    if themes.is_empty() {
        panic!("No .yaml files found in {:?}", themes_dir);
    }

    let mut code = String::new();

    for (_, safe_name, struct_init) in &themes {
        code.push_str(&format!(
            "static {}: ThemeSpec = {};\n",
            safe_name, struct_init
        ));
    }

    code.push_str("fn load_theme(name: &str) -> Option<&'static ThemeSpec> {\n");
    code.push_str("match name {\n");
    for (original_name, safe_name, _) in &themes {
        code.push_str(&format!("\"{}\" => Some(&{}),\n", original_name, safe_name));
    }
    code.push_str("_ => None,\n");
    code.push_str("}\n");
    code.push_str("}\n");

    code.push_str("const THEME_NAMES: &[&str] = &[\n");
    for (original_name, _, _) in &themes {
        code.push_str(&format!("\"{}\",\n", original_name));
    }
    code.push_str("];\n");

    let formatted_code = match Command::new("rustfmt")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
    {
        Ok(mut child) => {
            let mut stdin = child.stdin.take().unwrap();
            stdin.write_all(code.as_bytes()).unwrap();
            drop(stdin);
            let output = child.wait_with_output().unwrap();
            if output.status.success() {
                String::from_utf8(output.stdout).unwrap()
            } else {
                code
            }
        }
        Err(_) => code,
    };

    fs::write(&dest_path, formatted_code).unwrap();
    println!("cargo:rerun-if-changed=themes");
}
