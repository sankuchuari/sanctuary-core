use serde::Serialize;
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};
use tokio::sync::broadcast;

const MAX_LOG_HISTORY: usize = 1000;

#[derive(Debug, Clone, Serialize)]
pub struct LogEntry {
    pub id: u64,
    pub ts: i64,
    pub time_str: String,
    pub level: String,
    pub message: String,
}

struct LoggerInner {
    next_id: u64,
    history: VecDeque<LogEntry>,
    tx: broadcast::Sender<LogEntry>,
}

static LOGGER: OnceLock<Mutex<LoggerInner>> = OnceLock::new();

fn logger_state() -> &'static Mutex<LoggerInner> {
    LOGGER.get_or_init(|| {
        let (tx, _rx) = broadcast::channel(512);
        Mutex::new(LoggerInner {
            next_id: 1,
            history: VecDeque::with_capacity(MAX_LOG_HISTORY),
            tx,
        })
    })
}

fn format_local_time() -> (i64, String) {
    let now = chrono::Local::now();
    (now.timestamp_millis(), now.format("%H:%M:%S").to_string())
}

pub fn record(level: &str, message: String) {
    let (ts, time_str) = format_local_time();
    if let Ok(mut inner) = logger_state().lock() {
        let entry = LogEntry {
            id: inner.next_id,
            ts,
            time_str,
            level: level.to_string(),
            message,
        };
        inner.next_id += 1;
        if inner.history.len() >= MAX_LOG_HISTORY {
            inner.history.pop_front();
        }
        inner.history.push_back(entry.clone());
        let _ = inner.tx.send(entry);
    }
}

pub fn info(msg: impl Into<String>) {
    let s = msg.into();
    println!("{}", s);
    record("INFO", s);
}

pub fn warn(msg: impl Into<String>) {
    let s = msg.into();
    eprintln!("{}", s);
    record("WARN", s);
}

pub fn error(msg: impl Into<String>) {
    let s = msg.into();
    eprintln!("{}", s);
    record("ERROR", s);
}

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

pub fn subscribe() -> broadcast::Receiver<LogEntry> {
    let inner = logger_state().lock().unwrap_or_else(|e| e.into_inner());
    inner.tx.subscribe()
}

pub fn clear() {
    if let Ok(mut inner) = logger_state().lock() {
        inner.history.clear();
    }
}
