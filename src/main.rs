//! Sanctuary Core 二进制入口。
//!
//! 全部核心模块与服务启动流程均由库 crate [`sanctuary_core`] 提供，
//! 便于集成测试、Fork 二次开发以及自动生成完整的 `rustdoc` 文档。

#[tokio::main]
async fn main() {
    sanctuary_core::run().await;
}
