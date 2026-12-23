use serde_json::{Value, json};

use super::*;

fn patched(text: &str, patch: &Value) -> Result<String, DoesNotFit> {
    let mut document = Document::new(text);
    document.apply(&patch.to_string())?;
    Ok(document.to_text().unwrap())
}

/// The text has the values, and is laid out like serde_json's.
fn check(text: &str, patch: &Value, expected: &Value) {
    let result = patched(text, patch).unwrap();
    assert_eq!(&serde_json::from_str::<Value>(&result).unwrap(), expected);
    let mut laid_out = String::new();
    lay_out(&result, 0, &mut laid_out).unwrap();
    assert_eq!(result, laid_out);
}

#[test]
fn operations_do_what_the_standard_says() {
    let text = r#"{"list": [1, 2, 3], "deep": {"a": {"b": [{}]}}, "a/b": 1, "m~n": 2, "": 3}"#;
    let before: Value = serde_json::from_str(text).unwrap();
    for (operation, pointer, value) in [
        ("add", "/list/0", json!(0)),
        ("add", "/list/3", json!([])),
        ("add", "/list/-", json!({"x": null})),
        ("replace", "/list/2", json!("three")),
        ("remove", "/list/1", Value::Null),
        ("add", "/new", json!({"k": [1]})),
        ("add", "/list", json!("not a list")),
        ("replace", "/deep/a/b/0", json!(1)),
        ("add", "/deep/a/b/0/c", json!(1)),
        ("remove", "/deep/a", Value::Null),
        ("replace", "/a~1b", json!(10)),
        ("replace", "/m~0n", json!(20)),
        ("replace", "/", json!(30)),
        ("add", "/k\"\\\n\u{e9}", json!("v\"\\\n\u{e9}")),
    ] {
        let mut expected = before.clone();
        let (parent, key) = pointer.rsplit_once('/').unwrap();
        let key = key.replace("~1", "/").replace("~0", "~");
        match expected.pointer_mut(parent).unwrap() {
            Value::Array(items) => {
                let at = key.parse().unwrap_or(items.len());
                match operation {
                    "add" => items.insert(at, value.clone()),
                    "replace" => items[at] = value.clone(),
                    _ => drop(items.remove(at)),
                }
            }
            Value::Object(members) if operation == "remove" => drop(members.remove(&key)),
            Value::Object(members) => drop(members.insert(key, value.clone())),
            _ => unreachable!(),
        }
        let mut patch = json!({"op": operation, "path": pointer});
        if operation != "remove" {
            patch["value"] = value;
        }
        check(text, &json!([patch]), &expected);
    }
}

#[test]
fn what_does_not_fit_is_refused() {
    let text = r#"{"list": [1], "n": 1}"#;
    for (operation, path) in [
        ("remove", "/list/1"),
        ("replace", "/list/1"),
        ("add", "/list/2"),
        ("add", "/list/01"),
        ("add", "/list/+0"),
        ("add", "/list/x"),
        ("replace", "/list/-"),
        ("remove", "/gone"),
        ("replace", "/gone"),
        ("add", "/gone/x"),
        ("add", "/n/x"),
        ("add", ""),
        ("add", "n"),
        ("move", "/n"),
    ] {
        let mut patch = json!({"op": operation, "path": path});
        if operation != "remove" {
            patch["value"] = json!(0);
        }
        assert_eq!(patched(text, &json!([patch])), Err(DoesNotFit), "{patch}");
    }
    for patch in [
        "",
        "{}",
        "[1]",
        "[{\"op\":\"add\",\"path\":\"/x\"}]",
        "[{}]",
        "[",
    ] {
        assert!(Document::new(text).apply(patch).is_err(), "{patch}");
    }
    let deep = "/a".repeat(MAX_PATH + 1);
    let mut nested = "1".to_owned();
    for _ in 0..=MAX_PATH {
        nested = format!("{{\"a\":{nested}}}");
    }
    let patch = json!([{"op": "replace", "path": deep, "value": 2}]);
    assert_eq!(patched(&nested, &patch), Err(DoesNotFit));
}

#[test]
fn order_and_spelling_stay() {
    let text = "{\"z\":1.0,\"a\":{\"y\":1E2,\"x\":[12345678901234567890.5]},\"m\":\"\\u00e9\"}";
    let patch = json!([
        {"op": "replace", "path": "/a/y", "value": 2},
        {"op": "add", "path": "/b", "value": 3},
    ]);
    let expected = "{\n  \"z\": 1.0,\n  \"a\": {\n    \"y\": 2,\n    \"x\": [\n      \
                    12345678901234567890.5\n    ]\n  },\n  \"m\": \"\\u00e9\",\n  \"b\": 3\n}";
    assert_eq!(patched(text, &patch).unwrap(), expected);
}

/// `JSON.parse` keeps the first place and the last value.
#[test]
fn a_name_that_occurs_twice_is_one_member() {
    let text = r#"{"a": 1, "b": 2, "\u0061": 3}"#;
    let patch = json!([{"op": "add", "path": "/c", "value": 4}]);
    let expected = "{\n  \"a\": 3,\n  \"b\": 2,\n  \"c\": 4\n}";
    assert_eq!(patched(text, &patch).unwrap(), expected);
    let patch = json!([{"op": "remove", "path": "/a"}]);
    assert_eq!(patched(text, &patch).unwrap(), "{\n  \"b\": 2\n}");
}

/// Many random changes, one after the other, compared with the same changes to
/// a `Value`.
#[test]
fn many_changes_add_up() {
    let mut random = {
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        move |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 16) as usize % below
        }
    };
    for _ in 0..20 {
        let mut expected = json!({"list": [], "map": {}});
        let start = expected.to_string();
        let mut document = Document::new(&start);
        for step in 0..600 {
            let value = match random(4) {
                0 => json!(step),
                1 => json!([step, {"k": "v"}]),
                2 => json!({"n": step, "deep": {"list": [1, 2]}}),
                _ => json!("text"),
            };
            let list = expected["list"].as_array_mut().unwrap();
            let patch = if random(2) == 0 {
                let at = random(list.len() + 1);
                match random(5) {
                    0 | 1 if at < list.len() => {
                        list.remove(at);
                        json!({"op": "remove", "path": format!("/list/{at}")})
                    }
                    2 if at < list.len() && list[at].is_object() => {
                        list[at]["n"] = value.clone();
                        json!({"op": "add", "path": format!("/list/{at}/n"), "value": value})
                    }
                    _ => {
                        list.insert(at, value.clone());
                        json!({"op": "add", "path": format!("/list/{at}"), "value": value})
                    }
                }
            } else {
                let map = expected["map"].as_object_mut().unwrap();
                let key = format!("key {}", random(60));
                let path = format!("/map/{key}");
                if map.contains_key(&key) && random(2) == 0 {
                    map.remove(&key);
                    json!({"op": "remove", "path": path})
                } else {
                    map.insert(key, value.clone());
                    json!({"op": "add", "path": path, "value": value})
                }
            };
            document.apply(&json!([patch]).to_string()).unwrap();
        }
        let text = document.to_text().unwrap();
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), expected);
    }
}
