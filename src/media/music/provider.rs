//! 音乐曲库标准扩展接口（`MusicProvider` Trait + `MusicRegistry` 注册中心）。
//!
//! 参考 [`crate::sync::provider::SyncProvider`] 的设计形态，将曲库列表、封面提取与音频流定位
//! 从本地文件系统实现中抽象出来，便于后续扩展 WebDAV、对象存储或外部音乐源，同时保持
//! 1.x 现有配置与 `/api/music/*` HTTP 路由 100% 向后兼容。

use serde::Serialize;
use std::{future::Future, path::PathBuf, pin::Pin, sync::Arc};

use super::{MusicTrack, metadata, music_dir, sync_music_list};

/// 异步音乐源接口返回类型别名（无额外外部 crate 依赖）。
pub type MusicFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 音乐源元信息快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MusicProviderInfo {
    pub id: &'static str,
    pub display_name: &'static str,
    pub enabled: bool,
}

/// 音乐曲库提供者标准接口。
pub trait MusicProvider: Send + Sync {
    /// 稳定唯一的提供者标识（如 `"local"`）。
    fn id(&self) -> &'static str;

    /// 面向用户与日志的展示名称。
    fn display_name(&self) -> &'static str;

    /// 当前环境下该音乐源是否启用。
    fn is_enabled(&self) -> bool;

    /// 返回当前可用的全部音轨列表。
    fn list_tracks(&self) -> MusicFuture<'_, Vec<MusicTrack>>;

    /// 读取指定音轨的内嵌封面（返回 `(mime, bytes)`）。
    fn read_cover<'a>(
        &'a self,
        filename: &'a str,
    ) -> MusicFuture<'a, Option<(&'static str, Vec<u8>)>>;

    /// 解析指定音轨对应的本地可读文件路径（若存在）。
    fn resolve_stream_path(&self, filename: &str) -> Option<PathBuf>;
}

/// 音乐提供者注册中心。
#[derive(Default)]
pub struct MusicRegistry {
    providers: Vec<Arc<dyn MusicProvider>>,
}

impl MusicRegistry {
    /// 创建空的音乐提供者注册表。
    pub fn new() -> Self {
        Self {
            providers: Vec::new(),
        }
    }

    /// 注册一个音乐提供者（若同 `id` 已存在则覆盖旧实现）。
    pub fn register<P: MusicProvider + 'static>(&mut self, provider: P) {
        self.register_arc(Arc::new(provider));
    }

    /// 以 `Arc` 形式注册一个音乐提供者。
    pub fn register_arc(&mut self, provider: Arc<dyn MusicProvider>) {
        if let Some(existing) = self.providers.iter_mut().find(|p| p.id() == provider.id()) {
            *existing = provider;
        } else {
            self.providers.push(provider);
        }
    }

    /// 返回当前已注册的所有音乐提供者元信息。
    pub fn list_info(&self) -> Vec<MusicProviderInfo> {
        self.providers
            .iter()
            .map(|p| MusicProviderInfo {
                id: p.id(),
                display_name: p.display_name(),
                enabled: p.is_enabled(),
            })
            .collect()
    }

    /// 按 `id` 查找已注册的音乐提供者。
    pub fn get(&self, id: &str) -> Option<Arc<dyn MusicProvider>> {
        self.providers.iter().find(|p| p.id() == id).cloned()
    }

    /// 聚合所有已启用音乐提供者的音轨列表。
    pub async fn list_all_tracks(&self) -> Vec<MusicTrack> {
        let mut all = Vec::new();
        for provider in &self.providers {
            if provider.is_enabled() {
                all.extend(provider.list_tracks().await);
            }
        }
        all
    }
}

/// 内置本地目录音乐提供者（基于 `zone_source/music/` 与 `list.json`）。
pub struct LocalMusicProvider;

