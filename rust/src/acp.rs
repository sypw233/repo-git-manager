use crate::git;
use crate::types::ChangedFile;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

pub fn clean_commit_message(raw: &str) -> String {
    let mut text = raw.trim().to_string();
    // Prefer the first fenced code block if present.
    if let Some(start) = text.find("```") {
        let after = &text[start + 3..];
        let body_start = after.find('\n').map(|i| i + 1).unwrap_or(0);
        let body = &after[body_start..];
        if let Some(end) = body.find("```") {
            let fenced = body[..end].trim();
            if !fenced.is_empty() {
                text = fenced.to_string();
            }
        }
    }
    let mut lines: Vec<String> = text
        .lines()
        .map(|l| l.trim_end().to_string())
        .collect();
    while lines
        .first()
        .map(|l| {
            let low = l.trim().to_lowercase();
            low.starts_with("commit message:")
                || low.starts_with("提交信息：")
                || low.starts_with("提交信息:")
                || low == "commit message"
        })
        .unwrap_or(false)
    {
        lines.remove(0);
    }
    while lines.first().map(|l| l.trim().is_empty()).unwrap_or(false) {
        lines.remove(0);
    }
    while lines.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
        lines.pop();
    }
    let joined = lines.join("\n");
    let trimmed = joined.trim();
    let unquoted = if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\''))
            || (trimmed.starts_with('`') && trimmed.ends_with('`')))
    {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };
    // Collapse more than one consecutive blank line.
    let mut out: Vec<&str> = Vec::new();
    let mut blank = false;
    for line in unquoted.lines() {
        if line.trim().is_empty() {
            if !blank {
                out.push("");
            }
            blank = true;
        } else {
            out.push(line);
            blank = false;
        }
    }
    out.join("\n").trim().to_string()
}

pub fn build_prompt(
    repo_rel: &str,
    repo_abs: &str,
    files: &[ChangedFile],
    recent_subjects: &[String],
    diff: &str,
) -> String {
    let mut s = String::new();
    s.push_str("You are generating a git commit message for the current repository. Follow the output rules strictly.\n\n");
    s.push_str(&format!("Repository: {}\n", repo_rel));
    s.push_str(&format!(
        "Selected changed files ({}):\n",
        files.len()
    ));
    for f in files {
        s.push_str(&format!("- {} {}\n", f.xy, f.path));
    }
    if !recent_subjects.is_empty() {
        s.push_str("\nRecent commit subjects (for style reference):\n");
        for subj in recent_subjects {
            s.push_str(&format!("- {}\n", subj));
        }
        s.push_str("If the recent subjects share a clear style (e.g. Conventional Commits or plain prose), mimic it. Otherwise use Conventional Commits.\n");
    } else {
        s.push_str("\nThere is no commit history yet. Use Conventional Commits.\n");
    }
    s.push_str("\nDiff of the selected files (may be truncated):\n");
    s.push_str(diff);
    s.push_str("\n\nOutput rules:\n");
    s.push_str("1. Output ONLY the commit message, with no explanations, quotes, or code fences.\n");
    s.push_str("2. First line is a concise summary, ideally within 72 characters.\n");
    s.push_str("3. If the change is complex, add a blank line and a short body describing key changes.\n");
    s.push_str("4. Use the same language as the recent commit subjects when they are consistent; otherwise use English or Chinese matching the diff context. Prefer the language of the recent commit subjects if available.\n");
    s.push_str("5. Do not invent changes that are not visible in the diff.\n");
    let _ = repo_abs;
    s
}

#[derive(Clone, Debug)]
pub struct AcpConfig {
    pub command: String,
    pub timeout_secs: u64,
    pub model: String,
}

#[derive(Clone, Debug)]
pub struct AcpModelOption {
    pub value: String,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct AcpModels {
    pub current: String,
    pub options: Vec<AcpModelOption>,
}

fn split_command(cmd_str: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = cmd_str.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                } else {
                    cur.push(c);
                }
            }
            None => {
                if c == '"' || c == '\'' {
                    quote = Some(c);
                } else if c == '\\' {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                } else if c.is_whitespace() {
                    if !cur.is_empty() {
                        parts.push(std::mem::take(&mut cur));
                    }
                } else {
                    cur.push(c);
                }
            }
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    parts
}

