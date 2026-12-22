//! Parsing of URL query strings and `application/x-www-form-urlencoded` bodies,
//! and cleaning of the setup name.

/// Value of `key` in `a=1&b=2`, percent- and plus-decoded.
pub fn get(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (decode(k) == key).then(|| decode(v))
    })
}

/// The query part of a request URI, or "".
pub fn query(uri: &str) -> &str {
    uri.split_once('?').map_or("", |(_, q)| q)
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => match (hex(b[i + 1]), hex(b[i + 2])) {
                (Some(h), Some(l)) => {
                    out.push(h << 4 | l);
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Setup name as stored: letters, digits, space, `-`, `_` and `.` only, trimmed,
/// at most `max` bytes, "Unnamed" if nothing is left. Safe to put in JSON and CSV.
pub fn clean_name(name: &str, max: usize) -> String {
    let mut out: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
        .collect();
    out.truncate(max);
    let out = out.trim();
    if out.is_empty() { "Unnamed".into() } else { out.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fields() {
        assert_eq!(get("th=110&of=-1.5", "of").as_deref(), Some("-1.5"));
        assert_eq!(get("name=Can+A%2FB", "name").as_deref(), Some("Can A/B"));
        assert_eq!(get("x=1", "y"), None);
        assert_eq!(get("a=%4", "a").as_deref(), Some("%4"));
        assert_eq!(get("a=%zz", "a").as_deref(), Some("%zz"));
        assert_eq!(query("/wav?id=7"), "id=7");
        assert_eq!(query("/wav"), "");
    }

    #[test]
    fn cleans_names() {
        assert_eq!(clean_name("  Can \"A\" <b>  ", 24), "Can A b");
        assert_eq!(clean_name("\"<>", 24), "Unnamed");
        assert_eq!(clean_name("abcdefghijklmnopqrstuvwxyz", 24).len(), 24);
    }
}
