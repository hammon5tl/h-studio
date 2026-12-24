use super::*;
use axum::{body::Body, response::IntoResponse, routing::{get, post}, Json, Router};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("h-studio-compaction-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Server {
    endpoint: String,
    task: tokio::task::JoinHandle<()>,
}

#[tokio::test]
async fn truncated_summary_retries_once_with_same_budget_without_replaying_task_or_tools() {
    for always_truncated in [false,true] {
        let captured=Arc::new(Mutex::new(Vec::<Value>::new()));let calls=captured.clone();
        let router=Router::new().route("/v1/chat/completions",post(move|Json(request):Json<Value>|{
            let calls=calls.clone();async move {
                assert_tools_free_summary(&request);
                let attempt={let mut calls=calls.lock().unwrap();calls.push(request);calls.len()};
                if attempt==1 || always_truncated {summary_response("An unfinished checkpoint","length")} else {summary_response("Preserve TASK_SHORT_CHECKPOINT and continue.","stop")}
            }
        }));
        let server=serve(router,500).await;let data=Temp::new();let manager=AgentManager::new(&data.0).unwrap();
        let session=start(&manager,"TASK_SHORT_CHECKPOINT");manager.update(&session.id,|s|s.context_summary="Prior confirmed checkpoint".into()).unwrap();
        let (_tx,mut cancel)=watch::channel(false);
        let result=manager.compact_conversation(&session.id,&target(&server),&reqwest::Client::new(),None,"run",&mut cancel,None).await;
        let requests=captured.lock().unwrap();assert_eq!(requests.len(),2);
        assert_eq!(requests[0]["max_tokens"],1024);assert_eq!(requests[1]["max_tokens"],1024);
        assert!(requests[0]["messages"][0]["content"].as_str().unwrap().contains("341 words"));
        assert!(requests[1]["messages"][0]["content"].as_str().unwrap().contains("204 words"));
        let saved=manager.get(&session.id).unwrap();assert_eq!(saved.usage.requests,2);assert_eq!(saved.usage.reported_requests,2);
        assert_eq!(saved.messages[0].content,"TASK_SHORT_CHECKPOINT");
        if always_truncated {
            assert!(result.unwrap_err().contains("after a shorter retry"));assert_eq!(saved.context_summary,"Prior confirmed checkpoint");assert_eq!(saved.context_start,0);assert_eq!(saved.messages.last().unwrap().compaction_status.as_deref(),Some("failed"));
        } else {assert!(result.is_ok());assert!(saved.context_summary.contains("TASK_SHORT_CHECKPOINT"));assert_eq!(saved.messages.last().unwrap().compaction_status.as_deref(),Some("completed"));}
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn serve(router: Router, initial_count: u64) -> Server {
    serve_with_continuation_count(router, initial_count, 1800).await
}
async fn serve_with_continuation_count(
    router: Router,
    initial_count: u64,
    continuation_count: u64,
) -> Server {
    let router = router.route(
        "/v1/chat/completions/input_tokens",
        post(move |Json(request): Json<Value>| async move {
            let count = if is_summary(&request) {
                500
            } else if is_continuation(&request) {
                continuation_count
            } else {
                initial_count
            };
            Json(json!({"input_tokens":count}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    Server {
        endpoint,
        task: tokio::spawn(async move { axum::serve(listener, router).await.unwrap() }),
    }
}

#[tokio::test]
async fn checkpoint_that_cannot_leave_room_to_continue_is_never_committed() {
    let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
    let requests = captured.clone();
    let router = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(request): Json<Value>| {
            let requests = requests.clone();
            async move {
                requests.lock().unwrap().push(request.clone());
                if is_summary(&request) {
                    summary_response("Continue TASK_REJECT_CHECKPOINT.", "stop")
                } else {
                    assert!(!is_continuation(&request));
                    sse(vec![
                        json!({"choices":[{"delta":{"reasoning_content":long_reasoning()}}],"timings":{"predicted_n":6_870}}),
                    ])
                }
            }
        }),
    );
    let server = serve_with_continuation_count(router, 1322, 7000).await;
    let data = Temp::new();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let session = start(&manager, "TASK_REJECT_CHECKPOINT");
    manager
        .update(&session.id, |session| {
            session.context_summary = "Prior confirmed checkpoint".into();
        })
        .unwrap();
    let (_tx, rx) = watch::channel(false);
    let error = manager
        .run(None, &session.id, "run", target(&server), rx)
        .await
        .unwrap_err();
    assert!(
        error.contains("Automatic compaction did not free enough context"),
        "{error}"
    );
    let saved = manager.get(&session.id).unwrap();
    assert_eq!(saved.context_summary, "Prior confirmed checkpoint");
    assert_eq!(saved.context_start, 0);
    assert_eq!(saved.messages[0].content, "TASK_REJECT_CHECKPOINT");
    assert_eq!(saved.messages[1].reasoning, long_reasoning());
    assert_eq!(
        saved.messages.last().unwrap().compaction_status.as_deref(),
        Some("failed")
    );
    let requests = captured.lock().unwrap();
    assert_eq!(
        requests.len(),
        2,
        "candidate rejection must not dispatch a continuation"
    );
    assert_tools_free_summary(&requests[1]);
}

#[tokio::test]
async fn remote_hstudio_compaction_checks_advertised_tokenizer_before_committing() {
    for verified in [true, false] {
        let router = Router::new().route(
            "/v1/chat/completions",
            post(|Json(request): Json<Value>| async move {
                assert!(is_summary(&request));
                summary_response("Continue TASK_REMOTE_CHECKPOINT.", "stop")
            }),
        );
        // The candidate looks small by bytes but is too large according to the
        // selected model's exact tokenizer. Only advertised hStudio features
        // may trigger this provider-specific request.
        let server = serve_with_continuation_count(router, 1322, 7000).await;
        let data = Temp::new();
        let manager = AgentManager::new(&data.0).unwrap();
        let session = start(&manager, "TASK_REMOTE_CHECKPOINT");
        manager
            .update(&session.id, |session| {
                session.context_summary = "Prior confirmed checkpoint".into();
            })
            .unwrap();
        let mut model = target(&server);
        model.endpoint = format!("{}/v1", server.endpoint);
        model.external_model_id = Some(Uuid::new_v4().to_string());
        if !verified {
            model.provider = Some(crate::model_api::ProviderIdentity {
                id: "openai-compatible".into(),
                protocol_version: 0,
                features: vec!["input-tokens".into()],
            });
        }
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let (_tx, mut cancel) = watch::channel(false);
        let result = manager
            .compact_conversation(&session.id, &model, &client, None, "run", &mut cancel, None)
            .await;
        let saved = manager.get(&session.id).unwrap();
        if verified {
            let error = result.unwrap_err();
            assert!(
                error.contains("Automatic compaction did not free enough context"),
                "{error}"
            );
            assert_eq!(saved.context_summary, "Prior confirmed checkpoint");
            assert_eq!(saved.context_start, 0);
            assert_eq!(
                saved.messages.last().unwrap().compaction_status.as_deref(),
                Some("failed")
            );
        } else {
            assert!(
                result.is_ok(),
                "An unverified provider must use the ordinary estimate"
            );
            assert!(saved.context_summary.contains("h-studio-checkpoint-v1"));
            assert_eq!(
                saved.messages.last().unwrap().compaction_status.as_deref(),
                Some("completed")
            );
            assert!(saved.usage.current_context_estimated);
        }
    }
}

#[tokio::test]
async fn remote_hstudio_compaction_sizes_preserved_tasks_with_exact_tokens() {
    let task = "x".repeat(24_000);
    let router = Router::new().route(
        "/v1/chat/completions",
        post(|Json(request): Json<Value>| async move {
            assert!(is_summary(&request));
            let payload: Value =
                serde_json::from_str(request["messages"][1]["content"].as_str().unwrap()).unwrap();
            assert_eq!(
                payload["latestUserTask"]["content"].as_str().unwrap().len(),
                24_000
            );
            summary_response("Continue the original long task.", "stop")
        }),
    );
    let server = serve(router, 1322).await;
    let data = Temp::new();
    let manager = AgentManager::new(&data.0).unwrap();
    let session = start(&manager, &task);
    let mut model = target(&server);
    model.endpoint = format!("{}/v1", server.endpoint);
    model.external_model_id = Some(Uuid::new_v4().to_string());
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let (_tx, mut cancel) = watch::channel(false);
    let saved = manager
        .compact_conversation(&session.id, &model, &client, None, "run", &mut cancel, None)
        .await
        .unwrap();
    let checkpoint: Value = serde_json::from_str(&saved.context_summary).unwrap();
    assert_eq!(checkpoint["latestUserTask"]["content"], task);
    assert_eq!(saved.usage.current_context_tokens, Some(1800));
    assert!(!saved.usage.current_context_estimated);
}

fn is_summary(request: &Value) -> bool {
    request["messages"][0]["content"]
        .as_str()
        .is_some_and(|content| content.starts_with(compaction::SUMMARY_SYSTEM_PROMPT))
}
fn is_continuation(request: &Value) -> bool {
    request["messages"].as_array().is_some_and(|messages| {
        messages.iter().any(|message| {
            message["content"]
                .as_str()
                .is_some_and(|content| content.contains("h-studio-checkpoint-v1"))
        })
    })
}
fn json_response(content: &str, finish: &str) -> axum::response::Response {
    Json(json!({
        "choices":[{"message":{"role":"assistant","content":content},"finish_reason":finish}],
        "usage":{"prompt_tokens":500,"completion_tokens":50}
    }))
    .into_response()
}
fn summary_response(objective: &str, finish: &str) -> axum::response::Response {
    json_response(
        &format!("## Objective and requirements\n{objective}\n\n## Decisions and progress\nOnly recorded results are confirmed.\n\n## Tool and execution state\nUnfinished tool calls were not executed.\n\n## Next actions\nContinue the original task from confirmed state."),
        finish,
    )
}
fn sse(events: Vec<Value>) -> axum::response::Response {
    let body = events
        .into_iter()
        .map(|event| format!("data: {event}\n\n"))
        .chain(std::iter::once("data: [DONE]\n\n".to_owned()))
        .collect::<String>();
    ([("content-type", "text/event-stream")], body).into_response()
}
fn long_reasoning() -> String {
    "Review constraints. ".repeat(900)
}
fn start(manager: &AgentManager, task: &str) -> AgentSession {
    let session = manager.create(String::new(), "test".into()).unwrap();
    manager
        .update(&session.id, |session| {
            session.messages.push(AgentMessage::start_turn(task.into()));
            session.status = "running".into();
        })
        .unwrap()
}
fn target(server: &Server) -> AgentTarget {
    AgentTarget::internal(server.endpoint.clone(), "test".into(), 8192)
}
fn assert_tools_free_summary(request: &Value) {
    assert!(is_summary(request));
    for field in ["tools", "tool_choice", "parallel_tool_calls"] {
        assert!(
            request.get(field).is_none(),
            "unexpected summary field {field}"
        );
    }
    assert_eq!(request["chat_template_kwargs"]["enable_thinking"], false);
}

#[tokio::test]
async fn reopened_chat_does_not_replay_incomplete_tool_calls() {
    for completed_checkpoint in [false, true] {
        let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
        let requests = captured.clone();
        let router = Router::new().route(
            "/v1/chat/completions",
            post(move |Json(request): Json<Value>| {
                let requests = requests.clone();
                async move {
                    let count = {
                        let mut requests = requests.lock().unwrap();
                        requests.push(request);
                        requests.len()
                    };
                    match count {
                        // A provider can also finish a live response with invalid JSON.
                        1 => sse(vec![json!({"choices":[{"delta":{"tool_calls":[{
                            "index":0,"id":"fresh-malformed","function":{"name":"write_file","arguments":"{"}
                        }]},"finish_reason":"tool_calls"}]})]),
                        2 => sse(vec![json!({"choices":[{"delta":{"tool_calls":[{
                            "index":0,"id":"fresh-write","function":{"name":"write_file",
                                "arguments":r#"{"path":"continued.txt","content":"Resumed work"}"#}
                        }]},"finish_reason":"tool_calls"}]})]),
                        _ => json_response("Continued successfully.", "stop"),
                    }
                }
            }),
        );
        let server = serve(router, 1400).await;
        let data = Temp::new();
        let project = Temp::new();
        let manager = AgentManager::new(&data.0).unwrap();
        let session = start(&manager, "Complete the original task.");
        let interrupted = "Not executed: generation paused for automatic compaction; a new structured call is required.";
        manager.update(&session.id, |session| {
            session.project_directory = project.0.to_string_lossy().into_owned();
            session.config.permission_mode = AgentPermissionMode::FullAccess;
            if completed_checkpoint {
                session.context_summary = json!({
                    "format": "h-studio-checkpoint-v1",
                    "summary": "Continue the original task."
                }).to_string();
                session.context_start = session.messages.len();
                let mut marker = AgentMessage::text("compaction", String::new());
                marker.compaction_status = Some("completed".into());
                session.messages.push(marker);
            }
            let mut assistant = AgentMessage::text("assistant", "I checked the existing files.".into());
            assistant.tool_calls = vec![
                ToolCall { id: "old-read".into(), name: "read_file".into(), arguments: r#"{"path":"existing.txt"}"#.into(), presentation: None },
                ToolCall { id: "old-partial".into(), name: "write_file".into(), arguments: "{".into(), presentation: None },
                ToolCall { id: "old-unconfirmed".into(), name: "write_file".into(), arguments: r#"{"path":"must-not-exist.txt","content":"Unconfirmed"}"#.into(), presentation: None },
            ];
            let mut read_result = AgentMessage::text("tool", "CONFIRMED_FILE_CONTENT".into());
            read_result.tool_call_id = Some("old-read".into());
            let mut interrupted_result = AgentMessage::text("tool", json!({"error":interrupted}).to_string());
            interrupted_result.tool_call_id = Some("old-partial".into());
            let mut unconfirmed_result = AgentMessage::text("tool", json!({"error":interrupted}).to_string());
            unconfirmed_result.tool_call_id = Some("old-unconfirmed".into());
            session.messages.extend([assistant, read_result, interrupted_result, unconfirmed_result]);
            session.messages.push(AgentMessage::start_turn("Continue from the saved work.".into()));
        }).unwrap();
        drop(manager);

        let manager = Arc::new(AgentManager::new(&data.0).unwrap());
        let (_tx, rx) = watch::channel(false);
        manager.run(None, &session.id, "run", target(&server), rx).await.unwrap();

        let requests = captured.lock().unwrap();
        assert_eq!(requests.len(), 3);
        for (index, request) in requests.iter().enumerate() {
            assert_eq!(is_continuation(request), completed_checkpoint);
            let messages = request["messages"].as_array().unwrap();
            let calls: Vec<_> = messages.iter().filter_map(|message| message["tool_calls"].as_array()).flatten().collect();
            let results: Vec<_> = messages.iter().filter(|message| message["role"] == "tool").collect();
            let expected = if index == 2 { vec!["old-read", "fresh-write"] } else { vec!["old-read"] };
            assert_eq!(calls.iter().map(|call| call["id"].as_str().unwrap()).collect::<Vec<_>>(), expected);
            assert_eq!(results.iter().map(|result| result["tool_call_id"].as_str().unwrap()).collect::<Vec<_>>(), expected);
            assert_eq!(results[0]["content"], "CONFIRMED_FILE_CONTENT");
            assert!(messages.iter().any(|message| message["content"].as_str().is_some_and(|content| content.starts_with("I checked the existing files."))));
        }
        assert!(requests[1]["messages"].as_array().unwrap().iter().any(|message|
            message["content"].as_str().is_some_and(|content| content.starts_with("A tool call was incomplete or invalid."))));
        let saved = manager.get(&session.id).unwrap();
        assert!(saved.messages.iter().any(|message| message.tool_calls.iter().any(|call| call.id == "old-partial" && call.arguments == "{")));
        assert!(saved.messages.iter().any(|message| message.tool_call_id.as_deref() == Some("old-partial") && message.content.contains(interrupted)));
        assert!(saved.messages.iter().any(|message| message.tool_call_id.as_deref() == Some("fresh-malformed") && message.content.contains("Tool arguments must be a valid JSON object")));
        assert_eq!(saved.messages.last().unwrap().content, "Continued successfully.");
        assert_eq!(std::fs::read_to_string(project.0.join("continued.txt")).unwrap(), "Resumed work");
        assert!(!project.0.join("must-not-exist.txt").exists());
    }
}

#[tokio::test]
async fn midstream_compaction_resumes_same_task_without_executing_partial_tool_calls() {
    let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
    let requests = captured.clone();
    let router = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(request): Json<Value>| {
            let requests = requests.clone();
            async move {
                requests.lock().unwrap().push(request.clone());
                if is_summary(&request) {
                    summary_response("Preserve TASK_CONTINUE. Inspect unfinished operations, then finish.", "stop")
                } else if is_continuation(&request) {
                    json_response("Done", "stop")
                } else {
                    sse(vec![
                        json!({"choices":[{"delta":{"reasoning_content":long_reasoning(),"tool_calls":[{"index":0,"id":"never-write","function":{"name":"write_file","arguments":"{\"path\":\"must-not-exist.txt\",\"content\":\"unfinished"}}]}}],"timings":{"predicted_n":6_870}}),
                        json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\",\"expectedContent\":\"\"}"}}]},"finish_reason":"tool_calls"}]}),
                    ])
                }
            }
        }),
    );
    let server = serve(router, 1322).await;
    let data = Temp::new();
    let project = Temp::new();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let session = start(
        &manager,
        "TASK_CONTINUE: finish the original task without another message",
    );
    manager
        .update(&session.id, |session| {
            session.project_directory = project.0.to_string_lossy().into_owned();
            session.config.permission_mode = AgentPermissionMode::FullAccess;
        })
        .unwrap();
    let (_tx, rx) = watch::channel(false);
    manager
        .run(None, &session.id, "run", target(&server), rx)
        .await
        .unwrap();

    let saved = manager.get(&session.id).unwrap();
    assert_eq!(
        saved
            .messages
            .iter()
            .filter(|message| message.role == "user")
            .count(),
        1
    );
    assert_eq!(saved.messages[0].content, session.messages[0].content);
    assert_eq!(saved.messages[1].reasoning, long_reasoning());
    assert_eq!(saved.messages[1].tool_calls[0].id, "never-write");
    assert!(saved.messages.iter().any(|message| message.role == "tool"
        && message
            .content
            .contains("Not executed: generation paused for automatic compaction")));
    assert!(!project.0.join("must-not-exist.txt").exists());
    assert_eq!(saved.messages.last().unwrap().content, "Done");
    assert!(saved.context_summary.contains("TASK_CONTINUE"));
    assert!(saved
        .messages
        .iter()
        .any(|message| message.compaction_status.as_deref() == Some("completed")));
    let marker = saved.messages.iter().find(|message| message.role == "compaction").unwrap();
    assert_eq!(serde_json::to_value(marker).unwrap()["compactionTrigger"]["reason"], "output_threshold");
    assert_eq!(marker.compaction_trigger.as_ref().unwrap().threshold_tokens, 8_192);
    let requests = captured.lock().unwrap();
    assert_eq!(
        requests.len(),
        3,
        "generation, summary, automatic continuation"
    );
    assert_tools_free_summary(&requests[1]);
    let payload: Value =
        serde_json::from_str(requests[1]["messages"][1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(payload["toolState"][0]["state"], "not_executed");
    assert!(payload["toolState"][0].get("input").is_none());
    assert!(is_continuation(&requests[2]));
    for message in requests[2]["messages"].as_array().unwrap() {
        assert_ne!(message["role"], "tool");
        assert!(message.get("tool_calls").is_none());
    }
}

#[tokio::test]
async fn oversized_input_is_summarized_before_the_task_continues() {
    let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
    let requests = captured.clone();
    let router = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(request): Json<Value>| {
            let requests = requests.clone();
            async move {
                requests.lock().unwrap().push(request.clone());
                if is_summary(&request) {
                    summary_response(
                        "The old work is complete; continue TASK_AFTER_HISTORY.",
                        "stop",
                    )
                } else {
                    assert!(is_continuation(&request));
                    json_response("Completed the current task", "stop")
                }
            }
        }),
    );
    let server = serve(router, 9000).await;
    let data = Temp::new();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let session = start(&manager, "older task");
    let old_content = "confirmed old result ".repeat(700);
    manager
        .update(&session.id, |session| {
            session
                .messages
                .push(AgentMessage::text("assistant", old_content.clone()));
            session
                .messages
                .push(AgentMessage::start_turn("TASK_AFTER_HISTORY".into()));
        })
        .unwrap();
    let (_tx, rx) = watch::channel(false);
    manager
        .run(None, &session.id, "run", target(&server), rx)
        .await
        .unwrap();
    let saved = manager.get(&session.id).unwrap();
    assert_eq!(saved.messages[1].content, old_content);
    assert_eq!(saved.messages[2].content, "TASK_AFTER_HISTORY");
    assert_eq!(
        saved
            .messages
            .iter()
            .filter(|message| message.role == "user")
            .count(),
        2
    );
    assert_eq!(
        saved.messages.last().unwrap().content,
        "Completed the current task"
    );
    let marker = saved.messages.iter().find(|message| message.role == "compaction").unwrap();
    assert_eq!(serde_json::to_value(marker).unwrap()["compactionTrigger"]["reason"], "input_threshold");
    let requests = captured.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_tools_free_summary(&requests[0]);
    assert!(is_continuation(&requests[1]));
}

