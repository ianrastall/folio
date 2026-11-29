//! Paths inside an EPUB archive: resolving references and decoding them.

/// The folder part of an archive path, with its trailing slash ("" at the root).
pub fn parent(path: &str) -> &str {
    match path.rfind('/') {
        Some(i) => &path[..=i],
        None => "",
    }
}

/// Splits a reference into its path and fragment, without the '#'.
pub fn split_fragment(reference: &str) -> (&str, &str) {
    match reference.find('#') {
        Some(i) => (&reference[..i], &reference[i + 1..]),
        None => (reference, ""),
    }
}

/// Decodes %XX escapes. Invalid escapes and invalid UTF-8 are kept as written.
pub fn percent_decode(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(h << 4 | l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Resolves `href` (already percent-decoded, no fragment) against the folder
/// `base` and removes "." and ".." segments. A reference that climbs above the
/// archive root stays at the root.
pub fn resolve(base: &str, href: &str) -> String {
    let href = href.replace('\\', "/");
    let joined =
        if let Some(absolute) = href.strip_prefix('/') { absolute.to_owned() } else { format!("{base}{href}") };
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

/// True for references that leave the book (a web page, an email address).
pub fn is_external(href: &str) -> bool {
    let Some(colon) = href.find(':') else { return false };
    let scheme = &href[..colon];
    !scheme.is_empty()
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && !href[..colon].contains('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_relative_references() {
        assert_eq!(resolve("OEBPS/text/", "../images/a.png"), "OEBPS/images/a.png");
        assert_eq!(resolve("OEBPS/", "./ch1.xhtml"), "OEBPS/ch1.xhtml");
        assert_eq!(resolve("", "../../x.xhtml"), "x.xhtml");
        assert_eq!(resolve("OEBPS/", "/root.css"), "root.css");
        assert_eq!(resolve("a/", "b\\c.xhtml"), "a/b/c.xhtml");
    }

    #[test]
    fn decodes_escapes() {
        assert_eq!(percent_decode("Chapter%201.xhtml"), "Chapter 1.xhtml");
        assert_eq!(percent_decode("caf%C3%A9"), "café");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
    }

    #[test]
    fn splits_and_classifies() {
        assert_eq!(split_fragment("a.xhtml#n1"), ("a.xhtml", "n1"));
        assert_eq!(split_fragment("#n1"), ("", "n1"));
        assert_eq!(parent("OEBPS/content.opf"), "OEBPS/");
        assert_eq!(parent("content.opf"), "");
        assert!(is_external("https://example.com"));
        assert!(is_external("mailto:a@b.c"));
        assert!(!is_external("text/ch1.xhtml"));
        assert!(!is_external("ch1.xhtml#a:b"));
    }
}
