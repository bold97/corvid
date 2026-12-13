//! Security boundaries for Corvid.
//!
//! This crate owns policies every other crate must use.
//!
//! - HTML mail is sanitized to a small tag/attribute subset and converted to plain text for the
//!   egui reader. Scripts, styles, forms, frames, media, event handlers, and non-http(s)/mailto
//!   links are removed; images and other remote/embedded content never load.
//! - Saving an attachment treats the MIME name as hostile: it never becomes a path, name
//!   collisions never overwrite an existing file, and new files are owner-only on Unix.
//!
//! Type sniffing, archive checks, and TLS policy land in M7.

use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use ammonia::Builder;

/// What the reader may show from an HTML message.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SanitizedHtml {
    /// The sanitized markup (safe subset; no scripts, media, forms, or remote content).
    pub html: String,
    /// Plain text extracted from the sanitized markup, for egui.
    pub text: String,
    /// `http`/`https`/`mailto` links in document order, duplicates removed.
    pub links: Vec<String>,
    /// The original message tried to load images, media, frames, or embedded objects.
    pub blocked_remote_content: bool,
}

/// Sanitize untrusted HTML mail for display.
pub fn sanitize_html(html: &str) -> SanitizedHtml {
    let blocked_remote_content = looks_like_remote_content(html);

    let mut builder = Builder::default();
    builder.tags(safe_tags());
    builder.tag_attributes(safe_attributes());
    builder.url_schemes(HashSet::from(["http", "https", "mailto"]));
    builder.link_rel(Some("noopener noreferrer"));
    let html = builder.clean(html).to_string();

    SanitizedHtml {
        text: html_to_text(&html),
        links: extract_links(&html),
        blocked_remote_content,
        html,
    }
}

fn safe_tags() -> HashSet<&'static str> {
    HashSet::from([
        "p",
        "br",
        "div",
        "span",
        "strong",
        "b",
        "em",
        "i",
        "u",
        "s",
        "ul",
        "ol",
        "li",
        "a",
        "blockquote",
        "pre",
        "code",
        "hr",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "table",
        "thead",
        "tbody",
        "tr",
        "th",
        "td",
    ])
}

fn safe_attributes() -> HashMap<&'static str, HashSet<&'static str>> {
    HashMap::from([("a", HashSet::from(["href"]))])
}

/// Cheap pre-scan for content ammonia will strip; reported so the reader can say why an image
/// or layout is missing.
fn looks_like_remote_content(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    [
        "<img",
        "<video",
        "<audio",
        "<iframe",
        "<object",
        "<embed",
        "background=",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn extract_links(html: &str) -> Vec<String> {
    let mut links = Vec::new();
    let mut seen = HashSet::new();
    let mut rest = html;
    while let Some(start) = rest.find("href=\"") {
        let after = &rest[start + "href=\"".len()..];
        let Some(end) = after.find('"') else {
            break;
        };
        let href = &after[..end];
        if (href.starts_with("http://")
            || href.starts_with("https://")
            || href.starts_with("mailto:"))
            && seen.insert(href.to_owned())
        {
            links.push(href.to_owned());
        }
        rest = &after[end + 1..];
    }
    links
}

/// Convert sanitized, well-formed-enough HTML to plain text with block newlines.
fn html_to_text(html: &str) -> String {
    let mut text = String::new();
    let mut tag = String::new();
    let mut entity = String::new();
    let mut in_tag = false;
    let mut in_entity = false;

    for character in html.chars() {
        if in_tag {
            if character == '>' {
                in_tag = false;
                let name = tag
                    .trim_start_matches('/')
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .trim_end_matches('/')
                    .to_ascii_lowercase();
                if is_block(&name) || name == "br" {
                    push_newline(&mut text);
                }
                tag.clear();
            } else {
                tag.push(character);
            }
            continue;
        }
        if in_entity {
            if character == ';' {
                in_entity = false;
                match decode_entity(&entity) {
                    Some(decoded) => text.push(decoded),
                    None => {
                        text.push('&');
                        text.push_str(&entity);
                        text.push(';');
                    }
                }
                entity.clear();
            } else if entity.len() > 12 {
                in_entity = false;
                text.push('&');
                text.push_str(&entity);
                entity.clear();
                text.push(character);
            } else {
                entity.push(character);
            }
            continue;
        }
        match character {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '&' => {
                in_entity = true;
                entity.clear();
            }
            _ => text.push(character),
        }
    }
    if in_entity {
        text.push('&');
        text.push_str(&entity);
    }

    while text.contains("\n\n\n") {
        text = text.replace("\n\n\n", "\n\n");
    }
    text.trim().to_owned()
}

fn is_block(tag: &str) -> bool {
    matches!(
        tag,
        "p" | "div"
            | "li"
            | "blockquote"
            | "pre"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "tr"
            | "ul"
            | "ol"
            | "table"
    )
}

fn push_newline(text: &mut String) {
    if !text.ends_with('\n') {
        text.push('\n');
    }
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        _ if let Some(hex) = entity
            .strip_prefix("#x")
            .or_else(|| entity.strip_prefix("#X")) =>
        {
            u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
        }
        _ if let Some(decimal) = entity.strip_prefix('#') => {
            decimal.parse::<u32>().ok().and_then(char::from_u32)
        }
        _ => None,
    }
}

/// The longest file name we will create, in characters (not bytes).
const MAX_NAME_CHARS: usize = 120;

/// Turn an untrusted attachment name into a plain file name.
///
/// Both `/` and `\` are treated as separators, so only the last path component survives.
/// Control characters and Windows-reserved characters become `_`; trailing dots/spaces are
/// removed (Windows silently drops them, which can defeat extension checks); Windows device
/// names (`CON`, `NUL`, `COM1`, ...) get a leading `_`; an empty or dot-only name becomes
/// `attachment`. The result never contains a path separator, and is never `.` or `..`.
pub fn safe_file_name(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let mut cleaned: String = name
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(
                    character,
                    '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\\' | '/'
                )
            {
                '_'
            } else {
                character
            }
        })
        .collect();
    cleaned = cleaned.trim().trim_end_matches([' ', '.']).to_owned();

    if cleaned.is_empty() || cleaned.chars().all(|character| character == '.') {
        return "attachment".to_owned();
    }

    if cleaned.chars().count() > MAX_NAME_CHARS {
        cleaned = truncate_name(&cleaned);
    }

    let stem = cleaned
        .split('.')
        .next()
        .unwrap_or(&cleaned)
        .trim_end()
        .to_ascii_uppercase();
    if is_reserved_device(&stem) {
        cleaned.insert(0, '_');
    }
    cleaned
}

