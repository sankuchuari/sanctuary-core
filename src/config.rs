use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tokio::fs;

pub const ZONE_SOURCE_DIR: &str = "zone_source";
pub const SERVER_HOST: &str = "0.0.0.0";
pub const SERVER_PORT: u16 = 3000;
/// 访客资源目录与主人专属资源目录
pub const USER_SOURCE_DIR: &str = "user_sorce";
pub const OWNER_SOURCE_DIR: &str = "owner_source";
pub const ZONE_SETTING_FILE: &str = "zone_setting.toml";

/// 博主专属鉴权请求头与密钥
pub const OWNER_HEADER: &str = "X-Owner-Secret";
pub const OWNER_SECRET: &str = "sanku-local-dev-secret";

pub fn bind_addr() -> String {
    format!("{}:{}", SERVER_HOST, SERVER_PORT)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SocialLink {
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ZoneSetting {
    #[serde(default)]
    pub blog_name: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub avatar: String,
    #[serde(default)]
    pub badge: String,
    #[serde(default)]
    pub bio: String,
    #[serde(default)]
    pub intro_md: String,
    #[serde(default)]
    pub socials: Vec<SocialLink>,
}

impl ZoneSetting {
    /// 判断主人是否尚未填写任何个人信息
    #[allow(dead_code)]
    pub fn is_unconfigured(&self) -> bool {
        self.nickname.trim().is_empty()
            && self.bio.trim().is_empty()
            && self.avatar.trim().is_empty()
            && self.socials.is_empty()
            && self.intro_md.trim().is_empty()
    }

    pub fn display_blog_name(&self) -> &str {
        if self.blog_name.trim().is_empty() {
            "Sanctuary"
        } else {
            self.blog_name.trim()
        }
    }

    pub fn display_owner_name(&self) -> &str {
        if self.nickname.trim().is_empty() {
            "博主"
        } else {
            self.nickname.trim()
        }
    }
}

pub fn zone_setting_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(OWNER_SOURCE_DIR)
        .join(ZONE_SETTING_FILE)
}

/// 读取 owner_source/zone_setting.toml（不存在时返回默认空配置）
pub async fn load_zone_setting() -> ZoneSetting {
    let path = zone_setting_path();
    match fs::read_to_string(&path).await {
        Ok(content) => match toml::from_str::<ZoneSetting>(&content) {
            Ok(setting) => setting,
            Err(e) => {
                eprintln!("解析 {:?} 失败: {}", path, e);
                ZoneSetting::default()
            }
        },
        Err(e) => {
            eprintln!("读取 {:?} 失败: {}", path, e);
            ZoneSetting::default()
        }
    }
}

/// 将配置写回 owner_source/zone_setting.toml
pub async fn save_zone_setting(setting: &ZoneSetting) -> Result<(), String> {
    fs::create_dir_all(OWNER_SOURCE_DIR)
        .await
        .map_err(|e| e.to_string())?;
    let text = toml::to_string_pretty(setting).map_err(|e| e.to_string())?;
    fs::write(zone_setting_path(), text)
        .await
        .map_err(|e| e.to_string())
}
