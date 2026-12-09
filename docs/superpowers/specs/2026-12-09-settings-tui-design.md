# Settings TUI Design — `zepix config` in a tab

Date: 2026-12-09
Status: approved — implementation authorized (PTY subcommand path)
Approach: A — derive macro + ratatui + same-binary PTY subcommand
Constraints: modern Rust (edition 2024, let-chains, `#[serde(default)]` preservation), full test coverage per section 7

## 1. Intent

Replace `Action::SettingsOpen` external-editor behavior
(`src/gui/handlers/action.rs:1055-1070`, `open`/`xdg-open`) with an
in-app settings editor:

- Clicking settings (toolbar button / shortcut) opens/focuses a singleton
  `Settings` tab.
- That tab runs `zepix config --config <path>` (same binary, new
  `Commands::Config`) as its PTY program — a full-screen TUI form.
- TUI edits the full `Config` tree (`src/manifest/config.rs:15`),
  categorized, showing effective values (`Config::default()` overlaid with
  YAML file data via `Spec::new()`), with per-field reset-to-default.
- Save writes YAML + live-reloads the running GUI (`Context::reload_config`,
  `src/gui/context.rs:115`). Closing the settings tab also triggers a reload.

## 2. Decisions (locked)

- Runtime: same binary, subcommand in PTY. No separate install artifact.
- CLI: `zepix config [--config PATH]`. Defaults to `Args::default_config_path()`.
- Scope: full `Config` tree (appearance, scale, window, tab, pane, terminal,
  theme dark/light, keymap). No subsetting for v1.
- Metadata: `#[derive(ConfigMeta)]` proc-macro in `crates/macros`
  (+ `#[config(...)]` field attrs). No `build.rs` parsing, no manual schema file.
- Tab: singleton — focus existing settings tab if open, else create.
- Save: atomic full-file write + live reload on save and on tab close.

## 3. Architecture

```
GUI (winit/wgpu)                  PTY child (same binary)
─────────────────                 ──────────────────────
Action::SettingsOpen
  → find tab where is_settings
  → tab_select | tab_create_with_program(
      "Settings",
      current_exe,
      ["config", "--config", conf_path],
      env ZEPIX_SETTINGS=1)
  → PaneState::new_with_command()     ┌──────────────────┐
     (bypass ctx.shell)               │ zepix config TUI │
                                      │ ratatui, raw alt │
                                      │ screen on PTY    │
                                      └────────┬─────────┘
                                               │ save YAML (tmp+rename)
                                               │ OSC 1337 + dirty-flag
Parent file-watch (mtime poll) ────────────────┘
  → Context::reload_config() → engine.update_config()
```

Key constraint: settings tab is an ordinary tab/PTY. Parent cannot call
into the child; coordination is via filesystem (YAML mtime) + optional OSC
notification + reload-on-close hook. This reuses all existing tab, scrollback,
input, and rendering code with no new rendering backend.

## 4. Components

### 4.1 `ConfigMeta` derive (`crates/macros`)

- `#[derive(ConfigMeta)]` on `Config` and nested structs/enums:
  `ColorTheme, Window, Decorations, Tab, TabPosition, Pane, PaneBorderStyle,
  PaneEqualizeMode, Terminal, Cursor, CursorShape, UnfocusedCursorShape,
  FontFamily, Shell, ShellIntegrationName, Tint, Appearance`.
- Field attrs: `#[config(display_name="Font size", description="…",
  min=6.0, max=72.0, placeholder="…", secret)]`. Unannotated fields fall back
  to `display_name = Title Case(field_name)`, empty description.
- Generated: `fn categories() -> Vec<Category>` and
  `fn fields() -> Vec<FieldMeta { path, display_name, description, kind, default_repr }>`.
- `FieldKind`: `Bool | Int {min,max} | Float {min,max} | String {placeholder,secret}
  | Enum {variants: &[&str]} | Duration | Color | ThemeRef | KeyBindingRef
  | StringList | StringMap | Nested`.
- Enum variants derived from `serde(rename_all="lowercase")` + `strum` or
  `VariantNames`-style const list; single source of truth, no manual lists.
- Compile-time test: every leaf field must resolve a `display_name`
  (explicit or fallback) — snapshot test fails on missing `description`.

### 4.2 Categories (sidebar)

Derived from top-level grouping, not free-form:

1. Appearance (`appearance`, `scale_factor`)
2. Window (`window.*`)
3. Tabs (`tab.*`)
4. Panes (`pane.*`)
5. Terminal — Font (`terminal.font_family`, `font_size`), Scrollback, Cursor
6. Terminal — Shell (`terminal.shell.*` incl. `envs` map editor)
7. Theme Dark (`theme.dark.*`), Theme Light (`theme.light.*`) — palette grids + hex
8. Keymap (`keymap.*` — `inherit`, `mapping` enum, file-path field; full
   per-action binding editor deferred: v1 edits `inherit/mapping/prefix`,
   shows hint to edit YAML for per-action overrides)

Filter (`/`) searches across `display_name + description + path`.

### 4.3 `zepix config` TUI (`src/settings/`)

- New module `src/settings/{mod.rs, app.rs, widgets.rs, save.rs}` using
  `ratatui + crossterm` (new deps). Only entered via `Commands::Config`;
  `Terminal::run` unchanged.
- State per field: `effective: String` (parsed/validated on edit),
  `default_repr: String`, `modified: bool`, `error: Option<String>`.