/// Keep the extension when a name is too long.
fn truncate_name(name: &str) -> String {
    let path = Path::new(name);
    let extension = path.extension().and_then(|value| value.to_str());
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or(name);
    let reserved = extension.map_or(0, |value| value.chars().count() + 1);
    let keep = MAX_NAME_CHARS.saturating_sub(reserved);
    let stem: String = stem.chars().take(keep).collect();
    match extension {
        Some(extension) if !extension.is_empty() => format!("{stem}.{extension}"),
        _ => stem,
    }
}

fn is_reserved_device(stem: &str) -> bool {
    matches!(
        stem,
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Write `data` into `dir` under a sanitized, unique name.
///
/// The file is created with `create_new`, so an existing file or symlink is never followed or
/// overwritten; on a collision the name gets a ` (1)`-style suffix. On Unix the file is created
/// with mode 0600. Returns the path actually written.
pub fn save_attachment(dir: &Path, name: &str, data: &[u8]) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let name = safe_file_name(name);

    for attempt in 0..100 {
        let candidate = dir.join(numbered_name(&name, attempt));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }

        match options.open(&candidate) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(data).and_then(|()| file.sync_all()) {
                    drop(file);
                    let _ = std::fs::remove_file(&candidate);
                    return Err(error);
                }
                return Ok(candidate);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }

    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free attachment name",
    ))
}

