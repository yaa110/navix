/// Defines the orientation of a node split.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Split {
    /// Horizontal split, creating top and bottom children.
    Vertical,
    /// Vertical split, creating left and right children.
    Horizontal,
}

/// Directions for navigating between adjacent nodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

impl Direction {
    pub(crate) fn index(self) -> usize {
        match self {
            Direction::Up => 0,
            Direction::Down => 1,
            Direction::Left => 2,
            Direction::Right => 3,
        }
    }
}