#[tokio::test]
async fn a_restored_turn_reaches_the_model_after_compaction_ran_without_it() {
    let router = Router::new().route(
        "/v1/chat/completions",
        post(|Json(request): Json<Value>| async move {
            if is_summary(&request) {
                summary_response("Continue EDITED_TASK.", "stop")
            } else {
                axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        }),
    );
    let server = serve(router, 9000).await;
    let data = Temp::new();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let id = start(&manager, "FIRST_TASK").id;
    let replaced = AgentMessage::start_turn("OLD_TASK".into());
    let replaced_id = replaced.id.clone();
    manager
        .update(&id, |session| {
            session.messages.push(AgentMessage::text("assistant", "FIRST_ANSWER".into()));
            session.messages.push(replaced);
            session.messages.push(AgentMessage::text("assistant", "OLD_ANSWER".into()));
            session.status = "idle".into();
        })
        .unwrap();
    manager
        .send_with_attachments(None, id.clone(), "EDITED_TASK".into(), target(&server), vec![], Some(replaced_id))
        .unwrap();
    let saved = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let session = manager.get(&id).unwrap();
            if session.status != "running" {
                break session;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(saved.status, "error");
    assert!(saved.messages.iter().any(|message| message.compaction_status.as_deref() == Some("completed")));
    let sent = json!(manager.request_messages(&saved)).to_string();
    for text in ["OLD_TASK", "OLD_ANSWER", "FIRST_TASK", "FIRST_ANSWER", "EDITED_TASK"] {
        assert!(sent.contains(text), "{text} is on screen, so the model must get it");
    }
}

#[tokio::test]
async fn http_and_stream_context_overflow_recovery_is_bounded() {
    for stream_error in [false, true] {
        let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
        let requests = captured.clone();
        let router = Router::new().route(
            "/v1/chat/completions",
            post(move |Json(request): Json<Value>| {
                let requests = requests.clone();
                async move {
                    requests.lock().unwrap().push(request.clone());
                    if is_summary(&request) {
                        summary_response("Continue TASK_OVERFLOW with the known state.", "stop")
                    } else if stream_error {
                        sse(vec![json!({"error":{"code":"context_length_exceeded","message":"maximum context length"}})])
                    } else {
                        (axum::http::StatusCode::BAD_REQUEST, Json(json!({"error":{"code":"context_length_exceeded","message":"maximum context length"}}))).into_response()
                    }
                }
            }),
        );
        let server = serve_with_continuation_count(router, 1322, 800).await;
        let data = Temp::new();
        let manager = Arc::new(AgentManager::new(&data.0).unwrap());
        let session = start(&manager, "TASK_OVERFLOW");
        let (_tx, rx) = watch::channel(false);
        let error = manager
            .run(None, &session.id, "run", target(&server), rx)
            .await
            .unwrap_err();
        assert!(error.contains("same step exhausted its context again"), "{error}");
        let saved = manager.get(&session.id).unwrap();
        assert_eq!(saved.messages[0].content, "TASK_OVERFLOW");
        assert!(saved.context_summary.contains("TASK_OVERFLOW"));
        let marker = saved.messages.iter().find(|message| message.role == "compaction").unwrap();
        assert_eq!(serde_json::to_value(marker).unwrap()["compactionTrigger"]["reason"], "provider_overflow");
        let requests = captured.lock().unwrap();
        assert_eq!(
            requests.len(),
            3,
            "one recovery, then return the repeated overflow"
        );
        assert_tools_free_summary(&requests[1]);
        assert!(is_continuation(&requests[2]));
    }
}

#[tokio::test]
async fn failed_truncated_and_cancelled_summaries_keep_prior_checkpoint_and_raw_transcript() {
    for failure in ["http", "length", "cancel", "event"] {
        let router = Router::new().route(
            "/v1/chat/completions",
            post(move |Json(request): Json<Value>| async move {
                if !is_summary(&request) {
                    return sse(vec![
                        json!({"choices":[{"delta":{"reasoning_content":long_reasoning()}}],"timings":{"predicted_n":6_870}}),
                    ]);
                }
                match failure {
                    "http" => (
                        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                        "summary failed",
                    )
                        .into_response(),
                    "length" => summary_response("An incomplete summary", "length"),
                    "event" => sse(vec![json!({"choices":[{"delta":{"content":"x".repeat(8_000_001)},"finish_reason":"stop"}]})]),
                    _ => {
                        let chunk = format!(
                            "data: {}\n\n",
                            json!({"choices":[{"delta":{"content":"An unfinished checkpoint"}}],"usage":{"prompt_tokens":500,"completion_tokens":3}})
                        );
                        let stream =
                            futures_util::stream::once(
                                async move { Ok::<_, std::io::Error>(chunk) },
                            )
                            .chain(futures_util::stream::pending());
                        axum::response::Response::builder()
                            .header("content-type", "text/event-stream")
                            .body(Body::from_stream(stream))
                            .unwrap()
                    }
                }
            }),
        );
        let server = serve(router, 1322).await;
        let data = Temp::new();
        let manager = Arc::new(AgentManager::new(&data.0).unwrap());
        let session = start(&manager, "TASK_KEEP_CHECKPOINT");
        manager
            .update(&session.id, |session| {
                session.context_summary = "Prior confirmed checkpoint".into()
            })
            .unwrap();
        let (tx, rx) = watch::channel(false);
        let worker = manager.clone();
        let id = session.id.clone();
        let model = target(&server);
        let run = tokio::spawn(async move { worker.run(None, &id, "run", model, rx).await });
        if failure == "cancel" {
            tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    let saved = manager.get(&session.id).unwrap();
                    if saved.messages.iter().any(|message| {
                        message.role == "compaction"
                            && message.content == "An unfinished checkpoint"
                    }) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
            tx.send(true).unwrap();
        }
        let error = run.await.unwrap().unwrap_err();
        if failure == "cancel" {
            assert_eq!(error, "Cancelled");
        } else if failure == "event" {
            assert!(error.contains("Provider stream") && error.contains("8 MB") && error.contains("limit"), "{error}");
        }
        let saved = manager.get(&session.id).unwrap();
        if failure == "cancel" {
            assert_eq!(saved.usage.requests, 2);
            assert_eq!(saved.usage.prompt_tokens, 500);
            assert_eq!(saved.usage.completion_tokens, 3);
            assert!(!saved.usage.last_request_completed);
            assert!(!saved.usage.last_usage_reported);
        }
        assert_eq!(saved.context_summary, "Prior confirmed checkpoint");
        assert_eq!(saved.context_start, 0);
        assert_eq!(saved.messages[0].content, "TASK_KEEP_CHECKPOINT");
        assert_eq!(saved.messages[1].reasoning, long_reasoning());
        let marker = saved
            .messages
            .iter()
            .find(|message| message.role == "compaction")
            .unwrap();
        assert_eq!(
            marker.compaction_status.as_deref(),
            Some(if failure == "cancel" {
                "cancelled"
            } else {
                "failed"
            })
        );
    }
}

#[tokio::test]
async fn cold_auto_allocation_does_not_apply_a_provisional_output_cap() {
    for external in [false, true] {
        let loaded = Arc::new(AtomicBool::new(false));
        let live = loaded.clone();
        let activated = loaded.clone();
        let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
        let requests = captured.clone();
        let reasoning = "Consider the remaining details. ".repeat(600);
        let generated = reasoning.clone();
        let router = Router::new()
            .route("/v1/models", get(move || {
                let live = live.clone();
                async move {
                    let loaded = live.load(Ordering::SeqCst);
                    Json(json!({"data":[{"id":"test","name":"Cold Auto model","h_studio":{
                        "schema_version":1,"runtime":{"state":if loaded {"loaded"} else {"unloaded"}},
                        "model":{"contextTokens":if loaded {105_728} else {0}}
                    }}]}))
                }
            }))
            .route("/v1/chat/completions", post(move |Json(request): Json<Value>| {
                let requests = requests.clone();
                let activated = activated.clone();
                let generated = generated.clone();
                async move {
                    assert!(!is_summary(&request));
                    assert!(request.get("max_tokens").is_none(), "cold Auto must use the runtime's allocation");
                    requests.lock().unwrap().push(request);
                    activated.store(true, Ordering::SeqCst);
                    sse(vec![
                        json!({"choices":[{"delta":{"reasoning_content":generated}}]}),
                        json!({"choices":[{"delta":{"content":"Completed beyond the old output cap."},"finish_reason":"stop"}],
                            "usage":{"prompt_tokens":6_552,"completion_tokens":5_000,"completion_tokens_details":{"reasoning_tokens":4_999}}}),
                    ])
                }
            }));
        let server = serve(router, 6_552).await;
        let data = Temp::new();
        let manager = Arc::new(AgentManager::new(&data.0).unwrap());
        let session = start(&manager, "TASK_COLD_AUTO");
        let mut model = AgentTarget::internal(server.endpoint.clone(), "test".into(), 0);
        if external {
            model.endpoint = format!("{}/v1", server.endpoint);
            model.external_model_id = Some(Uuid::new_v4().to_string());
        }
        let (_tx, cancel) = watch::channel(false);
        tokio::time::timeout(Duration::from_secs(5), manager.run(None, &session.id, "cold", model, cancel))
            .await.unwrap().unwrap();
        let saved = manager.get(&session.id).unwrap();
        assert_eq!(captured.lock().unwrap().len(), 1);
        assert_eq!(saved.usage.context_limit_tokens, Some(105_728));
        assert_eq!(saved.usage.prompt_tokens, 6_552);
        assert_eq!(saved.usage.completion_tokens, 5_000);
        assert_eq!(saved.messages.last().unwrap().reasoning, reasoning);
        assert_eq!(saved.messages.last().unwrap().content, "Completed beyond the old output cap.");
        assert!(saved.context_summary.is_empty());
        assert!(!saved.messages.iter().any(|message| message.role == "compaction"));
        assert!(saved.messages.iter().any(|message| message.model_load_status.as_deref() == Some("ready")));
    }
}

#[tokio::test]
async fn output_limit_with_spare_context_continues_without_compacting_or_replacing_the_user_task() {
    for external in [false, true] {
        let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
        let requests = captured.clone();
        let router = Router::new().route("/v1/chat/completions", post(move |Json(request): Json<Value>| {
            let requests = requests.clone();
            async move {
                assert!(!is_summary(&request), "an output cap is not evidence of a full context");
                if external {
                    assert_eq!(request["max_tokens"], 8_192, "generic external output policy remains unchanged");
                }
                let attempt = {
                    let mut all = requests.lock().unwrap();
                    all.push(request);
                    all.len()
                };
                if attempt == 1 {
                    sse(vec![json!({"choices":[{"delta":{"reasoning_content":"Partial reasoning remains useful."},"finish_reason":"length"}],
                        "usage":{"prompt_tokens":500,"completion_tokens":256,"completion_tokens_details":{"reasoning_tokens":256}}})])
                } else {
                    assert_eq!(attempt, 2);
                    json_response("Completed after continuing the response.", "stop")
                }
            }
        }));
        let server = serve(router, 500).await;
        let data = Temp::new();
        let manager = Arc::new(AgentManager::new(&data.0).unwrap());
        let session = start(&manager, "TASK_OUTPUT_CONTINUATION");
        let mut model = AgentTarget::internal(server.endpoint.clone(), "test".into(), 105_728);
        if external {
            model.endpoint = format!("{}/v1", server.endpoint);
            model.external_model_id = Some(Uuid::new_v4().to_string());
            model.provider = None;
        }
        let (_tx, cancel) = watch::channel(false);
        manager.run(None, &session.id, "run", model, cancel).await.unwrap();
        let saved = manager.get(&session.id).unwrap();
        assert_eq!(saved.usage.requests, 2);
        assert!(saved.context_summary.is_empty());
        assert_eq!(saved.messages.iter().filter(|message| message.role == "user").count(), 1);
        let partial = saved.messages.iter().find(|message| !message.reasoning.is_empty()).unwrap();
        assert_eq!(partial.reasoning, "Partial reasoning remains useful.");
        assert_eq!(serde_json::to_value(partial).unwrap()["generationFinishReason"], "length");
        assert_eq!(saved.messages.last().unwrap().content, "Completed after continuing the response.");
        assert!(!saved.messages.iter().any(|message| message.role == "compaction"));
        let requests = captured.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[1].to_string().matches("Partial reasoning remains useful.").count(), 1,
            "a Qwen-compatible continuation must carry unfinished reasoning exactly once");
        assert!(requests[1]["messages"].as_array().unwrap().iter().any(|message|
            message["content"].as_str().is_some_and(|content| content.contains("unfinishedReasoning"))));
        assert!(requests[1]["messages"].as_array().unwrap().iter().any(|message|
            message["content"] == "TASK_OUTPUT_CONTINUATION"));
        drop(requests);
        drop(manager);
        let reopened = AgentManager::new(&data.0).unwrap().get(&session.id).unwrap();
        let partial = reopened.messages.iter().find(|message| !message.reasoning.is_empty()).unwrap();
        assert_eq!(serde_json::to_value(partial).unwrap()["generationFinishReason"], "length");
    }
}

#[tokio::test]
async fn repeated_output_caps_stop_after_two_continuations_without_a_summary_loop() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let count = attempts.clone();
    let router = Router::new().route("/v1/chat/completions", post(move |Json(request): Json<Value>| {
        let count = count.clone();
        async move {
            assert!(!is_summary(&request));
            let attempt = count.fetch_add(1, Ordering::SeqCst) + 1;
            assert!(attempt <= 3, "output recovery must be bounded");
            sse(vec![json!({"choices":[{"delta":{"content":format!("Partial response {attempt}.")},"finish_reason":"length"}],
                "usage":{"prompt_tokens":500,"completion_tokens":10}})])
        }
    }));
    let server = serve(router, 500).await;
    let data = Temp::new();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let session = start(&manager, "TASK_BOUNDED_OUTPUT");
    let (_tx, cancel) = watch::channel(false);
    let error = manager.run(None, &session.id, "run", target(&server), cancel).await.unwrap_err();
    assert!(error.contains("after two output-limit continuations"), "{error}");
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
    let saved = manager.get(&session.id).unwrap();
    assert_eq!(saved.usage.requests, 3);
    assert_eq!(saved.messages.iter().filter(|message| message.role == "assistant").count(), 3);
    assert_eq!(saved.messages.last().unwrap().content, "Partial response 3.");
    assert!(saved.context_summary.is_empty());
    assert!(!saved.messages.iter().any(|message| message.role == "compaction"));
}

