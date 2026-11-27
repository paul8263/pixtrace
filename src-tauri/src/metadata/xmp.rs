use super::TextChunk;

const KEYS: &[&str] = &[
    "parameters",
    "prompt",
    "workflow",
    "invokeai_metadata",
    "comment",
    "description",
];

pub fn parse(packet: &[u8]) -> Vec<TextChunk> {
    let text = String::from_utf8_lossy(packet);
    let text = text.trim_start_matches('\u{feff}');
    let mut chunks = Vec::new();
    for key in KEYS {
        let value = find_attribute(text, key).or_else(|| find_element_text(text, key));
        let Some(value) = value else {
            continue;
        };
        let value = value.trim().to_string();
        if value.is_empty() {
            continue;
        }
        chunks.push(TextChunk {
            keyword: (*key).to_string(),
            value: value.into_bytes(),
        });
    }
    chunks
}

fn find_attribute(xml: &str, key: &str) -> Option<String> {
    let mut from = 0;
    while let Some(index) = find_ascii_ci(xml, key, from) {
        from = index + key.len();
        if !name_boundary(xml, index, key.len()) {
            continue;
        }
        let mut cursor = index + key.len();
        let bytes = xml.as_bytes();
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b'=' {
            continue;
        }
        cursor += 1;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() {
            return None;
        }
        let quote = bytes[cursor];
        if quote != b'"' && quote != b'\'' {
            continue;
        }
        cursor += 1;
        let end = bytes[cursor..].iter().position(|byte| *byte == quote)? + cursor;
        return Some(decode_entities(&xml[cursor..end]));
    }
    None
}

fn find_element_text(xml: &str, key: &str) -> Option<String> {
    let mut from = 0;
    while let Some(open) = xml[from..].find('<') {
        let start = from + open;
        let mut cursor = start + 1;
        if xml.as_bytes().get(cursor) == Some(&b'!') {
            from = cursor + 1;
            continue;
        }
        while cursor < xml.len() && xml.as_bytes()[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if xml.as_bytes().get(cursor) == Some(&b'/') {
            from = cursor + 1;
            continue;
        }
        let name_start = cursor;
        while cursor < xml.len() {
            let byte = xml.as_bytes()[cursor];
            if byte.is_ascii_whitespace() || byte == b'>' || byte == b'/' {
                break;
            }
            cursor += 1;
        }
        let name = &xml[name_start..cursor];
        if !element_name_matches(name, key) {
            from = cursor;
            continue;
        }
        let open_end = find_tag_end(xml, cursor)?;
        if xml.as_bytes().get(open_end.saturating_sub(1)) == Some(&b'/') {
            from = open_end + 1;
            continue;
        }
        let close_marker = format!("</{name}");
        let close_offset = find_ascii_ci(xml, &close_marker, open_end + 1)?;
        let inner = &xml[open_end + 1..close_offset];
        let inner = inner.replace("<![CDATA[", "").replace("]]>", "");
        return Some(decode_entities(&strip_tags(&inner)));
    }
    None
}

fn find_tag_end(xml: &str, from: usize) -> Option<usize> {
    let bytes = xml.as_bytes();
    let mut quote = None;
    let mut index = from;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(expected) = quote {
            if byte == expected {
                quote = None;
            }
        } else if byte == b'"' || byte == b'\'' {
            quote = Some(byte);
        } else if byte == b'>' {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn element_name_matches(name: &str, key: &str) -> bool {
    if name.eq_ignore_ascii_case("rdf:Description") {
        return false;
    }
    let short = name.rsplit(':').next().unwrap_or(name);
    short.eq_ignore_ascii_case(key)
}

fn name_boundary(xml: &str, index: usize, length: usize) -> bool {
    let bytes = xml.as_bytes();
    let before = index == 0 || {
        let byte = bytes[index - 1];
        byte.is_ascii_whitespace() || byte == b':' || byte == b'<'
    };
    let after_index = index + length;
    let after = after_index >= bytes.len() || {
        let byte = bytes[after_index];
        byte.is_ascii_whitespace() || byte == b'='
    };
    before && after
}

fn find_ascii_ci(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    let haystack = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() || from >= haystack.len() || haystack.len() < needle.len() {
        return None;
    }
    let mut index = from;
    while index + needle.len() <= haystack.len() {
        if haystack[index].eq_ignore_ascii_case(&needle[0])
            && haystack[index..index + needle.len()].eq_ignore_ascii_case(needle)
        {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn strip_tags(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut in_tag = false;
    for ch in text.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => output.push(ch),
            _ => {}
        }
    }
    output
}

fn decode_entities(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        output.push_str(&rest[..index]);
        let after = &rest[index + 1..];
        let Some(end) = after.find(';') else {
            output.push('&');
            rest = after;
            continue;
        };
        if end > 12 {
            output.push('&');
            rest = after;
            continue;
        }
        let entity = &after[..end];
        let Some(decoded) = decode_entity(entity) else {
            output.push('&');
            rest = after;
            continue;
        };
        output.push(decoded);
        rest = &after[end + 1..];
    }
    output.push_str(rest);
    output
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let value = entity.strip_prefix('#')?;
            let code =
                if let Some(hex) = value.strip_prefix('x').or_else(|| value.strip_prefix('X')) {
                    u32::from_str_radix(hex, 16).ok()?
                } else {
                    value.parse().ok()?
                };
            char::from_u32(code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_attributes_and_elements() {
        let packet = r#"<?xpacket begin=""?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
  <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
    <rdf:Description xmlns:pixtrace="https://pixtrace.local/schema/"
      pixtrace:parameters="masterpiece &amp; 1girl&#10;Negative prompt: lowres"/>
    <dc:description xmlns:dc="http://purl.org/dc/elements/1.1/">
      <rdf:Alt><rdf:li xml:lang="x-default">a prompt</rdf:li></rdf:Alt>
    </dc:description>
  </rdf:RDF>
</x:xmpmeta>"#;
        let chunks = parse(packet.as_bytes());
        let parameters = chunks
            .iter()
            .find(|chunk| chunk.keyword == "parameters")
            .expect("parameters");
        assert!(String::from_utf8_lossy(&parameters.value).contains("Negative prompt"));
        assert!(String::from_utf8_lossy(&parameters.value).contains("masterpiece & 1girl"));
        let description = chunks
            .iter()
            .find(|chunk| chunk.keyword == "description")
            .expect("description");
        assert_eq!(String::from_utf8_lossy(&description.value), "a prompt");
    }

    #[test]
    fn ignores_unrelated_properties() {
        let packet = r#"<rdf:Description xmp:CreatorTool="PixTrace"/>"#;
        assert!(parse(packet.as_bytes()).is_empty());
    }

    #[test]
    fn ignores_rdf_description_container() {
        let packet = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description><xmp:CreatorTool>PixTrace</xmp:CreatorTool></rdf:Description>
        </rdf:RDF>"#;
        assert!(parse(packet.as_bytes()).is_empty());
    }

    #[test]
    fn handles_gt_inside_attribute() {
        let packet = r#"<rdf:Description xmlns:pix="https://pixtrace.local/schema/"
            pix:prompt="a > b"/>"#;
        let chunks = parse(packet.as_bytes());
        assert_eq!(String::from_utf8_lossy(&chunks[0].value), "a > b");
    }
}
