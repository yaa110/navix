use rustc_hash::FxHashMap;

use crate::term::scrollback::{Cell, CellExtra, WIDE_CONT};

/// A URL detected on a single terminal row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedUrl {
    /// First logical column (inclusive) of the URL.
    pub start_col: usize,
    /// Last logical column (exclusive) of the URL.
    pub end_col_excl: usize,
    /// Extracted URL string (`http://...` or `https://...`).
    pub url: String,
}

/// Detects an `http://` or `https://` URL covering `target_col` on `cells`.
///
/// Designed for zero-cost hover checks: immediately returns `None` if the
/// hovered cell is whitespace/delimiter, and inspects only the single row.
pub fn detect_url_at_col(cells: &[Cell], target_col: usize) -> Option<DetectedUrl> {
    if target_col >= cells.len() {
        return None;
    }
    let ch = cells[target_col].ch;
    if ch == WIDE_CONT || is_url_stop(ch) {
        return None;
    }

    // Expand backwards and forwards over non-stop characters to find the
    // contiguous token containing `target_col`.
    let mut tok_start = target_col;
    while tok_start > 0 {
        let prev = cells[tok_start - 1].ch;
        if prev != WIDE_CONT && is_url_stop(prev) {
            break;
        }
        tok_start -= 1;
    }

    let mut tok_end = target_col + 1;
    while tok_end < cells.len() {
        let next = cells[tok_end].ch;
        if next != WIDE_CONT && is_url_stop(next) {
            break;
        }
        tok_end += 1;
    }

    // Collect `(col, ch)` pairs for this token (skipping wide continuation cells).
    let mut cols: Vec<(usize, char)> = Vec::with_capacity(tok_end - tok_start);
    for (offset, cell) in cells[tok_start..tok_end].iter().enumerate() {
        if cell.ch != WIDE_CONT {
            cols.push((tok_start + offset, cell.ch));
        }
    }

    let token: String = cols.iter().map(|&(_, c)| c).collect();

    // Find the last `http://` or `https://` prefix at or before `target_col`.
    let mut best_scheme_char_idx: Option<usize> = None;
    let mut byte_pos = 0usize;
    for (char_idx, &(col, c)) in cols.iter().enumerate() {
        if col > target_col {
            break;
        }
        let rest = &token[byte_pos..];
        if rest.starts_with("https://") || rest.starts_with("http://") {
            best_scheme_char_idx = Some(char_idx);
        }
        byte_pos += c.len_utf8();
    }

    let start_idx = best_scheme_char_idx?;
    let mut end_idx = cols.len();

    // Trim trailing sentence punctuation and unmatched closing delimiters.
    while end_idx > start_idx {
        let last = cols[end_idx - 1].1;
        let trim = match last {
            '.' | ',' | ';' | ':' | '!' | '?' => true,
            ')' => !has_balanced_pair(&cols[start_idx..end_idx], '(', ')'),
            ']' => !has_balanced_pair(&cols[start_idx..end_idx], '[', ']'),
            '}' => !has_balanced_pair(&cols[start_idx..end_idx], '{', '}'),
            _ => false,
        };
        if trim {
            end_idx -= 1;
        } else {
            break;
        }
    }

    let slice = &cols[start_idx..end_idx];
    let url: String = slice.iter().map(|&(_, c)| c).collect();

    // Require at least one host character after the scheme.
    let after_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    if after_scheme.is_empty()
        || !after_scheme
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '[')
    {
        return None;
    }

    let start_col = slice.first()?.0;
    let end_col_excl = slice.last()?.0 + 1;
    if target_col < start_col || target_col >= end_col_excl {
        return None;
    }

    Some(DetectedUrl {
        start_col,
        end_col_excl,
        url,
    })
}

