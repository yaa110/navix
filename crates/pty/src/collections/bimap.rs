use std::hash::Hash;

use rustc_hash::FxHashMap;

/// Maintains two hash map from K to V and vice versa.
#[derive(Debug, Default)]
pub struct BiHashMap<K, V>
where
    K: Hash + Eq + PartialEq + Clone,
    V: Hash + Eq + PartialEq + Clone,
{
    direct: FxHashMap<K, V>,
    reverse: FxHashMap<V, K>,
}

impl<K, V> BiHashMap<K, V>
where
    K: Hash + Eq + PartialEq + Clone,
    V: Hash + Eq + PartialEq + Clone,
{
    /// Creates a new device of [`BiHashMap`].
    pub fn new() -> Self {
        Self {
            direct: FxHashMap::default(),
            reverse: FxHashMap::default(),
        }
    }

    /// Returns the value associated with the key.
    pub fn get(&self, k: &K) -> Option<&V> {
        self.direct.get(k)
    }

    /// Performs a reverse lookup and returns the key associated with the value.
    pub fn lookup(&self, v: &V) -> Option<&K> {
        self.reverse.get(v)
    }

    /// returns the length of the map.
    pub fn len(&self) -> usize {
        self.direct.len()
    }

    /// returns true if the map is empty.
    pub fn is_empty(&self) -> bool {
        self.direct.is_empty()
    }

    /// Inserts a new pair of (k, v) into the maps.
    pub fn insert(&mut self, k: K, v: V) {
        if let Some(old_v) = self.direct.get(&k) {
            self.reverse.remove(old_v);
        }
        self.direct.insert(k.clone(), v.clone());
        self.reverse.insert(v, k);
    }

    /// Removes key and its associated value from the maps.
    pub fn remove(&mut self, k: &K) -> Option<V> {
        self.direct.remove(k).inspect(|v| {
            self.reverse.remove(v);
        })
    }
}
