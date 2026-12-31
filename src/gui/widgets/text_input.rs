use winit::keyboard::{KeyCode, ModifiersState};

use crate::utils::clipboard;

/// Outcome of handling a key event in [`TextInput`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextInputOutcome {
    /// Key was not handled by the text input (e.g. Escape, Enter, Up/Down).
    Ignored,
    /// Cursor or selection changed, but text content did not change.
    CursorChanged,
    /// Text content changed.
    TextChanged,
}

/// Reusable single-line text input state with cursor navigation, word/line
/// movement, selection, and clipboard support for dialog inputs (Find bar,
/// Keyboard Shortcuts filter, etc.).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextInput {
    text: String,
    /// Cursor position in Unicode scalar (`char`) indices, `0..=self.char_len()`.
    cursor: usize,
    /// Selection anchor in `char` indices when a range is selected.
    selection_anchor: Option<usize>,
}

impl TextInput {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Cursor position in `char` indices (`0..=char_len`).
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Normalized `(start, end)` selection range in `char` indices, if non-empty.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.selection_anchor?;
        if anchor == self.cursor {
            None
        } else if anchor < self.cursor {
            Some((anchor, self.cursor))
        } else {
            Some((self.cursor, anchor))
        }
    }

    pub fn char_len(&self) -> usize {
        self.text.chars().count()
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.selection_anchor = None;
    }

    pub fn select_all(&mut self) -> bool {
        let len = self.char_len();
        if len == 0 {
            return false;
        }
        let changed = self.selection_anchor != Some(0) || self.cursor != len;
        self.selection_anchor = Some(0);
        self.cursor = len;
        changed
    }

    /// Drops the current selection without moving the cursor.
    pub fn clear_selection(&mut self) -> bool {
        let changed = self.selection_anchor.is_some();
        self.selection_anchor = None;
        changed
    }

    pub fn selected_text(&self) -> Option<&str> {
        let (start, end) = self.selection()?;
        let s = self.char_to_byte(start);
        let e = self.char_to_byte(end);
        Some(&self.text[s..e])
    }

    pub fn insert_str(&mut self, s: &str) -> bool {
        let filtered: String = s.chars().filter(|c| !c.is_control()).collect();
        if filtered.is_empty() {
            return false;
        }
        self.delete_selection();
        let byte_idx = self.char_to_byte(self.cursor);
        self.text.insert_str(byte_idx, &filtered);
        self.cursor += filtered.chars().count();
        true
    }

    /// Handles a key press event with standard macOS/Linux text-editing
    /// shortcuts:
    /// - Left / Right: move by 1 char
    /// - Option+Left/Right (macOS) / Ctrl+Left/Right (Linux): move by word
    /// - Cmd+Left/Right (macOS) / Home / End / Ctrl+A / Ctrl+E: line start/end
    /// - Shift + any movement: extend selection
    /// - Cmd+A (macOS) / Ctrl+Shift+A (or Ctrl+A on Linux): select all
    /// - Backspace / Delete (with Option/Alt word, Cmd/Ctrl+U/K line)
    /// - Cmd+C/X/V (macOS) / Ctrl+C/X/V (Linux): copy / cut / paste
    pub fn handle_key(
        &mut self,
        key: KeyCode,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> TextInputOutcome {
        let primary = if cfg!(target_os = "macos") {
            mods.meta_key()
        } else {
            mods.control_key()
        };
        let word_mod = if cfg!(target_os = "macos") {
            mods.alt_key()
        } else {
            mods.control_key()
        };
        let shift = mods.shift_key();

        // Select All: Cmd+A (macOS) or Ctrl+A (Linux when not moving to start).
        if primary && !mods.alt_key() && !shift && key == KeyCode::KeyA {
            self.select_all();
            return TextInputOutcome::CursorChanged;
        }

        // Clipboard: Copy / Cut / Paste.
        if primary && !mods.alt_key() && !shift {
            match key {
                KeyCode::KeyC => {
                    if let Some(sel) = self.selected_text() {
                        let _ = clipboard::write_text(sel);
                    }
                    return TextInputOutcome::CursorChanged;
                },
                KeyCode::KeyX => {
                    if let Some(sel) = self.selected_text().map(str::to_owned) {
                        let _ = clipboard::write_text(&sel);
                        self.delete_selection();
                        return TextInputOutcome::TextChanged;
                    }
                    return TextInputOutcome::CursorChanged;
                },
                KeyCode::KeyV => {
                    if let Some(clip) = clipboard::read_text()
                        && self.insert_str(&clip)
                    {
                        return TextInputOutcome::TextChanged;
                    }
                    return TextInputOutcome::CursorChanged;
                },
                _ => {},
            }
        }

        // Emacs / shell-style Ctrl+A (line start), Ctrl+E (line end),
        // Ctrl+U (kill to start), Ctrl+K (kill to end) on macOS (and Ctrl+U/K/E everywhere).
        if mods.control_key() && !mods.meta_key() && !mods.alt_key() {
            match key {
                #[cfg(target_os = "macos")]
                KeyCode::KeyA => {
                    self.move_to(0, shift);
                    return TextInputOutcome::CursorChanged;
                },
                KeyCode::KeyE => {
                    let end = self.char_len();
                    self.move_to(end, shift);
                    return TextInputOutcome::CursorChanged;
                },
                KeyCode::KeyU => {
                    return if self.delete_to_start() {
                        TextInputOutcome::TextChanged
                    } else {
                        TextInputOutcome::CursorChanged
                    };
                },
                KeyCode::KeyK => {
                    return if self.delete_to_end() {
                        TextInputOutcome::TextChanged
                    } else {
                        TextInputOutcome::CursorChanged
                    };
                },
                _ => {},
            }
        }

        match key {
            KeyCode::ArrowLeft => {
                if cfg!(target_os = "macos") && mods.meta_key() {
                    self.move_to(0, shift);
                } else if word_mod {
                    let target = self.prev_word_boundary(self.cursor);
                    self.move_to(target, shift);
                } else if !shift && let Some((start, _)) = self.selection() {
                    self.cursor = start;
                    self.selection_anchor = None;
                } else {
                    let target = self.cursor.saturating_sub(1);
                    self.move_to(target, shift);
                }
                TextInputOutcome::CursorChanged
            },
            KeyCode::ArrowRight => {
                let len = self.char_len();
                if cfg!(target_os = "macos") && mods.meta_key() {
                    self.move_to(len, shift);
                } else if word_mod {
                    let target = self.next_word_boundary(self.cursor);
                    self.move_to(target, shift);
                } else if !shift && let Some((_, end)) = self.selection() {
                    self.cursor = end;
                    self.selection_anchor = None;
                } else {
                    let target = (self.cursor + 1).min(len);
                    self.move_to(target, shift);
                }
                TextInputOutcome::CursorChanged
            },
            KeyCode::Home => {
                self.move_to(0, shift);
                TextInputOutcome::CursorChanged
            },
            KeyCode::End => {
                let len = self.char_len();
                self.move_to(len, shift);
                TextInputOutcome::CursorChanged
            },
            KeyCode::Backspace => {
                let changed = if self.delete_selection() {
                    true
                } else if cfg!(target_os = "macos") && mods.meta_key() {
                    self.delete_to_start()
                } else if word_mod {
                    let start = self.prev_word_boundary(self.cursor);
                    self.delete_range(start, self.cursor)
                } else if self.cursor > 0 {
                    self.delete_range(self.cursor - 1, self.cursor)
                } else {
                    false
                };
                if changed {
                    TextInputOutcome::TextChanged
                } else {
                    TextInputOutcome::CursorChanged
                }
            },
            KeyCode::Delete => {
                let len = self.char_len();
                let changed = if self.delete_selection() {
                    true
                } else if cfg!(target_os = "macos") && mods.meta_key() {
                    self.delete_to_end()
                } else if word_mod {
                    let end = self.next_word_boundary(self.cursor);
                    self.delete_range(self.cursor, end)
                } else if self.cursor < len {
                    self.delete_range(self.cursor, self.cursor + 1)
                } else {
                    false
                };
                if changed {
                    TextInputOutcome::TextChanged
                } else {
                    TextInputOutcome::CursorChanged
                }
            },
            _ => {
                if !mods.intersects(
                    ModifiersState::CONTROL | ModifiersState::META | ModifiersState::ALT,
                ) && let Some(t) = text
                    && self.insert_str(t)
                {
                    return TextInputOutcome::TextChanged;
                }
                TextInputOutcome::Ignored
            },
        }
    }

    fn move_to(&mut self, target: usize, extend_selection: bool) {
        if extend_selection {
            if self.selection_anchor.is_none() {
                self.selection_anchor = Some(self.cursor);
            }
            self.cursor = target;
            if self.selection_anchor == Some(self.cursor) {
                self.selection_anchor = None;
            }
        } else {
            self.cursor = target;
            self.selection_anchor = None;
        }
    }

    fn delete_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection() else {
            self.selection_anchor = None;
            return false;
        };
        self.selection_anchor = None;
        self.delete_range(start, end)
    }

    fn delete_to_start(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        self.delete_range(0, self.cursor)
    }

    fn delete_to_end(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        let len = self.char_len();
        self.delete_range(self.cursor, len)
    }

    fn delete_range(&mut self, start: usize, end: usize) -> bool {
        if start >= end {
            return false;
        }
        let s = self.char_to_byte(start);
        let e = self.char_to_byte(end);
        self.text.drain(s..e);
        self.cursor = start;
        self.selection_anchor = None;
        true
    }

    fn char_to_byte(&self, char_idx: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(self.text.len())
    }

    fn prev_word_boundary(&self, from: usize) -> usize {
        let chars: Vec<char> = self.text.chars().collect();
        let mut i = from.min(chars.len());
        while i > 0 && !is_word_char(chars[i - 1]) {
            i -= 1;
        }
        while i > 0 && is_word_char(chars[i - 1]) {
            i -= 1;
        }
        i
    }

    fn next_word_boundary(&self, from: usize) -> usize {
        let chars: Vec<char> = self.text.chars().collect();
        let len = chars.len();
        let mut i = from.min(len);
        while i < len && !is_word_char(chars[i]) {
            i += 1;
        }
        while i < len && is_word_char(chars[i]) {
            i += 1;
        }
        i
    }
}

