//! The terminals of the SPARQL-RL grammar.
//!
//! The whole document is turned into tokens before it is parsed. As the
//! grammar asks, the longest match is taken: `<<(` before `<<` before `<`,
//! `-1` as one number, `123.` as a number and a dot.

/// A terminal, or one of the literal strings of the grammar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Token {
    /// `<...>` without the brackets, numeric escapes replaced.
    Iri(String),
    /// `prefix:local`, with the escapes of the local part replaced.
    PrefixedName {
        prefix: String,
        local: String,
    },
    /// `_:label`, without `_:`.
    BlankLabel(String),
    /// `?name` or `$name`, without the sigil.
    Var(String),
    /// `@language` or `@language--direction`.
    LangDir {
        language: String,
        direction: Option<String>,
    },
    /// A number as written, sign included.
    Integer(String),
    Decimal(String),
    Double(String),
    /// A string with its escapes replaced; `long` for the triple-quoted forms.
    String {
        value: String,
        long: bool,
    },
    /// A keyword, `a`, `true` or `false`: letters, digits and `_`.
    Word(String),
    /// Punctuation and operators.
    Symbol(&'static str),
    /// The end of the document.
    End,
}

/// A token and where it starts, as an index into the characters of the text.
#[derive(Clone, Debug)]
pub(super) struct Spanned {
    pub token: Token,
    pub start: usize,
}

/// A problem with where it was found.
#[derive(Clone, Debug)]
pub(super) struct LexError {
    pub message: String,
    pub at: usize,
}

/// The symbols, longest first where one is the start of another.
const SYMBOLS: [&str; 31] = [
    "<<(", ")>>", "<<", ">>", "{|", "|}", ":=", "^^", "&&", "||", "!=", "<=", ">=", "{", "}", "(",
    ")", "[", "]", ".", ";", ",", "~", "^", "/", "*", "+", "-", "!", "=", "<",
];

fn is_pn_chars_base(c: char) -> bool {
    matches!(c,
        'A'..='Z' | 'a'..='z'
        | '\u{00C0}'..='\u{00D6}' | '\u{00D8}'..='\u{00F6}' | '\u{00F8}'..='\u{02FF}'
        | '\u{0370}'..='\u{037D}' | '\u{037F}'..='\u{1FFF}' | '\u{200C}'..='\u{200D}'
        | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}'
        | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}' | '\u{10000}'..='\u{EFFFF}')
}

fn is_pn_chars_u(c: char) -> bool {
    is_pn_chars_base(c) || c == '_'
}

fn is_varname_rest(c: char) -> bool {
    is_pn_chars_u(c)
        || c.is_ascii_digit()
        || matches!(c, '\u{00B7}' | '\u{0300}'..='\u{036F}' | '\u{203F}'..='\u{2040}')
}

fn is_pn_chars(c: char) -> bool {
    is_varname_rest(c) || c == '-'
}

/// The characters that `\` can escape in a local name.
const LOCAL_ESCAPES: &str = "_~.-!$&'()*+,;=/?#@%";

struct Lexer<'a> {
    chars: &'a [char],
    at: usize,
}

/// Turns a document into tokens, ending with [`Token::End`].
pub(super) fn tokens(chars: &[char]) -> Result<Vec<Spanned>, LexError> {
    let mut lexer = Lexer { chars, at: 0 };
    let mut tokens = Vec::new();
    loop {
        lexer.skip_blank();
        let start = lexer.at;
        let token = lexer.next()?;
        let end = token == Token::End;
        tokens.push(Spanned { token, start });
        if end {
            return Ok(tokens);
        }
    }
}

