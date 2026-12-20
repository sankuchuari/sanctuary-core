//! Sanctuary Core 二进制入口。
//!
//! 全部核心模块与服务启动流程均由库 crate [`sanctuary_core`] 提供，
//! 便于集成测试、Fork 二次开发以及自动生成完整的 `rustdoc` 文档。

fn main() {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);

    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(cpus.max(2))
        .max_blocking_threads((cpus * 8).clamp(32, 128))
        .thread_name("sanctuary-worker")
        .enable_all()
        .build()
        .expect("初始化 Tokio 多线程运行时失败")
        .block_on(sanctuary_core::run());
}
