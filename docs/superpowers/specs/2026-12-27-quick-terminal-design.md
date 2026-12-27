# Quick Terminal — Design Specification

Date: 2026-12-27
Status: Approved for implementation planning
Prerequisite completed: `05b4aed refactor: make all WGSL shaders branchless`

## 1. Goal

Add a Quake-style **Quick Terminal** / **Quick Mode** to Navix: a global-hotkey overlay terminal hosted in its own detached helper process, independent of the main terminal lifecycle, with isolated persisted state and full macOS/Linux support (Linux Wayland best-effort).

## 2. Confirmed Product Decisions

### Naming and identity
- User-facing name: **Quick Terminal** / **Quick Mode**.
- Package identifier remains exactly `run.navix`.
- Quick Terminal is **disabled by default** (`quick_terminal.enabled: false`).

### Process and lifecycle
- Same binary, internal subcommand:
  - `navix quick-terminal [--config PATH]`
- Quick Terminal runs as a separate detached helper process.
- Helper stays alive while hidden and **after the main Navix app quits**, so the global shortcut continues to work.
- Main app only manages the helper; it does not host Quick Terminal as a second window.
- While enabled, install per-user OS login auto-start so the helper launches directly at login:
  - macOS: LaunchAgent.
  - Linux: XDG autostart entry.
- When disabled:
  1. Stop accepting show/hide requests.
  2. Shut down all Quick PTYs/helper.
  3. Remove login auto-start.
  4. Delete the entire Quick runtime/data directory.
- Disabled state must not create a helper, autostart entry, socket, data directory, or Quick window.
- Single helper instance enforced with a lock plus Unix-domain socket in the Quick data directory.

### Shortcut and focus
- Global shortcut stored as `quick_terminal.shortcut`, default **F12**.
- Independent of `keymap.yaml` and unaffected by direct/prefix/none keymap modes.
- Pressing the shortcut toggles Quick Terminal visible/hidden.
- Showing focuses Quick Terminal and remembers the previously focused app/window.
- Quick Terminal **auto-hides on focus loss** and on shortcut toggle.
- Hiding restores previous focus where platform APIs support it.
- No tab-bar hide button.
- There is no auto-hide config option; focus-loss auto-hide is always enabled.

### Shell/state lifecycle
- Hiding via shortcut or focus loss preserves PTY/terminal state.
- If the last Quick shell exits via `Ctrl+D`/`exit` or its last tab/pane is closed:
  - Clear Quick tabs/panes/session/scrollback/history/Kitty state.
  - Hide Quick Terminal.
  - Keep helper alive; next shortcut opens a fresh shell.
  - Keep persisted window geometry as a UI preference.
- Quick layout/session restores across helper restarts/login; scrollback history follows main `tab.restore_history`.
- Helper termination on OS logout flushes state; only explicit disable deletes state.

## 3. Configuration and Persistence

### Shared config file, isolated runtime paths
Quick options live in the existing `navix.yaml` under `quick_terminal.*` and appear in the Settings TUI. Runtime/session state uses an isolated directory derived from `ProjectDirs` data-local base:

- macOS: `~/Library/Application Support/run.navix/quick_terminal/`
- Linux: `<ProjectDirs data_local_dir>/quick_terminal/`

Quick directory layout:
- `session.yaml` — Quick tabs/panes/layout/cwd/history metadata.
- `session_history/` — scrollback text, Kitty manifests/images.
- `geometry.yaml` — normalized width/height fractions.
- `helper.sock` — Unix-domain IPC socket (`0600`).
- `helper.lock` — exclusive lock + helper PID.
- `quick_terminal.log` — helper log separate from main `navix.log`.

Autostart paths:
- macOS: `~/Library/LaunchAgents/run.navix.quick-terminal.plist`.
- Linux: `$XDG_CONFIG_HOME/autostart/run.navix.quick-terminal.desktop` (fallback `~/.config/autostart/`).

### Configuration schema (working names/defaults)

```yaml
quick_terminal:
  enabled: false        # bool
  shortcut: F12         # KeyBinding config string; None disables
  position: top         # top | bottom
  tab_position: auto    # none | auto | inherit | top | bottom | left | right
  screen: mouse         # mouse | primary (always fallback to primary)
  animation: true       # bool
```

