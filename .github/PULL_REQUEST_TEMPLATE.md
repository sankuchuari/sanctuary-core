## 变更说明

简要说明本次 PR 解决的问题或新增的能力。

## 关联 Issue

- Closes #

## 自检清单

- [ ] `cargo check --all-targets` 通过
- [ ] `cargo test` 全部通过（如涉及新逻辑已补充测试）
- [ ] `cargo check --no-default-features` 通过
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --document-private-items` 零告警通过
- [ ] 未提交任何 `setting.json`、私钥、数据库或运行日志
- [ ] 若修改了依赖或 `patches/webrtc-ice`，已同步更新 `docs/DEPENDENCIES.md`
