//! Lightweight pure-Rust lexical syntax highlighter mapped to `mer`'s active ANSI theme.
//!
//! Stateless per-line tokenization: zero external dependencies, zero C bindings, and sub-millisecond
//! highlighting for hundreds of diff lines.

use std::ops::Range;

/// Supported languages for lightweight lexical highlighting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Rust,
    TypeScript,
    JavaScript,
    Json,
    Toml,
    Yaml,
    Shell,
    Html,
    Css,
    Sql,
    Python,
    Go,
    CStyle,
    Markdown,
    Plain,
}

impl Language {
    /// Detects a language from a file path's extension or filename.
    pub fn from_path(path: &str) -> Self {
        let name = path.rsplit('/').next().unwrap_or(path);
        let lower = name.to_ascii_lowercase();
        if lower == "dockerfile" || lower == "makefile" {
            return Self::Shell;
        }
        match lower.rsplit_once('.').map(|(_, ext)| ext) {
            Some("sh" | "zsh" | "bash") => Self::Shell,
            Some("rs") => Self::Rust,
            Some("ts" | "tsx" | "mts" | "cts") => Self::TypeScript,
            Some("js" | "jsx" | "mjs" | "cjs") => Self::JavaScript,
            Some("json" | "jsonc") => Self::Json,
            Some("toml") => Self::Toml,
            Some("yml" | "yaml") => Self::Yaml,
            Some("html" | "htm" | "xml" | "svg") => Self::Html,
            Some("css" | "scss" | "less") => Self::Css,
            Some("sql") => Self::Sql,
            Some("py") => Self::Python,
            Some("go") => Self::Go,
            Some("c" | "h" | "cc" | "cpp" | "hpp" | "cs" | "java" | "kt" | "swift") => Self::CStyle,
            Some("md" | "markdown") => Self::Markdown,
            _ => Self::Plain,
        }
    }

    const fn line_comment(self) -> Option<&'static str> {
        match self {
            Self::Rust
            | Self::TypeScript
            | Self::JavaScript
            | Self::Go
            | Self::CStyle
            | Self::Css => Some("//"),
            Self::Toml | Self::Yaml | Self::Shell | Self::Python => Some("#"),
            Self::Sql => Some("--"),
            Self::Json | Self::Html | Self::Markdown | Self::Plain => None,
        }
    }

    #[allow(clippy::too_many_lines)] // static keyword lookup table
    fn is_keyword(self, word: &str) -> bool {
        match self {
            Self::Rust => matches!(
                word,
                "as" | "async"
                    | "await"
                    | "break"
                    | "const"
                    | "continue"
                    | "crate"
                    | "else"
                    | "enum"
                    | "extern"
                    | "false"
                    | "fn"
                    | "for"
                    | "if"
                    | "impl"
                    | "in"
                    | "let"
                    | "loop"
                    | "match"
                    | "mod"
                    | "move"
                    | "mut"
                    | "pub"
                    | "ref"
                    | "return"
                    | "self"
                    | "Self"
                    | "static"
                    | "struct"
                    | "super"
                    | "trait"
                    | "true"
                    | "type"
                    | "unsafe"
                    | "use"
                    | "where"
                    | "while"
            ),
            Self::TypeScript | Self::JavaScript => matches!(
                word,
                "as" | "async"
                    | "await"
                    | "break"
                    | "case"
                    | "catch"
                    | "class"
                    | "const"
                    | "continue"
                    | "default"
                    | "delete"
                    | "do"
                    | "else"
                    | "enum"
                    | "export"
                    | "extends"
                    | "false"
                    | "finally"
                    | "for"
                    | "from"
                    | "function"
                    | "if"
                    | "implements"
                    | "import"
                    | "in"
                    | "instanceof"
                    | "interface"
                    | "let"
                    | "new"
                    | "null"
                    | "of"
                    | "private"
                    | "protected"
                    | "public"
                    | "readonly"
                    | "return"
                    | "static"
                    | "super"
                    | "switch"
                    | "this"
                    | "throw"
                    | "true"
                    | "try"
                    | "type"
                    | "typeof"
                    | "undefined"
                    | "var"
                    | "void"
                    | "while"
                    | "yield"
            ),
            Self::Python => matches!(
                word,
                "and"
                    | "as"
                    | "assert"
                    | "async"
                    | "await"
                    | "break"
                    | "class"
                    | "continue"
                    | "def"
                    | "del"
                    | "elif"
                    | "else"
                    | "except"
                    | "False"
                    | "finally"
                    | "for"
                    | "from"
                    | "global"
                    | "if"
                    | "import"
                    | "in"
                    | "is"
                    | "lambda"
                    | "None"
                    | "nonlocal"
                    | "not"
                    | "or"
                    | "pass"
                    | "raise"
                    | "return"
                    | "True"
                    | "try"
                    | "while"
                    | "with"
                    | "yield"
            ),
            Self::Go => matches!(
                word,
                "break"
                    | "case"
                    | "chan"
                    | "const"
                    | "continue"
                    | "default"
                    | "defer"
                    | "else"
                    | "fallthrough"
                    | "false"
                    | "for"
                    | "func"
                    | "go"
                    | "goto"
                    | "if"
                    | "import"
                    | "interface"
                    | "map"
                    | "nil"
                    | "package"
                    | "range"
                    | "return"
                    | "select"
                    | "struct"
                    | "switch"
                    | "true"
                    | "type"
                    | "var"
            ),
            Self::CStyle => matches!(
                word,
                "async"
                    | "await"
                    | "bool"
                    | "break"
                    | "case"
                    | "catch"
                    | "class"
                    | "const"
                    | "continue"
                    | "default"
                    | "do"
                    | "else"
                    | "enum"
                    | "false"
                    | "final"
                    | "finally"
                    | "for"
                    | "if"
                    | "import"
                    | "in"
                    | "int"
                    | "interface"
                    | "namespace"
                    | "new"
                    | "null"
                    | "override"
                    | "private"
                    | "protected"
                    | "public"
                    | "return"
                    | "static"
                    | "struct"
                    | "switch"
                    | "this"
                    | "throw"
                    | "true"
                    | "try"
                    | "using"
                    | "var"
                    | "virtual"
                    | "void"
                    | "while"
            ),
            Self::Shell => matches!(
                word,
                "case"
                    | "do"
                    | "done"
                    | "elif"
                    | "else"
                    | "esac"
                    | "export"
                    | "fi"
                    | "for"
                    | "function"
                    | "if"
                    | "in"
                    | "local"
                    | "return"
                    | "set"
                    | "then"
                    | "until"
                    | "while"
            ),
            Self::Sql => matches!(
                word.to_ascii_uppercase().as_str(),
                "ALTER"
                    | "AND"
                    | "AS"
                    | "ASC"
                    | "BY"
                    | "CREATE"
                    | "DELETE"
                    | "DESC"
                    | "DROP"
                    | "FROM"
                    | "GROUP"
                    | "HAVING"
                    | "IN"
                    | "INNER"
                    | "INSERT"
                    | "INTO"
                    | "IS"
                    | "JOIN"
                    | "LEFT"
                    | "LIMIT"
                    | "NOT"
                    | "NULL"
                    | "ON"
                    | "OR"
                    | "ORDER"
                    | "OUTER"
                    | "RIGHT"
                    | "SELECT"
                    | "SET"
                    | "TABLE"
                    | "UPDATE"
                    | "VALUES"
                    | "WHERE"
            ),
            Self::Json | Self::Toml | Self::Yaml => matches!(word, "true" | "false" | "null"),
            Self::Html | Self::Css | Self::Markdown | Self::Plain => false,
        }
    }
}

