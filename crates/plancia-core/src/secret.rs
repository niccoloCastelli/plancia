//! The data of a Secret as people read and write it: decoded.
//!
//! A Secret keeps each value in base64. [`entries`] decodes them: a value
//! that is text is text, anything else stays the bytes it is and is only
//! ever described by its size. [`patch`] turns what the user wants the
//! data to be into the JSON merge patch that makes it so: only what
//! changed is sent, a removed key is sent as `null`, a renamed key is a
//! removal and an addition, and a value nobody touched is never encoded
//! again, so bytes that are not text cannot be damaged on the way.
//!
//! Nothing here prints a value: the `Debug` of [`Value`] and [`Sealed`]
//! says only how long it is.

use std::collections::BTreeSet;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kube::api::DynamicObject;
use serde_json::{Map, Value as Json, json};

/// One value of a Secret, decoded.
#[derive(Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    /// Not UTF-8: shown by its size, kept as it is.
    Binary(Vec<u8>),
}

impl Value {
    pub fn of(bytes: Vec<u8>) -> Self {
        match String::from_utf8(bytes) {
            // A NUL is not something a text field holds.
            Ok(text) if !text.contains('\0') => Value::Text(text),
            Ok(text) => Value::Binary(text.into_bytes()),
            Err(err) => Value::Binary(err.into_bytes()),
        }
    }

    pub fn bytes(&self) -> &[u8] {
        match self {
            Value::Text(text) => text.as_bytes(),
            Value::Binary(bytes) => bytes,
        }
    }

    pub fn is_binary(&self) -> bool {
        matches!(self, Value::Binary(_))
    }

    /// The value in words, for one that is not text: "Binary, 2 bytes".
    pub fn size_words(&self) -> String {
        match self.bytes().len() {
            1 => "Binary, 1 byte".to_string(),
            count => format!("Binary, {count} bytes"),
        }
    }
}

impl std::fmt::Debug for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Text(text) => write!(f, "Text({} bytes)", text.len()),
            Value::Binary(bytes) => write!(f, "Binary({} bytes)", bytes.len()),
        }
    }
}

/// The entries of a Secret's `data`, in the order the server gives them,
/// decoded. A value that is not base64 (the server never sends one) is
/// left out: it cannot be shown and is never touched.
pub fn entries(object: &DynamicObject) -> Vec<(String, Value)> {
    object
        .data
        .get("data")
        .and_then(Json::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| Some((key.clone(), Value::of(STANDARD.decode(value.as_str()?).ok()?))))
        .collect()
}

/// Whether the Secret is marked immutable: the server refuses any change
/// to its data.
pub fn is_immutable(object: &DynamicObject) -> bool {
    object.data.get("immutable") == Some(&Json::Bool(true))
}

/// A change to a Secret, ready to be sent. It holds values, in base64:
/// it does not print them.
#[derive(Clone, PartialEq)]
pub struct Sealed(Json);

impl Sealed {
    /// The JSON merge patch.
    pub fn patch(&self) -> &Json {
        &self.0
    }

    /// How many keys it sets and how many it removes.
    pub fn counts(&self) -> (usize, usize) {
        let data = self.0.get("data").and_then(Json::as_object);
        let removed = data.into_iter().flatten().filter(|(_, value)| value.is_null()).count();
        (data.map_or(0, Map::len) - removed, removed)
    }
}

impl std::fmt::Debug for Sealed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (set, removed) = self.counts();
        write!(f, "Sealed({set} set, {removed} removed)")
    }
}

/// Why a key cannot be saved, in words; `None` when it can.
pub fn key_problem(key: &str) -> Option<&'static str> {
    if key.is_empty() {
        Some("A key needs a name.")
    } else if key.len() > 253 {
        Some("A key is at most 253 characters long.")
    } else if !key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        Some("A key is made of letters, digits, '-', '_' and '.'.")
    } else {
        None
    }
}

