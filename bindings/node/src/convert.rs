//! Conversion between JavaScript values and `serde_json::Value`.
//!
//! napi can do this itself, and the binding used to let it. Its converter is
//! wrong in ways that matter for a database:
//!
//! - It recurses without a bound, so a ~1700-deep payload exhausted the native
//!   stack and V8 aborted the process. Not a JS exception — `try/catch` does
//!   not stop it, and the input can be an ordinary request body.
//! - It emits a `BigInt` for any integer outside ±(2^53−1), so a number written
//!   to the database came back as a value `JSON.stringify` refuses and
//!   arithmetic rejects.
//! - It enumerates with `for...in` semantics, so *inherited* enumerable
//!   properties were written into the database.
//! - It assigns result keys with `[[Set]]`, so a stored `"__proto__"` key was
//!   dropped from the data and installed as the returned object's prototype.
//! - It ignores `toJSON`, so `new Date()` was stored as `{}`.
//! - It has no cycle detection, so a self-referencing object recursed until
//!   the stack died.
//!
//! The rule here is that a value survives this binding exactly as it would
//! survive `JSON.parse(JSON.stringify(x))` — with one deliberate exception:
//! `NaN` and `Infinity` raise instead of becoming `null`, because silently
//! turning a number into `null` inside a database is worse than a refusal.

use napi::bindgen_prelude::*;
use napi::{JsValue, ValueType};
use rufdb::adapters::MAX_DEPTH;
use serde_json::{Map, Number, Value};

fn too_deep() -> Error {
    Error::new(
        Status::InvalidArg,
        format!("JSON nested deeper than the {MAX_DEPTH}-level limit"),
    )
}

/// True for values `JSON.stringify` skips: `undefined`, functions, symbols.
///
/// They are dropped from objects and become `null` in arrays, which is what the
/// two call sites below do with this.
fn is_skipped(kind: ValueType) -> bool {
    matches!(
        kind,
        ValueType::Undefined | ValueType::Function | ValueType::Symbol
    )
}

/// Convert a JavaScript value into JSON.
pub fn js_to_json<'a>(env: &Env, value: &Unknown<'a>) -> Result<Value> {
    js_to_json_inner(env, value, &mut Vec::new(), 0)
}

/// The recursive half, carrying the containers currently being converted.
///
/// `ancestors` is what makes a cycle a *cycle* rather than a depth failure.
/// The depth bound alone already stopped the crash, but it reported a
/// self-referencing object as "nested deeper than the 120-level limit" — which
/// sends the reader looking for deep nesting that does not exist.
/// `JSON.stringify` says "Converting circular structure to JSON" and Python's
/// binding says "Circular reference detected"; this now agrees with both.
///
/// Identity has to go through `strict_equals`: the same JS object can be
/// reached through several `napi_value` handles, so comparing handles would
/// miss real cycles.
fn js_to_json_inner<'a>(
    env: &Env,
    value: &Unknown<'a>,
    ancestors: &mut Vec<Unknown<'a>>,
    depth: usize,
) -> Result<Value> {
    if depth > MAX_DEPTH {
        return Err(too_deep());
    }

    match value.get_type()? {
        ValueType::Null | ValueType::Undefined => Ok(Value::Null),
        ValueType::Boolean => Ok(Value::Bool(bool::from_unknown(*value)?)),
        ValueType::Number => number_to_json(f64::from_unknown(*value)?),
        ValueType::String => Ok(Value::String(String::from_unknown(*value)?)),
        ValueType::BigInt => bigint_to_json(value),
        ValueType::Object => object_to_json(env, value, ancestors, depth),
        // A bare function or symbol has no JSON form. `JSON.stringify` returns
        // `undefined` for these at the top level rather than a document.
        ValueType::Function => Err(Error::new(
            Status::InvalidArg,
            "a function has no JSON representation",
        )),
        ValueType::Symbol => Err(Error::new(
            Status::InvalidArg,
            "a symbol has no JSON representation",
        )),
        other => Err(Error::new(
            Status::InvalidArg,
            format!("{other:?} has no JSON representation"),
        )),
    }
}

