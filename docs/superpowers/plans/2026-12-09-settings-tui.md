# Settings TUI Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace external-editor `SettingsOpen` with a singleton `Settings` tab running `zepix config` TUI that edits the full Config tree with live reload.

**Architecture:** `ConfigMeta` derive in `crates/macros` generates categorized schema; `Commands::Config` runs a ratatui app in `src/settings/`; GUI spawns it via `PaneState::new_with_command` + `tab_create_with_program`; save is atomic YAML merge + mtime-poll/`reload_config` on save and tab close.

**Tech Stack:** Rust edition 2024, `ratatui 0.29`, `crossterm 0.28`, `serde_saphyr`, existing `clap/strum` patterns.

**Spec:** `docs/superpowers/specs/2026-12-09-settings-tui-design.md`

## Global Constraints

- Edition 2024, modern Rust: `let`-chains, `is_none_or`, no `unwrap()` in non-test code.
- `cargo fmt --check` and `cargo clippy -- -D warnings` must pass per task.
- No YAML comments preservation required; unknown keys must survive save.
- Settings tab is ordinary PTY tab; parent-child coordination via filesystem only.
- Singleton settings tab: focus if open, else create titled `Settings`.

## Review Focus

- Corrupt YAML on disk opens TUI with defaults + banner rather than crashing — TUI must never panic on bad input.
- Enum with new variant added later still renders (fallback to string list, not panic).
- Two `zepix` windows saving concurrently: last-save-wins, no truncated file (atomic rename).
- `current_exe` deleted/renamed: SettingsOpen falls back to old external-editor with error log.
- Non-UTF8 config path or missing parent dir: TUI creates parent dirs, reports error instead of crashing.

---

### Task 1: `ConfigMeta` derive macro + schema types

**Files:**
- Create: `crates/macros/src/config_meta.rs`
- Modify: `crates/macros/src/lib.rs`, `crates/macros/Cargo.toml`
- Test: `crates/macros/tests/config_meta_snapshot.rs`

**Interfaces:**
- Consumes: `syn 2`, `quote 1` (already in `crates/macros/Cargo.toml`).
- Produces: `#[derive(ConfigMeta)]` + `#[config(display_name, description, min, max, placeholder, secret)]`; `pub struct FieldMeta { path: &'static str, display_name: &'static str, description: &'static str, kind: FieldKind }`, `pub enum FieldKind { Bool, Int{..}, Float{..}, Str{..}, Enum{variants}, Duration, Color, Nested(&'static str) }`, `trait ConfigMeta { fn fields() -> Vec<FieldMeta>; fn categories() -> Vec<CategoryMeta> }`.

- [ ] **Step 1: Write failing snapshot test**

```rust
#[test]
fn test_config_meta_snapshot_has_expected_paths() {
    let paths: Vec<&str> = TestConfig::fields().iter().map(|f| f.path).collect();
    assert!(paths.contains(&"appearance"));
    assert!(paths.contains(&"terminal.font_size"));
    let font = TestConfig::fields().iter().find(|f| f.path == "terminal.font_size").unwrap();
    assert_eq!(font.display_name, "Font size");
    assert!(matches!(font.kind, FieldKind::Float { .. }));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p zepix-macros --test config_meta_snapshot 2>&1 | head -30`
Expected: FAIL — `TestConfig`, `ConfigMeta`, `FieldMeta` not defined.

- [ ] **Step 3: Implement `config_meta.rs` + export `ConfigMeta` derive in `crates/macros/src/lib.rs`**

Parse `#[config(...)]` attrs, fallback `display_name` = Title Case of field ident, infer `FieldKind` from type ident (`bool→Bool`, `f32/f64→Float`, integer types→Int, `String→Str`, `Duration→Duration`, enums→Enum via `strum::VariantNames` bound or explicit `variants` attr, `Color/Tint→Color`, else `Nested`). Emit `impl ConfigMeta`.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p zepix-macros 2>&1 | tail -5`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/macros/src/config_meta.rs crates/macros/src/lib.rs crates/macros/tests/config_meta_snapshot.rs
git commit -m "feat: add ConfigMeta derive for settings schema"
```

### Task 2: Annotate Config tree + schema coverage test

