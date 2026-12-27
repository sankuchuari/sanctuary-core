//! 跨平台窗口控制、图标资源、系统打开命令与 macOS/Windows 原生窗口桥接。

#[cfg(target_os = "macos")]
use super::theme::blend_over;
use super::theme::{M3Palette, font_medium};
use egui::{
    Align2, Color32, ColorImage, Context, CursorIcon, Pos2, Rect, Rounding, Sense, Stroke,
    TextureHandle, TextureOptions, Ui, Vec2,
};

/// 内置项目应用图标（编译期直接嵌入二进制，用于侧栏圆形图标与系统/Dock 圆角图标）。
const EMBEDDED_PROJECT_ICON: &[u8] = include_bytes!("../../../project_icon.jpg");

pub(super) fn open_url_in_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let status = crate::core::new_background_command("open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let status = crate::core::new_background_command("cmd")
        .args(["/C", "start", "", url])
        .spawn();
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let status = crate::core::new_background_command("xdg-open")
        .arg(url)
        .spawn();

    status.map(|_| ()).map_err(|e| e.to_string())
}

pub(super) fn open_dir_in_file_manager(dir: &std::path::Path) -> Result<(), String> {
    if let Err(e) = std::fs::create_dir_all(dir) {
        return Err(format!("创建目录失败: {}", e));
    }
    #[cfg(target_os = "macos")]
    let status = crate::core::new_background_command("open").arg(dir).spawn();
    #[cfg(target_os = "windows")]
    let status = crate::core::new_background_command("explorer")
        .arg(dir)
        .spawn();
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let status = crate::core::new_background_command("xdg-open")
        .arg(dir)
        .spawn();

    status.map(|_| ()).map_err(|e| e.to_string())
}

pub(super) fn platform_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(target_os = "windows") {
        "Windows"
    } else if cfg!(target_os = "linux") {
        "Linux"
    } else {
        std::env::consts::OS
    }
}

pub(super) fn linux_window_rounding(ctx: &Context) -> Rounding {
    #[cfg(target_os = "linux")]
    {
        let is_max = ctx.input(|i| {
            i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)
        });
        if is_max {
            Rounding::ZERO
        } else {
            Rounding::same(14.0)
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = ctx;
        Rounding::ZERO
    }
}

