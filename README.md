<h1>
  <p align="center">
    <img src="assets/icon-256.png" alt="Navix Icon" width="128">
    <br>Navix
  </p>
</h1>
<p align="center">
  <a href="https://www.navix.run/">Website</a> | <a href="https://www.navix.run/#installation">Download</a>
</p>
<p align="center">
  A GPU-accelerated Rust terminal emulator with vertical/horizontal tabs, splits, stacked panes, and a persistent floating pane.
</p>

![Navix screenshot](screenshots/navix-hero.png)

## Why Navix?

Navix began as a hands-on way to learn how a terminal works—from PTYs and VTE parsing to BSP layouts and GPU rendering—and grew into a daily-driver terminal with the features its author kept missing elsewhere: pinned tabs, scrollback restoration, floating and stacked panes, and Quick Terminal mode ([Read more](WHY.md)).

## Features

- **GPU-accelerated rendering**: Built on `wgpu` with an offscreen accumulation texture, VRAM-to-VRAM scroll blits, per-row column-range dirty tracking, 1-frame-in-flight low-latency presentation, and a dedicated cursor overlay pass.
- **Tabs, sidebars & pinned tabs**: Configurable tab bar position (`tab.position: top | bottom | left | right`) supporting top/bottom horizontal bars or fixed-width left/right vertical sidebars with `"PINNED"` / `"OTHER TABS"` categorization, Chrome-style drag-to-reorder animations, hover scrollbars, pinned-tab double-close protection, bell indicators, overflow menu, and in-place tab renaming.
- **Split & stacked panes**: Binary Space Partitioning (BSP) horizontal/vertical splits, linked-border mouse resizing, keyboard navigation, full-reflow pane zooming, pane stacking, and broadcast input across panes.
- **Quick Terminal (Quake-style overlay)**: Opt-in global-shortcut dropdown terminal (`quick_terminal.enabled`, default shortcut `F12`) that stays above other windows, docks to the top or bottom of the active display, auto-hides on focus loss, slides smoothly with an optional ~120 ms animation, and supports full tabs and panes plus an in-overlay Settings tab. State and session history are isolated under `quick_terminal/`, with a detached helper process and login auto-start while enabled; disabling removes the helper, auto-start entry, and runtime state. On Wayland sessions without the GlobalShortcuts portal, Quick Terminal falls back to a borderless window without anchor animation and can be toggled from a compositor keybinding via `navix quick-terminal-ctl toggle`.
- **Persistent floating pane**: A toggleable, draggable, resizable scratchpad pane that persists across all tabs.
- **Per-pane search (Find)**: Isolated per-pane scrollback history search with an interactive find bar, match counter, case-sensitivity toggle (`Aa` / `Alt+C`), and next/previous/clear shortcuts.
- **Helix scrollback mode**: Per-pane read-only modal navigation for scrollback with a Helix-style `helix-normal` / `helix-select` model, `Alt+H` toggle, visual cursor/selection highlights, counted word/WORD and character motions (`w`, `e`, `b`, `W`, `E`, `B`), search (`/`, `n`, `N`), jump labels (`gw`), line/document selection (`x`, `%`), selection collapse and trimming (`;`, `_`), click-to-move cursor, clipboard yank (`y`), text objects (`miw`, `miW`, `maw`, `maW`, `mi<char>`, `ma<char>`, `mim`, `mam`), and an `F1` shortcut reference. Mouse-wheel scrolling keeps the cursor visible, and mouse/PTY input and pane layout mutations stay isolated so prompt mode is unchanged.
- **Background session restore**: Tabs, pinned state, configurable scrollback history (`tab.restore_history: none | pinned | all`), and per-tab BSP pane layouts are persisted asynchronously on layout changes and restored on startup.
- **Built-in Settings TUI**: Open settings right inside a singleton tab (`navix config`) with fuzzy search, live validation, inline sliders/toggles/color pickers, atomic YAML saves, and instant live reload.
- **Linux Machine on macOS**: Run a native hardware-accelerated **Ubuntu Server (LTS)** VM directly inside Navix tabs using Apple's `Virtualization.framework` (macOS 13+, zero external tools required; native ARM64 on Apple Silicon, AMD64 on Intel, no emulation). Features a single shared VM across multiple Linux tabs, single-flight resumable SHA-256-verified downloads (with optional custom mirror URL), inline download progress and retry UI, optional persistent VM disk (`persist_vm`), live on-the-fly host directory mounts (`ro`/`rw`), automatic `/Volumes` USB drive mounting under `/mnt/volumes/`, session and scrollback restore, and `navix cp` file/folder transfers.
- **Docker on Linux Machine**: Optional always-on Docker Engine (`linux_machine.docker`) starts the VM automatically in the background, keeps it running across Navix window closes for reuse on the next launch, installs and runs Docker inside the VM, and bridges `/var/run/docker.sock` to `~/.navix/docker.sock` via a host Unix socket (`export DOCKER_HOST="unix://$HOME/.navix/docker.sock"`).
- **Full split support for Linux Machine tabs**: Every pane feature works inside Linux tabs, including horizontal and vertical BSP splits, stacked panes, linked-border resizing, keyboard pane navigation, zooming, broadcast input, and `navix cp`; each split or stacked pane opens a PTY inside the same running VM.
- **Native & custom menus**: Full native macOS application menu bar (`Navix`, `File`, `Edit`, `View`, `Tab`, `Pane`, `Window`, `Help`) and `NSMenu` context menus (configurable via `window.context_menu: native | custom`) alongside custom GPU-rendered menus on Linux and macOS.
- **Modern terminal emulation**: SIMD-accelerated `navix-vte` parser, TrueColor (24-bit RGB), 256-color, curly/double/colored underlines, strikethrough, synchronized output (`DEC 2026`), alternate screen, logical-line reflow on resize, and desktop notifications (Kitty `OSC 99` & iTerm2 `OSC 9`).
- **Kitty Graphics Protocol**: Native GPU-rendered inline images supporting PNG, RGBA, and RGB formats, zlib compression (`o=z`), multi-chunk streaming and file transfer (`kitten icat`, `yazi`, `chafa`, `fastfetch`, `image.nvim`), 1:1 Retina pixel sharpness, and smooth scrolling with history.
- **Built-in screenshot capture**: Capture crisp GPU-rendered PNG screenshots of the terminal (including split panes, borders, and the floating pane) directly to your Desktop via shortcut (`Cmd+Shift+S` on macOS, `Ctrl+Alt+Shift+S` on Linux, or `Prefix + Alt+P`) or the right-click context menu, with an auto-hiding toast confirmation.
- **Rich text & Unicode**: Full UTF-8, CJK wide characters, color emoji & ZWJ clusters (`Mode 2027`), box-drawing alignment, Unicode BiDi (RTL), and built-in `Noto Sans Arabic` shaping for Persian/Arabic alongside `JetBrains Mono`.
- **Input & shell integration**: Kitty keyboard protocol, `modifyOtherKeys`, SGR mouse tracking, configurable scroll speed (`terminal.scroll_speed`), bracketed paste, and automatic shell integration (`OSC 7` / `OSC 133`) for Fish, Zsh, Bash, and Nushell.
- **Themes & keymaps**: Built-in themes with `Inherit` following the OS theme by default, configurable padding/fonts/cursor, and standardized Direct and Prefix (`Ctrl+B`) keymaps.

