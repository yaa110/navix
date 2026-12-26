//! Pixel-exact geometric rendering for Unicode block elements (`U+2580..=U+259F`).
//!
//! Drawing these characters as integer-snapped quads instead of font-atlas
//! glyphs guarantees that adjacent rows and half-blocks share exact split
//! lines with zero hairline seams or dark anti-aliased corner fringes.

/// A physical-pixel rectangle `[x0, y0, x1, y1)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

/// Programmatic description of a block element within a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockElement {
    /// Up to two non-overlapping solid rectangles that tile the covered part
    /// of the cell exactly.
    Rects([Option<PixelRect>; 2]),
    /// Shade characters (`░`, `▒`, `▓`) cover the whole cell with a fraction
    /// of the foreground color composited over the cell background.
    Shade(u32),
}

/// Snaps a cell's bounds to exact physical pixels, matching the background
/// quad rounding in `TermShaper::shape_row_range`.
pub fn cell_bounds(cell_x: f32, row_y: f32, glyph_wh: (f32, f32)) -> PixelRect {
    PixelRect {
        x0: cell_x.round() as i32,
        y0: row_y.round() as i32,
        x1: (cell_x + glyph_wh.0).round() as i32,
        y1: (row_y + glyph_wh.1).round() as i32,
    }
}

/// Position of an eighth of `v0..v1`, rounded half-up in integer pixels so
/// every split is deterministic and adjacent halves/eighths share the exact
/// same boundary (no gaps, no overlap).
#[inline]
fn eighth(v0: i32, v1: i32, n: i32) -> i32 {
    v0 + ((v1 - v0) * n + 4) / 8
}

/// Returns the exact geometric description of a Unicode block element, or
/// `None` for characters outside `U+2580..=U+259F`.
pub fn block_element(ch: char, bounds: PixelRect) -> Option<BlockElement> {
    let PixelRect { x0, y0, x1, y1 } = bounds;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let xm = eighth(x0, x1, 4);
    let ym = eighth(y0, y1, 4);
    let mut rects = [None, None];
    let mut push = |r: PixelRect| {
        if rects[0].is_none() {
            rects[0] = Some(r);
        } else {
            rects[1] = Some(r);
        }
    };

    match ch as u32 {
        0x2580 => push(PixelRect { x0, y0, x1, y1: ym }), // ▀ upper half
        0x2581..=0x2587 => {
            // ▁..▇ lower 1/8 .. 7/8
            let n = (ch as u32 - 0x2580) as i32;
            push(PixelRect {
                x0,
                y0: eighth(y0, y1, 8 - n),
                x1,
                y1,
            });
        },
        0x2588 => push(bounds), // █ full block
        0x2589..=0x258f => {
            // ▉..▏ left 7/8 .. 1/8
            let n = (0x2590 - ch as u32) as i32;
            push(PixelRect {
                x0,
                y0,
                x1: eighth(x0, x1, n),
                y1,
            });
        },
        0x2590 => push(PixelRect { x0: xm, y0, x1, y1 }), // ▐ right half
        0x2591 => return Some(BlockElement::Shade(1)),    // ░ light shade
        0x2592 => return Some(BlockElement::Shade(2)),    // ▒ medium shade
        0x2593 => return Some(BlockElement::Shade(3)),    // ▓ dark shade
        0x2594 => push(PixelRect {
            x0,
            y0,
            x1,
            y1: eighth(y0, y1, 1),
        }), // ▔ upper 1/8
        0x2595 => push(PixelRect {
            x0: eighth(x0, x1, 7),
            y0,
            x1,
            y1,
        }), // ▕ right 1/8
        0x2596 => push(PixelRect {
            x0,
            y0: ym,
            x1: xm,
            y1,
        }),
        0x2597 => push(PixelRect {
            x0: xm,
            y0: ym,
            x1,
            y1,
        }),
        0x2598 => push(PixelRect {
            x0,
            y0,
            x1: xm,
            y1: ym,
        }),
        0x2599 => {
            // ▙ upper-left + lower-left + lower-right
            push(PixelRect { x0, y0, x1: xm, y1 });
            push(PixelRect {
                x0: xm,
                y0: ym,
                x1,
                y1,
            });
        },
        0x259a => {
            // ▚ upper-left + lower-right
            push(PixelRect {
                x0,
                y0,
                x1: xm,
                y1: ym,
            });
            push(PixelRect {
                x0: xm,
                y0: ym,
                x1,
                y1,
            });
        },
        0x259b => {
            // ▛ upper-left + upper-right + lower-left
            push(PixelRect { x0, y0, x1, y1: ym });
            push(PixelRect {
                x0,
                y0: ym,
                x1: xm,
                y1,
            });
        },
        0x259c => {
            // ▜ upper-left + upper-right + lower-right
            push(PixelRect { x0, y0, x1, y1: ym });
            push(PixelRect {
                x0: xm,
                y0: ym,
                x1,
                y1,
            });
        },
        0x259d => push(PixelRect {
            x0: xm,
            y0,
            x1,
            y1: ym,
        }),
        0x259e => {
            // ▞ upper-right + lower-left
            push(PixelRect {
                x0: xm,
                y0,
                x1,
                y1: ym,
            });
            push(PixelRect {
                x0,
                y0: ym,
                x1: xm,
                y1,
            });
        },
        0x259f => {
            // ▟ upper-right + lower-left + lower-right
            push(PixelRect { x0, y0: ym, x1, y1 });
            push(PixelRect {
                x0: xm,
                y0,
                x1,
                y1: ym,
            });
        },
        _ => return None,
    }
    Some(BlockElement::Rects(rects))
}