/// 在悬浮侧栏左上角绘制舒适内缩的 macOS 风格窗口控制按钮（红关闭 / 黄最小化 / 绿最大化），
/// 右侧空白区域支持直接拖拽移动窗口与双击切换最大化。
#[cfg(target_os = "macos")]
pub(super) fn draw_window_controls(ui: &mut Ui) {
    let row_h = 22.0;
    let total_w = ui.available_width();
    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, row_h), Sense::hover());

    let btn_r = 6.0;
    let gap = 20.0;
    let start_x = row_rect.left() + 10.0;
    let cy = row_rect.center().y;

    let close_c = Pos2::new(start_x, cy);
    let min_c = Pos2::new(start_x + gap, cy);
    let max_c = Pos2::new(start_x + gap * 2.0, cy);

    let group_rect = Rect::from_min_max(
        Pos2::new(start_x - btn_r - 2.0, cy - btn_r - 2.0),
        Pos2::new(max_c.x + btn_r + 2.0, cy + btn_r + 2.0),
    );
    let group_hovered = ui.rect_contains_pointer(group_rect);

    let close_rect = Rect::from_center_size(close_c, Vec2::splat(btn_r * 2.0 + 4.0));
    let min_rect = Rect::from_center_size(min_c, Vec2::splat(btn_r * 2.0 + 4.0));
    let max_rect = Rect::from_center_size(max_c, Vec2::splat(btn_r * 2.0 + 4.0));

    let close_resp = ui
        .interact(
            close_rect,
            ui.make_persistent_id("win_btn_close"),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("关闭窗口");
    let min_resp = ui
        .interact(
            min_rect,
            ui.make_persistent_id("win_btn_min"),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("最小化");
    let max_resp = ui
        .interact(
            max_rect,
            ui.make_persistent_id("win_btn_max"),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("最大化 / 还原");

    let drag_rect = Rect::from_min_max(
        Pos2::new(group_rect.right() + 4.0, row_rect.top()),
        row_rect.right_bottom(),
    );
    if drag_rect.width() > 6.0 {
        let drag_resp = ui.interact(
            drag_rect,
            ui.make_persistent_id("sidebar_top_drag"),
            Sense::click_and_drag(),
        );
        if drag_resp.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag_resp.double_clicked() {
            let is_max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Maximized(!is_max));
        }
    }

    if close_resp.clicked() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
    }
    if min_resp.clicked() {
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
    }
    if max_resp.clicked() {
        let is_max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Maximized(!is_max));
    }

    let painter = ui.painter();
    let specs = [
        (
            close_c,
            Color32::from_rgb(255, 95, 87),
            Color32::from_rgb(224, 68, 62),
            Color32::from_rgb(77, 0, 0),
            close_resp.is_pointer_button_down_on(),
            0u8,
        ),
        (
            min_c,
            Color32::from_rgb(254, 188, 46),
            Color32::from_rgb(216, 158, 36),
            Color32::from_rgb(122, 74, 0),
            min_resp.is_pointer_button_down_on(),
            1u8,
        ),
        (
            max_c,
            Color32::from_rgb(40, 200, 64),
            Color32::from_rgb(26, 168, 45),
            Color32::from_rgb(0, 77, 13),
            max_resp.is_pointer_button_down_on(),
            2u8,
        ),
    ];

    for (center, fill, border, glyph_color, pressed, kind) in specs {
        let actual_fill = if pressed {
            blend_over(fill, Color32::from_black_alpha(36))
        } else {
            fill
        };
        painter.circle_filled(center, btn_r, actual_fill);
        painter.circle_stroke(center, btn_r, Stroke::new(0.7_f32, border));

        if group_hovered {
            let s = Stroke::new(1.3_f32, glyph_color);
            match kind {
                0 => {
                    painter.line_segment(
                        [
                            Pos2::new(center.x - 2.6, center.y - 2.6),
                            Pos2::new(center.x + 2.6, center.y + 2.6),
                        ],
                        s,
                    );
                    painter.line_segment(
                        [
                            Pos2::new(center.x + 2.6, center.y - 2.6),
                            Pos2::new(center.x - 2.6, center.y + 2.6),
                        ],
                        s,
                    );
                }
                1 => {
                    painter.line_segment(
                        [
                            Pos2::new(center.x - 3.0, center.y),
                            Pos2::new(center.x + 3.0, center.y),
                        ],
                        s,
                    );
                }
                _ => {
                    painter.line_segment(
                        [
                            Pos2::new(center.x - 2.8, center.y),
                            Pos2::new(center.x + 2.8, center.y),
                        ],
                        s,
                    );
                    painter.line_segment(
                        [
                            Pos2::new(center.x, center.y - 2.8),
                            Pos2::new(center.x, center.y + 2.8),
                        ],
                        s,
                    );
                }
            }
        }
    }
}

/// Windows / Linux 侧栏顶部无按钮拖拽条（仅保留窗口拖动与双击最大化）。
#[cfg(not(target_os = "macos"))]
pub(super) fn draw_sidebar_drag_strip(ui: &mut Ui) {
    let total_w = ui.available_width();
    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, 12.0), Sense::hover());
    let drag_resp = ui.interact(
        row_rect,
        ui.make_persistent_id("sidebar_top_drag_win"),
        Sense::click_and_drag(),
    );
    if drag_resp.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if drag_resp.double_clicked() {
        let is_max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Maximized(!is_max));
    }
}

