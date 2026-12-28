//! Ids across servers. The first server's ids stay as they are, so apps that read them (the
//! outside songs' `ext-` ids) go on working; any other server's carry its name: `attic~al-1`.
//! The rule needs nothing remembered, so every cluster address with the same server list gives
//! the same ids, and an app moved from one to another keeps its library.

use flakyfy_subsonic::xml::{XElement, XNode};
use serde_json::Value;

use crate::config::Server;

const MARK: char = '~';

/// A server's place in the list, and the id it knows.
pub type Key = (usize, String);

/// The JSON fields and XML attributes that hold an id.
const FIELDS: &[&str] = &[
    "id",
    "parent",
    "albumId",
    "artistId",
    "coverArt",
    "songId",
    "trackId",
    "playlistId",
    "libraryId",
    "current",
];

/// Elements whose `id` is a number of their own.
const NOT_IDS: &[&str] = &["musicFolder"];

pub fn split(servers: &[Server], id: &str) -> Key {
    if let Some((name, raw)) = id.split_once(MARK)
        && let Some(at) = servers.iter().skip(1).position(|s| s.name == name)
    {
        return (at + 1, raw.to_string());
    }
    (0, id.to_string())
}

pub fn join(servers: &[Server], server: usize, raw: &str) -> String {
    match servers.get(server) {
        Some(s) if server > 0 && !raw.is_empty() => format!("{}{MARK}{raw}", s.name),
        _ => raw.to_string(),
    }
}

/// A cover can be given as a whole address, which is no id.
fn is_id(text: &str) -> bool {
    !text.starts_with("http://") && !text.starts_with("https://")
}

/// Marks every id under `value` as `server`'s.
pub fn mark_json(servers: &[Server], server: usize, value: &mut Value) {
    if server == 0 {
        return;
    }
    match value {
        Value::Array(items) => items.iter_mut().for_each(|item| mark_json(servers, server, item)),
        Value::Object(fields) => {
            for (key, field) in fields.iter_mut() {
                if NOT_IDS.contains(&key.as_str()) {
                    continue;
                }
                match field {
                    Value::String(text) if FIELDS.contains(&key.as_str()) && is_id(text) => {
                        *text = join(servers, server, text);
                    }
                    Value::Array(_) | Value::Object(_) => mark_json(servers, server, field),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

pub fn mark_xml(servers: &[Server], server: usize, element: &mut XElement) {
    if server == 0 || NOT_IDS.contains(&element.name.as_str()) {
        return;
    }
    for (name, value) in &mut element.attributes {
        if FIELDS.contains(&name.as_str()) && is_id(value) {
            *value = join(servers, server, value);
        }
    }
    for node in &mut element.content {
        if let XNode::Element(child) = node {
            mark_xml(servers, server, child);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn servers() -> Vec<Server> {
        ["home", "attic"]
            .iter()
            .map(|n| Server {
                name: n.to_string(),
                base: format!("http://{n}"),
            })
            .collect()
    }

    #[test]
    fn an_id_goes_out_and_comes_back() {
        let s = servers();
        assert_eq!(join(&s, 0, "ext-deezer-song-1"), "ext-deezer-song-1");
        assert_eq!(join(&s, 1, "x~y"), "attic~x~y");
        assert_eq!(split(&s, "attic~x~y"), (1, "x~y".to_string()));
        assert_eq!(split(&s, "other~x"), (0, "other~x".to_string()));
        assert_eq!(split(&s, "home~x"), (0, "home~x".to_string()));
    }

    #[test]
    fn only_ids_are_marked() {
        let s = servers();
        let mut value = json!({"song": [{"id": "1", "title": "id", "albumId": "2", "coverArt": "https://x/y",
            "artists": [{"id": "3", "name": "n"}], "track": 4}], "musicFolder": [{"id": "9"}]});
        mark_json(&s, 1, &mut value);
        assert_eq!(
            value,
            json!({"song": [{"id": "attic~1", "title": "id", "albumId": "attic~2", "coverArt": "https://x/y",
                "artists": [{"id": "attic~3", "name": "n"}], "track": 4}], "musicFolder": [{"id": "9"}]})
        );
        let mut xml =
            XElement::parse(r#"<a><song id="1" title="t"><artists id="3"/></song></a>"#).expect("xml");
        mark_xml(&s, 1, &mut xml);
        let text = xml.to_xml_string();
        assert!(
            text.contains(r#"id="attic~1""#) && text.contains(r#"id="attic~3""#),
            "{text}"
        );
    }
}
