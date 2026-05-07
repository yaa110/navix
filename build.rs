#[path = "src/manifest/theme.rs"]
mod theme;

#[path = "src/utils/color.rs"]
mod color;

use crate::theme::ThemeSpec;
use askama::Template;
use std::env;
use std::fs;
use std::path::Path;

#[derive(serde::Deserialize)]
struct ThemeFile {
    spec: ThemeSpec,
}

#[derive(Template)]
#[template(path = "themes.rs.j2", escape = "none")]
struct ThemesTemplate {
    themes: Vec<ThemeData>,
}

struct ThemeData {
    original_name: String,
    safe_name: String,
    struct_init: String,
}

fn main() {
    let out_dir = env::var("OUT_DIR").unwrap();
    generate_themes(out_dir.as_str());
}

fn generate_themes(out_dir: &str) {
    let dest_path = Path::new(&out_dir).join("themes_generated.rs");
    let project_root = env::var("CARGO_MANIFEST_DIR").unwrap();
    let themes_dir = Path::new(&project_root).join("themes");

    if !themes_dir.exists() {
        panic!("themes directory not found");
    }

    let mut themes_metadata = Vec::new();
    let entries = fs::read_dir(&themes_dir).expect("failed to read themes directory");

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) == Some("yaml") {
            let original_name = path.file_stem().unwrap().to_str().unwrap().to_string();

            let safe_name = format!(
                "THEME_{}",
                original_name
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() {
                        c.to_ascii_uppercase()
                    } else {
                        '_'
                    })
                    .collect::<String>()
            );

            let yaml_content = fs::read_to_string(&path).expect("Read error");
            let theme_file: ThemeFile =
                serde_saphyr::from_str(&yaml_content).expect("YAML syntax error");

            themes_metadata.push(ThemeData {
                original_name,
                safe_name,
                struct_init: format!("{:?}", theme_file.spec),
            });
        }
    }

    let template = ThemesTemplate {
        themes: themes_metadata,
    };
    let rendered = template.render().expect("template render error");

    fs::write(&dest_path, rendered).unwrap();

    println!("cargo:rerun-if-changed=themes");
    println!("cargo:rerun-if-changed=templates/themes.rs.j2");
}
