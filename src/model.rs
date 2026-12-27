use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub path: String,
    pub service: String,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
pub enum Role {
    Caller,
    Declaration,
    Implementation,
    Http,
    Producer,
    Consumer,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub path: String,
    pub service: String,
    pub role: Role,
    pub line: u32,
    pub column: u32,
    pub end: u32,
    pub label: String,
    pub key: String,
    pub verb: String,
    pub route: String,
    pub target: String,
    pub tag: String,
}

impl Source {
    // Parsers work in UTF-8 byte offsets. OpenIDEA positions use UTF-16 code units.
    pub fn site(&self, offset: usize, role: Role, label: impl Into<String>) -> Site {
        let prefix = &self.text[..offset];
        let line = prefix.bytes().filter(|&b| b == b'\n').count() as u32;
        let column = prefix.rsplit('\n').next().unwrap().encode_utf16().count() as u32;
        let len = self.text[offset..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
            .map(char::len_utf16)
            .sum::<usize>();
        Site {
            path: self.path.clone(),
            service: self.service.clone(),
            role,
            line,
            column,
            end: column + len.max(1) as u32,
            label: label.into(),
            key: String::new(),
            verb: String::new(),
            route: String::new(),
            target: String::new(),
            tag: String::new(),
        }
    }
}

pub fn mask_comments(text: &str) -> String {
    mask(text, false)
}

pub fn mask_strings(text: &str) -> String {
    mask(text, true)
}

// Preserve byte offsets and line breaks, including in multi-byte comments.
fn mask(text: &str, strings: bool) -> String {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let rest = &bytes[i..];
        if rest.starts_with(b"//") {
            i += rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
        } else if rest.starts_with(b"/*") || rest.starts_with(b"<!--") {
            let (open, close) = if rest[0] == b'/' {
                (2, "*/")
            } else {
                (4, "-->")
            };
            i += open;
            i = text[i..]
                .find(close)
                .map_or(bytes.len(), |n| i + n + close.len());
        } else if matches!(bytes[i], b'\'' | b'"' | b'`') {
            let q = bytes[i];
            i += 1;
            while i < bytes.len() {
                let b = bytes[i];
                i += 1;
                if b == b'\\' && i < bytes.len() {
                    i += 1;
                } else if b == q || (b == b'\n' && q != b'`') {
                    break;
                }
            }
            if !strings {
                continue;
            }
        } else {
            i += 1;
            continue;
        }
        for byte in &mut out[start..i] {
            if !matches!(*byte, b'\r' | b'\n') {
                *byte = b' ';
            }
        }
    }
    String::from_utf8(out).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn comments_keep_positions_and_urls() {
        let s = Source {
            path: "A.java".into(),
            service: "a".into(),
            text: "/* 跨\n行 */ \"https://x\"; // 忽略\r\n\"🚀\"; send();".into(),
        };
        let code = mask_comments(&s.text);
        assert_eq!(code.len(), s.text.len());
        assert!(code.contains("https://x") && !code.contains("忽略"));
        assert!(!mask_strings(&s.text).contains("https"));
        let point = s.site(code.find("send").unwrap(), Role::Producer, "send");
        assert_eq!((point.line, point.column, point.end), (2, 6, 10));
    }
}
