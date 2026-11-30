//! Search in the documents of reflowable books.
//!
//! The reader page finds a match again by its ordinal, so both sides read a
//! document's text by the same rule:
//!
//! - the text of the body (or, without a body tag, of the whole document
//!   except its head), leaving out `script`, `style` and `template`;
//! - character references decoded (named, decimal and hexadecimal);
//! - soft hyphens removed, and every run of white space (Unicode
//!   White_Space) collapsed to one space, with none at the start;
//! - case folded one character at a time, a character whose lower case is
//!   longer than one character kept as it is;
//! - matches counted from the start, without overlapping, a whole-word
//!   match bounded by characters that are not letters or digits.
//!
//! `Assets/reader/reader.js` implements the same rule on the DOM.

use crate::book::SearchOptions;

/// The most matches listed for one document.
pub const MAX_DOCUMENT_HITS: usize = 1000;
/// Characters of context on each side of a match.
const CONTEXT: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextHit {
    /// Which match of the document this is, from 0.
    pub ordinal: u32,
    pub context: String,
}

/// The matches for `query` in an (X)HTML document.
pub fn search(markup: &str, query: &str, options: SearchOptions) -> Vec<TextHit> {
    let mut needle = Vec::new();
    let mut space = true;
    push_normalized(&mut needle, query, &mut space);
    if needle.last() == Some(&' ') {
        needle.pop();
    }
    if needle.is_empty() {
        return Vec::new();
    }
    let text = document_text(markup);
    let fold = |c: char| if options.match_case { c } else { fold(c) };
    let needle: Vec<char> = needle.into_iter().map(fold).collect();
    let haystack: Vec<char> = text.iter().copied().map(fold).collect();
    let word = |i: usize| haystack.get(i).is_some_and(|c| c.is_alphanumeric());
    let mut hits = Vec::new();
    let mut at = 0;
    let mut ordinal = 0;
    while at + needle.len() <= haystack.len() && hits.len() < MAX_DOCUMENT_HITS {
        let end = at + needle.len();
        if haystack[at..end] == needle[..] {
            let whole = !options.whole_word || ((at == 0 || !word(at - 1)) && !word(end));
            if whole {
                let before = at.saturating_sub(CONTEXT);
                let after = (end + CONTEXT).min(text.len());
                let mut context: String = text[before..after].iter().collect();
                context = context.trim().to_owned();
                if before > 0 {
                    context.insert(0, '…');
                }
                if after < text.len() {
                    context.push('…');
                }
                hits.push(TextHit { ordinal, context });
                ordinal += 1;
                at = end;
                continue;
            }
        }
        at += 1;
    }
    hits
}

/// Lower case of one character, or the character itself when its lower case is longer.
pub fn fold(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

fn push_normalized(out: &mut Vec<char>, text: &str, space: &mut bool) {
    for c in text.chars() {
        if c == '\u{ad}' {
            continue;
        }
        if c.is_whitespace() {
            if !*space {
                out.push(' ');
                *space = true;
            }
        } else {
            out.push(c);
            *space = false;
        }
    }
}

/// The normalized text of a document's body.
pub fn document_text(markup: &str) -> Vec<char> {
    let has_body = find_tag(markup, "body").is_some();
    let mut out = Vec::with_capacity(markup.len() / 2);
    let mut space = true;
    let mut in_body = !has_body;
    let mut rest = markup;
    while let Some(lt) = rest.find('<') {
        if in_body {
            push_normalized(&mut out, &decode_entities(&rest[..lt]), &mut space);
        }
        rest = &rest[lt..];
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.find("-->").map_or("", |end| &after[end + 3..]);
            continue;
        }
        if let Some(after) = rest.strip_prefix("<![CDATA[") {
            let end = after.find("]]>").unwrap_or(after.len());
            if in_body {
                push_normalized(&mut out, &after[..end], &mut space);
            }
            rest = after.get(end + 3..).unwrap_or("");
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            rest = rest.find('>').map_or("", |end| &rest[end + 1..]);
            continue;
        }
        let (name, closing, self_closing, length) = tag(rest);
        if name.is_empty() {
            // A "<" that starts no tag is text.
            if in_body {
                push_normalized(&mut out, "<", &mut space);
            }
            rest = &rest[1..];
            continue;
        }
        rest = &rest[length..];
        match (name.as_str(), closing) {
            ("body", false) => in_body = true,
            ("body", true) => in_body = false,
            ("script" | "style" | "template", false) if !self_closing => rest = skip_element(rest, &name),
            ("head", false) if !has_body && !self_closing => rest = skip_element(rest, "head"),
            _ => {}
        }
    }
    if in_body {
        push_normalized(&mut out, &decode_entities(rest), &mut space);
    }
    out
}

