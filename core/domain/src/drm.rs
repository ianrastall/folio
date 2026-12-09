//! Recognising DRM. Folio does not remove DRM. It names the scheme a book
//! uses and the app that can open it, so the reader knows where to go.

use crate::{Error, ErrorKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drm {
    /// Adobe Content Server (ADEPT): libraries, Kobo, Google Play and many stores.
    Adobe,
    /// Readium LCP: libraries and some stores.
    ReadiumLcp,
    /// Apple FairPlay: Apple Books.
    Apple,
    /// Amazon Kindle.
    Kindle,
    /// Anything else, such as Kobo's own or FileOpen.
    Other,
}

impl Drm {
    /// What the reader can do instead.
    fn advice(self) -> &'static str {
        match self {
            Drm::Adobe => {
                "This book is protected with Adobe DRM, which Folio cannot open. Open it in Adobe Digital Editions, \
                 or in the app of the store or library it came from."
            }
            Drm::ReadiumLcp => {
                "This book is protected with Readium LCP, which Folio cannot open. Open it in Thorium Reader, \
                 or in the app of the library or store it came from."
            }
            Drm::Apple => {
                "This book is protected with Apple's DRM, which Folio cannot open. It can be read only in Apple Books, \
                 which is not available on Windows."
            }
            Drm::Kindle => {
                "This book is protected with Amazon's Kindle DRM, which Folio cannot open. Open it in the Kindle app."
            }
            Drm::Other => {
                "This book is protected with DRM, which Folio cannot open. Open it in the app of the store or library \
                 it came from."
            }
        }
    }

    pub fn error(self) -> Error {
        Error { kind: ErrorKind::Drm, message: self.advice().to_owned(), drm: Some(self) }
    }
}

const FONT_OBFUSCATION: [&str; 2] = ["http://www.idpf.org/2008/embedding", "http://ns.adobe.com/pdf/enc#RC"];

/// The DRM in a ZIP-packaged book (EPUB, or an LCP-protected PDF package),
/// from its file names and the text of `META-INF/encryption.xml` and
/// `META-INF/rights.xml`. Font obfuscation alone is not DRM.
pub fn in_package(names: &[&str], encryption: Option<&str>, rights: Option<&str>) -> Option<Drm> {
    let has = |wanted: &str| names.iter().any(|n| n.eq_ignore_ascii_case(wanted));
    let ends = |suffix: &str| names.iter().any(|n| n.to_ascii_lowercase().ends_with(suffix));
    if ends("license.lcpl") || encryption.is_some_and(|e| e.contains("readium.org/2014/01/lcp")) {
        return Some(Drm::ReadiumLcp);
    }
    if has("META-INF/sinf.xml") || encryption.is_some_and(|e| e.contains("itunes.apple.com")) {
        return Some(Drm::Apple);
    }
    if let Some(rights) = rights {
        return Some(if rights.contains("ns.adobe.com/adept") { Drm::Adobe } else { Drm::Other });
    }
    let encrypted = encryption.is_some_and(|e| algorithms(e).any(|a| !FONT_OBFUSCATION.contains(&a)));
    encrypted.then_some(Drm::Other)
}

/// The `Algorithm` attribute values of every `EncryptionMethod`, read
/// without a full XML parse so that a malformed file still counts.
fn algorithms(xml: &str) -> impl Iterator<Item = &str> {
    xml.split("EncryptionMethod").skip(1).filter_map(|chunk| {
        let start = chunk.find("Algorithm")?;
        let rest = &chunk[start + "Algorithm".len()..];
        let rest = rest.trim_start().strip_prefix('=')?.trim_start();
        let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let value = &rest[1..];
        value.find(quote).map(|end| &value[..end])
    })
}

/// The DRM named in a PDF's encryption dictionary, found by its security
/// handler. Called only for a PDF that PDFium could not open.
pub fn in_pdf(bytes: &[u8]) -> Option<Drm> {
    let contains = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    if contains(b"EBX_HANDLER") || contains(b"ADEPT") {
        Some(Drm::Adobe)
    } else if contains(b"/FOPN_") || contains(b"/Encrypt") && !contains(b"/Standard") {
        Some(Drm::Other)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_package_drm() {
        let adept = r#"<rights xmlns="http://ns.adobe.com/adept"/>"#;
        let aes = r#"<EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes128-cbc"/>"#;
        let fonts = r#"<enc:EncryptionMethod Algorithm='http://www.idpf.org/2008/embedding'/>"#;
        assert_eq!(in_package(&["META-INF/rights.xml"], Some(aes), Some(adept)), Some(Drm::Adobe));
        assert_eq!(in_package(&["META-INF/license.lcpl"], Some(aes), None), Some(Drm::ReadiumLcp));
        assert_eq!(in_package(&["license.lcpl", "publication.pdf"], None, None), Some(Drm::ReadiumLcp));
        assert_eq!(in_package(&["META-INF/sinf.xml"], None, None), Some(Drm::Apple));
        assert_eq!(in_package(&[], Some(aes), None), Some(Drm::Other));
        assert_eq!(in_package(&[], Some(fonts), None), None);
        assert_eq!(in_package(&[], None, None), None);
    }

    #[test]
    fn recognises_pdf_drm() {
        assert_eq!(in_pdf(b"<< /Filter /EBX_HANDLER /V 4 >>"), Some(Drm::Adobe));
        assert_eq!(in_pdf(b"<< /Filter /FOPN_foweb >>"), Some(Drm::Other));
        assert_eq!(in_pdf(b"/Encrypt 9 0 R << /Filter /Standard >>"), None);
        assert_eq!(in_pdf(b"%PDF-1.7 plain"), None);
        let error = Drm::Adobe.error();
        assert_eq!(error.kind, ErrorKind::Drm);
        assert!(error.message.contains("Adobe Digital Editions"));
    }
}
