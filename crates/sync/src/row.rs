//! A Supabase row as the sync engine sees it: columns in a fixed order, and
//! one way of writing it as text, so the same row always hashes the same.
//!
//! Why not just `serde_json::to_string`:
//! - **Order.** `serde_json`'s map sorts keys; the web's rows keep the
//!   mapper's column order, and `matches_base` relies on removing the
//!   *newest* columns from the end (`lib/merge.ts`). A `Row` is an ordered
//!   list of columns.
//! - **Numbers.** PostgREST returns `90` for a whole number while a value
//!   built from an `f64` prints as `90.0`. If those hashed differently,
//!   every server row would look edited. Numbers are written the way
//!   JavaScript's `JSON.stringify` writes them: whole numbers bare.

use serde_json::Value;

/// One row: `(column, value)` pairs in mapper order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row(pub Vec<(String, Value)>);

impl Row {
    pub fn new() -> Self {
        Self(Vec::new())
    }

    /// Append a column (builder style, for the mappers).
    pub fn col(mut self, name: &str, value: impl Into<Value>) -> Self {
        self.0.push((name.to_owned(), value.into()));
        self
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.iter().find(|(k, _)| k == name).map(|(_, v)| v)
    }

    /// The row's text, `JSON.stringify` style: what gets hashed.
    pub fn to_json(&self) -> String {
        let mut out = String::from("{");
        for (i, (k, v)) in self.0.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            write_string(&mut out, k);
            out.push(':');
            write_value(&mut out, v);
        }
        out.push('}');
        out
    }

    /// The row as a `serde_json` object, for sending.
    pub fn to_value(&self) -> Value {
        Value::Object(self.0.iter().cloned().collect())
    }
}

fn write_string(out: &mut String, s: &str) {
    // serde_json's string escaping matches JSON.stringify for every
    // character JSON.stringify escapes (quotes, backslash, controls).
    out.push_str(&serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into()));
}

/// A number as `JSON.stringify` writes it: whole values without a decimal
/// point. Values outside ±2^53 or with exponents keep Rust's shortest form,
/// which only differs from JavaScript's for numbers no planner field holds.
fn write_number(out: &mut String, n: &serde_json::Number) {
    if n.is_i64() || n.is_u64() {
        out.push_str(&n.to_string());
        return;
    }
    let f = n.as_f64().unwrap_or(0.0);
    if f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 {
        // In range and whole, so the cast is exact. -0 prints as 0, as in JS.
        out.push_str(&(f as i64).to_string());
    } else {
        out.push_str(&f.to_string());
    }
}

fn write_value(out: &mut String, v: &Value) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => write_number(out, n),
        Value::String(s) => write_string(out, s),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(out, item);
            }
            out.push(']');
        }
        // Nested objects (JSON columns) are written with sorted keys. That
        // differs from the web's insertion order, but the desktop only ever
        // compares its own hashes, and sorted is the same on every run.
        Value::Object(map) => {
            out.push('{');
            for (i, (k, item)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(out, k);
                out.push(':');
                write_value(out, item);
            }
            out.push('}');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn writes_like_json_stringify_in_column_order() {
        let row = Row::new()
            .col("id", "a")
            .col("title", "Lab \"one\"\n")
            .col("score", json!(90.0))
            .col("max", json!(17.5))
            .col("done", false)
            .col("days", json!([0, 2]))
            .col("due", Value::Null);
        assert_eq!(
            row.to_json(),
            r#"{"id":"a","title":"Lab \"one\"\n","score":90,"max":17.5,"done":false,"days":[0,2],"due":null}"#
        );
    }

    #[test]
    fn a_whole_float_and_an_integer_hash_the_same() {
        let a = Row::new().col("n", json!(90));
        let b = Row::new().col("n", json!(90.0));
        assert_eq!(a.to_json(), b.to_json());
        assert_eq!(Row::new().col("n", json!(-0.0)).to_json(), r#"{"n":0}"#);
    }

    #[test]
    fn to_value_and_get_see_the_same_columns() {
        let row = Row::new().col("id", "a").col("n", 1);
        assert_eq!(row.to_value(), json!({"id": "a", "n": 1}));
        assert_eq!(row.get("n"), Some(&json!(1)));
        assert_eq!(row.get("x"), None);
    }
}