/// Composites a straight (unpremultiplied) linear `fg` color over `bg` with
/// coverage `fraction`, returning a straight color suitable for `BgVertex`.
pub fn blend_shade(fg: [f32; 4], bg: [f32; 4], fraction: f32) -> [f32; 4] {
    let src_a = fg[3] * fraction.clamp(0.0, 1.0);
    let dst_weight = bg[3] * (1.0 - src_a);
    let out_a = src_a + dst_weight;
    if out_a <= 0.0 {
        return [0.0; 4];
    }
    [
        (fg[0] * src_a + bg[0] * dst_weight) / out_a,
        (fg[1] * src_a + bg[1] * dst_weight) / out_a,
        (fg[2] * src_a + bg[2] * dst_weight) / out_a,
        out_a,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn only_rect(el: Option<BlockElement>) -> PixelRect {
        match el {
            Some(BlockElement::Rects([Some(r), None])) => r,
            other => panic!("expected a single rect, got {other:?}"),
        }
    }

    #[test]
    fn upper_and_lower_halves_share_one_split_line_across_dpi_scales() {
        // Cell sizes at 1x, 1.5x, 2x, 3x plus odd heights (round-half-up split).
        for (w, h) in [
            (8, 16),
            (9, 18),
            (10, 20),
            (12, 24),
            (19, 38),
            (7, 15),
            (11, 21),
        ] {
            let bounds = PixelRect {
                x0: 17,
                y0: 33,
                x1: 17 + w,
                y1: 33 + h,
            };
            let split = 33 + (h + 1) / 2;
            assert_eq!(
                only_rect(block_element('▀', bounds)),
                PixelRect {
                    x0: 17,
                    y0: 33,
                    x1: 17 + w,
                    y1: split
                },
                "upper half at {w}x{h}"
            );
            assert_eq!(
                only_rect(block_element('▄', bounds)),
                PixelRect {
                    x0: 17,
                    y0: split,
                    x1: 17 + w,
                    y1: 33 + h
                },
                "lower half at {w}x{h}"
            );
        }
    }

    #[test]
    fn lower_eighths_and_upper_eighth_use_consistent_split_lines() {
        let bounds = PixelRect {
            x0: 0,
            y0: 0,
            x1: 10,
            y1: 16,
        };
        assert_eq!(
            only_rect(block_element('▔', bounds)),
            PixelRect {
                x0: 0,
                y0: 0,
                x1: 10,
                y1: 2
            }
        );
        assert_eq!(
            only_rect(block_element('▇', bounds)),
            PixelRect {
                x0: 0,
                y0: 2,
                x1: 10,
                y1: 16
            }
        );
        assert_eq!(
            only_rect(block_element('▆', bounds)),
            PixelRect {
                x0: 0,
                y0: 4,
                x1: 10,
                y1: 16
            }
        );
        assert_eq!(
            only_rect(block_element('▅', bounds)),
            PixelRect {
                x0: 0,
                y0: 6,
                x1: 10,
                y1: 16
            }
        );
        assert_eq!(
            only_rect(block_element('▄', bounds)),
            PixelRect {
                x0: 0,
                y0: 8,
                x1: 10,
                y1: 16
            }
        );
        assert_eq!(
            only_rect(block_element('▃', bounds)),
            PixelRect {
                x0: 0,
                y0: 10,
                x1: 10,
                y1: 16
            }
        );
        assert_eq!(
            only_rect(block_element('▂', bounds)),
            PixelRect {
                x0: 0,
                y0: 12,
                x1: 10,
                y1: 16
            }
        );
        assert_eq!(
            only_rect(block_element('▁', bounds)),
            PixelRect {
                x0: 0,
                y0: 14,
                x1: 10,
                y1: 16
            }
        );
        assert_eq!(only_rect(block_element('█', bounds)), bounds);
    }

    #[test]
    fn left_and_right_eighths_use_consistent_split_lines() {
        let bounds = PixelRect {
            x0: 0,
            y0: 0,
            x1: 8,
            y1: 16,
        };
        for (ch, split) in [
            ('▏', 1),
            ('▎', 2),
            ('▍', 3),
            ('▌', 4),
            ('▋', 5),
            ('▊', 6),
            ('▉', 7),
        ] {
            assert_eq!(
                only_rect(block_element(ch, bounds)),
                PixelRect {
                    x0: 0,
                    y0: 0,
                    x1: split,
                    y1: 16
                },
                "left block {ch:?}"
            );
        }
        assert_eq!(
            only_rect(block_element('▐', bounds)),
            PixelRect {
                x0: 4,
                y0: 0,
                x1: 8,
                y1: 16
            }
        );
        assert_eq!(
            only_rect(block_element('▕', bounds)),
            PixelRect {
                x0: 7,
                y0: 0,
                x1: 8,
                y1: 16
            }
        );
    }

    #[test]
    fn quadrants_tile_cell_flush_at_shared_midlines() {
        for (w, h, xm, ym) in [(10, 20, 5, 10), (9, 17, 5, 9), (27, 54, 14, 27)] {
            let bounds = PixelRect {
                x0: 0,
                y0: 0,
                x1: w,
                y1: h,
            };
            let ul = PixelRect {
                x0: 0,
                y0: 0,
                x1: xm,
                y1: ym,
            };
            let ur = PixelRect {
                x0: xm,
                y0: 0,
                x1: w,
                y1: ym,
            };
            let ll = PixelRect {
                x0: 0,
                y0: ym,
                x1: xm,
                y1: h,
            };
            let lr = PixelRect {
                x0: xm,
                y0: ym,
                x1: w,
                y1: h,
            };
            assert_eq!(only_rect(block_element('▘', bounds)), ul);
            assert_eq!(only_rect(block_element('▝', bounds)), ur);
            assert_eq!(only_rect(block_element('▖', bounds)), ll);
            assert_eq!(only_rect(block_element('▗', bounds)), lr);

            // Three-quadrant and diagonal characters tile without overlap.
            for ch in ['▙', '▚', '▛', '▜', '▞', '▟'] {
                let Some(BlockElement::Rects(rects)) = block_element(ch, bounds) else {
                    panic!("expected rects for {ch:?}");
                };
                let rs: Vec<PixelRect> = rects.into_iter().flatten().collect();
                assert!(!rs.is_empty(), "missing rects for {ch:?}");
                for r in &rs {
                    assert!(
                        r.x0 >= bounds.x0 && r.x1 <= bounds.x1,
                        "{ch:?} x out of bounds"
                    );
                    assert!(
                        r.y0 >= bounds.y0 && r.y1 <= bounds.y1,
                        "{ch:?} y out of bounds"
                    );
                    assert!(r.x0 < r.x1 && r.y0 < r.y1, "{ch:?} degenerate rect");
                }
                if let [a, b] = rs.as_slice() {
                    let overlap_x = a.x0 < b.x1 && b.x0 < a.x1;
                    let overlap_y = a.y0 < b.y1 && b.y0 < a.y1;
                    assert!(!(overlap_x && overlap_y), "{ch:?} rects overlap");
                }
            }
        }
    }

    #[test]
    fn composite_quadrants_cover_exact_quadrants_and_total_area() {
        let bounds = PixelRect {
            x0: 0,
            y0: 0,
            x1: 10,
            y1: 20,
        };
        // Sample points inside upper-left, upper-right, lower-left, lower-right.
        let samples = [(2, 5), (7, 5), (2, 15), (7, 15)];
        let cases: &[(char, [bool; 4])] = &[
            ('▘', [true, false, false, false]),
            ('▝', [false, true, false, false]),
            ('▖', [false, false, true, false]),
            ('▗', [false, false, false, true]),
            ('▙', [true, false, true, true]),
            ('▚', [true, false, false, true]),
            ('▛', [true, true, true, false]),
            ('▜', [true, true, false, true]),
            ('▞', [false, true, true, false]),
            ('▟', [false, true, true, true]),
        ];
        for &(ch, want) in cases {
            let Some(BlockElement::Rects(rects)) = block_element(ch, bounds) else {
                panic!("expected rects for {ch:?}");
            };
            let rs: Vec<PixelRect> = rects.into_iter().flatten().collect();
            for (i, &(sx, sy)) in samples.iter().enumerate() {
                let covered = rs
                    .iter()
                    .any(|r| r.x0 <= sx && sx < r.x1 && r.y0 <= sy && sy < r.y1);
                assert_eq!(covered, want[i], "quadrant {i} mismatch for {ch:?}");
            }
            let area: i32 = rs.iter().map(|r| (r.x1 - r.x0) * (r.y1 - r.y0)).sum();
            assert_eq!(
                area,
                want.iter().filter(|b| **b).count() as i32 * 50,
                "area for {ch:?}"
            );
        }
    }

    #[test]
    fn every_block_element_codepoint_is_handled_geometrically() {
        let bounds = PixelRect {
            x0: 4,
            y0: 8,
            x1: 13,
            y1: 29,
        };
        for cp in 0x2580u32..=0x259f {
            let ch = char::from_u32(cp).unwrap();
            assert!(block_element(ch, bounds).is_some(), "unhandled U+{cp:04X}");
        }
        assert_eq!(block_element('░', bounds), Some(BlockElement::Shade(1)));
        assert_eq!(block_element('▒', bounds), Some(BlockElement::Shade(2)));
        assert_eq!(block_element('▓', bounds), Some(BlockElement::Shade(3)));
        assert_eq!(block_element('A', bounds), None);
        assert_eq!(block_element('─', bounds), None);
        assert_eq!(block_element('■', bounds), None);
    }

    #[test]
    fn shade_blending_keeps_opaque_alpha_and_avoids_dark_fringes() {
        let fg = [0.4, 0.6, 0.8, 1.0];
        let bg = [0.1, 0.2, 0.3, 1.0];
        for (fraction, ch) in [(0.25, '░'), (0.5, '▒'), (0.75, '▓')] {
            let out = blend_shade(fg, bg, fraction);
            assert_eq!(out[3], 1.0, "{ch:?} must stay opaque over an opaque cell");
            for i in 0..3 {
                let expected = fg[i] * fraction + bg[i] * (1.0 - fraction);
                assert!((out[i] - expected).abs() < 1e-6, "{ch:?} channel {i}");
                assert!(
                    out[i] >= bg[i].min(fg[i]) - 1e-6,
                    "{ch:?} must not darken below both inputs"
                );
            }
        }
        // Transparent cell background: result alpha equals coverage, straight
        // RGB stays pure foreground (no premultiplication darkening).
        let over_transparent = blend_shade(fg, [0.0, 0.0, 0.0, 0.0], 0.5);
        assert!((over_transparent[3] - 0.5).abs() < 1e-6);
        for i in 0..3 {
            assert!((over_transparent[i] - fg[i]).abs() < 1e-6);
        }
    }
}