/// Windows / Linux 无边框窗口右上角三枚矢量控制按钮（最小化 `—` / 最大化或还原 `□` / 关闭 `×`）。
#[cfg(not(target_os = "macos"))]
pub(super) fn draw_windows_caption_buttons(ctx: &Context, p: &M3Palette) {
    let is_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    egui::Area::new(egui::Id::new("windows_caption_buttons"))
        .anchor(egui::Align2::RIGHT_TOP, Vec2::new(-14.0, 12.0))
        .order(egui::Order::Foreground)
        .interactable(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;

                let btn_size = Vec2::new(38.0, 30.0);
                let rounding = Rounding::same(8.0);
                let hover_neutral = if p.dark {
                    Color32::from_white_alpha(24)
                } else {
                    Color32::from_black_alpha(16)
                };
                let press_neutral = if p.dark {
                    Color32::from_white_alpha(40)
                } else {
                    Color32::from_black_alpha(28)
                };

                // 1. 最小化 (—)
                let (min_rect, min_resp) = ui.allocate_exact_size(btn_size, Sense::click());
                let min_resp = min_resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("最小化");
                let min_hover_t = ctx.animate_bool(
                    min_resp.id.with("hover"),
                    min_resp.hovered() || min_resp.is_pointer_button_down_on(),
                );
                if min_hover_t > 0.001 {
                    let base = if min_resp.is_pointer_button_down_on() {
                        press_neutral
                    } else {
                        hover_neutral
                    };
                    let fill = Color32::from_rgba_unmultiplied(
                        base.r(),
                        base.g(),
                        base.b(),
                        (base.a() as f32 * min_hover_t).round() as u8,
                    );
                    ui.painter().rect_filled(min_rect, rounding, fill);
                }
                let mc = min_rect.center();
                ui.painter().line_segment(
                    [Pos2::new(mc.x - 5.5, mc.y), Pos2::new(mc.x + 5.5, mc.y)],
                    Stroke::new(1.3_f32, p.on_surface),
                );
                if min_resp.clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }

                // 2. 最大化 / 还原 (□)
                let (max_rect, max_resp) = ui.allocate_exact_size(btn_size, Sense::click());
                let max_resp = max_resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(if is_max { "向下还原" } else { "最大化" });
                let max_hover_t = ctx.animate_bool(
                    max_resp.id.with("hover"),
                    max_resp.hovered() || max_resp.is_pointer_button_down_on(),
                );
                if max_hover_t > 0.001 {
                    let base = if max_resp.is_pointer_button_down_on() {
                        press_neutral
                    } else {
                        hover_neutral
                    };
                    let fill = Color32::from_rgba_unmultiplied(
                        base.r(),
                        base.g(),
                        base.b(),
                        (base.a() as f32 * max_hover_t).round() as u8,
                    );
                    ui.painter().rect_filled(max_rect, rounding, fill);
                }
                let xc = max_rect.center();
                let stroke = Stroke::new(1.25_f32, p.on_surface);
                if is_max {
                    // 还原双叠框
                    let front =
                        Rect::from_center_size(Pos2::new(xc.x - 1.2, xc.y + 1.2), Vec2::splat(8.2));
                    ui.painter().rect_stroke(front, Rounding::same(1.5), stroke);
                    let back_top_left = Pos2::new(front.left() + 2.2, front.top() - 2.2);
                    let back_top_right = Pos2::new(front.right() + 2.2, front.top() - 2.2);
                    let back_bottom_right = Pos2::new(front.right() + 2.2, front.bottom() - 2.2);
                    ui.painter()
                        .line_segment([back_top_left, back_top_right], stroke);
                    ui.painter()
                        .line_segment([back_top_right, back_bottom_right], stroke);
                } else {
                    let sq = Rect::from_center_size(xc, Vec2::splat(9.8));
                    ui.painter().rect_stroke(sq, Rounding::same(1.6), stroke);
                }
                if max_resp.clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_max));
                }

                // 3. 关闭 (×)
                let (close_rect, close_resp) = ui.allocate_exact_size(btn_size, Sense::click());
                let close_resp = close_resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("关闭窗口");
                let close_hover_t = ctx.animate_bool(
                    close_resp.id.with("hover"),
                    close_resp.hovered() || close_resp.is_pointer_button_down_on(),
                );
                if close_hover_t > 0.001 {
                    let red = if close_resp.is_pointer_button_down_on() {
                        Color32::from_rgb(196, 18, 34)
                    } else {
                        Color32::from_rgb(232, 17, 35)
                    };
                    let fill = Color32::from_rgba_unmultiplied(
                        red.r(),
                        red.g(),
                        red.b(),
                        (255.0 * close_hover_t).round() as u8,
                    );
                    ui.painter().rect_filled(close_rect, rounding, fill);
                }
                let cc = close_rect.center();
                let close_fg = if close_hover_t > 0.35 {
                    Color32::WHITE
                } else {
                    p.on_surface
                };
                let cs = Stroke::new(1.35_f32, close_fg);
                ui.painter().line_segment(
                    [
                        Pos2::new(cc.x - 4.8, cc.y - 4.8),
                        Pos2::new(cc.x + 4.8, cc.y + 4.8),
                    ],
                    cs,
                );
                ui.painter().line_segment(
                    [
                        Pos2::new(cc.x + 4.8, cc.y - 4.8),
                        Pos2::new(cc.x - 4.8, cc.y + 4.8),
                    ],
                    cs,
                );
                if close_resp.clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
}

