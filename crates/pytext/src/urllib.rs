//! `urllib.parse`'s percent-encoding, as botocore and the CLI call it.

const HEX: &[u8; 16] = b"0123456789ABCDEF";

/// `urllib.parse.quote(text, safe=safe)`: ASCII letters, digits and `_.-~`
/// stay, as do the characters of `safe`; every other byte is `%XX`.
pub fn quote(text: &str, safe: &str) -> String {
    quote_bytes(text.as_bytes(), safe)
}

/// [`quote`] of bytes that need not be UTF-8, as Python quotes `bytes`.
pub fn quote_bytes(bytes: &[u8], safe: &str) -> String {
    encode(bytes, safe.as_bytes(), false)
}

/// `urllib.parse.quote_plus(text, safe=safe)` of text already encoded as
/// UTF-8: [`quote_bytes`], but a space is `+`.
pub fn quote_plus(bytes: &[u8], safe: &str) -> String {
    encode(bytes, safe.as_bytes(), true)
}

fn encode(bytes: &[u8], safe: &[u8], plus: bool) -> String {
    let mut quoted = String::with_capacity(bytes.len());
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || b"_.-~".contains(&byte) || safe.contains(&byte) {
            quoted.push(char::from(byte));
        } else if plus && byte == b' ' {
            quoted.push('+');
        } else {
            quoted.push('%');
            quoted.push(char::from(HEX[usize::from(byte >> 4)]));
            quoted.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
    quoted
}

#[cfg(test)]
mod tests;
