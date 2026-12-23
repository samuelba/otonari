//! Sonos nests XML as escaped text inside XML. Each level is parsed on its own.

use roxmltree::{Document, Node};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("the speaker sent invalid XML: {0}")]
    Xml(String),
    #[error("the speaker's message has no {0}")]
    Missing(&'static str),
}

impl From<roxmltree::Error> for ParseError {
    fn from(error: roxmltree::Error) -> Self {
        Self::Xml(error.to_string())
    }
}

pub fn parse(text: &str) -> Result<Document<'_>, ParseError> {
    Ok(Document::parse(text)?)
}

/// The first element called `name`, whatever its namespace.
pub fn find<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.descendants()
        .find(|node| node.is_element() && node.tag_name().name() == name)
}

/// The non-empty text of the first element called `name`.
pub fn text(node: Node<'_, '_>, name: &str) -> Option<String> {
    find(node, name)
        .and_then(|node| node.text())
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// The `val` attribute of the first element called `name`.
pub fn val<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    find(node, name).and_then(|node| node.attribute("val"))
}

/// The document inside an event's `<LastChange>`.
pub fn last_change(event: &str) -> Result<String, ParseError> {
    text(parse(event)?.root(), "LastChange").ok_or(ParseError::Missing("LastChange"))
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// An event as a speaker sends it, with `inner` escaped into `property`.
    pub fn event(property: &str, inner: &str) -> String {
        format!(
            "<e:propertyset xmlns:e=\"urn:schemas-upnp-org:event-1-0\"><e:property>\
             <{property}>{}</{property}></e:property></e:propertyset>",
            escape(inner)
        )
    }

    #[test]
    fn unwraps_one_level() {
        let inner = "<Event><InstanceID val=\"0\"/></Event>";
        assert_eq!(last_change(&event("LastChange", inner)).unwrap(), inner);
    }

    #[test]
    fn says_what_is_wrong() {
        assert!(matches!(last_change("<open>"), Err(ParseError::Xml(_))));
        assert_eq!(last_change("<a/>"), Err(ParseError::Missing("LastChange")));
    }
}
