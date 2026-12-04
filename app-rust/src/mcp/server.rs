//! JSON-RPC 协议层：逐行解析、按方法分派、返回需要写回的消息。
//!
//! 对应 TS 版 `src/mcp/server.ts` + `@modelcontextprotocol/sdk` 的 stdio 传输层。
//! 行为对齐点：
//! - 请求（带 `id`）必有响应；通知（无 `id`）一律不响应
//! - 无法解析的行静默丢弃（TS 的 ReadBuffer 解析失败只触发 onerror，不写错误）
//! - 未知方法 → JSON-RPC -32601；参数形状不对 / 未知工具 / 未知资源 → -32602
//! - `resources/read` 的工具级失败（挂件离线、状态文件损坏）→ -32603 + 原消息
//! - 工具内部错误 → 文本结果 + `isError: true`（错误码在文本里，不是 JSON-RPC error）

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Map, Value};

use super::instructions::MCP_INSTRUCTIONS;
use super::log_line;
use super::mood_resource::{MoodResource, MOOD_RESOURCE_URI};
use super::state_reader::StateReader;
use super::tools;
use super::wait_hub::WaitHub;

pub const SERVER_NAME: &str = "用户彻底怒了";
pub const SERVER_VERSION: &str = "0.1.0";

/// 与 @modelcontextprotocol/sdk 1.32.2 的 LATEST_PROTOCOL_VERSION 一致
pub const LATEST_PROTOCOL_VERSION: &str = "2025-11-25";
/// 客户端请求其中任一版本时原样回显，否则回落到最新版
pub const SUPPORTED_PROTOCOL_VERSIONS: [&str; 5] = [
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
    "2024-10-07",
];

/// JSON-RPC 错误码（与 SDK 的 ErrorCode 一致）
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;

/// 协议层错误
struct RpcError {
    code: i64,
    message: String,
}

impl RpcError {
    fn invalid_params(message: impl Into<String>) -> Self {
        Self {
            code: INVALID_PARAMS,
            message: message.into(),
        }
    }

    fn internal(message: impl Into<String>) -> Self {
        Self {
            code: INTERNAL_ERROR,
            message: message.into(),
        }
    }
}

/// 一次连接的服务端状态
pub struct Session {
    reader: Arc<StateReader>,
    wait_hub: WaitHub,
    resource: Arc<Mutex<MoodResource>>,
    cancel: Arc<AtomicBool>,
}

