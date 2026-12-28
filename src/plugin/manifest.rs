//! 插件清单（`plugin.toml`）模型、UUIDv7 强身份门禁与四步归并筛选。

use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, HashMap},
};

/// 跨组 `name` 冲突处理策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NameConflictPolicy {
    /// 严格模式：发现不同 `id` 的插件同名时拒绝后者并报错。
    #[default]
    Strict,
    /// 宽松模式：允许同时加载，并以 `name#<id前8位>` 生成展示别名。
    Lenient,
}

/// 语义化版本号（`major.minor.patch` + 可选预发布标记）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre_release: Option<String>,
}

impl SemVer {
    /// 解析标准 SemVer 字符串（如 `"1.2.0"` 或 `"2.0.0-alpha.1"`）。
    pub fn parse(raw: &str) -> Result<Self, String> {
        let s = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
        if s.is_empty() {
            return Err("版本号不能为空".to_string());
        }
        let s = s.split('+').next().unwrap_or(s);
        let (core, pre_release) = match s.split_once('-') {
            Some((c, p)) if !p.is_empty() => (c, Some(p.to_string())),
            Some((_, _)) => return Err(format!("无效预发布版本标记: {raw}")),
            None => (s, None),
        };
        let mut parts = core.split('.');
        let major = parts
            .next()
            .ok_or_else(|| format!("缺少 major 版本号: {raw}"))?
            .parse::<u64>()
            .map_err(|_| format!("无效 major 版本号: {raw}"))?;
        let minor = parts
            .next()
            .ok_or_else(|| format!("缺少 minor 版本号: {raw}"))?
            .parse::<u64>()
            .map_err(|_| format!("无效 minor 版本号: {raw}"))?;
        let patch = parts
            .next()
            .ok_or_else(|| format!("缺少 patch 版本号: {raw}"))?
            .parse::<u64>()
            .map_err(|_| format!("无效 patch 版本号: {raw}"))?;
        if parts.next().is_some() {
            return Err(format!("版本号段数过多: {raw}"));
        }
        Ok(Self {
            major,
            minor,
            patch,
            pre_release,
        })
    }

    /// 简易兼容检查（支持 `^x.y`、`^x.y.z`、`>=x.y.z` 与精确匹配）。
    pub fn matches_req(&self, req: &str) -> bool {
        let r = req.trim();
        if r.is_empty() || r == "*" {
            return true;
        }
        if let Some(rest) = r.strip_prefix('^') {
            let normalized = if rest.matches('.').count() == 1 {
                format!("{rest}.0")
            } else {
                rest.to_string()
            };
            let Ok(min) = SemVer::parse(&normalized) else {
                return false;
            };
            if min.major > 0 {
                let same_major = self.major == min.major;
                let core_ok =
                    (self.major, self.minor, self.patch) >= (min.major, min.minor, min.patch);
                return same_major && (self >= &min || (min.pre_release.is_none() && core_ok));
            }
            if min.minor > 0 {
                return self.major == 0 && self.minor == min.minor && self >= &min;
            }
            return self.major == 0 && self.minor == 0 && self.patch == min.patch && self >= &min;
        }
        if let Some(rest) = r.strip_prefix(">=") {
            return SemVer::parse(rest).map(|m| self >= &m).unwrap_or(false);
        }
        let normalized = if r.matches('.').count() == 1 {
            format!("{r}.0")
        } else {
            r.to_string()
        };
        SemVer::parse(&normalized)
            .map(|exact| self == &exact)
            .unwrap_or(false)
    }
}