fn numbered_name(name: &str, attempt: usize) -> String {
    if attempt == 0 {
        return name.to_owned();
    }
    let path = Path::new(name);
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or(name);
    match path.extension().and_then(|value| value.to_str()) {
        Some(extension) if !extension.is_empty() => format!("{stem} ({attempt}).{extension}"),
        _ => format!("{stem} ({attempt})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_scripts_handlers_and_frames() {
        let sanitized = sanitize_html(
            r#"<p onclick="alert(1)">Hello <b>world</b></p><script>alert(1)</script><iframe src="https://evil.test"></iframe>"#,
        );
        assert!(sanitized.text.contains("Hello world"));
        assert!(!sanitized.html.contains("script"));
        assert!(!sanitized.html.contains("iframe"));
        assert!(!sanitized.html.contains("onclick"));
        assert!(sanitized.blocked_remote_content);
    }

    #[test]
    fn only_allows_safe_link_schemes() {
        let sanitized = sanitize_html(
            r#"<a href="javascript:alert(1)">bad</a> <a href="https://example.test/page">good</a> <a href="mailto:a@example.test">mail</a>"#,
        );
        assert!(!sanitized.html.contains("javascript:"));
        assert_eq!(
            sanitized.links,
            vec!["https://example.test/page", "mailto:a@example.test"]
        );
        assert!(!sanitized.blocked_remote_content);
    }

    #[test]
    fn removes_images_and_reports_blocked_content() {
        let sanitized = sanitize_html(r#"<p>Hi<img src="https://tracker.test/p.gif"></p>"#);
        assert!(sanitized.text.contains("Hi"));
        assert!(!sanitized.html.contains("<img"));
        assert!(sanitized.blocked_remote_content);
    }

    #[test]
    fn converts_to_text_with_blocks_and_entities() {
        let sanitized = sanitize_html(
            "<p>Tom &amp; Jerry</p><p>Second &#39;quoted&#39;</p><ul><li>One</li><li>Two</li></ul>",
        );
        assert!(sanitized.text.contains("Tom & Jerry"));
        assert!(sanitized.text.contains("Second 'quoted'"));
        assert!(sanitized.text.contains("One"));
        assert!(sanitized.text.contains("Two"));
        assert!(sanitized.text.contains('\n'));
    }

    #[test]
    fn malicious_html_corpus_is_neutralized() {
        let corpus = [
            "<script>alert(1)</script>",
            "<SCRIPT SRC=//evil.test/x.js></SCRIPT>",
            "<img src=x onerror=alert(1)>",
            "<svg onload=alert(1)>",
            "<iframe src=\"https://evil.test\"></iframe>",
            "<object data=\"https://evil.test\"></object>",
            "<embed src=\"https://evil.test\">",
            "<form action=\"https://evil.test\"><input name=x></form>",
            "<meta http-equiv=refresh content=\"0;url=https://evil.test\">",
            "<link rel=stylesheet href=\"https://evil.test/x.css\">",
            "<style>@import 'https://evil.test/x.css';</style>",
            "<a href=\"javascript:alert(1)\">x</a>",
            "<a href=\"data:text/html;base64,PHNjcmlwdD4=\">x</a>",
            "<a href=\"vbscript:msgbox(1)\">x</a>",
            "<a href=\"file:///etc/passwd\">x</a>",
            "<base href=\"https://evil.test/\">",
            "<div style=\"background:url(https://evil.test/x)\">x</div>",
            "<p onclick=alert(1)>x</p>",
            "<!--<script>alert(1)</script>-->",
            "<scr<script>ipt>alert(1)</script>",
            "<math><mi xlink:href=\"javascript:alert(1)\">x</mi></math>",
            "<template><img src=x onerror=alert(1)></template>",
        ];
        for payload in corpus {
            let sanitized = sanitize_html(payload);
            let lower = sanitized.html.to_ascii_lowercase();
            for forbidden in [
                "<script",
                "<iframe",
                "<object",
                "<embed",
                "<form",
                "<meta",
                "<link",
                "<base",
                "<svg",
                "<math",
                "<template",
                "javascript:",
                "vbscript:",
                "onerror=",
                "onload=",
                "onclick=",
            ] {
                assert!(
                    !lower.contains(forbidden),
                    "{forbidden} survived in {payload}: {}",
                    sanitized.html
                );
            }
            assert!(
                sanitized
                    .links
                    .iter()
                    .all(|link| link.starts_with("http://")
                        || link.starts_with("https://")
                        || link.starts_with("mailto:")),
                "unsafe link in {payload}: {:?}",
                sanitized.links
            );
        }
    }

    /// Raw `<...>` fragments in sanitized output, lowercased. Entity-escaped text is not a tag.
    fn raw_tags(html: &str) -> Vec<String> {
        let mut tags = Vec::new();
        let mut rest = html;
        while let Some(start) = rest.find('<') {
            let after = &rest[start..];
            let Some(end) = after.find('>') else {
                tags.push(after.to_ascii_lowercase());
                break;
            };
            tags.push(after[..=end].to_ascii_lowercase());
            rest = &after[end + 1..];
        }
        tags
    }

    #[test]
    fn sanitizer_survives_generated_hostile_markup() {
        // A deterministic, bounded fuzz over tag/attribute fragments. It is not a coverage-guided
        // fuzzer, but it exercises malformed nesting, broken quotes, entities, NUL bytes, and
        // Unicode on every test run without adding a toolchain dependency.
        const PIECES: &[&str] = &[
            "<script>",
            "</script>",
            "<img src=x onerror=alert(1)>",
            "<a href=\"javascript:alert(1)\">",
            "</a>",
            "<iframe src=\"https://evil.test\">",
            "</iframe>",
            "<svg onload=alert(1)>",
            "<math><mi xlink:href=\"data:text/html,x\">",
            "</math>",
            "<!--",
            "-->",
            "<p>",
            "</p>",
            "<div style=\"background:url(https://evil.test/x)\">",
            "</div>",
            "<style>@import 'x';</style>",
            "&#x3c;script&#x3e;",
            "&lt;img src=x onerror=alert(1)&gt;",
            "http://ok.example/",
            "<",
            ">",
            "\"",
            "'",
            "=",
            " ",
            "alert(1)",
            "\u{0}",
            "报告 & <b>",
            "<a href=\"mailto:x@example.test\">",
        ];
        let mut seed = 0x5eed_1234_u64;
        for _ in 0..400 {
            let mut payload = String::new();
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let pieces = (seed % 24 + 4) as usize;
            for _ in 0..pieces {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                payload.push_str(PIECES[(seed as usize) % PIECES.len()]);
            }
            let sanitized = sanitize_html(&payload);
            // Escaped text such as `&lt;img onerror=...&gt;` is inert; only raw tags can execute.
            for tag in raw_tags(&sanitized.html) {
                for forbidden in [
                    "<script",
                    "<iframe",
                    "<svg",
                    "<math",
                    "<style",
                    "<img",
                    "<object",
                    "<embed",
                    "<form",
                    "onerror",
                    "onload",
                    "onclick",
                    "href=\"javascript:",
                    "href=\"data:",
                    "href=\"vbscript:",
                ] {
                    assert!(
                        !tag.contains(forbidden),
                        "{forbidden} survived in tag {tag} from {payload:?}: {}",
                        sanitized.html
                    );
                }
            }
            assert!(
                sanitized
                    .links
                    .iter()
                    .all(|link| link.starts_with("http://")
                        || link.starts_with("https://")
                        || link.starts_with("mailto:")),
                "unsafe link in {payload:?}: {:?}",
                sanitized.links
            );
        }
    }

    #[test]
    fn keeps_a_plain_name() {
        assert_eq!(safe_file_name("notes.txt"), "notes.txt");
        assert_eq!(safe_file_name("报告.pdf"), "报告.pdf");
    }

    #[test]
    fn strips_path_traversal_and_windows_paths() {
        assert_eq!(safe_file_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_file_name("..\\..\\Windows\\win.ini"), "win.ini");
        assert_eq!(safe_file_name("C:\\Users\\me\\report.pdf"), "report.pdf");
        assert_eq!(safe_file_name("/tmp/evil.sh"), "evil.sh");
        assert_eq!(safe_file_name("dir/"), "attachment");
        assert_eq!(safe_file_name(".."), "attachment");
        assert_eq!(safe_file_name("   "), "attachment");
        assert_eq!(safe_file_name(""), "attachment");
    }

    #[test]
    fn removes_reserved_characters_and_controls() {
        assert_eq!(
            safe_file_name("a<b>c:d\"e|f?g*h.txt"),
            "a_b_c_d_e_f_g_h.txt"
        );
        assert_eq!(safe_file_name("line\nbreak.txt"), "line_break.txt");
        assert_eq!(safe_file_name("nul\u{0}byte.txt"), "nul_byte.txt");
        assert_eq!(safe_file_name("trailing."), "trailing");
    }

    #[test]
    fn avoids_windows_device_names() {
        assert_eq!(safe_file_name("CON"), "_CON");
        assert_eq!(safe_file_name("con.txt"), "_con.txt");
        assert_eq!(safe_file_name("COM1.log"), "_COM1.log");
        assert_eq!(safe_file_name("console.txt"), "console.txt");
    }

    #[test]
    fn truncates_long_names_and_keeps_the_extension() {
        let name = format!("{}.txt", "a".repeat(300));
        let safe = safe_file_name(&name);
        assert!(safe.chars().count() <= MAX_NAME_CHARS);
        assert!(safe.ends_with(".txt"));
    }

    #[test]
    fn saves_without_overwriting() {
        let dir = tempfile::tempdir().expect("temp dir");
        let first = save_attachment(dir.path(), "notes.txt", b"one").expect("first");
        let second = save_attachment(dir.path(), "notes.txt", b"two").expect("second");
        assert_eq!(first.file_name().unwrap(), "notes.txt");
        assert_eq!(second.file_name().unwrap(), "notes (1).txt");
        assert_eq!(std::fs::read(&first).expect("read first"), b"one");
        assert_eq!(std::fs::read(&second).expect("read second"), b"two");
    }

    #[test]
    fn writes_inside_the_chosen_directory() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = save_attachment(dir.path(), "../../evil.txt", b"x").expect("save");
        assert_eq!(path, dir.path().join("evil.txt"));
        assert!(path.starts_with(dir.path()));
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_an_existing_symlink() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().expect("temp dir");
        let outside = tempfile::tempdir().expect("outside dir");
        let target = outside.path().join("target.txt");
        std::fs::write(&target, b"do not touch").expect("target");
        symlink(&target, dir.path().join("notes.txt")).expect("symlink");

        let saved = save_attachment(dir.path(), "notes.txt", b"new").expect("save");
        assert_eq!(saved.file_name().unwrap(), "notes (1).txt");
        assert_eq!(
            std::fs::read(&target).expect("read target"),
            b"do not touch",
            "the symlink target must not be overwritten"
        );
    }
}
