//! What Soloist prints. Nobody promises this format, so whatever is not understood is skipped.

use otonari_core::DeviceId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    DaysLeft(u64),
    Device(DeviceId),
    /// The ID of the Spotify account.
    Account(String),
    NoKey,
    /// Another one uses the same data.
    Taken,
    Other,
}

pub fn parse(line: &str) -> Line {
    let after = |start: &str| {
        let (_, rest) = line.split_once(start)?;
        rest.split_whitespace().next()
    };
    if let Some(days) = after("client expires in ").and_then(|days| days.parse().ok()) {
        Line::DaysLeft(days)
    } else if let Some(device) = after("device_id=").and_then(|id| id.parse().ok()) {
        Line::Device(device)
    } else if let Some(account) = after(": logged in as ") {
        Line::Account(account.to_owned())
    } else if line.contains("setup-api-key") {
        Line::NoKey
    } else if line.contains("another session is running") {
        Line::Taken
    } else {
        Line::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_lines_are_understood() {
        for (line, expected) in [
            (
                "2026-01-02 03:04:05.678: client expires in 89 days",
                Line::DaysLeft(89),
            ),
            (
                "2026-01-02 03:04:05.678: ready, device_name=client expires in device_id=a-1",
                Line::Device("a-1".parse().unwrap()),
            ),
            (
                "2026-01-02 03:04:05.678: logged in as sam.b",
                Line::Account("sam.b".into()),
            ),
            (
                "API key setup is incomplete. Run soloist setup-api-key to finish it.",
                Line::NoKey,
            ),
            (
                "another session is running for data directory /home/alex",
                Line::Taken,
            ),
            ("2026-01-02 03:04:05.678: running", Line::Other),
            ("client expires in a while", Line::Other),
            ("", Line::Other),
        ] {
            assert_eq!(parse(line), expected, "{line}");
        }
    }
}
