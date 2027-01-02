//! The span-based lossless lexer.
//!
//! The lexer only classifies runs of characters; it never guesses at syntax,
//! never copies text and never produces diagnostics. Every token is at least
//! one byte long and ends on a UTF-8 character boundary, so concatenating the
//! token texts reproduces the input exactly. See
//! `docs/markdown-frontend.zh-CN.md` §4.

use crate::green::GreenToken;
use crate::syntax_kind::TokenKind;

/// How a character is grouped into tokens.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    /// Consecutive characters of this class merge into one token.
    Run(TokenKind),
    /// Each character is a token of its own.
    Single(TokenKind),
}

/// Classifies a character that is not a line ending.
fn classify(c: char) -> Class {
    match c {
        '#' => Class::Run(TokenKind::HashRun),
        '*' => Class::Run(TokenKind::AsteriskRun),
        '_' => Class::Run(TokenKind::UnderscoreRun),
        '`' => Class::Run(TokenKind::BacktickRun),
        '~' => Class::Run(TokenKind::TildeRun),
        '$' => Class::Run(TokenKind::DollarRun),
        '-' => Class::Run(TokenKind::HyphenRun),
        '=' => Class::Run(TokenKind::EqualsRun),
        '\\' => Class::Single(TokenKind::Backslash),
        '^' => Class::Single(TokenKind::Caret),
        '>' => Class::Single(TokenKind::GreaterThan),
        '<' => Class::Single(TokenKind::LessThan),
        '[' => Class::Single(TokenKind::OpenBracket),
        ']' => Class::Single(TokenKind::CloseBracket),
        '(' => Class::Single(TokenKind::OpenParen),
        ')' => Class::Single(TokenKind::CloseParen),
        '!' => Class::Single(TokenKind::Bang),
        '|' => Class::Single(TokenKind::Pipe),
        '+' => Class::Single(TokenKind::Plus),
        '.' => Class::Single(TokenKind::Period),
        ':' => Class::Single(TokenKind::Colon),
        '"' | '\'' => Class::Single(TokenKind::Quote),
        '&' => Class::Single(TokenKind::Ampersand),
        ';' => Class::Single(TokenKind::Semicolon),
        c if c.is_ascii_punctuation() => Class::Single(TokenKind::OtherPunct),
        c if c.is_whitespace() => Class::Run(TokenKind::Whitespace),
        _ => Class::Run(TokenKind::Text),
    }
}

/// Returns `true` when `kind` is a run kind whose every character is `c`.
fn run_char(kind: TokenKind) -> Option<char> {
    match kind {
        TokenKind::HashRun => Some('#'),
        TokenKind::AsteriskRun => Some('*'),
        TokenKind::UnderscoreRun => Some('_'),
        TokenKind::BacktickRun => Some('`'),
        TokenKind::TildeRun => Some('~'),
        TokenKind::DollarRun => Some('$'),
        TokenKind::HyphenRun => Some('-'),
        TokenKind::EqualsRun => Some('='),
        _ => None,
    }
}

/// Splits `text` into lossless tokens.
///
/// This is the only tokenizer in the crate: the block parser lexes every byte
/// range it assigns to a node with it, so any consumer that needs to re-lex a
/// piece of source text gets exactly the same tokens.
#[must_use]
pub fn tokenize(text: &str) -> Tokens<'_> {
    Tokens { rest: text }
}

/// The iterator returned by [`tokenize`].
#[derive(Clone, Debug)]
pub struct Tokens<'a> {
    rest: &'a str,
}

/// Fast ASCII classification table (bytes `0..128`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum AsciiClass {
    LineEnding,
    Text,
    Whitespace,
    /// Consecutive identical ASCII bytes merge into one token.
    SameByteRun(TokenKind),
    /// Each ASCII byte is a single-byte token.
    Single(TokenKind),
}

