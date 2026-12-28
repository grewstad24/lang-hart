use std::collections::HashMap;
use std::io::{self, BufRead, Read, Write};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::syntax::{Lexer, Parser};

#[derive(Debug, Serialize, Deserialize)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Diagnostic {
    pub range: Range,
    pub severity: u32,
    pub source: String,
    pub message: String,
}

pub fn run_lsp_server() -> Result<(), Box<dyn std::error::Error>> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut stdin_reader = io::BufReader::new(stdin.lock());
    let mut stdout_lock = stdout.lock();

    let mut documents: HashMap<String, String> = HashMap::new();

    loop {
        let mut line = String::new();
        let bytes_read = stdin_reader.read_line(&mut line)?;
        if bytes_read == 0 {
            break;
        }

        let trimmed = line.trim();
        if trimmed.starts_with("Content-Length:") {
            let len_str = trimmed["Content-Length:".len()..].trim();
            let content_len: usize = match len_str.parse() {
                Ok(n) => n,
                Err(_) => continue,
            };

            // Read until empty line (\r\n\r\n)
            loop {
                line.clear();
                stdin_reader.read_line(&mut line)?;
                if line.trim().is_empty() {
                    break;
                }
            }

            // Read message body
            let mut body = vec![0u8; content_len];
            stdin_reader.read_exact(&mut body)?;

            let msg: Value = match serde_json::from_slice(&body) {
                Ok(v) => v,
                Err(_) => continue,
            };

            handle_message(&msg, &mut stdout_lock, &mut documents)?;
        }
    }

    Ok(())
}

fn send_response(
    stdout: &mut dyn Write,
    id: &Value,
    result: Value,
) -> Result<(), Box<dyn std::error::Error>> {
    let resp = json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    });
    let payload = serde_json::to_string(&resp)?;
    write!(
        stdout,
        "Content-Length: {}\r\n\r\n{}",
        payload.len(),
        payload
    )?;
    stdout.flush()?;
    Ok(())
}

fn send_notification(
    stdout: &mut dyn Write,
    method: &str,
    params: Value,
) -> Result<(), Box<dyn std::error::Error>> {
    let notif = json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": params
    });
    let payload = serde_json::to_string(&notif)?;
    write!(
        stdout,
        "Content-Length: {}\r\n\r\n{}",
        payload.len(),
        payload
    )?;
    stdout.flush()?;
    Ok(())
}

