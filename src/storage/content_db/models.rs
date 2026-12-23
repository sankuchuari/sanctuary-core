//! `zone_content.db` 数据模型与同步载荷结构定义。

use serde::{Deserialize, Serialize};
use sqlx::FromRow;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PhotoMeta {
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub uploaded_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ActivityRecord {
    pub id: i64,
    pub kind: String,        // "moment" | "diary" | "album_create" | "album_append"
    pub target_type: String, // "moment" | "diary" | "album"
    pub target_id: i64,
    pub title: String,
    pub summary: String,
    pub images_json: String,
    pub created_at: i64,
    pub updated_at: Option<i64>, // None 表示未修改，Some(ts) 表示修改时间戳
    pub views: i64,              // 浏览次数
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivityFeedItem {
    pub id: i64,
    pub kind: String,
    pub target_type: String,
    pub target_id: i64,
    pub title: String,
    pub summary: String,
    pub images: Vec<String>,
    pub likes: i64,
    pub comments: Vec<CommentRecord>,
    pub created_at: i64,
    pub updated_at: Option<i64>, // None 表示未修改，Some(ts) 表示修改时间戳
    pub views: i64,              // 浏览次数
    pub tags: Vec<String>,           // 补上这一行（注意类型与你代码里的用法一致）
    pub preview_images: Vec<String>, // 补上这一行
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct MomentRecord {
    pub id: i64,
    pub ts_dir: String,
    pub txt_url: String,
    pub images_json: String,
    pub likes: i64,
    pub comments_json_url: String,
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: Option<i64>,
    #[serde(default)]
    #[sqlx(default)]
    pub source: String,
    #[serde(default)]
    #[sqlx(default)]
    pub external_id: String,
    #[serde(default)]
    #[sqlx(default)]
    pub quoted_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct QuotedTweet {
    pub id: String,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub author_username: String,
    #[serde(default)]
    pub author_avatar: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub media_urls: Vec<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub quoted: Option<Box<QuotedTweet>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct DiaryRecord {
    pub id: i64,
    pub markdown: String,
    pub ts_dir: String,
    pub md_url: String,
    pub likes: i64,
    pub comments_json_url: String,
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    #[sqlx(default)]
    pub source: String,
    #[serde(default)]
    #[sqlx(default)]
    pub external_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct AlbumRecord {
    pub id: i64,
    pub album_name: String,
    #[serde(default)]
    pub description: String,
    pub ts_dir: String,
    pub album_url: String,
    pub image_count: i64,
    pub images_json: String,
    #[serde(default)]
    pub photo_meta_json: String,
    pub likes: i64,
    pub comments_json_url: String,
    pub created_at: i64,
    #[serde(default)]
    pub last_upload_at: i64,
    #[serde(default)]
    pub deleted_at: Option<i64>,
    #[serde(default)]
    #[sqlx(default)]
    pub source: String,
    #[serde(default)]
    #[sqlx(default)]
    pub external_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct CommentRecord {
    pub comment_uid: String,
    pub target_type: String, // "moment" | "diary" | "album"
    pub target_id: i64,
    #[serde(default)]
    pub user_id: String,
    pub username: String,
    pub content: String,
    pub created_at: i64,
    pub avatar_url: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub reply_to: Option<String>,
}

#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct AmaRecord {
    pub id: i64,
    pub user_id: String,
    pub question: String,
    pub answer: String,
    pub card_style: String,
    pub avatar_bg: String,
    pub views: i64,
    pub likes: i64,
    pub created_at: i64,
    pub answered_at: i64,
}

/// 供客户端全量同步的富结构体（含文本/MD 实际内容，方便客户端直接展示）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MomentSyncItem {
    pub id: i64,
    pub text: String,
    pub txt_url: String,
    pub images: Vec<String>,
    pub likes: i64,
    pub liked_users: Vec<String>, // 新增：点赞用户名列表
    pub comments_json_url: String,
    pub created_at: i64,
    pub updated_at: Option<i64>, // 新增：编辑时间（None 表示未编辑过）
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub external_id: String,
    #[serde(default)]
    pub quoted_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiarySyncItem {
    pub id: i64,
    pub title: String,
    pub markdown: String,
    pub md_url: String,
    pub images: Vec<String>,
    pub likes: i64,
    pub comments_json_url: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlbumSyncItem {
    pub id: i64,
    pub album_name: String,
    #[serde(default)]
    pub description: String,
    pub album_url: String,
    pub image_count: i64,
    pub images: Vec<String>,
    pub likes: i64,
    pub comments_json_url: String,
    pub created_at: i64,
    #[serde(default)]
    pub last_upload_at: i64,
    #[serde(default)]
    pub deleted_at: Option<i64>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub external_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct CommentIndexFile {
    pub comment_uids: Vec<String>,
}

/// 主页混合动态流轻量索引项
#[derive(Debug, Clone)]
pub enum HomeFeedKey {
    Diary(i64),
    Moment(i64),
    AlbumActivity(i64),
}
