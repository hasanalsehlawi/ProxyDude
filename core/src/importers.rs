//! Imports sessions saved by Charles Proxy and Proxyman.
//!
//! Layouts were taken from public descriptions of the formats, not from the vendors' specs:
//! * Charles `.chlz`: ZIP of `<n>-meta.json` plus optional `<n>-req.*` and `<n>-res.*` bodies.
//! * Charles `.chlsj`: a JSON array of transactions.
//! * Proxyman `.proxymanlogv2`: ZIP of `request_<n>` JSON files with base64 bodies.
use crate::flow::{Flow, Headers, State, inflate};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde_json::Value;
use std::io::{Cursor, Read};
use zip::ZipArchive;

const MAX_ENTRIES: usize = 100_000;
const MAX_ENTRY: u64 = 64 * 1024 * 1024;
const MAX_TOTAL: u64 = 1024 * 1024 * 1024;

/// Reads a binary or JSON-array session; the caller handles ProxyDude and HAR JSON.
pub fn parse(bytes: &[u8]) -> Result<Vec<Flow>, String> {
    if bytes.starts_with(b"PK\x03\x04") {
        return archive(bytes);
    }
    if bytes.starts_with(&[0xAC, 0xED]) {
        return Err("This is a Charles .chls binary session, which can't be read. In Charles use File > Export Session and pick JSON Session File or Charles Session (.chlz).".into());
    }
    if bytes.starts_with(b"bplist") {
        return Err("This is an older binary Proxyman log, which can't be read. Export it from Proxyman as HAR or .proxymanlogv2 and open that.".into());
    }
    let text = bytes.iter().position(|b| !b.is_ascii_whitespace()).map(|i| bytes[i]);
    match text {
        Some(b'[') => charles_json(&serde_json::from_slice(bytes).map_err(|e| e.to_string())?),
        Some(b'<') => Err("Charles XML sessions aren't supported. Export from Charles as JSON Session File or .chlz.".into()),
        _ => Err("Unrecognised file. Supported: .proxydude, .har, Charles .chlz and .chlsj, Proxyman .proxymanlogv2.".into()),
    }
}

fn archive(bytes: &[u8]) -> Result<Vec<Flow>, String> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("not a valid archive: {e}"))?;
    if zip.len() > MAX_ENTRIES {
        return Err("archive has too many entries".into());
    }
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut total = 0;
    for i in 0..zip.len() {
        let file = zip.by_index(i).map_err(|e| e.to_string())?;
        if file.is_dir() {
            continue;
        }
        let name = file.name().rsplit('/').next().unwrap_or_default().to_string();
        let mut data = Vec::new();
        file.take(MAX_ENTRY + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
        total += data.len() as u64;
        if data.len() as u64 > MAX_ENTRY || total > MAX_TOTAL {
            return Err("archive is too large".into());
        }
        files.push((name, data));
    }
    if files.iter().any(|(n, _)| n.starts_with("request_")) {
        proxyman(&files)
    } else if files.iter().any(|(n, _)| n.ends_with("-meta.json")) {
        Ok(chlz(&files))
    } else {
        Err("This archive isn't a Charles .chlz or Proxyman log.".into())
    }
}

fn first<'a>(v: &'a Value, keys: &[&str]) -> &'a Value {
    keys.iter().map(|k| &v[*k]).find(|x| !x.is_null()).unwrap_or(&Value::Null)
}

/// "major.minor", `{major, minor}`, `{name}` or a plain string.
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Object(_) => ["name", "value", "rawValue", "phrase"]
            .iter()
            .find_map(|k| v[*k].as_str())
            .unwrap_or_default()
            .to_string(),
        _ => String::new(),
    }
}

fn status_of(v: &Value) -> Option<u16> {
    let code = if v.is_object() { &v["code"] } else { v };
    code.as_u64().or_else(|| code.as_str()?.trim().parse().ok()).and_then(|c| u16::try_from(c).ok())
}

fn url_of(scheme: &str, host: &str, port: Option<u64>, path: &str) -> String {
    if path.starts_with("http://") || path.starts_with("https://") {
        return path.to_string();
    }
    let default = if scheme == "http" { 80 } else { 443 };
    let port = port.filter(|p| *p != default && *p != 0).map(|p| format!(":{p}")).unwrap_or_default();
    let slash = if path.starts_with('/') || path.is_empty() { "" } else { "/" };
    format!("{scheme}://{host}{port}{slash}{path}")
}

