use std::ops::BitOr;

/// Represents I/O polling interests.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Interest(u64);

impl Interest {
    /// Read readiness interest.
    pub const READ: Interest = Interest(1);
    /// Write readiness interest.
    pub const WRITE: Interest = Interest(2);

    /// Checks if the current interest includes another.
    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for Interest {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Interest(self.0 | rhs.0)
    }
}