- `quick_terminal.position`: screen anchor, default `top`.
- `quick_terminal.tab_position`:
  - `none`: no Quick tab bar.
  - `auto` (default): opposite side of anchor — top anchor → tab bar bottom; bottom anchor → tab bar top.
  - `inherit`: follow main `tab.position`.
  - `top|bottom|left|right`: force that tab-bar position using existing style.
- `quick_terminal.screen`:
  - `mouse` (default): display containing pointer, fallback primary.
  - `primary`: OS primary display, fallback first available.
- `quick_terminal.animation`: enabled by default; live reloadable.
- Config uses `KeyBinding`-compatible YAML string syntax and supports `None`.

### Settings TUI
- Sidebar adds a **Quick Terminal** category with all six fields and defaults.
- Add `FieldKind::KeyBinding` to schema metadata.
- Shortcut capture:
  - Enter starts capture; pressed key + modifiers become canonical `KeyBinding` config string.
  - Esc cancels; Delete/Backspace clears to `None`.
  - Uses Kitty key-reporting push/pop behavior like keymap editor so terminal apps do not swallow captured keys.
- Settings host additions:
  - Default values for every `quick_terminal.*` path.
  - `validate_key_binding` using the real manifest parser.
  - `on_config_saved` hook to immediately sync helper lifecycle:
    - enabled: ensure autostart + spawn/notify helper;
    - disabled: stop helper + cleanup.
- Applies to both Settings tab and standalone `navix config`.

### Keyboard Shortcuts dialog
- Add dedicated **Quick Terminal** section/row: `Show/Hide Quick Terminal` with current `quick_terminal.shortcut`.
- Row is separate from `keymap.yaml` actions and not editable in keymap editor.
- Activating row triggers Quick Terminal toggle IPC.
- Quick Terminal itself never opens the Keyboard Shortcuts dialog.

## 4. Window and Chrome Policy

### Undecorated Quick window
- Completely undecorated regardless of main `window.decorations`.
- No toolbar, titlebar, window-control buttons, custom buttons, or tab-bar hide button.
- Rounded corners/shadows disabled; rectangular pane content fills the window.
- Reuses existing terminal renderer, pane renderer, tab-bar rendering, shaders and GPU pipelines.
- No new shader `if`/`else`/`switch`; existing shader branchless guard test remains enforced.
- Main terminal render latency must not regress.

### Overflow and context menus
- Quick overflow menu contains **only**:
  1. Capture Screen
  2. Reload Config
  3. Settings
- No fullscreen toggle, scale/font steppers, separators, or other main-menu items.
- Settings opens the singleton Settings tab inside Quick Terminal; closing returns to Quick panes.
- Keyboard Shortcuts modal action is suppressed in Quick mode.
- Right-click context menu is identical to main terminal.

### Panes and tabs
- Panes are fully supported (split, stack, resize, zoom, broadcast, etc.).
- Floating pane creation/actions are disabled in Quick mode.
- Tabs are supported with Quick tab bar position resolution above.
- Main profile behavior remains unchanged when Quick Terminal is disabled or not used.

### Mode policy separation
- Introduce immutable `WindowProfile` / `AppMode` (`Main`, `Quick`) in `Context`/`Engine`.
- Quick policy carries:
  - resolved tab-bar position,
  - chrome/decorations/buttons disabled,
  - floating pane disabled,
  - shortcuts modal disabled,
  - restricted overflow items,
  - Quick session paths,
  - auto-hide/window lifecycle integration.
- Existing modules consume profile policy fields instead of scattered `if quick` conditions.

## 5. Window Behavior, Geometry, and Animation

### Visibility state machine
- Helpers own one hidden borderless window created at startup.
- States: `Hidden`, `Showing`, `Visible`, `Hiding`.
- Toggle:
  - Hidden/Hiding → position/apply geometry, show, focus, animate to visible.
  - Visible/Showing → animate/hide, then restore previous focus.
- Focus loss while `Visible` starts hiding.
- Programmatic focus changes during show/hide/drag/settings-tab creation do not recursively trigger hide.
- Toggling during animation reverses from current animated position.
- Hidden window retains live GUI/PTY state.

