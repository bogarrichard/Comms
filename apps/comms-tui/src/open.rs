//! Handing links and files to the system's own programs, and finding the
//! links in a message.
//!
//! Only `http` and `https` addresses ever leave Comms as links, and files are
//! only opened by absolute path, so nothing a message says can start a
//! program or smuggle an option into the opener.

use std::path::Path;
use std::process::{Command, Stdio};

use comms_domain::{ContentBlock, Inline};

/// Longest link we accept.
const MAX_URL: usize = 2048;

/// A web address that is safe to hand to the browser.
pub fn is_web_url(s: &str) -> bool {
    let rest = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"));
    let Some(rest) = rest else { return false };
    s.len() <= MAX_URL
        && !rest.is_empty()
        && !rest.starts_with(['/', '?', '#'])
        && !s.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Start the opener for `arg` (a web address or an absolute path). The opener
/// runs detached with no terminal; true when it started.
pub fn launch(arg: &str) -> bool {
    #[cfg(target_os = "linux")]
    let mut cmd = Command::new("xdg-open");
    #[cfg(target_os = "macos")]
    let mut cmd = Command::new("open");
    #[cfg(target_os = "windows")]
    let mut cmd = Command::new("explorer");
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    return {
        let _ = arg;
        false
    };
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    match cmd
        .arg(arg)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            // Reap it when it ends so no zombie is left behind.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            true
        }
        Err(_) => false,
    }
}

/// An absolute path to an existing file, as the opener's argument.
pub fn file_arg(path: &Path) -> Option<String> {
    (path.is_absolute() && path.is_file()).then(|| path.to_string_lossy().into_owned())
}

/// A link found in a message: where it goes and what the message calls it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub url: String,
    pub label: String,
}

/// The web links of a message, in order, without repeats: formatted links
/// and bare addresses typed into the text.
pub fn links_in(blocks: &[ContentBlock]) -> Vec<Link> {
    let mut found: Vec<Link> = Vec::new();
    collect(blocks, &mut found);
    found.truncate(20);
    found
}

fn push(found: &mut Vec<Link>, url: &str, label: &str) {
    if is_web_url(url) && !found.iter().any(|l| l.url == url) {
        found.push(Link {
            url: url.to_owned(),
            label: label.to_owned(),
        });
    }
}

fn collect(blocks: &[ContentBlock], found: &mut Vec<Link>) {
    for b in blocks {
        match b {
            ContentBlock::Paragraph { inlines } | ContentBlock::ListItem { inlines } => {
                for i in inlines {
                    match i {
                        Inline::Link { text, url } => push(found, url, text),
                        Inline::Text { text, .. } => bare_urls(text, found),
                        _ => {}
                    }
                }
            }
            ContentBlock::Quote { blocks } => collect(blocks, found),
            ContentBlock::CodeBlock { .. } | ContentBlock::Unsupported { .. } => {}
        }
    }
}

fn bare_urls(text: &str, found: &mut Vec<Link>) {
    let mut rest = text;
    while let Some(at) = rest.find("http") {
        let tail = &rest[at..];
        if tail.starts_with("https://") || tail.starts_with("http://") {
            let end = tail
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '|'))
                .unwrap_or(tail.len());
            let url = tail[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']']);
            push(found, url, "");
            rest = &tail[end.max(4)..];
        } else {
            rest = &tail[4..];
        }
    }
}

/// `1.5 MB`, `320 KB`, `12 B`.
pub fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b >= KB * KB * KB {
        format!("{:.1} GB", b / (KB * KB * KB))
    } else if b >= KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn para(inlines: Vec<Inline>) -> Vec<ContentBlock> {
        vec![ContentBlock::Paragraph { inlines }]
    }

    #[test]
    fn only_plain_web_addresses_count() {
        assert!(is_web_url("https://example.org/a?b=1#c"));
        assert!(is_web_url("http://localhost:8080"));
        for bad in [
            "",
            "https://",
            "https:///etc/passwd",
            "ftp://example.org",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "-- --help",
            "https://example.org/a b",
            "https://example.org/\u{1b}[31m",
            "HTTPS-looking",
        ] {
            assert!(!is_web_url(bad), "{bad:?}");
        }
        assert!(!is_web_url(&format!("https://e.org/{}", "a".repeat(3000))));
    }

    #[test]
    fn links_come_from_formatted_links_and_bare_addresses_without_repeats() {
        let blocks = para(vec![
            Inline::text("see "),
            Inline::Link {
                text: "the plan".into(),
                url: "https://plan.example/x".into(),
            },
            Inline::text(
                " or https://docs.example/y, and (https://docs.example/y). Also ftp://no.example and https://plan.example/x",
            ),
        ]);
        let links = links_in(&blocks);
        let urls: Vec<&str> = links.iter().map(|l| l.url.as_str()).collect();
        assert_eq!(urls, ["https://plan.example/x", "https://docs.example/y"]);
        assert_eq!(links[0].label, "the plan");
    }

    #[test]
    fn a_link_with_a_dangerous_scheme_is_dropped() {
        let blocks = para(vec![Inline::Link {
            text: "click".into(),
            url: "javascript:alert(1)".into(),
        }]);
        assert!(links_in(&blocks).is_empty());
    }

    #[test]
    fn code_is_not_scanned() {
        let blocks = vec![ContentBlock::CodeBlock {
            text: "curl https://example.org".into(),
        }];
        assert!(links_in(&blocks).is_empty());
    }

    #[test]
    fn sizes_read_naturally() {
        assert_eq!(human_size(12), "12 B");
        assert_eq!(human_size(2048), "2 KB");
        assert_eq!(human_size(5 * 1024 * 1024 + 512 * 1024), "5.5 MB");
    }

    #[test]
    fn only_absolute_existing_files_are_handed_over() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.txt");
        std::fs::write(&f, "x").unwrap();
        assert!(file_arg(&f).is_some());
        assert!(file_arg(Path::new("a.txt")).is_none());
        assert!(file_arg(dir.path()).is_none(), "a directory is not a file");
        assert!(file_arg(&dir.path().join("missing")).is_none());
    }
}
