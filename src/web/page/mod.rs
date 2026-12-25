//! # 页面服务端渲染（SSR）模块
//!
//! 按网页实际页面与共享组件拆分组织，便于 Fork 开发者增减页面与自定义视觉样式：
//!
//! ## 共享渲染层
//! - `shell`：全站 Material 3 外壳（顶栏、导航、SEO、全局弹窗）
//! - `cards`：说说卡片、动态卡片、日志预览卡片、媒体网格与评论区
//! - `markdown`：服务端 Markdown / Front-Matter / 目录大纲渲染器
//! - `common`：时间格式化、HTML 转义、媒体代理 URL 与鉴权工具
//!
//! ## 公开与编辑页面
//! - `home`：首页（`/`）、信息流分页（`/api/home_feed`）、动态详情（`/activity/:id`）
//! - `moments`：说说时间线（`/moments`）与分页（`/api/moments`）
//! - `logs`：日志列表（`/logs`）与日志详情（`/log/:id`）
//! - `albums`：相册画廊（`/albums`）与相册详情（`/album/:id`）
//! - `ama`：匿名问答箱（`/ama`）
//! - `guestbook`：访客留言板（`/guestbook`）
//! - `login`：登录 / 注册 / 个人设置（`/login`）
//! - `live`：实时直播间（`/live`）
//! - `edit_moments` / `edit_diaries` / `edit_albums`：博主内容编辑页
//!
//! ## 可迁移样式组件包（`styles/<name>.style/`，默认 `Material-Design-3.style`）
//! - `manifest.json`：样式包元信息、模块顺序、背景图与动效开关
//! - `styles/base.css`：整体渲染样式（Material 3 色相变量、布局、组件、播放器、开屏）
//! - `styles/background.css` + `scripts/background.js`：背景图层与动态几何画布
//! - `styles/cards.css`：说说卡片（含 7 套主题皮肤）、M3 卡片、AMA 瀑布流与日志卡片样式
//! - `styles/cursor.css` + `scripts/cursor.js`：桌面端自定义光标样式与跟随动效
//! - `scripts/core.js`：点赞/评论、PJAX 导航、灯箱、主题色相与音乐播放器交互
//! - `backgrounds/`：网页静态背景图摆放目录

mod albums;
mod ama;
mod cards;
mod common;
mod edit_albums;
mod edit_diaries;
mod edit_moments;
mod guestbook;
mod home;
mod live;
mod login;
mod logs;
mod markdown;
mod moments;
mod shell;

pub use albums::{album_detail_page, albums_page};
pub use ama::ama_page;
pub(crate) use common::is_owner_logged_in;
pub use edit_albums::edit_albums_page;
pub use edit_diaries::{edit_diaries_page, render_edit_diaries_page};
pub use edit_moments::edit_moments_page;
pub use guestbook::guestbook_page;
pub use home::{FeedPageQuery, activity_detail_page, api_home_feed, index_page};
pub use live::live_page;
pub use login::login_page;
pub use logs::{log_detail_page, logs_page};
pub use moments::{api_moments_page, moments_page};

/// 返回当前激活 `.style` 样式组件包拼装压缩后的全站 CSS 静态资源：`(内容哈希, CSS 正文)`。
pub fn shell_css_asset() -> (&'static str, &'static str) {
    crate::web::style_pack::active_css_asset()
}

/// 返回当前激活 `.style` 样式组件包拼装压缩后的全站 JS 静态资源：`(内容哈希, JS 正文)`。
pub fn shell_js_asset() -> (&'static str, &'static str) {
    crate::web::style_pack::active_js_asset()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_css_and_js_assets_assemble_all_modules() {
        let (css_hash, css) = shell_css_asset();
        assert_eq!(css_hash.len(), 32);
        assert!(css.contains("--brand-hue"));
        assert!(css.contains("#bgTrianglesCanvas"));
        assert!(css.contains(".qz-moment-card"));
        assert!(css.contains(".qz-style-sakura"));
        assert!(css.contains("#sanctuaryCursorDot"));

        let (js_hash, js) = shell_js_asset();
        assert_eq!(js_hash.len(), 32);
        assert!(js.contains("bgTrianglesCanvas"));
        assert!(js.contains("sanctuaryCursorDot"));
        assert!(js.contains("pjaxNavigate"));
    }
}