### Display and geometry
- Resolve display at show time using `quick_terminal.screen` with primary fallback.
- Use display usable/work area excluding menu bar, Dock, taskbar/panels when available; otherwise monitor bounds.
- Default normalized size: width `1.0`, height `0.45`.
- On show:
  - height = clamp(round(work_height * height_fraction), min_height, work_height)
  - width = clamp(round(work_width * width_fraction), min_width, work_width)
  - x = work_x + (work_width - width) / 2
  - top anchor: y = work_y; bottom anchor: y = work_y + work_height - height
- Minimums derived from cell metrics: ~30 columns wide and 4 rows tall, clamped to work area.
- Normalized fractions reapplied on display/resolution changes.
- Geometry persisted atomically to `quick_terminal/geometry.yaml` on resize release/hide/exit.
- Corrupt/missing geometry falls back to defaults.

### Resize interaction
- Custom invisible edge hit zones:
  - Top anchored: inner bottom edge resizes height while top stays flush.
  - Bottom anchored: inner top edge resizes height while bottom stays flush.
  - Left/right edges resize width symmetrically around horizontal display center.
  - Corners combine symmetric width + anchored height resize.
  - Cursor reflects horizontal/vertical/diagonal resize.
- Live resize propagates normal window/surface resize, PTY resize, and grid/pane reflow.
- Clamp to minimums and display bounds.

### Slide animation
- Controlled by `quick_terminal.animation` (default enabled).
- Show: start at offscreen edge (above work area for top, below for bottom), animate Y to target over ~120ms ease-out.
- Hide: animate current Y to offscreen edge, then hide + restore focus.
- Driven by helper event loop timer ticks (~60–120Hz); pure testable state machine.
- Reverse smoothly if toggled mid-animation.
- Instant when disabled or on unsupported Wayland fallback.

## 6. Platform Integration

### Shared platform boundaries
- Quick helper code isolated under `src/quick_terminal/` with platform modules; existing core touched only through explicit policy/path/provider seams.
- Proposed modules:
  - `mod.rs`, `process.rs`, `policy.rs`, `ipc.rs`, `paths.rs`, `geometry.rs`,
  - `animation.rs`, `autostart.rs`, `config.rs`,
  - `platform/mod.rs`, `platform/macos.rs`, `platform/linux.rs`.

### macOS — full support
- Set accessory activation policy so helper has no Dock icon/Cmd+Tab presence.
- Borderless window at floating utility level above normal/fullscreen windows, below system alerts.
- Collection behavior to appear across Spaces/fullscreen without appearing in Mission Control/window cycling.
- Carbon `RegisterEventHotKey` for global shortcut (no Accessibility permission required).
- Save/restore previously focused app via `NSWorkspace`/`NSRunningApplication`.
- Native display/work-area geometry.
- LaunchAgent autostart management via `launchctl bootstrap`/`bootout` + plist.

### Linux X11 — full support
- `XGrabKey` global shortcut.
- Window type utility + `_NET_WM_STATE_ABOVE` + skip taskbar/pager hints.
- Work area via `_NET_WORKAREA`/monitor; pointer-display query.
- Save/restore previous `_NET_ACTIVE_WINDOW`.
- XDG autostart entry.

### Linux Wayland — best effort
- Global shortcut via `GlobalShortcuts` desktop portal where available; report clear error if denied/unavailable.
- Normal borderless top-level fallback window where layer-shell/anchoring is unavailable (e.g. GNOME Wayland); animation disabled.
- On wlroots-compatible compositors, use layer-shell anchoring when feasible; otherwise documented fallback.
- Never claim exact positioning/animation when compositor cannot provide it; log warning.

## 7. IPC, Lifecycle, and Error Handling

### IPC protocol
- Newline-delimited JSON over Unix socket with protocol version.
- Commands: `ping`, `ensure-running`, `reload-config`, `show`, `hide`, `toggle`, `shutdown-and-clean`.
- `ensure-running` returns helper PID/version/shortcut-registration status/errors.
- Lock `helper.lock` exclusively; bind `helper.sock`; handle stale socket only after lock acquired.
- Validate peer UID where OS APIs allow.

