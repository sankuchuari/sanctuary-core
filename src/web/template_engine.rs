//! # MiniJinja 三层模板引擎与主题设置解析器（`template_engine`）
//!
//! 为 Sanctuary Core v2 提供安全、可覆盖的服务端模板渲染能力：
//! 1. **三级模板查找优先级**：
//!    - Tier 1：当前激活 `.style` 主题包覆盖（`styles/<active>.style/templates/<name>`）
//!    - Tier 2：站点本地用户覆盖（`templates/<name>`）
//!    - Tier 3：编译期内嵌默认模板（`layout.html`、`home.html`、`moments.html`、`diaries.html`）
//! 2. **安全边界**：
//!    - 强制校验相对模板路径（禁止 `..`、绝对路径、反斜杠、隐藏目录段、非法扩展名）
//!    - 逐段检查 `symlink_metadata`，禁止任何符号链接逃逸
//!    - 单模板文件大小硬上限 `512 KiB`
//!    - 默认开启 `AutoEscape::Html`（XSS 防护）
//!    - 自定义模板解析/渲染失败时自动记录日志并回退至内置 Tier 3 模板，确保站点零白屏
//! 3. **`theme.settings` 注入**：
//!    - 从 `StylePackManifest.settings_schema` 提取默认值，并与 `config/theme_settings.json`
//!      中的用户覆盖项合并，作为 `theme.settings` 自动注入所有页面模板上下文。

use minijinja::{AutoEscape, Environment};
use sanctuary_style::StylePackManifest;
use serde::Serialize;
use serde_json::{Map, Value};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 供 MiniJinja 模板 `query(name, params)` 全局函数调用的只读查询解析回调。
pub type QueryResolver =
    Arc<dyn Fn(&str, &Map<String, Value>) -> Result<Value, String> + Send + Sync>;

/// 单模板文件最大允许字节数（512 KiB）。
pub const MAX_TEMPLATE_BYTES: u64 = 512 * 1024;
/// 主题设置覆写文件最大允许字节数（128 KiB）。
pub const MAX_THEME_SETTINGS_BYTES: u64 = 128 * 1024;
/// 单次模板渲染允许消耗的 MiniJinja 最大指令燃料，防止恶意循环或递归宏卡死工作线程。
pub const DEFAULT_TEMPLATE_FUEL: u64 = 100_000;

pub const TEMPLATE_LAYOUT: &str = "layout.html";
pub const TEMPLATE_HOME: &str = "home.html";
pub const TEMPLATE_MOMENTS: &str = "moments.html";
pub const TEMPLATE_DIARIES: &str = "diaries.html";

const BUILTIN_LAYOUT_HTML: &str = include_str!("page/templates/layout.html");
const BUILTIN_HOME_HTML: &str = include_str!("page/templates/home.html");
const BUILTIN_MOMENTS_HTML: &str = include_str!("page/templates/moments.html");
const BUILTIN_DIARIES_HTML: &str = include_str!("page/templates/diaries.html");

/// 模板命中的查找层级。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemplateTier {
    /// Tier 1：当前激活 `.style` 主题包内的 `templates/` 目录。
    StylePack,
    /// Tier 2：运行根目录下的 `templates/` 本地覆盖目录。
    LocalOverride,
    /// Tier 3：编译期内嵌默认模板。
    Builtin,
}

/// 注入到每个模板上下文的 `theme` 对象（含 `theme.settings`）。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ThemeContext {
    pub name: String,
    pub display_name: String,
    pub version: String,
    pub id: Option<String>,
    pub settings: Map<String, Value>,
}

/// `layout.html` 骨架模板视图模型。
#[derive(Debug, Clone, Serialize)]
pub struct LayoutViewModel {
    pub shell_css_hash: String,
    pub shell_js_hash: String,
    pub runtime_js_hash: String,
    pub seo_url: String,
    pub seo_title: String,
    pub seo_desc: String,
    pub seo_site: String,
    pub seo_img: String,
    pub og_type: String,
    pub schema_json: String,
    pub theme_policy_init_script: String,
    pub route: String,
    pub layout: String,
    pub blog_title: String,
    pub right_action_html: String,
    pub body_html: String,
}

/// 博主资料视图模型。
#[derive(Debug, Clone, Serialize)]
pub struct OwnerProfileViewModel {
    pub name: String,
    pub bio: String,
    pub badge: String,
    pub avatar_src: String,
    pub blog_title: String,
}

