//! 直播引擎宿主运行时钩子（日志、端口、推流密钥、FFmpeg 查找与公网地址探测）。

use serde::{Deserialize, Serialize};
use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
};

/// 公网 IPv4 / IPv6 探测结果摘要。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LivePublicNet {
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
}

impl LivePublicNet {
    /// 生成便于日志展示的简短公网地址摘要。
    pub fn summary(&self) -> String {
        format!(
            "IPv4={}, IPv6={}",
            self.ipv4.as_deref().unwrap_or("未检测到"),
            self.ipv6.as_deref().unwrap_or("未检测到"),
        )
    }
}

/// 宿主程序向 `sanctuary-live` 提供的运行时配置与回调接口。
///
/// 通过该 trait，`sanctuary-live` 无需依赖主站的配置、日志或网络探测模块即可独立编译与测试。
pub trait LiveRuntimeHooks: Send + Sync {
    /// 输出普通运行日志。
    fn log_info(&self, msg: String);

    /// 输出告警日志。
    fn log_warn(&self, msg: String);

    /// 主站 HTTP/WebSocket 监听端口（用于源站兜底流状态展示）。
    fn server_port(&self) -> u16;

    /// RTMP 1.0 推流监听端口（`0` 表示禁用）。
    fn rtmp_port(&self) -> u16;

    /// SRT v5 推流监听端口（`0` 表示禁用）。
    fn srt_port(&self) -> u16;

    /// 是否开启 IPv6 双栈监听。
    fn enable_ipv6(&self) -> bool;

    /// 推流鉴权密钥（为空时允许任意密钥）。
    fn stream_key(&self) -> String;

    /// 查找本地 `ffmpeg` 可执行文件路径。
    fn find_ffmpeg(&self) -> Option<PathBuf>;

    /// 异步探测服务端公网 IPv4 / IPv6 地址。
    fn detect_public_net(&self) -> Pin<Box<dyn Future<Output = LivePublicNet> + Send + '_>>;
}

/// 默认独立运行时钩子（适用于单测或独立集成场景）。
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultLiveHooks;

impl LiveRuntimeHooks for DefaultLiveHooks {
    fn log_info(&self, msg: String) {
        let _ = msg;
    }

    fn log_warn(&self, msg: String) {
        let _ = msg;
    }

    fn server_port(&self) -> u16 {
        30087
    }

    fn rtmp_port(&self) -> u16 {
        1935
    }

    fn srt_port(&self) -> u16 {
        9000
    }

    fn enable_ipv6(&self) -> bool {
        true
    }

    fn stream_key(&self) -> String {
        String::new()
    }

    fn find_ffmpeg(&self) -> Option<PathBuf> {
        let bin = if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        };
        let path_var = std::env::var_os("PATH")?;
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(bin);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }

    fn detect_public_net(&self) -> Pin<Box<dyn Future<Output = LivePublicNet> + Send + '_>> {
        Box::pin(async { LivePublicNet::default() })
    }
}

/// 构造无控制台黑框的后台异步子进程命令（Windows 自动附加 `CREATE_NO_WINDOW`）。
pub(crate) fn new_background_tokio_command(program: &Path) -> tokio::process::Command {
    let cmd = tokio::process::Command::new(program);
    #[cfg(windows)]
    let mut cmd = cmd;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}