impl Session {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        let reader = Arc::new(StateReader::new(data_dir));
        let cancel = Arc::new(AtomicBool::new(false));
        let wait_hub = WaitHub::new(Arc::clone(&reader)).with_cancel(Arc::clone(&cancel));
        Self {
            reader,
            wait_hub,
            resource: Arc::new(Mutex::new(MoodResource::new())),
            cancel,
        }
    }

    pub fn reader(&self) -> Arc<StateReader> {
        Arc::clone(&self.reader)
    }

    pub fn resource(&self) -> Arc<Mutex<MoodResource>> {
        Arc::clone(&self.resource)
    }

    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    /// 连接结束：置断开标志并清空订阅
    pub fn dispose(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.lock_resource().dispose();
    }

    /// 处理一行输入；返回需要写回客户端的消息（None 表示通知或忽略）
    pub fn handle_line(&self, line: &str) -> Option<Value> {
        if line.trim().is_empty() {
            return None;
        }
        let message: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(error) => {
                // 与 TS 一致：坏行不进协议流，只记日志
                log_line(&format!("忽略无法解析的输入行: {error}"));
                return None;
            }
        };
        self.handle_message(message)
    }

    /// 处理一条已解析的消息
    pub fn handle_message(&self, message: Value) -> Option<Value> {
        let object = message.as_object()?;
        let method = object.get("method").and_then(Value::as_str)?;
        // 没有 method 的消息是客户端对边车请求的响应；边车不发起请求，直接忽略
        if !object.contains_key("id") {
            self.handle_notification(method);
            return None;
        }
        let id = object.get("id").cloned().unwrap_or(Value::Null);
        Some(self.handle_request(method, object.get("params"), id))
    }

    /// 通知一律不产生响应
    fn handle_notification(&self, method: &str) {
        match method {
            // 客户端确认握手完成；边车没有额外初始化动作
            "notifications/initialized" => {}
            _ => log_line(&format!("忽略通知: {method}")),
        }
    }

    fn handle_request(&self, method: &str, params: Option<&Value>, id: Value) -> Value {
        match method {
            "initialize" => success(id, self.initialize(params)),
            "ping" => success(id, json!({})),
            "tools/list" => success(id, json!({ "tools": tools::descriptors() })),
            "tools/call" => match self.call_tool(params) {
                Ok(result) => success(id, result),
                Err(error) => failure(id, &error),
            },
            "resources/list" => success(id, json!({ "resources": MoodResource::descriptors() })),
            "resources/read" => match self.read_resource(params) {
                Ok(result) => success(id, result),
                Err(error) => failure(id, &error),
            },
            "resources/subscribe" => match uri_param(params) {
                Ok(uri) => {
                    self.lock_resource().subscribe(&uri);
                    success(id, json!({}))
                }
                Err(error) => failure(id, &error),
            },
            "resources/unsubscribe" => match uri_param(params) {
                Ok(uri) => {
                    self.lock_resource().unsubscribe(&uri);
                    success(id, json!({}))
                }
                Err(error) => failure(id, &error),
            },
            _ => failure(
                id,
                &RpcError {
                    code: METHOD_NOT_FOUND,
                    message: "Method not found".to_string(),
                },
            ),
        }
    }

    fn initialize(&self, params: Option<&Value>) -> Value {
        let requested = params
            .and_then(|value| value.get("protocolVersion"))
            .and_then(Value::as_str);
        let protocol_version = match requested {
            Some(version) if SUPPORTED_PROTOCOL_VERSIONS.contains(&version) => version,
            _ => LATEST_PROTOCOL_VERSION,
        };
        json!({
            "protocolVersion": protocol_version,
            "capabilities": {
                "resources": { "subscribe": true, "listChanged": true },
                "tools": { "listChanged": true }
            },
            "serverInfo": { "name": SERVER_NAME, "version": SERVER_VERSION },
            "instructions": MCP_INSTRUCTIONS
        })
    }

    fn call_tool(&self, params: Option<&Value>) -> Result<Value, RpcError> {
        let Some(params) = params.and_then(Value::as_object) else {
            return Err(RpcError::invalid_params("Invalid params: 缺少工具参数"));
        };
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return Err(RpcError::invalid_params("Invalid params: 缺少工具名"));
        };
        let empty = Map::new();
        let arguments = match params.get("arguments") {
            None | Some(Value::Null) => &empty,
            Some(Value::Object(map)) => map,
            Some(_) => {
                return Err(RpcError::invalid_params(
                    "Invalid params: arguments 必须是对象",
                ))
            }
        };
        tools::call_tool(name, arguments, &self.reader, &self.wait_hub)
            .ok_or_else(|| RpcError::invalid_params(format!("Tool {name} not found")))
    }

    fn read_resource(&self, params: Option<&Value>) -> Result<Value, RpcError> {
        let uri = uri_param(params)?;
        if uri != MOOD_RESOURCE_URI {
            return Err(RpcError::invalid_params(format!(
                "Resource {uri} not found"
            )));
        }
        self.lock_resource()
            .read(&self.reader, &uri)
            .map_err(|error| RpcError::internal(error.message))
    }

    fn lock_resource(&self) -> std::sync::MutexGuard<'_, MoodResource> {
        self.resource
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn uri_param(params: Option<&Value>) -> Result<String, RpcError> {
    params
        .and_then(|value| value.get("uri"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| RpcError::invalid_params("Invalid params: 缺少 uri"))
}

fn success(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn failure(id: Value, error: &RpcError) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": error.code, "message": error.message }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::test_support::{event_json, state_json, state_json_with_history, TempDir};
    use crate::model::now_ms;
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn request(id: i64, method: &str, params: Value) -> Value {
        json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
    }

    fn session(state: &Value) -> (TempDir, Session) {
        let dir = TempDir::new();
        dir.write_state(state);
        dir.write_heartbeat(true, 0);
        let session = Session::new(dir.path());
        (dir, session)
    }

    #[test]
    fn initialize_reports_protocol_capabilities_and_instructions() {
        let (_dir, session) = session(&state_json(10, 1, 1));
        let response = session
            .handle_message(request(
                1,
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": { "name": "test", "version": "0" }
                }),
            ))
            .expect("initialize 应有响应");
        assert_eq!(response["jsonrpc"], "2.0");
        assert_eq!(response["id"], 1);
        assert_eq!(response["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(response["result"]["serverInfo"]["name"], SERVER_NAME);
        assert_eq!(response["result"]["serverInfo"]["version"], SERVER_VERSION);
        assert_eq!(
            response["result"]["capabilities"]["resources"]["subscribe"],
            true
        );
        assert_eq!(
            response["result"]["capabilities"]["tools"]["listChanged"],
            true
        );
        assert_eq!(response["result"]["instructions"], MCP_INSTRUCTIONS);
    }

    #[test]
    fn initialize_falls_back_to_latest_protocol_version() {
        let (_dir, session) = session(&state_json(10, 1, 1));
        let response = session
            .handle_message(request(
                1,
                "initialize",
                json!({ "protocolVersion": "1999-01-01" }),
            ))
            .unwrap();
        assert_eq!(
            response["result"]["protocolVersion"],
            LATEST_PROTOCOL_VERSION
        );
    }

    #[test]
    fn initialized_notification_has_no_response() {
        let (_dir, session) = session(&state_json(10, 1, 1));
        let line = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert!(session.handle_message(line).is_none());
    }

    #[test]
    fn ping_returns_empty_result() {
        let (_dir, session) = session(&state_json(10, 1, 1));
        let response = session
            .handle_message(request(3, "ping", json!({})))
            .unwrap();
        assert_eq!(response["result"], json!({}));
    }

    #[test]
    fn tools_list_contains_three_tools() {
        let (_dir, session) = session(&state_json(10, 1, 1));
        let response = session
            .handle_message(request(2, "tools/list", json!({})))
            .unwrap();
        let names: Vec<&str> = response["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            vec!["get_mood", "wait_for_mood_change", "get_mood_history"]
        );
    }

    #[test]
    fn tools_call_returns_text_content() {
        let (_dir, session) = session(&state_json_with_history(
            42,
            2,
            2,
            vec![event_json(0, 42, now_ms() - 30_000)],
        ));
        let response = session
            .handle_message(request(
                4,
                "tools/call",
                json!({ "name": "get_mood", "arguments": {} }),
            ))
            .unwrap();
        let text = response["result"]["content"][0]["text"].as_str().unwrap();
        let payload: Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["anger"], 42);
        assert_eq!(payload["tier"], "ANGRY");
        assert_eq!(payload["tier_label"], "火大");
        assert_eq!(response["result"]["content"][0]["type"], "text");
    }

    #[test]
    fn tools_call_unknown_tool_is_invalid_params() {
        let (_dir, session) = session(&state_json(10, 1, 1));
        let response = session
            .handle_message(request(
                5,
                "tools/call",
                json!({ "name": "nope", "arguments": {} }),
            ))
            .unwrap();
        assert_eq!(response["error"]["code"], INVALID_PARAMS);
        assert_eq!(response["error"]["message"], "Tool nope not found");
    }

    #[test]
    fn tools_call_bad_arguments_shape_is_invalid_params() {
        let (_dir, session) = session(&state_json(10, 1, 1));
        let response = session
            .handle_message(request(
                6,
                "tools/call",
                json!({ "name": "get_mood", "arguments": "x" }),
            ))
            .unwrap();
        assert_eq!(response["error"]["code"], INVALID_PARAMS);
    }

    #[test]
    fn unknown_method_is_method_not_found() {
        let (_dir, session) = session(&state_json(10, 1, 1));
        let response = session
            .handle_message(request(7, "no/such/method", json!({})))
            .unwrap();
        assert_eq!(response["error"]["code"], -32601);
        assert_eq!(response["error"]["message"], "Method not found");
    }

    #[test]
    fn malformed_line_is_ignored() {
        let (_dir, session) = session(&state_json(10, 1, 1));
        assert!(session.handle_line("{不是 JSON").is_none());
        assert!(session.handle_line("").is_none());
        assert!(session.handle_line(r#"{"foo": 1}"#).is_none());
    }

    #[test]
    fn resources_list_exposes_mood_uri() {
        let (_dir, session) = session(&state_json(10, 1, 1));
        let response = session
            .handle_message(request(8, "resources/list", json!({})))
            .unwrap();
        assert_eq!(response["result"]["resources"][0]["uri"], MOOD_RESOURCE_URI);
    }

    #[test]
    fn resources_read_returns_snapshot_text() {
        let (_dir, session) = session(&state_json(77, 4, 4));
        let response = session
            .handle_message(request(
                9,
                "resources/read",
                json!({ "uri": MOOD_RESOURCE_URI }),
            ))
            .unwrap();
        let text = response["result"]["contents"][0]["text"].as_str().unwrap();
        let payload: Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["anger"], 77);
        assert_eq!(payload["tier"], "FURIOUS");
    }

    #[test]
    fn resources_read_unknown_uri_is_invalid_params() {
        let (_dir, session) = session(&state_json(77, 4, 4));
        let response = session
            .handle_message(request(
                10,
                "resources/read",
                json!({ "uri": "mood://other" }),
            ))
            .unwrap();
        assert_eq!(response["error"]["code"], INVALID_PARAMS);
        assert_eq!(
            response["error"]["message"],
            "Resource mood://other not found"
        );
    }

    #[test]
    fn resources_read_offline_is_internal_error_with_ts_message() {
        let dir = TempDir::new();
        dir.write_state(&state_json(77, 4, 4));
        dir.write_heartbeat(true, 60_000);
        let session = Session::new(dir.path());
        let response = session
            .handle_message(request(
                11,
                "resources/read",
                json!({ "uri": MOOD_RESOURCE_URI }),
            ))
            .unwrap();
        assert_eq!(response["error"]["code"], INTERNAL_ERROR);
        assert_eq!(
            response["error"]["message"],
            "挂件未运行或心跳过期，请先启动挂件"
        );
    }

    #[test]
    fn subscribe_then_poll_emits_resource_updated() {
        let dir = TempDir::new();
        dir.write_state(&state_json(10, 1, 1));
        dir.write_heartbeat(true, 0);
        let session = Session::new(dir.path());
        session
            .handle_message(request(
                12,
                "resources/subscribe",
                json!({ "uri": MOOD_RESOURCE_URI }),
            ))
            .unwrap();

        let reader = session.reader();
        let resource = session.resource();
        assert!(resource.lock().unwrap().poll(&reader).is_none());

        dir.write_state(&state_json(33, 2, 2));
        let notification = resource.lock().unwrap().poll(&reader).expect("应推送");
        assert_eq!(notification["method"], "notifications/resources/updated");
        assert_eq!(notification["params"]["uri"], MOOD_RESOURCE_URI);
    }

    #[test]
    fn unsubscribe_stops_notifications() {
        let dir = TempDir::new();
        dir.write_state(&state_json(10, 1, 1));
        dir.write_heartbeat(true, 0);
        let session = Session::new(dir.path());
        session
            .handle_message(request(
                13,
                "resources/subscribe",
                json!({ "uri": MOOD_RESOURCE_URI }),
            ))
            .unwrap();
        session
            .handle_message(request(
                14,
                "resources/unsubscribe",
                json!({ "uri": MOOD_RESOURCE_URI }),
            ))
            .unwrap();

        let reader = session.reader();
        let resource = session.resource();
        assert!(resource.lock().unwrap().poll(&reader).is_none());
        dir.write_state(&state_json(60, 2, 2));
        assert!(resource.lock().unwrap().poll(&reader).is_none());
    }

    #[test]
    fn subscribe_without_uri_is_invalid_params() {
        let (_dir, session) = session(&state_json(10, 1, 1));
        let response = session
            .handle_message(request(15, "resources/subscribe", json!({})))
            .unwrap();
        assert_eq!(response["error"]["code"], INVALID_PARAMS);
    }

    /// 子进程入口：父测试用 `--ignored` + 名字过滤启动它，让真实的 stdin/stdout
    /// 跑一遍 `run()`。正常 `cargo test` 会因为 #[ignore] 跳过。
    #[test]
    #[ignore]
    fn stdio_helper() {
        if std::env::var("DOOM_METER_MCP_HELPER").is_err() {
            return;
        }
        super::super::run();
    }

    /// 进程级集成测试：临时 DOOM_METER_DATA_DIR + 真实 stdin/stdout
    #[test]
    fn stdio_process_serves_initialize_tools_list_and_get_mood() {
        let dir = TempDir::new();
        dir.write_state(&state_json_with_history(
            42,
            7,
            7,
            vec![event_json(0, 42, now_ms() - 120_000)],
        ));
        dir.write_heartbeat(true, 0);

        let mut child = Command::new(std::env::current_exe().expect("测试可执行文件路径"))
            .args(["--ignored", "stdio_helper", "--nocapture"])
            .env("DOOM_METER_MCP_HELPER", "1")
            .env("DOOM_METER_DATA_DIR", dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("启动边车子进程失败");

        // 子进程 stdout 里还有 libtest 输出，只挑 JSON-RPC 行
        let stdout = child.stdout.take().expect("子进程 stdout");
        let (sender, receiver) = mpsc::channel::<Value>();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if value.get("jsonrpc").is_some() && sender.send(value).is_err() {
                    return;
                }
            }
        });

        let mut stdin = child.stdin.take().expect("子进程 stdin");
        let send = |stdin: &mut std::process::ChildStdin, value: Value| {
            let line = serde_json::to_string(&value).expect("序列化请求");
            writeln!(stdin, "{line}").expect("写入子进程 stdin");
            stdin.flush().expect("刷新子进程 stdin");
        };

        send(
            &mut stdin,
            request(
                1,
                "initialize",
                json!({
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": { "name": "stdio-test", "version": "1" }
                }),
            ),
        );
        let init = receiver
            .recv_timeout(Duration::from_secs(10))
            .expect("initialize 无响应");
        assert_eq!(init["id"], 1, "实际响应: {init}");
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(init["result"]["serverInfo"]["name"], SERVER_NAME);
        assert!(init["result"]["capabilities"]["tools"].is_object());
        assert!(init["result"]["capabilities"]["resources"].is_object());
        assert!(init["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("get_mood"));

        send(
            &mut stdin,
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        );
        send(&mut stdin, request(2, "tools/list", json!({})));
        let listed = receiver
            .recv_timeout(Duration::from_secs(10))
            .expect("tools/list 无响应");
        assert_eq!(listed["id"], 2);
        assert_eq!(listed["result"]["tools"].as_array().unwrap().len(), 3);

        send(
            &mut stdin,
            request(
                3,
                "tools/call",
                json!({ "name": "get_mood", "arguments": {} }),
            ),
        );
        let called = receiver
            .recv_timeout(Duration::from_secs(10))
            .expect("tools/call 无响应");
        assert_eq!(called["id"], 3, "实际响应: {called}");
        let text = called["result"]["content"][0]["text"]
            .as_str()
            .expect("工具结果应为文本");
        let snapshot: Value = serde_json::from_str(text).expect("工具结果是 JSON");
        assert_eq!(snapshot["anger"], 42);
        assert_eq!(snapshot["tier"], "ANGRY");
        assert_eq!(snapshot["tier_label"], "火大");
        assert_eq!(snapshot["version"], 7);

        send(
            &mut stdin,
            request(4, "resources/read", json!({ "uri": MOOD_RESOURCE_URI })),
        );
        let read = receiver
            .recv_timeout(Duration::from_secs(10))
            .expect("resources/read 无响应");
        assert_eq!(read["result"]["contents"][0]["uri"], MOOD_RESOURCE_URI);

        // 关闭 stdin → 子进程应自行退出
        drop(stdin);
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut status = None;
        while Instant::now() < deadline {
            match child.try_wait() {
                Ok(Some(exit)) => {
                    status = Some(exit);
                    break;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(error) => panic!("等待子进程失败: {error}"),
            }
        }
        let status = match status {
            Some(exit) => exit,
            None => {
                let _ = child.kill();
                child.wait().expect("回收子进程失败")
            }
        };
        assert!(status.success(), "stdin 关闭后子进程未正常退出: {status:?}");
    }
}