- Widgets: checkbox (bool), number input w/ min-max clamp, text input,
  single-select popup (enums incl. `Decorations, Appearance, TabPosition,
  PaneBorderStyle, PaneEqualizeMode, CursorShape, UnfocusedCursorShape,
  ShellIntegrationName, KeyMapping`), duration string (`530ms`, `1s` via
  `duration-str`), color cell (`Tint` named + hex `#rrggbb[aa]` via
  `crate::color::Color`), string list (`args`), string map (`envs`).
- Keys: `↑↓/hjkl` move, `Enter/Space` edit/toggle, `Ctrl+S` save,
  `R` reset field, `Shift+R` reset category, `Esc/q` close (prompt if dirty),
  `/` filter. Mouse click focuses/edits (crossterm mouse).
- Loads via `Config::new(path)`; on error shows banner
  `failed to load — showing defaults` and requires explicit save confirm.
- Unknown YAML keys: preserved. Implementation: deserialize to
  `serde_saphyr::Value`, extract `spec` map, merge edited `spec` back over
  original map on save (so comments are lost but keys survive; comments
  explicitly out of scope for v1).

### 4.4 Settings tab plumbing

- `PaneState::new_with_command(ctx, command, args, envs)` — same as
  `PaneState::new` (`src/gui/widgets/pane.rs:81`) but takes explicit program
  instead of `ctx.shell`. Calculates PTY size identically.
- `TabOperator::tab_create_with_program(...)` alongside `tab_create`
  (`src/gui/render/operators/tab.rs:127`). Title `Settings`,
  marker `is_settings: bool` on `Tab` (or `HashSet<TabId>` in `TabBar` —
  prefer field on `Tab` to survive reorder).
- `Action::SettingsOpen` new logic:
  1. `if let Some(id) = tab_bar.find_settings() { tab_select(id) }`
  2. `else { tab_create_with_program(Settings, current_exe, config args) }`
- `ZEPIX_SETTINGS=1` + `ZEPIX_CONFIG_PATH=<path>` env set on the child so
  nested `zepix config` invocations and shell integrations can detect it.
- Close is ordinary `tab_close`; splits inside settings tab allowed (no special
  prohibition for v1 to avoid BSP special-casing).

### 4.5 Save + live reload

- Save path (child): validate all fields → serialize `Manifest { version:"1.0",
  kind: Config, spec }` via `serde_saphyr::to_string` → write `path.tmp.<pid>`
  → `fsync` → atomic `rename` → print OSC
  `\x1b]1337;zepix-config-saved=<path>\x07` to PTY (visible in scrollback,
  parseable) + write mtime sidecar (no-op if `$XDG_RUNTIME_DIR` missing).
- Reload paths (parent):
  1. **On save:** parent polls `conf_path` mtime once per frame while any
     settings tab exists (cheap `metadata` call; no `notify` dep for v1).
     On change → `Context::reload_config(engine, conf_path)`; on error log +
     continue (TUI keeps its own error banner on next load).
  2. **On close:** `tab_close` / `PaneCloseResult::CloseTab` for a settings
     tab unconditionally calls `reload_config` (covers external edits + save
     races; idempotent if unchanged).
- `reload_config` already handles fonts/themes/panes/appearance diffing;
  no changes needed except ensuring `font_size` zoom reset and
  `tab_bar.panes.set_padding` propagate (already done).

## 5. Data flow

- Startup: `main.rs` parses `Args`; `Commands::Config` → `settings::run(path)`
  (raw mode, alt screen, event loop) — never creates a window.
- GUI settings open: `conf_path` (from `App::new`) threaded through
  `ActionHandler::handle(..., conf_path, ...)` already — reuse as-is.
- Effective value resolution: `default = Config::default()` debug-serialized
  per-field + `file = Config::new(path).unwrap_or_default()`; display `file`
  where present, else `default` with `modified=false` badge.
- Reset: per-field restores `default_repr`; category reset iterates paths.

## 6. Error handling

- TUI: per-field validation (numbers out of range, bad duration/color/key);
  save blocked with count banner. Atomic write failure → error modal, no
  partial file.
- Parent: `reload_config` failure → `tracing::error!`, keep old config,
  no crash. Corrupt YAML edited externally → TUI banner + defaults.
- Child crash/panic → ordinary PTY death (shell exit text); parent unaffected.
- `current_exe` resolution failure → fallback to external-editor behavior with
  error log (preserves old path as degraded mode).

## 7. Testing

- `crates/macros` UI test: schema snapshot — all leaf paths present, every
  enum variant listed, no missing `display_name`.
- `src/settings/tests.rs`: round-trip `valid_config.yaml` → edit → save →
  `Config::new` re-parse equality; unknown-key preservation test; duration and
  color parse tests.
- GUI: `find_settings` + singleton-focus unit test on `TabBar`; mocked
  `reload_config` called on settings-tab close.
- Manual: `cargo run -- config --config /tmp/zepix-test.yaml` in any terminal;
  click settings button → singleton focus; edit → `Ctrl+S` → observe live theme/font change.

## 8. Non-goals (v1)

- Preserving YAML comments or key order.
- Per-action keybinding grid editor (shows summary + file path only).
- Theme file (`Kind::Theme`) picker/creator — `theme.dark/light` inline only.
- Settings sync across windows; multi-window last-save-wins.
- Wayland/XDG portal file-chooser; color picker is hex + palette swatches.

## 9. Rollout

1. `crates/macros::ConfigMeta` + attrs on `Config` tree.
2. `Commands::Config` + `src/settings/` TUI (ratatui).
3. Tab override (`new_with_command`, `is_settings`, singleton `SettingsOpen`).
4. Save-merge + mtime poll + reload-on-close.
5. Tests + docs (`README` settings section).
