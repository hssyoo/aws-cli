//! An XML reader shaped like the `xml.etree.ElementTree` tree botocore
//! walks (`BaseXMLResponseParser._parse_xml_string_to_dom`): each element's
//! tag as ElementTree spells it (`{uri}local` in a namespace), attributes in
//! order, the text before its first child, and its children.
//!
//! It is the one XML reader of both client stacks. It
//! rejects what expat 2.8 rejects, with expat's message and position
//! (`mismatched tag: line 1, column 5`), and
//! decodes UTF-8 whatever the declaration says, as botocore's parser is
//! told to. A document type declaration's internal subset is read as far
//! as `doctype` says, and its literal entities expand. Two limits of its
//! own: elements nest at most [`MAX_DEPTH`] deep, and the rest of a
//! subset is refused. Like expat, it stops a document whose entities
//! expand it more than [`AMPLIFICATION_MAX`] times once that passes
//! [`AMPLIFICATION_START`] bytes.
use std::collections::HashMap;

mod declaration;
mod doctype;

/// The deepest element nesting read.
pub const MAX_DEPTH: usize = 512;
/// The message for a document nested deeper than [`MAX_DEPTH`].
pub const DEPTH_MESSAGE: &str = "element nesting too deep";
/// expat's default amplification limit: the expanded size over the size
/// read.
pub const AMPLIFICATION_MAX: usize = 100;
/// The expanded size at which expat starts applying the limit: 8 MiB.
pub const AMPLIFICATION_START: usize = 8 << 20;
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";

/// An element as ElementTree builds it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Element {
    /// `{uri}local` for a name in a namespace, `local` otherwise.
    pub tag: String,
    /// Names spelled as `tag` is; `xmlns` declarations are not attributes.
    pub attributes: Vec<(String, String)>,
    /// Character data before the first child; `None` when there is none.
    pub text: Option<String>,
    pub children: Vec<Element>,
}

impl Element {
    /// The tag without its namespace (`BaseXMLResponseParser._node_tag`).
    pub fn local_name(&self) -> &str {
        strip_namespace(&self.tag)
    }
}

/// `re.sub('{.*}', '', name)`.
pub fn strip_namespace(name: &str) -> &str {
    match (name.find('{'), name.rfind('}')) {
        (Some(0), Some(end)) => &name[end + 1..],
        _ => name,
    }
}

/// expat's error, as `str(ParseError)` reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmlError {
    pub message: String,
}

impl std::fmt::Display for XmlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for XmlError {}

/// What went wrong, before its position is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    NoElement,
    Unclosed,
    UnclosedCdata,
    Mismatched,
    Junk,
    InvalidToken,
    PartialCharacter,
    UndefinedEntity,
    BadCharacter,
    DuplicateAttribute,
    UnboundPrefix,
    MisplacedDeclaration,
    BadDeclaration,
    TooDeep,
    Syntax,
    /// An undefined entity in a document with an external DTD, which
    /// ElementTree reports with its name.
    UndefinedNamed,
    Amplification,
    Unsupported,
}

impl Fault {
    const fn text(self) -> &'static str {
        match self {
            Self::NoElement => "no element found",
            Self::Unclosed => "unclosed token",
            Self::UnclosedCdata => "unclosed CDATA section",
            Self::Mismatched => "mismatched tag",
            Self::Junk => "junk after document element",
            Self::InvalidToken => "not well-formed (invalid token)",
            Self::PartialCharacter => "partial character",
            Self::UndefinedEntity => "undefined entity",
            Self::BadCharacter => "reference to invalid character number",
            Self::DuplicateAttribute => "duplicate attribute",
            Self::UnboundPrefix => "unbound prefix",
            Self::MisplacedDeclaration => "XML or text declaration not at start of entity",
            Self::BadDeclaration => "XML declaration not well-formed",
            Self::TooDeep => DEPTH_MESSAGE,
            Self::Syntax => "syntax error",
            Self::UndefinedNamed => "undefined entity",
            Self::Amplification => {
                "limit on input amplification factor (from DTD and entities) breached"
            }
            Self::Unsupported => "unsupported document type declaration",
        }
    }
}

