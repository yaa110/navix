# Zepix

Zepix is a high-performance, GPU-accelerated terminal emulator written in Rust.

It combines a modern rendering stack (`winit` + `wgpu`) with a dedicated PTY/VTE pipeline, pane and tab management, configurable themes/keymaps, and shell integration hooks.

> **Platform support:** Linux and macOS. Windows is not currently supported.

## Features

- **GPU-accelerated rendering** via `wgpu` (Metal on macOS, Vulkan/OpenGL backends on Linux).
- **Terminal emulation core** with VTE parsing/handling, scrollback, selection, and clipboard integration.
- **Tabs, panes, and layouts** including split panes, pane navigation/resizing, stacking, zoom, and floating pane workflows.
- **Configurable experience** through YAML manifests for config, themes, and keymaps.
- **Shell integration hooks** for common shells (Bash, Zsh, Fish, Nushell, POSIX/ash-style flows) to improve terminal UX.
- **Built-in productivity actions** such as search, copy/paste, screenshot capture, scrollback save, font sizing, and fullscreen/minimize/maximize.
- **Performance-oriented internals** including worker-based PTY I/O, lock-free primitives, and cached text/glyph rendering.

## Build

### Prerequisites

- A recent Rust toolchain (Rust 2024 edition compatible).
- Platform graphics/runtime dependencies required by `wgpu`/`winit` on your OS.

### Commands

```bash
# Build (debug)
make build
# or: cargo build

# Build (release)
make release
# or: cargo build --release

# Run
make run
# or: cargo run -- run

# Test
make test
# or: cargo test

# Format
make fmt
# or: cargo fmt --all

# Lint
make lint
# or: cargo clippy
```

## Usage

```bash
# Run with the default config path
cargo run -- run

# Run with an explicit config file
cargo run -- run --config /path/to/zepix.yaml
```

If the configured file cannot be loaded, Zepix falls back to its default configuration and logs the error.

```bash
# Open the interactive settings editor (also available via the settings
# button / shortcut inside the app, which opens it in a new tab)
cargo run -- config
cargo run -- config --config /path/to/zepix.yaml
```

`Ctrl+S` saves, `R` resets the field to its default, `q`/`Esc` closes.
Saving (or closing the settings tab) live-reloads the running GUI.

## Configuration

Zepix uses versioned YAML manifests (`version`, `kind`, `spec`). Example files live in `data/` and `themes/`.

Example `config.yaml` shape:

```yaml
version: v1
kind: Config
spec:
  keymap: "data/keymap.yaml"
  theme:
    dark: "data/theme-dark.yaml"
    light: "data/theme-light.yaml"
  appearance: system
  terminal:
    font_size: 15.0
    cursor:
      shape: beam
      blink: true
```

### Production/configuration notes

- Manifest files are validated as regular files and limited to a reasonable maximum size to avoid accidental resource exhaustion from oversized inputs.
- Treat configuration files as trusted local input; do not load untrusted manifests from unknown sources.
- Review shell integration behavior for your environment, especially when using custom shell startup files.

## Architecture (high level)

- `src/gui/` — window/app lifecycle, rendering, widgets, input handlers.
- `src/term/` — terminal state, PTY integration, VTE handling, scrollback/selection.
- `src/manifest/` — config/theme/keymap manifest loading and validation.
- `crates/pty` — PTY device/event-loop/driver abstractions.
- `crates/vte` — VTE parsing primitives.
- `crates/bsp-tree` — layout data structures for pane management.
- `crates/macros` — internal proc-macro/helpers.

## Security & robustness

Zepix processes untrusted escape-sequence data from programs running inside the terminal and local user configuration. The project includes hardening measures such as bounded parser/action buffers, safer PTY argument/environment validation, config size checks, and defensive handling for poisoned shared-state locks in critical paths.

If you discover a security issue, please report it responsibly. See [`SECURITY.md`](SECURITY.md).

## Development status

Zepix is under active development. Some advanced terminal graphics/protocol features may be parsed or queued but not fully rendered yet. Contributions, bug reports, and platform-specific testing are welcome.

## License

MIT. See [`LICENSE`](LICENSE).
