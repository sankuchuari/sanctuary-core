//! # 数据持久化模块（`storage`）
//!
//! 采用双 SQLite 数据库分离用户认证与公开内容存储：
//! - [`db`]：用户账号、PBKDF2 密码哈希、会话与访客留言板数据库；
//! - [`content_db`]：说说、日志文章、相册、评论与匿名问答箱数据库。

pub mod content_db;
pub mod db;