/// 社交链接结构化项。
#[derive(Debug, Clone, Serialize)]
pub struct SocialLinkViewModel {
    pub name: String,
    pub url: String,
}

/// 首页直播预览状态视图模型。
#[derive(Debug, Clone, Serialize)]
pub struct LivePreviewViewModel {
    pub active: bool,
    pub webrtc: bool,
    pub title: String,
    pub viewers: usize,
    pub stream_url: String,
}

/// `home.html` 首页视图模型。
#[derive(Debug, Clone, Serialize)]
pub struct HomeViewModel {
    pub owner: OwnerProfileViewModel,
    pub socials: Vec<SocialLinkViewModel>,
    pub total_feed: i64,
    pub loaded_feed: i64,
    pub has_more_feed: bool,
    pub guestbook_count: usize,
    pub is_owner: bool,
    pub live: LivePreviewViewModel,
    pub badge_html: String,
    pub socials_block_html: String,
    pub intro_block_html: String,
    pub nav_html: String,
    pub marquee_html: String,
    pub live_entry_slot_html: String,
    pub feed_html: String,
    pub load_more_html: String,
    pub load_more_script_html: String,
    pub modal_html: String,
    pub owner_script_html: String,
    pub fab_html: String,
}

/// 说说时间轴年月分组。
#[derive(Debug, Clone, Serialize)]
pub struct MomentsTimelineGroupViewModel {
    pub year: i64,
    pub months: Vec<u64>,
}

/// `moments.html` 说说页视图模型。
#[derive(Debug, Clone, Serialize)]
pub struct MomentsViewModel {
    pub owner_name: String,
    pub blog_title: String,
    pub has_moments: bool,
    pub total_moments: i64,
    pub loaded_moments: i64,
    pub has_more_moments: bool,
    pub card_style: String,
    pub is_owner: bool,
    pub timeline_groups: Vec<MomentsTimelineGroupViewModel>,
    pub viewer_json: String,
    pub is_owner_js: String,
    pub style_json: String,
    pub nav_html: String,
    pub timeline_html: String,
    pub publisher_html: String,
    pub cards_html: String,
    pub load_more_html: String,
    pub modal_html: String,
    pub owner_script_html: String,
    pub fab_html: String,
}

/// 单篇日志摘要视图模型（供自定义主题遍历渲染）。
#[derive(Debug, Clone, Serialize)]
pub struct DiarySummaryViewModel {
    pub id: i64,
    pub title: String,
    pub summary: String,
    pub tags: Vec<String>,
    pub short_ym: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// `diaries.html` 日志列表页视图模型。
#[derive(Debug, Clone, Serialize)]
pub struct DiariesViewModel {
    pub owner_name: String,
    pub blog_title: String,
    pub has_diaries: bool,
    pub total_diaries: usize,
    pub is_owner: bool,
    pub diaries: Vec<DiarySummaryViewModel>,
    pub nav_html: String,
    pub timeline_items_html: String,
    pub cards_html: String,
    pub fab_html: String,
}

/// 校验模板相对路径是否安全（仅允许 `.html` / `.htm` / `.jinja`，禁止 `..`、绝对路径与隐藏段）。
pub fn is_safe_template_name(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed.starts_with('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.contains(':')
    {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.ends_with(".html") || lower.ends_with(".htm") || lower.ends_with(".jinja")) {
        return false;
    }
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.starts_with('.') {
            return false;
        }
        if !seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return false;
        }
    }
    true
}

/// 安全读取根目录下的模板文件（逐段校验非符号链接、常规文件及大小上限）。
fn read_safe_file_under(root_dir: &Path, rel_path: &str, max_bytes: u64) -> Option<String> {
    let root_meta = std::fs::symlink_metadata(root_dir).ok()?;
    if !root_meta.is_dir() || root_meta.file_type().is_symlink() {
        return None;
    }
    let mut cur = root_dir.to_path_buf();
    let segments: Vec<&str> = rel_path.split('/').collect();
    for (idx, seg) in segments.iter().enumerate() {
        cur.push(seg);
        let meta = std::fs::symlink_metadata(&cur).ok()?;
        if meta.file_type().is_symlink() {
            return None;
        }
        let is_last = idx + 1 == segments.len();
        if is_last {
            if !meta.is_file() || meta.len() > max_bytes {
                return None;
            }
        } else if !meta.is_dir() {
            return None;
        }
    }
    let file = std::fs::File::open(&cur).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > max_bytes {
        return None;
    }
    let mut buf = Vec::with_capacity(meta.len().min(max_bytes) as usize);
    file.take(max_bytes + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > max_bytes {
        return None;
    }
    String::from_utf8(buf).ok()
}

/// 返回编译期内嵌默认模板源码。
pub fn builtin_template_source(name: &str) -> Option<&'static str> {
    match name {
        TEMPLATE_LAYOUT => Some(BUILTIN_LAYOUT_HTML),
        TEMPLATE_HOME => Some(BUILTIN_HOME_HTML),
        TEMPLATE_MOMENTS => Some(BUILTIN_MOMENTS_HTML),
        TEMPLATE_DIARIES => Some(BUILTIN_DIARIES_HTML),
        _ => None,
    }
}