#[cfg(target_os = "macos")]
pub(super) fn draw_windows_caption_buttons(_ctx: &Context, _p: &M3Palette) {}

/// 对 `project_icon.jpg` 按主体区域居中裁切为正方形并高质量缩放。
fn crop_project_icon_square(img: &image::DynamicImage, target: u32) -> image::RgbaImage {
    let (w, h) = (img.width(), img.height());
    let side = ((w.min(h) as f32) * 0.88)
        .round()
        .clamp(1.0, w.min(h) as f32) as u32;
    let cx = (w as f32 * 0.48).round() as i32;
    let cy = (h as f32 * 0.44).round() as i32;
    let x0 = (cx - (side as i32) / 2).clamp(0, (w - side) as i32) as u32;
    let y0 = (cy - (side as i32) / 2).clamp(0, (h - side) as i32) as u32;
    img.crop_imm(x0, y0, side, side)
        .resize_exact(target, target, image::imageops::FilterType::Lanczos3)
        .to_rgba8()
}

/// 加载内置 `project_icon.jpg` 并裁切为抗锯齿圆形侧栏图标纹理（192×192 Retina）。
pub(super) fn load_project_sidebar_icon(ctx: &Context) -> Option<TextureHandle> {
    let img = image::load_from_memory(EMBEDDED_PROJECT_ICON).ok()?;
    let target = 192u32;
    let mut pixels = crop_project_icon_square(&img, target).into_raw();
    let center = (target as f32 - 1.0) * 0.5;
    let radius = target as f32 * 0.5;
    for y in 0..target {
        for x in 0..target {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let alpha_scale = (radius - dist).clamp(0.0, 1.0);
            let idx = ((y * target + x) * 4 + 3) as usize;
            pixels[idx] = (pixels[idx] as f32 * alpha_scale).round() as u8;
        }
    }
    let color_img = ColorImage::from_rgba_unmultiplied([target as usize, target as usize], &pixels);
    Some(ctx.load_texture("sanctuary_project_icon", color_img, TextureOptions::LINEAR))
}

/// 生成系统 / macOS Dock 图标（256×256，含 ~9% 外围安全留白与抗锯齿圆角矩形遮罩）。
pub(crate) fn build_app_icon_data() -> Option<egui::IconData> {
    let img = image::load_from_memory(EMBEDDED_PROJECT_ICON).ok()?;
    let canvas_size = 256u32;
    let inner_size = 210u32;
    let pad = (canvas_size - inner_size) / 2;
    let radius = 47.0_f32;
    let src = crop_project_icon_square(&img, inner_size);
    let mut rgba = vec![0u8; (canvas_size * canvas_size * 4) as usize];

    let half = (inner_size as f32) * 0.5;
    let bx = half - radius;
    let by = half - radius;

    for iy in 0..inner_size {
        for ix in 0..inner_size {
            let px = (ix as f32 + 0.5) - half;
            let py = (iy as f32 + 0.5) - half;
            let qx = px.abs() - bx;
            let qy = py.abs() - by;
            let out_dist = (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - radius;
            let alpha = (0.5 - out_dist).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }
            let p = src.get_pixel(ix, iy);
            let ox = ix + pad;
            let oy = iy + pad;
            let idx = ((oy * canvas_size + ox) * 4) as usize;
            rgba[idx] = p[0];
            rgba[idx + 1] = p[1];
            rgba[idx + 2] = p[2];
            rgba[idx + 3] = ((p[3] as f32) * alpha).round() as u8;
        }
    }

    Some(egui::IconData {
        rgba,
        width: canvas_size,
        height: canvas_size,
    })
}

