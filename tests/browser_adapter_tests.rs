//! Browser adapter tests — tests for WebStorage, LocalStorage, SessionStorage.
//!
//! Since we can't use real browser APIs in tests, we use a HashMap-based
//! mock storage backend, matching lowdb's approach of mocking localStorage.
#[cfg(feature = "browser")]
mod browser_tests {
    use rufdb::SyncAdapter;
    use rufdb::adapters::browser::{LocalStorage, SessionStorage, StorageBackend, WebStorage};
    use serde::{Deserialize, Serialize};
    use std::collections::HashMap;
    use std::sync::{Arc, RwLock};

    #[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
    struct TestData {
        a: i32,
    }

    /// Mock storage backend using a HashMap — equivalent to lowdb's test mock.
    struct MockStorage {
        data: Arc<RwLock<HashMap<String, String>>>,
    }

    impl MockStorage {
        fn new() -> Self {
            Self {
                data: Arc::new(RwLock::new(HashMap::new())),
            }
        }

        /// A second handle to the backing map. `WebStorage` takes ownership of
        /// the backend, so without this a test can only observe what it can
        /// read back — never what was actually stored.
        fn contents(&self) -> Arc<RwLock<HashMap<String, String>>> {
            Arc::clone(&self.data)
        }
    }

    impl StorageBackend for MockStorage {
        fn get_item(&self, key: &str) -> Option<String> {
            self.data.read().unwrap().get(key).cloned()
        }

        fn set_item(&self, key: &str, value: &str) {
            self.data
                .write()
                .unwrap()
                .insert(key.to_string(), value.to_string());
        }
    }

    #[test]
    fn web_storage_read_returns_none_when_key_missing() {
        let storage = MockStorage::new();
        let adapter = WebStorage::<TestData>::new("missing", storage);
        assert!(adapter.read().unwrap().is_none());
    }

    #[test]
    fn web_storage_write_and_read_roundtrip() {
        let storage = MockStorage::new();
        let adapter = WebStorage::new("key", storage);

        let data = TestData { a: 1 };
        adapter.write(&data).unwrap();

        let result = adapter.read().unwrap().unwrap();
        assert_eq!(result, data);
    }

    #[test]
    fn web_storage_uses_compact_json() {
        let storage = MockStorage::new();
        let stored = storage.contents();
        let adapter = WebStorage::new("key", storage);

        adapter.write(&TestData { a: 42 }).unwrap();

        // Inspect the raw stored string, not a round-trip: lowdb's WebStorage
        // uses `JSON.stringify(obj)` with no indent, unlike the file adapters
        // which pretty-print. A round-trip cannot tell the two apart.
        let raw = stored
            .read()
            .unwrap()
            .get("key")
            .cloned()
            .expect("adapter must store under the given key");
        assert_eq!(raw, r#"{"a":42}"#, "WebStorage must store compact JSON");
        assert!(
            !raw.contains('\n'),
            "compact JSON must not contain newlines"
        );
    }

    /// `to_string` has no depth limit, so a capped reader would refuse to read
    /// back what this adapter just wrote — the same asymmetry the file adapters
    /// had. Storage backends are the other place that pairing appears.
    #[test]
    fn deeply_nested_values_survive_a_round_trip() {
        use serde_json::Value;

        fn nest(depth: usize) -> Value {
            let mut value = Value::Null;
            for _ in 0..depth {
                let mut map = serde_json::Map::new();
                map.insert("a".to_string(), value);
                value = Value::Object(map);
            }
            value
        }

        let adapter = WebStorage::<Value>::new("deep", MockStorage::new());
        let document = nest(118);

        adapter.write(&document).expect("write should accept it");
        let read_back = adapter
            .read()
            .expect("written but unreadable")
            .expect("value must be present");
        assert_eq!(read_back, document, "118-deep value did not survive");
    }

    #[test]
    fn local_storage_convenience() {
        let storage = MockStorage::new();
        let adapter = LocalStorage::create::<TestData, _>("local-key", storage);

        let data = TestData { a: 10 };
        adapter.write(&data).unwrap();
        let result = adapter.read().unwrap().unwrap();
        assert_eq!(result, data);
    }

    #[test]
    fn session_storage_convenience() {
        let storage = MockStorage::new();
        let adapter = SessionStorage::create::<TestData, _>("session-key", storage);

        let data = TestData { a: 20 };
        adapter.write(&data).unwrap();
        let result = adapter.read().unwrap().unwrap();
        assert_eq!(result, data);
    }

    #[test]
    fn browser_preset_local_storage() {
        use rufdb::presets::local_storage_preset;

        let storage = MockStorage::new();
        let mut db = local_storage_preset("preset-key", TestData { a: 0 }, storage).unwrap();

        db.update(|d| d.a = 42).unwrap();
        assert_eq!(db.data, TestData { a: 42 });
    }

    #[test]
    fn browser_preset_session_storage() {
        use rufdb::presets::session_storage_preset;

        let storage = MockStorage::new();
        let mut db = session_storage_preset("preset-key", TestData { a: 0 }, storage).unwrap();

        db.update(|d| d.a = 99).unwrap();
        assert_eq!(db.data, TestData { a: 99 });
    }
}