/// Semantic token category mapped to `Palette::ansi` in `mer-ui`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Plain,
    Keyword,
    Type,
    String,
    Number,
    Comment,
    Macro,
    Property,
}

/// A highlighted byte slice within a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenSpan {
    pub range: Range<usize>,
    pub kind: TokenKind,
}

fn push_span(out: &mut Vec<TokenSpan>, range: Range<usize>, kind: TokenKind) {
    if range.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.kind == kind
        && last.range.end == range.start
    {
        last.range.end = range.end;
        return;
    }
    out.push(TokenSpan { range, kind });
}

fn scan_quoted(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == quote {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Tokenizes one line of `lang` into contiguous non-overlapping [`TokenSpan`]s covering `0..line.len()`.
#[allow(clippy::too_many_lines)] // straightforward single-pass lexer
pub fn highlight_line(lang: Language, line: &str) -> Vec<TokenSpan> {
    if line.is_empty() {
        return Vec::new();
    }
    if lang == Language::Plain {
        return vec![TokenSpan { range: 0..line.len(), kind: TokenKind::Plain }];
    }
    if lang == Language::Markdown {
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            return vec![TokenSpan { range: 0..line.len(), kind: TokenKind::Keyword }];
        }
        if trimmed.starts_with("```") {
            return vec![TokenSpan { range: 0..line.len(), kind: TokenKind::Comment }];
        }
    }
    if lang == Language::Toml && line.trim_start().starts_with('[') {
        return vec![TokenSpan { range: 0..line.len(), kind: TokenKind::Type }];
    }

    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        // Line comment check.
        if let Some(prefix) = lang.line_comment()
            && line[i..].starts_with(prefix)
        {
            push_span(&mut out, i..bytes.len(), TokenKind::Comment);
            break;
        }
        // Rust attribute `#[...]` or decorator `@...`
        if (lang == Language::Rust && line[i..].starts_with("#["))
            || (matches!(lang, Language::TypeScript | Language::Python) && bytes[i] == b'@')
        {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (is_ident_continue(bytes[i])
                    || bytes[i] == b'['
                    || bytes[i] == b']'
                    || bytes[i] == b':')
            {
                i += 1;
            }
            push_span(&mut out, start..i, TokenKind::Macro);
            continue;
        }
        // Quoted strings.
        if bytes[i] == b'"' || bytes[i] == b'`' || (bytes[i] == b'\'' && lang != Language::Rust) {
            let start = i;
            let end = scan_quoted(bytes, start, bytes[i]);
            // In JSON, a string followed by `:` is a property key.
            let mut kind = TokenKind::String;
            if lang == Language::Json {
                let rest = line[end..].trim_start();
                if rest.starts_with(':') {
                    kind = TokenKind::Property;
                }
            }
            push_span(&mut out, start..end, kind);
            i = end;
            continue;
        }
        // Rust char literal `'a'` or lifetime `'static`.
        if lang == Language::Rust && bytes[i] == b'\'' {
            let start = i;
            if i + 2 < bytes.len() && bytes[i + 2] == b'\'' {
                i += 3;
                push_span(&mut out, start..i, TokenKind::String);
                continue;
            }
            if i + 1 < bytes.len() && is_ident_start(bytes[i + 1]) {
                i += 1;
                while i < bytes.len() && is_ident_continue(bytes[i]) {
                    i += 1;
                }
                push_span(&mut out, start..i, TokenKind::Macro);
                continue;
            }
        }
        // Numbers.
        if bytes[i].is_ascii_digit() {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_hexdigit()
                    || matches!(bytes[i], b'_' | b'.' | b'x' | b'X' | b'b' | b'o'))
            {
                i += 1;
            }
            push_span(&mut out, start..i, TokenKind::Number);
            continue;
        }
        // Identifiers, keywords, types, macros, properties.
        if is_ident_start(bytes[i]) {
            let start = i;
            i += 1;
            while i < bytes.len() && is_ident_continue(bytes[i]) {
                i += 1;
            }
            let word = &line[start..i];
            let kind = if lang == Language::Rust && i < bytes.len() && bytes[i] == b'!' {
                i += 1;
                TokenKind::Macro
            } else if lang.is_keyword(word) {
                TokenKind::Keyword
            } else if matches!(lang, Language::Toml | Language::Yaml)
                && line[i..].trim_start().starts_with(['=', ':'])
            {
                TokenKind::Property
            } else if word.as_bytes()[0].is_ascii_uppercase()
                && word.bytes().any(|b| b.is_ascii_lowercase())
            {
                TokenKind::Type
            } else {
                TokenKind::Plain
            };
            push_span(&mut out, start..i, kind);
            continue;
        }

        // Advance one UTF-8 character as plain punctuation/whitespace.
        let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
        push_span(&mut out, i..i + ch_len, TokenKind::Plain);
        i += ch_len;
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_rust_keywords_types_strings_and_comments() {
        let line = r#"pub fn render(ctx: &Context) -> String { format!("ok") } // end"#;
        let spans = highlight_line(Language::Rust, line);
        assert_eq!(spans.last().unwrap().kind, TokenKind::Comment);
        assert!(
            spans.iter().any(|s| &line[s.range.clone()] == "pub" && s.kind == TokenKind::Keyword)
        );
        assert!(
            spans.iter().any(|s| &line[s.range.clone()] == "Context" && s.kind == TokenKind::Type)
        );
        assert!(
            spans.iter().any(|s| &line[s.range.clone()] == "format!" && s.kind == TokenKind::Macro)
        );
        assert!(
            spans.iter().any(|s| &line[s.range.clone()] == "\"ok\"" && s.kind == TokenKind::String)
        );
        // Spans must cover the whole line contiguously.
        let covered: usize = spans.iter().map(|s| s.range.len()).sum();
        assert_eq!(covered, line.len());
    }

    #[test]
    fn highlights_json_properties_and_values() {
        let line = r#"  "enabled": true, "count": 42"#;
        let spans = highlight_line(Language::Json, line);
        assert!(
            spans
                .iter()
                .any(|s| &line[s.range.clone()] == "\"enabled\"" && s.kind == TokenKind::Property)
        );
        assert!(
            spans.iter().any(|s| &line[s.range.clone()] == "true" && s.kind == TokenKind::Keyword)
        );
        assert!(
            spans.iter().any(|s| &line[s.range.clone()] == "42" && s.kind == TokenKind::Number)
        );
    }

    #[test]
    fn detects_language_from_paths() {
        assert_eq!(Language::from_path("crates/mer-ui/src/theme.rs"), Language::Rust);
        assert_eq!(Language::from_path("src/app.component.ts"), Language::TypeScript);
        assert_eq!(Language::from_path("Cargo.toml"), Language::Toml);
        assert_eq!(Language::from_path("README.md"), Language::Markdown);
        assert_eq!(Language::from_path("unknown.xyz"), Language::Plain);
    }
}
