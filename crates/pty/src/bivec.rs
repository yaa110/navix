/// A bidirectional map mapping keys to values and values back to keys.
///
/// Both directions are injective — inserting a new `(k, v)` pair removes
/// any previous entry with the same key or the same value.
pub(crate) struct BiVec<K, V>(Vec<(K, V)>);

impl<K: Eq, V: Eq> BiVec<K, V> {
    pub fn new() -> Self {
        Self(Vec::new())
    }

    /// Looks up the value for a key.
    pub fn get(&self, k: &K) -> Option<&V> {
        self.0.iter().find(|(key, _)| key == k).map(|(_, v)| v)
    }

    /// Looks up the key for a value.
    pub fn lookup(&self, v: &V) -> Option<&K> {
        self.0.iter().find(|(_, val)| val == v).map(|(k, _)| k)
    }

    /// Inserts a key-value pair, removing any prior entry with the same key or value.
    pub fn insert(&mut self, k: K, v: V) {
        self.0.retain(|(ek, ev)| ek != &k && ev != &v);
        self.0.push((k, v));
    }

    /// Removes the entry for a key, returning the associated value.
    pub fn remove(&mut self, k: &K) -> Option<V> {
        self.0
            .iter()
            .position(|(key, _)| key == k)
            .map(|i| self.0.swap_remove(i).1)
    }
}
