//! Read-only AUR and VirusTotal lookups over HTTPS.

use crate::catalog::{Kind, Record};
use crate::util::{Error, Res, err, text, valid_name};
use serde_json::Value;
use std::io::Read;
use std::time::Duration;

/// The AUR. Debug builds let tests point it at a local server; release builds cannot.
fn aur_base() -> String {
    // Only in builds for the end-to-end tests (`--features test-hooks`), never in a release.
    #[cfg(feature = "test-hooks")]
    if let Ok(base) = std::env::var("PACKAGE_MENU_TEST_AUR") {
        return base;
    }
    "https://aur.archlinux.org".into()
}

fn agent(seconds: u64) -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(seconds))).build().into()
}

fn encode(value: &str) -> String {
    value.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn get(url: &str, seconds: u64, limit: u64) -> Res<Vec<u8>> {
    let mut response = agent(seconds).get(url).call().map_err(|e| Error::Msg(e.to_string()))?;
    let mut body = Vec::new();
    response.body_mut().as_reader().take(limit + 1).read_to_end(&mut body).map_err(|e| Error::Msg(e.to_string()))?;
    if body.len() as u64 > limit {
        return err("Response exceeds the size limit.");
    }
    Ok(body)
}

fn get_json(url: &str) -> Res<Value> {
    serde_json::from_slice(&get(url, 12, 16 * 1024 * 1024)?).map_err(|_| Error::Msg("Invalid AUR response".into()))
}

/// Exact-name lookup, including split packages; never infer AUR from -bin/-git.
pub fn info(names: &[String]) -> Res<Vec<(String, Value)>> {
    let mut found = Vec::new();
    for batch in names.chunks(100) {
        let query: Vec<String> = batch.iter().map(|name| format!("arg%5B%5D={}", encode(name))).collect();
        let data = get_json(&format!("{}/rpc/v5/info?{}", aur_base(), query.join("&")))?;
        found.extend(parse_info(&data, batch)?);
    }
    Ok(found)
}

pub fn parse_info(data: &Value, batch: &[String]) -> Res<Vec<(String, Value)>> {
    let results = match (data.get("type").and_then(Value::as_str), data.get("results").and_then(Value::as_array)) {
        (Some("multiinfo"), Some(results)) => results,
        _ => return err("Invalid AUR info response"),
    };
    let mut found = Vec::new();
    for item in results {
        let Some(name) = item.get("Name").and_then(Value::as_str).filter(|_| item.is_object()) else {
            return err("Invalid AUR package record");
        };
        valid_name(name)?;
        if !batch.iter().any(|wanted| wanted == name) {
            return err("Unexpected AUR package record");
        }
        found.push((name.to_string(), item.clone()));
    }
    Ok(found)
}

pub fn search(query: &str) -> Res<Vec<Record>> {
    let data = get_json(&format!("{}/rpc/v5/search/{}?by=name", aur_base(), encode(query)))?;
    parse_search(&data, query)
}

pub fn parse_search(data: &Value, query: &str) -> Res<Vec<Record>> {
    if !data.is_object() {
        return err("Invalid AUR response");
    }
    let results = match (data.get("type").and_then(Value::as_str), data.get("results").and_then(Value::as_array)) {
        (Some("search"), Some(results)) => results,
        _ => return err(text(data.get("error").and_then(Value::as_str).unwrap_or("Invalid AUR response"))),
    };
    let wanted = query.to_lowercase();
    let mut records = Vec::new();
    for item in results {
        let (Some(name), Some(version)) = (item.get("Name").and_then(Value::as_str), item.get("Version").and_then(Value::as_str)) else {
            return err("Invalid AUR package record");
        };
        valid_name(name)?;
        if name.to_lowercase().contains(&wanted) {
            let mut record = Record::new(Kind::Aur, format!("aur/{name}"), name, "aur", &text(version));
            record.description = text(item.get("Description").and_then(Value::as_str).unwrap_or(""));
            records.push(record);
        }
    }
    Ok(records)
}

/// The current PKGBUILD of a package base, for the read-only preview.
pub fn recipe(base: &str) -> Res<String> {
    valid_name(base)?;
    let content = get(&format!("{}/cgit/aur.git/plain/PKGBUILD?h={}", aur_base(), encode(base)), 12, 256 * 1024)
        .map_err(|e| if e == Error::Msg("Response exceeds the size limit.".into()) { Error::Msg("PKGBUILD exceeds preview limit.".into()) } else { e })?;
    let content = String::from_utf8_lossy(&content).into_owned();
    let start = content.trim_start().to_lowercase();
    if start.starts_with("<!doctype") || start.starts_with("<html") {
        return err("AUR returned a web page, not a PKGBUILD.");
    }
    Ok(content.chars().filter(|&c| !matches!(c as u32, 0..=8 | 0x0b..=0x1f | 0x7f..=0x9f)).collect())
}

/// An existing VirusTotal report by SHA-256; `None` when VirusTotal has none. Nothing is uploaded.
pub fn vt_lookup(digest: &str, key: &str) -> Res<Option<Value>> {
    if digest.len() != 64 || !digest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return err("Invalid SHA-256.");
    }
    let invalid = || Error::Msg("Could not read a valid VirusTotal report; no verdict is available.".into());
    let result = agent(20).get(format!("https://www.virustotal.com/api/v3/files/{digest}"))
        .header("x-apikey", key).header("Accept", "application/json").call();
    let mut response = match result {
        Ok(response) => response,
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(ureq::Error::StatusCode(429)) => return err("VirusTotal rate limit reached. Try later; no verdict is available."),
        Err(ureq::Error::StatusCode(code)) => return err(format!("VirusTotal request failed (HTTP {code}); no verdict is available.")),
        Err(_) => return Err(invalid()),
    };
    let mut body = Vec::new();
    response.body_mut().as_reader().take(8 * 1024 * 1024).read_to_end(&mut body).map_err(|_| invalid())?;
    let data: Value = serde_json::from_slice(&body).map_err(|_| invalid())?;
    data.get("data").and_then(|d| d.get("attributes")).filter(|a| a.is_object()).cloned().map(Some).ok_or_else(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn info_accepts_only_requested_well_formed_records() {
        let batch = ["a".to_string(), "b".to_string()];
        let ok = json!({"type": "multiinfo", "results": [{"Name": "b", "Version": "1"}]});
        assert_eq!(parse_info(&ok, &batch).unwrap()[0].0, "b");
        for (data, message) in [
            (json!({"type": "error", "results": []}), "Invalid AUR info response"),
            (json!({"type": "multiinfo", "results": [{"Name": 3}]}), "Invalid AUR package record"),
            (json!({"type": "multiinfo", "results": ["x"]}), "Invalid AUR package record"),
            (json!({"type": "multiinfo", "results": [{"Name": "c"}]}), "Unexpected AUR package record"),
            (json!({"type": "multiinfo", "results": [{"Name": "-rf"}]}), "Invalid package/repository name."),
        ] {
            assert_eq!(parse_info(&data, &batch), err(message), "{data}");
        }
    }

    #[test]
    fn search_keeps_name_matches_and_reports_rpc_errors() {
        let data = json!({"type": "search", "results": [
            {"Name": "Paru-bin", "Version": "2.0\n", "Description": null},
            {"Name": "other", "Version": "1", "Description": "mentions paru"}]});
        let records = parse_search(&data, "paru").unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!((records[0].id.as_str(), records[0].version.as_str(), records[0].installed, records[0].kind), ("aur/Paru-bin", "2.0", false, Kind::Aur));
        assert_eq!(parse_search(&json!({"type": "error", "error": "Too many results"}), "a"), err("Too many results"));
        assert_eq!(parse_search(&json!([1]), "a"), err("Invalid AUR response"));
        assert_eq!(parse_search(&json!({"type": "search", "results": [{"Name": "x"}]}), "x"), err("Invalid AUR package record"));
    }

    #[test]
    fn query_text_is_percent_encoded() {
        assert_eq!(encode("a b/c+d&e=ü"), "a%20b%2Fc%2Bd%26e%3D%C3%BC");
    }

    #[test]
    fn only_a_sha256_is_sent_to_virustotal() {
        assert_eq!(vt_lookup("abc", "key"), err("Invalid SHA-256."));
        assert_eq!(vt_lookup(&"A".repeat(64), "key"), err("Invalid SHA-256."));
    }
}
