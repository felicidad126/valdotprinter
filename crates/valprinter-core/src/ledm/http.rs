//! HTTP/1.1 responses as the printer sends them over USB, read the way hplip's `http.c`
//! does: lines before the status line are skipped, `201 Created` ends at its header, and a
//! body is chunked unless `Content-Length` says how long it is.

use std::io::{self, BufRead};

/// Most bytes of status line, headers and stray lines before them.
const MAX_HEAD: usize = 64 * 1024;
/// Longest chunk-size or header line.
const MAX_LINE: usize = 8 * 1024;

/// Status line and headers of one response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    pub status: u16,
    /// Status line and header lines, CRLFs included.
    pub text: String,
}

impl Head {
    /// Value of the first header called `name` (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.text.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case(name)
                .then_some(value.trim())
        })
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    fn is_chunked(&self) -> bool {
        self.header("Transfer-Encoding")
            .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"))
    }
}

/// Reads up to the blank line that ends the header block.
pub fn read_head(r: &mut impl BufRead) -> io::Result<Head> {
    let mut line = Vec::new();
    let mut seen = 0;
    let status = loop {
        read_line(r, &mut line)?;
        seen += line.len();
        if line.starts_with(b"HTTP/1.") {
            break parse_status(&line)?;
        }
        // hplip skips whatever comes before the status line, such as the rest of an
        // earlier response.
        if seen > MAX_HEAD {
            return Err(invalid("no HTTP status line from the printer"));
        }
    };
    let mut text = String::from_utf8_lossy(&line).into_owned();
    loop {
        read_line(r, &mut line)?;
        text.push_str(&String::from_utf8_lossy(&line));
        if is_blank(&line) {
            return Ok(Head { status, text });
        }
        if text.len() > MAX_HEAD {
            return Err(invalid("HTTP header too long"));
        }
    }
}

/// Reads the body that follows `head`, at most `limit` bytes.
pub fn read_body(r: &mut impl BufRead, head: &Head, limit: usize) -> io::Result<Vec<u8>> {
    // hplip stops reading at the header of `201 Created`.
    if matches!(head.status, 201 | 204 | 304) {
        return Ok(Vec::new());
    }
    if head.is_chunked() {
        return read_chunked(r, limit);
    }
    match head.header("Content-Length") {
        Some(value) => {
            let len: usize = value.parse().map_err(|_| invalid("bad Content-Length"))?;
            if len > limit {
                return Err(too_big(len, limit));
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body)?;
            Ok(body)
        }
        // Without a length, hplip reads until the zero chunk; the printer chunks its
        // answers.
        None => read_chunked(r, limit),
    }
}

/// Reads a chunked body: hex size line, data, CRLF, …, then a zero size and a blank line.
fn read_chunked(r: &mut impl BufRead, limit: usize) -> io::Result<Vec<u8>> {
    let mut body = Vec::new();
    let mut line = Vec::new();
    loop {
        read_line(r, &mut line)?;
        let size = chunk_size(&line)?;
        if size == 0 {
            // Optional trailer headers, then the blank line.
            loop {
                read_line(r, &mut line)?;
                if is_blank(&line) {
                    return Ok(body);
                }
            }
        }
        if body.len() + size > limit {
            return Err(too_big(body.len() + size, limit));
        }
        let start = body.len();
        body.resize(start + size, 0);
        r.read_exact(&mut body[start..])?;
        read_line(r, &mut line)?;
        if !is_blank(&line) {
            return Err(invalid("chunk data is not followed by CRLF"));
        }
    }
}

fn chunk_size(line: &[u8]) -> io::Result<usize> {
    let text = std::str::from_utf8(line).map_err(|_| invalid("bad chunk size"))?;
    let digits = text.split(';').next().unwrap_or("").trim();
    usize::from_str_radix(digits, 16).map_err(|_| invalid("bad chunk size"))
}

fn parse_status(line: &[u8]) -> io::Result<u16> {
    std::str::from_utf8(line)
        .ok()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| invalid("bad HTTP status line"))
}

/// Reads one line, LF included, into `line`.
fn read_line(r: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<()> {
    line.clear();
    loop {
        let available = r.fill_buf()?;
        if available.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "printer closed the response early",
            ));
        }
        let (take, done) = match available.iter().position(|&b| b == b'\n') {
            Some(i) => (i + 1, true),
            None => (available.len(), false),
        };
        line.extend_from_slice(&available[..take]);
        r.consume(take);
        if done {
            return Ok(());
        }
        if line.len() > MAX_LINE {
            return Err(invalid("line too long"));
        }
    }
}

fn is_blank(line: &[u8]) -> bool {
    line == b"\r\n" || line == b"\n"
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

fn too_big(len: usize, limit: usize) -> io::Error {
    invalid(&format!(
        "response of {len} bytes is over the {limit}-byte limit"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn response(bytes: &[u8]) -> (Head, Vec<u8>, Vec<u8>) {
        let mut r = Cursor::new(bytes.to_vec());
        let head = read_head(&mut r).unwrap();
        let body = read_body(&mut r, &head, 1 << 20).unwrap();
        let rest = r.get_ref()[r.position() as usize..].to_vec();
        (head, body, rest)
    }

    #[test]
    fn chunked_body() {
        let (head, body, rest) = response(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n7;x=y\r\n world!\r\n0\r\n\r\nNEXT",
        );
        assert_eq!(head.status, 200);
        assert_eq!(head.header("transfer-encoding"), Some("chunked"));
        assert_eq!(body, b"hello world!");
        assert_eq!(rest, b"NEXT");
    }

    #[test]
    fn content_length_body() {
        let (head, body, rest) = response(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n<x/>tail");
        assert!(head.is_success());
        assert_eq!(body, b"<x/>");
        assert_eq!(rest, b"tail");
    }

    #[test]
    fn created_has_no_body_and_unlabelled_bodies_are_chunked() {
        let (head, body, _) = response(
            b"HTTP/1.1 201 Created\r\nLocation: http://HPLIP/Jobs/JobList/7\r\n\r\n0\r\n\r\n",
        );
        assert_eq!((head.status, body.len()), (201, 0));
        let (_, body, _) = response(b"HTTP/1.1 200 OK\r\n\r\n3\r\nabc\r\n0\r\n\r\n");
        assert_eq!(body, b"abc");
    }

    #[test]
    fn skips_lines_before_the_status_line() {
        let (head, _, _) =
            response(b"0\r\n\r\nleftover\r\nHTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        assert_eq!(head.status, 404);
    }

    #[test]
    fn rejects_broken_responses() {
        let mut r = Cursor::new(b"HTTP/1.1 200 OK\r\nContent-Le".to_vec());
        assert_eq!(
            read_head(&mut r).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );

        let mut r = Cursor::new(b"HTTP/1.1 200 OK\r\n\r\nzz\r\n".to_vec());
        let head = read_head(&mut r).unwrap();
        assert_eq!(
            read_body(&mut r, &head, 100).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );

        let mut r = Cursor::new(b"HTTP/1.1 200 OK\r\nContent-Length: 500\r\n\r\n".to_vec());
        let head = read_head(&mut r).unwrap();
        assert!(read_body(&mut r, &head, 100).is_err());
    }
}
