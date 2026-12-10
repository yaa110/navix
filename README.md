<p align="left">
  <img src="assets/icon-256.png" alt="Zepix icon" width="72" height="72" />
</p>

# Zepix

A feature-rich, GPU-accelerated terminal emulator written in Rust with first-class support for tabs, split panes, and a persistent floating pane.

![Zepix screenshot](zepix.png)

## Why another terminal?

I started Zepix because I wanted to learn how terminal emulators and GPU rendering actually work under the hood — PTYs, VT escape sequence parsing, text shaping, glyph atlases, and GPU render pipelines.

Once I had learned those pieces and built the core foundation of the terminal, I ran out of time and lost the momentum to push everything across the finish line on my own. To finish the project, I brought in multiple AI agents to help with code completion while keeping the chrome design and architectural decisions in my own hands.

Even with that help, Zepix is not a toy project — it is my daily-driver terminal. Issues reported by users will genuinely be looked at and fixed, though please keep in mind that I only work on Zepix outside of working hours in my free time.

## Features

- **GPU-accelerated rendering**: Built on `wgpu` with an offscreen accumulation texture, VRAM-to-VRAM scroll blits, per-row column-range dirty tracking, and a dedicated cursor/scrollbar overlay pass.
- **Tabs & pinned tabs**: Reorderable tabs, pinned tabs with double-close protection, overflow menu, and tab search/navigation.
- **Split & stacked panes**: Binary Space Partitioning (BSP) horizontal/vertical splits, linked-border mouse resizing, keyboard navigation, pane zooming, pane stacking, and broadcast input across panes.
- **Persistent floating pane**: A toggleable, draggable, resizable scratchpad pane that persists across all tabs.
- **Session restore**: Tabs, pinned state, and per-tab BSP pane layouts are saved on exit and restored on restart.
- **Built-in Settings TUI**: Open settings right inside a singleton tab (`zepix config`) with fuzzy search, live validation, inline sliders/toggles/color pickers, atomic YAML saves, and instant live reload.
- **Modern terminal emulation**: SIMD-accelerated `zepix-vte` parser, TrueColor (24-bit RGB), 256-color, curly/double/colored underlines, strikethrough, synchronized output (`DEC 2026`), alternate screen, and logical-line reflow on resize.
- **Rich text & Unicode**: Full UTF-8, CJK wide characters, color emoji & ZWJ clusters (`Mode 2027`), box-drawing alignment, Unicode BiDi (RTL), and built-in `Vazir Code` shaping for Persian/Arabic alongside `Source Code Pro`.
- **Input & shell integration**: Kitty keyboard protocol, `modifyOtherKeys`, SGR mouse tracking, smooth trackpad scrolling, bracketed paste, and automatic shell integration (`OSC 7` / `OSC 133`) for Fish, Zsh, Bash, and Nushell.
- **Themes & keymaps**: Built-in dark and light themes with automatic system appearance switching, configurable padding/fonts/cursor, and customizable direct or prefix-mode keybindings.

## Configuration

Zepix uses a Kubernetes-style YAML manifest format (`version`, `kind`, `spec`) for configuration, custom themes, and custom keymaps. See the [`example/`](example/) directory for ready-to-use manifests:

- [`example/config.yaml`](example/config.yaml) — `kind: Config` (appearance, window, tabs, panes, padding, fonts, cursor, shell)
- [`example/theme.yaml`](example/theme.yaml) — `kind: Theme` (16-color ANSI palette + primary, selection, and cursor surfaces)
- [`example/keymap.yaml`](example/keymap.yaml) — `kind: Keymap` (direct or prefix-mode keybinding overrides)

## Documentation

For technical details on how Zepix handles its performance-critical hot paths, see the [`docs/`](docs/) directory:

- [VTE Parser](docs/vte-parser.md) — SIMD ASCII/UTF-8 scanning, inline CSI fast path, and transition table fallback.
- [Grid & Scrollback](docs/grid-and-scrollback.md) — Paged scrollback, per-row seqlocks, bulk ASCII row writes, and logical-line reflow.
- [Dirty Tracking & GPU Rendering](docs/dirty-tracking-and-rendering.md) — Column-range dirty tracking, `accum_texture`, `ScrollBlit`, and frame pacing.
- [Text Shaping & Glyph Atlas](docs/text-shaping-and-atlas.md) — ASCII fast-path cache, Persian/Arabic sub-run shaping, and dual R8/RGBA8 glyph atlases.
- [PTY I/O & Input](docs/pty-and-input.md) — Dedicated worker pool, redraw coalescing, lock-free input mode state, and synchronized resize.

## Building & Running

```bash
cargo run --release
```

To open the standalone configuration TUI from any terminal:

```bash
cargo run -- config
```

## License

MIT — see [LICENSE](LICENSE).
