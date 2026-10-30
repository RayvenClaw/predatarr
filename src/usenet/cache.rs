//! A least-recently-used cache bounded by total bytes, for decoded articles. Values are shared
//! (`Arc`), so a hit never copies the data; the cache only decides what to forget.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

struct Entry<V> {
    value: Arc<V>,
    weight: usize,
    tick: u64,
}

struct Inner<V> {
    map: HashMap<String, Entry<V>>,
    /// Recency order: the smallest tick is the next to go.
    order: BTreeMap<u64, String>,
    bytes: usize,
    tick: u64,
}

pub struct ByteLru<V> {
    inner: Mutex<Inner<V>>,
    cap: usize,
}

impl<V> ByteLru<V> {
    /// `cap` is the most total weight (bytes) kept.
    pub fn new(cap: usize) -> Self {
        ByteLru { inner: Mutex::new(Inner { map: HashMap::new(), order: BTreeMap::new(), bytes: 0, tick: 0 }), cap }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner<V>> {
        // A panic while holding the lock cannot leave the maps half-updated in a way that matters
        // for a cache: recover and carry on.
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The value for `key`, marking it most recently used.
    pub fn get(&self, key: &str) -> Option<Arc<V>> {
        let mut g = self.lock();
        g.tick = g.tick.saturating_add(1);
        let tick = g.tick;
        let (old, value) = {
            let e = g.map.get_mut(key)?;
            let old = e.tick;
            e.tick = tick;
            (old, Arc::clone(&e.value))
        };
        g.order.remove(&old);
        g.order.insert(tick, key.to_owned());
        Some(value)
    }

    /// Whether `key` is cached, without touching its recency.
    pub fn contains(&self, key: &str) -> bool {
        self.lock().map.contains_key(key)
    }

    /// Stores `value` with `weight` bytes. A value heavier than the whole cache is not stored.
    pub fn insert(&self, key: &str, value: Arc<V>, weight: usize) {
        if weight > self.cap {
            return;
        }
        let mut g = self.lock();
        if let Some(old) = g.map.remove(key) {
            g.order.remove(&old.tick);
            g.bytes = g.bytes.saturating_sub(old.weight);
        }
        while g.bytes.saturating_add(weight) > self.cap {
            let Some((&oldest, _)) = g.order.iter().next() else { break };
            if let Some(k) = g.order.remove(&oldest)
                && let Some(e) = g.map.remove(&k)
            {
                g.bytes = g.bytes.saturating_sub(e.weight);
            }
        }
        g.tick = g.tick.saturating_add(1);
        let tick = g.tick;
        g.order.insert(tick, key.to_owned());
        g.map.insert(key.to_owned(), Entry { value, weight, tick });
        g.bytes = g.bytes.saturating_add(weight);
    }

    /// The most weight the cache keeps.
    pub fn capacity(&self) -> usize {
        self.cap
    }

    pub fn bytes(&self) -> usize {
        self.lock().bytes
    }

    pub fn len(&self) -> usize {
        self.lock().map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&self) {
        let mut g = self.lock();
        g.map.clear();
        g.order.clear();
        g.bytes = 0;
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    fn put(c: &ByteLru<u32>, k: &str, w: usize) {
        c.insert(k, Arc::new(w as u32), w);
    }

    #[test]
    fn evicts_the_least_recently_used_first() {
        let c = ByteLru::new(100);
        put(&c, "a", 40);
        put(&c, "b", 40);
        assert!(c.get("a").is_some(), "touch a, so b is now the oldest");
        put(&c, "c", 40);
        assert!(c.contains("a") && c.contains("c") && !c.contains("b"));
        assert_eq!(c.bytes(), 80);
    }

    #[test]
    fn the_cap_always_holds_and_accounting_is_exact() {
        let c = ByteLru::new(1000);
        let mut s = 7u64;
        for i in 0..5000 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            put(&c, &format!("k{}", s % 50), (s % 300) as usize + 1);
            assert!(c.bytes() <= 1000, "step {i}");
        }
        let g = c.lock();
        assert_eq!(g.bytes, g.map.values().map(|e| e.weight).sum::<usize>());
        assert_eq!(g.map.len(), g.order.len());
    }

    #[test]
    fn replacing_a_key_updates_the_weight() {
        let c = ByteLru::new(100);
        put(&c, "a", 30);
        put(&c, "a", 50);
        assert_eq!((c.len(), c.bytes()), (1, 50));
    }

    #[test]
    fn a_value_larger_than_the_cache_is_not_stored() {
        let c = ByteLru::new(10);
        put(&c, "big", 11);
        assert!(c.is_empty());
        put(&c, "ok", 10);
        assert_eq!(c.bytes(), 10);
    }

    #[test]
    fn a_hit_shares_the_value() {
        let c = ByteLru::new(100);
        let v = Arc::new(5u32);
        c.insert("a", Arc::clone(&v), 10);
        assert!(Arc::ptr_eq(&c.get("a").unwrap(), &v));
        c.clear();
        assert!(c.get("a").is_none() && c.bytes() == 0);
    }
}
