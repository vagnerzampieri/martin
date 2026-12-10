use std::time::Duration;

use reqwest::blocking::{Client, Response};
use serde_json::{json, Value};

/// Where Ollama listens by default.
pub const DEFAULT_BASE: &str = "http://127.0.0.1:11434";
/// Context ceiling for a model whose metadata does not report one.
pub const UNKNOWN_CONTEXT_CEILING: u32 = 32768;

const PROBE_TIMEOUT: Duration = Duration::from_secs(1);
/// Reads model metadata from disk, which can be slow on a cold cache.
const SHOW_TIMEOUT: Duration = Duration::from_secs(10);
/// Room left in the context for the answer, and the cap on its length: without
/// a cap a small model can keep generating long after it should have stopped.
const ANSWER_TOKENS: u32 = 1024;
const MIN_CONTEXT: u32 = 4096;

/// `timeout` bounds the whole request; `None` waits as long as Ollama keeps
/// the connection open.
fn client(timeout: Option<Duration>) -> Result<Client, String> {
    // Ollama is on localhost: a proxy from the environment must not intercept it.
    Client::builder()
        .connect_timeout(PROBE_TIMEOUT)
        .timeout(timeout)
        .no_proxy()
        .build()
        .map_err(|e| format!("Failed to build HTTP client: {}", e))
}

fn parse_json(response: Response) -> Result<Value, String> {
    let text = response
        .text()
        .map_err(|e| format!("Failed to read Ollama response: {}", e))?;
    serde_json::from_str(&text).map_err(|e| format!("Invalid JSON from Ollama: {}", e))
}

/// Installed model names, in Ollama's order; `None` when Ollama is not reachable.
pub fn list_models(base: &str) -> Option<Vec<String>> {
    let response = client(Some(PROBE_TIMEOUT))
        .ok()?
        .get(format!("{base}/api/tags"))
        .send()
        .ok()?;
    let body = parse_json(response.error_for_status().ok()?).ok()?;
    body["models"]
        .as_array()?
        .iter()
        .map(|model| model["name"].as_str().map(str::to_string))
        .collect()
}

/// The model's maximum context in tokens: `Ok(None)` when its metadata does
/// not report one, `Err` when Ollama could not be asked. Only the first falls
/// back to a default ceiling; guessing after a failure could send a prompt
/// the model then silently truncates.
pub fn context_length(base: &str, model: &str) -> Result<Option<u32>, String> {
    let response = client(Some(SHOW_TIMEOUT))?
        .post(format!("{base}/api/show"))
        .body(json!({ "model": model }).to_string())
        .send()
        .and_then(Response::error_for_status)
        .map_err(|e| format!("Failed to read model details from Ollama: {}", e))?;
    let body = parse_json(response)?;
    let info = &body["model_info"];
    let Some(architecture) = info["general.architecture"].as_str() else {
        return Ok(None);
    };
    let length = info[format!("{architecture}.context_length")].as_u64();
    Ok(length.and_then(|l| u32::try_from(l).ok()))
}

/// Context to request for `prompt`: what it needs plus room for the answer.
/// Ollama silently drops the start of a prompt that does not fit, so a prompt
/// that needs more than `ceiling` is refused rather than sent capped.
///
/// Portuguese measured 3.0 chars/token; counting 2.5 leaves ~20% for denser
/// text (numbers, names, other languages) and the chat template.
pub fn context_window(prompt: &str, ceiling: u32) -> Result<u32, String> {
    let prompt_tokens = u32::try_from(prompt.chars().count() * 2 / 5).unwrap_or(u32::MAX);
    let needed = prompt_tokens
        .saturating_add(ANSWER_TOKENS)
        .div_ceil(1024)
        .saturating_mul(1024);
    if needed > ceiling {
        return Err(format!(
            "Transcription is too long for this model (needs about {needed} tokens, the model allows {ceiling})"
        ));
    }
    Ok(needed.max(MIN_CONTEXT.min(ceiling)))
}

pub fn chat(base: &str, model: &str, prompt: &str, num_ctx: u32) -> Result<String, String> {
    let request = json!({
        "model": model,
        "messages": [{ "role": "user", "content": prompt }],
        "stream": false,
        // A reasoning model would spend the answer's token budget thinking.
        "think": false,
        "options": { "num_ctx": num_ctx, "num_predict": ANSWER_TOKENS },
    });
    // No overall timeout: on a CPU-only machine reading a one-hour transcript
    // alone takes tens of minutes (measured ~7 prompt tokens/s), and a fixed
    // limit would fail every long summary there.
    let response = client(None)?
        .post(format!("{base}/api/chat"))
        .body(request.to_string())
        .send()
        .map_err(|e| format!("Failed to reach Ollama: {}", e))?;
    let status = response.status();
    parse_chat_response(status, &parse_json(response)?)
}

