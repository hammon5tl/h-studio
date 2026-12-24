//! OpenAI-compatible stream assembly. Text never becomes executable tools here:
//! only structured tool_calls returned by the API are eligible for execution.
use super::{truncate, ToolCall};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

#[derive(Default)]
pub(super) struct ResponseAccumulator {
    pub content: String,
    pub reasoning: String,
    pub tools: BTreeMap<u64, ToolCall>,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub reasoning_tokens: u64,
    pub cached_prompt_tokens: u64,
    pub prompt_reported: bool,
    pub completion_reported: bool,
    completion_snapshot_bytes: usize,
    generation_progress: Option<(u64, usize)>,
    pub tokens_per_second: Option<f64>,
    pub finished: bool,
    pub finish_reason: Option<String>,
}

impl ResponseAccumulator {
    pub fn usage_reported(&self) -> bool {
        self.prompt_reported && self.completion_reported
    }
    fn generated_bytes(&self) -> usize {
        self.tools.values().fold(
            self.content.len().saturating_add(self.reasoning.len()),
            |bytes, call| {
                bytes
                    .saturating_add(call.name.len())
                    .saturating_add(call.arguments.len())
            },
        )
    }
    /// Native progress counts occupancy only; it never becomes billed usage.
    /// Call after consuming the event so its snapshot covers that event's text,
    /// reasoning and structured tool arguments.
    pub fn observe_generation_progress(&mut self, data: &Value) {
        let Some(tokens) = data.pointer("/timings/predicted_n").and_then(Value::as_u64) else {
            return;
        };
        if self.generation_progress.is_some_and(|(previous, _)| tokens < previous) {
            return;
        }
        self.generation_progress = Some((tokens, self.generated_bytes()));
    }
    /// Current generated occupancy and whether any part is estimated. Usage
    /// and native progress snapshots cover output assembled in their event;
    /// later output is estimated until another count arrives. Reported usage
    /// takes precedence over progress, including the final authoritative count.
    pub fn current_generated_tokens(&self) -> (u64, bool) {
        let bytes = self.generated_bytes();
        if self.completion_reported {
            let unreported_bytes = bytes.saturating_sub(self.completion_snapshot_bytes);
            (
                self.completion_tokens
                    .saturating_add((unreported_bytes as u64).div_ceil(3)),
                unreported_bytes > 0,
            )
        } else if let Some((tokens, snapshot_bytes)) = self.generation_progress {
            let unreported_bytes = bytes.saturating_sub(snapshot_bytes);
            (
                tokens.saturating_add((unreported_bytes as u64).div_ceil(3)),
                unreported_bytes > 0,
            )
        } else {
            ((bytes as u64).div_ceil(3), true)
        }
    }
    fn usage(&mut self, data: &Value) {
        // Engine timings are cumulative too. One token has no measurable pace.
        let timings = &data["timings"];
        if let (Some(2..), Some(pace)) = (
            timings["predicted_n"].as_u64(),
            timings["predicted_per_second"].as_f64(),
        ) {
            self.tokens_per_second = Some(pace);
        }
        let Some(usage) = data.get("usage").filter(|v| v.is_object()) else {
            return;
        };
        // Streaming usage is a cumulative snapshot for this request, not a
        // delta. Some providers repeat it on every chunk and again at the end.
        if let Some(value) = usage["prompt_tokens"].as_u64() {
            self.prompt_tokens = self.prompt_tokens.max(value);
            self.prompt_reported = true;
        }
        if let Some(value) = usage["completion_tokens"].as_u64() {
            self.completion_tokens = self.completion_tokens.max(value);
            self.completion_reported = true;
            self.completion_snapshot_bytes = self.generated_bytes();
        }
        if let Some(value) = usage["completion_tokens_details"]["reasoning_tokens"].as_u64() {
            self.reasoning_tokens = self.reasoning_tokens.max(value);
        }
        if let Some(value) = usage["prompt_tokens_details"]["cached_tokens"].as_u64() {
            self.cached_prompt_tokens = self.cached_prompt_tokens.max(value);
        }
    }
    fn check_error(data: &Value) -> Result<(), String> {
        if let Some(error) = data.get("error").filter(|v| !v.is_null()) {
            return Err(format!(
                "Model generation failed: {}",
                truncate(&error.to_string(), 2048)
            ));
        }
        Ok(())
    }
    fn finish(&mut self, choice: &Value) {
        if let Some(reason) = choice["finish_reason"].as_str() {
            self.finished = true;
            self.finish_reason = Some(reason.to_owned());
        }
    }
    pub fn consume(&mut self, data: &Value) -> Result<(String, String), String> {
        let result = self.consume_delta(data);
        // Measure a snapshot after appending its output, including when the
        // event fails validation, so reported tokens are never counted twice.
        self.usage(data);
        result
    }
    fn consume_delta(&mut self, data: &Value) -> Result<(String, String), String> {
        Self::check_error(data)?;
        let choices = data["choices"].as_array();
        let Some(choice) = choices.and_then(|values| values.first()) else {
            if data.get("usage").is_some() || super::prompt_reading::PromptProgress::from_event(data).is_some() {
                return Ok((String::new(), String::new()));
            }
            return Err("The provider returned an unsupported chat stream event".into());
        };
        if choices.is_some_and(|values| values.len() != 1) {
            return Err("The provider returned multiple choices for one agent request".into());
        }
        self.finish(choice);
        let delta = &choice["delta"];
        if delta["role"]
            .as_str()
            .is_some_and(|role| role != "assistant")
        {
            return Err("The provider returned a non-assistant generation role".into());
        }
        let text = delta["content"]
            .as_str()
            .or_else(|| delta["refusal"].as_str())
            .unwrap_or("")
            .to_owned();
        let reasoning = delta["reasoning_content"]
            .as_str()
            .or_else(|| delta["reasoning"].as_str())
            .unwrap_or("")
            .to_owned();
        self.content.push_str(&text);
        self.reasoning.push_str(&reasoning);
        if let Some(calls) = delta["tool_calls"].as_array() {
            for call in calls {
                let index = call["index"]
                    .as_u64()
                    .ok_or("Tool-call stream has no index")?;
                if index > 15 {
                    return Err("Too many streamed tool calls".into());
                }
                if call["type"].as_str().is_some_and(|kind| kind != "function") {
                    return Err("The provider returned an unsupported tool-call type".into());
                }
                let entry = self.tools.entry(index).or_insert_with(|| ToolCall {
                    presentation: None,
                    id: String::new(),
                    name: String::new(),
                    arguments: String::new(),
                });
                if let Some(id) = call["id"].as_str() {
                    if entry.id.is_empty() {
                        entry.id = id.to_owned();
                    } else if !id.is_empty() && entry.id != id {
                        return Err("The provider changed a streamed tool-call id".into());
                    }
                }
                if let Some(name) = call["function"]["name"].as_str() {
                    entry.name.push_str(name);
                }
                if let Some(arguments) = call["function"]["arguments"].as_str() {
                    entry.arguments.push_str(arguments);
                }
            }
        }
        // Legacy function_call responses have no stable tool_call_id and cannot
        // be acknowledged with modern tool-result messages. Fail explicitly.
        if !delta["function_call"].is_null() {
            return Err("This provider returned legacy function_call data. Use an OpenAI-compatible provider with tool_calls support.".into());
        }
        Ok((text, reasoning))
    }
    pub fn consume_full(&mut self, data: &Value) -> Result<(), String> {
        let result = self.consume_message(data);
        self.usage(data);
        result
    }
    fn consume_message(&mut self, data: &Value) -> Result<(), String> {
        Self::check_error(data)?;
        if data["choices"]
            .as_array()
            .is_some_and(|choices| choices.len() > 1)
        {
            return Err("The provider returned multiple choices for one agent request".into());
        }
        let choice = &data["choices"][0];
        let message = &choice["message"];
        if message.is_null() {
            return Err("The provider returned no assistant message".into());
        }
        if message["role"]
            .as_str()
            .is_some_and(|role| role != "assistant")
        {
            return Err("The provider returned a non-assistant generation role".into());
        }
        self.finish(choice);
        self.content = message["content"]
            .as_str()
            .or_else(|| message["refusal"].as_str())
            .unwrap_or("")
            .into();
        self.reasoning = message["reasoning_content"]
            .as_str()
            .or_else(|| message["reasoning"].as_str())
            .unwrap_or("")
            .into();
        if let Some(calls) = message["tool_calls"].as_array() {
            if calls.len() > 16 {
                return Err("The model requested too many tools in one response".into());
            }
            for (index, call) in calls.iter().enumerate() {
                if call["type"].as_str().is_some_and(|kind| kind != "function") {
                    return Err("The provider returned an unsupported tool-call type".into());
                }
                self.tools.insert(
                    index as u64,
                    ToolCall {
                        presentation: None,
                        id: call["id"].as_str().unwrap_or("").into(),
                        name: call["function"]["name"].as_str().unwrap_or("").into(),
                        arguments: call["function"]["arguments"].as_str().unwrap_or("").into(),
                    },
                );
            }
        }
        if !message["function_call"].is_null() {
            return Err("This provider returned legacy function_call data. Use an OpenAI-compatible provider with tool_calls support.".into());
        }
        // A full JSON response is a complete transport even when a compatible
        // server omits finish_reason. Tool argument validation still applies.
        self.finished = true;
        Ok(())
    }
    pub fn calls(&self) -> Result<Vec<ToolCall>, String> {
        if self.finish_reason.as_deref() == Some("content_filter") {
            return Err("The provider filtered this response; no pending tool was executed".into());
        }
        if self.finish_reason.as_deref() == Some("length") && !self.tools.is_empty() {
            return Err("The model reached its output limit while preparing a tool call. No pending tool was executed; use a shorter request or increase the context.".into());
        }
        let mut ids = HashSet::new();
        for call in self.tools.values() {
            if call.id.is_empty() || call.name.is_empty() || !ids.insert(call.id.clone()) {
                return Err("The provider returned malformed tool calls".into());
            }
        }
        if self.tools.is_empty() && self.finish_reason.as_deref() == Some("tool_calls") {
            return Err(
                "The model ended with tool_calls but returned no structured function call".into(),
            );
        }
        Ok(self.tools.values().cloned().collect())
    }
    /// A confirmed stop can still contain no answer (for example, a broken
    /// template or a reasoning-only response). Keep the partial work, but do
    /// not report that turn as successfully answered or repeat its tools.
    pub fn require_answer_or_tools(&self) -> Result<(), String> {
        if !self.tools.is_empty() || !self.content.trim().is_empty() {
            return Ok(());
        }
        if self.reasoning.trim().is_empty() {
            Err("The model finished without returning an answer or a tool call. Check the model and its chat template, or choose another model. No automatic retry was made.".into())
        } else {
            Err("The model returned reasoning but no final answer or tool call. Check the model and its chat template, or choose another model. The reasoning is saved; no automatic retry was made.".into())
        }
    }
    pub fn unparsed_tool_markup(&self) -> bool {
        // Diagnostic only. Never interpret markup from text, code examples,
        // quoted user content, reasoning or tool output as executable actions.
        if !self.tools.is_empty() {
            return false;
        }
        let mut fenced = false;
        let mut candidate = false;
        for line in self.content.lines() {
            let line = line.trim_start();
            if line.starts_with("```") || line.starts_with("~~~") {
                fenced = !fenced;
                continue;
            }
            if fenced || line.starts_with('>') {
                continue;
            }
            if line.starts_with("<tool_call>") {
                candidate = true;
            }
            if candidate && (line.starts_with("<function=") || line.starts_with("{\"name\"")) {
                return true;
            }
        }
        false
    }
}

