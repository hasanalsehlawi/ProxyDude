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

/// Body with its content encoding removed.
pub fn decode_bytes(body: &[u8], headers: &Headers) -> Option<Vec<u8>> {
    if body.is_empty() {
        return Some(Vec::new());
    }
    let reader: Box<dyn Read + '_> = match header(headers, "content-encoding") {
        Some("gzip") => Box::new(flate2::read::GzDecoder::new(body)),
        Some("deflate") => Box::new(flate2::read::ZlibDecoder::new(body)),
        Some("br") => Box::new(brotli::Decompressor::new(body, 4096)),
        Some("zstd") => Box::new(zstd::stream::read::Decoder::new(body).ok()?),
        _ => Box::new(body),
    };
    let mut out = Vec::new();
    reader
        .take(BODY_LIMIT as u64 * 4)
        .read_to_end(&mut out)
        .ok()?;
    Some(out)
}
