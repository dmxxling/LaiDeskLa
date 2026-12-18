//! Small FIFO cache with a hard entry bound, used for extracted shell icon handles.

use std::collections::{HashMap, VecDeque};

#[cfg(windows)]
pub(crate) const ICON_CACHE_LIMIT: usize = 256;

#[derive(Clone)]
pub(crate) struct BoundedCache<V> {
    entries: HashMap<String, V>,
    insertion_order: VecDeque<String>,
    capacity: usize,
}

impl<V> BoundedCache<V> {
    #[cfg(windows)]
    pub(crate) fn new() -> Self {
        Self::with_capacity(ICON_CACHE_LIMIT)
    }

    fn with_capacity(capacity: usize) -> Self {
        Self {
            entries: HashMap::new(),
            insertion_order: VecDeque::new(),
            capacity: capacity.max(1),
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&V> {
        self.entries.get(key)
    }

    /// Insert/replace a value and return replaced or oldest evicted values to be dropped
    /// after the caller releases any surrounding lock.
    pub(crate) fn insert(&mut self, key: String, value: V) -> Vec<V> {
        let mut removed = Vec::new();
        if let Some(previous) = self.entries.insert(key.clone(), value) {
            removed.push(previous);
        } else {
            self.insertion_order.push_back(key);
        }
        while self.entries.len() > self.capacity {
            let Some(oldest) = self.insertion_order.pop_front() else {
                break;
            };
            if let Some(value) = self.entries.remove(&oldest) {
                removed.push(value);
            }
        }
        removed
    }

    pub(crate) fn clear(&mut self) -> Vec<V> {
        self.insertion_order.clear();
        self.entries.drain().map(|(_, value)| value).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::BoundedCache;

    #[test]
    fn cache_evicts_oldest_entry_at_capacity() {
        let mut cache = BoundedCache::with_capacity(2);
        cache.insert("a".to_owned(), 1);
        cache.insert("b".to_owned(), 2);
        let evicted = cache.insert("c".to_owned(), 3);
        assert_eq!(evicted, vec![1]);
        assert_eq!(cache.get("a"), None);
        assert_eq!(cache.get("b"), Some(&2));
        assert_eq!(cache.get("c"), Some(&3));
    }

    #[test]
    fn replacing_a_key_does_not_duplicate_it_in_the_eviction_queue() {
        let mut cache = BoundedCache::with_capacity(2);
        cache.insert("a".to_owned(), 1);
        assert_eq!(cache.insert("a".to_owned(), 10), vec![1]);
        cache.insert("b".to_owned(), 2);
        let evicted = cache.insert("c".to_owned(), 3);
        assert_eq!(evicted, vec![10]);
        assert_eq!(cache.get("b"), Some(&2));
        assert_eq!(cache.get("c"), Some(&3));
    }

    #[test]
    fn clear_returns_values_to_be_released_outside_the_cache_lock() {
        let mut cache = BoundedCache::with_capacity(3);
        cache.insert("a".to_owned(), 1);
        cache.insert("b".to_owned(), 2);
        let mut values = cache.clear();
        values.sort_unstable();
        assert_eq!(values, vec![1, 2]);
        assert!(cache.get("a").is_none());
    }
}
