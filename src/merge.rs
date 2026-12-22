//! JSON Merge Patch (RFC 7396).
//!
//! This lives in the core crate so that the Rust API, the C FFI layer, and both
//! language bindings share one implementation.

use serde_json::{Map, Value};

/// Apply a JSON Merge Patch ([RFC 7396]) to `target`, in place.
///
/// The semantics are the RFC's, not a deep merge:
///
/// - If `patch` is not an object, it *replaces* `target` outright.
/// - A `null` value in the patch deletes that key from the target.
/// - Objects merge recursively; every other type — arrays included — replaces
///   wholesale. Arrays are never merged element-wise.
/// - If a key's patch value is an object but the target's is not, the target's
///   value is first replaced by an empty object, then merged into.
///
/// [RFC 7396]: https://datatracker.ietf.org/doc/html/rfc7396
///
/// # Example
/// ```
/// use rufdb::json_merge_patch;
/// use serde_json::json;
///
/// let mut data = json!({"posts": [{"id": 1}], "title": "old", "stale": true});
/// json_merge_patch(&mut data, &json!({"title": "new", "stale": null}));
///
/// assert_eq!(data, json!({"posts": [{"id": 1}], "title": "new"}));
/// ```
pub fn json_merge_patch(target: &mut Value, patch: &Value) {
    merge_bounded(target, patch, 0);
}

/// The recursive half, carrying the current depth.
///
/// Recursion here is bounded for the same reason parsing is: `serde_json`'s own
/// structures are recursive, and blowing the stack aborts the process rather
/// than raising anything a caller could catch. Both bindings reach this with a
/// value they converted themselves, never via `parse_json`, so this is the only
/// guard on that path.
///
/// Past the limit the patch is applied as a wholesale replacement — the same
/// thing RFC 7396 does for any non-object patch. A merge that deep cannot be
/// expressed within the depth the database will store anyway.
fn merge_bounded(target: &mut Value, patch: &Value, depth: usize) {
    if depth >= crate::adapters::MAX_DEPTH {
        *target = patch.clone();
        return;
    }
    let Value::Object(patch_obj) = patch else {
        *target = patch.clone();
        return;
    };

    if !target.is_object() {
        *target = Value::Object(Map::new());
    }
    let Value::Object(target_obj) = target else {
        unreachable!("target was just replaced with an object if it was not one")
    };

    for (key, value) in patch_obj {
        if value.is_null() {
            target_obj.remove(key);
        } else if value.is_object() {
            let entry = target_obj
                .entry(key.clone())
                .or_insert_with(|| Value::Object(Map::new()));
            merge_bounded(entry, value, depth + 1);
        } else {
            target_obj.insert(key.clone(), value.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::json_merge_patch;
    use serde_json::{Value, json};

    fn patched(original: &Value, patch: &Value) -> Value {
        let mut got = original.clone();
        json_merge_patch(&mut got, patch);
        got
    }

    /// The complete example table from RFC 7396, Appendix A.
    #[test]
    fn rfc_7396_appendix_a() {
        let cases: [(Value, Value, Value); 15] = [
            (json!({"a":"b"}), json!({"a":"c"}), json!({"a":"c"})),
            (json!({"a":"b"}), json!({"b":"c"}), json!({"a":"b","b":"c"})),
            (json!({"a":"b"}), json!({"a":null}), json!({})),
            (
                json!({"a":"b","b":"c"}),
                json!({"a":null}),
                json!({"b":"c"}),
            ),
            (json!({"a":["b"]}), json!({"a":"c"}), json!({"a":"c"})),
            (json!({"a":"c"}), json!({"a":["b"]}), json!({"a":["b"]})),
            (
                json!({"a":{"b":"c"}}),
                json!({"a":{"b":"d","c":null}}),
                json!({"a":{"b":"d"}}),
            ),
            (json!({"a":[{"b":"c"}]}), json!({"a":[1]}), json!({"a":[1]})),
            (json!(["a", "b"]), json!(["c", "d"]), json!(["c", "d"])),
            (json!({"a":"b"}), json!(["c"]), json!(["c"])),
            (json!({"a":"foo"}), json!(null), json!(null)),
            (json!({"a":"foo"}), json!("bar"), json!("bar")),
            (json!({"e":null}), json!({"a":1}), json!({"e":null,"a":1})),
            (json!([1, 2]), json!({"a":"b","c":null}), json!({"a":"b"})),
            (
                json!({}),
                json!({"a":{"bb":{"ccc":null}}}),
                json!({"a":{"bb":{}}}),
            ),
        ];

        for (original, patch, want) in &cases {
            assert_eq!(
                &patched(original, patch),
                want,
                "{original} patched with {patch}"
            );
        }
    }

    #[test]
    fn object_patch_over_scalar_target_replaces_then_merges() {
        assert_eq!(
            patched(&json!({"a": 1}), &json!({"a": {"b": 2}})),
            json!({"a": {"b": 2}})
        );
    }

    #[test]
    fn deleting_an_absent_key_is_a_no_op() {
        assert_eq!(
            patched(&json!({"a": 1}), &json!({"b": null})),
            json!({"a": 1})
        );
    }

    #[test]
    fn empty_patch_leaves_target_untouched() {
        assert_eq!(
            patched(&json!({"a": [1, 2]}), &json!({})),
            json!({"a": [1, 2]})
        );
    }

    #[test]
    fn arrays_are_replaced_never_merged() {
        assert_eq!(
            patched(&json!({"a": [1, 2, 3]}), &json!({"a": [9]})),
            json!({"a": [9]})
        );
    }
}