#[tokio::test]
async fn output_limit_never_executes_or_replays_an_incomplete_tool_call() {
    let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
    let requests = captured.clone();
    let router = Router::new().route("/v1/chat/completions", post(move |Json(request): Json<Value>| {
        let requests = requests.clone();
        async move {
            assert!(!is_summary(&request));
            let attempt = {
                let mut all = requests.lock().unwrap();
                all.push(request.clone());
                all.len()
            };
            if attempt == 1 {
                sse(vec![json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"truncated-write","type":"function","function":{
                    "name":"write_file","arguments":"{\"path\":\"must-not-exist.txt\",\"content\":\"unfinished"
                }}]},"finish_reason":"length"}],"usage":{"prompt_tokens":500,"completion_tokens":20}})])
            } else {
                assert_eq!(attempt, 2);
                assert!(request["messages"].as_array().unwrap().iter().all(|message|
                    message.get("tool_calls").is_none() && message["role"] != "tool"));
                assert!(!request.to_string().contains("must-not-exist.txt"));
                json_response("No incomplete operation was executed.", "stop")
            }
        }
    }));
    let server = serve(router, 500).await;
    let data = Temp::new();
    let project = Temp::new();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let session = start(&manager, "TASK_TRUNCATED_TOOL");
    manager.update(&session.id, |session| {
        session.project_directory = project.0.to_string_lossy().into_owned();
        session.config.permission_mode = AgentPermissionMode::FullAccess;
    }).unwrap();
    let (_tx, cancel) = watch::channel(false);
    manager.run(None, &session.id, "run", target(&server), cancel).await.unwrap();
    assert!(!project.0.join("must-not-exist.txt").exists());
    let saved = manager.get(&session.id).unwrap();
    assert_eq!(captured.lock().unwrap().len(), 2);
    assert!(saved.messages.iter().all(|message| message.tool_calls.is_empty() && message.role != "tool"));
    assert!(saved.messages.iter().any(|message|
        serde_json::to_value(message).unwrap()["generationFinishReason"] == "length"));
    assert_eq!(saved.messages.last().unwrap().content, "No incomplete operation was executed.");
    assert!(saved.context_summary.is_empty());
}