**Files:**
- Modify: `src/manifest/config.rs`, `src/manifest/theme.rs`, `src/manifest/keymap.rs`, `Cargo.toml` (add `zepix-macros` already present — verify)
- Test: `src/tests/settings_schema.rs` (new, wired in `src/lib.rs:268-277`)

**Interfaces:**
- Consumes: `ConfigMeta`, `FieldMeta` from Task 1.
- Produces: `impl ConfigMeta for Config + nested types`; `Config::categories() -> Vec<(title, Vec<field_path>)>` in the 8-category order from spec §4.2.

- [ ] **Step 1: Write failing coverage test**

```rust
#[test]
fn test_every_leaf_has_description_and_category() {
    for f in Config::fields() {
        assert!(!f.display_name.is_empty(), "missing display_name {}", f.path);
        assert!(!f.description.is_empty(), "missing description {}", f.path);
    }
    let cats = Config::categories();
    assert_eq!(cats.len(), 8);
    assert!(cats.iter().any(|(t, _)| t == "Theme Dark"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test settings_schema 2>&1 | tail -10`
Expected: FAIL — `Config::fields` / descriptions missing.

- [ ] **Step 3: Implement `#[derive(ConfigMeta)]` + `#[config(display_name, description, ...)]` on every struct/enum field in `src/manifest/config.rs`, `theme.rs`, `keymap.rs`; add `categories()` mapping**

Keep existing `Deserialize/Default` derives untouched; only add metadata attrs with user-facing copy. `FontFamily.font_system` skipped via `#[config(skip)]`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test settings_schema 2>&1 | tail -5` + `cargo test manifest 2>&1 | tail -5`
Expected: PASS both; `cargo clippy -- -D warnings` clean.

- [ ] **Step 5: Commit**

```bash
git add src/manifest/config.rs src/manifest/theme.rs src/manifest/keymap.rs src/tests/settings_schema.rs src/lib.rs
git commit -m "feat: annotate Config tree with settings metadata"
```

### Task 3: `zepix config` TUI + atomic save

**Files:**
- Create: `src/settings/mod.rs`, `src/settings/app.rs`, `src/settings/widgets.rs`, `src/settings/save.rs`, `src/settings/tests.rs`
- Modify: `src/cmd/args.rs`, `src/main.rs`, `src/lib.rs`, `Cargo.toml`
- Test: `src/settings/tests.rs` (round-trip + corrupt-load banner test: `Config::new` on garbage YAML must error without panic, TUI falls back to defaults)

**Interfaces:**
- Consumes: `Config::fields()/categories()`, `Config::new(path)`, `Config::default()`.
- Produces: `pub fn run_config_tui(conf_path: &str) -> anyhow::Result<()>`; `save_config(path: &str, edits: &BTreeMap<String,String>) -> anyhow::Result<()>` (atomic tmp+rename, unknown-key merge via `serde_saphyr::Value`).

- [ ] **Step 1: Write failing round-trip test**

```rust
#[test]
fn test_save_preserves_unknown_keys_and_applies_edit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("zepix.yaml");
    std::fs::write(&path, "version: \"1.0\"\nkind: Config\nspec:\n  appearance: dark\n  future_key_xyz: 42\n").unwrap();
    save_config(path.to_str().unwrap(), &BTreeMap::from([("appearance".into(), "light".into())])).unwrap();
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(raw.contains("future_key_xyz"));
    assert!(raw.contains("light"));
    assert!(Config::new(&path).is_ok());
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test settings::tests::test_save_preserves 2>&1 | tail -8`
Expected: FAIL — `src/settings` module missing.

- [ ] **Step 3: Implement `Commands::Config { config }` in `src/cmd/args.rs`, dispatch in `src/main.rs`, TUI event loop in `src/settings/app.rs` (ratatui + crossterm raw alt-screen, sidebar + form + status bar, keys from spec §4.3), widgets + `save.rs` merge logic**

Deps: `ratatui = "0.29"`, `crossterm = "0.28"`, `tempfile` (dev). Child prints OSC `1337;zepix-config-saved` after save.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test settings 2>&1 | tail -5` + `cargo run -- config --config /tmp/zepix-test.yaml` smoke (Ctrl+S, Esc) in a real terminal
Expected: PASS; binary launches and exits cleanly, file written.

- [ ] **Step 5: Commit**

```bash
git add src/settings/ src/cmd/args.rs src/main.rs src/lib.rs Cargo.toml Cargo.lock
git commit -m "feat: add zepix config TUI and atomic save"
```