const ASCII_LUT: [AsciiClass; 128] = {
    let mut table = [AsciiClass::Text; 128];
    let mut b = 0_usize;
    while b < 128 {
        let byte = b as u8;
        table[b] = match byte {
            b'\n' | b'\r' => AsciiClass::LineEnding,
            b'#' => AsciiClass::SameByteRun(TokenKind::HashRun),
            b'*' => AsciiClass::SameByteRun(TokenKind::AsteriskRun),
            b'_' => AsciiClass::SameByteRun(TokenKind::UnderscoreRun),
            b'`' => AsciiClass::SameByteRun(TokenKind::BacktickRun),
            b'~' => AsciiClass::SameByteRun(TokenKind::TildeRun),
            b'$' => AsciiClass::SameByteRun(TokenKind::DollarRun),
            b'-' => AsciiClass::SameByteRun(TokenKind::HyphenRun),
            b'=' => AsciiClass::SameByteRun(TokenKind::EqualsRun),
            b'\\' => AsciiClass::Single(TokenKind::Backslash),
            b'^' => AsciiClass::Single(TokenKind::Caret),
            b'>' => AsciiClass::Single(TokenKind::GreaterThan),
            b'<' => AsciiClass::Single(TokenKind::LessThan),
            b'[' => AsciiClass::Single(TokenKind::OpenBracket),
            b']' => AsciiClass::Single(TokenKind::CloseBracket),
            b'(' => AsciiClass::Single(TokenKind::OpenParen),
            b')' => AsciiClass::Single(TokenKind::CloseParen),
            b'!' => AsciiClass::Single(TokenKind::Bang),
            b'|' => AsciiClass::Single(TokenKind::Pipe),
            b'+' => AsciiClass::Single(TokenKind::Plus),
            b'.' => AsciiClass::Single(TokenKind::Period),
            b':' => AsciiClass::Single(TokenKind::Colon),
            b'"' | b'\'' => AsciiClass::Single(TokenKind::Quote),
            b'&' => AsciiClass::Single(TokenKind::Ampersand),
            b';' => AsciiClass::Single(TokenKind::Semicolon),
            // Remaining ASCII punctuation (matches `char::is_ascii_punctuation`).
            b'%' | b',' | b'/' | b'?' | b'@' | b'{' | b'}' => {
                AsciiClass::Single(TokenKind::OtherPunct)
            }
            // Remaining ASCII whitespace (matches `char::is_whitespace` excluding `\n`/`\r`).
            b' ' | b'\t' | b'\x0b' | b'\x0c' => AsciiClass::Whitespace,
            _ => AsciiClass::Text,
        };
        b += 1;
    }
    table
};

/// Scans a `Text` or `Whitespace` run starting at `start` (already known to
/// belong to `want_ws`). Uses the 128-byte ASCII LUT for ASCII bytes and only
/// decodes UTF-8 when encountering a byte `>= 0x80`.
#[inline]
fn scan_text_or_ws(rest: &str, mut end: usize, want_ws: bool) -> usize {
    let bytes = rest.as_bytes();
    let max_len = bytes.len().min(u32::MAX as usize);
    let target = if want_ws {
        AsciiClass::Whitespace
    } else {
        AsciiClass::Text
    };
    while end < max_len {
        let byte = bytes[end];
        if byte < 128 {
            if ASCII_LUT[byte as usize] != target {
                break;
            }
            end += 1;
        } else {
            let Some(c) = rest[end..].chars().next() else {
                break;
            };
            if c.is_whitespace() != want_ws {
                break;
            }
            let next_end = end + c.len_utf8();
            if next_end > u32::MAX as usize {
                break;
            }
            end = next_end;
        }
    }
    end
}

impl Iterator for Tokens<'_> {
    type Item = GreenToken;

    fn next(&mut self) -> Option<GreenToken> {
        let bytes = self.rest.as_bytes();
        let &first = bytes.first()?;
        let (kind, len) = if first < 128 {
            match ASCII_LUT[first as usize] {
                AsciiClass::LineEnding => {
                    let len = if first == b'\r' && bytes.get(1) == Some(&b'\n') {
                        2
                    } else {
                        1
                    };
                    (TokenKind::LineEnding, len)
                }
                AsciiClass::Single(kind) => (kind, 1),
                AsciiClass::SameByteRun(kind) => {
                    let max_len = bytes.len().min(u32::MAX as usize);
                    let mut end = 1;
                    while end < max_len && bytes[end] == first {
                        end += 1;
                    }
                    (kind, end)
                }
                AsciiClass::Text => (TokenKind::Text, scan_text_or_ws(self.rest, 1, false)),
                AsciiClass::Whitespace => {
                    (TokenKind::Whitespace, scan_text_or_ws(self.rest, 1, true))
                }
            }
        } else {
            let c = self.rest.chars().next()?;
            let want_ws = c.is_whitespace();
            let kind = if want_ws {
                TokenKind::Whitespace
            } else {
                TokenKind::Text
            };
            (kind, scan_text_or_ws(self.rest, c.len_utf8(), want_ws))
        };
        let (_, rest) = self.rest.split_at_checked(len)?;
        self.rest = rest;
        Some(GreenToken::new(
            kind,
            u32::try_from(len).unwrap_or(u32::MAX),
        ))
    }
}

