use serde_json::{Map, Value};

/// Apply a JSON Merge Patch ([RFC 7396]) to `target`.
///
/// - A `null` in the patch deletes that key.
/// - Objects merge recursively. Everything else, arrays included, replaces.
/// - A patch that is not an object replaces `target` whole.
///
/// [RFC 7396]: https://datatracker.ietf.org/doc/html/rfc7396
///
/// ```
/// use serde_json::json;
///
/// let mut post = json!({"title": "Draft", "tags": ["a", "b"], "draft": true});
/// rufdb::json_merge_patch(&mut post, &json!({"title": "Final", "tags": ["c"], "draft": null}));
/// assert_eq!(post, json!({"title": "Final", "tags": ["c"]}));
/// ```
pub fn json_merge_patch(target: &mut Value, patch: &Value) {
    let Value::Object(patch) = patch else {
        *target = patch.clone();
        return;
    };
    let mut merged = match target.take() {
        Value::Object(object) => object,
        _ => Map::new(),
    };
    for (key, change) in patch {
        if change.is_null() {
            // Not `remove`: with serde_json's `preserve_order` that moves the
            // last key into the gap.
            merged.retain(|existing, _| existing != key);
        } else {
            json_merge_patch(merged.entry(key).or_insert(Value::Null), change);
        }
    }
    *target = Value::Object(merged);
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

    /// Even where there was no object to delete from.
    #[test]
    fn nested_nulls_are_never_stored() {
        assert_eq!(
            patched(&json!({"a": 1}), &json!({"a": {"b": null}})),
            json!({"a": {}})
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
