# Theme Inherit Refactor Design

## Goal

Reduce theme configuration to one field, remove the configurable appearance system, and make all UI colors derive from the selected theme. `Inherit` is the default theme value and follows OS appearance until the user explicitly chooses a theme. All GPU chrome, modals, toasts, Helix UI, and settings TUI colors follow the selected theme.

## Config schema

Replace the current `appearance` field and `ColorTheme { dark, light }` mapping with one `theme` field.

```yaml
theme: Inherit
```

- `Inherit` is a special theme setting and the default.
- `Inherit` resolves to One Dark Two when OS appearance is dark and GitHub Light Default when OS appearance is light.
- When OS appearance changes while the setting is `Inherit`, the active theme updates and UI redraws.
- Any explicit built-in theme name or custom theme path pins that theme permanently, even if the selected name equals one of the two default themes.
- When an explicit theme is pinned, an OS appearance change does not change the active theme.
- Omitted `theme` means `Inherit`.
- A legacy `theme: { dark: ..., light: ... }` mapping is treated as `Inherit`. No migration or error handling is added for old configs.
- `appearance` is removed from the schema, settings categories, enum registry, examples, docs, tests, and generated metadata.

## Theme resolution and code cleanup

- Remove the `Appearance` enum and all manual appearance override paths.
- Keep only the OS appearance signal needed to resolve `Inherit` on startup, config reload, and OS theme-change events.
- Remove `is_dark` from context state, renderer/component APIs, uniform constructors, color helpers, and widget state.
- Store the resolved active theme on `Context` and expose it to renderers as `&Theme`.
- All theme-dependent UI decisions derive from theme colors and luminance rather than OS appearance.
- Rename remaining appearance-oriented callbacks and helpers to theme-oriented names where they describe theme changes.
- Native macOS titlebar, traffic-light controls, and native menus always use the selected theme tone, even when the OS appearance differs.
- Terminal color reporting for OSC 10/11 and DSR 996 derives light/dark scheme status from the selected theme rather than OS appearance.

## Color derivation

Existing theme-derived behavior remains, but no UI path receives `is_dark`:

- Adaptive hover opacity, tab divider opacity, and shortcuts mode badge opacity use theme text/background tone.
- Toolbar darkening, dim foreground, pane borders, window buttons, scrollbars, floating pane borders/shadows, menu shadows/backdrops, and related shades derive their thresholds from the selected theme.
- Custom context menus keep the 5 percent lighter theme background, 50 percent foreground border, and shared adaptive hover color.
- Modals, shortcuts, search, and toasts use the custom context menu surface, border, text, and hover colors.
- Helix `NOR` uses theme green and `SEL` uses theme blue, with no hardcoded fallback colors and no white/black accent mixing.
- Helix badge uses the same theme-derived surface, border, text, and keycap colors as toast and current menu surfaces.
- Terminal truecolor decoding remains runtime data, not a UI color.

## Settings TUI

- The settings schema exposes the single `theme` field with default `Inherit`.
- `Inherit` is not listed in the theme picker. It is restored by Reset only.
- Remove appearance handling and `theme.dark` / `theme.light` paths from settings code.
- The settings TUI palette is derived from the selected theme through the existing `Host` / `ThemePreview` bridge, keeping the crate independent of the main GUI.
- Palette mapping:
  - text, secondary text, muted text, borders, dividers, and tracks use theme foreground/background blends
  - selection, pills, and keycaps use theme selection and foreground colors
  - accent, info, warning, and error use theme green, cyan, yellow, and red
  - chip foregrounds pick the better-contrast theme background or foreground
  - invalid color swatch fallback uses derived muted text instead of `DarkGray`
- The palette recomputes when the selected theme changes and when `Inherit` follows OS appearance changes.
- Remove the hardcoded `Palette::dark()` and `Palette::light()` color tables.

## Examples and documentation

Update all affected config examples, tests, and documentation:

- `example/config.yaml`
- `data/config.yaml`
- `example/theme.yaml`
- `README.md`
- manifest and settings tests
- settings TUI help, defaults, and category references

Replace dual-theme and appearance examples with `theme: Inherit` and document that an explicit theme pins it.

## Testing

Add or update tests covering:

- default config resolves to `Inherit`
- parsing an explicit theme name and custom path pins the theme
- legacy `theme: { dark, light }` resolves as `Inherit`
- OS appearance switches update the active theme only for `Inherit`
- explicit default theme names remain pinned on OS changes
- no `Appearance` field or enum exists in schema or settings metadata
- uniform/render color behavior uses theme tone without `is_dark`
- Helix `NOR` and `SEL` use theme green and blue
- settings TUI palette derives from theme previews and updates on theme changes
- settings reset restores `Inherit`
- example configs parse successfully

## Acceptance criteria

- No configurable appearance remains in config, schema, settings TUI, examples, or docs.
- `theme: Inherit` is the only default theme configuration.
- Explicit themes pin across OS appearance changes.
- OS appearance is referenced only for default theme selection.
- No `is_dark` parameter or state remains in UI/render code outside theme selection.
- Chrome, modals, toasts, Helix UI, and settings TUI all follow the selected theme.
- Existing tests, new tests, formatting, and clippy pass with no dead or unused code.