#[tokio::test]
async fn generation_passes_preventive_threshold_and_finishes_its_tool_call() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let seen = attempts.clone();
    let router = Router::new().route("/v1/chat/completions", post(move |Json(request): Json<Value>| {
        let seen = seen.clone();
        async move {
            assert!(!is_summary(&request));
            match seen.fetch_add(1, Ordering::SeqCst) {
                0 => sse(vec![
                    json!({"choices":[{"delta":{"reasoning_content":"I will write the note now."}}],"timings":{"predicted_n":7}}),
                    json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"write-note","function":{"name":"write_file","arguments":"{\"path\":\"note.txt\",\"content\":\"complete"}}]}}],"timings":{"predicted_n":39}}),
                    json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"}"}}]},"finish_reason":"tool_calls"}],
                        "usage":{"prompt_tokens":24_441,"completion_tokens":45}}),
                ]),
                1 => {
                    assert!(request["messages"].as_array().unwrap().iter().any(|message| message["tool_call_id"] == "write-note"));
                    json_response("Note complete.", "stop")
                }
                _ => panic!("unexpected generation after confirmed tool result"),
            }
        }
    }));
    let server = serve(router, 24_441).await;
    let data = Temp::new();
    let project = Temp::new();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let session = start(&manager, "Write the note after crossing the preventive threshold");
    manager.update(&session.id, |session| {
        session.project_directory = project.0.to_string_lossy().into_owned();
        session.config.permission_mode = AgentPermissionMode::FullAccess;
    }).unwrap();
    let (_tx, cancel) = watch::channel(false);
    let target = AgentTarget::internal(server.endpoint.clone(), "test".into(), 32_768);
    manager.run(None, &session.id, "run", target, cancel).await.unwrap();
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(std::fs::read_to_string(project.0.join("note.txt")).unwrap(), "complete");
    let saved = manager.get(&session.id).unwrap();
    assert!(saved.messages.iter().all(|message| message.role != "compaction"));
    assert_eq!(saved.messages.last().unwrap().content, "Note complete.");
}