// Match Ollama's client event-buffer size (decimal MB). This is not a cap on
// generated text, accumulated tool arguments, an HTTP chunk or the whole reply.
pub(crate) const MAX_STREAM_EVENT_BYTES: usize = 8_000_000;
// A single data line also contains the SSE `data: ` prefix. Bound unfinished
// lines independently, including comments/unknown fields, before buffering them.
const MAX_STREAM_LINE_BYTES: usize = MAX_STREAM_EVENT_BYTES + b"data: ".len();

/// SSE frames may span HTTP chunks, UTF-8 codepoints and data lines. The last
/// frame is still processed if a compatible server closes without a final LF.
#[derive(Default)]
pub(super) struct SseDecoder {
    pending: Vec<u8>,
    data: String,
    has_data: bool,
    skip_lf: bool,
    pub done: bool,
}
impl SseDecoder {
    pub fn push<'a>(
        &'a mut self,
        mut bytes: &'a [u8],
    ) -> impl Iterator<Item = Result<Value, String>> + 'a {
        let mut failed = false;
        std::iter::from_fn(move || {
            if failed {
                return None;
            }
            match self.next_event(&mut bytes) {
                Ok(Some(event)) => Some(Ok(event)),
                Ok(None) => None,
                Err(error) => {
                    failed = true;
                    Some(Err(error))
                }
            }
        })
    }
    fn next_event(&mut self, bytes: &mut &[u8]) -> Result<Option<Value>, String> {
        // Process each event before reading the next: one network chunk may
        // contain many valid events, even beyond 8 MB, followed by a bad one.
        // Earlier content/usage must reach the caller before that error.
        while !bytes.is_empty() && !self.done {
            if self.skip_lf {
                self.skip_lf = false;
                if bytes[0] == b'\n' {
                    *bytes = &bytes[1..];
                    continue;
                }
            }
            let end = bytes.iter().position(|byte| matches!(byte, b'\n' | b'\r'));
            let segment = &bytes[..end.unwrap_or(bytes.len())];
            if self.pending.len().saturating_add(segment.len()) > MAX_STREAM_LINE_BYTES {
                return Err("Provider stream line exceeded the 8 MB buffer limit".into());
            }
            self.pending.extend_from_slice(segment);
            let Some(end) = end else {
                *bytes = &[];
                break;
            };
            self.skip_lf = bytes[end] == b'\r';
            *bytes = &bytes[end + 1..];
            let line = std::mem::take(&mut self.pending);
            if let Some(event) = self.line(&line)? {
                return Ok(Some(event));
            }
        }
        Ok(None)
    }
    pub fn finish(&mut self) -> Result<Vec<Value>, String> {
        let mut events = Vec::new();
        if !self.pending.is_empty() && !self.done {
            let line = std::mem::take(&mut self.pending);
            if let Some(event) = self.line(&line)? {
                events.push(event);
            }
        }
        if !self.done {
            if let Some(event) = self.flush()? {
                events.push(event);
            }
        }
        Ok(events)
    }
    fn line(&mut self, line: &[u8]) -> Result<Option<Value>, String> {
        let line = std::str::from_utf8(line).map_err(|_| "Invalid UTF-8 in provider stream")?;
        if line.is_empty() {
            return self.flush();
        }
        if let Some(data) = line.strip_prefix("data:") {
            let data = data.strip_prefix(' ').unwrap_or(data);
            let separator = usize::from(self.has_data);
            if self.data.len().saturating_add(separator).saturating_add(data.len())
                > MAX_STREAM_EVENT_BYTES
            {
                return Err("Provider stream event exceeded the 8 MB per-event limit".into());
            }
            if self.has_data {
                self.data.push('\n');
            }
            self.data.push_str(data);
            self.has_data = true;
        }
        // Comments, heartbeat lines and other SSE fields do not accumulate
        // toward the next event's payload budget.
        Ok(None)
    }
    fn flush(&mut self) -> Result<Option<Value>, String> {
        let data = std::mem::take(&mut self.data);
        self.has_data = false;
        if data.trim().is_empty() {
            return Ok(None);
        }
        if data.trim() == "[DONE]" {
            self.done = true;
            return Ok(None);
        }
        serde_json::from_str(&data)
            .map(Some)
            .map_err(|e| format!("Invalid provider stream event: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn push(decoder: &mut SseDecoder, bytes: &[u8]) -> Result<Vec<Value>, String> {
        decoder.push(bytes).collect()
    }
    #[test]
    fn sse_chunked_utf8_crlf_multiline_and_final_frame() {
        let wire = "event: message\r\ndata: {\"choices\":\r\ndata: [{\"delta\":{\"content\":\"é\"}}]}\r\n\r\n: ping\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}";
        let mut decoder = SseDecoder::default();
        let mut events = vec![];
        for byte in wire.as_bytes() {
            events.extend(push(&mut decoder, &[*byte]).unwrap());
        }
        events.extend(decoder.finish().unwrap());
        let mut response = ResponseAccumulator::default();
        for event in events {
            response.consume(&event).unwrap();
        }
        assert_eq!(response.content, "é");
        assert!(response.finished);
    }
    fn padded_event(size: usize) -> String {
        let mut data = json!({"choices":[{"delta":{"content":"é"}}]}).to_string();
        assert!(data.len() <= size);
        data.extend(std::iter::repeat_n(' ', size - data.len()));
        data
    }

    #[test]
    fn sse_exact_event_limit_and_eof_are_valid_and_budget_resets() {
        let data = padded_event(MAX_STREAM_EVENT_BYTES);
        let mut decoder = SseDecoder::default();
        for ending in ["\n\n", ""] {
            let wire = format!("data: {data}{ending}");
            let mut events = Vec::new();
            for chunk in wire.as_bytes().chunks(31_337) {
                events.extend(push(&mut decoder, chunk).unwrap());
            }
            events.extend(decoder.finish().unwrap());
            assert_eq!(events.len(), 1);
            assert_eq!(events[0]["choices"][0]["delta"]["content"], "é");
            assert!(decoder.pending.is_empty());
            assert!(decoder.data.is_empty());
        }
    }

    #[test]
    fn sse_rejects_oversized_events_and_unterminated_lines_before_buffering() {
        let data = padded_event(MAX_STREAM_EVENT_BYTES + 1);
        let mut decoder = SseDecoder::default();
        // No delimiter is required to reject an overlong physical line.
        assert!(push(&mut decoder, format!("data: {data}").as_bytes()).unwrap_err().contains("8 MB"));
        assert!(decoder.pending.len() <= MAX_STREAM_LINE_BYTES);
        assert!(decoder.data.is_empty());

        // Splitting a line between network chunks must not bypass the check.
        let mut decoder = SseDecoder::default();
        push(&mut decoder, b"data: ").unwrap();
        for chunk in data.as_bytes()[..MAX_STREAM_EVENT_BYTES].chunks(4096) {
            assert!(push(&mut decoder, chunk).unwrap().is_empty());
        }
        assert!(push(&mut decoder, b" ").unwrap_err().contains("8 MB"));
        assert_eq!(decoder.pending.len(), MAX_STREAM_LINE_BYTES);
    }

    #[test]
    fn sse_multiline_payload_limit_counts_joined_newlines() {
        for extra in [0, 1] {
            let data = padded_event(MAX_STREAM_EVENT_BYTES - 1 + extra);
            // Split at a JSON whitespace boundary, not inside a JSON string.
            let wire = format!("data: {{\ndata: {}\n\n", &data[1..]);
            let mut decoder = SseDecoder::default();
            let result = push(&mut decoder, wire.as_bytes());
            if extra == 0 {
                assert_eq!(result.unwrap().len(), 1);
            } else {
                assert!(result.unwrap_err().contains("per-event limit"));
            }
        }
    }

    #[test]
    fn sse_large_coalesced_stream_keeps_text_reasoning_tool_arguments_and_usage() {
        let mut wire = String::new();
        for index in 0..80 {
            let arguments = match index {
                0 => "{\"text\":\"",
                79 => "\"}",
                _ => "x",
            };
            let mut call = json!({"index":0,"function":{"arguments":arguments}});
            if index == 0 {
                call["id"] = json!("call");
                call["type"] = json!("function");
                call["function"]["name"] = json!("write_file");
            }
            let event = json!({"choices":[{"delta":{"content":"a","reasoning_content":"b","tool_calls":[call]}}]});
            // JSON whitespace inflates transport, not conversation/context.
            wire.push_str(&format!("data: {event}{}\n\n", " ".repeat(128_000)));
        }
        wire.push_str(&format!("data: {}\n\ndata: {}\n\ndata: [DONE]\n\n", json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}), json!({"choices":[],"usage":{"prompt_tokens":42,"completion_tokens":160}})));
        assert!(wire.len() > MAX_STREAM_EVENT_BYTES);
        // A single HTTP chunk larger than the cap is still valid.
        let mut decoder = SseDecoder::default();
        let events = push(&mut decoder, wire.as_bytes()).unwrap();
        let mut response = ResponseAccumulator::default();
        for event in events {
            response.consume(&event).unwrap();
        }
        assert_eq!(response.content, "a".repeat(80));
        assert_eq!(response.reasoning, "b".repeat(80));
        let calls = response.calls().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(serde_json::from_str::<Value>(&calls[0].arguments).unwrap()["text"], "x".repeat(78));
        assert!(response.finished && response.usage_reported() && decoder.done);
        assert_eq!((response.prompt_tokens, response.completion_tokens), (42, 160));
    }

    #[test]
    fn sse_heartbeat_and_unknown_fields_do_not_accumulate_or_reset_pending_data() {
        let mut decoder = SseDecoder::default();
        push(&mut decoder, b"data: {\n").unwrap();
        let heartbeat = format!(": {}\nid: ignored\n", " ".repeat(1_000_000));
        for _ in 0..9 {
            assert!(push(&mut decoder, heartbeat.as_bytes()).unwrap().is_empty());
        }
        let events = push(&mut decoder, b"data: \"choices\":[{\"delta\":{}}]}\n\n").unwrap();
        assert_eq!(events.len(), 1);
    }

    #[test]
    fn sse_delivers_prior_events_before_error_in_the_same_http_chunk() {
        for tail in [format!("data: {}", " ".repeat(MAX_STREAM_LINE_BYTES)), "data: invalid json\n\n".into()] {
            let first = json!({"choices":[{"delta":{"content":"Kept."}}],"usage":{"prompt_tokens":41,"completion_tokens":2}});
            let wire = format!("data: {first}\n\n{tail}");
            let mut decoder = SseDecoder::default();
            let mut events = decoder.push(wire.as_bytes());
            let mut response = ResponseAccumulator::default();
            response.consume(&events.next().unwrap().unwrap()).unwrap();
            assert_eq!(response.content, "Kept.");
            assert_eq!((response.prompt_tokens, response.completion_tokens), (41, 2));
            assert!(events.next().unwrap().is_err());
            assert!(events.next().is_none());
        }
    }

    #[test]
    fn sse_done_ignores_trailing_oversized_bytes_in_same_or_later_chunks() {
        let mut wire = b"data: [DONE]\n\n".to_vec();
        wire.resize(wire.len() + MAX_STREAM_LINE_BYTES + 1, b'x');
        let mut decoder = SseDecoder::default();
        assert!(push(&mut decoder, &wire).unwrap().is_empty());
        assert!(decoder.done);
        assert!(push(&mut decoder, &wire).unwrap().is_empty());
        assert!(decoder.finish().unwrap().is_empty());
        assert!(decoder.pending.is_empty());
    }

    #[test]
    fn sse_lf_crlf_and_cr_delimiters_are_independent_of_chunk_boundaries() {
        for ending in ["\n", "\r\n", "\r"] {
            let wire = format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"é\"}}}}]}}{ending}{ending}data: [DONE]{ending}{ending}");
            let mut decoder = SseDecoder::default();
            let mut events = Vec::new();
            for byte in wire.as_bytes() {
                events.extend(push(&mut decoder, &[*byte]).unwrap());
            }
            assert_eq!(events.len(), 1);
            assert_eq!(events[0]["choices"][0]["delta"]["content"], "é");
            assert!(decoder.done);
        }
    }

    #[test]
    fn usage_snapshots_are_not_deltas_and_zero_is_a_report() {
        let mut response = ResponseAccumulator::default();
        assert!(!response.usage_reported());
        for tokens in [3, 6, 6, 0] {
            response.consume(&json!({"choices":[],"usage":{"prompt_tokens":42,"completion_tokens":tokens,"completion_tokens_details":{"reasoning_tokens":2},"prompt_tokens_details":{"cached_tokens":7}}})).unwrap();
        }
        assert!(response.usage_reported());
        assert_eq!(
            (
                response.prompt_tokens,
                response.completion_tokens,
                response.reasoning_tokens,
                response.cached_prompt_tokens
            ),
            (42, 6, 2, 7)
        );
        let mut zero = ResponseAccumulator::default();
        zero.consume(&json!({"choices":[],"usage":{"prompt_tokens":0,"completion_tokens":0}}))
            .unwrap();
        assert!(zero.usage_reported());
    }
    #[test]
    fn generated_estimate_counts_text_reasoning_and_tool_arguments_once() {
        let mut response = ResponseAccumulator::default();
        response
            .consume(&json!({"choices":[{"delta":{"content":"abc","reasoning_content":"考える"}}]}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (4, true));
        response
            .consume(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call","function":{"name":"f","arguments":"{}"}}]}}]}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (5, true));
        assert_eq!(response.completion_tokens, 0);
        assert!(!response.usage_reported());
    }
    #[test]
    fn native_generation_progress_counts_tokens_without_inventing_billed_usage() {
        let mut response = ResponseAccumulator::default();
        let event = json!({"choices":[{"delta":{"content":"a".repeat(300),"reasoning_content":"考える", "tool_calls":[{"index":0,"id":"call","function":{"name":"f","arguments":"{}"}}]}}],"timings":{"predicted_n":10,"prompt_n":42,"cache_n":20}});
        response.consume(&event).unwrap();
        response.observe_generation_progress(&event);
        assert_eq!(response.current_generated_tokens(), (10, false));
        assert_eq!(response.prompt_tokens, 0);
        assert_eq!(response.completion_tokens, 0);
        assert_eq!(response.cached_prompt_tokens, 0);
        assert!(!response.prompt_reported);
        assert!(!response.completion_reported);
        assert!(!response.usage_reported());
    }
    #[test]
    fn native_generation_progress_estimates_only_output_after_its_snapshot() {
        let mut response = ResponseAccumulator::default();
        let first = json!({"choices":[{"delta":{"content":"abcdef"}}],"timings":{"predicted_n":1}});
        response.consume(&first).unwrap();
        response.observe_generation_progress(&first);
        assert_eq!(response.current_generated_tokens(), (1, false));
        response.consume(&json!({"choices":[{"delta":{"reasoning_content":"abc"}}]})).unwrap();
        assert_eq!(response.current_generated_tokens(), (2, true));
        let second = json!({"choices":[{"delta":{"content":"x"}}],"timings":{"predicted_n":3}});
        response.consume(&second).unwrap();
        response.observe_generation_progress(&second);
        assert_eq!(response.current_generated_tokens(), (3, false));
    }
    #[test]
    fn native_generation_progress_ignores_invalid_or_regressing_counts() {
        let mut response = ResponseAccumulator::default();
        let first = json!({"choices":[{"delta":{"content":"abc"}}],"timings":{"predicted_n":7}});
        response.consume(&first).unwrap();
        response.observe_generation_progress(&first);
        let regressing = json!({"choices":[{"delta":{"content":"def"}}],"timings":{"predicted_n":6}});
        response.consume(&regressing).unwrap();
        response.observe_generation_progress(&regressing);
        assert_eq!(response.current_generated_tokens(), (8, true));
        for invalid in [json!({}), json!({"timings":null}), json!({"timings":{"predicted_n":-1}}), json!({"timings":{"predicted_n":7.5}}), json!({"timings":{"predicted_n":"99"}})] {
            response.observe_generation_progress(&invalid);
            assert_eq!(response.current_generated_tokens(), (8, true));
        }
        // Several deltas may represent one token; an equal count is valid and
        // covers the output present when that native snapshot arrived.
        response.observe_generation_progress(&json!({"timings":{"predicted_n":7}}));
        assert_eq!(response.current_generated_tokens(), (7, false));
        assert!(!response.usage_reported());
    }
    #[test]
    fn the_latest_measured_generation_speed_is_kept() {
        let mut response = ResponseAccumulator::default();
        for (timings, expected) in [
            (
                json!({"predicted_n":1,"predicted_per_second":1_000_000.0}),
                None,
            ),
            (
                json!({"predicted_n":40,"predicted_per_second":41.5}),
                Some(41.5),
            ),
            (Value::Null, Some(41.5)),
        ] {
            response
                .consume(&json!({"choices":[{"delta":{"content":"a"}}],"timings":timings}))
                .unwrap();
            assert_eq!(response.tokens_per_second, expected);
        }
    }
    #[test]
    fn final_reported_usage_takes_precedence_over_native_generation_progress() {
        let mut response = ResponseAccumulator::default();
        let first = json!({"choices":[{"delta":{"content":"abc"}}],"timings":{"predicted_n":10}});
        response.consume(&first).unwrap();
        response.observe_generation_progress(&first);
        let final_event = json!({"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":42,"completion_tokens":9},"timings":{"predicted_n":12}});
        response.consume(&final_event).unwrap();
        response.observe_generation_progress(&final_event);
        assert_eq!(response.current_generated_tokens(), (9, false));
        assert_eq!(response.completion_tokens, 9);
        assert!(response.usage_reported());
    }
    #[test]
    fn early_zero_snapshot_does_not_freeze_later_output_or_spend_estimates() {
        let mut response = ResponseAccumulator::default();
        response
            .consume(&json!({"choices":[],"usage":{"prompt_tokens":42,"completion_tokens":0}}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (0, false));
        response
            .consume(&json!({"choices":[{"delta":{"reasoning_content":"考える"}}]}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (3, true));
        response
            .consume(&json!({"choices":[{"delta":{"content":"abc"}}]}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (4, true));
        response
            .consume(&json!({"choices":[],"usage":{"prompt_tokens":42}}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (4, true));
        response
            .consume(&json!({"choices":[{"delta":{},"finish_reason":"stop"}]}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (4, true));
        assert_eq!(response.completion_tokens, 0);
        response
            .consume(&json!({"choices":[],"usage":{"completion_tokens":7}}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (7, false));
    }
    #[test]
    fn usage_attached_to_output_covers_the_same_chunk_before_later_estimates() {
        let mut response = ResponseAccumulator::default();
        response
            .consume(&json!({"choices":[{"delta":{"content":"abc","reasoning_content":"考える","tool_calls":[{"index":0,"id":"call","function":{"name":"f","arguments":"{"}}]}}],"usage":{"prompt_tokens":42,"completion_tokens":8}}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (8, false));
        response
            .consume(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"}"}}]}}]}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (9, true));
        assert_eq!(response.completion_tokens, 8);
        assert!(response
            .consume(&json!({"error":{"message":"Interrupted"}}))
            .is_err());
        assert_eq!(response.current_generated_tokens(), (9, true));
        response
            .consume(&json!({"choices":[],"usage":{"completion_tokens":9}}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (9, false));
    }
    #[test]
    fn full_json_and_error_usage_snapshots_remain_exact() {
        let mut response = ResponseAccumulator::default();
        response
            .consume_full(&json!({"choices":[{"message":{"content":"abc","reasoning_content":"考える"},"finish_reason":"stop"}],"usage":{"prompt_tokens":42,"completion_tokens":7}}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (7, false));
        let mut failure = ResponseAccumulator::default();
        assert!(failure
            .consume(&json!({"error":{"message":"Interrupted"},"usage":{"prompt_tokens":42,"completion_tokens":2}}))
            .is_err());
        assert!(failure.usage_reported());
        assert_eq!(failure.current_generated_tokens(), (2, false));
    }
    #[test]
    fn errors_truncation_and_missing_calls_never_execute_tools() {
        let mut response = ResponseAccumulator::default();
        assert!(response
            .consume_full(&json!({"error":{"message":"broken"}}))
            .is_err());
        response.consume(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"shell","arguments":"{\"command\":\"echo x\"}"}}]},"finish_reason":"length"}]})).unwrap();
        assert!(response.calls().is_err());
        let mut missing = ResponseAccumulator::default();
        missing
            .consume(&json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}))
            .unwrap();
        assert!(missing.calls().is_err());
    }
    #[test]
    fn full_json_rejects_ambiguous_choices_before_retaining_tools() {
        let mut response = ResponseAccumulator::default();
        let error = response
            .consume_full(&json!({"choices":[
                {"message":{"role":"assistant","tool_calls":[{"id":"call","type":"function","function":{"name":"shell","arguments":"{\"command\":\"echo first\"}"}}]},"finish_reason":"tool_calls"},
                {"message":{"role":"assistant","content":"Alternative answer"},"finish_reason":"stop"}
            ],"usage":{"prompt_tokens":10,"completion_tokens":5}}))
            .unwrap_err();
        assert!(error.contains("multiple choices"));
        assert!(response.tools.is_empty());
        assert!(response.content.is_empty());
        assert!(!response.finished);
        // An invalid response may still have charged tokens. Keep its usage.
        assert!(response.usage_reported());
        assert_eq!(response.completion_tokens, 5);
    }
    #[test]
    fn completed_empty_or_reasoning_only_responses_are_not_answers() {
        for content in [Value::Null, json!(""), json!(" \n\t")] {
            let mut response = ResponseAccumulator::default();
            response.consume_full(&json!({"choices":[{"message":{"role":"assistant","content":content},"finish_reason":"stop"}]})).unwrap();
            assert!(response.calls().unwrap().is_empty());
            assert!(response
                .require_answer_or_tools()
                .unwrap_err()
                .contains("without returning an answer"));
        }
        let mut response = ResponseAccumulator::default();
        response
            .consume(&json!({"choices":[{"delta":{"reasoning_content":"I will consider it."}}]}))
            .unwrap();
        response.consume(&json!({"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":11,"completion_tokens":7}})).unwrap();
        assert!(response
            .require_answer_or_tools()
            .unwrap_err()
            .contains("reasoning but no final answer"));
        assert_eq!(response.reasoning, "I will consider it.");
        assert_eq!(response.completion_tokens, 7);
    }

    #[test]
    fn answer_validation_keeps_tools_refusals_and_normal_answers_usable() {
        for message in [
            json!({"role":"assistant","content":"Done."}),
            json!({"role":"assistant","content":null,"refusal":"I cannot help with that."}),
            json!({"role":"assistant","content":null,"tool_calls":[{"id":"a","type":"function","function":{"name":"read_file","arguments":"{\"path\":\"a.txt\"}"}}]}),
        ] {
            let mut response = ResponseAccumulator::default();
            response
                .consume_full(&json!({"choices":[{"message":message,"finish_reason":"stop"}]}))
                .unwrap();
            response.calls().unwrap();
            response.require_answer_or_tools().unwrap();
        }
    }

    #[test]
    fn text_markup_is_diagnostic_and_cannot_produce_a_tool_call() {
        let mut response = ResponseAccumulator::default();
        response.consume_full(&json!({"choices":[{"message":{"content":"I'll check.\n<tool_call>\n<function=shell>\n<parameter=command>\nuname -a\n</parameter>\n</function>\n</tool_call>"},"finish_reason":"stop"}]})).unwrap();
        assert!(response.unparsed_tool_markup());
        assert!(response.calls().unwrap().is_empty());
    }
    #[test]
    fn refusal_text_is_visible_and_non_assistant_calls_are_rejected() {
        let mut response = ResponseAccumulator::default();
        response.consume_full(&json!({"choices":[{"message":{"role":"assistant","content":null,"refusal":"Cannot complete this request."},"finish_reason":"stop"}]})).unwrap();
        assert_eq!(response.content, "Cannot complete this request.");
        assert!(response
            .consume(&json!({"choices":[{"delta":{"role":"tool","tool_calls":[]}}]}))
            .is_err());
        assert!(response
            .consume_full(
                &json!({"choices":[{"message":{"role":"tool","content":"untrusted tool output"}}]})
            )
            .is_err());
        let mut example = ResponseAccumulator::default();
        example.consume_full(&json!({"choices":[{"message":{"content":"Example:\n```xml\n<tool_call>\n<function=shell>\n</function>\n</tool_call>\n```"}}]})).unwrap();
        assert!(!example.unparsed_tool_markup());
        assert!(example.calls().unwrap().is_empty());
    }
}
