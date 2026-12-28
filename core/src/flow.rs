use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{
    io::Read,
    time::{SystemTime, UNIX_EPOCH},
};

pub const BODY_LIMIT: usize = 16 * 1024 * 1024;
pub type Headers = Vec<(String, String)>;

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    Pending,
    Paused,
    Done,
    Error,
    Tunnel,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Flow {
    pub id: u64,
    pub time: u64,
    pub method: String,
    pub url: String,
    pub req_headers: Headers,
    #[serde(
        serialize_with = "serialize_body",
        deserialize_with = "deserialize_body"
    )]
    pub req_body: Vec<u8>,
    pub status: Option<u16>,
    pub res_headers: Headers,
    #[serde(
        serialize_with = "serialize_body",
        deserialize_with = "deserialize_body"
    )]
    pub res_body: Vec<u8>,
    pub size: usize,
    pub duration: Option<u64>,
    pub state: State,
    /// Name of the local process that made the request.
    pub app: Option<String>,
    /// Highlight colour chosen by the user.
    pub color: Option<String>,
    pub error: Option<String>,
    pub messages: Vec<Message>,
    #[serde(skip_deserializing)]
    pub paused: Option<Paused>,
    /// Decoded body sizes.
    pub req_size: usize,
    pub res_size: usize,
    /// Milliseconds from the start to the first response byte.
    pub latency: Option<u64>,
    /// Milliseconds until the request was handed to the server.
    pub req_ms: Option<u64>,
    pub server_ip: Option<String>,
    /// What changed the request or response: Mock, Map Local, Script...
    pub edits: Vec<String>,
    pub comment: String,
    /// File name this request was opened from; empty for live traffic.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub origin: String,
    /// GraphQL operation name.
    pub gql: Option<String>,
}

impl Flow {
    pub fn set_req_body(&mut self, body: Vec<u8>) {
        let decoded = decode_bytes(&body, &self.req_headers);
        self.req_size = decoded.as_ref().map_or(body.len(), Vec::len);
        self.gql = decoded.as_deref().and_then(operation_name);
        self.req_body = body;
    }

    pub fn set_res_body(&mut self, body: Vec<u8>) {
        self.res_size = decode_bytes(&body, &self.res_headers).map_or(body.len(), |b| b.len());
        self.res_body = body;
    }
}

/// The GraphQL operation name of a JSON request body, if it has one.
fn operation_name(body: &[u8]) -> Option<String> {
    if body.len() > 256 * 1024 || !body.trim_ascii_start().starts_with(b"{") {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let query = value.get("query")?.as_str()?;
    if let Some(name) = value.get("operationName").and_then(|n| n.as_str()).filter(|n| !n.is_empty()) {
        return Some(name.into());
    }
    let mut words = query.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty());
    let kind = words.next()?;
    matches!(kind, "query" | "mutation" | "subscription").then(|| words.next().map(String::from)).flatten()
}

/// One WebSocket frame.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub from_client: bool,
    pub time: u64,
    pub text: String,
}

#[derive(Clone, Serialize)]
pub struct Paused {
    pub phase: &'static str,
    pub method: String,
    pub url: String,
    pub status: Option<u16>,
    pub headers: Headers,
    pub body: Option<String>,
}

/// The user's answer to a breakpoint.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Edit {
    pub abort: bool,
    pub method: Option<String>,
    pub url: Option<String>,
    pub status: Option<u16>,
    pub headers: Option<Headers>,
    pub body: Option<String>,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub fn serialize_body<S: Serializer>(body: &[u8], s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&BASE64.encode(body))
}

pub fn deserialize_body<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
    BASE64
        .decode(String::deserialize(d)?)
        .map_err(serde::de::Error::custom)
}

pub fn header<'a>(headers: &'a Headers, name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

pub const COLORS: [&str; 6] = ["red", "orange", "yellow", "green", "blue", "purple"];

/// Body as text (decompressed), or `None` when it is binary.
pub fn decode_body(body: &[u8], headers: &Headers) -> Option<String> {
    String::from_utf8(decode_bytes(body, headers)?).ok()
}

/// Body with its content encoding removed. Text that is not really encoded, despite
/// the header (some servers and other tools' logs do this), is returned as it is.
/// A compressed body that was cut off gives the part that can be read.
pub fn decode_bytes(body: &[u8], headers: &Headers) -> Option<Vec<u8>> {
    let (mut out, whole) = inflate(body, headers);
    if whole {
        return Some(out);
    }
    if std::str::from_utf8(body).is_ok() {
        return Some(body.to_vec());
    }
    // Drop a character that the cut split in two.
    if let Err(e) = std::str::from_utf8(&out)
        && e.error_len().is_none()
    {
        let end = e.valid_up_to();
        out = out[..end].to_vec();
    }
    (!out.is_empty()).then_some(out)
}

/// Whether only the start of a compressed body could be read.
pub fn cut_short(body: &[u8], headers: &Headers) -> bool {
    let (out, whole) = inflate(body, headers);
    !whole && !out.is_empty() && std::str::from_utf8(body).is_err()
}

/// Decompresses as the headers say: what came out, and whether that is all of it.
pub(crate) fn inflate(body: &[u8], headers: &Headers) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    if body.is_empty() {
        return (out, true);
    }
    let reader: Box<dyn Read + '_> = match header(headers, "content-encoding") {
        Some("gzip") => Box::new(flate2::read::GzDecoder::new(body)),
        Some("deflate") => Box::new(flate2::read::ZlibDecoder::new(body)),
        Some("br") => Box::new(brotli::Decompressor::new(body, 4096)),
        Some("zstd") => match zstd::stream::read::Decoder::new(body) {
            Ok(decoder) => Box::new(decoder),
            Err(_) => return (out, false),
        },
        _ => Box::new(body),
    };
    let whole = reader.take(BODY_LIMIT as u64 * 4).read_to_end(&mut out).is_ok();
    (out, whole)
}

#[cfg(test)]
mod operation_tests {
    use super::operation_name;

    #[test]
    fn finds_the_graphql_operation() {
        assert_eq!(operation_name(br#"{"operationName":"GetUser","query":"{ a }"}"#).as_deref(), Some("GetUser"));
        assert_eq!(operation_name(br#"{"query":"mutation Save($a: Int) { save }"}"#).as_deref(), Some("Save"));
        assert_eq!(operation_name(br#"{"query":"{ anonymous }"}"#), None);
        assert_eq!(operation_name(b"not json"), None);
    }
}