### Task 4: Singleton Settings tab with program override

**Files:**
- Modify: `src/gui/widgets/tab.rs`, `src/gui/widgets/pane.rs`, `src/gui/render/operators/tab.rs`, `src/gui/handlers/action.rs`
- Test: `src/tests/settings_tab.rs` (new)

**Interfaces:**
- Consumes: `PaneState::new_with_command(ctx, command, args, envs)`, `current_exe` path.
- Produces: `Tab { is_settings: bool }`, `TabBar::find_settings() -> Option<TabId>`, `TabOperator::tab_create_with_program(ctx, title, program, args, envs, position)`.

- [ ] **Step 1: Write failing singleton test**

```rust
#[test]
fn test_find_settings_returns_singleton_id() {
    let mut bar = TabBar::new();
    let pane = PaneState::empty_for_test();
    let id = bar.create_with_flag("Settings", true, pane);
    assert_eq!(bar.find_settings(), Some(id));
}
```

(Adapt to real `TabBar::create` signature in `src/gui/widgets/tab.rs:438`; add `is_settings` param/field minimally.)

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test settings_tab 2>&1 | tail -8`
Expected: FAIL — `find_settings` / `is_settings` missing.

- [ ] **Step 3: Implement `is_settings` on `Tab`, `find_settings()`, `PaneState::new_with_command` (clone of `new` in `src/gui/widgets/pane.rs:81` with explicit `(command, args, envs)` instead of `ctx.shell`), `tab_create_with_program`, rewrite `Action::SettingsOpen` to focus-or-create with `std::env::current_exe + ["config","--config",conf_path]` + `ZEPIX_SETTINGS=1`; fallback to old `open/xdg-open` on `current_exe` error**

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test settings_tab 2>&1 | tail -5` + `cargo test tab 2>&1 | tail -5`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/gui/widgets/tab.rs src/gui/widgets/pane.rs src/gui/render/operators/tab.rs src/gui/handlers/action.rs src/tests/settings_tab.rs
git commit -m "feat: singleton Settings tab running zepix config"
```

### Task 5: Live reload on save + close, docs, integration test

**Files:**
- Modify: `src/gui/context.rs`, `src/gui/render/operators/tab.rs` (close hook), `README.md`
- Test: `src/tests/settings_reload.rs` (new)

**Interfaces:**
- Consumes: `Context::reload_config(engine, conf_path)` (exists), `conf_path` mtime.
- Produces: mtime poll while settings tab open (per-frame check in `RedrawRequestedHandler` or `Engine::update`); unconditional `reload_config` on settings-tab `tab_close`.

- [ ] **Step 1: Write failing reload test**

```rust
#[test]
fn test_reload_after_external_save_changes_font_size() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("zepix.yaml");
    std::fs::write(&path, "version: \"1.0\"\nkind: Config\nspec:\n  terminal:\n    font_size: 14.0\n").unwrap();
    let mut cfg = Config::new(&path).unwrap();
    assert!((cfg.terminal.font_size - 14.0).abs() < f32::EPSILON);
    std::fs::write(&path, "version: \"1.0\"\nkind: Config\nspec:\n  terminal:\n    font_size: 18.0\n").unwrap();
    cfg = Config::new(&path).unwrap();
    assert!((cfg.terminal.font_size - 18.0).abs() < f32::EPSILON);
}
```

(Plus mocked `reload_config` invocation on settings-tab close — assert hook exists.)

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test settings_reload 2>&1 | tail -8`
Expected: FAIL — test file missing (parse part passes trivially, hook assertion fails until close-hook wired).

- [ ] **Step 3: Implement mtime poll (`Cell<SystemTime>` last-known in `Engine` or `App`; check when `find_settings().is_some()`), call `reload_config` on change with `tracing::error!` on failure; add same call in `tab_close` path when closed id `== find_settings()`; document `zepix config` in `README.md`**

- [ ] **Step 4: Run full suite to verify everything passes**

Run: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test 2>&1 | tail -8`
Expected: PASS all.

- [ ] **Step 5: Commit**

```bash
git add src/gui/context.rs src/gui/render/operators/tab.rs src/tests/settings_reload.rs README.md
git commit -m "feat: live reload settings on save and tab close"
```