### Main/helper synchronization
- Main app on enabled:
  1. Ensure autostart entry.
  2. Connect to helper via socket, or spawn detached current executable with `quick-terminal --config <path>`.
  3. Handshake/notify reload.
- Helper polls config file metadata/content (~250–500ms debounce) plus responds to `reload-config`.
- Config reload updates live: theme/font/scale/pane/shell as applicable, shortcut, position, tab bar, screen, animation, enabled.
- External `enabled: false` triggers helper self-cleanup.
- Main app quit never stops helper.
- OS logout termination flushes state but retains data.

### Cleanup barrier
- Quick session saver has own channel/barrier; shutdown waits for pending writes before closing/cleanup to prevent background saver recreating files.
- Disable flow:
  1. Reject new shows/toggles; unregister hotkey.
  2. Hide window, stop PTYs, flush close.
  3. Remove autostart.
  4. Wait for helper exit; on timeout terminate and remove stale lock/socket.
  5. Delete entire `quick_terminal/` directory.
- Idempotent when helper already exited/crashed; never touches main session/config.

### Error handling
- Invalid config: running helper retains last valid config and logs; startup with invalid config logs and exits without respawn loop.
- Shortcut conflict/unsupported key: report via IPC/log/desktop notification; Settings save surfaces error; retry on reload.
- Wayland portal unavailable/positioning unsupported: fallback/warning as described.
- Missing/corrupt Quick state/geometry: defaults/fresh shell.
- IPC/spawn timeout: main remains responsive and reports/logs error.
- Autostart registration errors: log/report; do not crash main app.

## 8. Testing and Documentation

### Automated tests
- Config/schema: defaults, YAML parse/write, enums, `KeyBinding` field, validation, example config parse.
- Settings TUI: key capture/cancel/clear, field defaults, save hook enable/disable sync.
- Shortcuts dialog: dedicated Quick row, unaffected by keymap mode; Quick suppresses modal.
- Overflow/policy: Quick exactly 3 items; main unchanged; floating disabled; tab-bar resolution for all 7 values.
- Geometry: display selection/fallback, normalized defaults/clamp, top/bottom anchors, symmetric width center invariant, corner resize, persistence roundtrip.
- IPC/state: message roundtrip, single-instance lock/stale socket, reload, enable/disable cleanup, last-shell-exit reset, geometry retention, autostart generation/removal in temp HOME/XDG dirs.
- Animation: show/hide/toggle-reverse state transitions, disabled/fallback immediate.
- Platform key translation tables.
- End-to-end isolated HOME screenshots: enable → spawn → shortcut show/hide → focus hide → tabs/panes → settings tab → overflow → resize/persist → restart → disable cleanup.
- Performance verification: main terminal CPU/frame latency unaffected when Quick disabled; no shader branches (`shader_sources_are_branchless` guard).
- Standard checks: `make fmt`, `cargo test --all`, `cargo clippy --all-targets -- -D warnings`, `cargo build --release --locked`.

### Documentation
- Update `README.md` features section with Quick Terminal, explicitly noting tabs and panes support, global shortcut, top/bottom dock, settings.
- Update `example/config.yaml` with documented `quick_terminal` section showing all fields/defaults.
- Update Settings field descriptions/help text.

## 9. Delivery Order

1. Config/schema + Settings TUI key capture + shortcuts dialog row + mode policy seams/tests.
2. Isolated Quick paths/session/geometry + Quick window profile bootstrap.
3. IPC/single-instance/config watcher/lifecycle/cleanup/autostart.
4. macOS + Linux X11 platform integration (hotkey/focus/window/display/autostart).
5. Linux Wayland best-effort portal/fallback.
6. Custom resize hit zones, symmetric width + anchored height, geometry persistence.
7. Focus auto-hide/restore + slide animation.
8. Quick session restore/last-shell-exit cleanup, docs (`README`, `example/config.yaml`), full end-to-end/performance verification.

## 10. Out of Scope / Non-Goals

- No changes to main terminal shader branches (already removed separately in `05b4aed`).
- No Windows support (project only supports macOS/Linux).
- No Quick Terminal-specific shell/font/theme overrides beyond shared main settings in this version.
- No legacy `org.navix` data migration/cleanup.
- No Quick Terminal appearance in main tab bar/session files.
