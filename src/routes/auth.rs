//! 访客注册/登录/登出、用户名查重、头像上传与 X 第三方登录绑定。

use super::{cookie_secure_attr, current_user};
use crate::{AppState, config, config::USER_SOURCE_DIR, content_db, db};
use axum::{
    Json,
    extract::{Multipart, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::fs;

#[derive(Deserialize)]
pub(crate) struct CheckUserQuery {
    username: String,
}

#[derive(Serialize)]
pub(crate) struct CheckUserResp {
    exists: bool,
}

pub(crate) async fn check_username_api(
    State(state): State<AppState>,
    Query(q): Query<CheckUserQuery>,
) -> Json<CheckUserResp> {
    let exists = if q.username.trim().is_empty() {
        false
    } else {
        db::username_exists(&state.pool, &q.username).await
    };
    Json(CheckUserResp { exists })
}

/// 单个访客头像允许的最大字节数（4 MiB）。
const MAX_AVATAR_BYTES: usize = 4 * 1024 * 1024;

/// 校验上传的头像字节大小与光栅图片魔数，禁止 SVG 及伪装文件。
pub(crate) fn validate_avatar_bytes(bytes: &[u8]) -> Result<&'static str, &'static str> {
    if bytes.is_empty() {
        return Err("头像文件不能为空");
    }
    if bytes.len() > MAX_AVATAR_BYTES {
        return Err("头像文件大小不能超过 4MB");
    }
    match crate::routes::media_assets::sniff_image_ext(bytes) {
        Some(ext @ ("jpg" | "png" | "webp" | "gif" | "avif")) => Ok(ext),
        _ => Err("仅支持上传 JPG、PNG、WebP、GIF 或 AVIF 格式的头像图片"),
    }
}

fn set_cookie_header(res: &mut Response, cookie_val: &str) {
    if let Ok(hv) = HeaderValue::from_str(cookie_val) {
        res.headers_mut().insert(header::SET_COOKIE, hv);
    }
}

async fn save_user_avatar(
    pool: &SqlitePool,
    uid: &str,
    bytes: &[u8],
) -> Result<String, (StatusCode, &'static str)> {
    let ext = validate_avatar_bytes(bytes).map_err(|msg| (StatusCode::BAD_REQUEST, msg))?;

    let user_dir = PathBuf::from(USER_SOURCE_DIR).join(uid);
    fs::create_dir_all(&user_dir)
        .await
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "创建用户资源目录失败"))?;

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let filename = format!("avatar_{}.{}", ts, ext);
    let file_path = user_dir.join(&filename);

    fs::write(&file_path, bytes)
        .await
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "保存头像文件失败"))?;

    let public_url = format!("/{}/{}/{}", USER_SOURCE_DIR, uid, filename);
    db::update_avatar(pool, uid, &public_url).await;
    Ok(public_url)
}

pub(crate) async fn login_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Response {
    let mut mode = String::from("login");
    let mut username = String::new();
    let mut password = String::new();
    let mut old_password = String::new();
    let mut new_password = String::new();
    let mut avatar_bytes: Option<Vec<u8>> = None;

    while let Ok(Some(field)) = multipart.next_field().await {
        match field.name() {
            Some("mode") => mode = field.text().await.unwrap_or_default(),
            Some("username") => username = field.text().await.unwrap_or_default(),
            Some("password") => password = field.text().await.unwrap_or_default(),
            Some("old_password") => old_password = field.text().await.unwrap_or_default(),
            Some("new_password") => new_password = field.text().await.unwrap_or_default(),
            Some("avatar") => {
                if let Ok(data) = field.bytes().await {
                    if !data.is_empty() {
                        avatar_bytes = Some(data.to_vec());
                    }
                }
            }
            _ => {}
        }
    }

    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok());

    if let Some(user) = db::get_user_by_cookie(&state.pool, cookie).await {
        let mut profile_changed = false;
        let mut latest_username = user.username.clone();
        let mut latest_avatar = user.avatar_url.clone();

        if !username.trim().is_empty() {
            if let Err(msg) = db::update_username(&state.pool, &user.id, &username).await {
                return (StatusCode::BAD_REQUEST, msg).into_response();
            }
            let trimmed = username.trim().to_string();
            if trimmed != latest_username {
                latest_username = trimmed;
                profile_changed = true;
            }
        }
        if !old_password.is_empty() || !new_password.is_empty() {
            if let Err(msg) =
                db::update_password(&state.pool, &user.id, &old_password, &new_password).await
            {
                return (StatusCode::BAD_REQUEST, msg).into_response();
            }
        }
        if let Some(bytes) = avatar_bytes {
            match save_user_avatar(&state.pool, &user.id, &bytes).await {
                Ok(url) => {
                    latest_avatar = url;
                    profile_changed = true;
                }
                Err((status, msg)) => return (status, msg).into_response(),
            }
        }
        if profile_changed {
            content_db::sync_user_profile(
                &state.content_pool,
                &user.id,
                &user.username,
                &latest_username,
                &latest_avatar,
            )
            .await;
        }
        return StatusCode::OK.into_response();
    }

    let auth_res = if mode == "register" {
        db::register_user(&state.pool, &username, &password).await
    } else {
        db::login_user(&state.pool, &username, &password).await
    };

    match auth_res {
        Ok((uid, token)) => {
            if mode == "register" {
                if let Some(bytes) = avatar_bytes {
                    if let Err((status, msg)) = save_user_avatar(&state.pool, &uid, &bytes).await {
                        return (status, msg).into_response();
                    }
                }
            }
            let mut res = StatusCode::OK.into_response();
            let cookie_val = format!(
                "sanctuary_session={}; Path=/; HttpOnly; SameSite=Lax{}",
                token,
                cookie_secure_attr()
            );
            set_cookie_header(&mut res, &cookie_val);
            res
        }
        Err(msg) => (StatusCode::BAD_REQUEST, msg).into_response(),
    }
}