/// The answer's text. An answer stopped by the length cap is an error, not a
/// summary: saving it would keep a summary that ends mid-sentence.
fn parse_chat_response(status: reqwest::StatusCode, body: &Value) -> Result<String, String> {
    if !status.is_success() {
        let detail = body["error"].as_str().unwrap_or("no details");
        return Err(format!("Ollama failed ({status}): {detail}"));
    }
    if body["done_reason"] == "length" {
        return Err(format!(
            "The model did not finish the summary within {ANSWER_TOKENS} tokens"
        ));
    }
    body["message"]["content"]
        .as_str()
        .map(|content| content.trim().to_string())
        .ok_or_else(|| "Ollama response has no message content".to_string())
}

/// Summarizes `prompt` with `model`, sizing the context to the prompt.
pub fn complete(base: &str, model: &str, prompt: &str) -> Result<String, String> {
    let ceiling = context_length(base, model)?.unwrap_or(UNKNOWN_CONTEXT_CEILING);
    let num_ctx = context_window(prompt, ceiling)?;
    chat(base, model, prompt, num_ctx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc::{self, Receiver};

    /// A one-shot HTTP server: answers one connection per canned response,
    /// in order, and hands back each request's first line and body.
    fn serve(responses: Vec<(u16, &str)>) -> (String, Receiver<(String, String)>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let responses: Vec<(u16, String)> = responses
            .into_iter()
            .map(|(s, b)| (s, b.to_string()))
            .collect();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for (status, body) in responses {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first_line = String::new();
                reader.read_line(&mut first_line).unwrap();
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    if header == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = header.split_once(':') {
                        if name.eq_ignore_ascii_case("content-length") {
                            length = value.trim().parse().unwrap();
                        }
                    }
                }
                let mut request_body = vec![0; length];
                reader.read_exact(&mut request_body).unwrap();
                tx.send((
                    first_line.trim().to_string(),
                    String::from_utf8(request_body).unwrap(),
                ))
                .unwrap();
                let mut stream = stream;
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        (base, rx)
    }

    fn json(text: &str) -> serde_json::Value {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn context_window_has_a_floor_of_4096() {
        assert_eq!(context_window("short", 32768), Ok(4096));
    }

    #[test]
    fn context_window_rounds_up_to_1024() {
        let prompt = "a".repeat(15000); // 6000 + 1024 = 7024 → 7168
        assert_eq!(context_window(&prompt, 32768), Ok(7168));
    }

    #[test]
    fn context_window_counts_chars_not_bytes() {
        let prompt = "ç".repeat(15000);
        assert_eq!(context_window(&prompt, 32768), Ok(7168));
    }

    #[test]
    fn context_window_refuses_above_the_ceiling() {
        let prompt = "a".repeat(3 * 40000);
        assert!(context_window(&prompt, 32768).is_err());
    }

    #[test]
    fn context_window_accepts_exactly_the_ceiling() {
        let prompt = "a".repeat(17920); // 7168 + 1024 = 8192
        assert_eq!(context_window(&prompt, 8192), Ok(8192));
    }

    #[test]
    fn context_window_floor_never_exceeds_a_small_model() {
        assert_eq!(context_window("short", 2048), Ok(2048));
    }

    #[test]
    fn context_window_leaves_room_for_denser_text() {
        // Measured Portuguese ran at 3.0 chars/token; numbers, names and other
        // languages run denser. At 2.6 chars/token this prompt is ~13 846 tokens.
        let prompt = "a".repeat(36000);
        let window = context_window(&prompt, 32768).unwrap();
        assert!(window >= 36000 * 10 / 26 + 1024, "{window}");
    }

    #[test]
    fn list_models_returns_names_in_order() {
        let (base, requests) = serve(vec![(
            200,
            r#"{"models":[{"name":"qwen2.5:1.5b"},{"name":"llama3.2"}]}"#,
        )]);
        assert_eq!(
            list_models(&base),
            Some(vec!["qwen2.5:1.5b".to_string(), "llama3.2".to_string()])
        );
        assert!(requests.recv().unwrap().0.starts_with("GET /api/tags"));
    }

    #[test]
    fn list_models_is_none_when_nothing_listens() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        assert_eq!(list_models(&base), None);
    }

    #[test]
    fn context_length_reads_the_architecture_key() {
        let (base, requests) = serve(vec![(
            200,
            r#"{"model_info":{"general.architecture":"qwen2","qwen2.context_length":32768}}"#,
        )]);
        assert_eq!(context_length(&base, "qwen2.5:1.5b"), Ok(Some(32768)));
        let (line, body) = requests.recv().unwrap();
        assert!(line.starts_with("POST /api/show"));
        assert_eq!(json(&body)["model"], "qwen2.5:1.5b");
    }

    #[test]
    fn context_length_is_none_without_model_info() {
        let (base, _requests) = serve(vec![(200, "{}")]);
        assert_eq!(context_length(&base, "m"), Ok(None));
    }

    #[test]
    fn context_length_fails_when_ollama_fails() {
        let (base, _requests) = serve(vec![(500, r#"{"error":"boom"}"#)]);
        assert!(context_length(&base, "m").is_err());
    }

    #[test]
    fn chat_sends_num_ctx_and_returns_the_content() {
        let (base, requests) = serve(vec![(
            200,
            r#"{"message":{"role":"assistant","content":"  resumo  "},"done":true}"#,
        )]);
        assert_eq!(chat(&base, "m", "o prompt", 6144), Ok("resumo".to_string()));
        let (line, body) = requests.recv().unwrap();
        assert!(line.starts_with("POST /api/chat"));
        let sent = json(&body);
        assert_eq!(sent["model"], "m");
        assert_eq!(sent["stream"], false);
        assert_eq!(sent["options"]["num_ctx"], 6144);
        assert_eq!(sent["options"]["num_predict"], 1024);
        assert_eq!(sent["think"], false);
        assert_eq!(sent["messages"][0]["role"], "user");
        assert_eq!(sent["messages"][0]["content"], "o prompt");
    }

    #[test]
    fn chat_surfaces_the_ollama_error_message() {
        let (base, _requests) = serve(vec![(404, r#"{"error":"model 'x' not found"}"#)]);
        let error = chat(&base, "x", "p", 4096).unwrap_err();
        assert!(error.contains("model 'x' not found"), "{error}");
    }

    #[test]
    fn chat_refuses_an_answer_cut_off_by_the_length_cap() {
        let (base, _requests) = serve(vec![(
            200,
            r#"{"message":{"role":"assistant","content":"metade de um"},"done":true,"done_reason":"length"}"#,
        )]);
        let error = chat(&base, "m", "p", 4096).unwrap_err();
        assert!(error.contains("1024"), "{error}");
    }

    const QWEN_SHOW: &str =
        r#"{"model_info":{"general.architecture":"qwen2","qwen2.context_length":32768}}"#;
    const CHAT_OK: &str = r#"{"message":{"role":"assistant","content":"ok"},"done":true}"#;

    #[test]
    fn complete_uses_the_model_ceiling_and_sends_the_estimate() {
        let (base, requests) = serve(vec![(200, QWEN_SHOW), (200, CHAT_OK)]);
        assert_eq!(complete(&base, "m", "curto"), Ok("ok".to_string()));
        assert!(requests.recv().unwrap().0.starts_with("POST /api/show"));
        let (line, body) = requests.recv().unwrap();
        assert!(line.starts_with("POST /api/chat"));
        assert_eq!(json(&body)["options"]["num_ctx"], 4096);
    }

    #[test]
    fn complete_refuses_without_calling_chat_when_too_long() {
        let small =
            r#"{"model_info":{"general.architecture":"llama","llama.context_length":4096}}"#;
        let (base, requests) = serve(vec![(200, small), (200, CHAT_OK)]);
        let prompt = "a".repeat(3 * 8000);
        assert!(complete(&base, "m", &prompt).is_err());
        assert!(requests.recv().unwrap().0.starts_with("POST /api/show"));
        assert!(requests
            .recv_timeout(std::time::Duration::from_millis(200))
            .is_err());
    }

    #[test]
    fn complete_falls_back_to_32768_when_show_has_no_length() {
        let (base, requests) = serve(vec![(200, "{}"), (200, CHAT_OK)]);
        let prompt = "a".repeat(60000); // 24000 + 1024 → 25600
        assert_eq!(complete(&base, "m", &prompt), Ok("ok".to_string()));
        requests.recv().unwrap();
        let (_, body) = requests.recv().unwrap();
        assert_eq!(json(&body)["options"]["num_ctx"], 25600);
    }

    #[test]
    fn complete_fails_without_calling_chat_when_show_fails() {
        let (base, requests) = serve(vec![(500, r#"{"error":"boom"}"#), (200, CHAT_OK)]);
        assert!(complete(&base, "m", "curto").is_err());
        requests.recv().unwrap();
        assert!(requests
            .recv_timeout(std::time::Duration::from_millis(200))
            .is_err());
    }

    #[test]
    #[ignore = "needs a running Ollama with qwen2.5:1.5b"]
    fn real_ollama_summarizes_portuguese() {
        let prompt = crate::llm::prompt::render(
            crate::llm::prompt::DEFAULT_SUMMARY_PROMPT,
            "Alice disse que o orçamento fecha em março. Bob vai revisar os contratos.",
        );
        let summary = complete(DEFAULT_BASE, "qwen2.5:1.5b", &prompt).unwrap();
        assert!(!summary.is_empty());
        println!("{summary}");
    }
}
