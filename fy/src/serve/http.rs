use super::{Error, Result};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;

pub struct Request {
    pub method: String,
    pub path: String,
    pub query: Vec<(String, String)>,
    headers: Vec<(String, String)>,
    length: usize,
    reader: BufReader<TcpStream>,
}

fn decode(text: &str, plus: bool) -> Result<String> {
    let mut bytes = text.bytes();
    let mut output = Vec::with_capacity(text.len());
    while let Some(byte) = bytes.next() {
        let decoded = match byte {
            b'%' => {
                let high = bytes.next().and_then(|n| (n as char).to_digit(16));
                let low = bytes.next().and_then(|n| (n as char).to_digit(16));
                match (high, low) {
                    (Some(high), Some(low)) => (high * 16 + low) as u8,
                    _ => return Err(Error::bad("Invalid URL encoding")),
                }
            }
            b'+' if plus => b' ',
            other => other,
        };
        if decoded == 0 || decoded.is_ascii_control() {
            return Err(Error::bad("Invalid URL character"));
        }
        output.push(decoded);
    }
    String::from_utf8(output).map_err(|_| Error::bad("URL must be UTF-8"))
}

impl Request {
    pub fn read(stream: TcpStream) -> Result<Self> {
        let mut reader = BufReader::new(stream);
        let mut head = Vec::new();
        let mut bounded = reader.by_ref().take(16 * 1024);
        while bounded.read_until(b'\n', &mut head)? != 0 {
            if head.ends_with(b"\r\n\r\n") {
                break;
            }
        }
        let mut headers = [httparse::EMPTY_HEADER; 64];
        let mut parsed = httparse::Request::new(&mut headers);
        if !parsed
            .parse(&head)
            .map_err(|_| Error::bad("Invalid HTTP request"))?
            .is_complete()
        {
            return Err(Error::bad("Incomplete or oversized HTTP headers"));
        }
        let method = parsed
            .method
            .ok_or_else(|| Error::bad("Missing HTTP method"))?
            .to_owned();
        let target = parsed
            .path
            .ok_or_else(|| Error::bad("Missing request target"))?;
        if !target.starts_with('/') || target.starts_with("//") || target.contains('#') {
            return Err(Error::bad("Invalid request target"));
        }
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let path = decode(path, false)?;
        let query = query
            .split('&')
            .filter(|q| !q.is_empty())
            .map(|pair| {
                let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                Ok((decode(key, true)?, decode(value, true)?))
            })
            .collect::<Result<Vec<_>>>()?;
        let headers = parsed
            .headers
            .iter()
            .map(|h| {
                let value =
                    std::str::from_utf8(h.value).map_err(|_| Error::bad("Invalid HTTP header"))?;
                Ok((h.name.to_ascii_lowercase(), value.trim().to_owned()))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut request = Self {
            method,
            path,
            query,
            headers,
            length: 0,
            reader,
        };
        if request.header("transfer-encoding")?.is_some() || request.header("expect")?.is_some() {
            return Err(Error::bad("Use a fixed-length request body"));
        }
        request.length = request
            .header("content-length")?
            .map(|v| {
                v.parse::<usize>()
                    .map_err(|_| Error::bad("Invalid Content-Length"))
            })
            .transpose()?
            .unwrap_or(0);
        Ok(request)
    }

    pub fn header(&self, name: &str) -> Result<Option<&str>> {
        let mut values = self.headers.iter().filter(|(key, _)| key == name);
        let value = values.next().map(|(_, value)| value.as_str());
        if values.next().is_some() {
            return Err(Error::bad("Duplicate HTTP header"));
        }
        Ok(value)
    }

    pub fn param(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn json(&mut self, limit: usize) -> Result<Value> {
        if self.length == 0 {
            return Err(Error::bad("Request needs a JSON body"));
        }
        if self.length > limit {
            return Err(Error::new(413, "Request exceeds the body limit"));
        }
        let mut bytes = vec![0; self.length];
        self.reader.read_exact(&mut bytes)?;
        serde_json::from_slice(&bytes).map_err(|_| Error::bad("Invalid JSON body"))
    }
}

pub fn start(stream: &mut TcpStream, status: u16, headers: &[(&str, &str)]) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Content Too Large",
        422 => "Unprocessable Content",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    };
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n"
    )?;
    for (key, value) in headers {
        write!(stream, "{key}: {value}\r\n")?;
    }
    stream.write_all(b"\r\n")
}

pub fn bytes(
    stream: &mut TcpStream,
    status: u16,
    mime: &str,
    body: &[u8],
    head: bool,
    extras: &[(&str, &str)],
) -> std::io::Result<()> {
    let length = body.len().to_string();
    let mut headers = vec![("Content-Type", mime), ("Content-Length", length.as_str())];
    headers.extend_from_slice(extras);
    start(stream, status, &headers)?;
    if !head {
        stream.write_all(body)?;
    }
    stream.flush()
}

pub fn json_response(stream: &mut TcpStream, status: u16, value: &Value) -> std::io::Result<()> {
    bytes(
        stream,
        status,
        "application/json; charset=utf-8",
        &serde_json::to_vec(value)?,
        false,
        &[("Cache-Control", "no-store")],
    )
}

pub fn error(stream: &mut TcpStream, error: Error) {
    let _ = json_response(stream, error.status, &json!({"error": error.message}));
}