/// A JS number is a double; JSON distinguishes integers from floats.
///
/// Integral values are stored as integers, matching what `JSON.stringify`
/// prints. Without this, a timestamp or a large id landed in the file as
/// `5000000000.0`, which a Rust or Python consumer reading it as an integer
/// then rejected with "invalid type: floating point".
fn number_to_json(n: f64) -> Result<Value> {
    if !n.is_finite() {
        return Err(Error::new(
            Status::InvalidArg,
            format!("{n} has no JSON representation"),
        ));
    }
    if n.fract() == 0.0 {
        // `u64::MAX as f64` rounds up to 2^64, so `<` is the correct bound;
        // `i64::MIN as f64` is exactly -2^63, so `>=` is correct there.
        if n >= 0.0 && n < u64::MAX as f64 {
            return Ok(Value::Number((n as u64).into()));
        }
        if n < 0.0 && n >= i64::MIN as f64 {
            return Ok(Value::Number((n as i64).into()));
        }
    }
    Number::from_f64(n).map(Value::Number).ok_or_else(|| {
        Error::new(
            Status::InvalidArg,
            format!("{n} has no JSON representation"),
        )
    })
}

/// A `BigInt` wider than 64 bits has no JSON number form.
///
/// napi's converter fell back to `napi_coerce_to_string` here, so the value
/// silently changed type — a number field became a string field on disk, for
/// good. The Python binding raises `OverflowError` for the same input; this
/// matches it rather than corrupting the document.
fn bigint_to_json(value: &Unknown<'_>) -> Result<Value> {
    let big = BigInt::from_unknown(*value)?;
    let (as_i64, fits_i64) = big.get_i64();
    if fits_i64 {
        return Ok(Value::Number(as_i64.into()));
    }
    let (negative, as_u64, fits_u64) = big.get_u64();
    if fits_u64 && !negative {
        return Ok(Value::Number(as_u64.into()));
    }
    Err(Error::new(
        Status::InvalidArg,
        "BigInt is too large for JSON (exceeds 64 bits)",
    ))
}

fn object_to_json<'a>(
    env: &Env,
    value: &Unknown<'a>,
    ancestors: &mut Vec<Unknown<'a>>,
    depth: usize,
) -> Result<Value> {
    for ancestor in ancestors.iter() {
        if env.strict_equals(*ancestor, *value)? {
            return Err(Error::new(
                Status::InvalidArg,
                "Converting circular structure to JSON",
            ));
        }
    }

    let object = Object::from_unknown(*value)?;

    // Popped on every exit path below, including the error ones, so a failed
    // conversion does not leave a stale ancestor behind for the next call.
    ancestors.push(*value);
    let result = object_body(env, &object, ancestors, depth);
    ancestors.pop();
    result
}

fn object_body<'a>(
    env: &Env,
    object: &Object<'a>,
    ancestors: &mut Vec<Unknown<'a>>,
    depth: usize,
) -> Result<Value> {
    if object.is_array()? {
        let len = object.get_array_length()?;
        let mut items = Vec::with_capacity(len as usize);
        for i in 0..len {
            let element: Unknown<'_> = object.get_element(i)?;
            // `JSON.stringify` writes `null` for a hole or an unserializable
            // element rather than shortening the array.
            items.push(if is_skipped(element.get_type()?) {
                Value::Null
            } else {
                js_to_json_inner(env, &element, ancestors, depth + 1)?
            });
        }
        return Ok(Value::Array(items));
    }

    // `toJSON` first, exactly as `JSON.stringify` does — this is what makes
    // `new Date()` store its ISO string instead of `{}`.
    if let Some(replaced) = call_to_json(object)? {
        return js_to_json_inner(env, &replaced, ancestors, depth + 1);
    }

    // Own enumerable keys only. napi's `Object::keys` uses
    // `napi_get_property_names`, which is `for...in` and therefore walks the
    // prototype chain — an `Object.create(defaults)` silently gained the
    // defaults as stored keys.
    let mut map = Map::new();
    for key in own_enumerable_keys(object)? {
        let element: Unknown<'a> = object.get_named_property(&key)?;
        if is_skipped(element.get_type()?) {
            continue;
        }
        map.insert(key, js_to_json_inner(env, &element, ancestors, depth + 1)?);
    }
    Ok(Value::Object(map))
}

/// Invoke `toJSON()` if the object has a callable one.
fn call_to_json<'a>(object: &Object<'a>) -> Result<Option<Unknown<'a>>> {
    if !object.has_named_property("toJSON")? {
        return Ok(None);
    }
    let hook: Unknown<'a> = object.get_named_property("toJSON")?;
    if hook.get_type()? != ValueType::Function {
        return Ok(None);
    }
    let function = Function::<(), Unknown<'a>>::from_unknown(hook)?;
    Ok(Some(function.apply(*object, ())?))
}

