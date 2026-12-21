//! The small pieces of HTTP that the station's server needs, without
//! allocation: when a request has fully arrived, how to decode a form field,
//! and how to put text inside a JSON string.
//!
//! The firmware serves a handful of pages and a form-encoded API on the home
//! network. These helpers are the parts of that server that can be wrong in
//! interesting ways (a body split across TCP segments, an SSID with an `ñ`, a
//! quote in a network name), so they live here, next to their tests.

use core::fmt::{self, Write};

/// End of the request head.
const HEAD_END: &[u8] = b"\r\n\r\n";

/// The value of the `Content-Length` header in a request head, if any.
/// Header names are case-insensitive; a malformed value counts as absent.
pub fn content_length(head: &[u8]) -> Option<usize> {
    let head = core::str::from_utf8(head).ok()?;
    head.split("\r\n").skip(1).find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.trim().eq_ignore_ascii_case("content-length") {
            value.trim().parse().ok()
        } else {
            None
        }
    })
}

/// Whether `received` holds a whole request: the head, and as many body bytes
/// as `Content-Length` announces (none when it is absent).
///
/// Browsers often send the body of a POST in a second TCP segment. A server
/// that stops reading at the end of the head sees an empty form.
pub fn request_complete(received: &[u8]) -> bool {
    let Some(head_len) = received
        .windows(HEAD_END.len())
        .position(|window| window == HEAD_END)
    else {
        return false;
    };
    let body_start = head_len + HEAD_END.len();
    let wanted = content_length(&received[..head_len]).unwrap_or(0);
    received.len() - body_start >= wanted
}

/// Why a form value could not be decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// The output buffer is shorter than the decoded value.
    TooLong,
    /// The decoded bytes are not UTF-8.
    NotUtf8,
}

/// Decode one `application/x-www-form-urlencoded` value into `out`.
///
/// `+` is a space and `%XX` is one byte. The bytes are collected first and
/// checked as UTF-8 at the end, so `Ca%C3%B1%C3%B3n` is `Cañón` (decoding each
/// byte as a character gave `CaÃ±Ã³n`, and a network with that name never
/// answers). A `%` that is not followed by two hex digits is kept as is.
pub fn url_decode<'a>(text: &str, out: &'a mut [u8]) -> Result<&'a str, DecodeError> {
    let bytes = text.as_bytes();
    let mut read = 0;
    let mut written = 0;
    while read < bytes.len() {
        let byte = match bytes[read] {
            b'+' => {
                read += 1;
                b' '
            }
            b'%' if read + 2 < bytes.len() => match (hex(bytes[read + 1]), hex(bytes[read + 2])) {
                (Some(high), Some(low)) => {
                    read += 3;
                    (high << 4) | low
                }
                _ => {
                    read += 1;
                    b'%'
                }
            },
            other => {
                read += 1;
                other
            }
        };
        let slot = out.get_mut(written).ok_or(DecodeError::TooLong)?;
        *slot = byte;
        written += 1;
    }
    core::str::from_utf8(&out[..written]).map_err(|_| DecodeError::NotUtf8)
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Write `text` as the inside of a JSON string: quotes, backslashes and
/// control characters are escaped, everything else is copied.
pub fn write_json_str(out: &mut impl Write, text: &str) -> fmt::Result {
    for ch in text.chars() {
        match ch {
            '"' => out.write_str("\\\"")?,
            '\\' => out.write_str("\\\\")?,
            '\n' => out.write_str("\\n")?,
            '\r' => out.write_str("\\r")?,
            '\t' => out.write_str("\\t")?,
            c if (c as u32) < 0x20 => write!(out, "\\u{:04x}", c as u32)?,
            c => out.write_char(c)?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::string::String;

    #[test]
    fn a_post_split_across_segments_is_not_complete_until_the_body_arrives() {
        let head = b"POST /setup HTTP/1.1\r\nHost: 192.168.4.1\r\nContent-Length: 19\r\n\r\n";
        assert!(!request_complete(head));
        let mut full = std::vec::Vec::from(&head[..]);
        full.extend_from_slice(b"ssid=casa&pass=1234");
        assert!(request_complete(&full));
        // Partial body.
        assert!(!request_complete(&full[..full.len() - 4]));
    }

    #[test]
    fn a_get_is_complete_at_the_end_of_the_head() {
        assert!(request_complete(
            b"GET /api/v1/now HTTP/1.1\r\nHost: x\r\n\r\n"
        ));
        assert!(!request_complete(
            b"GET /api/v1/now HTTP/1.1\r\nHost: x\r\n"
        ));
    }

    #[test]
    fn content_length_is_case_insensitive_and_tolerates_spaces() {
        assert_eq!(
            content_length(b"POST / HTTP/1.1\r\ncontent-length:  42 "),
            Some(42)
        );
        assert_eq!(
            content_length(b"POST / HTTP/1.1\r\nCONTENT-LENGTH: 7"),
            Some(7)
        );
        assert_eq!(
            content_length(b"POST / HTTP/1.1\r\nContent-Length: x"),
            None
        );
        assert_eq!(content_length(b"GET / HTTP/1.1\r\nHost: a"), None);
        // The request line is not a header, whatever it contains.
        assert_eq!(content_length(b"GET /content-length:5 HTTP/1.1"), None);
    }

    #[test]
    fn form_values_decode_as_utf8() {
        let mut buf = [0u8; 64];
        assert_eq!(url_decode("Ca%C3%B1%C3%B3n", &mut buf), Ok("Cañón"));
        assert_eq!(url_decode("mi+red+2.4", &mut buf), Ok("mi red 2.4"));
        assert_eq!(url_decode("a%2Bb%26c%3Dd", &mut buf), Ok("a+b&c=d"));
        // Raw UTF-8 (a client that did not percent-encode) is kept intact.
        assert_eq!(url_decode("Peñalver", &mut buf), Ok("Peñalver"));
    }

    #[test]
    fn broken_escapes_are_kept_and_bad_bytes_are_refused() {
        let mut buf = [0u8; 16];
        assert_eq!(url_decode("100%", &mut buf), Ok("100%"));
        assert_eq!(url_decode("%4", &mut buf), Ok("%4"));
        assert_eq!(url_decode("%zz", &mut buf), Ok("%zz"));
        assert_eq!(url_decode("%FF", &mut buf), Err(DecodeError::NotUtf8));
        let mut tiny = [0u8; 3];
        assert_eq!(url_decode("abcd", &mut tiny), Err(DecodeError::TooLong));
    }

    #[test]
    fn json_strings_escape_quotes_backslashes_and_controls() {
        let mut out = String::new();
        write_json_str(&mut out, "La \"casa\" \\ 2.4\n\u{1}ñ").unwrap();
        assert_eq!(out, "La \\\"casa\\\" \\\\ 2.4\\n\\u0001ñ");
    }
}