/// The patch that makes the data of `object` be `wanted`: the keys in
/// order with their bytes. `Ok(None)` when nothing would change. It
/// carries the resource version `object` was read with, so the server
/// refuses it (409) when the Secret changed meanwhile. An `Err` lists
/// what is wrong with the keys, each with the position of its row.
pub fn patch(object: &DynamicObject, wanted: &[(String, Vec<u8>)]) -> Result<Option<Sealed>, Vec<(usize, String)>> {
    let mut problems = Vec::new();
    let mut seen = BTreeSet::new();
    for (row, (key, _)) in wanted.iter().enumerate() {
        if let Some(problem) = key_problem(key) {
            problems.push((row, problem.to_string()));
        } else if !seen.insert(key.as_str()) {
            problems.push((row, format!("There are two keys named {key}.")));
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let stored = object.data.get("data").and_then(Json::as_object);
    let mut data = Map::new();
    for (key, _) in stored.into_iter().flatten() {
        if !seen.contains(key.as_str()) {
            data.insert(key.clone(), Json::Null);
        }
    }
    for (key, bytes) in wanted {
        let held = stored.and_then(|stored| stored.get(key)).and_then(Json::as_str);
        // The same bytes are left as the server holds them.
        if held.and_then(|held| STANDARD.decode(held).ok()).as_deref() != Some(bytes.as_slice()) {
            data.insert(key.clone(), Json::String(STANDARD.encode(bytes)));
        }
    }
    if data.is_empty() {
        return Ok(None);
    }
    let mut patch = json!({"data": data});
    if let Some(version) = &object.metadata.resource_version {
        patch["metadata"] = json!({"resourceVersion": version});
    }
    Ok(Some(Sealed(patch)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret(data: Json) -> DynamicObject {
        serde_json::from_value(json!({
            "apiVersion": "v1", "kind": "Secret", "type": "Opaque",
            "metadata": {"name": "db", "namespace": "shop", "resourceVersion": "7"},
            "data": data,
        }))
        .unwrap()
    }

    fn wanted(entries: &[(&str, &[u8])]) -> Vec<(String, Vec<u8>)> {
        entries.iter().map(|(key, bytes)| ((*key).to_string(), bytes.to_vec())).collect()
    }

    #[test]
    fn values_are_decoded_and_bytes_that_are_not_text_stay_bytes() {
        // "secret", "line\n" with its newline, two bytes that are no
        // UTF-8, an empty value, and text with a NUL in it.
        let object = secret(json!({
            "password": "c2VjcmV0", "note": "bGluZQo=", "key": "/+8=", "empty": "", "nul": "YQBi",
        }));
        let found = entries(&object);
        let keys: Vec<&str> = found.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys, ["password", "note", "key", "empty", "nul"], "in the server's order");
        assert_eq!(found[0].1, Value::Text("secret".into()));
        assert_eq!(found[1].1, Value::Text("line\n".into()), "a last newline is part of the value");
        assert_eq!(found[2].1, Value::Binary(vec![0xff, 0xef]));
        assert_eq!(found[2].1.size_words(), "Binary, 2 bytes");
        assert_eq!(found[3].1, Value::Text(String::new()));
        assert!(found[4].1.is_binary());
        // Nothing prints a value.
        let printed = format!("{found:?}");
        assert!(!printed.contains("secret") && printed.contains("Text(6 bytes)"), "{printed}");
        assert!(!is_immutable(&object));
    }

    #[test]
    fn base64_goes_there_and_back_for_text_and_for_any_bytes() {
        let every_byte: Vec<u8> = (0..=255).collect();
        let texts: [&[u8]; 5] = ["pa$$w\u{f6}rd \u{1f511}".as_bytes(), b"two\nlines\n", b"", b" spaced ", &every_byte];
        for bytes in texts {
            let object = secret(json!({}));
            let sealed = patch(&object, &wanted(&[("k", bytes)])).unwrap().unwrap();
            let stored = secret(json!({"k": sealed.patch()["data"]["k"]}));
            assert_eq!(entries(&stored)[0].1.bytes(), bytes);
        }
    }

    #[test]
    fn only_what_changed_is_sent_with_the_version_it_was_read_at() {
        let object = secret(json!({"password": "c2VjcmV0", "user": "YWRtaW4=", "key": "/+8="}));
        let same = wanted(&[("password", b"secret"), ("user", b"admin"), ("key", &[0xff, 0xef])]);
        assert_eq!(patch(&object, &same), Ok(None), "nothing to send");
        // One value changed: the others, the binary one too, are not sent.
        let changed = wanted(&[("password", b"new\n"), ("user", b"admin"), ("key", &[0xff, 0xef])]);
        let sealed = patch(&object, &changed).unwrap().unwrap();
        assert_eq!(sealed.patch(), &json!({"data": {"password": "bmV3Cg=="}, "metadata": {"resourceVersion": "7"}}));
        assert_eq!(sealed.counts(), (1, 0));
        assert_eq!(format!("{sealed:?}"), "Sealed(1 set, 0 removed)", "a patch does not print its values");
    }

    #[test]
    fn keys_are_added_renamed_and_removed() {
        let object = secret(json!({"password": "c2VjcmV0", "user": "YWRtaW4=", "key": "/+8="}));
        // user is removed, password becomes pass, key becomes cert (its
        // bytes as they were), token is new.
        let rows = wanted(&[("pass", b"secret"), ("cert", &[0xff, 0xef]), ("token", b"t-1")]);
        let sealed = patch(&object, &rows).unwrap().unwrap();
        assert_eq!(
            sealed.patch()["data"],
            json!({"password": null, "user": null, "key": null, "pass": "c2VjcmV0", "cert": "/+8=", "token": "dC0x"})
        );
        assert_eq!(sealed.counts(), (3, 3));
        // Everything removed.
        let sealed = patch(&object, &[]).unwrap().unwrap();
        assert_eq!(sealed.patch()["data"], json!({"password": null, "user": null, "key": null}));
        // A Secret without data gains its first key.
        let empty: DynamicObject =
            serde_json::from_value(json!({"metadata": {"name": "e"}, "type": "Opaque"})).unwrap();
        let sealed = patch(&empty, &wanted(&[("a", b"1")])).unwrap().unwrap();
        assert_eq!(sealed.patch(), &json!({"data": {"a": "MQ=="}}), "no version was read: none is sent");
    }

    #[test]
    fn keys_that_cannot_be_saved_say_why_by_row() {
        let object = secret(json!({"a": "MQ=="}));
        let rows = wanted(&[("a", b"1"), ("", b"2"), ("has space", b"3"), ("a", b"4"), ("ok.key-1_x", b"5")]);
        let problems = patch(&object, &rows).unwrap_err();
        let at: Vec<usize> = problems.iter().map(|(row, _)| *row).collect();
        assert_eq!(at, [1, 2, 3]);
        assert_eq!(problems[0].1, "A key needs a name.");
        assert!(problems[1].1.contains("letters, digits"));
        assert_eq!(problems[2].1, "There are two keys named a.");
        assert!(key_problem(&"k".repeat(254)).is_some() && key_problem(&"k".repeat(253)).is_none());
    }
}
