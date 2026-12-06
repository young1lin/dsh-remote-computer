//! The DSH launch token and the listener it opens. The token is the owner credential of a
//! DSH process: it is parsed, held in memory and never written to a log, an error message or a
//! child's forwarded output. Every text that could carry it goes through [`redact`].

use std::path::Path;

/// The loopback listener of the official DSH process this gate serves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listener {
    pub host: String,
    pub port: u16,
}

impl Listener {
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Listener { host: host.into(), port }
    }

    /// `127.0.0.1:3084`: the HTTP `Host` header DSH must see on every request. The name of the
    /// official cookie derives from it, so the mint and every later request share it.
    pub fn authority(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    /// `http://127.0.0.1:3084`: the `Origin` DSH checks POST APIs against.
    pub fn origin(&self) -> String {
        format!("http://{}", self.authority())
    }

    /// `ws://127.0.0.1:3084<path>`: the target of a WebSocket upgrade towards DSH.
    pub fn ws_url(&self, path_and_query: &str) -> String {
        format!("ws://{}{}", self.authority(), path_and_query)
    }

    /// Parse `host:port` (a name or an IPv4 literal, or `[::1]:port`).
    pub fn parse(authority: &str) -> Result<Self, String> {
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host, port),
            None => return Err(format!("not a host:port authority: {authority}")),
        };
        let port: u16 = port.parse().map_err(|_| format!("not a port: {port}"))?;
        let host = host.trim_start_matches('[').trim_end_matches(']');
        if host.is_empty() {
            return Err("empty host".to_owned());
        }
        Ok(Listener { host: host.to_owned(), port })
    }
}

/// A character of a launch token (unpadded base64url: letters, digits, `-` and `_`; a
/// padding `=` is tolerated at the end).
fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '=')
}

/// The launch line DSH prints once at start-up: `dsh web: http://127.0.0.1:<port>/?token=<t>`.
/// Returns the listener and the token, or `None` when the line carries no launch url.
pub fn parse_launch_line(line: &str) -> Option<(Listener, String)> {
    let at = line.find("?token=")?;
    let tail = &line[at + "?token=".len()..];
    let token_len = tail.chars().take_while(|c| is_token_char(*c)).map(char::len_utf8).sum::<usize>();
    if token_len == 0 {
        return None;
    }
    let token = &tail[..token_len];
    let before = &line[..at];
    let scheme_at = before.rfind("://")?;
    let authority_start = scheme_at + 3;
    let authority_end = before[authority_start..].find('/').map_or(before.len(), |i| authority_start + i);
    let listener = Listener::parse(&before[authority_start..authority_end]).ok()?;
    Some((listener, token.to_owned()))
}

/// Every `token=<value>` becomes `token=<redacted>`; everything else stays as it was.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("token=") {
        let value_start = at + "token=".len();
        let value_len = rest[value_start..].chars().take_while(|c| is_token_char(*c)).map(char::len_utf8).sum::<usize>();
        out.push_str(&rest[..value_start]);
        if value_len > 0 {
            out.push_str("<redacted>");
        }
        rest = &rest[value_start + value_len..];
    }
    out.push_str(rest);
    out
}

/// Read the token from a file: the token alone on its first line, or a launch url.
pub fn read_token_file(path: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read the token file {}: {e}", path.display()))?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(format!("the token file {} is empty", path.display()));
    }
    if trimmed.contains("?token=") {
        return parse_launch_line(trimmed).map(|(_, token)| token).ok_or_else(|| format!("the token file {} holds no launch url with a token", path.display()));
    }
    let token: String = trimmed.chars().take_while(|c| is_token_char(*c)).collect();
    if token.is_empty() {
        return Err(format!("the token file {} holds no token", path.display()));
    }
    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = "dsh web: http://127.0.0.1:3084/?token=abcDEF0123_-xyz";

    #[test]
    fn the_launch_line_yields_the_listener_and_the_token() {
        let (listener, token) = parse_launch_line(LINE).expect("a launch line");
        assert_eq!(listener, Listener::new("127.0.0.1", 3084));
        assert_eq!(listener.authority(), "127.0.0.1:3084");
        assert_eq!(listener.origin(), "http://127.0.0.1:3084");
        assert_eq!(listener.ws_url("/api/remote.mux?x=1"), "ws://127.0.0.1:3084/api/remote.mux?x=1");
        assert_eq!(token, "abcDEF0123_-xyz");
    }

    #[test]
    fn the_token_stops_at_the_first_character_that_is_not_base64url() {
        for (line, token) in [
            ("open http://127.0.0.1:1/?token=abc&next=1 to sign in", "abc"),
            ("(http://127.0.0.1:1/?token=abc)", "abc"),
            ("http://127.0.0.1:1/?token=abc.", "abc"),
            ("]8;;http://127.0.0.1:1/?token=ab\u{1b}\\link", "ab"),
            ("http://[::1]:1/?token=abc", "abc"),
        ] {
            let parsed = parse_launch_line(line).unwrap_or_else(|| panic!("a launch line: {line:?}"));
            assert_eq!(parsed.1, token, "{line:?}");
        }
        assert_eq!(parse_launch_line("http://[::1]:1/?token=abc").unwrap().0.host, "::1");
    }

    #[test]
    fn a_line_without_a_launch_url_is_none() {
        for line in ["dsh web: http://127.0.0.1:3084/", "token=", "?token=&x=1", "no url ?token=abc", "?token=abc"] {
            assert!(parse_launch_line(line).is_none(), "{line:?}");
        }
    }

    #[test]
    fn redaction_replaces_every_token_value_and_keeps_the_rest() {
        assert_eq!(redact("at http://127.0.0.1:1/?token=abcDEF_-123 done"), "at http://127.0.0.1:1/?token=<redacted> done");
        assert_eq!(redact("a ?token=one b ?token=two"), "a ?token=<redacted> b ?token=<redacted>");
        assert_eq!(redact("no token here"), "no token here");
        assert_eq!(redact("empty token= value"), "empty token= value");
        // The redacted text cannot be redacted again into something carrying the value.
        assert!(!redact(LINE).contains("abcDEF0123_-xyz"));
    }

    #[test]
    fn a_token_file_holds_the_token_or_a_launch_url() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("token");
        std::fs::write(&file, "  abc_DEF-123\n").unwrap();
        assert_eq!(read_token_file(&file).unwrap(), "abc_DEF-123");
        std::fs::write(&file, format!("{LINE}\n")).unwrap();
        assert_eq!(read_token_file(&file).unwrap(), "abcDEF0123_-xyz");
        std::fs::write(&file, "\n").unwrap();
        assert!(read_token_file(&file).is_err());
        assert!(read_token_file(&dir.path().join("missing")).is_err());
    }
}