pub(crate) fn finish(mut f: Flow, req: Vec<u8>, res: Vec<u8>) -> Flow {
    // Other tools may store a body already decompressed; its header would then be wrong.
    for (headers, body) in [(&mut f.req_headers, &req), (&mut f.res_headers, &res)] {
        if matches!(inflate(body, headers), (out, false) if out.is_empty()) {
            headers.retain(|(name, _)| !name.eq_ignore_ascii_case("content-encoding"));
        }
    }
    f.set_req_body(req);
    f.size = res.len();
    f.set_res_body(res);
    f
}

// ---- Proxyman ----

fn proxyman_headers(block: &Value) -> Headers {
    block["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["isEnabled"].as_bool().unwrap_or(true))
        .filter_map(|e| Some((e["key"]["name"].as_str()?.to_string(), e["value"].as_str().unwrap_or_default().to_string())))
        .collect()
}

fn base64_of(v: &Value) -> Vec<u8> {
    let s = v.as_str().unwrap_or_default().trim_end_matches('=');
    BASE64.decode(format!("{s}{}", &"===="[..(4 - s.len() % 4) % 4])).unwrap_or_default()
}

/// Why no entry was usable: counts and JSON error positions only, never captured values.
fn rejected(files: &[(String, Vec<u8>)]) -> String {
    let mut reasons = vec![format!("{} files in the archive", files.len())];
    for (i, (name, data)) in files.iter().filter(|(n, _)| n.starts_with("request_")).take(5).enumerate() {
        let index = name.split('_').nth(1).is_some_and(|n| n.trim().parse::<u64>().is_ok());
        let reason = match serde_json::from_slice::<Value>(data) {
            _ if !index => "its name has no number".to_string(),
            Err(e) => format!("invalid JSON ({:?}, line {}, column {})", e.classify(), e.line(), e.column()),
            Ok(v) if !v["request"].is_object() => "no \"request\" object".to_string(),
            Ok(_) => "usable".to_string(),
        };
        reasons.push(format!("entry {}: {} bytes, {reason}", i + 1, data.len()));
    }
    reasons.join("; ")
}

fn proxyman(files: &[(String, Vec<u8>)]) -> Result<Vec<Flow>, String> {
    let mut entries: Vec<(u64, &Vec<u8>)> = files
        .iter()
        // `request_<index>` or, in newer versions, `request_<index>_<id>`.
        .filter_map(|(n, d)| Some((n.strip_prefix("request_")?.split('_').next()?.trim().parse().ok()?, d)))
        .collect();
    entries.sort_by_key(|(n, _)| *n);
    let flows: Vec<Flow> = entries
        .into_iter()
        .filter_map(|(_, data)| serde_json::from_slice::<Value>(data).ok())
        .filter(|e| e["request"].is_object())
        .map(|e| {
            let (req, res) = (&e["request"], &e["response"]);
            let secure = req["isSSL"].as_bool().unwrap_or(req["scheme"] == "https");
            let host = req["host"].as_str().unwrap_or_default();
            let method = text_of(&req["method"]);
            let mut f = Flow {
                method: if method.is_empty() { "GET".into() } else { method },
                url: url_of(if secure { "https" } else { "http" }, host, req["port"].as_u64(), req["fullPath"].as_str().unwrap_or("/")),
                req_headers: proxyman_headers(&req["header"]),
                res_headers: proxyman_headers(&res["header"]),
                status: status_of(&res["status"]),
                state: if res.is_object() && !res["error"].is_null() { State::Error } else if res.is_object() { State::Done } else { State::Error },
                ..Flow::default()
            };
            if let Some(error) = res["error"].as_object() {
                f.error = error.get("localizedDescription").or(error.get("message")).and_then(Value::as_str).map(Into::into);
            }
            finish(f, base64_of(&req["bodyData"]), base64_of(&res["bodyData"]))
        })
        .collect();
    if flows.is_empty() {
        return Err(format!("No requests were found in this file ({}).", rejected(files)));
    }
    Ok(flows)
}

// ---- Charles ----

/// Milliseconds since the epoch from an ISO 8601 time with an offset.
pub(crate) fn iso_ms(s: &str) -> Option<u64> {
    let (date, rest) = s.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let (clock, offset) = match rest.rfind(['+', '-', 'Z']) {
        Some(i) if rest.as_bytes()[i] == b'Z' => (&rest[..i], 0),
        Some(i) => {
            let sign = if rest.as_bytes()[i] == b'-' { -1 } else { 1 };
            let o = rest[i + 1..].replace(':', "");
            let (h, mi) = (o.get(..2)?.parse::<i64>().ok()?, o.get(2..4).unwrap_or("0").parse::<i64>().ok()?);
            (&rest[..i], sign * (h * 60 + mi))
        }
        None => (rest, 0),
    };
    let (hms, frac) = clock.split_once('.').unwrap_or((clock, "0"));
    let mut t = hms.split(':').map(|p| p.parse::<i64>().ok());
    let (h, mi, sec) = (t.next()??, t.next()??, t.next()??);
    let millis: i64 = format!("{frac:0<3}").get(..3)?.parse().ok()?;
    let (y2, m2) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    let ms = ((days * 24 + h) * 60 + mi - offset) * 60 * 1000 + sec * 1000 + millis;
    u64::try_from(ms).ok()
}

fn charles_headers(block: &Value) -> Headers {
    block["headers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|h| Some((h["name"].as_str()?.to_string(), h["value"].as_str().unwrap_or_default().to_string())))
        .collect()
}

/// One Charles transaction; `.chlz` meta files and `.chlsj` entries share this shape.
fn transaction(t: &Value, req_body: Vec<u8>, res_body: Vec<u8>) -> Option<Flow> {
    let (req, res) = (&t["request"], &t["response"]);
    let line = req["header"]["firstLine"].as_str().unwrap_or_default();
    let mut parts = line.split_whitespace();
    let method = t["method"].as_str().or(parts.next()).filter(|m| !m.is_empty())?;
    let target = parts.next().unwrap_or_default();
    let scheme = first(t, &["scheme", "protocol"]).as_str().unwrap_or("https");
    let host = t["host"].as_str().unwrap_or_default();
    let path = match t["path"].as_str() {
        Some(p) => format!("{p}{}", t["query"].as_str().filter(|q| !q.is_empty()).map(|q| format!("?{q}")).unwrap_or_default()),
        None => target.to_string(),
    };
    let status = status_of(&res["status"]).or_else(|| status_of(&Value::from(res["header"]["firstLine"].as_str()?.split_whitespace().nth(1)?)));
    let has_response = res.is_object() && status.is_some();
    let mut f = Flow {
        method: method.to_string(),
        url: url_of(scheme, host, first(t, &["actualPort", "port"]).as_u64(), &path),
        req_headers: charles_headers(&req["header"]),
        res_headers: charles_headers(&res["header"]),
        status,
        time: t["times"]["start"].as_str().and_then(iso_ms).unwrap_or_default(),
        duration: t["durations"]["total"].as_u64(),
        state: if has_response { State::Done } else { State::Error },
        app: t["clientAddress"].as_str().map(Into::into),
        ..Flow::default()
    };
    if f.method == "CONNECT" {
        f.state = State::Tunnel;
    }
    f.server_ip = t["remoteAddress"].as_str().and_then(|a| a.rsplit('/').next()).map(Into::into);
    Some(finish(f, req_body, res_body))
}

fn chlz(files: &[(String, Vec<u8>)]) -> Vec<Flow> {
    let mut metas: Vec<(u64, &str)> = files
        .iter()
        .filter_map(|(n, _)| Some((n.strip_suffix("-meta.json")?.parse().ok()?, n.as_str())))
        .collect();
    metas.sort();
    let body = |index: u64, kind: &str| {
        let prefix = format!("{index}-{kind}.");
        files.iter().find(|(n, _)| n.starts_with(&prefix)).map(|(_, d)| d.clone()).unwrap_or_default()
    };
    metas
        .into_iter()
        .filter_map(|(i, name)| {
            let meta: Value = serde_json::from_slice(&files.iter().find(|(n, _)| n == name)?.1).ok()?;
            transaction(&meta, body(i, "req"), body(i, "res"))
        })
        .collect()
}

/// `.chlsj` bodies are `{text}` or `{encoded}` (base64).
fn charles_body(v: &Value) -> Vec<u8> {
    match v["encoded"].as_str() {
        Some(_) => base64_of(&v["encoded"]),
        None => v["text"].as_str().unwrap_or_default().as_bytes().to_vec(),
    }
}

fn charles_json(list: &Value) -> Result<Vec<Flow>, String> {
    let items = list.as_array().ok_or("not a Charles JSON session")?;
    let flows: Vec<Flow> = items
        .iter()
        .filter_map(|t| transaction(t, charles_body(&t["request"]["body"]), charles_body(&t["response"]["body"])))
        .collect();
    if flows.is_empty() && !items.is_empty() {
        return Err("not a Charles JSON session".into());
    }
    Ok(flows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::{decode_body, decode_bytes};
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut z = ZipWriter::new(Cursor::new(Vec::new()));
        for (n, d) in files {
            z.start_file(*n, SimpleFileOptions::default()).unwrap();
            z.write_all(d).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    #[test]
    fn reads_charles_chlz() {
        let meta = br#"{"method":"POST","scheme":"https","host":"x.com","actualPort":443,"path":"/a","query":"q=1",
          "times":{"start":"2024-02-29T01:00:00.123+01:00"},"durations":{"total":42},"remoteAddress":"x.com/1.2.3.4",
          "request":{"header":{"firstLine":"POST /a?q=1 HTTP/1.1","headers":[{"name":"Host","value":"x.com"}]}},
          "response":{"status":201,"header":{"firstLine":"HTTP/1.1 201 Created","headers":[{"name":"content-type","value":"text/plain"}]}}}"#;
        let bytes = zip_of(&[("1-meta.json", b"{bad"), ("0-meta.json", meta), ("0-req.dat", b"in"), ("0-res.txt", b"out")]);
        let flows = parse(&bytes).unwrap();
        assert_eq!(flows.len(), 1);
        let f = &flows[0];
        assert_eq!((f.method.as_str(), f.url.as_str(), f.status), ("POST", "https://x.com/a?q=1", Some(201)));
        assert_eq!((f.req_body.as_slice(), f.res_body.as_slice(), f.duration), (&b"in"[..], &b"out"[..], Some(42)));
        assert_eq!(f.time, 1_709_164_800_123);
        assert_eq!(f.server_ip.as_deref(), Some("1.2.3.4"));
    }

    #[test]
    fn reads_charles_json() {
        let json = br#"[{"method":"GET","scheme":"http","host":"a.io","actualPort":8080,"path":"/p","request":{"header":{"headers":[]},
          "body":{"text":"hi"}},"response":{"status":200,"header":{"headers":[]},"body":{"encoded":"b2s="}}}]"#;
        let f = &parse(json).unwrap()[0];
        assert_eq!((f.url.as_str(), f.req_body.as_slice(), f.res_body.as_slice()), ("http://a.io:8080/p", &b"hi"[..], &b"ok"[..]));
    }

    #[test]
    fn reads_proxyman_log() {
        let entry = br#"{"request":{"method":{"name":"GET"},"fullPath":"/v1?a=b","host":"api.dev","isSSL":true,"port":443,
          "header":{"entries":[{"key":{"name":"Accept"},"value":"*/*","isEnabled":true},{"key":{"name":"X"},"value":"off","isEnabled":false}]},
          "bodyData":"aGk"},"response":{"status":{"code":404,"phrase":"Not Found"},"header":{"entries":[]},"bodyData":"bm8="}}"#;
        let bytes = zip_of(&[("request_10_77", entry), ("request_2", entry), ("other", b"x")]);
        let flows = parse(&bytes).unwrap();
        assert_eq!(flows.len(), 2);
        let f = &flows[0];
        assert_eq!((f.url.as_str(), f.status, f.req_headers.len()), ("https://api.dev/v1?a=b", Some(404), 1));
        assert_eq!((f.req_body.as_slice(), f.res_body.as_slice()), (&b"hi"[..], &b"no"[..]));
    }

    #[test]
    fn reads_bodies_stored_decompressed() {
        let gzip = vec![("Content-Encoding".to_string(), "gzip".to_string())];
        for body in [&br#"{"a":1}"#[..], &b"\x89PNG\xff"[..]] {
            let flow = Flow { res_headers: gzip.clone(), ..Flow::default() };
            let flow = finish(flow, vec![], body.to_vec());
            assert!(flow.res_headers.is_empty());
            assert_eq!(decode_bytes(&flow.res_body, &flow.res_headers).as_deref(), Some(body));
        }
        // Saved earlier with the wrong header: still readable.
        assert_eq!(decode_body(br#"{"a":1}"#, &gzip).as_deref(), Some(r#"{"a":1}"#));
    }

    #[test]
    fn says_why_proxyman_entries_were_skipped() {
        let bytes = zip_of(&[("request_0_1", b"{secret"), ("request_1_2", br#"{"a":"secret"}"#)]);
        let error = parse(&bytes).err().unwrap();
        assert!(error.contains("invalid JSON") && error.contains("no \"request\" object"));
        assert!(!error.contains("secret"));
    }

    #[test]
    fn explains_unreadable_files() {
        assert!(parse(&[0xAC, 0xED, 0, 5]).err().unwrap().contains(".chls"));
        assert!(parse(b"<charles-session/>").err().unwrap().contains("XML"));
        assert!(parse(&zip_of(&[("a", b"x")])).err().unwrap().contains("isn't"));
    }
}
