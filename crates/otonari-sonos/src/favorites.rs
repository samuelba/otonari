//! Finds the linked Spotify accounts. Sonos no longer lists them, but each favorite carries the
//! token of the account that saved it.

use std::collections::BTreeMap;

use crate::xml::{parse, text};
use crate::{ParseError, Token};

const SPOTIFY: &str = "#Svc2311-";

/// An account somebody has to put a name to, with favorites to recognize it by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedAccount {
    pub token: Token,
    pub favorites: Vec<String>,
}

pub fn linked_accounts(didl: &str) -> Result<Vec<LinkedAccount>, ParseError> {
    let document = parse(didl)?;
    let mut accounts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for item in document
        .descendants()
        .filter(|node| node.tag_name().name() == "item")
    {
        let Some(token) = text(item, "resMD").and_then(|metadata| spotify_token(&metadata)) else {
            continue;
        };
        let titles = accounts.entry(token).or_default();
        titles.extend(text(item, "title"));
    }
    Ok(accounts
        .into_iter()
        .filter_map(|(token, favorites)| {
            Some(LinkedAccount {
                token: token.try_into().ok()?,
                favorites,
            })
        })
        .collect())
}

fn spotify_token(metadata: &str) -> Option<String> {
    let document = parse(metadata).ok()?;
    let description = text(document.root(), "desc")?;
    let (_, rest) = description.split_once(SPOTIFY)?;
    Some(rest.strip_suffix("-Token")?.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::escape;

    fn favorite(title: &str, desc: &str) -> String {
        let metadata = format!("<DIDL-Lite><item><desc>{desc}</desc></item></DIDL-Lite>");
        format!(
            "<item><dc:title>{title}</dc:title><r:resMD>{}</r:resMD></item>",
            escape(&metadata)
        )
    }

    #[test]
    fn groups_favorites_by_account() {
        let didl = format!(
            "<DIDL-Lite xmlns:dc=\"urn:dc\" xmlns:r=\"urn:r\">{}{}{}{}<item/></DIDL-Lite>",
            favorite("Lullabies", "SA_RINCON2311_X_#Svc2311-0-Token"),
            favorite("Focus", "SA_RINCON2311_X_#Svc2311-0a1b2c3d-Token"),
            favorite("Bedtime", "SA_RINCON2311_X_#Svc2311-0-Token"),
            favorite("Some radio", "SA_RINCON77575_X_#Svc77575-0-Token"),
        );
        let accounts = linked_accounts(&didl).unwrap();
        let summary: Vec<_> = accounts
            .iter()
            .map(|account| (account.token.as_str(), account.favorites.join(",")))
            .collect();
        assert_eq!(
            summary,
            [
                ("0", "Lullabies,Bedtime".to_owned()),
                ("0a1b2c3d", "Focus".to_owned())
            ]
        );
    }
}
