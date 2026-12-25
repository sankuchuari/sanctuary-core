//! # 结构化日志、标签规范化与错误反馈模块
//!
//! 收集服务端运行日志并保存在固定容量（[`MAX_LOG_HISTORY`]）的内存环形缓冲区中，
//! 同时通过 `tokio::sync::broadcast` 向原生服务端 GUI 实时推送增量日志流。
//!
//! ## 日志等级与着色规范
//! - **正常（`INFO`）**：绿色输出（CLI `\x1b[32m`，GUI 绿色）；
//! - **运行错误（`WARN` / `ERROR`）**：黄色输出（CLI `\x1b[33m`，GUI 黄色）；
//! - **运行异常（`EXCEPTION` / `PANIC`）**：红色输出（CLI `\x1b[31m`，GUI 红色）。

use serde::Serialize;
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use tokio::sync::broadcast;

/// 内存环形缓冲区保留的最大日志条数。
pub const MAX_LOG_HISTORY: usize = 2000;

/// 单条结构化运行日志。
#[derive(Debug, Clone, Serialize)]
pub struct LogEntry {
    pub id: u64,
    pub ts: i64,
    pub time_str: String,
    pub level: String,
    pub tag: String,
    pub message: String,
}

impl LogEntry {
    /// 返回去除前置 `[Tag]` 后的纯消息正文，避免界面与命令行重复显示标签。
    pub fn body_without_tag(&self) -> &str {
        let prefix = format!("[{}]", self.tag);
        if let Some(rest) = self.message.strip_prefix(&prefix) {
            rest.trim_start()
        } else {
            self.message.as_str()
        }
    }

    /// 格式化为规范的单行展示文本：`[HH:MM:SS] [Tag] 正文`。
    pub fn formatted_line(&self) -> String {
        format!(
            "[{}] [{}] {}",
            self.time_str,
            self.tag,
            self.body_without_tag()
        )
    }
}

/// 从原始消息中解析前置 `[Tag]`；未携带合法标签时默认归类为 `main`。
pub fn extract_tag(raw: &str) -> String {
    let trimmed = raw.trim_start();
    if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let candidate = rest[..end].trim();
            if !candidate.is_empty()
                && candidate.len() <= 28
                && !candidate.contains('\n')
                && !candidate.contains('\r')
                && !candidate.contains('[')
            {
                return candidate.to_string();
            }
        }
    }
    "main".to_string()
}

fn ensure_tagged(tag: &str, msg: impl Into<String>) -> String {
    let s = msg.into();
    let trimmed = s.trim_start();
    let prefix = format!("[{}]", tag);
    if trimmed.starts_with(&prefix) {
        s
    } else {
        format!("{} {}", prefix, s)
    }
}

struct LoggerInner {
    next_id: u64,
    history: VecDeque<LogEntry>,
    tx: broadcast::Sender<LogEntry>,
    log_file: Option<File>,
    log_file_path: Option<PathBuf>,
}

static LOGGER: OnceLock<Mutex<LoggerInner>> = OnceLock::new();
static PANIC_HOOK_INSTALLED: OnceLock<()> = OnceLock::new();

fn logger_state() -> &'static Mutex<LoggerInner> {
    LOGGER.get_or_init(|| {
        let (tx, _rx) = broadcast::channel(1024);
        Mutex::new(LoggerInner {
            next_id: 1,
            history: VecDeque::with_capacity(MAX_LOG_HISTORY),
            tx,
            log_file: None,
            log_file_path: None,
        })
    })
}

/// 返回日志文件存放目录（由 [`crate::paths::log_dir`] 统一解析）。
pub fn log_dir() -> PathBuf {
    crate::paths::log_dir()
}

/// 返回当前会话正在写入的日志文件路径（若已启用文件落盘）。
pub fn current_log_file() -> Option<PathBuf> {
    logger_state()
        .lock()
        .ok()
        .and_then(|inner| inner.log_file_path.clone())
}

/// 在指定目录下创建 `YYYY-MM-DD-HH-MM-SS.log` 并启用实时落盘。
pub fn init_file_logging_in(dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("创建日志目录 {:?} 失败: {}", dir, e))?;
    let filename = chrono::Local::now()
        .format("%Y-%m-%d-%H-%M-%S.log")
        .to_string();
    let path = dir.join(filename);
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("创建日志文件 {:?} 失败: {}", path, e))?;

    let mut inner = logger_state().lock().unwrap_or_else(|e| e.into_inner());
    inner.log_file = Some(file);
    inner.log_file_path = Some(path.clone());
    Ok(path)
}

/// 在默认的 `log` 目录下创建本次启动的 `YYYY-MM-DD-HH-MM-SS.log` 文件并开启实时落盘。
pub fn init_file_logging() -> Result<PathBuf, String> {
    init_file_logging_in(&log_dir())
}

fn format_local_time() -> (i64, String, String) {
    let now = chrono::Local::now();
    (
        now.timestamp_millis(),
        now.format("%H:%M:%S").to_string(),
        now.format("%Y-%m-%d %H:%M:%S").to_string(),
    )
}

