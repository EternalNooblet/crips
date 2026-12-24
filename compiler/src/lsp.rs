//! Minimal Language Server Protocol server over stdio (JSON-RPC 2.0 / LSP 3.17 subset).
//! Supports: initialize, shutdown, exit, textDocument didOpen/didChange/didClose with
//! publishDiagnostics from the real type + ownership checker, and documentFormatting.

use crate::tools;
use std::collections::HashMap;
use std::io::{self, BufRead, Read, Write};

#[derive(Clone, Debug)]
enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    fn get(&self, key: &str) -> Option<&J> {
        match self {
            J::Obj(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            J::Str(s) => Some(s),
            _ => None,
        }
    }
    fn as_arr(&self) -> Option<&[J]> {
        match self {
            J::Arr(a) => Some(a),
            _ => None,
        }
    }
    fn as_num(&self) -> Option<f64> {
        match self {
            J::Num(n) => Some(*n),
            _ => None,
        }
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

struct P<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> P<'a> {
    fn skip(&mut self) {
        while self.i < self.b.len() && (self.b[self.i] as char).is_whitespace() {
            self.i += 1;
        }
    }
    fn parse(&mut self) -> Option<J> {
        self.skip();
        if self.i >= self.b.len() {
            return None;
        }
        match self.b[self.i] {
            b'{' => {
                self.i += 1;
                let mut pairs = Vec::new();
                loop {
                    self.skip();
                    if self.i >= self.b.len() {
                        return None;
                    }
                    if self.b[self.i] == b'}' {
                        self.i += 1;
                        break;
                    }
                    let key = match self.parse()? {
                        J::Str(s) => s,
                        _ => return None,
                    };
                    self.skip();
                    if self.i >= self.b.len() || self.b[self.i] != b':' {
                        return None;
                    }
                    self.i += 1;
                    let val = self.parse()?;
                    pairs.push((key, val));
                    self.skip();
                    if self.i < self.b.len() && self.b[self.i] == b',' {
                        self.i += 1;
                    }
                }
                Some(J::Obj(pairs))
            }
            b'[' => {
                self.i += 1;
                let mut arr = Vec::new();
                loop {
                    self.skip();
                    if self.i >= self.b.len() {
                        return None;
                    }
                    if self.b[self.i] == b']' {
                        self.i += 1;
                        break;
                    }
                    arr.push(self.parse()?);
                    self.skip();
                    if self.i < self.b.len() && self.b[self.i] == b',' {
                        self.i += 1;
                    }
                }
                Some(J::Arr(arr))
            }
            b'"' => {
                self.i += 1;
                let mut s = String::new();
                while self.i < self.b.len() {
                    let c = self.b[self.i];
                    self.i += 1;
                    if c == b'"' {
                        return Some(J::Str(s));
                    }
                    if c == b'\\' {
                        if self.i >= self.b.len() {
                            return None;
                        }
                        let e = self.b[self.i];
                        self.i += 1;
                        match e {
                            b'"' => s.push('"'),
                            b'\\' => s.push('\\'),
                            b'/' => s.push('/'),
                            b'n' => s.push('\n'),
                            b'r' => s.push('\r'),
                            b't' => s.push('\t'),
                            b'b' => s.push('\u{0008}'),
                            b'f' => s.push('\u{000c}'),
                            b'u' => {
                                if self.i + 4 > self.b.len() {
                                    return None;
                                }
                                let hex = std::str::from_utf8(&self.b[self.i..self.i + 4]).ok()?;
                                let code = u32::from_str_radix(hex, 16).ok()?;
                                self.i += 4;
                                // handle surrogate pairs
                                if (0xD800..=0xDBFF).contains(&code) && self.i + 6 <= self.b.len() && self.b[self.i] == b'\\' && self.b[self.i + 1] == b'u' {
                                    let hex2 = std::str::from_utf8(&self.b[self.i + 2..self.i + 6]).ok()?;
                                    let low = u32::from_str_radix(hex2, 16).ok()?;
                                    self.i += 6;
                                    let combined = 0x10000 + (((code - 0xD800) << 10) | (low - 0xDC00));
                                    if let Some(ch) = char::from_u32(combined) {
                                        s.push(ch);
                                    }
                                } else if let Some(ch) = char::from_u32(code) {
                                    s.push(ch);
                                }
                            }
                            _ => s.push(e as char),
                        }
                    } else {
                        // decode UTF-8 sequence
                        let start = self.i - 1;
                        let blen = if c < 0x80 { 1 } else if c < 0xE0 { 2 } else if c < 0xF0 { 3 } else { 4 };
                        let end = (start + blen).min(self.b.len());
                        if let Ok(st) = std::str::from_utf8(&self.b[start..end]) {
                            s.push_str(st);
                            self.i = end;
                        }
                    }
                }
                None
            }
            b't' => {
                if self.b[self.i..].starts_with(b"true") {
                    self.i += 4;
                    Some(J::Bool(true))
                } else {
                    None
                }
            }
            b'f' => {
                if self.b[self.i..].starts_with(b"false") {
                    self.i += 5;
                    Some(J::Bool(false))
                } else {
                    None
                }
            }
            b'n' => {
                if self.b[self.i..].starts_with(b"null") {
                    self.i += 4;
                    Some(J::Null)
                } else {
                    None
                }
            }
            _ => {
                let start = self.i;
                while self.i < self.b.len() && matches!(self.b[self.i], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E') {
                    self.i += 1;
                }
                let st = std::str::from_utf8(&self.b[start..self.i]).ok()?;
                st.parse::<f64>().ok().map(J::Num)
            }
        }
    }
}

fn send(out: &mut dyn Write, body: &str) {
    let _ = write!(out, "Content-Length: {}\r\n\r\n{}", body.as_bytes().len(), body);
    let _ = out.flush();
}

fn diagnostic_json(file: &str, prog: &crate::check::ProgramInfo) -> String {
    let mut items = Vec::new();
    for d in &prog.diagnostics {
        let line = d.line.saturating_sub(1);
        let col = d.col.saturating_sub(1);
        items.push(format!(
            "{{\"range\":{{\"start\":{{\"line\":{},\"character\":{}}},\"end\":{{\"line\":{},\"character\":{}}}}},\"severity\":{},\"source\":\"crips\",\"message\":\"{}\"}}",
            line,
            col,
            line,
            col + 1,
            if d.level == crate::ty::Level::Error { 1 } else { 2 },
            json_escape(&format!("{}: {}", file, d.message))
        ));
    }
    format!("[{}]", items.join(","))
}

pub fn serve() {
    let stdin = io::stdin();
    let mut reader = io::BufReader::new(stdin.lock());
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let mut docs: HashMap<String, String> = HashMap::new();
    let mut shutdown = false;
    loop {
        // Read headers
        let mut content_length: usize = 0;
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => return,
                Ok(_) => {
                    let t = line.trim();
                    if t.is_empty() {
                        break;
                    }
                    if let Some(rest) = t.strip_prefix("Content-Length:") {
                        content_length = rest.trim().parse().unwrap_or(0);
                    }
                }
                Err(_) => return,
            }
        }
        if content_length == 0 {
            continue;
        }
        let mut buf = vec![0u8; content_length];
        if reader.read_exact(&mut buf).is_err() {
            return;
        }
        let body = String::from_utf8_lossy(&buf).to_string();
        let mut p = P { b: body.as_bytes(), i: 0 };
        let msg = match p.parse() {
            Some(m) => m,
            None => continue,
        };
        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("").to_string();
        let id = msg.get("id").cloned();
        let params = msg.get("params").cloned().unwrap_or(J::Null);
        let respond = |out: &mut dyn Write, id: &Option<J>, result: String| {
            if let Some(id) = id {
                let idj = match id {
                    J::Num(n) => format!("{}", *n as i64),
                    J::Str(s) => format!("\"{}\"", json_escape(s)),
                    _ => "null".to_string(),
                };
                let body = format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{}}}", idj, result);
                send(out, &body);
            }
        };
        let notify = |out: &mut dyn Write, method: &str, params: String| {
            let body = format!("{{\"jsonrpc\":\"2.0\",\"method\":\"{}\",\"params\":{}}}", method, params);
            send(out, &body);
        };
        match method.as_str() {
            "initialize" => {
                respond(
                    &mut out,
                    &id,
                    "{\"capabilities\":{\"textDocumentSync\":{\"openClose\":true,\"change\":1},\"documentFormattingProvider\":true,\"hoverProvider\":false}}".to_string(),
                );
            }
            "initialized" => {}
            "shutdown" => {
                shutdown = true;
                respond(&mut out, &id, "null".to_string());
            }
            "exit" => {
                std::process::exit(if shutdown { 0 } else { 1 });
            }
            "textDocument/didOpen" => {
                if let Some(td) = params.get("textDocument") {
                    let uri = td.get("uri").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let text = td.get("text").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    docs.insert(uri.clone(), text.clone());
                    let diags = match tools::compile_source_checked(&uri, &text) {
                        Ok(prog) => diagnostic_json(&uri, &prog),
                        Err(e) => format!("[{{\"range\":{{\"start\":{{\"line\":0,\"character\":0}},\"end\":{{\"line\":0,\"character\":1}}}},\"severity\":1,\"source\":\"crips\",\"message\":\"{}\"}}]", json_escape(&e)),
                    };
                    notify(&mut out, "textDocument/publishDiagnostics", format!("{{\"uri\":\"{}\",\"diagnostics\":{}}}", json_escape(&uri), diags));
                }
            }
            "textDocument/didChange" => {
                if let Some(td) = params.get("textDocument") {
                    let uri = td.get("uri").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let mut text = docs.get(&uri).cloned().unwrap_or_default();
                    if let Some(changes) = params.get("contentChanges").and_then(|c| c.as_arr()) {
                        if let Some(last) = changes.last() {
                            if let Some(t) = last.get("text").and_then(|x| x.as_str()) {
                                text = t.to_string();
                            }
                        }
                    }
                    docs.insert(uri.clone(), text.clone());
                    let diags = match tools::compile_source_checked(&uri, &text) {
                        Ok(prog) => diagnostic_json(&uri, &prog),
                        Err(e) => format!("[{{\"range\":{{\"start\":{{\"line\":0,\"character\":0}},\"end\":{{\"line\":0,\"character\":1}}}},\"severity\":1,\"source\":\"crips\",\"message\":\"{}\"}}]", json_escape(&e)),
                    };
                    notify(&mut out, "textDocument/publishDiagnostics", format!("{{\"uri\":\"{}\",\"diagnostics\":{}}}", json_escape(&uri), diags));
                }
            }
            "textDocument/didClose" => {
                if let Some(td) = params.get("textDocument") {
                    let uri = td.get("uri").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    docs.remove(&uri);
                    notify(&mut out, "textDocument/publishDiagnostics", format!("{{\"uri\":\"{}\",\"diagnostics\":[]}}", json_escape(&uri)));
                }
            }
            "textDocument/didSave" => {
                if let Some(td) = params.get("textDocument") {
                    let uri = td.get("uri").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    if let Some(text) = docs.get(&uri).cloned() {
                        let diags = match tools::compile_source_checked(&uri, &text) {
                            Ok(prog) => diagnostic_json(&uri, &prog),
                            Err(e) => format!("[{{\"range\":{{\"start\":{{\"line\":0,\"character\":0}},\"end\":{{\"line\":0,\"character\":1}}}},\"severity\":1,\"source\":\"crips\",\"message\":\"{}\"}}]", json_escape(&e)),
                        };
                        notify(&mut out, "textDocument/publishDiagnostics", format!("{{\"uri\":\"{}\",\"diagnostics\":{}}}", json_escape(&uri), diags));
                    }
                }
            }
            "textDocument/formatting" => {
                if let Some(td) = params.get("textDocument") {
                    let uri = td.get("uri").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let text = docs.get(&uri).cloned().unwrap_or_default();
                    match crate::fmt::format_source(&text, &uri) {
                        Ok(formatted) => {
                            let lines = text.split('\n').count();
                            let last_line = text.split('\n').last().map(|l| l.chars().count()).unwrap_or(0);
                            let edit = format!(
                                "[{{\"range\":{{\"start\":{{\"line\":0,\"character\":0}},\"end\":{{\"line\":{},\"character\":{}}}}},\"newText\":\"{}\"}}]",
                                lines,
                                last_line,
                                json_escape(&formatted)
                            );
                            respond(&mut out, &id, edit);
                        }
                        Err(_) => respond(&mut out, &id, "null".to_string()),
                    }
                } else {
                    respond(&mut out, &id, "null".to_string());
                }
            }
            _ => {
                if id.is_some() {
                    if let Some(idv) = &id {
                        let idj = match idv {
                            J::Num(n) => format!("{}", *n as i64),
                            J::Str(s) => format!("\"{}\"", json_escape(s)),
                            _ => "null".to_string(),
                        };
                        let body = format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"error\":{{\"code\":-32601,\"message\":\"method not found\"}}}}", idj);
                        send(&mut out, &body);
                    }
                }
            }
        }
    }
}
