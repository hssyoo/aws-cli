//! The document type declaration, read as expat reads it: an external
//! identifier, and an internal subset of comments, processing
//! instructions, element and notation declarations, and general entities
//! whose values are literal text. Those entities expand where they are
//! referenced. An attribute-list declaration, a parameter entity, an
//! external entity, or an entity value holding a reference or markup is
//! refused with [`Fault::Unsupported`]; expat would read them.
use super::{Fault, Reader, Step, is_char, is_name_char, is_name_start, is_space};

/// A token of the declaration's grammar, and where it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token<'a> {
    Name(&'a str),
    /// A quoted literal's text, without its quotes.
    Literal(&'a str),
    Open,
    Close,
    End,
    Percent,
    /// `<!` and the name after it.
    Declaration(&'a str),
}

impl<'a> Reader<'a> {
    /// `<!DOCTYPE` at the cursor, up to and including its `>`.
    pub(super) fn doctype(&mut self) -> Step<()> {
        let start = self.at;
        if self.doctype_seen {
            return Err((Fault::Syntax, start));
        }
        self.doctype_seen = true;
        self.at += 2;
        let keyword = self.name_run();
        if keyword != "DOCTYPE" || !self.rest().starts_with(is_space) {
            return Err((Fault::InvalidToken, self.at));
        }
        match self.token()? {
            (Token::Name(_), _) => {}
            (_, at) => return Err((Fault::Syntax, at)),
        }
        self.after_name()?;
        let mut token = self.token()?;
        if let (Token::Name(keyword @ ("SYSTEM" | "PUBLIC")), _) = token {
            self.literal()?;
            if keyword == "PUBLIC" {
                self.literal()?;
            }
            self.external = true;
            token = self.token()?;
        }
        if token.0 == Token::Open {
            self.subset()?;
            token = self.token()?;
        }
        match token {
            (Token::End, _) => Ok(()),
            (_, at) => Err((Fault::Syntax, at)),
        }
    }

    /// The declarations up to the subset's `]`.
    fn subset(&mut self) -> Step<()> {
        loop {
            self.skip_space();
            if self.rest().starts_with("<!--") {
                self.comment()?;
                continue;
            }
            if self.rest().starts_with("<?") {
                self.instruction()?;
                continue;
            }
            match self.token()? {
                (Token::Close, _) => return Ok(()),
                (Token::Declaration("ENTITY"), at) => self.entity(at)?,
                (Token::Declaration("ELEMENT" | "NOTATION"), _) => self.skip_declaration()?,
                (Token::Declaration("ATTLIST") | Token::Percent, at) => {
                    return Err((Fault::Unsupported, at));
                }
                (_, at) => return Err((Fault::Syntax, at)),
            }
        }
    }

    /// `<!ENTITY name "value">` after its keyword; the first declaration of
    /// a name is the one that holds.
    fn entity(&mut self, start: usize) -> Step<()> {
        let name = match self.token()? {
            (Token::Name(name), at) if name.contains(':') || !name.starts_with(is_name_start) => {
                return Err((Fault::Syntax, at));
            }
            (Token::Name(name), _) => name,
            (Token::Percent, _) => return Err((Fault::Unsupported, start)),
            (_, at) => return Err((Fault::Syntax, at)),
        };
        self.after_name()?;
        let value = self.entity_value(start)?;
        match self.token()? {
            (Token::End, _) => {}
            (_, at) => return Err((Fault::Syntax, at)),
        }
        let value = super::normalize_newlines(value);
        self.entities.entry(name.to_owned()).or_insert(value);
        Ok(())
    }

    /// An internal entity's literal value: text only, no reference or markup.
    fn entity_value(&mut self, start: usize) -> Step<&'a str> {
        let value = match self.token()? {
            (Token::Literal(value), _) => value,
            (Token::Name("SYSTEM" | "PUBLIC"), _) => return Err((Fault::Unsupported, start)),
            (_, at) => return Err((Fault::Syntax, at)),
        };
        if value.contains(['&', '%', '<']) {
            return Err((Fault::Unsupported, start));
        }
        if self.peek().is_some_and(|c| !is_space(c) && c != '>') {
            return Err((Fault::InvalidToken, self.at));
        }
        Ok(value)
    }

    /// An element or notation declaration, which changes nothing read.
    fn skip_declaration(&mut self) -> Step<()> {
        loop {
            match self.peek() {
                None => return Err(self.end(Fault::NoElement, self.at)),
                Some('"' | '\'') => {
                    self.token()?;
                }
                Some('>') => {
                    self.at += 1;
                    return Ok(());
                }
                Some(c) if !is_char(c) => return Err((Fault::InvalidToken, self.at)),
                Some(c) => self.at += c.len_utf8(),
            }
        }
    }

    /// A quoted literal, as an external identifier's part.
    fn literal(&mut self) -> Step<()> {
        match self.token()? {
            (Token::Literal(_), _) => Ok(()),
            (_, at) => Err((Fault::Syntax, at)),
        }
    }

    /// A name must not run into a quote.
    fn after_name(&self) -> Step<()> {
        match self.peek() {
            Some('"' | '\'') => Err((Fault::InvalidToken, self.at)),
            _ => Ok(()),
        }
    }

    /// The name characters at the cursor.
    fn name_run(&mut self) -> &'a str {
        let text = self.text;
        let rest = &text[self.at..];
        let length = rest.find(|c: char| !is_name_char(c)).unwrap_or(rest.len());
        self.at += length;
        &rest[..length]
    }

    /// The next token after any space, and where it starts.
    fn token(&mut self) -> Step<(Token<'a>, usize)> {
        self.skip_space();
        let start = self.at;
        let text = self.text;
        let Some(c) = self.peek() else {
            return Err(self.end(Fault::NoElement, start));
        };
        let token = match c {
            '"' | '\'' => {
                let body = &text[start + 1..];
                let Some(length) = body.find(c) else {
                    return Err(self.end(Fault::Unclosed, start));
                };
                self.at += 1;
                self.check_chars(length)?;
                self.at += length + 1;
                Token::Literal(&body[..length])
            }
            '[' | ']' | '>' | '%' => {
                self.at += 1;
                match c {
                    '[' => Token::Open,
                    ']' => Token::Close,
                    '>' => Token::End,
                    _ => Token::Percent,
                }
            }
            '<' if self.rest().starts_with("<!") => {
                self.at += 2;
                Token::Declaration(self.name_run())
            }
            '<' if self.rest() == "<" => return Err(self.end(Fault::Unclosed, start)),
            c if is_name_char(c) => Token::Name(self.name_run()),
            _ => return Err((Fault::InvalidToken, start)),
        };
        Ok((token, start))
    }
}