struct AcpClient {
    child: Child,
    stdin: std::process::ChildStdin,
    lines: mpsc::Receiver<Result<String, String>>,
    stderr: Arc<Mutex<String>>,
    next_id: u64,
    deadline: Instant,
    timeout_secs: u64,
    session_id: Option<String>,
    chunks: String,
    saw_chunk: bool,
    allowed_root: PathBuf,
}

fn method_not_supported(id: &Value, method: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": -32601, "message": format!("Method not supported: {}", method) }
    })
}

impl AcpClient {
    fn spawn(cwd: &Path, allowed_root: &Path, timeout_secs: u64, cmd_str: &str) -> Result<Self, String> {
        let parts = split_command(cmd_str);
        if parts.is_empty() {
            return Err("未配置 ACP 命令".to_string());
        }
        let mut cmd = Command::new(&parts[0]);
        cmd.args(&parts[1..]);
        cmd.current_dir(cwd);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("无法启动 ACP 代理 `{}`: {}", cmd_str, e))?;
        let stdin = child.stdin.take().ok_or("无法连接 ACP stdin")?;
        let stdout = child.stdout.take().ok_or("无法连接 ACP stdout")?;
        let stderr_pipe = child.stderr.take();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                match line {
                    Ok(l) => {
                        if tx.send(Ok(l)).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                        break;
                    }
                }
            }
        });
        let stderr_buf = Arc::new(Mutex::new(String::new()));
        if let Some(mut se) = stderr_pipe {
            let buf = stderr_buf.clone();
            std::thread::spawn(move || {
                let mut s = String::new();
                let _ = se.read_to_string(&mut s);
                if let Ok(mut g) = buf.lock() {
                    *g = s;
                }
            });
        }
        Ok(AcpClient {
            child,
            stdin,
            lines: rx,
            stderr: stderr_buf,
            next_id: 1,
            deadline: Instant::now() + Duration::from_secs(timeout_secs),
            timeout_secs,
            session_id: None,
            chunks: String::new(),
            saw_chunk: false,
            allowed_root: allowed_root.to_path_buf(),
        })
    }

    fn send(&mut self, value: &Value) -> Result<(), String> {
        let line = serde_json::to_string(value).map_err(|e| e.to_string())?;
        writeln!(self.stdin, "{}", line).map_err(|e| format!("写入 ACP 失败: {}", e))?;
        self.stdin.flush().map_err(|e| format!("刷新 ACP 失败: {}", e))
    }

    fn read_message(&mut self, cancel: &AtomicBool) -> Result<Option<Value>, String> {
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err("已取消".to_string());
            }
            let now = Instant::now();
            if now >= self.deadline {
                return Err(format!("AI 生成超时（{}s）", self.timeout_secs));
            }
            let wait = (self.deadline - now).min(Duration::from_millis(100));
            match self.lines.recv_timeout(wait) {
                Ok(Ok(line)) => {
                    let line = line.trim();
                    if line.is_empty() {
                        continue;
                    }
                    if let Ok(v) = serde_json::from_str::<Value>(line) {
                        return Ok(Some(v));
                    }
                    // Ignore non-JSON noise from the agent.
                    continue;
                }
                Ok(Err(e)) => return Err(format!("读取 ACP 输出失败: {}", e)),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Ok(Some(status)) = self.child.try_wait() {
                        let err = self
                            .stderr
                            .lock()
                            .map(|s| s.trim().to_string())
                            .unwrap_or_default();
                        return Err(if err.is_empty() {
                            format!("ACP 代理已退出（{}）", status)
                        } else {
                            format!("ACP 代理已退出（{}）: {}", status, err)
                        });
                    }
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let err = self
                        .stderr
                        .lock()
                        .map(|s| s.trim().to_string())
                        .unwrap_or_default();
                    return Err(if err.is_empty() {
                        "ACP 代理已关闭输出".to_string()
                    } else {
                        format!("ACP 代理已关闭输出: {}", err)
                    });
                }
            }
        }
    }

    fn respond_error(&mut self, id: &Value, code: i64, message: &str) -> Result<(), String> {
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": message }
        }))
    }

    fn respond_result(&mut self, id: &Value, result: Value) -> Result<(), String> {
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result
        }))
    }

    fn handle_agent_request(&mut self, msg: &Value) -> Result<(), String> {
        let id = msg.get("id").cloned().unwrap_or(Value::Null);
        let method = msg
            .get("method")
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string();
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        match method.as_str() {
            "fs/read_text_file" => {
                let path = params.get("path").and_then(|p| p.as_str()).unwrap_or("");
                let requested = PathBuf::from(path);
                let resolved = if requested.is_absolute() {
                    requested
                } else {
                    self.allowed_root.join(requested)
                };
                let canonical_root = std::fs::canonicalize(&self.allowed_root)
                    .unwrap_or_else(|_| self.allowed_root.clone());
                let canonical = match std::fs::canonicalize(&resolved) {
                    Ok(p) => p,
                    Err(e) => {
                        return self.respond_error(
                            &id,
                            -32001,
                            &format!("无法读取文件 {}: {}", path, e),
                        );
                    }
                };
                if !canonical.starts_with(&canonical_root) {
                    return self.respond_error(&id, -32001, "拒绝读取仓库目录之外的文件");
                }
                match std::fs::read_to_string(&canonical) {
                    Ok(content) => self.respond_result(&id, json!({ "content": content })),
                    Err(e) => self.respond_error(&id, -32001, &format!("无法读取文件: {}", e)),
                }
            }
            "fs/write_text_file" => {
                self.respond_error(&id, -32001, "写入文件未授权（只读模式）")
            }
            "session/request_permission" => {
                let options = params
                    .get("options")
                    .and_then(|o| o.as_array())
                    .cloned()
                    .unwrap_or_default();
                let mut allow_once: Option<String> = None;
                for opt in &options {
                    let kind = opt.get("kind").and_then(|k| k.as_str()).unwrap_or("");
                    let opt_id = opt
                        .get("optionId")
                        .and_then(|o| o.as_str())
                        .unwrap_or("")
                        .to_string();
                    if kind == "allow_once" {
                        allow_once = Some(opt_id);
                        break;
                    }
                }
                if allow_once.is_none() {
                    for opt in &options {
                        let kind = opt.get("kind").and_then(|k| k.as_str()).unwrap_or("");
                        let opt_id = opt
                            .get("optionId")
                            .and_then(|o| o.as_str())
                            .unwrap_or("")
                            .to_string();
                        if kind == "allow_always" || opt_id.contains("allow") {
                            allow_once = Some(opt_id);
                            break;
                        }
                    }
                }
                if let Some(option_id) = allow_once {
                    self.respond_result(
                        &id,
                        json!({ "outcome": { "outcome": "selected", "optionId": option_id } }),
                    )
                } else {
                    self.respond_result(&id, json!({ "outcome": { "outcome": "cancelled" } }))
                }
            }
            m if m.starts_with("terminal/") => {
                self.respond_error(&id, -32001, "终端操作未授权（只读模式）")
            }
            other => {
                let _ = method_not_supported(&id, other);
                self.respond_error(&id, -32601, &format!("Method not supported: {}", other))
            }
        }
    }

    fn handle_session_update(&mut self, params: &Value) -> Result<(), String> {
        let update = params.get("update").cloned().unwrap_or(Value::Null);
        let kind = update
            .get("sessionUpdate")
            .and_then(|k| k.as_str())
            .unwrap_or("");
        if kind == "agent_message_chunk" {
            if let Some(text) = update
                .get("content")
                .and_then(|c| c.get("text"))
                .and_then(|t| t.as_str())
            {
                if !text.is_empty() {
                    self.chunks.push_str(text);
                    self.saw_chunk = true;
                }
            }
        }
        Ok(())
    }

    fn handle_incoming(&mut self, msg: &Value) -> Result<(), String> {
        // Response to our request or agent->client request/notification.
        if let Some(method) = msg.get("method").and_then(|m| m.as_str()) {
            if method == "session/update" {
                let params = msg.get("params").cloned().unwrap_or(Value::Null);
                return self.handle_session_update(&params);
            }
            if msg.get("id").is_some() {
                return self.handle_agent_request(msg);
            }
            // Other notifications are ignored.
            return Ok(());
        }
        Ok(())
    }

    fn wait_response(&mut self, id: u64, cancel: &AtomicBool) -> Result<Value, String> {
        loop {
            let Some(msg) = self.read_message(cancel)? else {
                continue;
            };
            if msg.get("method").is_some() {
                self.handle_incoming(&msg)?;
                continue;
            }
            let rid = msg.get("id").and_then(|v| v.as_u64());
            if rid == Some(id) {
                if let Some(err) = msg.get("error") {
                    let m = err
                        .get("message")
                        .and_then(|s| s.as_str())
                        .unwrap_or("未知错误");
                    return Err(format!("ACP 错误: {}", m));
                }
                return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn generate_commit_message(
    cwd: &Path,
    repo_rel: &str,
    repo_abs: &str,
    files: &[ChangedFile],
    cancel: Arc<AtomicBool>,
    cfg: &AcpConfig,
) -> Result<String, String> {
    let subjects = git::recent_commit_subjects(repo_abs, 5);
    let diff = git::diff_for_commit(repo_abs, files);
    let prompt = build_prompt(repo_rel, repo_abs, files, &subjects, &diff);
    let timeout_secs = cfg.timeout_secs.clamp(5, 600);
    let allowed_root = std::fs::canonicalize(repo_abs)
        .unwrap_or_else(|_| PathBuf::from(repo_abs));
    let mut client = AcpClient::spawn(cwd, &allowed_root, timeout_secs, &cfg.command)?;
    let result = (|| -> Result<String, String> {
        // 1. initialize
        let init_id = client.next_id;
        client.next_id += 1;
        client.send(&json!({
            "jsonrpc": "2.0",
            "id": init_id,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": { "readTextFile": true, "writeTextFile": false },
                    "terminal": false
                }
            }
        }))?;
        let _init = client.wait_response(init_id, &cancel)?;

        // 2. session/new
        let new_id = client.next_id;
        client.next_id += 1;
        client.send(&json!({
            "jsonrpc": "2.0",
            "id": new_id,
            "method": "session/new",
            "params": {
                "cwd": cwd.to_string_lossy().to_string(),
                "mcpServers": []
            }
        }))?;
        let new_res = client.wait_response(new_id, &cancel)?;
        let session_id = new_res
            .get("sessionId")
            .and_then(|s| s.as_str())
            .ok_or("ACP session/new 未返回 sessionId")?
            .to_string();
        client.session_id = Some(session_id.clone());

        // 2.5 应用配置的模型（session/set_config_option）
        let model = cfg.model.trim();
        if !model.is_empty() {
            let set_id = client.next_id;
            client.next_id += 1;
            client.send(&json!({
                "jsonrpc": "2.0",
                "id": set_id,
                "method": "session/set_config_option",
                "params": {
                    "sessionId": session_id,
                    "configId": "model",
                    "value": model
                }
            }))?;
            client
                .wait_response(set_id, &cancel)
                .map_err(|e| format!("设置模型失败: {}", e))?;
        }

        // 3. session/prompt
        let prompt_id = client.next_id;
        client.next_id += 1;
        client.send(&json!({
            "jsonrpc": "2.0",
            "id": prompt_id,
            "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": [ { "type": "text", "text": prompt } ]
            }
        }))?;
        loop {
            let Some(msg) = client.read_message(&cancel)? else {
                continue;
            };
            if msg.get("method").is_some() {
                if msg.get("method").and_then(|m| m.as_str()) == Some("session/update") {
                    let params = msg.get("params").cloned().unwrap_or(Value::Null);
                    client.handle_session_update(&params)?;
                } else if msg.get("id").is_some() {
                    client.handle_agent_request(&msg)?;
                }
                continue;
            }
            let rid = msg.get("id").and_then(|v| v.as_u64());
            if rid == Some(prompt_id) {
                if let Some(err) = msg.get("error") {
                    let m = err
                        .get("message")
                        .and_then(|s| s.as_str())
                        .unwrap_or("未知错误");
                    return Err(format!("ACP 错误: {}", m));
                }
                break;
            }
        }
        let cleaned = clean_commit_message(&client.chunks);
        if cleaned.is_empty() {
            return Err(if client.saw_chunk {
                "AI 未返回可用的提交信息".to_string()
            } else {
                "AI 未返回提交信息（代理未输出文本）".to_string()
            });
        }
        Ok(cleaned)
    })();
    if result.is_err() {
        if let Some(sid) = &client.session_id {
            let _ = client.send(&json!({
                "jsonrpc": "2.0",
                "method": "session/cancel",
                "params": { "sessionId": sid }
            }));
        }
    }
    client.kill();
    result
}

