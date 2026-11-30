//! Reads an S3 error response body the way botocore's REST-XML parser does
//! (`RestXMLParser._parse_error_from_body`), through the expat-compatible
//! reader: as UTF-8 whatever its declaration says, and when expat rejects
//! the document botocore reports the HTTP status instead of the body's
//! code and message.

/// What an `<Error>` root's children carry, each as ElementTree's `text`
/// reads it, empty for an element with none; a child that appears more
/// than once is read from its last occurrence. Children match by their
/// local name, the root by its whole tag, as botocore matches them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fields {
    /// The `<Code>` child, `None` when the root has none or is not `<Error>`.
    pub code: Option<String>,
    /// The `<Message>` child, likewise.
    pub message: Option<String>,
    /// The `<Region>` child a redirect reads, likewise.
    pub region: Option<String>,
}

/// The fields of `body`, or `None` when expat would reject it.
pub fn read(body: &[u8]) -> Option<Fields> {
    let root = expat_xml::parse(body).ok()?;
    let mut fields = Fields::default();
    if root.tag != "Error" {
        return Some(fields);
    }
    for child in root.children {
        let slot = match child.local_name() {
            "Code" => &mut fields.code,
            "Message" => &mut fields.message,
            "Region" => &mut fields.region,
            _ => continue,
        };
        *slot = Some(child.text.unwrap_or_default());
    }
    Some(fields)
}

/// Testing only: reads `bytes` both as a body and inside an `<Error>` root;
/// a body yields fields exactly when the reader accepts it. The fuzz target
/// and the corpus replay run it.
#[cfg(any(test, feature = "testing"))]
pub fn fuzz_read(bytes: &[u8]) {
    let mut wrapped = b"<Error>".to_vec();
    wrapped.extend_from_slice(bytes);
    wrapped.extend_from_slice(b"</Error>");
    for body in [bytes, wrapped.as_slice()] {
        assert_eq!(read(body).is_some(), expat_xml::parse(body).is_ok());
    }
}

#[cfg(test)]
mod tests;
