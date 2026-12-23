//! plex.tv's answer to a read of the account's privacy, in whichever form it answers:
//! JSON, whose top-level fields hold each opt-out as a boolean, or XML, whose `privacy`
//! element holds each as an attribute. The form is the one the answer's `Content-Type`
//! names, and where it names neither, the one its first byte that is not a space opens.

use lemonfiber_ports::http::Response;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use serde_json::Value;

use super::super::CONTENT_TYPE;
use super::OPT_OUTS;

/// The element plex.tv answers the account's privacy in, in XML.
const ROOT: &str = "privacy";

/// What plex.tv reads one opt-out back as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reading {
    /// Held.
    Held,
    /// Not held.
    NotHeld,
    /// A value that is neither.
    Neither,
    /// No value at all.
    Absent,
    /// An answer in neither form, or not well formed.
    Unreadable,
}

/// Each opt-out of `OPT_OUTS`, in its order, as `answer` reads it back.
pub(super) fn read(answer: &Response) -> [Reading; 2] {
    readable(answer).unwrap_or([Reading::Unreadable; 2])
}

/// Each opt-out as `answer` reads it back, where it is in either form and well formed.
fn readable(answer: &Response) -> Option<[Reading; 2]> {
    let named = answer.header(CONTENT_TYPE).map(str::to_ascii_lowercase);
    let in_json = match named.as_deref() {
        Some(form) if form.contains("json") => true,
        Some(form) if form.contains("xml") => false,
        _ => match answer.body.trim_start().as_bytes().first() {
            Some(b'{') => true,
            Some(b'<') => false,
            _ => return None,
        },
    };
    if in_json {
        json(&answer.body)
    } else {
        xml(answer.body.as_bytes())
    }
}

/// Each opt-out as the top-level field of its name holds it: `true` held, `false` not.
fn json(body: &str) -> Option<[Reading; 2]> {
    let privacy = serde_json::from_str::<Value>(body).ok()?;
    Some(OPT_OUTS.map(|name| {
        privacy
            .get(name)
            .map_or(Reading::Absent, |value| match value {
                Value::Bool(true) => Reading::Held,
                Value::Bool(false) => Reading::NotHeld,
                _ => Reading::Neither,
            })
    }))
}

/// Each opt-out as the attribute of its name on the one `privacy` element holds it, in a
/// document that is well formed; an attribute of any element inside it is not read.
fn xml(body: &[u8]) -> Option<[Reading; 2]> {
    let mut reader = Reader::from_reader(body);
    let mut buffer = Vec::new();
    let mut depth = 0_usize;
    let mut read = None;
    loop {
        match reader.read_event_into(&mut buffer).ok()? {
            Event::Start(element) => {
                if depth == 0 {
                    read = Some(rooted(read.is_some(), &element)?);
                }
                depth += 1;
            }
            Event::Empty(element) if depth == 0 => {
                read = Some(rooted(read.is_some(), &element)?);
            }
            Event::End(_) => depth = depth.saturating_sub(1),
            Event::Text(text) if depth == 0 && !text.iter().all(u8::is_ascii_whitespace) => {
                return None;
            }
            Event::Eof => return read.filter(|_| depth == 0),
            _ => {}
        }
        buffer.clear();
    }
}

/// Each opt-out as the root `element` holds it, where it is the first root and a
/// `privacy` element.
fn rooted(again: bool, element: &BytesStart<'_>) -> Option<[Reading; 2]> {
    if again || element.name().as_ref() != ROOT.as_bytes() {
        return None;
    }
    Some(OPT_OUTS.map(|name| attribute(element, name)))
}

/// The opt-out `name` as `element`'s attribute of that name holds it: `1` or `true` held,
/// `0` or `false` not.
fn attribute(element: &BytesStart<'_>, name: &str) -> Reading {
    element
        .attributes()
        .filter_map(Result::ok)
        .find(|attribute| attribute.key.as_ref() == name.as_bytes())
        .map_or(Reading::Absent, |attribute| {
            match attribute
                .normalized_value(XmlVersion::default())
                .ok()
                .as_deref()
            {
                Some("1" | "true") => Reading::Held,
                Some("0" | "false") => Reading::NotHeld,
                _ => Reading::Neither,
            }
        })
}