/// Returns `true` when `text` is a valid spelling of a token of `kind`.
///
/// This is the lexer's own consistency rule, exposed so tests and tools can
/// check any tree: every leaf's text must satisfy it.
#[must_use]
pub fn token_text_matches(kind: TokenKind, text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    match kind {
        TokenKind::LineEnding => matches!(text, "\n" | "\r" | "\r\n"),
        TokenKind::ByteOrderMark => text == "\u{feff}",
        TokenKind::Whitespace | TokenKind::Text => text
            .chars()
            .all(|c| c != '\n' && c != '\r' && classify(c) == Class::Run(kind)),
        _ => {
            if let Some(expected) = run_char(kind) {
                return text.chars().all(|c| c == expected);
            }
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => c != '\n' && c != '\r' && classify(c) == Class::Single(kind),
                _ => false,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lex(text: &str) -> Vec<(TokenKind, &str)> {
        let mut offset = 0;
        tokenize(text)
            .map(|token| {
                let len = token.len as usize;
                let piece = &text[offset..offset + len];
                offset += len;
                (token.kind, piece)
            })
            .collect()
    }

    #[test]
    fn runs_merge_and_singles_split() {
        use TokenKind::*;
        assert_eq!(
            lex("## a**b__``~~$$--== [x](y)!|+.:\"';&%"),
            vec![
                (HashRun, "##"),
                (Whitespace, " "),
                (Text, "a"),
                (AsteriskRun, "**"),
                (Text, "b"),
                (UnderscoreRun, "__"),
                (BacktickRun, "``"),
                (TildeRun, "~~"),
                (DollarRun, "$$"),
                (HyphenRun, "--"),
                (EqualsRun, "=="),
                (Whitespace, " "),
                (OpenBracket, "["),
                (Text, "x"),
                (CloseBracket, "]"),
                (OpenParen, "("),
                (Text, "y"),
                (CloseParen, ")"),
                (Bang, "!"),
                (Pipe, "|"),
                (Plus, "+"),
                (Period, "."),
                (Colon, ":"),
                (Quote, "\""),
                (Quote, "'"),
                (Semicolon, ";"),
                (Ampersand, "&"),
                (OtherPunct, "%"),
            ]
        );
    }

    #[test]
    fn line_endings_are_single_tokens() {
        use TokenKind::*;
        assert_eq!(
            lex("a\r\nb\rc\n\r"),
            vec![
                (Text, "a"),
                (LineEnding, "\r\n"),
                (Text, "b"),
                (LineEnding, "\r"),
                (Text, "c"),
                (LineEnding, "\n"),
                (LineEnding, "\r"),
            ]
        );
    }

    #[test]
    fn unicode_text_and_whitespace_stay_whole() {
        use TokenKind::*;
        assert_eq!(
            lex("中文🙂e\u{301}\u{3000}\t x"),
            vec![
                (Text, "中文🙂e\u{301}"),
                (Whitespace, "\u{3000}\t "),
                (Text, "x")
            ]
        );
        for (kind, piece) in lex("中文🙂e\u{301}\u{3000}\t x\r\n") {
            assert!(token_text_matches(kind, piece), "{kind:?} {piece:?}");
        }
    }

    #[test]
    fn ascii_lut_matches_classify_for_all_ascii_bytes() {
        for byte in 0_u8..128 {
            let c = char::from(byte);
            let lut = ASCII_LUT[byte as usize];
            match byte {
                b'\n' | b'\r' => assert!(matches!(lut, AsciiClass::LineEnding)),
                _ => match classify(c) {
                    Class::Single(kind) => {
                        assert!(
                            matches!(lut, AsciiClass::Single(k) if k == kind),
                            "byte {byte:#x}"
                        )
                    }
                    Class::Run(TokenKind::Text) => {
                        assert!(matches!(lut, AsciiClass::Text), "byte {byte:#x}")
                    }
                    Class::Run(TokenKind::Whitespace) => {
                        assert!(matches!(lut, AsciiClass::Whitespace), "byte {byte:#x}")
                    }
                    Class::Run(kind) => assert!(
                        matches!(lut, AsciiClass::SameByteRun(k) if k == kind),
                        "byte {byte:#x}"
                    ),
                },
            }
        }
    }

    #[test]
    fn consistency_rule_rejects_mismatches() {
        assert!(!token_text_matches(TokenKind::Text, "a b"));
        assert!(!token_text_matches(TokenKind::HashRun, "#*"));
        assert!(!token_text_matches(TokenKind::Pipe, "||"));
        assert!(!token_text_matches(TokenKind::LineEnding, "\n\n"));
        assert!(!token_text_matches(TokenKind::Whitespace, ""));
        assert!(token_text_matches(TokenKind::ByteOrderMark, "\u{feff}"));
    }
}
