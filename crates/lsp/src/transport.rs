//! LSP's framing: a `Content-Length` header, a blank line, then that many bytes of JSON.

use anyhow::{Context as _, Result, bail};
use serde_json::Value;
use std::io::{BufRead, Write};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Where every message is traced, when `GLEIPNIR_LSP_LOG` names a file: a line each, with the time,
/// the direction, the method or the id answered, the size, and the start of the body. For finding
/// out what a server is being asked, and how often.
fn trace_file() -> Option<&'static Mutex<(std::fs::File, Instant)>> {
    static FILE: OnceLock<Option<Mutex<(std::fs::File, Instant)>>> = OnceLock::new();
    FILE.get_or_init(|| {
        let path = std::env::var_os("GLEIPNIR_LSP_LOG").filter(|p| !p.is_empty())?;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()?;
        Some(Mutex::new((file, Instant::now())))
    })
    .as_ref()
}

fn trace(direction: &str, message: &Value, size: usize) {
    let Some(file) = trace_file() else {
        return;
    };
    let what = match (message.get("method"), message.get("id")) {
        (Some(method), Some(id)) => format!("{} #{id}", method.as_str().unwrap_or("?")),
        (Some(method), None) => method.as_str().unwrap_or("?").to_string(),
        (None, Some(id)) => format!("answer #{id}"),
        (None, None) => "?".to_string(),
    };
    let body = message.to_string();
    let start: String = body.chars().take(160).collect();
    if let Ok(mut guard) = file.lock() {
        let (file, started) = &mut *guard;
        let at = started.elapsed().as_secs_f64();
        writeln!(file, "{at:9.3} {direction} {what} {size}B {start}").ok();
    }
}

/// The largest message we'll accept. A server sending more has gone wrong, and reading it would
/// mean allocating whatever it claims.
const MAX_MESSAGE: usize = 256 * 1024 * 1024;

/// Reads one message. `Ok(None)` means the stream ended cleanly between messages.
pub fn read_message(reader: &mut impl BufRead) -> Result<Option<Value>> {
    let mut length: Option<usize> = None;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return if length.is_none() {
                Ok(None)
            } else {
                bail!("the stream ended inside a header")
            };
        }
        let header = line.trim_end_matches(['\r', '\n']);
        if header.is_empty() {
            if length.is_some() {
                break;
            }
            // Tolerate stray blank lines between messages.
            continue;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            length = Some(value.trim().parse().context("a bad Content-Length")?);
        }
    }
    let length = length.expect("checked above");
    if length > MAX_MESSAGE {
        bail!("a message of {length} bytes is too large");
    }
    let mut body = vec![0; length];
    reader
        .read_exact(&mut body)
        .context("the stream ended inside a message")?;
    let message: Value = serde_json::from_slice(&body).context("a message that isn't JSON")?;
    trace("<-", &message, length);
    Ok(Some(message))
}

pub fn write_message(writer: &mut impl Write, message: &Value) -> Result<()> {
    let body = serde_json::to_vec(message)?;
    trace("->", message, body.len());
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()?;
    Ok(())
}