fn parse_models_result(res: &Value) -> AcpModels {
    let mut models = AcpModels {
        current: String::new(),
        options: Vec::new(),
    };
    if let Some(opts) = res.get("configOptions").and_then(|v| v.as_array()) {
        if let Some(model_cfg) = opts.iter().find(|o| {
            o.get("id").and_then(|v| v.as_str()) == Some("model")
                || o.get("category").and_then(|v| v.as_str()) == Some("model")
        }) {
            models.current = model_cfg
                .get("currentValue")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if let Some(items) = model_cfg.get("options").and_then(|v| v.as_array()) {
                for opt in items {
                    let value = opt
                        .get("value")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if value.is_empty() {
                        continue;
                    }
                    let name = opt
                        .get("name")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| value.clone());
                    models.options.push(AcpModelOption { value, name });
                }
            }
        }
    }
    if models.options.is_empty() {
        if let Some(ms) = res.get("models") {
            models.current = ms
                .get("currentModelId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if let Some(items) = ms.get("availableModels").and_then(|v| v.as_array()) {
                for opt in items {
                    let value = opt
                        .get("modelId")
                        .or_else(|| opt.get("id"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if value.is_empty() {
                        continue;
                    }
                    let name = opt
                        .get("name")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| value.clone());
                    models.options.push(AcpModelOption { value, name });
                }
            }
        }
    }
    models
}