## Screenshots

| Vertical Sidebar | Light Mode |
| :---: | :---: |
| ![Navix vertical sidebar](screenshots/navix-sidebar.png) | ![Navix light mode](screenshots/navix-light.png) |

| Settings TUI | Live Theme Picker |
| :---: | :---: |
| ![Navix settings TUI](screenshots/navix-settings.png) | ![Navix theme picker](screenshots/navix-themes.png) |

| Linux Machine on MacOS | Helix Scrollback Mode |
| :---: | :---: |
| ![Linux Machine on MacOS](screenshots/navix-vm.png) | ![Navix Helix scrollback mode](screenshots/navix-helix.png) |

## Installation

### macOS Installer (DMG)

Download the latest macOS disk image, open it, and drag `Navix.app` into `Applications`:

- **Apple Silicon (`aarch64`)**: [navix-aarch64-apple-darwin.dmg](https://github.com/yaa110/navix/releases/latest/download/navix-aarch64-apple-darwin.dmg)
- **Intel (`x86_64`)**: [navix-x86_64-apple-darwin.dmg](https://github.com/yaa110/navix/releases/latest/download/navix-x86_64-apple-darwin.dmg)

### Homebrew (macOS — Standalone App Cask)

Installs `Navix.app` into `/Applications` along with the `navix` CLI from GitHub Releases:

```bash
brew tap yaa110/navix https://github.com/yaa110/navix
brew install --cask yaa110/navix/navix
```

### Homebrew (macOS & Linux — Build from Latest `main`)

Always builds from the latest `main` branch using Homebrew's latest Rust:

```bash
brew tap yaa110/navix https://github.com/yaa110/navix
brew install yaa110/navix/navix
```

### Cargo (crates.io)

Requires Rust 1.85+ (edition 2024):

```bash
cargo install navix
```

> [!NOTE]
> On Linux, building from source requires system development headers for windowing and font discovery (Debian/Ubuntu):
> ```bash
> sudo apt-get install pkg-config libfontconfig1-dev libfreetype-dev \
>   libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxi-dev \
>   libxrandr-dev libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
> ```

### Pre-built Binaries

Download pre-built release archives for macOS (`aarch64`, `x86_64`) and Linux (`x86_64`, `aarch64`) from [GitHub Releases](https://github.com/yaa110/navix/releases).

### Building & Installing from Source

Build and install Navix as a standalone desktop application (`Navix.app` in `/Applications` + `navix` CLI on macOS, or `~/.local/bin/navix` + `.desktop` entry & icon on Linux):

```bash
git clone https://github.com/yaa110/navix.git
cd navix
make install
```

To uninstall:

```bash
make uninstall
```

To open the standalone configuration TUI from any terminal:

```bash
navix config
```

## Configuration

Navix uses a Kubernetes-style YAML manifest format (`version`, `kind`, `spec`) for configuration, custom themes, and custom keymaps. See the [`example/`](example/) directory for ready-to-use manifests:

- [`example/config.yaml`](example/config.yaml): `kind: Config` (theme, window, context menu, tabs, panes, scroll speed, fonts, cursor, shell)
- [`example/theme.yaml`](example/theme.yaml) — `kind: Theme` (16-color ANSI palette + primary, selection, and cursor surfaces)
- [`example/keymap.yaml`](example/keymap.yaml) — `kind: Keymap` (direct or prefix-mode keybinding overrides)

## Linux Machine (macOS)

On macOS 13+ (Apple Silicon and Intel), Navix can launch **Ubuntu Server (LTS)** terminal tabs backed by a single lightweight virtual machine powered by Apple's built-in `Virtualization.framework` — no external hypervisor tools are required.

- Open a Linux tab from **File → New Linux Machine**, the toolbar overflow menu (**New Linux Machine**), or `Cmd+Shift+L`.
- Shells open as the non-root `navix` user with passwordless `sudo` enabled (no default password is set; use `sudo -i` / `sudo su -` anytime to switch to `root`).
- Every split or stacked pane created inside a Linux tab opens a new PTY inside the same running VM. Linux tabs and panes stay open on VM restart or disconnect and only close when explicitly closed.
- Downloads are single-flight, resumable across tab or window closes, and SHA-256 verified before every boot (corrupted images are automatically purged and re-downloaded). By default Navix fetches the latest official Ubuntu Server LTS cloud image for your Mac's native architecture; you can optionally set `linux_machine.download_url` to a direct image URL (raw or QCOW2) used for future download attempts.
- **Persistence (`linux_machine.persist_vm`, default `true`)**: keeps the VM's disk and EFI state across stops so packages and files persist. Set to `false` to wipe VM instance state on stop and boot a clean clone on every start.
- **Docker & Always-On (`linux_machine.docker`, default `false`)**: starts the VM in the background at launch, keeps it running even after closing Navix (and reuses it automatically on the next launch), installs and runs Docker Engine inside the VM, and bridges `/var/run/docker.sock` to `~/.navix/docker.sock` on macOS. Point your host Docker CLI at it with:
  ```bash
  export DOCKER_HOST="unix://$HOME/.navix/docker.sock"
  ```
- Configure the VM under **Settings → Linux Machine** (`navix config`), including `download_url`, `storage_path`, `cpus` (default `1`, strictly bounded `1..=host cores`), `memory_mb` (default `1024` MiB, strictly bounded `512 MiB..=host RAM`), `disk_gb` (default `20` GB sparse, `4..=512` GB; CPU/RAM/disk changes take effect after restarting the VM), a dedicated full-screen **Mounts Editor** for host-to-VM folder mounts (`ro` default or `rw`, applied when config is saved; failed mounts are skipped, logged, and reported via toast), `persist_vm`, `docker`, and actions to **Restart VM**, **Recreate VM** (when `persist_vm` is enabled), or **Delete downloaded images** (stops the VM, cleans all images/state, and disables `docker`).
- Removable external/USB drives mounted by macOS under `/Volumes` are automatically shared into `/mnt/volumes/<Name>` inside the VM (read-write, hot-plugged live).

### Copying Files (`navix cp`)

While a Linux Machine VM is running on macOS, copy a single file or directory (always recursive — no `-r` flag needed) between host and VM using `vm:<path>`:

- When the destination is an existing directory, the source file or directory is copied *inside* it (`<dst>/<name>`). When the destination does not exist, the source is copied directly as `<dst>`.
- Overwriting an existing target file or directory requires `--force` (`-f`), and an existing target must have the same type as the source.
- `.git` directories are excluded by default; pass `--include-git` to include them.
- Use `--exclude-dir` (repeatable, accepts one or more directory names or relative paths) to skip additional directories.

```bash
# Copy a directory into /home/navix/project (or as /home/navix/project if it does not exist; skips .git)
navix cp ./project vm:/home/navix --exclude-dir node_modules target --exclude-dir dist

# Overwrite an existing target and include .git
navix cp ./project vm:/home/navix --force --include-git

# Copy a file from the Linux VM into /tmp on macOS
navix cp vm:/var/log/syslog /tmp
```

## Documentation

For technical details on how Navix handles its performance-critical hot paths, see the [`docs`](docs/) directory:

- [VTE Parser](docs/vte-parser.md) — SIMD ASCII/UTF-8 scanning, inline CSI fast path, and transition table fallback.
- [Grid & Scrollback](docs/grid-and-scrollback.md) — Paged scrollback, per-row seqlocks, bulk ASCII row writes, and logical-line reflow.
- [Dirty Tracking & GPU Rendering](docs/dirty-tracking-and-rendering.md) — Column-range dirty tracking, `accum_texture`, `ScrollBlit`, and frame pacing.
- [Text Shaping & Glyph Atlas](docs/text-shaping-and-atlas.md) — ASCII fast-path cache, Persian/Arabic sub-run shaping, and dual R8/RGBA8 glyph atlases.
- [PTY I/O & Input](docs/pty-and-input.md) — Dedicated worker pool, redraw coalescing, lock-free input mode state, and synchronized resize.

## License

MIT — see [LICENSE](LICENSE).

Read more: [Why Navix?](WHY.md)