/// Detects either an explicit OSC 8 hyperlink or a plain `http://`/`https://`
/// URL covering `target_col` on `cells`.
pub fn detect_hyperlink_or_url_at_col(
    cells: &[Cell],
    extra_table: &[CellExtra],
    hyperlinks: &FxHashMap<u32, String>,
    target_col: usize,
) -> Option<DetectedUrl> {
    if target_col < cells.len() && !hyperlinks.is_empty() {
        let cell_hl = |c: &Cell| {
            Cell::extra(extra_table, c)
                .map(|ex| ex.hyperlink_id)
                .unwrap_or(0)
        };
        let hl_id = cell_hl(&cells[target_col]);
        if hl_id != 0
            && let Some(url) = hyperlinks.get(&hl_id)
            && is_openable_url(url)
        {
            let mut start_col = target_col;
            while start_col > 0 && cell_hl(&cells[start_col - 1]) == hl_id {
                start_col -= 1;
            }
            let mut end_col_excl = target_col + 1;
            while end_col_excl < cells.len() && cell_hl(&cells[end_col_excl]) == hl_id {
                end_col_excl += 1;
            }
            return Some(DetectedUrl {
                start_col,
                end_col_excl,
                url: url.clone(),
            });
        }
    }
    detect_url_at_col(cells, target_col)
}

/// Returns true when `url` uses a safe scheme (`http://`, `https://`, or `file://`).
pub fn is_openable_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://") || url.starts_with("file://")
}

/// Opens an `http://`, `https://`, or `file://` URL with the OS default handler.
pub fn open_url(url: &str) {
    if !is_openable_url(url) {
        return;
    }
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

#[inline]
fn is_url_stop(ch: char) -> bool {
    ch.is_whitespace() || ch.is_control() || matches!(ch, '<' | '>' | '"' | '\'' | '`' | '\0')
}

fn has_balanced_pair(slice: &[(usize, char)], open: char, close: char) -> bool {
    let mut depth: i32 = 0;
    for &(_, c) in slice {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
        }
    }
    depth >= 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row_from_str(s: &str) -> Vec<Cell> {
        s.chars().map(|ch| Cell { ch, ..Cell::BLANK }).collect()
    }

    #[test]
    fn detects_https_and_http_urls() {
        let row = row_from_str("visit https://github.com/yaa110/navix now");
        let hit = detect_url_at_col(&row, 10).expect("should detect https url");
        assert_eq!(hit.url, "https://github.com/yaa110/navix");
        assert_eq!(hit.start_col, 6);
        assert_eq!(hit.end_col_excl, 37);
        assert!(detect_url_at_col(&row, 2).is_none());
        assert!(detect_url_at_col(&row, 38).is_none());

        let row2 = row_from_str("http://localhost:8080/api?a=1");
        let hit2 = detect_url_at_col(&row2, 0).expect("should detect http url");
        assert_eq!(hit2.url, "http://localhost:8080/api?a=1");
    }

    #[test]
    fn trims_trailing_punctuation_and_preserves_balanced_parens() {
        let row = row_from_str("(https://example.com/path).");
        let hit = detect_url_at_col(&row, 8).expect("should detect wrapped url");
        assert_eq!(hit.url, "https://example.com/path");
        assert_eq!(hit.start_col, 1);
        assert_eq!(hit.end_col_excl, 25);

        let wiki = row_from_str("https://en.wikipedia.org/wiki/Rust_(programming_language).");
        let hit_w = detect_url_at_col(&wiki, 15).expect("should keep balanced parens");
        assert_eq!(
            hit_w.url,
            "https://en.wikipedia.org/wiki/Rust_(programming_language)"
        );
    }

    #[test]
    fn ignores_non_http_and_bare_scheme() {
        let row = row_from_str("ftp://example.com https:// mailto:a@b.com");
        assert!(detect_url_at_col(&row, 3).is_none());
        assert!(detect_url_at_col(&row, 20).is_none());
        assert!(detect_url_at_col(&row, 30).is_none());
    }
}
