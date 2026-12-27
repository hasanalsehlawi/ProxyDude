//! HAR 1.2 export and import.
use crate::{
    flow::{Flow, Headers, State, decode_bytes, header},
    importers::{finish, iso_ms},
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde_json::{Value, json};

fn pairs(headers: &Headers) -> Value {
    headers
        .iter()
        .map(|(name, value)| json!({ "name": name, "value": value }))
        .collect()
}

fn iso8601(ms: u64) -> String {
    // Howard Hinnant's civil-from-days algorithm.
    let (secs, days) = (ms / 1000, (ms / 86_400_000) as i64);
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        secs / 3600 % 24,
        secs / 60 % 60,
        secs % 60,
        ms % 1000
    )
}

fn content(body: &[u8], headers: &Headers) -> Value {
    let mime = header(headers, "content-type").unwrap_or_default();
    // HAR bodies are written without their content encoding, binary ones too.
    let bytes = decode_bytes(body, headers).unwrap_or_else(|| body.to_vec());
    match String::from_utf8(bytes) {
        Ok(text) => json!({ "size": text.len(), "mimeType": mime, "text": text }),
        Err(e) => {
            let bytes = e.as_bytes();
            json!({ "size": bytes.len(), "mimeType": mime, "text": BASE64.encode(bytes), "encoding": "base64" })
        }
    }
}

pub fn export(flows: &[Flow]) -> Value {
    let entries: Vec<Value> = flows
        .iter()
        .filter(|f| f.method != "CONNECT")
        .map(|f| {
            let time = f.duration.unwrap_or(0);
            json!({
                "startedDateTime": iso8601(f.time),
                "time": time,
                "request": {
                    "method": f.method, "url": f.url, "httpVersion": "HTTP/1.1", "cookies": [], "queryString": [],
                    "headers": pairs(&f.req_headers), "headersSize": -1, "bodySize": f.req_body.len(),
                    "postData": content(&f.req_body, &f.req_headers),
                },
                "response": {
                    "status": f.status.unwrap_or(0), "statusText": "", "httpVersion": "HTTP/1.1", "cookies": [],
                    "headers": pairs(&f.res_headers), "redirectURL": "", "headersSize": -1, "bodySize": f.size,
                    "content": content(&f.res_body, &f.res_headers),
                },
                "cache": {},
                "timings": { "send": 0, "wait": time, "receive": 0 },
            })
        })
        .collect();
    json!({ "log": { "version": "1.2", "creator": { "name": "ProxyDude", "version": env!("CARGO_PKG_VERSION") }, "entries": entries } })
}

fn headers_of(value: &Value) -> Headers {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    value
        .as_array()
        .into_iter()
        .flatten()
        .map(|h| (text(&h["name"]), text(&h["value"])))
        // HAR bodies are already decoded.
        // HTTP/2 pseudo-headers cannot be sent again.
        .filter(|(name, _)| !name.starts_with(':') && !name.eq_ignore_ascii_case("content-encoding"))
        .collect()
}

fn body_of(value: &Value) -> Vec<u8> {
    let text = value["text"].as_str().unwrap_or_default();
    match value["encoding"].as_str() {
        Some("base64") => BASE64.decode(text).unwrap_or_default(),
        _ => text.as_bytes().to_vec(),
    }
}

pub fn import(har: &Value) -> Result<Vec<Flow>, String> {
    let entries = har["log"]["entries"].as_array().ok_or("not a HAR file")?;
    Ok(entries
        .iter()
        .map(|e| {
            let (request, response) = (&e["request"], &e["response"]);
            let flow = Flow {
                time: e["startedDateTime"].as_str().and_then(iso_ms).unwrap_or_default(),
                method: request["method"].as_str().unwrap_or("GET").into(),
                url: request["url"].as_str().unwrap_or_default().into(),
                req_headers: headers_of(&request["headers"]),
                status: response["status"]
                    .as_u64()
                    .and_then(|s| u16::try_from(s).ok()),
                res_headers: headers_of(&response["headers"]),
                duration: e["time"].as_f64().map(|t| t as u64),
                state: State::Done,
                ..Flow::default()
            };
            finish(flow, body_of(&request["postData"]), body_of(&response["content"]))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        assert_eq!(super::iso8601(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            super::iso8601(1_709_164_800_123),
            "2024-02-29T00:00:00.123Z"
        );
    }
}