/// An attribute as written: its name, its value, and where its name starts.
type RawAttribute = (String, String, usize);

/// A fault at a byte offset of the decoded text.
type Failure = (Fault, usize);
type Step<T> = Result<T, Failure>;

/// Parses a whole document.
///
/// # Errors
/// The document is not well-formed XML: expat's message.
pub fn parse(document: &[u8]) -> Result<Element, XmlError> {
    let (text, invalid) = match std::str::from_utf8(document) {
        Ok(text) => (text, None),
        Err(error) => {
            let end = error.valid_up_to();
            let needs = document.get(end).copied().map_or(0, lead_length);
            (
                std::str::from_utf8(&document[..end]).unwrap_or_default(),
                Some((end, document.len() - end < needs)),
            )
        }
    };
    let mut reader = Reader {
        text,
        at: 0,
        invalid,
        scopes: Vec::new(),
        doctype_seen: false,
        external: false,
        entities: HashMap::new(),
        expanded: 0,
    };
    reader.document().map_err(|(fault, at)| XmlError {
        message: describe(fault, text, at),
    })
}

/// The bytes a character starting with `byte` takes in expat's UTF-8
/// table (`utf8tab.h`): 0xC0-0xDF lead two, 0xE0-0xEF three, 0xF0-0xF4
/// four, whatever follows them; any other byte leads none. Expat calls
/// a lead with fewer bytes left in the document than that a partial
/// character, and one with enough, but not a character, an invalid token.
const fn lead_length(byte: u8) -> usize {
    match byte {
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => 0,
    }
}

/// Testing only: the fuzz target's body (`fuzz/fuzz_targets/expat_xml.rs`),
/// which its replay test also runs. Any bytes read to a tree or to expat's
/// positioned message, and read the same way twice.
#[cfg(any(test, feature = "testing"))]
pub fn fuzz_parse(bytes: &[u8]) {
    let first = parse(bytes);
    assert_eq!(first, parse(bytes));
    if let Err(error) = &first {
        assert!(error.message == DEPTH_MESSAGE || error.message.contains(": line "));
    }
}

/// `<fault>: line L, column C`, counting lines from 1 and characters from 0
/// as expat does; an undefined entity ElementTree reports names itself.
fn describe(fault: Fault, text: &str, at: usize) -> String {
    if fault == Fault::TooDeep {
        return DEPTH_MESSAGE.into();
    }
    let before = &text[..at.min(text.len())];
    let line = 1 + before.matches('\n').count();
    let start = before.rfind('\n').map_or(0, |index| index + 1);
    let column = before[start..].chars().count();
    let mut what = fault.text().to_owned();
    if fault == Fault::UndefinedNamed {
        let reference = &text[at..];
        let end = reference.find(';').map_or(reference.len(), |end| end + 1);
        what = format!("{what} {}", &reference[..end]);
    }
    format!("{what}: line {line}, column {column}")
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
    /// The offset of the first byte that is not UTF-8, where reading stops.
    /// Whether it leads a character the document ends inside, as expat
    /// counts (`lead_length`).
    invalid: Option<(usize, bool)>,
    /// Namespace bindings per open element.
    scopes: Vec<HashMap<String, String>>,
    doctype_seen: bool,
    /// The document type declaration names an external subset, which
    /// expat does not read, so an undefined entity is not its error.
    external: bool,
    /// The general entities the internal subset declares.
    entities: HashMap<String, String>,
    /// The bytes entity references have expanded to.
    expanded: usize,
}

