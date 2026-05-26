use crate::collections::BiHashMap;

#[test]
fn test_insert_and_get() {
    let mut map = BiHashMap::new();
    map.insert(1, "one");
    assert_eq!(map.get(&1), Some(&"one"));
    assert_eq!(map.lookup(&"one"), Some(&1));
}

#[test]
fn test_duplicate_insert() {
    let mut map = BiHashMap::new();
    map.insert(1, "one");
    map.insert(1, "uno");
    assert_eq!(map.get(&1), Some(&"uno"));
    assert_eq!(map.lookup(&"uno"), Some(&1));
    assert_eq!(map.lookup(&"one"), None);
}

#[test]
fn test_remove() {
    let mut map = BiHashMap::new();
    map.insert(1, "one");
    assert_eq!(map.remove(&1), Some("one"));
    assert_eq!(map.get(&1), None);
    assert_eq!(map.lookup(&"one"), None);
}

#[cfg(target_os = "linux")]
#[test]
fn test_len() {
    let mut map = BiHashMap::new();
    map.insert(1, "one");
    map.insert(2, "two");
    assert_eq!(map.len(), 2);
}