fn own_enumerable_keys(object: &Object<'_>) -> Result<Vec<String>> {
    let names = object.get_all_property_names(
        KeyCollectionMode::OwnOnly,
        KeyFilter::Enumerable,
        KeyConversion::NumbersToStrings,
    )?;
    let len = names.get_array_length()?;
    let mut keys = Vec::with_capacity(len as usize);
    for i in 0..len {
        let key: Unknown<'_> = names.get_element(i)?;
        // Symbol keys have no JSON form; `JSON.stringify` ignores them.
        if key.get_type()? == ValueType::String {
            keys.push(String::from_unknown(key)?);
        }
    }
    Ok(keys)
}

/// Convert JSON into JavaScript, matching what `JSON.parse` would produce.
pub fn json_to_js<'a>(env: &'a Env, value: &Value, depth: usize) -> Result<Unknown<'a>> {
    if depth > MAX_DEPTH {
        return Err(too_deep());
    }
    let result = match value {
        Value::Null => Null.into_unknown(env)?,
        Value::Bool(b) => b.into_unknown(env)?,
        // Always a JS `number`, never a `BigInt`. napi emitted a `BigInt` past
        // ±(2^53−1), so a value that went in as a number came back as one
        // `JSON.stringify` throws on and arithmetic refuses to mix. `JSON.parse`
        // of the same file yields a number; so does this, losing precision in
        // exactly the same places.
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| Error::new(Status::GenericFailure, "number out of range"))?
            .into_unknown(env)?,
        Value::String(s) => s.as_str().into_unknown(env)?,
        Value::Array(items) => {
            let mut array = env.create_array(items.len() as u32)?;
            for (i, item) in items.iter().enumerate() {
                array.set(i as u32, json_to_js(env, item, depth + 1)?)?;
            }
            array.into_unknown(env)?
        }
        Value::Object(map) => {
            let mut object = Object::new(env)?;
            for (key, item) in map {
                let child = json_to_js(env, item, depth + 1)?;
                // Defined, not assigned. `[[Set]]` runs the
                // `Object.prototype.__proto__` setter, so a stored
                // `"__proto__"` key vanished from the data and became the
                // returned object's prototype instead — which then made
                // arbitrary property reads succeed on it.
                object.define_properties(&[Property::new()
                    .with_utf8_name(key)?
                    .with_value(&child)
                    .with_property_attributes(
                        PropertyAttributes::Writable
                            | PropertyAttributes::Enumerable
                            | PropertyAttributes::Configurable,
                    )])?;
            }
            object.into_unknown(env)?
        }
    };
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::number_to_json;
    use serde_json::json;

    /// A JS number is a double, so an integral one must still be stored as a
    /// JSON integer — otherwise a Rust or Python consumer reading the field as
    /// `u64` rejects it with "invalid type: floating point".
    #[test]
    fn integral_doubles_become_json_integers() {
        for (input, expected) in [
            (0.0, json!(0)),
            (42.0, json!(42)),
            (-7.0, json!(-7)),
            (4294967296.0, json!(4294967296u64)),
            (5000000000.0, json!(5000000000u64)),
            (9007199254740991.0, json!(9007199254740991u64)),
            (-9007199254740991.0, json!(-9007199254740991i64)),
            (9223372036854775808.0, json!(9223372036854775808u64)),
        ] {
            assert_eq!(number_to_json(input).unwrap(), expected, "for {input}");
        }
    }

    #[test]
    fn fractions_stay_floats() {
        for input in [1.5, 0.1, -2.25] {
            assert!(number_to_json(input).unwrap().is_f64(), "for {input}");
        }
    }

    /// Past `u64`/`i64` there is no integer to promote to, and `as` casts
    /// saturate rather than wrap — so the f64 has to stand.
    #[test]
    fn out_of_range_magnitudes_stay_floats() {
        for input in [1e20_f64, 1e30, -1e30, f64::MAX, -f64::MAX] {
            assert!(number_to_json(input).unwrap().is_f64(), "for {input:e}");
        }
        // 2^64 does not fit in u64 and must not wrap to 0.
        assert!(number_to_json(18446744073709551616.0).unwrap().is_f64());
    }

    /// `JSON.stringify` writes `null` here. Storing `null` where the caller
    /// meant a number silently corrupts the document, so this refuses instead.
    #[test]
    fn non_finite_numbers_are_refused() {
        for input in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(number_to_json(input).is_err(), "for {input}");
        }
    }
}
