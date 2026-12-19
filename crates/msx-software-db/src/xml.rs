//! Independently authored bounded XML reader for supplied metadata. It never resolves
//! DTDs, external entities or URLs; unsupported declarations fail closed.
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Start {
        name: String,
        attrs: BTreeMap<String, String>,
        empty: bool,
    },
    End(String),
    Text(String),
}

fn decode(text: &str) -> Result<String, String> {
    let mut result = String::new();
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        result.push_str(&rest[..index]);
        rest = &rest[index + 1..];
        let end = rest.find(';').ok_or("unterminated XML entity")?;
        let entity = &rest[..end];
        let character = match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = if let Some(hex) = entity.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16).map_err(|_| "invalid XML character")?
                } else if let Some(decimal) = entity.strip_prefix('#') {
                    decimal.parse().map_err(|_| "invalid XML character")?
                } else {
                    return Err("XML entity declarations are not supported".into());
                };
                char::from_u32(code)
                    .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
                    .ok_or("invalid XML character")?
            }
        };
        result.push(character);
        rest = &rest[end + 1..];
    }
    result.push_str(rest);
    if result.contains('\0') {
        return Err("NUL is not valid XML".into());
    }
    Ok(result)
}

fn name_end(text: &str) -> usize {
    text.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '.')))
        .unwrap_or(text.len())
}

pub fn events(input: &str) -> Result<Vec<Event>, String> {
    events_with_limit(input, 500_000)
}

fn push(events: &mut Vec<Event>, event: Event, limit: usize) -> Result<(), String> {
    if events.len() == limit {
        return Err("XML event limit exceeded".into());
    }
    events.push(event);
    Ok(())
}

fn events_with_limit(input: &str, limit: usize) -> Result<Vec<Event>, String> {
    if input.len() > 16 * 1024 * 1024 {
        return Err("XML exceeds 16 MiB input limit".into());
    }
    let mut events = Vec::new();
    let mut rest = input;
    let mut stack = Vec::new();
    while !rest.is_empty() {
        if let Some(comment) = rest.strip_prefix("<!--") {
            let end = comment.find("-->").ok_or("unterminated XML comment")?;
            rest = &comment[end + 3..];
            continue;
        }
        if let Some(pi) = rest.strip_prefix("<?") {
            let end = pi
                .find("?>")
                .ok_or("unterminated XML processing instruction")?;
            rest = &pi[end + 2..];
            continue;
        }
        if let Some(cdata) = rest.strip_prefix("<![CDATA[") {
            let end = cdata.find("]]>").ok_or("unterminated XML CDATA")?;
            if cdata[..end].contains('\0') {
                return Err("NUL is not valid XML".into());
            }
            push(&mut events, Event::Text(cdata[..end].to_owned()), limit)?;
            rest = &cdata[end + 3..];
            continue;
        }
        if rest.starts_with("<!DOCTYPE ") {
            let end = rest.find('>').ok_or("unterminated XML DOCTYPE")?;
            if rest[..end].contains(['[', '&']) {
                return Err("internal XML declarations forbidden".into());
            }
            rest = &rest[end + 1..];
            continue;
        }
        if rest.starts_with("<!") {
            return Err("unsupported XML declaration".into());
        }
        if let Some(closing) = rest.strip_prefix("</") {
            let end = closing.find('>').ok_or("unterminated XML closing tag")?;
            let name = closing[..end].trim();
            if name.is_empty()
                || name_end(name) != name.len()
                || stack.pop().as_deref() != Some(name)
            {
                return Err("mismatched XML closing tag".into());
            }
            push(&mut events, Event::End(name.into()), limit)?;
            rest = &closing[end + 1..];
            continue;
        }
        if let Some(mut tag) = rest.strip_prefix('<') {
            let length = name_end(tag);
            if length == 0 {
                return Err("invalid XML tag".into());
            }
            let name = tag[..length].to_owned();
            tag = &tag[length..];
            let mut attrs = BTreeMap::new();
            let empty;
            loop {
                tag = tag.trim_start();
                if let Some(tail) = tag.strip_prefix("/>") {
                    rest = tail;
                    empty = true;
                    break;
                }
                if let Some(tail) = tag.strip_prefix('>') {
                    rest = tail;
                    empty = false;
                    break;
                }
                let length = name_end(tag);
                if length == 0 {
                    return Err("invalid XML attribute".into());
                }
                let key = tag[..length].to_owned();
                tag = tag[length..].trim_start();
                tag = tag
                    .strip_prefix('=')
                    .ok_or("missing XML attribute equals")?
                    .trim_start();
                let quote = tag.chars().next().ok_or("missing XML attribute value")?;
                if quote != '\'' && quote != '"' {
                    return Err("unquoted XML attribute".into());
                }
                tag = &tag[1..];
                let end = tag.find(quote).ok_or("unterminated XML attribute")?;
                if tag[..end].contains('<') {
                    return Err("invalid XML attribute content".into());
                }
                let value = decode(&tag[..end])?;
                if attrs.insert(key, value).is_some() {
                    return Err("duplicate XML attribute".into());
                }
                tag = &tag[end + 1..];
            }
            if !empty {
                if stack.len() >= 32 {
                    return Err("XML nesting exceeds limit".into());
                }
                stack.push(name.clone());
            }
            push(&mut events, Event::Start { name, attrs, empty }, limit)?;
        } else {
            let length = rest.find('<').unwrap_or(rest.len());
            push(&mut events, Event::Text(decode(&rest[..length])?), limit)?;
            rest = &rest[length..];
        }
    }
    if !stack.is_empty() {
        return Err("unclosed XML elements".into());
    }
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_comments_and_entities_are_decoded_without_external_resolution() {
        let events = events("<?xml version='1.0'?><!DOCTYPE x SYSTEM 'never-open'><x a='&amp;&#x41;'><!-- > -->T&amp;E</x>").unwrap();
        assert_eq!(
            events[0],
            Event::Start {
                name: "x".into(),
                attrs: [("a".into(), "&A".into())].into(),
                empty: false
            }
        );
        assert_eq!(events[1], Event::Text("T&E".into()));
        assert_eq!(
            super::events("<notes><![CDATA[&unresolved;<literal>]]></notes>").unwrap()[1],
            Event::Text("&unresolved;<literal>".into())
        );
    }

    #[test]
    fn malformed_or_entity_expanding_documents_fail_closed() {
        for input in [
            "<a><b></a>",
            "<a x='1' x='2'/>",
            "<a>&evil;</a>",
            "<!DOCTYPE a [<!ENTITY evil 'x'>]><a/>",
            "<a>",
            "<a x='<bad'/>",
        ] {
            assert!(events(input).is_err(), "{input}");
        }
    }

    #[test]
    fn cdata_and_closing_elements_observe_the_same_event_budget() {
        assert!(events_with_limit("<x><![CDATA[]]><![CDATA[]]></x>", 2).is_err());
        assert!(events_with_limit("<x></x>", 1).is_err());
        assert_eq!(
            events_with_limit("<x><![CDATA[]]></x>", 3).unwrap().len(),
            3
        );
    }
}