/// 连接 ACP 代理并读取可选的模型列表（通过 session/new 返回的 configOptions/models）。
pub fn fetch_models(cwd: &Path, command: &str, timeout_secs: u64) -> Result<AcpModels, String> {
    let timeout = timeout_secs.clamp(5, 30);
    let allowed_root = std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    let cancel = AtomicBool::new(false);
    let mut client = AcpClient::spawn(cwd, &allowed_root, timeout, command)?;
    let result = (|| -> Result<AcpModels, String> {
        let init_id = client.next_id;
        client.next_id += 1;
        client.send(&json!({
            "jsonrpc": "2.0",
            "id": init_id,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": { "readTextFile": true, "writeTextFile": false },
                    "terminal": false
                }
            }
        }))?;
        let _init = client.wait_response(init_id, &cancel)?;

        let new_id = client.next_id;
        client.next_id += 1;
        client.send(&json!({
            "jsonrpc": "2.0",
            "id": new_id,
            "method": "session/new",
            "params": {
                "cwd": cwd.to_string_lossy().to_string(),
                "mcpServers": []
            }
        }))?;
        let new_res = client.wait_response(new_id, &cancel)?;
        Ok(parse_models_result(&new_res))
    })();
    client.kill();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_plain_message() {
        assert_eq!(
            clean_commit_message("  feat: add commit dialog\n\n- details  "),
            "feat: add commit dialog\n\n- details"
        );
    }

    #[test]
    fn clean_fenced_and_prefixed() {
        let raw = "Commit message:\n```text\nfix: handle empty diff\n```\n";
        assert_eq!(clean_commit_message(raw), "fix: handle empty diff");
    }

    #[test]
    fn clean_quoted() {
        assert_eq!(clean_commit_message("\"docs: update readme\""), "docs: update readme");
    }
}
