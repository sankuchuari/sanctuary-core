//! # 桌面控制端（Deck）WebSocket 协议模块
//!
//! 定义服务端与 `sanctuary-deck` 桌面端之间通过 `/ws/deck` 交换的 JSON 标签枚举 [`DeckPacket`]，
//! 涵盖心跳、全量快照同步、空间配置更新、说说/日志/相册发布及直播推流控制。

use crate::{
    config::{SocialLink, ZoneSetting},
    content_db::{AlbumSyncItem, DiarySyncItem, MomentSyncItem},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum DeckPacket {
    Ping,
    Pong,
    /// 客户端主动请求（或连接时自动触发）以服务端为基准全量同步
    RequestFullSync,
    /// 服务端下发的权威全量数据快照（toml + 头像 + 说说 + 日志 + 相册）
    FullSyncData {
        zone_setting: ZoneSetting,
        avatar_base64: Option<String>,
        moments: Vec<MomentSyncItem>,
        diaries: Vec<DiarySyncItem>,
        albums: Vec<AlbumSyncItem>,
    },
    UpdateZoneSetting {
        blog_name: String,
        nickname: String,
        #[serde(default)]
        badge: String,
        bio: String,
        socials: Vec<SocialLink>,
        avatar_base64: Option<String>,
        #[serde(default)] intro_md: String,
        #[serde(default)] moment_card_style: Option<String>,
    },
    SettingUpdated {
        ok: bool,
        message: String,
    },
    /// 创建说说（images 为 Base64 数组）
    PublishMoment {
        text: String,
        images: Vec<String>,
    },
    /// 创建日志（images 为 Base64 数组）
    PublishDiary {
        title: String,
        markdown: String,
        images: Vec<String>,
    },
    /// 创建相册（images 为 Base64 数组）
    PublishAlbum {
        album_name: String,
        #[serde(default)]
        description: String,
        images: Vec<String>,
    },
    ActionResult {
        ok: bool,
        message: String,
    },
    StartLive {
        title: String,
        #[serde(default)]
        stream_url: Option<String>,
    },
    StopLive,
}