//! Steam's text KeyValues format, as in `libraryfolders.vdf` and
//! `appmanifest_*.acf`: quoted keys, each followed by a quoted value or a
//! `{ }` block of more keys.

/// A value: text, or a block of keys in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Block(Vec<(String, Value)>),
}

impl Value {
    /// The value of `key` in a block. Steam compares keys without case.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Block(entries) => entries
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v),
            Value::Text(_) => None,
        }
    }

    /// The text at `key`.
    pub fn text(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Value::Text(text) => Some(text),
            Value::Block(_) => None,
        }
    }

    /// A block's entries; none for text.
    pub fn entries(&self) -> &[(String, Value)] {
        match self {
            Value::Block(entries) => entries,
            Value::Text(_) => &[],
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Text(String),
    Open,
    Close,
}

struct Lexer<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
}

impl Iterator for Lexer<'_> {
    type Item = Token;

    fn next(&mut self) -> Option<Token> {
        loop {
            match self.chars.next()? {
                c if c.is_whitespace() => {}
                '{' => return Some(Token::Open),
                '}' => return Some(Token::Close),
                '/' if self.chars.peek() == Some(&'/') => {
                    self.chars.find(|c| *c == '\n');
                }
                '"' => return Some(Token::Text(self.quoted())),
                c => return Some(Token::Text(self.bare(c))),
            }
        }
    }
}

impl Lexer<'_> {
    fn quoted(&mut self) -> String {
        let mut text = String::new();
        while let Some(c) = self.chars.next() {
            match c {
                '"' => break,
                '\\' => match self.chars.next() {
                    Some('n') => text.push('\n'),
                    Some('t') => text.push('\t'),
                    Some(other) => text.push(other),
                    None => break,
                },
                c => text.push(c),
            }
        }
        text
    }

    fn bare(&mut self, first: char) -> String {
        let mut text = String::from(first);
        while let Some(&c) = self.chars.peek() {
            if c.is_whitespace() || matches!(c, '{' | '}' | '"') {
                break;
            }
            text.push(c);
            self.chars.next();
        }
        text
    }
}

/// Parse a whole file into the block of its top-level keys. A file cut
/// short keeps what was complete.
pub fn parse(text: &str) -> Value {
    let mut tokens = Lexer {
        chars: text.chars().peekable(),
    };
    block(&mut tokens)
}

fn block(tokens: &mut Lexer) -> Value {
    let mut entries = Vec::new();
    while let Some(token) = tokens.next() {
        let Token::Text(key) = token else {
            // A closing brace ends this block; a stray opening one is skipped.
            if token == Token::Close {
                break;
            }
            continue;
        };
        match tokens.next() {
            Some(Token::Text(value)) => entries.push((key, Value::Text(value))),
            Some(Token::Open) => entries.push((key, block(tokens))),
            Some(Token::Close) | None => break,
        }
    }
    Value::Block(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_nested_blocks() {
        let root = parse(
            r#""libraryfolders"
            {
                "0"
                {
                    "path"		"/Users/me/Library/Application Support/Steam"
                    "apps" { "105600" "878300728" }
                }
            }"#,
        );
        let folder = root.get("LibraryFolders").unwrap().get("0").unwrap();
        assert_eq!(
            folder.text("path"),
            Some("/Users/me/Library/Application Support/Steam")
        );
        assert_eq!(folder.get("apps").unwrap().entries().len(), 1);
    }

    #[test]
    fn unescapes_quoted_text_and_skips_comments() {
        let root = parse("// a comment\n\"name\" \"Say \\\"hi\\\"\\\\\" bare value");
        assert_eq!(root.text("name"), Some("Say \"hi\"\\"));
        assert_eq!(root.text("bare"), Some("value"));
    }

    #[test]
    fn keeps_what_was_complete_in_a_truncated_file() {
        let root = parse("\"AppState\" { \"appid\" \"10\" \"name\" ");
        assert_eq!(root.get("AppState").unwrap().text("appid"), Some("10"));
    }
}