fn compare_pre_release(a: &str, b: &str) -> Ordering {
    let mut ia = a.split('.');
    let mut ib = b.split('.');
    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(pa), Some(pb)) => {
                if pa == pb {
                    continue;
                }
                match (pa.parse::<u64>(), pb.parse::<u64>()) {
                    (Ok(na), Ok(nb)) => return na.cmp(&nb),
                    (Ok(_), Err(_)) => return Ordering::Less,
                    (Err(_), Ok(_)) => return Ordering::Greater,
                    (Err(_), Err(_)) => return pa.cmp(pb),
                }
            }
        }
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre_release, &other.pre_release) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_pre_release(a, b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// 严格校验字符串是否为合法 RFC 9562 **UUIDv7**（版本位为 `7`，变体位为 `8|9|a|b`）。
pub fn is_valid_uuidv7(raw: &str) -> bool {
    let parsed = match uuid::Uuid::parse_str(raw.trim()) {
        Ok(u) => u,
        Err(_) => return false,
    };
    let bytes = parsed.as_bytes();
    let version = bytes[6] >> 4;
    let variant_bits = bytes[8] >> 6;
    version == 7 && variant_bits == 0b10
}

/// 比较两个合法 UUIDv7 字符串（字典序等价于内嵌毫秒时间戳与随机位顺序）。
pub fn compare_uuidv7(a: &str, b: &str) -> Option<Ordering> {
    let ua = uuid::Uuid::parse_str(a.trim()).ok()?;
    let ub = uuid::Uuid::parse_str(b.trim()).ok()?;
    Some(ua.as_bytes().cmp(ub.as_bytes()))
}

/// 前置插件依赖声明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDependency {
    pub id: String,
    pub version_req: String,
    #[serde(default)]
    pub name: Option<String>,
}

/// 插件声明的定时/手动/重扫任务元数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginTaskSpec {
    pub task_id: String,
    pub kind: String,
    #[serde(default)]
    pub interval_secs: u64,
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_timeout_secs() -> u64 {
    120
}

fn default_true() -> bool {
    true
}

/// 插件清单（对应 `plugins/<dir>/plugin.toml`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginManifest {
    /// 插件永久主标识（强制 UUIDv7）。
    pub id: String,
    /// 作者/命名空间标识（用于防模板抄袭与冲突检测）。
    pub author: String,
    /// 展示名。
    pub name: String,
    /// 语义化版本号。
    pub version: String,
    /// 兼容的宿主插件 API 范围（如 `"^2.0"`）。
    pub api_version: String,
    /// 可选构建标识（UUIDv7，用于同版本新旧兜底比较）。
    #[serde(default)]
    pub build_uuid: Option<String>,
    /// 可选前置插件依赖列表。
    #[serde(default)]
    pub requires_plugins: Vec<PluginDependency>,
    /// 声明可写入的标准数据类型（`moment` / `diary` / `album`）。
    #[serde(default)]
    pub ingest_types: Vec<String>,
    /// 声明申请的宿主能力权限（如 `http-client`、`cdp-browser`、`media-ingest`、`kv-state`、`content-sink`）。
    #[serde(default)]
    pub permissions: Vec<String>,
    /// `http-client` 允许访问的域名白名单（支持精确域名或 `*.example.com`）。
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    /// 可选 `plugin.wasm` 的预期 SHA-256 十六进制摘要（用于二级完整性门禁校验）。
    #[serde(default)]
    pub sha256: Option<String>,
    /// 声明注册的后台事务。
    #[serde(default)]
    pub tasks: Vec<PluginTaskSpec>,
    /// 可选 JSON Schema（用于「设置 → 插件配置」渲染配置表单）。
    #[serde(default)]
    pub config_schema: Option<serde_json::Value>,
}

impl PluginManifest {
    /// 执行第一级清单结构与 UUIDv7 身份校验。
    pub fn validate(&self, host_api_version: &str) -> Result<(), String> {
        if !is_valid_uuidv7(&self.id) {
            return Err(format!("插件 id 非合法 UUIDv7: {}", self.id));
        }
        if self.author.trim().is_empty() {
            return Err(format!("插件 {} 缺少 author 命名空间", self.id));
        }
        if self.name.trim().is_empty() {
            return Err(format!("插件 {} 缺少 name", self.id));
        }
        let _ = SemVer::parse(&self.version)?;
        let host_ver = SemVer::parse(host_api_version)?;
        if !host_ver.matches_req(&self.api_version) {
            return Err(format!(
                "插件 {}({}) 要求宿主 API {}，当前宿主为 {}",
                self.name, self.id, self.api_version, host_api_version
            ));
        }
        if let Some(build_id) = &self.build_uuid
            && !is_valid_uuidv7(build_id)
        {
            return Err(format!(
                "插件 {} 的 build_uuid 非合法 UUIDv7: {}",
                self.name, build_id
            ));
        }
        for dep in &self.requires_plugins {
            if !is_valid_uuidv7(&dep.id) {
                return Err(format!(
                    "插件 {} 的前置依赖 id 非合法 UUIDv7: {}",
                    self.name, dep.id
                ));
            }
        }
        Ok(())
    }
}