fn handle_message(
    msg: &Value,
    stdout: &mut dyn Write,
    documents: &mut HashMap<String, String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let method = match msg.get("method").and_then(|m| m.as_str()) {
        Some(m) => m,
        None => return Ok(()),
    };

    let id = msg.get("id");

    match method {
        "initialize" => {
            if let Some(req_id) = id {
                let result = json!({
                    "capabilities": {
                        "textDocumentSync": 1, // Full document sync
                        "documentFormattingProvider": true
                    },
                    "serverInfo": {
                        "name": "hart-lsp",
                        "version": "0.1.0"
                    }
                });
                send_response(stdout, req_id, result)?;
            }
        }
        "initialized" => {
            // No response needed
        }
        "shutdown" => {
            if let Some(req_id) = id {
                send_response(stdout, req_id, Value::Null)?;
            }
        }
        "exit" => {
            std::process::exit(0);
        }
        "textDocument/didOpen" => {
            if let Some(params) = msg.get("params") {
                if let (Some(uri), Some(text)) = (
                    params.get("textDocument").and_then(|d| d.get("uri")).and_then(|u| u.as_str()),
                    params.get("textDocument").and_then(|d| d.get("text")).and_then(|t| t.as_str()),
                ) {
                    documents.insert(uri.to_string(), text.to_string());
                    publish_diagnostics(stdout, uri, text)?;
                }
            }
        }
        "textDocument/didChange" => {
            if let Some(params) = msg.get("params") {
                if let (Some(uri), Some(changes)) = (
                    params.get("textDocument").and_then(|d| d.get("uri")).and_then(|u| u.as_str()),
                    params.get("contentChanges").and_then(|c| c.as_array()),
                ) {
                    if let Some(last_change) = changes.last() {
                        if let Some(text) = last_change.get("text").and_then(|t| t.as_str()) {
                            documents.insert(uri.to_string(), text.to_string());
                            publish_diagnostics(stdout, uri, text)?;
                        }
                    }
                }
            }
        }
        "textDocument/didClose" => {
            if let Some(params) = msg.get("params") {
                if let Some(uri) = params.get("textDocument").and_then(|d| d.get("uri")).and_then(|u| u.as_str()) {
                    documents.remove(uri);
                    // Clear diagnostics on close
                    send_notification(stdout, "textDocument/publishDiagnostics", json!({
                        "uri": uri,
                        "diagnostics": []
                    }))?;
                }
            }
        }
        "textDocument/formatting" => {
            if let Some(req_id) = id {
                let uri = msg
                    .get("params")
                    .and_then(|p| p.get("textDocument"))
                    .and_then(|d| d.get("uri"))
                    .and_then(|u| u.as_str());
                let edits = if let Some(uri) = uri {
                    let source = documents.get(uri).cloned().or_else(|| {
                        uri.strip_prefix("file://")
                            .and_then(|p| std::fs::read_to_string(p).ok())
                    });
                    if let Some(text) = source {
                        let formatted = crate::fmt::format_hart_source(&text);
                        if formatted != text {
                            let line_count = text.lines().count() as u32;
                            let end_line = if text.ends_with('\n') {
                                line_count
                            } else {
                                line_count.saturating_sub(1)
                            };
                            let last_col = if text.ends_with('\n') {
                                0
                            } else {
                                text.lines().last().map_or(0, |l| l.encode_utf16().count() as u32)
                            };
                            json!([
                                {
                                    "range": {
                                        "start": { "line": 0, "character": 0 },
                                        "end": { "line": end_line, "character": last_col }
                                    },
                                    "newText": formatted
                                }
                            ])
                        } else {
                            json!([])
                        }
                    } else {
                        json!([])
                    }
                } else {
                    json!([])
                };
                send_response(stdout, req_id, edits)?;
            }
        }
        _ => {
            // Unhandled request: respond with method not found if it was a request
            if let Some(req_id) = id {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": {
                        "code": -32601,
                        "message": format!("Method not found: {}", method)
                    }
                });
                let payload = serde_json::to_string(&err_resp)?;
                write!(
                    stdout,
                    "Content-Length: {}\r\n\r\n{}",
                    payload.len(),
                    payload
                )?;
                stdout.flush()?;
            }
        }
    }

    Ok(())
}

fn publish_diagnostics(
    stdout: &mut dyn Write,
    uri: &str,
    source: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut diagnostics = Vec::new();

    let file_path = if uri.starts_with("file://") {
        &uri["file://".len()..]
    } else {
        uri
    };

    match Lexer::new_with_file(source.to_string(), file_path).tokenize_with_spans() {
        Err(err_msg) => {
            diagnostics.push(parse_error_to_diagnostic(&err_msg));
        }
        Ok((tokens, spans)) => {
            let mut parser = Parser::new_with_spans(tokens, spans);
            if let Err(err_msg) = parser.parse_file_declarations(file_path) {
                let span = parser.current_span();
                diagnostics.push(Diagnostic {
                    range: Range {
                        start: Position {
                            line: span.line.saturating_sub(1) as u32,
                            character: span.col.saturating_sub(1) as u32,
                        },
                        end: Position {
                            line: span.line.saturating_sub(1) as u32,
                            character: span.col as u32,
                        },
                    },
                    severity: 1,
                    source: "hart".to_string(),
                    message: err_msg,
                });
            }
        }
    }

    send_notification(stdout, "textDocument/publishDiagnostics", json!({
        "uri": uri,
        "diagnostics": diagnostics
    }))?;

    Ok(())
}

fn parse_error_to_diagnostic(error_str: &str) -> Diagnostic {
    let mut line = 0u32;
    let mut col = 0u32;
    let mut message = error_str.to_string();

    for part in error_str.split('\n') {
        let segments: Vec<&str> = part.split(':').collect();
        for i in 0..segments.len().saturating_sub(2) {
            if let (Ok(l), Ok(c)) = (
                segments[i].trim().parse::<u32>(),
                segments[i + 1].trim().parse::<u32>(),
            ) {
                line = l.saturating_sub(1);
                col = c.saturating_sub(1);
                if let Some(pos) = part.find("error:") {
                    message = part[pos + 6..].trim().to_string();
                } else {
                    message = part.to_string();
                }
                break;
            }
        }
        if line != 0 || col != 0 {
            break;
        }
    }

    Diagnostic {
        range: Range {
            start: Position { line, character: col },
            end: Position {
                line,
                character: col.saturating_add(1),
            },
        },
        severity: 1, // Error
        source: "hart".to_string(),
        message,
    }
}