#[inline]
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_basic_insert_and_cursor_navigation() {
        let mut input = TextInput::new();
        assert_eq!(
            input.handle_key(KeyCode::KeyA, Some("hello world"), ModifiersState::empty()),
            TextInputOutcome::TextChanged
        );
        assert_eq!(input.text(), "hello world");
        assert_eq!(input.cursor(), 11);

        // Move left 1 char
        input.handle_key(KeyCode::ArrowLeft, None, ModifiersState::empty());
        assert_eq!(input.cursor(), 10);

        // Move word left
        let word_mod = if cfg!(target_os = "macos") {
            ModifiersState::ALT
        } else {
            ModifiersState::CONTROL
        };
        input.handle_key(KeyCode::ArrowLeft, None, word_mod);
        assert_eq!(input.cursor(), 6);

        // Insert in the middle
        input.handle_key(KeyCode::KeyX, Some("big "), ModifiersState::empty());
        assert_eq!(input.text(), "hello big world");
        assert_eq!(input.cursor(), 10);

        // Jump to start and end
        input.handle_key(KeyCode::Home, None, ModifiersState::empty());
        assert_eq!(input.cursor(), 0);
        input.handle_key(KeyCode::End, None, ModifiersState::empty());
        assert_eq!(input.cursor(), 15);
    }

    #[test]
    fn test_selection_and_deletion() {
        let mut input = TextInput::new();
        input.insert_str("foo bar baz");

        // Shift+Left selects "z"
        input.handle_key(KeyCode::ArrowLeft, None, ModifiersState::SHIFT);
        assert_eq!(input.selection(), Some((10, 11)));
        assert_eq!(input.selected_text(), Some("z"));

        // Typing replaces selection
        input.handle_key(KeyCode::KeyQ, Some("r"), ModifiersState::empty());
        assert_eq!(input.text(), "foo bar bar");
        assert_eq!(input.selection(), None);

        // Word backspace deletes "bar"
        let word_mod = if cfg!(target_os = "macos") {
            ModifiersState::ALT
        } else {
            ModifiersState::CONTROL
        };
        input.handle_key(KeyCode::Backspace, None, word_mod);
        assert_eq!(input.text(), "foo bar ");

        // Ctrl+U clears to start
        input.handle_key(KeyCode::KeyU, None, ModifiersState::CONTROL);
        assert_eq!(input.text(), "");
        assert_eq!(input.cursor(), 0);
    }

    #[test]
    fn test_macos_cmd_arrows_and_backspace() {
        #[cfg(target_os = "macos")]
        {
            let mut input = TextInput::new();
            input.insert_str("alpha beta");
            input.handle_key(KeyCode::ArrowLeft, None, ModifiersState::META);
            assert_eq!(input.cursor(), 0);
            input.handle_key(
                KeyCode::ArrowRight,
                None,
                ModifiersState::META | ModifiersState::SHIFT,
            );
            assert_eq!(input.selection(), Some((0, 10)));
            input.handle_key(KeyCode::Backspace, None, ModifiersState::empty());
            assert_eq!(input.text(), "");
        }
    }
}
