## 变更说明

<!-- 简要说明本次 PR 解决的问题、实现思路或新增的能力 -->

## 变更类型

- [ ] Bug 修复（`fix`）
- [ ] 新功能（`feat`）
- [ ] 重构 / 性能优化（`refactor` / `perf`）
- [ ] 测试补充（`test`）
- [ ] 文档 / 模板 / CI 维护（`docs` / `ci` / `chore`）

## 关联 Issue

- Closes #

## 本地测试检查（对应 `CONTRIBUTING.md` 第 2 节）

提交前请确认以下本地命令均已通过且无告警（与 `.github/workflows/ci.yml` 门禁保持一致）：

- [ ] `cargo test -p sanctuary-style` 通过
- [ ] `cargo check --workspace --all-targets` 与 `cargo test --workspace` 通过（如涉及新逻辑或边界修复已补充单元测试）
- [ ] `cargo check --no-default-features --all-targets` 与 `cargo test --no-default-features` 通过
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items` 零告警通过
- [ ] （如改动样式包或前端脚本）`node --check` 检查通过，且符合 `docs/THEME_CONTRACT.md` 契约
- [ ] （如改动安装包、打包脚本或 OpenWrt 适配）已按需验证 `cargo make deploy` / `cargo make openwrt`

## 依赖、补丁与安全检查（对应 `CONTRIBUTING.md` 第 5 节）

- [ ] 未提交任何 `setting.json`、证书私钥、SQLite 数据库文件、个人媒体目录或运行日志
- [ ] 本次 PR **不涉及** `Cargo.toml` 依赖变更或 `patches/` 修改（如涉及，请取消勾选此项并完成下方检查）
- [ ] （如涉及依赖/补丁变更）已阅读 `docs/DEPENDENCIES.md`，并在下方补充兼容性验证说明
- [ ] （如涉及依赖/补丁变更）新增/升级依赖优先采用纯 Rust 实现，未破坏 `musl` 静态交叉编译或显著增大二进制体积
- [ ] （如修改了 `patches/webrtc-ice` 或锁定版本依赖）已同步更新 `docs/DEPENDENCIES.md`

## 依赖 / 补丁兼容性验证说明（如适用）

<!-- 如修改了 Cargo.toml / Cargo.lock / patches/，请简述变更原因与平台兼容性验证结果 -->