impl Lexer<'_> {
    fn peek(&self, offset: usize) -> Option<char> {
        self.chars.get(self.at + offset).copied()
    }

    fn starts_with(&self, text: &str) -> bool {
        text.chars()
            .enumerate()
            .all(|(index, c)| self.peek(index) == Some(c))
    }

    fn error<T>(&self, message: impl Into<String>, at: usize) -> Result<T, LexError> {
        Err(LexError {
            message: message.into(),
            at,
        })
    }

    /// Skips white space and comments.
    fn skip_blank(&mut self) {
        while let Some(c) = self.peek(0) {
            match c {
                ' ' | '\t' | '\r' | '\n' => self.at += 1,
                '#' => {
                    while !matches!(self.peek(0), None | Some('\n' | '\r')) {
                        self.at += 1;
                    }
                }
                _ => break,
            }
        }
    }

    /// Reads the characters that satisfy `accept`.
    fn take_while(&mut self, accept: impl Fn(char) -> bool) -> String {
        let start = self.at;
        while self.peek(0).is_some_and(&accept) {
            self.at += 1;
        }
        self.chars[start..self.at].iter().collect()
    }

    fn next(&mut self) -> Result<Token, LexError> {
        let Some(c) = self.peek(0) else {
            return Ok(Token::End);
        };
        let start = self.at;
        match c {
            '<' => {
                if let Some(iri) = self.iri()? {
                    return Ok(Token::Iri(iri));
                }
            }
            '"' | '\'' => return self.string(c),
            '?' | '$' => {
                self.at += 1;
                let first = self.peek(0);
                if !first.is_some_and(|c| is_pn_chars_u(c) || c.is_ascii_digit()) {
                    return self.error(format!("'{c}' does not start a variable name"), start);
                }
                return Ok(Token::Var(self.take_while(is_varname_rest)));
            }
            '@' => return self.lang_dir(),
            '_' if self.peek(1) == Some(':') => {
                self.at += 2;
                let first = self.peek(0);
                if !first.is_some_and(|c| is_pn_chars_u(c) || c.is_ascii_digit()) {
                    return self.error("a blank node label is missing after '_:'", start);
                }
                return Ok(Token::BlankLabel(self.dotted(is_pn_chars)));
            }
            '0'..='9' => return Ok(self.number()),
            '.' if self.peek(1).is_some_and(|c| c.is_ascii_digit()) => return Ok(self.number()),
            '+' | '-'
                if self.peek(1).is_some_and(|c| c.is_ascii_digit())
                    || (self.peek(1) == Some('.')
                        && self.peek(2).is_some_and(|c| c.is_ascii_digit())) =>
            {
                return Ok(self.number());
            }
            ':' if self.peek(1) != Some('=') => {
                self.at += 1;
                return Ok(Token::PrefixedName {
                    prefix: String::new(),
                    local: self.local()?,
                });
            }
            c if is_pn_chars_base(c) => {
                // A prefixed name if a colon follows the longest prefix.
                let prefix = self.dotted(is_pn_chars);
                if self.peek(0) == Some(':') && self.peek(1) != Some('=') {
                    self.at += 1;
                    return Ok(Token::PrefixedName {
                        prefix,
                        local: self.local()?,
                    });
                }
                self.at = start;
                if c.is_ascii_alphabetic() {
                    return Ok(Token::Word(
                        self.take_while(|c| c.is_ascii_alphanumeric() || c == '_'),
                    ));
                }
                return self.error(format!("unexpected character '{c}'"), start);
            }
            _ => {}
        }
        for symbol in SYMBOLS {
            if self.starts_with(symbol) {
                self.at += symbol.chars().count();
                return Ok(Token::Symbol(symbol));
            }
        }
        if c == '>' {
            self.at += 1;
            return Ok(Token::Symbol(">"));
        }
        self.error(format!("unexpected character '{c}'"), start)
    }

    /// Reads characters of a name that may have dots inside but not at its
    /// end: `(accept | '.')* accept`.
    fn dotted(&mut self, accept: impl Fn(char) -> bool) -> String {
        let start = self.at;
        let mut end = self.at;
        while let Some(c) = self.peek(0) {
            if accept(c) {
                self.at += 1;
                end = self.at;
            } else if c == '.' {
                self.at += 1;
            } else {
                break;
            }
        }
        self.at = end;
        self.chars[start..end].iter().collect()
    }

    /// The local part of a prefixed name, which may be empty.
    fn local(&mut self) -> Result<String, LexError> {
        let mut local = String::new();
        // Where the name ends if the dots read since then are not part of it.
        let mut end = (self.at, 0);
        let mut first = true;
        while let Some(c) = self.peek(0) {
            let plain = if first {
                is_pn_chars_u(c) || c == ':' || c.is_ascii_digit()
            } else {
                is_pn_chars(c) || c == ':'
            };
            if plain {
                local.push(c);
                self.at += 1;
            } else if c == '%' {
                let hex = |c: Option<char>| c.is_some_and(|c| c.is_ascii_hexdigit());
                if !hex(self.peek(1)) || !hex(self.peek(2)) {
                    return self.error("'%' must be followed by two hexadecimal digits", self.at);
                }
                local.extend(&self.chars[self.at..self.at + 3]);
                self.at += 3;
            } else if c == '\\' {
                match self.peek(1) {
                    Some(escaped) if LOCAL_ESCAPES.contains(escaped) => {
                        local.push(escaped);
                        self.at += 2;
                    }
                    _ => return self.error("'\\' cannot escape this character in a name", self.at),
                }
            } else if c == '.' && !first {
                local.push(c);
                self.at += 1;
                first = false;
                continue;
            } else {
                break;
            }
            first = false;
            end = (self.at, local.len());
        }
        self.at = end.0;
        local.truncate(end.1);
        Ok(local)
    }

    /// `<...>` if the characters up to the next `>` can be an IRI reference.
    fn iri(&mut self) -> Result<Option<String>, LexError> {
        let start = self.at;
        let mut at = self.at + 1;
        let mut iri = String::new();
        loop {
            let Some(&c) = self.chars.get(at) else {
                return Ok(None);
            };
            match c {
                '>' => {
                    self.at = at + 1;
                    return Ok(Some(iri));
                }
                '\\' => {
                    self.at = at;
                    match self.numeric_escape() {
                        Some(Ok(c)) => iri.push(c),
                        Some(Err(error)) => return Err(error),
                        None => {
                            self.at = start;
                            return Ok(None);
                        }
                    }
                    at = self.at;
                    self.at = start;
                }
                '<' | '"' | '{' | '}' | '|' | '^' | '`' => return Ok(None),
                c if c <= ' ' => return Ok(None),
                c => {
                    iri.push(c);
                    at += 1;
                }
            }
        }
    }

    /// `\uXXXX` or `\UXXXXXXXX` at the current position; `None` if the
    /// backslash starts something else.
    fn numeric_escape(&mut self) -> Option<Result<char, LexError>> {
        let digits = match self.peek(1) {
            Some('u') => 4,
            Some('U') => 8,
            _ => return None,
        };
        let start = self.at;
        let mut code = 0u32;
        for index in 0..digits {
            match self.peek(2 + index).and_then(|c| c.to_digit(16)) {
                Some(digit) => code = code * 16 + digit,
                None => {
                    return Some(self.error(
                        format!("a numeric escape needs {digits} hexadecimal digits"),
                        start,
                    ));
                }
            }
        }
        self.at += 2 + digits;
        Some(match char::from_u32(code) {
            Some(c) => Ok(c),
            // Surrogates and values beyond U+10FFFF.
            None => self.error("a numeric escape must be a Unicode scalar value", start),
        })
    }

    fn string(&mut self, quote: char) -> Result<Token, LexError> {
        let start = self.at;
        let long = self.peek(1) == Some(quote) && self.peek(2) == Some(quote);
        self.at += if long { 3 } else { 1 };
        let mut value = String::new();
        loop {
            let Some(c) = self.peek(0) else {
                return self.error("the string is not closed", start);
            };
            if c == quote {
                if !long {
                    self.at += 1;
                    break;
                }
                if self.peek(1) == Some(quote) && self.peek(2) == Some(quote) {
                    self.at += 3;
                    break;
                }
                value.push(c);
                self.at += 1;
            } else if c == '\\' {
                if let Some(escaped) = self.numeric_escape() {
                    value.push(escaped?);
                    continue;
                }
                let replacement = match self.peek(1) {
                    Some('t') => '\t',
                    Some('b') => '\u{8}',
                    Some('n') => '\n',
                    Some('r') => '\r',
                    Some('f') => '\u{C}',
                    Some('"') => '"',
                    Some('\'') => '\'',
                    Some('\\') => '\\',
                    _ => return self.error("unknown escape sequence in a string", self.at),
                };
                value.push(replacement);
                self.at += 2;
            } else if !long && (c == '\n' || c == '\r') {
                return self.error(
                    "a line break in a string; use \"\"\" for long strings",
                    start,
                );
            } else {
                value.push(c);
                self.at += 1;
            }
        }
        Ok(Token::String { value, long })
    }

    fn lang_dir(&mut self) -> Result<Token, LexError> {
        let start = self.at;
        self.at += 1;
        let mut language = self.take_while(|c| c.is_ascii_alphabetic());
        if language.is_empty() {
            return self.error("a language tag is missing after '@'", start);
        }
        while self.peek(0) == Some('-') && self.peek(1).is_some_and(|c| c.is_ascii_alphanumeric()) {
            self.at += 1;
            language.push('-');
            language.push_str(&self.take_while(|c| c.is_ascii_alphanumeric()));
        }
        let mut direction = None;
        if self.starts_with("--") && self.peek(2).is_some_and(|c| c.is_ascii_alphabetic()) {
            self.at += 2;
            direction = Some(self.take_while(|c| c.is_ascii_alphabetic()));
        }
        Ok(Token::LangDir {
            language,
            direction,
        })
    }

    /// A number, with its sign if it has one. The caller has checked that
    /// one starts here.
    fn number(&mut self) -> Token {
        let start = self.at;
        if matches!(self.peek(0), Some('+' | '-')) {
            self.at += 1;
        }
        let digits = |lexer: &mut Self| {
            let from = lexer.at;
            while lexer.peek(0).is_some_and(|c| c.is_ascii_digit()) {
                lexer.at += 1;
            }
            lexer.at - from
        };
        // The exponent that starts here, if any, without reading it.
        let exponent = |lexer: &Self| -> Option<usize> {
            if !matches!(lexer.peek(0), Some('e' | 'E')) {
                return None;
            }
            let mut length = 1;
            if matches!(lexer.peek(length), Some('+' | '-')) {
                length += 1;
            }
            let from = length;
            while lexer.peek(length).is_some_and(|c| c.is_ascii_digit()) {
                length += 1;
            }
            (length > from).then_some(length)
        };
        let text = |lexer: &Self| -> String { lexer.chars[start..lexer.at].iter().collect() };
        let whole = digits(self);
        if self.peek(0) == Some('.') {
            let dot = self.at;
            self.at += 1;
            let fraction = digits(self);
            if let Some(length) = exponent(self) {
                self.at += length;
                return Token::Double(text(self));
            }
            if fraction > 0 {
                return Token::Decimal(text(self));
            }
            // `123.` is an integer and a dot.
            self.at = dot;
            debug_assert!(whole > 0);
            return Token::Integer(text(self));
        }
        if let Some(length) = exponent(self) {
            self.at += length;
            return Token::Double(text(self));
        }
        Token::Integer(text(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lex(text: &str) -> Vec<Token> {
        let chars: Vec<char> = text.chars().collect();
        tokens(&chars)
            .unwrap()
            .into_iter()
            .map(|spanned| spanned.token)
            .collect()
    }

    fn name(prefix: &str, local: &str) -> Token {
        Token::PrefixedName {
            prefix: prefix.to_owned(),
            local: local.to_owned(),
        }
    }

    #[test]
    fn takes_the_longest_match() {
        use Token::{Decimal, Double, End, Integer, Symbol};
        assert_eq!(
            lex("123. 1.5 .5 1e0 1.e-3 -1 +.5e2 - 1"),
            vec![
                Integer("123".into()),
                Symbol("."),
                Decimal("1.5".into()),
                Decimal(".5".into()),
                Double("1e0".into()),
                Double("1.e-3".into()),
                Integer("-1".into()),
                Double("+.5e2".into()),
                Symbol("-"),
                Integer("1".into()),
                End
            ]
        );
        assert_eq!(
            lex("<<( << <a> <= < )>> >> >"),
            vec![
                Symbol("<<("),
                Symbol("<<"),
                Token::Iri("a".into()),
                Symbol("<="),
                Symbol("<"),
                Symbol(")>>"),
                Symbol(">>"),
                Symbol(">"),
                End
            ]
        );
    }

    #[test]
    fn names_do_not_end_in_a_dot() {
        assert_eq!(
            lex("ex:a.b. _:b.c. a.b:c :x :"),
            vec![
                name("ex", "a.b"),
                Token::Symbol("."),
                Token::BlankLabel("b.c".into()),
                Token::Symbol("."),
                name("a.b", "c"),
                name("", "x"),
                name("", ""),
                Token::End
            ]
        );
        assert_eq!(
            lex(r"ex:a\.b%2Fc\. ?x:=1"),
            vec![
                name("ex", "a.b%2Fc."),
                Token::Var("x".into()),
                Token::Symbol(":="),
                Token::Integer("1".into()),
                Token::End
            ]
        );
    }

    #[test]
    fn reads_strings_language_tags_and_comments() {
        assert_eq!(
            lex("\"a\\n\\u0041\" '''it's\n''' @en-GB--ltr # comment\ntrue"),
            vec![
                Token::String {
                    value: "a\nA".into(),
                    long: false
                },
                Token::String {
                    value: "it's\n".into(),
                    long: true
                },
                Token::LangDir {
                    language: "en-GB".into(),
                    direction: Some("ltr".into())
                },
                Token::Word("true".into()),
                Token::End
            ]
        );
    }

    #[test]
    fn rejects_what_is_no_terminal() {
        for text in [
            "\"open",
            "\"a\nb\"",
            "\"\\x\"",
            "\"\\uD800\"",
            "?",
            "ex:%4",
            "@",
            "é",
        ] {
            let chars: Vec<char> = text.chars().collect();
            assert!(tokens(&chars).is_err(), "{text}");
        }
        // Not an IRI reference: the less-than sign, then the rest.
        assert_eq!(lex("<a b>")[0], Token::Symbol("<"));
    }
}