/// After an opening tag: the markup after its closing tag.
fn skip_element<'a>(rest: &'a str, name: &str) -> &'a str {
    let mut search = rest;
    loop {
        let Some(at) = search.find("</") else { return "" };
        let candidate = &search[at + 2..];
        let local = candidate.get(..name.len()).map(str::to_ascii_lowercase);
        let after_name = candidate.as_bytes().get(name.len()).copied();
        if local.as_deref() == Some(name) && after_name.is_none_or(|b| !b.is_ascii_alphanumeric()) {
            return candidate.find('>').map_or("", |end| &candidate[end + 1..]);
        }
        search = candidate;
    }
}

/// Whether the markup has the opening tag `name`.
fn find_tag(markup: &str, name: &str) -> Option<usize> {
    let mut rest = markup;
    let mut offset = 0;
    while let Some(at) = rest.find('<') {
        let (tag, closing, _, length) = tag(&rest[at..]);
        if !closing && tag == name {
            return Some(offset + at);
        }
        let step = at + length.max(1);
        offset += step;
        rest = &rest[step..];
    }
    None
}

/// A tag at the start of `text`: its lower-case local name (empty when
/// this is not a tag), whether it closes or closes itself, and its length.
fn tag(text: &str) -> (String, bool, bool, usize) {
    let bytes = text.as_bytes();
    let mut i = 1;
    let closing = bytes.get(1) == Some(&b'/');
    if closing {
        i += 1;
    }
    let start = i;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'-' | b':' | b'_' | b'.')) {
        i += 1;
    }
    if i == start || !bytes[start].is_ascii_alphabetic() {
        return (String::new(), false, false, 1);
    }
    let qualified = text[start..i].to_ascii_lowercase();
    let name = qualified.rsplit(':').next().unwrap_or_default().to_owned();
    // To the closing ">", skipping quoted attribute values.
    let mut quote = None;
    while i < bytes.len() {
        match (quote, bytes[i]) {
            (None, b'"' | b'\'') => quote = Some(bytes[i]),
            (Some(q), b) if b == q => quote = None,
            (None, b'>') => {
                let self_closing = i > 0 && bytes[i - 1] == b'/';
                return (name, closing, self_closing, i + 1);
            }
            _ => {}
        }
        i += 1;
    }
    (name, closing, false, bytes.len())
}