impl MusicProvider for LocalMusicProvider {
    fn id(&self) -> &'static str {
        "local"
    }

    fn display_name(&self) -> &'static str {
        "Local Music Library"
    }

    fn is_enabled(&self) -> bool {
        true
    }

    fn list_tracks(&self) -> MusicFuture<'_, Vec<MusicTrack>> {
        Box::pin(async { sync_music_list().await })
    }

    fn read_cover<'a>(
        &'a self,
        filename: &'a str,
    ) -> MusicFuture<'a, Option<(&'static str, Vec<u8>)>> {
        Box::pin(async move {
            let path = self.resolve_stream_path(filename)?;
            let bytes = tokio::fs::read(&path).await.ok()?;
            let lower = filename.to_lowercase();
            if lower.ends_with(".flac") {
                metadata::parse_flac_meta(&bytes).3
            } else if lower.ends_with(".mp3") {
                metadata::parse_mp3_meta(&bytes).3
            } else {
                None
            }
        })
    }

    fn resolve_stream_path(&self, filename: &str) -> Option<PathBuf> {
        if filename.is_empty()
            || filename.contains("..")
            || filename.contains('/')
            || filename.contains('\\')
        {
            return None;
        }
        Some(music_dir().join(filename))
    }
}

/// 构建默认音乐提供者注册表（内置 [`LocalMusicProvider`]）。
pub fn default_music_registry() -> MusicRegistry {
    let mut reg = MusicRegistry::new();
    reg.register(LocalMusicProvider);
    reg
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockMusicProvider {
        id: &'static str,
        name: &'static str,
        enabled: bool,
        tracks: Vec<MusicTrack>,
    }

    impl MusicProvider for MockMusicProvider {
        fn id(&self) -> &'static str {
            self.id
        }

        fn display_name(&self) -> &'static str {
            self.name
        }

        fn is_enabled(&self) -> bool {
            self.enabled
        }

        fn list_tracks(&self) -> MusicFuture<'_, Vec<MusicTrack>> {
            let out = self.tracks.clone();
            Box::pin(async move { out })
        }

        fn read_cover<'a>(
            &'a self,
            _filename: &'a str,
        ) -> MusicFuture<'a, Option<(&'static str, Vec<u8>)>> {
            Box::pin(async { None })
        }

        fn resolve_stream_path(&self, _filename: &str) -> Option<PathBuf> {
            None
        }
    }

    fn sample_track(name: &str) -> MusicTrack {
        MusicTrack {
            filename: name.to_string(),
            title: name.to_string(),
            artist: "Tester".to_string(),
            duration_sec: 180,
            has_cover: false,
            added_at: 1_700_000_000,
        }
    }

    #[tokio::test]
    async fn registry_aggregates_enabled_providers_and_overwrites_duplicate_id() {
        let mut reg = MusicRegistry::new();
        reg.register(MockMusicProvider {
            id: "a",
            name: "Source A v1",
            enabled: true,
            tracks: vec![sample_track("old.mp3")],
        });
        reg.register(MockMusicProvider {
            id: "a",
            name: "Source A v2",
            enabled: true,
            tracks: vec![sample_track("new.mp3")],
        });
        reg.register(MockMusicProvider {
            id: "b",
            name: "Disabled B",
            enabled: false,
            tracks: vec![sample_track("hidden.mp3")],
        });

        let infos = reg.list_info();
        assert_eq!(infos.len(), 2);
        assert_eq!(infos[0].display_name, "Source A v2");
        assert!(!infos[1].enabled);

        let tracks = reg.list_all_tracks().await;
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].filename, "new.mp3");
    }

    #[test]
    fn local_provider_rejects_path_traversal_filenames() {
        let p = LocalMusicProvider;
        assert!(p.resolve_stream_path("../secret.mp3").is_none());
        assert!(p.resolve_stream_path("sub/a.mp3").is_none());
        assert!(p.resolve_stream_path("sub\\a.mp3").is_none());
        assert!(p.resolve_stream_path("").is_none());
        assert!(p.resolve_stream_path("demo.mp3").is_some());
    }
}