pub(crate) async fn logout_action() -> Response {
    let mut res = Redirect::to("/").into_response();
    let cookie_val = format!(
        "sanctuary_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{}",
        cookie_secure_attr()
    );
    set_cookie_header(&mut res, &cookie_val);
    res
}

#[derive(Deserialize)]
pub(crate) struct SupabaseXAuthReq {
    access_token: String,
}

async fn verify_supabase_x_token(
    access_token: &str,
) -> Result<(String, String, String, String), String> {
    let token = access_token.trim().to_string();
    if token.is_empty() {
        return Err("缺少认证令牌".into());
    }

    tokio::task::spawn_blocking(
        move || -> Result<(String, String, String, String), String> {
            let base_url = config::supabase_url();
            let api_key = config::supabase_publishable_key();
            if base_url.is_empty() || api_key.is_empty() {
                return Err(
                    "未在 setting.json 中配置 supabase_url 或 supabase_publishable_key".into(),
                );
            }
            let endpoint = format!("{}/auth/v1/user", base_url);
            let auth_header = format!("Authorization: Bearer {}", token);
            let apikey_header = format!("apikey: {}", api_key);
            let out = crate::core::new_background_command("curl")
                .args([
                    "-sS",
                    "--max-time",
                    "8",
                    "-H",
                    &apikey_header,
                    "-H",
                    &auth_header,
                    &endpoint,
                ])
                .output()
                .map_err(|e| format!("网络校验失败: {}", e))?;

            if !out.status.success() {
                return Err("无法连接到 Supabase 认证服务".into());
            }
            let val: serde_json::Value =
                serde_json::from_slice(&out.stdout).map_err(|_| "认证响应解析失败".to_string())?;
            if let Some(err_msg) = val
                .get("msg")
                .or_else(|| val.get("error_description"))
                .or_else(|| val.get("message"))
                .and_then(|v| v.as_str())
            {
                if val.get("id").is_none() {
                    return Err(format!("认证失败: {}", err_msg));
                }
            }

            let supa_uid = val
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let meta = val
                .get("user_metadata")
                .cloned()
                .unwrap_or(serde_json::Value::Null);

            let mut x_uid = String::new();
            let mut screen_name = meta
                .get("user_name")
                .or_else(|| meta.get("preferred_username"))
                .or_else(|| meta.get("screen_name"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .trim_start_matches('@')
                .to_string();
            let mut display_name = meta
                .get("full_name")
                .or_else(|| meta.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let mut photo_url = meta
                .get("avatar_url")
                .or_else(|| meta.get("picture"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();

            if let Some(identities) = val.get("identities").and_then(|v| v.as_array()) {
                for ident in identities {
                    let provider = ident.get("provider").and_then(|v| v.as_str()).unwrap_or("");
                    if provider == "x" || provider == "twitter" {
                        let id_data = ident
                            .get("identity_data")
                            .cloned()
                            .unwrap_or(serde_json::Value::Null);
                        let pid = ident
                            .get("id")
                            .and_then(|v| v.as_str())
                            .or_else(|| id_data.get("provider_id").and_then(|v| v.as_str()))
                            .or_else(|| id_data.get("sub").and_then(|v| v.as_str()))
                            .unwrap_or("")
                            .trim();
                        if !pid.is_empty() {
                            x_uid = pid.to_string();
                        }
                        if screen_name.is_empty() {
                            if let Some(sn) = id_data
                                .get("user_name")
                                .or_else(|| id_data.get("preferred_username"))
                                .or_else(|| id_data.get("screen_name"))
                                .and_then(|v| v.as_str())
                            {
                                screen_name = sn.trim().trim_start_matches('@').to_string();
                            }
                        }
                        if display_name.is_empty() {
                            if let Some(dn) = id_data
                                .get("full_name")
                                .or_else(|| id_data.get("name"))
                                .and_then(|v| v.as_str())
                            {
                                display_name = dn.trim().to_string();
                            }
                        }
                        if photo_url.is_empty() {
                            if let Some(pu) = id_data
                                .get("avatar_url")
                                .or_else(|| id_data.get("picture"))
                                .and_then(|v| v.as_str())
                            {
                                photo_url = pu.trim().to_string();
                            }
                        }
                        break;
                    }
                }
            }

            if x_uid.is_empty() {
                x_uid = supa_uid;
            }
            if x_uid.is_empty() {
                return Err("未获取到有效的 X 账号 ID".into());
            }
            if screen_name.is_empty() {
                screen_name = display_name.clone();
            }
            Ok((x_uid, screen_name, display_name, photo_url))
        },
    )
    .await
    .map_err(|_| "校验任务异常".to_string())?
}

pub(crate) async fn api_auth_x(
    State(state): State<AppState>,
    Json(req): Json<SupabaseXAuthReq>,
) -> Response {
    if !config::enable_x_login() {
        return (StatusCode::FORBIDDEN, "当前站点未开启通过 X 登录功能").into_response();
    }
    let (x_uid, x_handle, display_name, avatar_url) =
        match verify_supabase_x_token(&req.access_token).await {
            Ok(v) => v,
            Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
        };

    match db::login_or_register_with_x(&state.pool, &x_uid, &x_handle, &display_name, &avatar_url)
        .await
    {
        Ok((_uid, token, _is_new)) => {
            let mut res =
                Json(serde_json::json!({ "ok": true, "x_handle": x_handle })).into_response();
            let cookie_val = format!(
                "sanctuary_session={}; Path=/; HttpOnly; SameSite=Lax{}",
                token,
                cookie_secure_attr()
            );
            set_cookie_header(&mut res, &cookie_val);
            res
        }
        Err(msg) => (StatusCode::BAD_REQUEST, msg).into_response(),
    }
}

pub(crate) async fn api_bind_x(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SupabaseXAuthReq>,
) -> Response {
    if !config::enable_x_login() {
        return (StatusCode::FORBIDDEN, "当前站点未开启通过 X 登录与绑定功能").into_response();
    }
    let Some(user) = current_user(&state, &headers).await else {
        return (StatusCode::UNAUTHORIZED, "请先登录").into_response();
    };

    let (x_uid, x_handle, display_name, _avatar_url) =
        match verify_supabase_x_token(&req.access_token).await {
            Ok(v) => v,
            Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
        };

    let final_handle = if !x_handle.is_empty() {
        x_handle
    } else {
        display_name
    };

    match db::bind_x_to_user(&state.pool, &user.id, &x_uid, &final_handle).await {
        Ok(_) => Json(serde_json::json!({ "ok": true, "x_handle": final_handle })).into_response(),
        Err(msg) => (StatusCode::BAD_REQUEST, msg).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_avatar_bytes_enforces_size_and_raster_magic_bytes() {
        assert!(validate_avatar_bytes(b"").is_err());
        assert_eq!(
            validate_avatar_bytes(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F']),
            Ok("jpg")
        );
        assert_eq!(
            validate_avatar_bytes(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00]),
            Ok("png")
        );
        assert_eq!(
            validate_avatar_bytes(b"RIFF\x00\x00\x00\x00WEBP"),
            Ok("webp")
        );
        // 拒绝 SVG 与伪装脚本
        assert!(validate_avatar_bytes(b"<svg xmlns='http://www.w3.org/2000/svg'></svg>").is_err());
        assert!(validate_avatar_bytes(b"<html><script>alert(1)</script></html>").is_err());
        // 拒绝超过 4 MiB 的载荷
        let mut oversized = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F'];
        oversized.resize(MAX_AVATAR_BYTES + 1, 0x00);
        assert!(validate_avatar_bytes(&oversized).is_err());
    }
}