/// Decodes character references as an HTML parser does: named ones from
/// HTML 4 (and `&apos;`), decimal and hexadecimal ones, with 128–159 read
/// as Windows-1252.
pub fn decode_entities(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('&') {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest[1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '#')).map(|e| e + 1);
        let decoded = end.filter(|&e| rest.as_bytes().get(e) == Some(&b';') && e > 1).and_then(|e| {
            let entity = &rest[1..e];
            let c = if let Some(number) = entity.strip_prefix('#') {
                let value = match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => number.parse::<u32>().ok(),
                };
                value.map(numeric)
            } else {
                named(entity)
            };
            c.map(|c| (c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    std::borrow::Cow::Owned(out)
}

fn numeric(value: u32) -> char {
    const WINDOWS_1252: [u32; 32] = [
        0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x8D,
        0x017D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A,
        0x0153, 0x9D, 0x017E, 0x0178,
    ];
    let value = if (0x80..0xA0).contains(&value) { WINDOWS_1252[(value - 0x80) as usize] } else { value };
    match value {
        0 => '\u{fffd}',
        v => char::from_u32(v).unwrap_or('\u{fffd}'),
    }
}

/// HTML 4 named character references, and `apos`.
fn named(name: &str) -> Option<char> {
    const LATIN1: [&str; 96] = [
        "nbsp", "iexcl", "cent", "pound", "curren", "yen", "brvbar", "sect", "uml", "copy", "ordf", "laquo", "not",
        "shy", "reg", "macr", "deg", "plusmn", "sup2", "sup3", "acute", "micro", "para", "middot", "cedil", "sup1",
        "ordm", "raquo", "frac14", "frac12", "frac34", "iquest", "Agrave", "Aacute", "Acirc", "Atilde", "Auml",
        "Aring", "AElig", "Ccedil", "Egrave", "Eacute", "Ecirc", "Euml", "Igrave", "Iacute", "Icirc", "Iuml", "ETH",
        "Ntilde", "Ograve", "Oacute", "Ocirc", "Otilde", "Ouml", "times", "Oslash", "Ugrave", "Uacute", "Ucirc",
        "Uuml", "Yacute", "THORN", "szlig", "agrave", "aacute", "acirc", "atilde", "auml", "aring", "aelig", "ccedil",
        "egrave", "eacute", "ecirc", "euml", "igrave", "iacute", "icirc", "iuml", "eth", "ntilde", "ograve", "oacute",
        "ocirc", "otilde", "ouml", "divide", "oslash", "ugrave", "uacute", "ucirc", "uuml", "yacute", "thorn", "yuml",
    ];
    if let Some(i) = LATIN1.iter().position(|e| *e == name) {
        return char::from_u32(0xA0 + i as u32);
    }
    const OTHERS: &[(&str, u32)] = &[
        ("quot", 34),
        ("amp", 38),
        ("apos", 39),
        ("lt", 60),
        ("gt", 62),
        ("OElig", 338),
        ("oelig", 339),
        ("Scaron", 352),
        ("scaron", 353),
        ("Yuml", 376),
        ("fnof", 402),
        ("circ", 710),
        ("tilde", 732),
        ("Alpha", 913),
        ("Beta", 914),
        ("Gamma", 915),
        ("Delta", 916),
        ("Epsilon", 917),
        ("Zeta", 918),
        ("Eta", 919),
        ("Theta", 920),
        ("Iota", 921),
        ("Kappa", 922),
        ("Lambda", 923),
        ("Mu", 924),
        ("Nu", 925),
        ("Xi", 926),
        ("Omicron", 927),
        ("Pi", 928),
        ("Rho", 929),
        ("Sigma", 931),
        ("Tau", 932),
        ("Upsilon", 933),
        ("Phi", 934),
        ("Chi", 935),
        ("Psi", 936),
        ("Omega", 937),
        ("alpha", 945),
        ("beta", 946),
        ("gamma", 947),
        ("delta", 948),
        ("epsilon", 949),
        ("zeta", 950),
        ("eta", 951),
        ("theta", 952),
        ("iota", 953),
        ("kappa", 954),
        ("lambda", 955),
        ("mu", 956),
        ("nu", 957),
        ("xi", 958),
        ("omicron", 959),
        ("pi", 960),
        ("rho", 961),
        ("sigmaf", 962),
        ("sigma", 963),
        ("tau", 964),
        ("upsilon", 965),
        ("phi", 966),
        ("chi", 967),
        ("psi", 968),
        ("omega", 969),
        ("thetasym", 977),
        ("upsih", 978),
        ("piv", 982),
        ("ensp", 8194),
        ("emsp", 8195),
        ("thinsp", 8201),
        ("zwnj", 8204),
        ("zwj", 8205),
        ("lrm", 8206),
        ("rlm", 8207),
        ("ndash", 8211),
        ("mdash", 8212),
        ("lsquo", 8216),
        ("rsquo", 8217),
        ("sbquo", 8218),
        ("ldquo", 8220),
        ("rdquo", 8221),
        ("bdquo", 8222),
        ("dagger", 8224),
        ("Dagger", 8225),
        ("bull", 8226),
        ("hellip", 8230),
        ("permil", 8240),
        ("prime", 8242),
        ("Prime", 8243),
        ("lsaquo", 8249),
        ("rsaquo", 8250),
        ("oline", 8254),
        ("frasl", 8260),
        ("euro", 8364),
        ("image", 8465),
        ("weierp", 8472),
        ("real", 8476),
        ("trade", 8482),
        ("alefsym", 8501),
        ("larr", 8592),
        ("uarr", 8593),
        ("rarr", 8594),
        ("darr", 8595),
        ("harr", 8596),
        ("crarr", 8629),
        ("lArr", 8656),
        ("uArr", 8657),
        ("rArr", 8658),
        ("dArr", 8659),
        ("hArr", 8660),
        ("forall", 8704),
        ("part", 8706),
        ("exist", 8707),
        ("empty", 8709),
        ("nabla", 8711),
        ("isin", 8712),
        ("notin", 8713),
        ("ni", 8715),
        ("prod", 8719),
        ("sum", 8721),
        ("minus", 8722),
        ("lowast", 8727),
        ("radic", 8730),
        ("prop", 8733),
        ("infin", 8734),
        ("ang", 8736),
        ("and", 8743),
        ("or", 8744),
        ("cap", 8745),
        ("cup", 8746),
        ("int", 8747),
        ("there4", 8756),
        ("sim", 8764),
        ("cong", 8773),
        ("asymp", 8776),
        ("ne", 8800),
        ("equiv", 8801),
        ("le", 8804),
        ("ge", 8805),
        ("sub", 8834),
        ("sup", 8835),
        ("nsub", 8836),
        ("sube", 8838),
        ("supe", 8839),
        ("oplus", 8853),
        ("otimes", 8855),
        ("perp", 8869),
        ("sdot", 8901),
        ("lceil", 8968),
        ("rceil", 8969),
        ("lfloor", 8970),
        ("rfloor", 8971),
        ("lang", 9001),
        ("rang", 9002),
        ("loz", 9674),
        ("spades", 9824),
        ("clubs", 9827),
        ("hearts", 9829),
        ("diams", 9830),
    ];
    OTHERS.iter().find(|(n, _)| *n == name).and_then(|(_, c)| char::from_u32(*c))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(markup: &str) -> String {
        document_text(markup).into_iter().collect()
    }

    #[test]
    fn reads_body_text_as_the_reader_page_does() {
        let doc = "<?xml version='1.0'?><!DOCTYPE html><html><head><title>Title</title><style>p{}</style></head>\n\
                   <body>\n  <h1 class=\"a>b\">Chapter&#160;One</h1><!-- note -->\n<p>Caf&eacute; &amp; t\u{ad}ea,\t&#x201C;x&#8221;\
                   <script>var a = '<p>no</p>';</script></p>
<p>it&#146;s<br/> end &bogus; &lt;tag&gt;</p></body>\n<p>after</p></html>";
        assert_eq!(text(doc), "Chapter One Café & tea, “x” it’s end &bogus; <tag>");
        // Without a body tag, everything but the head.
        assert_eq!(text("<html><head><title>T</title></head><p>Hello</p>  <p>there</p></html>"), "Hello there");
    }

    #[test]
    fn counts_matches_with_case_and_word_options() {
        let doc = "<body><p>The cat sat. CAT-like cats; the Cat.</p></body>";
        let all = search(doc, "cat", SearchOptions::default());
        assert_eq!(all.iter().map(|h| h.ordinal).collect::<Vec<_>>(), vec![0, 1, 2, 3]);
        assert_eq!(all[0].context, "The cat sat. CAT-like cats; the Cat.");
        assert_eq!(search(doc, "cat", SearchOptions { match_case: true, whole_word: false }).len(), 2);
        assert_eq!(search(doc, "cat", SearchOptions { match_case: false, whole_word: true }).len(), 3);
        // White space in the query matches any run of white space, across tags.
        assert_eq!(search("<body><p>sat</p>\n<p>  down</p></body>", " sat   down ", SearchOptions::default()).len(), 1);
        assert!(search(doc, "   ", SearchOptions::default()).is_empty());
    }

    #[test]
    fn folds_one_character_at_a_time() {
        assert_eq!(fold('Ä'), 'ä');
        assert_eq!(fold('Σ'), 'σ');
        // "İ" lower-cases to two characters, so it stays.
        assert_eq!(fold('İ'), 'İ');
    }
}