impl<'a> Reader<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn eat(&mut self, prefix: &str) -> bool {
        let found = self.rest().starts_with(prefix);
        if found {
            self.at += prefix.len();
        }
        found
    }

    /// The failure for running out of text: an invalid byte, if that is
    /// what ended the decoded text, otherwise `fault`. Expat puts a partial
    /// character where the token it ends started, `at`, as it does an
    /// unclosed one, and an invalid token at its byte.
    fn end(&self, fault: Fault, at: usize) -> Failure {
        match self.invalid {
            Some((_, true)) => (Fault::PartialCharacter, at),
            Some((invalid, false)) => (Fault::InvalidToken, invalid),
            None => (fault, at),
        }
    }

    fn skip_space(&mut self) {
        let space = self.rest().len() - self.rest().trim_start_matches(is_space).len();
        self.at += space;
    }

    /// The prolog, one element, then comments, processing instructions and
    /// space.
    fn document(&mut self) -> Step<Element> {
        self.eat("\u{feff}");
        if self.rest().starts_with("<?xml") && self.rest()[5..].starts_with(is_space) {
            self.declaration()?;
        }
        self.misc(false)?;
        if self.peek().is_none() {
            return Err(self.end(Fault::NoElement, self.at));
        }
        let root = self.element(0)?;
        self.misc(true)?;
        match self.peek() {
            None if self.invalid.is_none() => Ok(root),
            None => Err(self.end(Fault::Junk, self.at)),
            Some(_) => Err((Fault::Junk, self.at)),
        }
    }

    /// Space, comments, processing instructions and (before the root) a
    /// DOCTYPE; stops at anything else.
    fn misc(&mut self, after_root: bool) -> Step<()> {
        loop {
            self.skip_space();
            if self.rest().starts_with("<!--") {
                self.comment()?;
            } else if self.rest().starts_with("<?xml") && after_root {
                return Err((Fault::Junk, self.at));
            } else if self.rest().starts_with("<?xml") && self.rest()[5..].starts_with(is_space) {
                return Err((Fault::MisplacedDeclaration, self.at));
            } else if self.rest().starts_with("<?") {
                self.instruction()?;
            } else if !after_root && self.rest().starts_with("<!DOCTYPE") {
                self.doctype()?;
            } else if matches!(self.rest(), "<" | "<!" | "<!-") {
                return Err(self.end(Fault::Unclosed, self.at));
            } else if after_root
                && self.rest().starts_with('<')
                && self.rest()[1..].starts_with(|c: char| !is_name_start(c) && !"!?/".contains(c))
            {
                return Err((Fault::InvalidToken, self.at + 1));
            } else if self.rest().starts_with("<![") || self.rest().starts_with("<!DOCTYPE") {
                let fault = if after_root {
                    Fault::Junk
                } else {
                    Fault::Syntax
                };
                return Err((fault, self.at));
            } else if let Some(name) = self.rest().strip_prefix("<!") {
                let length = name.find(|c: char| !is_name_char(c)).unwrap_or(name.len());
                return Err((Fault::InvalidToken, self.at + 2 + length));
            } else if after_root && self.rest().starts_with("</") {
                return Err((Fault::InvalidToken, self.at + 1));
            } else if self.peek().is_some_and(|c| c != '<') {
                return Err(self.stray(after_root));
            } else {
                return Ok(());
            }
        }
    }

    /// Text outside the root, as expat's prolog tokenizer reads it: a
    /// complete name or bracket is out of place there, and anything else is
    /// an invalid token where it stops being one.
    fn stray(&self, after_root: bool) -> Failure {
        let misplaced = if after_root {
            Fault::Junk
        } else {
            Fault::Syntax
        };
        let rest = self.rest();
        let length = rest.find(|c: char| !is_name_char(c)).unwrap_or(rest.len());
        match rest[length..].chars().next() {
            _ if length == 0 && rest.starts_with(']') => (misplaced, self.at),
            _ if length == 0 => (Fault::InvalidToken, self.at),
            None => (misplaced, self.at),
            Some(c) if is_space(c) || matches!(c, '>' | '[' | ']') => (misplaced, self.at),
            Some(_) => (Fault::InvalidToken, self.at + length),
        }
    }

    /// `<?xml version="..." encoding="..." standalone="..."?>`, each
    /// pseudo-attribute checked as expat checks it.
    fn declaration(&mut self) -> Step<()> {
        let start = self.at;
        let Some(end) = self.rest().find("?>") else {
            return Err(self.end(Fault::Unclosed, start));
        };
        self.check_chars(end)?;
        declaration::check(&self.rest()[..end])
            .map_err(|at| (Fault::BadDeclaration, start + at))?;
        self.at += end + 2;
        Ok(())
    }

    fn comment(&mut self) -> Step<()> {
        let start = self.at;
        self.at += 4;
        let Some(index) = self.rest().find("--") else {
            return Err(self.end(Fault::Unclosed, start));
        };
        self.check_chars(index)?;
        self.at += index + 2;
        if self.eat(">") {
            return Ok(());
        }
        if self.peek().is_none() {
            return Err(self.end(Fault::Unclosed, start));
        }
        Err((Fault::InvalidToken, self.at))
    }

    /// `<?target ...?>`: expat reads the target's name first, so a `?>`
    /// is looked for only after it, and anything but a name start after
    /// `<?` is an invalid token there.
    fn instruction(&mut self) -> Step<()> {
        let start = self.at;
        self.at += 2;
        match self.rest().chars().next() {
            None => return Err(self.end(Fault::Unclosed, start)),
            Some(c) if !is_name_start(c) => return Err((Fault::InvalidToken, self.at)),
            Some(_) => {}
        }
        let rest = self.rest();
        let target = rest.find(|c: char| !is_name_char(c)).unwrap_or(rest.len());
        let after = &rest[target..];
        if after.is_empty() {
            return Err(self.end(Fault::Unclosed, start));
        }
        if rest[..target].eq_ignore_ascii_case("xml")
            || !(after.is_empty() || after.starts_with(is_space) || after.starts_with("?>"))
        {
            return Err((Fault::InvalidToken, self.at + target));
        }
        let Some(index) = self.rest().find("?>") else {
            return Err(self.end(Fault::Unclosed, start));
        };
        self.check_chars(index)?;
        self.at += index + 2;
        Ok(())
    }

    /// The next `count` bytes hold only XML characters.
    fn check_chars(&self, count: usize) -> Step<()> {
        let span = &self.rest()[..count.min(self.rest().len())];
        match span.char_indices().find(|(_, c)| !is_char(*c)) {
            Some((offset, _)) => Err((Fault::InvalidToken, self.at + offset)),
            None => Ok(()),
        }
    }

    /// An element starting at `<`, with everything inside it.
    fn element(&mut self, depth: usize) -> Step<Element> {
        if depth >= MAX_DEPTH {
            return Err((Fault::TooDeep, self.at));
        }
        let start = self.at;
        self.at += 1;
        let name = self.name(start)?;
        let (raw, empty) = self.attributes(start)?;
        let scope = self.bind(&raw);
        self.scopes.push(scope);
        let mut element = self.resolve(start, &name, raw)?;
        if !empty {
            self.content(&mut element, &name, depth)?;
        }
        self.scopes.pop();
        Ok(element)
    }

    /// A name at the cursor; `start` is where its token began.
    fn name(&mut self, start: usize) -> Step<String> {
        let Some(first) = self.peek() else {
            return Err(self.end(Fault::Unclosed, start));
        };
        if first == ':' || !is_name_start(first) {
            return Err((Fault::InvalidToken, self.at));
        }
        let length = self
            .rest()
            .find(|c: char| !is_name_char(c))
            .unwrap_or(self.rest().len());
        let name = self.rest()[..length].to_owned();
        // A qualified name: at most one colon, with a name after it. One
        // the document ends inside is unclosed, which its caller finds.
        if let Some(colon) = name.find(':').filter(|_| length < self.rest().len()) {
            let local = &name[colon + 1..];
            let bad = match local.chars().next() {
                Some(c) if c != ':' && is_name_start(c) => {
                    local.find(':').map(|second| colon + 1 + second)
                }
                _ => Some(colon + 1),
            };
            if let Some(bad) = bad {
                return Err((Fault::InvalidToken, self.at + bad));
            }
        }
        self.at += length;
        Ok(name)
    }

    /// The attributes after a start tag's name, and whether the tag ends
    /// with `/>`.
    fn attributes(&mut self, start: usize) -> Step<(Vec<RawAttribute>, bool)> {
        let mut attributes: Vec<RawAttribute> = Vec::new();
        loop {
            let before = self.at;
            self.skip_space();
            if self.eat("/>") {
                return Ok((attributes, true));
            }
            if self.eat(">") {
                return Ok((attributes, false));
            }
            if self.peek().is_none() || self.rest() == "/" {
                return Err(self.end(Fault::Unclosed, start));
            }
            if self.rest().starts_with('/') {
                return Err((Fault::InvalidToken, self.at + 1));
            }
            if self.at == before {
                return Err((Fault::InvalidToken, self.at));
            }
            let position = self.at;
            let name = self.name(start)?;
            if attributes.iter().any(|(other, _, _)| *other == name) {
                return Err((Fault::DuplicateAttribute, position));
            }
            let value = self.attribute_value(start)?;
            attributes.push((name, value, position));
        }
    }

    /// `= "value"` or `= 'value'`, references expanded and space normalized.
    fn attribute_value(&mut self, start: usize) -> Step<String> {
        self.skip_space();
        if !self.eat("=") {
            return self.missing(start);
        }
        self.skip_space();
        let Some(quote) = self.peek().filter(|c| matches!(c, '"' | '\'')) else {
            return self.missing(start);
        };
        self.at += 1;
        let mut value = String::new();
        loop {
            let Some(c) = self.peek() else {
                return Err(self.end(Fault::Unclosed, start));
            };
            match c {
                _ if c == quote => {
                    self.at += 1;
                    return Ok(value);
                }
                '<' => return Err((Fault::InvalidToken, self.at)),
                '&' => {
                    let expanded = self.reference(Some(start))?;
                    value.extend(expanded.chars().map(|c| match c {
                        '\t' | '\n' => ' ',
                        c => c,
                    }));
                }
                '\r' => {
                    self.at += 1;
                    self.eat("\n");
                    value.push(' ');
                }
                '\t' | '\n' => {
                    self.at += 1;
                    value.push(' ');
                }
                c if !is_char(c) => return Err((Fault::InvalidToken, self.at)),
                c => {
                    self.at += c.len_utf8();
                    value.push(c);
                }
            }
        }
    }

    fn missing<T>(&self, start: usize) -> Step<T> {
        match self.peek() {
            None => Err(self.end(Fault::Unclosed, start)),
            Some(_) => Err((Fault::InvalidToken, self.at)),
        }
    }

    /// The namespace declarations among `attributes`.
    fn bind(&self, attributes: &[RawAttribute]) -> HashMap<String, String> {
        let mut scope = HashMap::new();
        for (name, value, _) in attributes {
            if name == "xmlns" {
                scope.insert(String::new(), value.clone());
            } else if let Some(prefix) = name.strip_prefix("xmlns:") {
                scope.insert(prefix.to_owned(), value.clone());
            }
        }
        scope
    }

    /// The namespace `prefix` is bound to; `""` is the default namespace.
    fn lookup(&self, prefix: &str) -> Option<&str> {
        if prefix == "xml" {
            return Some(XML_NAMESPACE);
        }
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(prefix))
            .map(String::as_str)
    }

    /// The element with its names in ElementTree's spelling.
    fn resolve(&self, start: usize, name: &str, raw: Vec<RawAttribute>) -> Step<Element> {
        let tag = self
            .expand(name, true)
            .ok_or((Fault::UnboundPrefix, start))?;
        let mut attributes = Vec::with_capacity(raw.len());
        for (attribute, value, _) in raw {
            if attribute == "xmlns" || attribute.starts_with("xmlns:") {
                continue;
            }
            let name = self
                .expand(&attribute, false)
                .ok_or((Fault::UnboundPrefix, start))?;
            attributes.push((name, value));
        }
        Ok(Element {
            tag,
            attributes,
            ..Element::default()
        })
    }

    /// `{uri}local`, or `local` outside a namespace; `None` for an unbound
    /// prefix. Unprefixed attributes are in no namespace.
    fn expand(&self, name: &str, element: bool) -> Option<String> {
        let (prefix, local) = match name.split_once(':') {
            Some((prefix, local)) => (prefix, local),
            None if element => ("", name),
            None => return Some(name.to_owned()),
        };
        match self.lookup(prefix) {
            Some(uri) if !uri.is_empty() => Some(format!("{{{uri}}}{local}")),
            Some(_) | None if prefix.is_empty() => Some(local.to_owned()),
            _ => None,
        }
    }

    /// Everything up to and including the end tag `</name>`.
    fn content(&mut self, element: &mut Element, name: &str, depth: usize) -> Step<()> {
        let mut text = String::new();
        let mut before_child = true;
        loop {
            if self.rest().starts_with("</") {
                let close = self.at;
                self.at += 2;
                let closing = self.name(close)?;
                self.skip_space();
                if !self.eat(">") {
                    return self.missing(close);
                }
                if closing != name {
                    return Err((Fault::Mismatched, close + 2));
                }
                break;
            }
            match self.peek() {
                None => return Err(self.end(Fault::NoElement, self.at)),
                Some('<') => before_child &= !self.markup(element, depth, &mut text)?,
                Some(_) => self.characters(&mut text, before_child)?,
            }
        }
        if before_child && !text.is_empty() {
            element.text = Some(text);
        }
        Ok(())
    }

    /// A child, comment, CDATA section or processing instruction; whether it
    /// was a child. CDATA before the first child is text.
    fn markup(&mut self, element: &mut Element, depth: usize, text: &mut String) -> Step<bool> {
        if self.rest().starts_with("<!--") {
            self.comment()?;
        } else if self.rest().starts_with("<![CDATA[") {
            self.at += 9;
            let Some(end) = self.rest().find("]]>") else {
                // expat stops before a `]]` that may yet close the section.
                let open = self.text.len();
                let partial = ["]]", "]"]
                    .iter()
                    .find(|tail| self.rest().ends_with(*tail))
                    .map_or(0, |tail| tail.len());
                return Err(self.end(Fault::UnclosedCdata, open - partial));
            };
            self.check_chars(end)?;
            if element.children.is_empty() {
                text.push_str(&normalize_newlines(&self.rest()[..end]));
            }
            self.at += end + 3;
        } else if self.rest().starts_with("<?xml") && self.rest()[5..].starts_with(is_space) {
            return Err((Fault::MisplacedDeclaration, self.at));
        } else if self.rest().starts_with("<?") {
            self.instruction()?;
        } else if self.rest().starts_with("<!") {
            return Err(self.bad_section());
        } else {
            if element.children.is_empty() && !text.is_empty() {
                element.text = Some(std::mem::take(text));
            }
            let child = self.element(depth + 1)?;
            element.children.push(child);
            return Ok(true);
        }
        Ok(false)
    }

    /// `<!` in content that opens neither a comment nor a CDATA section:
    /// an invalid token at its first character that cannot, or an unclosed
    /// one when the document ends first.
    fn bad_section(&self) -> Failure {
        let rest = self.rest();
        let opener = if rest[2..].starts_with('[') {
            "<![CDATA["
        } else {
            "<!--"
        };
        let matched = rest
            .bytes()
            .zip(opener.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        if matched == rest.len() {
            return self.end(Fault::Unclosed, self.at);
        }
        (Fault::InvalidToken, self.at + matched)
    }

    /// Character data and references up to the next `<`.
    fn characters(&mut self, text: &mut String, keep: bool) -> Step<()> {
        loop {
            match self.peek() {
                None | Some('<') => return Ok(()),
                Some('&') => {
                    let expanded = self.reference(None)?;
                    if keep {
                        text.push_str(&expanded);
                    }
                }
                Some(']') if self.rest().starts_with("]]>") => {
                    return Err((Fault::InvalidToken, self.at + 2));
                }
                Some('\r') => {
                    self.at += 1;
                    self.eat("\n");
                    if keep {
                        text.push('\n');
                    }
                }
                Some(c) if !is_char(c) => return Err((Fault::InvalidToken, self.at)),
                Some(c) => {
                    self.at += c.len_utf8();
                    if keep {
                        text.push(c);
                    }
                }
            }
        }
    }

    /// `&name;`, `&#N;` or `&#xH;` at the cursor, expanded; `tag` is
    /// where the start tag began when it is in an attribute value. expat
    /// reads the reference as a token, so a character that cannot continue
    /// it is an invalid token where it stands.
    fn reference(&mut self, tag: Option<usize>) -> Step<String> {
        let start = self.at;
        let rest = self.rest();
        let (body, digits) = match rest[1..].strip_prefix('#') {
            Some(number) => {
                let hex = number.starts_with('x');
                let digits = &number[usize::from(hex)..];
                let length = digits
                    .find(|c: char| {
                        !if hex {
                            c.is_ascii_hexdigit()
                        } else {
                            c.is_ascii_digit()
                        }
                    })
                    .unwrap_or(digits.len());
                (&rest[1..3 + usize::from(hex) + length - 1], length)
            }
            None => {
                let name = &rest[1..];
                // Entity names are namespace-free: no colon.
                let length = match name.chars().next() {
                    Some(c) if c != ':' && is_name_start(c) => name
                        .find(|c: char| c == ':' || !is_name_char(c))
                        .unwrap_or(name.len()),
                    _ => 0,
                };
                (&rest[1..1 + length], length)
            }
        };
        let after = start + 1 + body.len();
        match self.text[after..].chars().next() {
            None => return Err(self.end(Fault::Unclosed, start)),
            Some(';') if digits > 0 => {}
            Some(_) => return Err((Fault::InvalidToken, after)),
        }
        let expanded = match body {
            "lt" => "<".to_owned(),
            "gt" => ">".to_owned(),
            "amp" => "&".to_owned(),
            "quot" => "\"".to_owned(),
            "apos" => "'".to_owned(),
            _ => match body.strip_prefix('#') {
                Some(number) => character(number)
                    .ok_or((Fault::BadCharacter, start))?
                    .to_string(),
                None => self.entity_text(body, tag, start)?,
            },
        };
        self.at = after + 1;
        Ok(expanded)
    }
}