/// 归并筛选后的插件候选结果。
#[derive(Debug, Clone)]
pub struct ResolvedPlugin {
    pub manifest: PluginManifest,
    /// 实际展示名（宽松模式下若跨 ID 撞名会附加 `#<id前8位>`）。
    pub resolved_name: String,
}

/// 归并筛选结果（按依赖拓扑顺序排列的胜出插件 + 被隔离拒绝的候选原因）。
#[derive(Debug, Default)]
pub struct MergeReport {
    pub accepted: Vec<ResolvedPlugin>,
    pub rejected: Vec<(String, String)>,
}

/// 对扫描到的插件候选清单执行四步归并筛选：
/// 1. 按 `id`（UUIDv7）分组并校验同组 `author` 一致性（防模板抄袭抢占）；
/// 2. 同组比较 SemVer `version`，相同时用 UUIDv7 `build_uuid` 兜底留新弃旧；
/// 3. 跨组检查 `name` 冲突（支持 `Strict` / `Lenient`）；
/// 4. 校验 `requires_plugins` 依赖满足度并执行拓扑排序与环检测。
pub fn merge_and_deduplicate_manifests(
    candidates: Vec<PluginManifest>,
    host_api_version: &str,
    name_policy: NameConflictPolicy,
) -> MergeReport {
    let mut report = MergeReport::default();
    let mut groups: BTreeMap<String, Vec<PluginManifest>> = BTreeMap::new();

    for manifest in candidates {
        if let Err(err) = manifest.validate(host_api_version) {
            report.rejected.push((manifest.id, err));
            continue;
        }
        groups
            .entry(manifest.id.to_ascii_lowercase())
            .or_default()
            .push(manifest);
    }

    // 第 1、2 步：同 ID author 绑定校验 + 版本/build_uuid 择优
    let mut winners: BTreeMap<String, PluginManifest> = BTreeMap::new();
    for (id, mut group) in groups {
        let first_author = group[0].author.trim().to_string();
        if group.iter().any(|m| m.author.trim() != first_author) {
            report.rejected.push((
                id,
                "同 id 候选包的 author 不一致，判定为模板复制未改 id，已拒绝加载整组".to_string(),
            ));
            continue;
        }
        group.sort_by(|a, b| {
            let va = SemVer::parse(&a.version).ok();
            let vb = SemVer::parse(&b.version).ok();
            match (va, vb) {
                (Some(va), Some(vb)) => vb.cmp(&va),
                _ => Ordering::Equal,
            }
            .then_with(|| match (&a.build_uuid, &b.build_uuid) {
                (Some(ba), Some(bb)) => compare_uuidv7(bb, ba).unwrap_or(Ordering::Equal),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            })
        });
        winners.insert(id, group.remove(0));
    }

    // 第 3 步：跨 ID 名称冲突检测
    let mut name_owner: HashMap<String, String> = HashMap::new();
    let mut resolved_names: BTreeMap<String, String> = BTreeMap::new();
    let mut survived: BTreeMap<String, PluginManifest> = BTreeMap::new();

    for (id, manifest) in winners {
        let name_key = manifest.name.trim().to_ascii_lowercase();
        if let Some(existing_id) = name_owner.get(&name_key) {
            match name_policy {
                NameConflictPolicy::Strict => {
                    report.rejected.push((
                        id,
                        format!(
                            "插件名称 '{}' 与已加载插件 {} 冲突（严格模式）",
                            manifest.name, existing_id
                        ),
                    ));
                    continue;
                }
                NameConflictPolicy::Lenient => {
                    let short = &id[..8.min(id.len())];
                    resolved_names.insert(id.clone(), format!("{}#{}", manifest.name, short));
                }
            }
        } else {
            name_owner.insert(name_key, id.clone());
            resolved_names.insert(id.clone(), manifest.name.clone());
        }
        survived.insert(id, manifest);
    }

    // 第 4 步：校验前置依赖满足度并执行拓扑排序（含环检测）
    let mut dep_ok = BTreeSet::new();
    for (id, manifest) in &survived {
        let mut missing_reason = None;
        for dep in &manifest.requires_plugins {
            let dep_id = dep.id.to_ascii_lowercase();
            match survived.get(&dep_id) {
                None => {
                    missing_reason = Some(format!("缺少前置插件 {}", dep.id));
                    break;
                }
                Some(target) => {
                    let target_ver = match SemVer::parse(&target.version) {
                        Ok(v) => v,
                        Err(e) => {
                            missing_reason = Some(e);
                            break;
                        }
                    };
                    if !target_ver.matches_req(&dep.version_req) {
                        missing_reason = Some(format!(
                            "前置插件 {} 版本 {} 不满足要求 {}",
                            dep.id, target.version, dep.version_req
                        ));
                        break;
                    }
                }
            }
        }
        if let Some(reason) = missing_reason {
            report.rejected.push((id.clone(), reason));
        } else {
            dep_ok.insert(id.clone());
        }
    }

    let mut visited = BTreeSet::new();
    let mut visiting = BTreeSet::new();
    let mut order = Vec::new();
    let mut cycle_ids = BTreeSet::new();

    fn visit(
        id: &str,
        survived: &BTreeMap<String, PluginManifest>,
        dep_ok: &BTreeSet<String>,
        visited: &mut BTreeSet<String>,
        visiting: &mut BTreeSet<String>,
        cycle_ids: &mut BTreeSet<String>,
        order: &mut Vec<String>,
    ) -> bool {
        if visited.contains(id) {
            return true;
        }
        if visiting.contains(id) {
            cycle_ids.insert(id.to_string());
            return false;
        }
        if !dep_ok.contains(id) {
            return false;
        }
        visiting.insert(id.to_string());
        if let Some(m) = survived.get(id) {
            for dep in &m.requires_plugins {
                let dep_id = dep.id.to_ascii_lowercase();
                if !visit(
                    &dep_id, survived, dep_ok, visited, visiting, cycle_ids, order,
                ) {
                    cycle_ids.insert(id.to_string());
                    visiting.remove(id);
                    return false;
                }
            }
        }
        visiting.remove(id);
        visited.insert(id.to_string());
        order.push(id.to_string());
        true
    }

    let keys: Vec<String> = dep_ok.iter().cloned().collect();
    for id in keys {
        visit(
            &id,
            &survived,
            &dep_ok,
            &mut visited,
            &mut visiting,
            &mut cycle_ids,
            &mut order,
        );
    }

    for cid in cycle_ids {
        report
            .rejected
            .push((cid, "检测到循环依赖或前置依赖不可用".to_string()));
    }

    for id in order {
        if let Some(manifest) = survived.remove(&id) {
            let resolved_name = resolved_names
                .remove(&id)
                .unwrap_or_else(|| manifest.name.clone());
            report.accepted.push(ResolvedPlugin {
                manifest,
                resolved_name,
            });
        }
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest(id: &str, author: &str, name: &str, version: &str) -> PluginManifest {
        PluginManifest {
            id: id.to_string(),
            author: author.to_string(),
            name: name.to_string(),
            version: version.to_string(),
            api_version: "^2.0".to_string(),
            build_uuid: None,
            requires_plugins: vec![],
            ingest_types: vec!["moment".to_string()],
            permissions: vec!["kv-state".to_string(), "content-sink".to_string()],
            allowed_domains: vec![],
            sha256: None,
            tasks: vec![],
            config_schema: None,
        }
    }

    #[test]
    fn uuidv7_validation_rejects_v4_and_invalid_strings() {
        assert!(is_valid_uuidv7("0194f2a8-7c3e-7b12-8a4f-9c2d1e5b6a01"));
        assert!(!is_valid_uuidv7("550e8400-e29b-41d4-a716-446655440000")); // UUIDv4
        assert!(!is_valid_uuidv7("not-a-uuid"));
    }

    #[test]
    fn merge_deduplicates_versions_blocks_author_spoofing_and_sorts_dependencies() {
        let id_base = "0194f2a8-7c3e-7b12-8a4f-9c2d1e5b6a01";
        let id_child = "0194f2a8-7c3e-7b12-8a4f-9c2d1e5b6a02";
        let id_spoof = "0194f2a8-7c3e-7b12-8a4f-9c2d1e5b6a03";

        let base_old = sample_manifest(id_base, "sankuchuari", "base", "1.0.0");
        let base_new = sample_manifest(id_base, "sankuchuari", "base", "1.2.0");
        let mut child = sample_manifest(id_child, "sankuchuari", "child", "0.5.0");
        child.requires_plugins.push(PluginDependency {
            id: id_base.to_string(),
            version_req: "^1.1".to_string(),
            name: Some("base".to_string()),
        });
        let spoof_a = sample_manifest(id_spoof, "alice", "spoof", "1.0.0");
        let spoof_b = sample_manifest(id_spoof, "mallory", "spoof", "9.9.9");

        let report = merge_and_deduplicate_manifests(
            vec![child, base_old, base_new, spoof_a, spoof_b],
            "2.0.0-alpha.1",
            NameConflictPolicy::Strict,
        );
        assert_eq!(report.accepted.len(), 2);
        assert_eq!(report.accepted[0].manifest.id, id_base);
        assert_eq!(report.accepted[0].manifest.version, "1.2.0");
        assert_eq!(report.accepted[1].manifest.id, id_child);
        assert_eq!(report.rejected.len(), 1);
        assert_eq!(report.rejected[0].0, id_spoof);
    }

    #[test]
    fn merge_detects_name_conflict_modes_and_build_uuid_tie_break() {
        let id_a = "0194f2a8-7c3e-7b12-8a4f-9c2d1e5b6a10";
        let id_b = "0194f2a8-7c3e-7b12-8a4f-9c2d1e5b6a11";

        let mut a_old = sample_manifest(id_a, "dev1", "sync", "1.0.0");
        a_old.build_uuid = Some("0194f2a8-0001-7000-8000-000000000001".to_string());
        let mut a_new = sample_manifest(id_a, "dev1", "sync", "1.0.0");
        a_new.build_uuid = Some("0194f2a8-0002-7000-8000-000000000001".to_string());
        let b_same_name = sample_manifest(id_b, "dev2", "sync", "1.0.0");

        let strict = merge_and_deduplicate_manifests(
            vec![a_old.clone(), a_new.clone(), b_same_name.clone()],
            "2.0.0",
            NameConflictPolicy::Strict,
        );
        assert_eq!(strict.accepted.len(), 1);
        assert_eq!(
            strict.accepted[0].manifest.build_uuid.as_deref(),
            Some("0194f2a8-0002-7000-8000-000000000001")
        );
        assert_eq!(strict.rejected.len(), 1);

        let lenient = merge_and_deduplicate_manifests(
            vec![a_old, a_new, b_same_name],
            "2.0.0",
            NameConflictPolicy::Lenient,
        );
        assert_eq!(lenient.accepted.len(), 2);
        assert!(lenient.accepted[1].resolved_name.starts_with("sync#"));
    }

    #[test]
    fn semver_pre_release_numeric_ordering_and_caret_zero_zero() {
        let a2 = SemVer::parse("2.0.0-alpha.2").unwrap();
        let a10 = SemVer::parse("2.0.0-alpha.10").unwrap();
        assert!(a10 > a2);

        let v003 = SemVer::parse("0.0.3").unwrap();
        let v004 = SemVer::parse("0.0.4").unwrap();
        assert!(v003.matches_req("^0.0.3"));
        assert!(!v004.matches_req("^0.0.3"));
    }
}