/// 绘制侧栏顶部居中圆形项目应用图标（带柔和阴影与描边环）。
pub(super) fn draw_sidebar_app_icon(ui: &mut Ui, p: &M3Palette, texture: Option<&TextureHandle>) {
    let size = 86.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let center = rect.center();
    let radius = size * 0.5;
    let painter = ui.painter();

    // 柔和投影环
    painter.circle_filled(
        center + Vec2::new(0.0, 2.0),
        radius + 1.0,
        Color32::from_black_alpha(if p.dark { 46 } else { 18 }),
    );

    if let Some(tex) = texture {
        painter.image(
            tex.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        painter.circle_filled(center, radius, p.primary_container);
        painter.text(
            center,
            Align2::CENTER_CENTER,
            "S",
            font_medium(32.0),
            p.on_primary_container,
        );
    }

    painter.circle_stroke(center, radius, Stroke::new(1.5_f32, p.outline_variant));
}

#[cfg(target_os = "macos")]
pub(super) mod macos_native {
    use egui::Color32;
    use std::ffi::{CStr, CString, c_char, c_void};

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flag: i32) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    type Msg0 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
    type Msg1Void = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);
    type Msg1IsizeVoid = unsafe extern "C" fn(*mut c_void, *mut c_void, isize);
    type Msg1Usize = unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void;
    type MsgUsize = unsafe extern "C" fn(*mut c_void, *mut c_void) -> usize;
    type MsgBool1 = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> bool;
    type Msg4F64 =
        unsafe extern "C" fn(*mut c_void, *mut c_void, f64, f64, f64, f64) -> *mut c_void;
    type Msg1CStr = unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_char) -> *mut c_void;
    type MsgCStr = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *const c_char;

    unsafe fn sel(name: &[u8]) -> *mut c_void {
        unsafe { sel_registerName(name.as_ptr().cast()) }
    }

    unsafe fn cls(name: &[u8]) -> *mut c_void {
        unsafe { objc_getClass(name.as_ptr().cast()) }
    }

    unsafe fn ns_string(s: &str) -> *mut c_void {
        let Ok(cstr) = CString::new(s) else {
            return std::ptr::null_mut();
        };
        unsafe {
            let f: Msg1CStr = std::mem::transmute(objc_msgSend as *const ());
            f(
                cls(b"NSString\0"),
                sel(b"stringWithUTF8String:\0"),
                cstr.as_ptr(),
            )
        }
    }

    unsafe fn ns_string_to_rust(obj: *mut c_void) -> Option<String> {
        if obj.is_null() {
            return None;
        }
        unsafe {
            let f: MsgCStr = std::mem::transmute(objc_msgSend as *const ());
            let ptr = f(obj, sel(b"UTF8String\0"));
            if ptr.is_null() {
                None
            } else {
                Some(CStr::from_ptr(ptr).to_string_lossy().into_owned())
            }
        }
    }

    /// 同步 macOS NSWindow 背景色与无标题栏分隔线，彻底消除深色模式顶部极细白边。
    pub fn sync_window_surface(surface: Color32) {
        unsafe {
            let f0: Msg0 = std::mem::transmute(objc_msgSend as *const ());
            let f_usize: MsgUsize = std::mem::transmute(objc_msgSend as *const ());
            let f_idx: Msg1Usize = std::mem::transmute(objc_msgSend as *const ());
            let f_void1: Msg1Void = std::mem::transmute(objc_msgSend as *const ());
            let f_isize: Msg1IsizeVoid = std::mem::transmute(objc_msgSend as *const ());
            let f_bool1: MsgBool1 = std::mem::transmute(objc_msgSend as *const ());
            let f_color: Msg4F64 = std::mem::transmute(objc_msgSend as *const ());

            let app = f0(cls(b"NSApplication\0"), sel(b"sharedApplication\0"));
            if app.is_null() {
                return;
            }
            let windows = f0(app, sel(b"windows\0"));
            if windows.is_null() {
                return;
            }
            let count = f_usize(windows, sel(b"count\0"));
            if count == 0 {
                return;
            }

            let bg = f_color(
                cls(b"NSColor\0"),
                sel(b"colorWithSRGBRed:green:blue:alpha:\0"),
                surface.r() as f64 / 255.0,
                surface.g() as f64 / 255.0,
                surface.b() as f64 / 255.0,
                1.0,
            );
            let sel_set_bg = sel(b"setBackgroundColor:\0");
            let sel_responds = sel(b"respondsToSelector:\0");
            let sel_sep = sel(b"setTitlebarSeparatorStyle:\0");

            for i in 0..count {
                let win = f_idx(windows, sel(b"objectAtIndex:\0"), i);
                if win.is_null() {
                    continue;
                }
                if !bg.is_null() {
                    f_void1(win, sel_set_bg, bg);
                }
                // NSTitlebarSeparatorStyleNone = 2 (macOS 11+)
                if f_bool1(win, sel_responds, sel_sep) {
                    f_isize(win, sel_sep, 2);
                }
            }
        }
    }

    /// 将 macOS 顶部菜单栏应用名称及菜单项中的进程名统一更新为 `Sanctuary Core`。
    pub fn set_app_menu_name(app_name: &str) -> bool {
        unsafe {
            let f0: Msg0 = std::mem::transmute(objc_msgSend as *const ());
            let f_usize: MsgUsize = std::mem::transmute(objc_msgSend as *const ());
            let f_idx: Msg1Usize = std::mem::transmute(objc_msgSend as *const ());
            let f_void1: Msg1Void = std::mem::transmute(objc_msgSend as *const ());

            let app = f0(cls(b"NSApplication\0"), sel(b"sharedApplication\0"));
            if app.is_null() {
                return false;
            }
            let main_menu = f0(app, sel(b"mainMenu\0"));
            if main_menu.is_null() {
                return false;
            }
            let count = f_usize(main_menu, sel(b"numberOfItems\0"));
            if count == 0 {
                return false;
            }
            let app_item = f_idx(main_menu, sel(b"itemAtIndex:\0"), 0);
            if app_item.is_null() {
                return false;
            }

            let proc_info = f0(cls(b"NSProcessInfo\0"), sel(b"processInfo\0"));
            let proc_name = if !proc_info.is_null() {
                ns_string_to_rust(f0(proc_info, sel(b"processName\0")))
            } else {
                None
            }
            .unwrap_or_else(|| "sanctuary-core".to_string());

            let ns_name = ns_string(app_name);
            if !ns_name.is_null() {
                f_void1(app_item, sel(b"setTitle:\0"), ns_name);
            }

            let submenu = f0(app_item, sel(b"submenu\0"));
            if !submenu.is_null() {
                if !ns_name.is_null() {
                    f_void1(submenu, sel(b"setTitle:\0"), ns_name);
                }
                let sub_count = f_usize(submenu, sel(b"numberOfItems\0"));
                for i in 0..sub_count {
                    let item = f_idx(submenu, sel(b"itemAtIndex:\0"), i);
                    if item.is_null() {
                        continue;
                    }
                    if let Some(title) = ns_string_to_rust(f0(item, sel(b"title\0")))
                        && title.contains(&proc_name)
                    {
                        let replaced = title.replace(&proc_name, app_name);
                        let ns_new = ns_string(&replaced);
                        if !ns_new.is_null() {
                            f_void1(item, sel(b"setTitle:\0"), ns_new);
                        }
                    }
                }
            }
            true
        }
    }

    /// 通过 LaunchServices 更新当前进程在 macOS Dock 悬浮提示与切换器中的应用显示名称。
    pub fn set_dock_display_name(app_name: &str) -> bool {
        const RTLD_LAZY: i32 = 0x1;
        const K_LS_DEFAULT_SESSION_ID: i32 = -2;
        type GetAsnFn = unsafe extern "C" fn() -> *mut c_void;
        type SetInfoItemFn = unsafe extern "C" fn(
            i32,
            *mut c_void,
            *mut c_void,
            *mut c_void,
            *mut *mut c_void,
        ) -> i32;

        unsafe {
            let ls_path = c"/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/LaunchServices";
            let handle = dlopen(ls_path.as_ptr().cast(), RTLD_LAZY);
            if handle.is_null() {
                return false;
            }
            let get_asn_ptr = dlsym(handle, c"_LSGetCurrentApplicationASN".as_ptr().cast());
            let set_info_ptr = dlsym(handle, c"_LSSetApplicationInformationItem".as_ptr().cast());
            let key_sym = dlsym(handle, c"_kLSDisplayNameKey".as_ptr().cast());
            if get_asn_ptr.is_null() || set_info_ptr.is_null() || key_sym.is_null() {
                return false;
            }

            let get_asn: GetAsnFn = std::mem::transmute(get_asn_ptr);
            let set_info: SetInfoItemFn = std::mem::transmute(set_info_ptr);
            let display_name_key = *(key_sym as *const *mut c_void);
            if display_name_key.is_null() {
                return false;
            }

            let asn = get_asn();
            if asn.is_null() {
                return false;
            }

            let ns_name = ns_string(app_name);
            if ns_name.is_null() {
                return false;
            }

            let status = set_info(
                K_LS_DEFAULT_SESSION_ID,
                asn,
                display_name_key,
                ns_name,
                std::ptr::null_mut(),
            );
            status == 0
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) mod macos_native {
    use egui::Color32;
    pub fn sync_window_surface(_surface: Color32) {}
    pub fn set_app_menu_name(_app_name: &str) -> bool {
        true
    }
    pub fn set_dock_display_name(_app_name: &str) -> bool {
        true
    }
}

#[cfg(target_os = "windows")]
pub(super) mod windows_native {
    use egui::Color32;
    use std::ffi::c_void;

    type Hwnd = *mut c_void;
    type Bool = i32;
    type Hresult = i32;

    #[repr(C)]
    struct Margins {
        cx_left_width: i32,
        cx_right_width: i32,
        cy_top_height: i32,
        cy_bottom_height: i32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcessId() -> u32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(
            lp_enum_func: unsafe extern "system" fn(Hwnd, isize) -> Bool,
            l_param: isize,
        ) -> Bool;
        fn GetWindowThreadProcessId(h_wnd: Hwnd, lpdw_process_id: *mut u32) -> u32;
        fn IsWindowVisible(h_wnd: Hwnd) -> Bool;
        fn GetWindow(h_wnd: Hwnd, u_cmd: u32) -> Hwnd;
    }

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: Hwnd,
            dw_attribute: u32,
            pv_attribute: *const c_void,
            cb_attribute: u32,
        ) -> Hresult;
        fn DwmExtendFrameIntoClientArea(hwnd: Hwnd, p_mar_inset: *const Margins) -> Hresult;
    }

    struct EnumCtx {
        pid: u32,
        hwnd: Hwnd,
    }

    unsafe extern "system" fn enum_proc(hwnd: Hwnd, lparam: isize) -> Bool {
        const GW_OWNER: u32 = 4;
        let ctx = unsafe { &mut *(lparam as *mut EnumCtx) };
        let mut win_pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut win_pid);
        }
        if win_pid == ctx.pid {
            let visible = unsafe { IsWindowVisible(hwnd) } != 0;
            let owner = unsafe { GetWindow(hwnd, GW_OWNER) };
            if visible && owner.is_null() {
                ctx.hwnd = hwnd;
                return 0;
            }
        }
        1
    }

    fn find_main_hwnd() -> Option<Hwnd> {
        let pid = unsafe { GetCurrentProcessId() };
        let mut ctx = EnumCtx {
            pid,
            hwnd: std::ptr::null_mut(),
        };
        unsafe {
            EnumWindows(enum_proc, (&mut ctx as *mut EnumCtx) as isize);
        }
        if ctx.hwnd.is_null() {
            None
        } else {
            Some(ctx.hwnd)
        }
    }

    /// 同步 Windows DWM 无边框圆角、原生阴影、深浅色模式与边框底色，使外观与 macOS 保持一致。
    pub fn sync_window_surface(surface: Color32, dark: bool) {
        let Some(hwnd) = find_main_hwnd() else {
            return;
        };
        const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
        const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
        const DWMWA_BORDER_COLOR: u32 = 34;
        const DWMWCP_ROUND: u32 = 2;

        let dark_val: i32 = if dark { 1 } else { 0 };
        let corner_val: u32 = DWMWCP_ROUND;
        // Win32 COLORREF 为 0x00BBGGRR
        let colorref: u32 =
            (surface.r() as u32) | ((surface.g() as u32) << 8) | ((surface.b() as u32) << 16);
        let margins = Margins {
            cx_left_width: 1,
            cx_right_width: 1,
            cy_top_height: 1,
            cy_bottom_height: 1,
        };

        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark_val as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&corner_val as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                (&colorref as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub(super) mod windows_native {
    use egui::Color32;
    pub fn sync_window_surface(_surface: Color32, _dark: bool) {}
}

/// Windows / Linux 无边框模式下支持 8 方向边缘/四角拖拽缩放。
#[cfg(not(target_os = "macos"))]
pub(super) fn handle_frameless_window_resize(ctx: &Context) {
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let rect = ctx.screen_rect();
    let edge = 6.0_f32;
    let corner = 12.0_f32;

    let left = pos.x <= rect.left() + edge;
    let right = pos.x >= rect.right() - edge;
    let top = pos.y <= rect.top() + edge;
    let bottom = pos.y >= rect.bottom() - edge;

    let near_left = pos.x <= rect.left() + corner;
    let near_right = pos.x >= rect.right() - corner;
    let near_top = pos.y <= rect.top() + corner;
    let near_bottom = pos.y >= rect.bottom() - corner;

    let dir = if (top && near_left) || (left && near_top) {
        Some((
            egui::ResizeDirection::NorthWest,
            egui::CursorIcon::ResizeNwSe,
        ))
    } else if (top && near_right) || (right && near_top) {
        Some((
            egui::ResizeDirection::NorthEast,
            egui::CursorIcon::ResizeNeSw,
        ))
    } else if (bottom && near_left) || (left && near_bottom) {
        Some((
            egui::ResizeDirection::SouthWest,
            egui::CursorIcon::ResizeNeSw,
        ))
    } else if (bottom && near_right) || (right && near_bottom) {
        Some((
            egui::ResizeDirection::SouthEast,
            egui::CursorIcon::ResizeNwSe,
        ))
    } else if left {
        Some((
            egui::ResizeDirection::West,
            egui::CursorIcon::ResizeHorizontal,
        ))
    } else if right {
        Some((
            egui::ResizeDirection::East,
            egui::CursorIcon::ResizeHorizontal,
        ))
    } else if top {
        Some((
            egui::ResizeDirection::North,
            egui::CursorIcon::ResizeVertical,
        ))
    } else if bottom {
        Some((
            egui::ResizeDirection::South,
            egui::CursorIcon::ResizeVertical,
        ))
    } else {
        None
    };

    if let Some((resize_dir, cursor)) = dir {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(resize_dir));
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) fn handle_frameless_window_resize(_ctx: &Context) {}