#[tokio::test]
async fn output_limit_near_the_actual_context_limit_still_compacts() {
    let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
    let requests = captured.clone();
    let router = Router::new().route("/v1/chat/completions", post(move |Json(request): Json<Value>| {
        let requests = requests.clone();
        async move {
            requests.lock().unwrap().push(request.clone());
            if is_summary(&request) {
                summary_response("Continue TASK_REAL_CONTEXT_PRESSURE from the saved reasoning.", "stop")
            } else if is_continuation(&request) {
                json_response("Completed after freeing context.", "stop")
            } else {
                sse(vec![json!({"choices":[{"delta":{"reasoning_content":"The current request has filled its actual context budget.",
                    "tool_calls":[{"index":0,"id":"length-truncated-write","function":{"name":"write_file","arguments":"{\"path\":\"incomplete"}}]},"finish_reason":"length"}],
                    "usage":{"prompt_tokens":1_322,"completion_tokens":6_742,"completion_tokens_details":{"reasoning_tokens":6_742}}})])
            }
        }
    }));
    let server = serve(router, 1_322).await;
    let data = Temp::new();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let session = start(&manager, "TASK_REAL_CONTEXT_PRESSURE");
    let (_tx, cancel) = watch::channel(false);
    manager.run(None, &session.id, "run", target(&server), cancel).await.unwrap();
    let saved = manager.get(&session.id).unwrap();
    assert!(saved.context_summary.contains("TASK_REAL_CONTEXT_PRESSURE"));
    assert_eq!(saved.messages.last().unwrap().content, "Completed after freeing context.");
    assert_eq!(saved.messages.iter().filter(|message| message.role == "compaction").count(), 1);
    let marker = saved.messages.iter().find(|message| message.role == "compaction").unwrap();
    assert_eq!(serde_json::to_value(marker).unwrap()["compactionTrigger"]["reason"], "output_threshold");
    assert_eq!(marker.compaction_trigger.as_ref().unwrap().threshold_tokens, 8_064);
    assert!(saved.messages.iter().any(|message| {
        message.tool_call_id.as_deref() == Some("length-truncated-write")
            && message.content.contains("Not executed: generation paused for automatic compaction")
    }));
    let requests = captured.lock().unwrap();
    assert_eq!(requests.len(), 3);
    assert_tools_free_summary(&requests[1]);
    assert!(is_continuation(&requests[2]));
    assert!(requests[2]["messages"].as_array().unwrap().iter().all(|message|
        message.get("tool_calls").is_none() && message["role"] != "tool"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Requires H_STUDIO_TEST_MODEL=SmolLM2-135M and the bundled native runtime"]
async fn real_cold_auto_generation_exceeds_4096_without_compaction() {
    let model = PathBuf::from(std::env::var_os("H_STUDIO_TEST_MODEL").expect("H_STUDIO_TEST_MODEL is required"))
        .canonicalize().unwrap();
    let resources = std::env::var_os("H_STUDIO_TEST_RESOURCES").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
    let data = Temp::new();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let settings = crate::settings::Settings {
        api_port: port,
        context_size: crate::settings::AUTO_CONTEXT,
        gpu_layers: "auto".into(),
        device: std::env::var("H_STUDIO_TEST_DEVICE").unwrap_or_else(|_| "none".into()),
        max_loaded_models: 1,
        model_profiles: vec![crate::settings::ModelProfile {
            id: "auto".into(), api_alias: "auto".into(),
            model_path: model.to_string_lossy().into_owned(), ..Default::default()
        }],
        ..Default::default()
    };
    crate::settings::save(&data.0.join("settings.json"), &settings).unwrap();
    struct ProviderCleanup(crate::CoreState);
    impl Drop for ProviderCleanup {
        fn drop(&mut self) { let _ = self.0.stop_runner(); }
    }
    let provider = ProviderCleanup(crate::CoreState::new(data.0.clone(), resources).unwrap());
    provider.0.start_runner().unwrap();
    let endpoint = provider.0.endpoint().unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if client.get(format!("{endpoint}/health")).send().await
                .is_ok_and(|response| response.status().is_success()) { break; }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }).await.unwrap();
    let catalog: Value = client.get(format!("{endpoint}/v1/models")).send().await.unwrap().json().await.unwrap();
    assert_eq!(catalog["data"][0]["h_studio"]["runtime"]["state"], "unloaded");

    let attempts = Arc::new(AtomicUsize::new(0));
    let observed = attempts.clone();
    let upstream = endpoint.clone();
    let router = Router::new().fallback(axum::routing::any(move |request: axum::extract::Request| {
        let upstream = upstream.clone();
        let client = client.clone();
        let observed = observed.clone();
        async move {
            let method = request.method().clone();
            let path = request.uri().path().to_owned();
            let uri = request.uri().path_and_query().unwrap().as_str().to_owned();
            assert!(matches!(path.as_str(), "/v1/models" | "/v1/chat/completions/input_tokens" | "/v1/chat/completions"));
            let incoming = axum::body::to_bytes(request.into_body(), 8 * 1024 * 1024).await.unwrap();
            let mut forwarded = client.request(method, format!("{upstream}{uri}"));
            if !incoming.is_empty() {
                let mut body: Value = serde_json::from_slice(&incoming).unwrap();
                if path == "/v1/chat/completions" {
                    assert!(!is_summary(&body));
                    let attempt = observed.fetch_add(1, Ordering::SeqCst);
                    if attempt == 0 {
                        assert!(body.get("max_tokens").is_none(), "the cold app must not set a provisional output cap");
                        // Only the fixture bounds this real generation. EOS is
                        // suppressed so reaching 5,000 is deterministic rather
                        // than dependent on a tiny model's response length.
                        body["ignore_eos"] = json!(true);
                        body["max_tokens"] = json!(5_000);
                        body["temperature"] = json!(0);
                        assert_eq!(body["timings_per_token"], true,
                            "native progress must keep context occupancy independent of text length");
                    } else {
                        assert_eq!(attempt, 1, "one bounded output continuation is sufficient");
                        assert!(body["max_tokens"].as_u64().is_some_and(|value| value > 0));
                        assert!(body.get("ignore_eos").is_none());
                        // The first response exercises the native runtime. A
                        // short final response keeps the continuation independent
                        // of what the tiny model wrote during forced generation.
                        return Json(json!({"choices":[{"message":{"role":"assistant","content":"Native continuation completed."},"finish_reason":"stop"}],
                            "usage":{"prompt_tokens":5_100,"completion_tokens":1}})).into_response();
                    }
                }
                forwarded = forwarded.json(&body);
            }
            let response = forwarded.send().await.unwrap();
            let status = response.status();
            let content_type = response.headers().get(reqwest::header::CONTENT_TYPE).unwrap().clone();
            axum::response::Response::builder().status(status).header("content-type", content_type)
                .body(Body::from_stream(response.bytes_stream())).unwrap()
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay = Server {
        endpoint: format!("http://{}", listener.local_addr().unwrap()),
        task: tokio::spawn(async move { axum::serve(listener, router).await.unwrap(); }),
    };
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let session = manager.create(String::new(), "auto".into()).unwrap();
    manager.configure(&session.id, "auto".into(), AgentConfig {
        project_files: false, edit_files: false, shell: false, internet: false,
        skills: false, integrations: false, ..Default::default()
    }).unwrap();
    manager.update(&session.id, |session| session.messages.push(AgentMessage::start_turn(
        "Write a detailed numbered list of practical tips for organising a home library. Keep adding items.".into()
    ))).unwrap();
    let (_tx, cancel) = watch::channel(false);
    tokio::time::timeout(Duration::from_secs(300), manager.run(None, &session.id, "native-cold",
        AgentTarget::internal(relay.endpoint.clone(), "auto".into(), 0), cancel)).await.unwrap().unwrap();
    let saved = manager.get(&session.id).unwrap();
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(saved.usage.context_limit_tokens, Some(8_192), "the native fixture uses SmolLM2-135M's actual context limit");
    assert_eq!(saved.usage.requests, 2);
    assert_eq!(saved.usage.reported_requests, 2);
    assert_eq!(saved.usage.completion_tokens, 5_001, "native output must exceed the former 4,096-token cap");
    assert_eq!(saved.usage.last_completion_tokens, 1);
    let partial = saved.messages.iter().find(|message| message.generation_finish_reason.as_deref() == Some("length")).unwrap();
    assert!(!partial.content.trim().is_empty());
    assert!(saved.context_summary.is_empty());
    assert!(!saved.messages.iter().any(|message| message.role == "compaction"));
    assert_eq!(saved.messages.last().unwrap().content, "Native continuation completed.");
    eprintln!("Native cold Auto: actual context=8192, 5000 native output tokens, one output continuation, no compaction");
    drop(manager);
    let reopened = AgentManager::new(&data.0).unwrap().get(&session.id).unwrap();
    assert_eq!(reopened.usage.completion_tokens, 5_001);
    assert_eq!(reopened.messages.last().unwrap().content, "Native continuation completed.");
    assert!(reopened.messages.iter().any(|message| message.generation_finish_reason.as_deref() == Some("length")));
}

#[tokio::test]
async fn repeated_compaction_preserves_recent_reads_and_resumes_pending_writes() {
    fn wire_has(request: &Value, role: &str, text: &str) -> bool {
        request["messages"].as_array().unwrap().iter().any(|message| {
            message["role"] == role && message["content"].as_str().is_some_and(|content| content.contains(text))
        })
    }
    fn call(id: &str, name: &str, arguments: Value) -> axum::response::Response {
        sse(vec![json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":id,
            "function":{"name":name,"arguments":arguments.to_string()}}]},"finish_reason":"tool_calls"}]})])
    }
    let stage = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let completions = stage.clone();
    let router = Router::new()
        .route("/v1/chat/completions/input_tokens", post(|Json(request): Json<Value>| async move {
            let pressure = wire_has(&request, "assistant", "ARCHIVED_FILLER")
                || (wire_has(&request, "tool", "EVIDENCE_SIXTEEN")
                    && !wire_has(&request, "user", "Second checkpoint"));
            Json(json!({"input_tokens":if is_summary(&request) { 14_000 } else if pressure { 25_000 } else { 6_000 }}))
        }))
        .route("/v1/chat/completions", post(move |Json(request): Json<Value>| {
            let stage = completions.clone();
            async move {
                match stage.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                    0 => {
                        assert_tools_free_summary(&request);
                        summary_response("First checkpoint. File 15 still needs its note.", "stop")
                    }
                    1 => {
                        assert!(is_continuation(&request));
                        assert!(wire_has(&request, "tool", "EVIDENCE_FIFTEEN"));
                        assert!(!wire_has(&request, "assistant", "ARCHIVED_FILLER"));
                        let messages = request["messages"].as_array().unwrap();
                        let result = messages.iter().position(|m| m["tool_call_id"] == "read-15").unwrap();
                        assert_eq!(messages[result - 1]["tool_calls"][0]["id"], "read-15");
                        call("write-15", "write_file", json!({"path":"note15.md","content":"Notes from EVIDENCE_FIFTEEN","expectedContent":""}))
                    }
                    2 => {
                        assert!(wire_has(&request, "tool", "\"written\":true"));
                        call("read-16", "read_file", json!({"path":"corpus16.txt"}))
                    }
                    3 => {
                        assert_tools_free_summary(&request);
                        summary_response("Second checkpoint. File 16 still needs its note.", "stop")
                    }
                    4 => {
                        assert!(wire_has(&request, "tool", "EVIDENCE_SIXTEEN"));
                        let messages = request["messages"].as_array().unwrap();
                        let result = messages.iter().position(|m| m["tool_call_id"] == "read-16").unwrap();
                        assert_eq!(messages[result - 1]["tool_calls"][0]["id"], "read-16");
                        assert!(wire_has(&request, "tool", "\"written\":true") || wire_has(&request, "user", "write-15"));
                        call("write-16", "write_file", json!({"path":"note16.md","content":"Notes from EVIDENCE_SIXTEEN","expectedContent":""}))
                    }
                    5 => json_response("Notes 15 and 16 completed.", "stop"),
                    other => panic!("unexpected repeated inference at stage {other}"),
                }
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = Server {
        endpoint: format!("http://{}", listener.local_addr().unwrap()),
        task: tokio::spawn(async move { axum::serve(listener, router).await.unwrap() }),
    };
    let data = Temp::new();
    let project = Temp::new();
    std::fs::write(project.0.join("corpus16.txt"), "EVIDENCE_SIXTEEN\n").unwrap();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let session = start(&manager, "Continue the pending corpus notes.");
    manager.update(&session.id, |session| {
        session.project_directory = project.0.to_string_lossy().into_owned();
        session.config.permission_mode = AgentPermissionMode::FullAccess;
        session.messages.push(AgentMessage::text("assistant", "ARCHIVED_FILLER ".repeat(5000)));
        let mut read = AgentMessage::text("assistant", String::new());
        read.tool_calls.push(ToolCall {
            id: "read-15".into(),
            name: "read_file".into(),
            arguments: json!({"path":"corpus15.txt"}).to_string(),
            presentation: None,
        });
        let mut result = AgentMessage::text("tool", format!("1: {} EVIDENCE_FIFTEEN", "recent detail ".repeat(400)));
        result.tool_call_id = Some("read-15".into());
        result.tool_name = Some("read_file".into());
        session.messages.extend([read, result]);
    }).unwrap();
    let (_tx, rx) = watch::channel(false);
    manager.run(None, &session.id, "run", AgentTarget::internal(server.endpoint.clone(), "test".into(), 32768), rx)
        .await.unwrap();
    assert_eq!(stage.load(std::sync::atomic::Ordering::SeqCst), 6);
    assert_eq!(std::fs::read_to_string(project.0.join("note15.md")).unwrap(), "Notes from EVIDENCE_FIFTEEN");
    assert_eq!(std::fs::read_to_string(project.0.join("note16.md")).unwrap(), "Notes from EVIDENCE_SIXTEEN");
    let saved = manager.get(&session.id).unwrap();
    assert_eq!(saved.messages.iter().filter(|message| message.compaction_status.as_deref() == Some("completed")).count(), 2);
    assert_eq!(saved.messages.iter().filter(|message| message.tool_name.as_deref() == Some("write_file")).count(), 2);
    assert_eq!(saved.messages.last().unwrap().content, "Notes 15 and 16 completed.");
}

#[tokio::test]
async fn long_user_request_can_resume_with_measured_headroom_but_not_with_marginal_savings() {
    for (before, after, succeeds) in [(26_000, 22_000, true), (24_500, 23_000, false)] {
        let router = Router::new().route("/v1/chat/completions", post(|Json(request): Json<Value>| async move {
            assert_tools_free_summary(&request);
            summary_response("Preserve the original user request.", "stop")
        }));
        let server = serve_with_continuation_count(router, before, after).await;
        let data = Temp::new();
        let manager = AgentManager::new(&data.0).unwrap();
        let session = start(&manager, "Keep this request verbatim.");
        let (_tx, mut cancel) = watch::channel(false);
        let result = manager.compact_conversation(
            &session.id, &AgentTarget::internal(server.endpoint.clone(), "test".into(), 32768),
            &reqwest::Client::new(), None, "run", &mut cancel,
            Some(CompactionTrigger::input("input_threshold", 32768, before, false)),
        ).await;
        assert_eq!(result.is_ok(), succeeds, "before={before}, after={after}");
    }
}

#[tokio::test]
async fn context_recovery_rearms_only_after_new_work_and_requires_space() {
    for (steps, repeat_read, resume_tokens) in [(10, false, 1800), (2, true, 1800), (0, false, 2200)] {
        let requests = Arc::new(AtomicUsize::new(0));
        let seen = requests.clone();
        let router = Router::new().route("/v1/chat/completions", post(move |Json(request): Json<Value>| {
            let seen = seen.clone();
            async move {
                if is_summary(&request) {
                    return summary_response("Continue from the latest tool result.", "stop");
                }
                let attempt = seen.fetch_add(1, Ordering::SeqCst);
                let step = attempt / 2;
                if attempt % 2 == 0 {
                    if steps > 0 && step == steps && !repeat_read {
                        return json_response("All steps completed.", "stop");
                    }
                    // Alternate both failure paths. The guard is shared.
                    if steps == 0 || step % 2 == 1 || (repeat_read && step == 2) {
                        return (axum::http::StatusCode::BAD_REQUEST,
                            Json(json!({"error":{"code":"context_length_exceeded"}}))).into_response();
                    }
                    return sse(vec![json!({"choices":[{"delta":{"content":"Partial answer"},
                        "finish_reason":"length"}],"usage":{"prompt_tokens":2000,"completion_tokens":6064}})]);
                }
                let path = if repeat_read { 0 } else { step };
                let args = json!({"path":format!("step-{path}.txt")}).to_string();
                sse(vec![json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":format!("read-{step}"),
                    "function":{"name":"read_file","arguments":args}}]},"finish_reason":"tool_calls"}]})])
            }
        }));
        let counter = requests.clone();
        let router = router.route("/v1/chat/completions/input_tokens", post(move |Json(request): Json<Value>| {
            let counter = counter.clone();
            async move {
                let count = if is_summary(&request) { 500 }
                    else if counter.load(Ordering::SeqCst) % 2 == 1 { resume_tokens }
                    else { 2500 };
                Json(json!({"input_tokens":count}))
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = Server {
            endpoint: format!("http://{}", listener.local_addr().unwrap()),
            task: tokio::spawn(async move { axum::serve(listener, router).await.unwrap() }),
        };
        let data = Temp::new();
        let project = Temp::new();
        for step in 0..steps {
            std::fs::write(project.0.join(format!("step-{step}.txt")), format!("evidence {step}")).unwrap();
        }
        let manager = Arc::new(AgentManager::new(&data.0).unwrap());
        let session = start(&manager, "Read each step file.");
        manager.update(&session.id, |session| {
            session.project_directory = project.0.to_string_lossy().into_owned();
        }).unwrap();
        let (_tx, cancel) = watch::channel(false);
        let result = manager.run(None, &session.id, "run", target(&server), cancel).await;
        let saved = manager.get(&session.id).unwrap();
        let compacted = saved.messages.iter().filter(|m| m.compaction_status.as_deref() == Some("completed")).count();
        if steps == 0 {
            assert!(result.unwrap_err().contains("did not free enough context"));
            assert_eq!(compacted, 0);
            assert_eq!(requests.load(Ordering::SeqCst), 1);
        } else if repeat_read {
            assert!(result.unwrap_err().contains("same step exhausted its context again"));
            assert_eq!(compacted, 2);
            assert_eq!(requests.load(Ordering::SeqCst), 5);
        } else {
            result.unwrap();
            assert_eq!(compacted, 10);
            assert_eq!(requests.load(Ordering::SeqCst), 21);
            assert_eq!(saved.messages.last().unwrap().content, "All steps completed.");
        }
    }
}
