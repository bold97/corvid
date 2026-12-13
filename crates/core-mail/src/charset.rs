//! Charset decoding for raw text parts.
//!
//! `mail-parser` decodes the charsets it knows when the `full_encoding` feature is on. This
//! helper covers the remaining cases: a declared charset we can name, or a guess from the bytes.
//! It never panics and never returns invalid UTF-8.

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::Encoding;

/// Decode `bytes` as `declared` when known, otherwise guess the encoding.
pub fn decode(bytes: &[u8], declared: Option<&str>) -> String {
    if let Some(encoding) = declared.and_then(|label| Encoding::for_label(label.as_bytes())) {
        return encoding.decode(bytes).0.into_owned();
    }

    // ISO-2022-JP is allowed here because this decodes mail, not a page that runs scripts.
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Allow);
    detector.feed(bytes, true);
    let encoding = detector.guess(None, Utf8Detection::Allow);
    encoding.decode(bytes).0.into_owned()
}

#[cfg(test)]
mod tests {
    use super::decode;

    #[test]
    fn decodes_gbk_when_declared() {
        let (bytes, _, _) = encoding_rs::GBK.encode("你好，世界");
        assert_eq!(decode(&bytes, Some("gbk")), "你好，世界");
    }

    #[test]
    fn decodes_utf8_without_a_declaration() {
        assert_eq!(decode("hello 世界".as_bytes(), None), "hello 世界");
    }
}
