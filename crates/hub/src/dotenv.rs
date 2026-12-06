//! Minimal `.env` reader: the Hub takes exactly one key (`DRC_PG_URL`) from the file and
//! never exports anything else, so other tools' secrets in `.env` stay out of its
//! environment. The value is never logged.

/// Find `key` in `DRC_<KEY>`-style environment or in a `.env` file: the process
/// environment wins, then `.env` in the current directory, then `../.env` (cargo test
/// runs from the package directory). `Err` names the file that could not be parsed.
pub fn lookup(key: &str) -> Result<Option<String>, String> {
    if let Ok(value) = std::env::var(key) {
        if !value.trim().is_empty() {
            return Ok(Some(value));
        }
    }
    for path in [".env", "../.env", "../../.env"] {
        if let Some(value) = lookup_in(std::path::Path::new(path), key)? {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

/// `key` in the `.env` file at `path`; `Ok(None)` when the file is missing or has no such key.
pub fn lookup_in(path: &std::path::Path, key: &str) -> Result<Option<String>, String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(None);
    };
    let pairs = parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(pairs.into_iter().find(|(k, _)| k == key).map(|(_, v)| v))
}

/// Parse `KEY=VALUE` lines: blank lines and `#` comments are skipped, `export ` is
/// accepted, matching single or double quotes are stripped, otherwise the value is
/// trimmed. Inline comments are not supported (a value may contain `#`).
pub fn parse(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line).trim();
        let (key, value) = line.split_once('=').ok_or_else(|| format!("line {}: expected KEY=VALUE", index + 1))?;
        let key = key.trim();
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(format!("line {}: invalid key", index + 1));
        }
        let value = value.trim();
        let value = match (value.starts_with('"') && value.ends_with('"') && value.len() >= 2) || (value.starts_with('\'') && value.ends_with('\'') && value.len() >= 2) {
            true => &value[1..value.len() - 1],
            false => value,
        };
        out.push((key.to_owned(), value.to_owned()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quotes_comments_and_plain_pairs() {
        let pairs = parse("# note\n\nA=1\nexport B = \"two words\"\nC='x=y'\nD=a=b\nE=  spaced  \n").unwrap();
        assert_eq!(pairs, vec![("A".into(), "1".into()), ("B".into(), "two words".into()), ("C".into(), "x=y".into()), ("D".into(), "a=b".into()), ("E".into(), "spaced".into())]);
    }

    #[test]
    fn refuses_malformed_lines() {
        assert!(parse("NO_EQUALS\n").is_err());
        assert!(parse("bad-key=1\n").is_err());
    }

    #[test]
    fn lookup_reads_only_the_requested_key_from_a_dotenv() {
        let dir = std::env::temp_dir().join(format!("dsh-remote-hub-dotenv-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".env"), "OTHER=secret\nPG_URL=postgres://u:p@h/db\n").unwrap();
        let found = lookup_in(&dir.join(".env"), "PG_URL").unwrap();
        assert_eq!(found.as_deref(), Some("postgres://u:p@h/db"));
        assert_eq!(lookup_in(&dir.join(".env"), "OTHER").unwrap().as_deref(), Some("secret"), "any key can be asked for by name");
        assert_eq!(lookup_in(&dir.join("missing.env"), "PG_URL").unwrap(), None);
        assert!(lookup_in(&dir.join(".env"), "PG_URL").is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}