fn ansi_color_for(level: &str) -> &'static str {
    match level.to_ascii_uppercase().as_str() {
        "EXCEPTION" | "FATAL" | "PANIC" => "\x1b[31m", // 红色：运行异常
        "WARN" | "ERROR" => "\x1b[33m",                // 黄色：运行错误
        _ => "\x1b[32m",                               // 绿色：正常
    }
}

fn emit_cli(entry: &LogEntry) {
    let color = ansi_color_for(&entry.level);
    let line = format!(
        "{}[{}] [{}] {}\x1b[0m\n",
        color,
        entry.time_str,
        entry.tag,
        entry.body_without_tag()
    );
    let is_err = !entry.level.eq_ignore_ascii_case("INFO");
    if is_err {
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_all(line.as_bytes());
        let _ = stderr.flush();
    } else {
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(line.as_bytes());
        let _ = stdout.flush();
    }
}

fn push_entry(level: &str, message: String) -> LogEntry {
    let (ts, time_str, full_time_str) = format_local_time();
    let tag = extract_tag(&message);
    let mut inner = logger_state().lock().unwrap_or_else(|e| e.into_inner());
    let entry = LogEntry {
        id: inner.next_id,
        ts,
        time_str,
        level: level.to_string(),
        tag,
        message,
    };
    inner.next_id += 1;
    if let Some(file) = inner.log_file.as_mut() {
        let disk_line = format!(
            "[{}] [{}] [{}] {}\n",
            full_time_str,
            entry.level,
            entry.tag,
            entry.body_without_tag()
        );
        let _ = file.write_all(disk_line.as_bytes());
        let _ = file.flush();
    }
    if inner.history.len() >= MAX_LOG_HISTORY {
        inner.history.pop_front();
    }
    inner.history.push_back(entry.clone());
    let _ = inner.tx.send(entry.clone());
    entry
}

/// 仅写入内存环形缓冲区与广播通道（不直接打印到终端，保留给测试与内部桥接）。
pub fn record(level: &str, message: String) {
    let _ = push_entry(level, message);
}

/// 输出绿色正常日志（`INFO`）。
pub fn info(msg: impl Into<String>) {
    let entry = push_entry("INFO", msg.into());
    emit_cli(&entry);
}

/// 输出黄色运行警告/错误日志（`WARN`）。
pub fn warn(msg: impl Into<String>) {
    let entry = push_entry("WARN", msg.into());
    emit_cli(&entry);
}

/// 输出黄色运行错误日志（`ERROR`）。
pub fn error(msg: impl Into<String>) {
    let entry = push_entry("ERROR", msg.into());
    emit_cli(&entry);
}

/// 输出红色运行异常日志（`EXCEPTION`），用于端口绑定失败、运行时崩溃、严重故障等。
pub fn exception(msg: impl Into<String>) {
    let entry = push_entry("EXCEPTION", msg.into());
    emit_cli(&entry);
}

/// 输出带指定模块标签的绿色正常日志。
pub fn tagged_info(tag: &str, msg: impl Into<String>) {
    info(ensure_tagged(tag, msg));
}

/// 输出带指定模块标签的黄色运行错误日志。
pub fn tagged_error(tag: &str, msg: impl Into<String>) {
    error(ensure_tagged(tag, msg));
}

/// 输出带指定模块标签的红色运行异常日志。
pub fn tagged_exception(tag: &str, msg: impl Into<String>) {
    exception(ensure_tagged(tag, msg));
}

/// 安装全局 Panic 捕获钩子，将未捕获异常以红色 `[Panic]` 标签同时反馈至命令行与 GUI 日志面板。
pub fn install_panic_hook() {
    PANIC_HOOK_INSTALLED.get_or_init(|| {
        std::panic::set_hook(Box::new(|panic_info| {
            let payload = if let Some(s) = panic_info.payload().downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = panic_info.payload().downcast_ref::<String>() {
                s.clone()
            } else {
                "未知 panic 载荷".to_string()
            };
            let location = panic_info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                .unwrap_or_else(|| "unknown".to_string());
            let thread_name = std::thread::current()
                .name()
                .unwrap_or("unnamed")
                .to_string();
            tagged_exception(
                "Panic",
                format!(
                    "线程 `{}` 发生未捕获异常 ({}): {}",
                    thread_name, location, payload
                ),
            );
        }));
    });
}

/// 获取最近的 `limit` 条日志历史。
pub fn recent(limit: usize) -> Vec<LogEntry> {
    let cap = limit.min(MAX_LOG_HISTORY);
    if let Ok(inner) = logger_state().lock() {
        let len = inner.history.len();
        let skip = len.saturating_sub(cap);
        inner.history.iter().skip(skip).cloned().collect()
    } else {
        Vec::new()
    }
}

/// 订阅实时增量日志广播通道。
pub fn subscribe() -> broadcast::Receiver<LogEntry> {
    let inner = logger_state().lock().unwrap_or_else(|e| e.into_inner());
    inner.tx.subscribe()
}

/// 清空内存环形缓冲区中的日志历史。
pub fn clear() {
    if let Ok(mut inner) = logger_state().lock() {
        inner.history.clear();
    }
}
