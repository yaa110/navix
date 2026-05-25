use std::{collections::HashMap, hash::Hash};

pub(crate) struct BiHashMap<K, V>
where
    K: Hash + Eq + PartialEq + Clone,
    V: Hash + Eq + PartialEq + Clone,
{
    direct: HashMap<K, V>,
    reverse: HashMap<V, K>,
}

impl<K, V> BiHashMap<K, V>
where
    K: Hash + Eq + PartialEq + Clone,
    V: Hash + Eq + PartialEq + Clone,
{
    pub fn new() -> Self {
        Self {
            direct: HashMap::new(),
            reverse: HashMap::new(),
        }
    }

    pub fn get(&self, k: &K) -> Option<&V> {
        self.direct.get(k)
    }

    pub fn lookup(&self, v: &V) -> Option<&K> {
        self.reverse.get(v)
    }

    #[cfg(target_os = "linux")]
    pub fn len(&self) -> usize {
        self.direct.len()
    }

    pub fn insert(&mut self, k: K, v: V) {
        if let Some(old_v) = self.direct.get(&k) {
            self.reverse.remove(old_v);
        }
        self.direct.insert(k.clone(), v.clone());
        self.reverse.insert(v, k);
    }

    pub fn remove(&mut self, k: &K) -> Option<V> {
        self.direct.remove(k).inspect(|v| {
            self.reverse.remove(v);
        })
    }
}
