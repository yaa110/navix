use std::hash::Hash;

use rustc_hash::FxHashSet;

/// A set of items that should be eagerly processed on the next poll cycle,
/// bypassing OS event-driven readiness.
///
/// On macOS (kqueue) and Linux (epoll), data written by a child process
/// before its fd is registered with the driver may be missed due to edge-
/// triggered semantics. `PreemptSet` forces the event loop to attempt I/O
/// on these fds without waiting.
///
/// Items accumulated during one poll cycle are consumed via [`drain`] at
/// the start of the next, avoiding iterator-invalidation issues.
///
/// [`drain`]: Self::drain
pub(crate) struct PreemptSet<T> {
    set: FxHashSet<T>,
}

impl<T: Hash + Eq> PreemptSet<T> {
    /// Creates an empty `PreemptSet` with at least the specified capacity.
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            set: FxHashSet::with_capacity_and_hasher(capacity, Default::default()),
        }
    }

    /// Marks `item` for eager processing in the next poll cycle.
    pub fn mark(&mut self, item: T) {
        self.set.insert(item);
    }

    /// Removes `item` from the set.
    pub fn remove(&mut self, item: &T) -> bool {
        self.set.remove(item)
    }

    /// Drains all pending items into a vector for processing.
    ///
    /// The internal set is emptied while preserving its allocation.
    pub fn drain(&mut self) -> Vec<T> {
        self.set.drain().collect()
    }

    /// Returns `true` if the set has no pending items.
    pub fn is_empty(&self) -> bool {
        self.set.is_empty()
    }
}