impl Reader<'_> {
    /// The text a reference to the entity `name` at `start` expands to;
    /// expat reports one in an attribute at its start tag.
    fn entity_text(&mut self, name: &str, tag: Option<usize>, start: usize) -> Step<String> {
        let Some(value) = self.entities.get(name) else {
            return match (self.external, tag) {
                (true, Some(_)) => Ok(String::new()),
                (true, None) => Err((Fault::UndefinedNamed, start)),
                (false, tag) => Err((Fault::UndefinedEntity, tag.unwrap_or(start))),
            };
        };
        self.expanded += value.len();
        let total = self.expanded + self.at;
        if total > AMPLIFICATION_START && total > AMPLIFICATION_MAX * self.at.max(1) {
            return Err((Fault::Amplification, start));
        }
        Ok(value.clone())
    }
}

/// The character a reference's digits name, if it is an XML character.
fn character(number: &str) -> Option<char> {
    let value = match number.strip_prefix('x') {
        Some(hex) if !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) => {
            u32::from_str_radix(hex, 16).ok()?
        }
        Some(_) => return None,
        None if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => {
            number.parse().ok()?
        }
        None => return None,
    };
    char::from_u32(value).filter(|c| is_char(*c))
}

/// XML's end-of-line handling: `\r\n` and a lone `\r` read as `\n`.
fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

const fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// XML 1.0's `Char`.
fn is_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..)
}

/// XML 1.0 (fifth edition)'s `NameStartChar`.
fn is_name_start(c: char) -> bool {
    matches!(c,
        ':' | 'A'..='Z' | '_' | 'a'..='z' | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}'
        | '\u{f8}'..='\u{2ff}' | '\u{370}'..='\u{37d}' | '\u{37f}'..='\u{1fff}'
        | '\u{200c}'..='\u{200d}' | '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}'
        | '\u{3001}'..='\u{d7ff}' | '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{fffd}'
        | '\u{10000}'..='\u{effff}')
}

/// XML 1.0 (fifth edition)'s `NameChar`.
fn is_name_char(c: char) -> bool {
    is_name_start(c)
        || matches!(c, '-' | '.' | '0'..='9' | '\u{b7}')
        || matches!(c, '\u{300}'..='\u{36f}' | '\u{203f}'..='\u{2040}')
}

#[cfg(test)]
mod tests;