/// 从 `StylePackManifest.settings_schema` 提取默认值映射。
///
/// 支持标准 JSON Schema 对象格式（`{"properties": {"key": {"default": ...}}}`），
/// 同时也兼容扁平键值对默认值对象。
pub fn extract_schema_defaults(schema: Option<&Value>) -> Map<String, Value> {
    let mut defaults = Map::new();
    let Some(Value::Object(root)) = schema else {
        return defaults;
    };
    if let Some(Value::Object(props)) = root.get("properties") {
        for (key, prop_val) in props {
            if let Some(def) = prop_val.as_object().and_then(|o| o.get("default")) {
                defaults.insert(key.clone(), def.clone());
            }
        }
        return defaults;
    }
    for (key, val) in root {
        if matches!(
            key.as_str(),
            "$schema" | "type" | "title" | "description" | "required" | "additionalProperties"
        ) {
            continue;
        }
        defaults.insert(key.clone(), val.clone());
    }
    defaults
}

/// 从 `<base_dir>/config/theme_settings.json` 加载当前主题的用户覆写设置。
fn load_user_theme_settings_overrides(
    base_dir: &Path,
    theme_name: &str,
    theme_id: Option<&str>,
) -> Map<String, Value> {
    let mut out = Map::new();
    let config_dir = base_dir.join("config");
    let Some(raw) =
        read_safe_file_under(&config_dir, "theme_settings.json", MAX_THEME_SETTINGS_BYTES)
    else {
        return out;
    };
    let Ok(Value::Object(root)) = serde_json::from_str::<Value>(&raw) else {
        return out;
    };
    if let Some(Value::Object(by_name)) = root.get(theme_name) {
        for (k, v) in by_name {
            out.insert(k.clone(), v.clone());
        }
    }
    if let Some(id) = theme_id
        && let Some(Value::Object(by_id)) = root.get(id)
    {
        for (k, v) in by_id {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

/// 合并主题清单 `settings_schema` 默认值与用户覆写，生成 `ThemeContext`。
pub fn resolve_theme_context(base_dir: &Path, manifest: &StylePackManifest) -> ThemeContext {
    let mut settings = extract_schema_defaults(manifest.settings_schema.as_ref());
    let overrides =
        load_user_theme_settings_overrides(base_dir, manifest.name.trim(), manifest.id.as_deref());
    for (k, v) in overrides {
        settings.insert(k, v);
    }
    ThemeContext {
        name: manifest.name.clone(),
        display_name: manifest.display_name.clone(),
        version: manifest.version.clone(),
        id: manifest.id.clone(),
        settings,
    }
}

/// 三层 MiniJinja 模板引擎实例。
#[derive(Clone)]
pub struct TemplateEngine {
    base_dir: PathBuf,
    active_style_dir: Option<PathBuf>,
    theme: ThemeContext,
    query_resolver: Option<QueryResolver>,
}

impl std::fmt::Debug for TemplateEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TemplateEngine")
            .field("base_dir", &self.base_dir)
            .field("active_style_dir", &self.active_style_dir)
            .field("theme", &self.theme)
            .field("has_query_resolver", &self.query_resolver.is_some())
            .finish()
    }
}

impl TemplateEngine {
    /// 构造绑定指定运行目录、活跃 `.style` 目录与主题清单的模板引擎。
    pub fn new(
        base_dir: PathBuf,
        active_style_dir: Option<PathBuf>,
        manifest: &StylePackManifest,
    ) -> Self {
        let theme = resolve_theme_context(&base_dir, manifest);
        Self {
            base_dir,
            active_style_dir,
            theme,
            query_resolver: None,
        }
    }

    /// 绑定只读查询解析器，向模板暴露 `query(name, params)` 全局只读函数。
    pub fn with_query_resolver(mut self, resolver: QueryResolver) -> Self {
        self.query_resolver = Some(resolver);
        self
    }

    /// 基于当前全局运行时配置与激活主题构造模板引擎。
    pub fn from_active_runtime() -> Self {
        let base_dir = crate::core::config::app_base_dir();
        let active_style_dir = crate::web::style_pack::active_pack_dir().map(Path::to_path_buf);
        let manifest = crate::web::style_pack::active_manifest();
        Self::new(base_dir, active_style_dir, manifest)
    }

    /// 基于当前全局运行时配置、激活主题与 `AppState` 构造模板引擎，
    /// 自动挂载只读 `DataRegistry` `query()` 解析器（仅走 `content_read_pool`）。
    pub fn from_app_state(
        state: &crate::AppState,
        caller: crate::storage::data_registry::CallerContext,
    ) -> Self {
        let engine = Self::from_active_runtime();
        let registry = state.data_registry.clone();
        let read_pool = state.content_read_pool.clone();
        let resolver: QueryResolver = Arc::new(move |query_id, params| {
            let reg = registry.clone();
            let pool = read_pool.clone();
            let query_id = query_id.to_string();
            let params = params.clone();
            let caller = caller.clone();
            let fut = async move {
                reg.execute_query(&pool, &query_id, &params, &caller)
                    .await
                    .map_err(|e| e.to_string())
            };
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                match handle.runtime_flavor() {
                    tokio::runtime::RuntimeFlavor::MultiThread => {
                        tokio::task::block_in_place(|| handle.block_on(fut))
                    }
                    _ => std::thread::scope(|s| {
                        s.spawn(move || {
                            tokio::runtime::Builder::new_current_thread()
                                .enable_all()
                                .build()
                                .map_err(|e| format!("failed to build template query runtime: {e}"))
                                .and_then(|rt| rt.block_on(fut))
                        })
                        .join()
                        .unwrap_or_else(|_| Err("template query thread panicked".to_string()))
                    }),
                }
            } else {
                Err("query() requires an active Tokio runtime".to_string())
            }
        });
        engine.with_query_resolver(resolver)
    }

    /// 返回当前解析后的主题上下文（含 `theme.settings`）。
    pub fn theme_context(&self) -> &ThemeContext {
        &self.theme
    }

    /// 按 3-tier 优先级查找模板源码：
    /// 1. `<active_style_dir>/templates/<name>`
    /// 2. `<base_dir>/templates/<name>`
    /// 3. 编译期内嵌默认模板
    pub fn resolve_template_source(&self, name: &str) -> Option<(TemplateTier, String)> {
        if !is_safe_template_name(name) {
            return None;
        }
        if let Some(ref style_dir) = self.active_style_dir {
            let style_tpl_root = style_dir.join("templates");
            if let Some(src) = read_safe_file_under(&style_tpl_root, name, MAX_TEMPLATE_BYTES) {
                return Some((TemplateTier::StylePack, src));
            }
        }
        let local_tpl_root = self.base_dir.join("templates");
        if let Some(src) = read_safe_file_under(&local_tpl_root, name, MAX_TEMPLATE_BYTES) {
            return Some((TemplateTier::LocalOverride, src));
        }
        builtin_template_source(name).map(|s| (TemplateTier::Builtin, s.to_string()))
    }

    fn build_context<T: Serialize>(&self, view_model: &T) -> Result<Value, String> {
        let mut ctx = serde_json::to_value(view_model)
            .map_err(|e| format!("failed to serialize template view model: {e}"))?;
        let theme_val = serde_json::to_value(&self.theme)
            .map_err(|e| format!("failed to serialize theme context: {e}"))?;
        if let Value::Object(ref mut map) = ctx {
            map.insert("theme".to_string(), theme_val);
        }
        Ok(ctx)
    }

    fn configure_auto_escape(env: &mut Environment<'_>) {
        env.set_auto_escape_callback(|name| {
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".html") || lower.ends_with(".htm") || lower.ends_with(".jinja") {
                AutoEscape::Html
            } else {
                AutoEscape::None
            }
        });
    }

    fn register_query_global(&self, env: &mut Environment<'_>) {
        let resolver = self.query_resolver.clone();
        env.add_function(
            "query",
            move |name: String,
                  params: Option<minijinja::Value>|
                  -> Result<minijinja::Value, minijinja::Error> {
                let Some(ref cb) = resolver else {
                    return Err(minijinja::Error::new(
                        minijinja::ErrorKind::InvalidOperation,
                        "query() resolver is not configured for this template render",
                    ));
                };
                let param_map = match params {
                    None => Map::new(),
                    Some(v) if v.is_undefined() || v.is_none() => Map::new(),
                    Some(v) => {
                        let json_val = serde_json::to_value(v).map_err(|e| {
                            minijinja::Error::new(
                                minijinja::ErrorKind::InvalidOperation,
                                format!("invalid query() params: {e}"),
                            )
                        })?;
                        match json_val {
                            Value::Object(map) => map,
                            Value::Null => Map::new(),
                            _ => {
                                return Err(minijinja::Error::new(
                                    minijinja::ErrorKind::InvalidOperation,
                                    "query() params must be a mapping/object",
                                ));
                            }
                        }
                    }
                };
                let data = cb(&name, &param_map).map_err(|e| {
                    minijinja::Error::new(minijinja::ErrorKind::InvalidOperation, e)
                })?;
                Ok(minijinja::Value::from_serialize(&data))
            },
        );
    }

    /// 严格按 3-tier 查找并渲染指定模板（若模板语法错误或缺失则返回 `Err`）。
    pub fn render<T: Serialize>(
        &self,
        template_name: &str,
        view_model: &T,
    ) -> Result<String, String> {
        if !is_safe_template_name(template_name) {
            return Err(format!("unsafe template name: {template_name}"));
        }
        let ctx = self.build_context(view_model)?;
        let engine_clone = self.clone();
        let mut env = Environment::new();
        env.set_fuel(Some(DEFAULT_TEMPLATE_FUEL));
        Self::configure_auto_escape(&mut env);
        self.register_query_global(&mut env);
        env.set_loader(move |name| {
            Ok(engine_clone
                .resolve_template_source(name)
                .map(|(_, src)| src))
        });
        let tmpl = env
            .get_template(template_name)
            .map_err(|e| format!("failed to load template `{template_name}`: {e}"))?;
        tmpl.render(ctx)
            .map_err(|e| format!("failed to render template `{template_name}`: {e}"))
    }

    /// 仅使用 Tier 3 内置默认模板渲染（用作自定义模板失败时的安全兜底）。
    fn render_builtin_only<T: Serialize>(
        &self,
        template_name: &str,
        view_model: &T,
    ) -> Result<String, String> {
        let ctx = self.build_context(view_model)?;
        let mut env = Environment::new();
        env.set_fuel(Some(DEFAULT_TEMPLATE_FUEL));
        Self::configure_auto_escape(&mut env);
        self.register_query_global(&mut env);
        env.set_loader(|name| Ok(builtin_template_source(name).map(str::to_string)));
        let tmpl = env
            .get_template(template_name)
            .map_err(|e| format!("failed to load builtin template `{template_name}`: {e}"))?;
        tmpl.render(ctx)
            .map_err(|e| format!("failed to render builtin template `{template_name}`: {e}"))
    }

    /// 按 3-tier 渲染模板；若 Tier 1/2 自定义模板出错，自动记录日志并安全回退至 Tier 3 内置模板。
    pub fn render_with_fallback<T: Serialize>(
        &self,
        template_name: &str,
        view_model: &T,
    ) -> String {
        match self.render(template_name, view_model) {
            Ok(html) => html,
            Err(err) => {
                eprintln!(
                    "[sanctuary-template] 渲染模板 `{template_name}` 失败，已回退至内置默认模板: {err}"
                );
                self.render_builtin_only(template_name, view_model)
                    .unwrap_or_else(|fallback_err| {
                        eprintln!(
                            "[sanctuary-template] 内置模板 `{template_name}` 渲染异常: {fallback_err}"
                        );
                        String::new()
                    })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn make_temp_dir(label: &str) -> PathBuf {
        let n = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "sanctuary_tpl_test_{}_{}_{}",
            label,
            std::process::id(),
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn sample_home_vm() -> HomeViewModel {
        HomeViewModel {
            owner: OwnerProfileViewModel {
                name: "Sanku <script>alert(1)</script>".to_string(),
                bio: "Hello & <b>World</b>".to_string(),
                badge: "Owner".to_string(),
                avatar_src: "/owner_source/avatar.jpg".to_string(),
                blog_title: "Sanctuary".to_string(),
            },
            socials: vec![SocialLinkViewModel {
                name: "GitHub".to_string(),
                url: "/socials/github".to_string(),
            }],
            total_feed: 12,
            loaded_feed: 10,
            has_more_feed: true,
            guestbook_count: 3,
            is_owner: false,
            live: LivePreviewViewModel {
                active: false,
                webrtc: false,
                title: String::new(),
                viewers: 0,
                stream_url: String::new(),
            },
            badge_html: r#"<span class="owner-badge">Owner</span>"#.to_string(),
            socials_block_html: String::new(),
            intro_block_html: String::new(),
            nav_html: r#"<nav class="nav-grid"></nav>"#.to_string(),
            marquee_html: "<div>marquee</div>".to_string(),
            live_entry_slot_html: String::new(),
            feed_html: "<article>feed-item</article>".to_string(),
            load_more_html: String::new(),
            load_more_script_html: String::new(),
            modal_html: String::new(),
            owner_script_html: String::new(),
            fab_html: String::new(),
        }
    }

    #[test]
    fn template_name_validation_rejects_traversal_and_bad_ext() {
        assert!(is_safe_template_name("home.html"));
        assert!(is_safe_template_name("partials/card.html"));
        assert!(is_safe_template_name("custom_view.jinja"));
        assert!(!is_safe_template_name(""));
        assert!(!is_safe_template_name("../secret.html"));
        assert!(!is_safe_template_name("/etc/passwd.html"));
        assert!(!is_safe_template_name("sub\\home.html"));
        assert!(!is_safe_template_name(".hidden.html"));
        assert!(!is_safe_template_name("dir/.hidden/a.html"));
        assert!(!is_safe_template_name("script.js"));
        assert!(!is_safe_template_name("plugin.wasm"));
    }

    #[test]
    fn three_tier_lookup_priority_style_over_local_over_builtin() {
        let base_dir = make_temp_dir("priority");
        let style_dir = base_dir.join("styles").join("Demo.style");
        fs::create_dir_all(style_dir.join("templates")).unwrap();
        fs::create_dir_all(base_dir.join("templates")).unwrap();
        let manifest = StylePackManifest::default();

        // 1) 无磁盘覆盖时命中 Tier 3 Builtin
        let engine = TemplateEngine::new(base_dir.clone(), Some(style_dir.clone()), &manifest);
        let (tier, _) = engine.resolve_template_source(TEMPLATE_HOME).unwrap();
        assert_eq!(tier, TemplateTier::Builtin);

        // 2) 写入本地 templates/home.html 命中 Tier 2 LocalOverride
        fs::write(
            base_dir.join("templates").join("home.html"),
            "<!-- LOCAL_OVERRIDE -->{{ owner.name }}",
        )
        .unwrap();
        let (tier, src) = engine.resolve_template_source(TEMPLATE_HOME).unwrap();
        assert_eq!(tier, TemplateTier::LocalOverride);
        assert!(src.contains("LOCAL_OVERRIDE"));

        // 3) 写入激活主题 styles/Demo.style/templates/home.html 命中 Tier 1 StylePack
        fs::write(
            style_dir.join("templates").join("home.html"),
            "<!-- STYLE_OVERRIDE -->{{ owner.name }}|{{ theme.settings.accent }}",
        )
        .unwrap();
        let (tier, src) = engine.resolve_template_source(TEMPLATE_HOME).unwrap();
        assert_eq!(tier, TemplateTier::StylePack);
        assert!(src.contains("STYLE_OVERRIDE"));

        let _ = fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn theme_settings_merges_schema_defaults_and_user_overrides() {
        let base_dir = make_temp_dir("settings");
        let style_dir = base_dir.join("styles").join("Custom.style");
        fs::create_dir_all(style_dir.join("templates")).unwrap();
        fs::create_dir_all(base_dir.join("config")).unwrap();

        let manifest = StylePackManifest {
            name: "Custom".to_string(),
            settings_schema: Some(serde_json::json!({
                "type": "object",
                "properties": {
                    "hero_title": { "type": "string", "default": "Default Hero" },
                    "columns": { "type": "integer", "default": 2 },
                    "show_clock": { "type": "boolean", "default": true }
                }
            })),
            ..Default::default()
        };

        fs::write(
            base_dir.join("config").join("theme_settings.json"),
            serde_json::json!({
                "Custom": {
                    "hero_title": "User Custom Hero",
                    "columns": 3
                }
            })
            .to_string(),
        )
        .unwrap();

        fs::write(
            style_dir.join("templates").join("home.html"),
            "<div data-cols=\"{{ theme.settings.columns }}\" data-clock=\"{{ theme.settings.show_clock }}\">{{ theme.settings.hero_title }}</div>",
        )
        .unwrap();

        let engine = TemplateEngine::new(base_dir.clone(), Some(style_dir), &manifest);
        let rendered = engine.render(TEMPLATE_HOME, &sample_home_vm()).unwrap();
        assert_eq!(
            rendered,
            "<div data-cols=\"3\" data-clock=\"True\">User Custom Hero</div>"
        );

        let _ = fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn custom_style_overrides_layout_moments_and_diaries_with_theme_settings() {
        let base_dir = make_temp_dir("custom_pages");
        let style_dir = base_dir.join("styles").join("Minimal.style");
        fs::create_dir_all(style_dir.join("templates").join("partials")).unwrap();

        let manifest = StylePackManifest {
            name: "Minimal".to_string(),
            settings_schema: Some(serde_json::json!({
                "properties": {
                    "footer_note": { "type": "string", "default": "Minimal Theme" }
                }
            })),
            ..Default::default()
        };

        fs::write(
            style_dir
                .join("templates")
                .join("partials")
                .join("footer.html"),
            "<footer>{{ theme.settings.footer_note }}</footer>",
        )
        .unwrap();
        fs::write(
            style_dir.join("templates").join("moments.html"),
            "<section data-moments=\"{{ total_moments }}\">{{ owner_name }}</section>{% include 'partials/footer.html' %}",
        )
        .unwrap();
        fs::write(
            style_dir.join("templates").join("diaries.html"),
            "<section data-diaries=\"{{ total_diaries }}\">{% for d in diaries %}<h2>{{ d.title }}</h2>{% endfor %}</section>",
        )
        .unwrap();

        let engine = TemplateEngine::new(base_dir.clone(), Some(style_dir), &manifest);

        let moments_vm = MomentsViewModel {
            owner_name: "Sanku".to_string(),
            blog_title: "Sanctuary".to_string(),
            has_moments: true,
            total_moments: 42,
            loaded_moments: 20,
            has_more_moments: true,
            card_style: "default".to_string(),
            is_owner: false,
            timeline_groups: vec![MomentsTimelineGroupViewModel {
                year: 2026,
                months: vec![12, 11],
            }],
            viewer_json: "\"\"".to_string(),
            is_owner_js: "false".to_string(),
            style_json: "\"default\"".to_string(),
            nav_html: String::new(),
            timeline_html: String::new(),
            publisher_html: String::new(),
            cards_html: String::new(),
            load_more_html: String::new(),
            modal_html: String::new(),
            owner_script_html: String::new(),
            fab_html: String::new(),
        };
        let moments_html = engine.render(TEMPLATE_MOMENTS, &moments_vm).unwrap();
        assert_eq!(
            moments_html,
            "<section data-moments=\"42\">Sanku</section><footer>Minimal Theme</footer>"
        );

        let diaries_vm = DiariesViewModel {
            owner_name: "Sanku".to_string(),
            blog_title: "Sanctuary".to_string(),
            has_diaries: true,
            total_diaries: 1,
            is_owner: false,
            diaries: vec![DiarySummaryViewModel {
                id: 7,
                title: "Rust <Async>".to_string(),
                summary: "Notes".to_string(),
                tags: vec!["rust".to_string()],
                short_ym: "26/12".to_string(),
                created_at: 1_700_000_000,
                updated_at: 1_700_000_000,
            }],
            nav_html: String::new(),
            timeline_items_html: String::new(),
            cards_html: String::new(),
            fab_html: String::new(),
        };
        let diaries_html = engine.render(TEMPLATE_DIARIES, &diaries_vm).unwrap();
        assert_eq!(
            diaries_html,
            "<section data-diaries=\"1\"><h2>Rust &lt;Async&gt;</h2></section>"
        );

        let _ = fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn auto_escape_prevents_xss_on_viewmodel_text_fields() {
        let base_dir = make_temp_dir("xss");
        let manifest = StylePackManifest::default();
        let engine = TemplateEngine::new(base_dir.clone(), None, &manifest);

        let html = engine.render(TEMPLATE_HOME, &sample_home_vm()).unwrap();
        assert!(!html.contains("<script>alert(1)</script>"));
        assert!(
            html.contains("&lt;script&gt;alert(1)&lt;&#x2f;script&gt;")
                || html.contains("&lt;script&gt;alert(1)&lt;/script&gt;")
        );
        assert!(html.contains("Hello &amp; &lt;b&gt;World&lt;"));
        // Trusted pre-rendered HTML slots stay intact
        assert!(html.contains("<article>feed-item</article>"));

        let _ = fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn oversized_template_and_broken_override_fallback_to_builtin() {
        let base_dir = make_temp_dir("fallback");
        fs::create_dir_all(base_dir.join("templates")).unwrap();
        let manifest = StylePackManifest::default();

        // 1) 超大模板（> 512 KiB）应被忽略并回退到 Builtin
        let oversized = "a".repeat((MAX_TEMPLATE_BYTES + 16) as usize);
        fs::write(base_dir.join("templates").join("home.html"), oversized).unwrap();
        let engine = TemplateEngine::new(base_dir.clone(), None, &manifest);
        let (tier, _) = engine.resolve_template_source(TEMPLATE_HOME).unwrap();
        assert_eq!(tier, TemplateTier::Builtin);

        // 2) 语法损坏的自定义模板应触发安全回退至 Builtin
        fs::write(
            base_dir.join("templates").join("home.html"),
            "{% if unclosed_block",
        )
        .unwrap();
        let html = engine.render_with_fallback(TEMPLATE_HOME, &sample_home_vm());
        assert!(html.contains("id=\"home-feed-container\""));

        let _ = fs::remove_dir_all(&base_dir);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_template_is_rejected() {
        use std::os::unix::fs::symlink;

        let base_dir = make_temp_dir("symlink");
        fs::create_dir_all(base_dir.join("templates")).unwrap();
        let outside = base_dir.join("outside_secret.html");
        fs::write(&outside, "SECRET_LEAK").unwrap();
        symlink(&outside, base_dir.join("templates").join("home.html")).unwrap();

        let manifest = StylePackManifest::default();
        let engine = TemplateEngine::new(base_dir.clone(), None, &manifest);
        let (tier, src) = engine.resolve_template_source(TEMPLATE_HOME).unwrap();
        assert_eq!(tier, TemplateTier::Builtin);
        assert!(!src.contains("SECRET_LEAK"));

        let _ = fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn minijinja_query_function_executes_read_only_lookup() {
        let base_dir = make_temp_dir("query_fn");
        fs::create_dir_all(base_dir.join("templates")).unwrap();
        fs::write(
            base_dir.join("templates").join("home.html"),
            "{% set res = query('theme.demo.links.list', {'limit': 2}) %}{% for item in res.items %}<span>{{ item.name }}</span>{% endfor %}",
        )
        .unwrap();

        let manifest = StylePackManifest::default();
        let resolver: QueryResolver = Arc::new(|name, params| {
            assert_eq!(name, "theme.demo.links.list");
            assert_eq!(params.get("limit").and_then(Value::as_i64), Some(2));
            Ok(serde_json::json!({
                "items": [
                    {"name": "Alpha <1>"},
                    {"name": "Beta"}
                ]
            }))
        });

        let engine =
            TemplateEngine::new(base_dir.clone(), None, &manifest).with_query_resolver(resolver);
        let html = engine.render(TEMPLATE_HOME, &sample_home_vm()).unwrap();
        assert_eq!(html, "<span>Alpha &lt;1&gt;</span><span>Beta</span>");

        let _ = fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn template_fuel_limit_stops_excessive_loop_and_falls_back_safely() {
        let base_dir = make_temp_dir("fuel_limit");
        fs::create_dir_all(base_dir.join("templates")).unwrap();
        fs::write(
            base_dir.join("templates").join("home.html"),
            "{% for i in range(100000) %}x{% endfor %}",
        )
        .unwrap();

        let manifest = StylePackManifest::default();
        let engine = TemplateEngine::new(base_dir.clone(), None, &manifest);

        let err = engine
            .render(TEMPLATE_HOME, &sample_home_vm())
            .expect_err("excessive loop should exhaust MiniJinja fuel");
        assert!(
            err.to_ascii_lowercase().contains("fuel"),
            "expected fuel error, got: {err}"
        );

        let fallback_html = engine.render_with_fallback(TEMPLATE_HOME, &sample_home_vm());
        assert!(fallback_html.contains("id=\"home-feed-container\""));

        let _ = fs::remove_dir_all(&base_dir);
    }
}
