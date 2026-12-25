//! # 站点内容数据库模块（`zone_content.db`）
//!
//! 基于 SQLite（`sqlx`）持久化管理说说、日志、相册（含回收站与单图描述）、动态流、
//! 评论、点赞、提问箱（AMA）及外部平台同步去重状态，并提供首页混合时间线分页查询。
//!
//! 内部按领域拆分为 8 个子模块，并在本入口统一扁平重导出以保持完全向后兼容：
//! - `models`：数据库记录与同步载荷结构定义；
//! - `schema`：数据库初始化与迁移；
//! - `moments`：说说读写与分页；
//! - `diaries`：日志读写与摘要提取；
//! - `albums`：相册管理、单图描述与回收站；
//! - `activities`：首页动态流与级联删除；
//! - `interactions`：点赞、评论、AMA 与用户资料绑定；
//! - `sync_store`：X / QQ 空间同步入库与对账状态。

mod activities;
mod albums;
mod diaries;
mod interactions;
mod models;
mod moments;
mod schema;
mod sync_store;

pub use activities::*;
pub use albums::*;
pub use diaries::*;
pub use interactions::*;
pub use models::*;
pub use moments::*;
pub use schema::*;
pub use sync_store::*;

use crate::config::ZONE_SOURCE_DIR;
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::fs;

pub(super) fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub(super) fn new_uid() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

pub(super) async fn write_empty_comments_json(dir: &Path) -> Result<(), String> {
    let init = CommentIndexFile {
        comment_uids: Vec::new(),
    };
    let text = serde_json::to_string_pretty(&init).map_err(|e| e.to_string())?;
    fs::write(dir.join("comments.json"), text)
        .await
        .map_err(|e| e.to_string())
}

pub(super) async fn save_base64_images(
    dir: &Path,
    url_prefix: &str,
    images_b64: &[String],
) -> Result<Vec<String>, String> {
    let mut urls = Vec::with_capacity(images_b64.len());

    for (idx, b64) in images_b64.iter().enumerate() {
        if b64.starts_with('/') || b64.starts_with("http") {
            urls.push(b64.clone());
            continue;
        }
        let clean = b64.split(',').last().unwrap_or(b64).trim();
        let bytes = BASE64
            .decode(clean)
            .map_err(|e| format!("第 {} 张图片 Base64 解码失败: {}", idx + 1, e))?;
        let filename = format!("{}.jpg", new_uid());
        fs::write(dir.join(&filename), bytes)
            .await
            .map_err(|e| e.to_string())?;
        urls.push(format!("{}/{}", url_prefix, filename));
    }
    Ok(urls)
}

/// 清理本地媒体 URL 对应的磁盘文件，若其所在的 UUID 媒体目录已空则一并移除
pub(super) async fn cleanup_local_media_urls(urls: &[String], allowed_subdir: &str) {
    let prefix = format!("/{}/{}/", ZONE_SOURCE_DIR, allowed_subdir);
    let base_dir = PathBuf::from(ZONE_SOURCE_DIR).join(allowed_subdir);
    let mut candidate_dirs = std::collections::HashSet::new();
    for u in urls {
        let trimmed = u.trim();
        let Some(rel) = trimmed.strip_prefix(&prefix) else {
            continue;
        };
        if rel.is_empty() || rel.contains("..") {
            continue;
        }
        let file_path = base_dir.join(rel);
        let _ = fs::remove_file(&file_path).await;
        if let Some(parent) = file_path.parent() {
            if parent.parent() == Some(base_dir.as_path()) {
                candidate_dirs.insert(parent.to_path_buf());
            }
        }
    }
    for dir in candidate_dirs {
        let _ = fs::remove_dir(dir).await;
    }
}

pub(super) fn collect_quoted_media_urls(val: &serde_json::Value, out: &mut Vec<String>) {
    if let Some(arr) = val.get("media_urls").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(s) = item.as_str() {
                if !s.trim().is_empty() {
                    out.push(s.trim().to_string());
                }
            }
        }
    }
    if let Some(nested) = val.get("quoted") {
        collect_quoted_media_urls(nested, out);
    }
}
