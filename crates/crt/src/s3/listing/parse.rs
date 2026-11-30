//! A listing page read as botocore reads it: the expat-compatible reader
//! builds ElementTree's tree, and the page's fields are its elements'
//! `text`.
use super::request::Operation;
use super::{EntryKind, ListEntry, list_date_or_error};
use crate::s3::{
    ArchiveState, CANCELED_ERROR_CODE, FullObjectChecksum, INVALID_ARGUMENT_ERROR_CODE,
    ListLocalError,
};
use crt_sys::native as c;
use expat_xml::Element;
use std::time::Instant;

#[derive(Debug, Default)]
pub(super) struct State {
    pub local_error: Option<ListLocalError>,
    pub next_token: Option<Vec<u8>>,
    pub has_more_results: bool,
    pub callback_error: i32,
    pub entries_emitted: u64,
    pub on_entry_ns: u64,
    pub object_conditions: bool,
}
impl State {
    pub(super) fn document_malformed(&self) -> bool {
        matches!(
            self.local_error,
            Some(ListLocalError::InvalidUtf8 | ListLocalError::MalformedXml)
        )
    }
}
/// The CRT error codes the listing raises for its own failures, by the
/// shim's `zaws_listing_error` selector, which pins each constant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub(super) enum ListingError {
    InvalidXml = 0,
    ExceedsMemoryLimit = 2,
}
impl ListingError {
    pub(super) fn code(self) -> i32 {
        // SAFETY: translates the selector to a pinned CRT error constant.
        unsafe { c::zaws_listing_error(self as u32) }
    }
}
pub(super) fn parse_page(
    body: &[u8],
    operation: Operation,
    state: &mut State,
    callback: &mut dyn FnMut(ListEntry) -> i32,
) -> Result<(), i32> {
    if body.is_empty() {
        return Ok(());
    }
    let Ok(root) = expat_xml::parse(body) else {
        state.local_error = Some(if std::str::from_utf8(body).is_err() {
            ListLocalError::InvalidUtf8
        } else {
            ListLocalError::MalformedXml
        });
        return Err(ListingError::InvalidXml.code());
    };
    let expected = if operation == Operation::ListObjectsV2 {
        "ListBucketResult"
    } else {
        "ListAllMyBucketsResult"
    };
    if !name_is(&root, expected) {
        state.local_error = Some(ListLocalError::UnexpectedRoot);
        return Err(ListingError::InvalidXml.code());
    }
    let mut page = Page::default();
    for child in &root.children {
        if operation == Operation::ListObjectsV2 {
            object_child(child, state, &mut page)?;
        } else {
            bucket_child(child, state, &mut page)?;
        }
    }
    page.emit(state, callback)
}
#[derive(Default)]
struct Page {
    prefixes: Vec<ListEntry>,
    objects: Vec<ListEntry>,
    buckets: Vec<ListEntry>,
    url_encoded: bool,
}
impl Page {
    fn emit(self, state: &mut State, sink: &mut dyn FnMut(ListEntry) -> i32) -> Result<(), i32> {
        // Upstream prints a page's common prefixes before its objects,
        // whatever their order in the document.
        for mut entry in self.prefixes.into_iter().chain(self.objects) {
            if self.url_encoded {
                entry.name = url_decoded(&entry.name);
            }
            emit(entry, state, sink)?;
        }
        for entry in self.buckets {
            emit(entry, state, sink)?;
        }
        Ok(())
    }
}
/// The element's local name, matched without regard to ASCII case.
fn name_is(element: &Element, expected: &str) -> bool {
    element.local_name().eq_ignore_ascii_case(expected)
}
/// ElementTree's `text`: the character data before the first child.
fn text(element: &Element) -> Vec<u8> {
    element.text.clone().unwrap_or_default().into_bytes()
}
fn object_child(node: &Element, state: &mut State, page: &mut Page) -> Result<(), i32> {
    if name_is(node, "Contents") {
        let mut entry = ListEntry::new(EntryKind::Object);
        let mut checksum = ListedChecksum::default();
        for field in &node.children {
            contents_child(field, state, &mut entry, &mut checksum)?;
        }
        if state.object_conditions {
            entry.full_object_checksum = FullObjectChecksum::from_listing(
                checksum.checksum_type.as_deref(),
                checksum.algorithm_listed,
            );
        }
        page.objects.push(entry);
    } else if name_is(node, "CommonPrefixes") {
        let mut entry = ListEntry::new(EntryKind::CommonPrefix);
        for field in node
            .children
            .iter()
            .filter(|field| name_is(field, "Prefix"))
        {
            entry.name = text(field);
        }
        page.prefixes.push(entry);
    } else if name_is(node, "EncodingType") {
        page.url_encoded = text(node) == b"url";
    } else if name_is(node, "NextContinuationToken") {
        // The token goes back to the service verbatim, so it keeps only the
        // XML decoding botocore's parser applies.
        state.next_token = Some(text(node));
    } else if name_is(node, "IsTruncated") {
        state.has_more_results = text(node).eq_ignore_ascii_case(b"true");
    }
    Ok(())
}
#[derive(Default)]
struct ListedChecksum {
    checksum_type: Option<Vec<u8>>,
    algorithm_listed: bool,
}
fn contents_child(
    field: &Element,
    state: &mut State,
    entry: &mut ListEntry,
    checksum: &mut ListedChecksum,
) -> Result<(), i32> {
    if state.object_conditions {
        if name_is(field, "ETag") {
            entry.etag = Some(text(field));
            return Ok(());
        } else if name_is(field, "ChecksumType") {
            checksum.checksum_type = Some(text(field));
            return Ok(());
        } else if name_is(field, "ChecksumAlgorithm") {
            checksum.algorithm_listed = true;
            return Ok(());
        }
    }
    if name_is(field, "Key") {
        entry.name = text(field);
    } else if name_is(field, "Size") {
        entry.size = parse_size(text(field).trim_ascii()).ok_or_else(|| {
            state.local_error = Some(ListLocalError::InvalidNumber);
            INVALID_ARGUMENT_ERROR_CODE
        })?;
    } else if name_is(field, "LastModified") {
        entry.date = Some(list_date(&text(field), state)?);
    } else if name_is(field, "StorageClass") {
        entry.archive = ArchiveState::from_storage_class(&text(field));
    }
    Ok(())
}
fn bucket_child(node: &Element, state: &mut State, page: &mut Page) -> Result<(), i32> {
    if name_is(node, "ContinuationToken") {
        state.next_token = Some(text(node));
        state.has_more_results = true;
        return Ok(());
    }
    if !name_is(node, "Buckets") {
        return Ok(());
    }
    for bucket in node
        .children
        .iter()
        .filter(|bucket| name_is(bucket, "Bucket"))
    {
        let mut entry = ListEntry::new(EntryKind::Bucket);
        for field in &bucket.children {
            if name_is(field, "Name") {
                entry.name = text(field);
            } else if name_is(field, "CreationDate") {
                entry.date = Some(list_date(&text(field), state)?);
            }
        }
        page.buckets.push(entry);
    }
    Ok(())
}
fn list_date(text: &[u8], state: &mut State) -> Result<super::LastModified, i32> {
    list_date_or_error(text).inspect_err(|_| {
        state.local_error = Some(ListLocalError::CrtFailure);
    })
}
fn emit(
    entry: ListEntry,
    state: &mut State,
    sink: &mut dyn FnMut(ListEntry) -> i32,
) -> Result<(), i32> {
    let start = Instant::now();
    let rc = sink(entry);
    state.on_entry_ns += super::elapsed(start);
    state.entries_emitted += 1;
    if rc == 0 {
        Ok(())
    } else {
        state.callback_error = rc;
        Err(CANCELED_ERROR_CODE)
    }
}
fn parse_size(text: &[u8]) -> Option<u64> {
    let (negative, digits) = match text.split_first() {
        Some((b'+', rest)) => (false, rest),
        Some((b'-', rest)) => (true, rest),
        _ => (false, text),
    };
    if digits.is_empty() || digits.first() == Some(&b'_') || digits.last() == Some(&b'_') {
        return None;
    }
    let mut value: u64 = 0;
    for &byte in digits.iter().filter(|byte| **byte != b'_') {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u64::from(byte - b'0'))?;
    }
    (!negative || value == 0).then_some(value)
}
pub(super) fn url_decoded(encoded: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(encoded.len());
    let mut index = 0;
    while index < encoded.len() {
        let byte = encoded[index];
        if byte == b'+' {
            result.push(b' ');
            index += 1;
        } else if let (b'%', Some(&high), Some(&low)) =
            (byte, encoded.get(index + 1), encoded.get(index + 2))
            && let (Some(high), Some(low)) = (hex(high), hex(low))
        {
            result.push(high << 4 | low);
            index += 3;
        } else {
            result.push(byte);
            index += 1;
        }
    }
    match String::from_utf8_lossy(&result) {
        std::borrow::Cow::Borrowed(_) => result,
        std::borrow::Cow::Owned(replaced) => replaced.into_bytes(),
    }
}
fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
