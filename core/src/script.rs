//! User scripts: `onRequest(request)` and `onResponse(response, request)` in a sandboxed QuickJS.
//! The sandbox has no file or network access, and is limited in time and memory.
use crate::flow::{Edit, Headers};
use rquickjs::{CatchResultExt, Context, Runtime};
use serde_json::{Map, Value, json};
use std::time::{Duration, Instant};

const TIME_LIMIT: Duration = Duration::from_secs(2);
const MEMORY_LIMIT: usize = 64 * 1024 * 1024;

/// Headers as an object; repeated names become arrays.
pub fn header_object(headers: &Headers) -> Value {
    let mut map = Map::new();
    for (name, value) in headers {
        match map.entry(name.as_str()).or_insert(Value::Null) {
            slot @ Value::Null => *slot = json!(value),
            Value::Array(list) => list.push(json!(value)),
            slot => *slot = json!([slot.take(), value]),
        }
    }
    Value::Object(map)
}

fn header_pairs(object: &Map<String, Value>) -> Headers {
    let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), String::from);
    object
        .iter()
        .flat_map(|(name, value)| {
            let values = value
                .as_array()
                .map_or_else(|| vec![value], |list| list.iter().collect());
            values.into_iter().map(move |v| (name.clone(), text(v)))
        })
        .collect()
}

fn evaluate(code: &str, function: &str, args: &str) -> Result<String, String> {
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    runtime.set_memory_limit(MEMORY_LIMIT);
    let deadline = Instant::now() + TIME_LIMIT;
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() > deadline)));
    let context = Context::full(&runtime).map_err(|e| e.to_string())?;
    let literal = serde_json::to_string(args).map_err(|e| e.to_string())?;
    let call = format!(
        "typeof {function} === 'function' ? JSON.stringify({function}(...JSON.parse({literal})) ?? null) : 'null'"
    );
    context.with(|ctx| {
        ctx.eval::<(), _>(code)
            .catch(&ctx)
            .map_err(|e| e.to_string())?;
        ctx.eval::<String, _>(call)
            .catch(&ctx)
            .map_err(|e| e.to_string())
    })
}

/// Runs `function` if the script defines it. `None` means leave the message alone.
pub fn run(code: &str, function: &str, args: Value) -> Result<Option<Edit>, String> {
    let output = evaluate(code, function, &args.to_string())
        .map_err(|e| format!("script {function}: {e}"))?;
    let result: Value = serde_json::from_str(&output).map_err(|e| e.to_string())?;
    Ok(result.is_object().then(|| edit_of(&result)))
}

pub fn edit_of(message: &Value) -> Edit {
    let text = |key: &str| message[key].as_str().map(String::from);
    Edit {
        abort: false,
        method: text("method"),
        url: text("url"),
        status: message["status"]
            .as_u64()
            .and_then(|s| u16::try_from(s).ok()),
        headers: message["headers"].as_object().map(header_pairs),
        body: text("body"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_and_limits() {
        let edit = run(
            "function onRequest(r) { r.headers['x-a'] = ['1','2']; return r }",
            "onRequest",
            json!([{ "headers": {} }]),
        );
        assert_eq!(edit.unwrap().unwrap().headers.unwrap().len(), 2);
        assert!(run("", "onRequest", json!([{}])).unwrap().is_none());
        assert!(
            run(
                "function onRequest() { for (;;) {} }",
                "onRequest",
                json!([])
            )
            .is_err()
        );
    }
}
