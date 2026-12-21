//! Protobuf shown without a schema: field numbers, with types guessed from the wire format.
use std::fmt::Write;

fn varint(data: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = data.split_first()?;
        *data = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(value);
        }
    }
    None
}

fn take<'a>(data: &mut &'a [u8], len: usize) -> Option<&'a [u8]> {
    let (head, rest) = data.split_at_checked(len)?;
    *data = rest;
    Some(head)
}

fn message(mut data: &[u8], depth: usize, out: &mut String) -> Option<()> {
    let pad = "  ".repeat(depth);
    while !data.is_empty() {
        let key = varint(&mut data)?;
        let field = key >> 3;
        if field == 0 {
            return None;
        }
        match key & 7 {
            0 => writeln!(out, "{pad}{field}: {}", varint(&mut data)?),
            1 => writeln!(
                out,
                "{pad}{field}: {}",
                u64::from_le_bytes(take(&mut data, 8)?.try_into().ok()?)
            ),
            5 => writeln!(
                out,
                "{pad}{field}: {}",
                u32::from_le_bytes(take(&mut data, 4)?.try_into().ok()?)
            ),
            2 => {
                let len = usize::try_from(varint(&mut data)?).ok()?;
                let bytes = take(&mut data, len)?;
                let text = std::str::from_utf8(bytes)
                    .ok()
                    .filter(|s| !s.chars().any(|c| c.is_control() && !c.is_whitespace()));
                let mut nested = String::new();
                match text {
                    Some(text) => writeln!(out, "{pad}{field}: {text:?}"),
                    None if depth < 16 && message(bytes, depth + 1, &mut nested).is_some() => {
                        writeln!(out, "{pad}{field} {{\n{nested}{pad}}}")
                    }
                    None => writeln!(
                        out,
                        "{pad}{field}: {}",
                        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
                    ),
                }
            }
            _ => return None,
        }
        .ok()?;
    }
    Some(())
}

/// `None` when the content type is not protobuf or the bytes do not parse.
pub fn decode(body: &[u8], content_type: &str) -> Option<String> {
    let mut out = String::new();
    if content_type.starts_with("application/grpc") {
        let mut data = body;
        while !data.is_empty() {
            let flag = take(&mut data, 1)?[0];
            let len = u32::from_be_bytes(take(&mut data, 4)?.try_into().ok()?) as usize;
            let frame = take(&mut data, len)?;
            if flag == 0 {
                message(frame, 0, &mut out)?;
            } else {
                writeln!(out, "(compressed or trailer frame, {len} bytes)").ok()?;
            }
            out.push('\n');
        }
    } else if content_type.contains("protobuf") {
        message(body, 0, &mut out)?;
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn decodes_nested_and_rejects_garbage() {
        let body = [
            0x08, 0x96, 0x01, 0x12, 0x02, b'h', b'i', 0x1a, 0x02, 0x08, 0x01,
        ];
        let text = super::decode(&body, "application/x-protobuf").unwrap();
        assert_eq!(text, "1: 150\n2: \"hi\"\n3 {\n  1: 1\n}\n");
        assert!(super::decode(&[0xff], "application/x-protobuf").is_none());
    }
}
