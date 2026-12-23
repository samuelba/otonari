//! Commands to a speaker and its answers, as text.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::ParseError;
use crate::xml::{escape, find, parse, text};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    AvTransport,
    RenderingControl,
    ContentDirectory,
    ZoneGroupTopology,
}

impl Service {
    const fn name(self) -> &'static str {
        match self {
            Self::AvTransport => "AVTransport",
            Self::RenderingControl => "RenderingControl",
            Self::ContentDirectory => "ContentDirectory",
            Self::ZoneGroupTopology => "ZoneGroupTopology",
        }
    }

    const fn base(self) -> &'static str {
        match self {
            Self::AvTransport => "/MediaRenderer/AVTransport",
            Self::RenderingControl => "/MediaRenderer/RenderingControl",
            Self::ContentDirectory => "/MediaServer/ContentDirectory",
            Self::ZoneGroupTopology => "/ZoneGroupTopology",
        }
    }

    pub fn control_path(self) -> String {
        format!("{}/Control", self.base())
    }

    pub fn event_path(self) -> String {
        format!("{}/Event", self.base())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub path: String,
    /// The `SOAPACTION` header.
    pub action: String,
    pub body: String,
}

impl Request {
    pub fn new(service: Service, action: &str, arguments: &[(&str, &str)]) -> Self {
        let urn = format!("urn:schemas-upnp-org:service:{}:1", service.name());
        let arguments = arguments
            .iter()
            .fold(String::new(), |mut xml, (name, value)| {
                let _ = write!(xml, "<{name}>{}</{name}>", escape(value));
                xml
            });
        Self {
            path: service.control_path(),
            action: format!("\"{urn}#{action}\""),
            body: format!(
                "<?xml version=\"1.0\"?>\
                 <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
                 s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
                 <u:{action} xmlns:u=\"{urn}\">{arguments}</u:{action}></s:Body></s:Envelope>"
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SoapError {
    #[error(transparent)]
    Parse(#[from] ParseError),
    /// The speaker understood the command and refused it.
    #[error("the speaker refused the command (UPnP error {0})")]
    Refused(u16),
}

/// The values in a speaker's answer, by name.
pub fn parse_response(body: &str) -> Result<BTreeMap<String, String>, SoapError> {
    let document = parse(body)?;
    let root = document.root();
    if find(root, "Fault").is_some() {
        let code = text(root, "errorCode").and_then(|code| code.parse().ok());
        return Err(SoapError::Refused(code.unwrap_or_default()));
    }
    let answer = find(root, "Body")
        .and_then(|body| body.first_element_child())
        .ok_or(ParseError::Missing("Body"))?;
    Ok(answer
        .children()
        .filter(roxmltree::Node::is_element)
        .map(|value| {
            (
                value.tag_name().name().to_owned(),
                value.text().unwrap_or_default().to_owned(),
            )
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn envelope(body: &str) -> String {
        format!(
            "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\">\
             <s:Body>{body}</s:Body></s:Envelope>"
        )
    }

    #[test]
    fn arguments_cannot_break_out() {
        let value = "</Speed><Evil>&\"";
        let request = Request::new(Service::AvTransport, "Play", &[("Speed", value)]);
        assert_eq!(request.path, "/MediaRenderer/AVTransport/Control");
        assert_eq!(
            request.action,
            "\"urn:schemas-upnp-org:service:AVTransport:1#Play\""
        );
        let document = parse(&request.body).unwrap();
        assert_eq!(text(document.root(), "Speed").unwrap(), value);
        assert!(find(document.root(), "Evil").is_none());
    }

    #[test]
    fn reads_an_answer() {
        let answer = parse_response(&envelope(
            "<u:R xmlns:u=\"urn:x\"><CurrentVolume>12</CurrentVolume><Empty/></u:R>",
        ))
        .unwrap();
        assert_eq!(answer["CurrentVolume"], "12");
        assert_eq!(answer["Empty"], "");
    }

    #[test]
    fn a_refusal_has_its_code() {
        let fault =
            "<s:Fault><detail><UPnPError><errorCode>701</errorCode></UPnPError></detail></s:Fault>";
        assert_eq!(
            parse_response(&envelope(fault)),
            Err(SoapError::Refused(701))
        );
        assert!(matches!(
            parse_response("not xml"),
            Err(SoapError::Parse(_))
        ));
    }
}
