//! # 桌面/移动控制端（Deck）WebSocket 协议模块
//!
//! 定义服务端与 `sanctuary-deck` 客户端之间通过 `/ws/deck` 交换的 JSON 标签枚举 [`DeckPacket`]，
//! 涵盖心跳、全量快照同步、空间配置更新、说说/日志/相册发布、直播推流控制以及实时直播间评论。

use crate::{
    config::{SocialLink, ZoneSetting},
    content_db::{AlbumSyncItem, DiarySyncItem, MomentSyncItem},
};
use serde::{Deserialize, Serialize};

/// 服务端与 `sanctuary-deck` 客户端之间通过 `/ws/deck` 传输的协议消息。
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum DeckPacket {
    /// 客户端心跳请求。
    Ping,
    /// 服务端心跳响应。
    Pong,
    /// 客户端主动请求（或连接时自动触发）以服务端为基准全量同步。
    RequestFullSync,
    /// 服务端下发的权威全量数据快照（toml + 头像 + 说说 + 日志 + 相册）。
    FullSyncData {
        zone_setting: ZoneSetting,
        avatar_base64: Option<String>,
        moments: Vec<MomentSyncItem>,
        diaries: Vec<DiarySyncItem>,
        albums: Vec<AlbumSyncItem>,
    },
    /// 更新站点公开配置（`zone_setting.toml` 及可选头像）。
    UpdateZoneSetting {
        blog_name: String,
        nickname: String,
        #[serde(default)]
        badge: String,
        bio: String,
        socials: Vec<SocialLink>,
        avatar_base64: Option<String>,
        #[serde(default)]
        intro_md: String,
        #[serde(default)]
        moment_card_style: Option<String>,
    },
    /// 配置更新结果回执。
    SettingUpdated {
        ok: bool,
        message: String,
    },
    /// 创建说说（`images` 为 Base64 或已上传路径数组）。
    PublishMoment {
        text: String,
        images: Vec<String>,
    },
    /// 创建日志（`images` 为 Base64 数组）。
    PublishDiary {
        title: String,
        markdown: String,
        images: Vec<String>,
    },
    /// 创建相册（`images` 为 Base64 数组）。
    PublishAlbum {
        album_name: String,
        #[serde(default)]
        description: String,
        images: Vec<String>,
    },
    /// 通用写操作结果回执。
    ActionResult {
        ok: bool,
        message: String,
    },
    /// 开启直播会话（支持屏幕、系统音频、麦克风、摄像头 4 项自由组合标记及输出端公网直连信息）。
    StartLive {
        title: String,
        #[serde(default)]
        description: String,
        #[serde(default)]
        stream_url: Option<String>,
        #[serde(default)]
        share_screen: bool,
        #[serde(default)]
        share_system_audio: bool,
        #[serde(default)]
        share_mic: bool,
        #[serde(default)]
        share_camera: bool,
        /// 输出端自动探测到的公网 IPv4 地址（可选）。
        #[serde(default)]
        public_ipv4: Option<String>,
        /// 输出端自动探测到的公网 IPv6 地址（可选）。
        #[serde(default)]
        public_ipv6: Option<String>,
        /// 输出端直连 WebRTC 端口（默认 8190）。
        #[serde(default)]
        direct_webrtc_port: Option<u16>,
        /// 输出端本地直连节点是否已就绪。
        #[serde(default)]
        direct_ready: bool,
        /// 原画视频宽度（像素，0 表示未知）。
        #[serde(default)]
        source_width: u32,
        /// 原画视频高度（像素，0 表示未知）。
        #[serde(default)]
        source_height: u32,
        /// 原画采集帧率（FPS，默认 30 或 60）。
        #[serde(default)]
        source_fps: u32,
    },
    /// 服务端向输出端下发的自适应清晰度与帧率调节指令（`max_height = None` 表示原画，`target_fps` 仅取 30 或 60）。
    SetLiveQuality {
        #[serde(default)]
        max_height: Option<u32>,
        #[serde(default)]
        target_fps: u32,
    },
    /// 输出端异步更新自动探测到的公网 IPv4 / IPv6 与直连就绪状态。
    LiveNetworkUpdate {
        #[serde(default)]
        public_ipv4: Option<String>,
        #[serde(default)]
        public_ipv6: Option<String>,
        #[serde(default)]
        direct_webrtc_port: Option<u16>,
        #[serde(default)]
        direct_ready: bool,
    },
    /// 服务端向输出端中转观众的 WebRTC WHEP Offer（用于网页直连输出端）。
    WhepOffer {
        request_id: String,
        offer_sdp: String,
    },
    /// 输出端向服务端回传的 WebRTC WHEP Answer。
    WhepAnswer {
        request_id: String,
        #[serde(default)]
        answer_sdp: Option<String>,
        #[serde(default)]
        error: Option<String>,
    },
    /// 结束当前直播会话。
    StopLive,
    /// 双向实时直播间评论（观众 -> 博主悬浮窗 / 博主 -> 直播间观众）。
    LiveChat {
        username: String,
        content: String,
        #[serde(default)]
        ts: i64,
    },
    /// 服务端向控制端推送的直播状态与实时观看人数。
    LiveStatus {
        active: bool,
        viewers: usize,
        #[serde(default)]
        title: String,
    },
}
