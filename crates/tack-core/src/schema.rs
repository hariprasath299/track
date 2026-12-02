//! Checks a tool's input against the tool's JSON schema.
//!
//! This module exists because a model can send any JSON at all as tool input.
//! Checking it first means a tool never sees input of the wrong shape, and the
//! model gets a message it can act on instead of a crash.

use serde_json::Value;
use thiserror::Error;

/// The first way an input failed its schema, phrased for the model.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct SchemaViolation(String);

/// Checks `input` against `schema`.
///
/// Supports the keywords tool schemas use: `type`, `properties`, `required`,
/// `additionalProperties: false`, `items`, and `enum`. Other keywords are
/// ignored, so an unsupported keyword never rejects valid input.
// ponytail: a subset of JSON Schema, enough for tack's own tools and for
// custom tools (whose parameters are flat and typed). Switch to the
// `jsonschema` crate if tools ever need `oneOf`, `pattern`, or `$ref`.
pub fn validate(schema: &Value, input: &Value) -> Result<(), SchemaViolation> {
    check(schema, input, "the input")
}

fn check(schema: &Value, value: &Value, at: &str) -> Result<(), SchemaViolation> {
    if let Some(expected) = schema.get("type").and_then(Value::as_str) {
        let matches = match expected {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "boolean" => value.is_boolean(),
            "integer" => value.is_i64() || value.is_u64(),
            "number" => value.is_number(),
            "null" => value.is_null(),
            _ => true,
        };
        if !matches {
            let actual = type_name(value);
            return fail(format!(
                "{at} must be of type {expected}, but it is {actual}"
            ));
        }
    }

    if let Some(allowed) = schema.get("enum").and_then(Value::as_array)
        && !allowed.contains(value)
    {
        let allowed = Value::Array(allowed.clone());
        return fail(format!("{at} must be one of {allowed}"));
    }

    if let Some(object) = value.as_object() {
        let required = schema.get("required").and_then(Value::as_array);
        for name in required.into_iter().flatten().filter_map(Value::as_str) {
            if !object.contains_key(name) {
                return fail(format!("{at} is missing the required property `{name}`"));
            }
        }
        let properties = schema.get("properties").and_then(Value::as_object);
        let closed = schema.get("additionalProperties") == Some(&Value::Bool(false));
        for (name, item) in object {
            match properties.and_then(|known| known.get(name)) {
                Some(item_schema) => check(item_schema, item, &format!("`{name}`"))?,
                None if closed => return fail(format!("{at} has an unknown property `{name}`")),
                None => {}
            }
        }
    }

    if let (Some(item_schema), Some(items)) = (schema.get("items"), value.as_array()) {
        for (index, item) in items.iter().enumerate() {
            check(item_schema, item, &format!("item {index} of {at}"))?;
        }
    }

    Ok(())
}

fn fail(message: String) -> Result<(), SchemaViolation> {
    Err(SchemaViolation(message))
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string" },
                "limit": { "type": "integer" },
                "mode": { "type": "string", "enum": ["fast", "slow"] },
                "tags": { "type": "array", "items": { "type": "string" } }
            },
            "required": ["path"],
            "additionalProperties": false
        })
    }

    fn reason(input: Value) -> String {
        validate(&schema(), &input)
            .expect_err("the input should be rejected")
            .to_string()
    }

    #[test]
    fn accepts_valid_input() {
        let input = json!({ "path": "a.txt", "limit": 3, "mode": "fast", "tags": ["x"] });
        assert_eq!(validate(&schema(), &input), Ok(()));
        assert_eq!(validate(&schema(), &json!({ "path": "a.txt" })), Ok(()));
    }

    #[test]
    fn rejects_each_kind_of_violation_with_a_reason() {
        assert_eq!(
            reason(json!("text")),
            "the input must be of type object, but it is a string"
        );
        assert_eq!(
            reason(json!({})),
            "the input is missing the required property `path`"
        );
        assert_eq!(
            reason(json!({ "path": 5 })),
            "`path` must be of type string, but it is a number"
        );
        assert_eq!(
            reason(json!({ "path": "a", "limit": 1.5 })),
            "`limit` must be of type integer, but it is a number"
        );
        assert_eq!(
            reason(json!({ "path": "a", "mode": "other" })),
            "`mode` must be one of [\"fast\",\"slow\"]"
        );
        assert_eq!(
            reason(json!({ "path": "a", "tags": ["x", 2] })),
            "item 1 of `tags` must be of type string, but it is a number"
        );
        assert_eq!(
            reason(json!({ "path": "a", "extra": true })),
            "the input has an unknown property `extra`"
        );
    }
}
