//! Material 3 桌面 GUI 通用控件与矢量图标绘制。

use super::config_schema::ConfigField;
use super::theme::{
    M3Palette, animate_button_state, apply_animated_state, font_medium, font_mono, font_mono_bold,
    font_regular, hsl, lerp_color, m3_card,
};
use egui::{
    Align, Align2, Color32, CursorIcon, Frame, Layout, Margin, Pos2, Rect, Response, RichText,
    Rounding, Sense, Shape, Stroke, TextEdit, Ui, Vec2, epaint::Mesh,
};

pub(super) fn draw_m3_text_input(
    ui: &mut Ui,
    p: &M3Palette,
    text: &mut String,
    hint: &str,
    width: f32,
) -> Response {
    Frame::none()
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, p.outline_variant))
        .rounding(Rounding::same(16.0))
        .inner_margin(Margin::symmetric(12.0, 6.0))
        .show(ui, |ui| {
            ui.set_width(width);
            ui.add(
                egui::TextEdit::singleline(text)
                    .frame(false)
                    .font(font_regular(13.0))
                    .hint_text(RichText::new(hint).color(p.on_surface_variant))
                    .desired_width(width),
            )
        })
        .inner
}

#[derive(Clone, Copy)]
pub(crate) enum ButtonVariant {
    Filled,
    Tonal,
    Outlined,
}

/// 精致的自定义 Material 3 胶囊按钮（统一高度、精准文字居中、柔和平滑的状态层反馈）。
pub(crate) fn draw_m3_pill_button(
    ui: &mut Ui,
    p: &M3Palette,
    label: &str,
    variant: ButtonVariant,
    height: f32,
) -> Response {
    let font = match variant {
        ButtonVariant::Filled => font_medium(13.5),
        ButtonVariant::Tonal | ButtonVariant::Outlined => font_regular(13.0),
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), p.on_surface);
    let pad_x = if height >= 36.0 { 18.0 } else { 14.0 };
    let desired = Vec2::new((galley.size().x + pad_x * 2.0).max(58.0), height);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let (base_fill, fg, stroke) = match variant {
        ButtonVariant::Filled => (p.primary, p.on_primary, Stroke::NONE),
        ButtonVariant::Tonal => (p.surface_container_high, p.on_surface, Stroke::NONE),
        ButtonVariant::Outlined => (
            Color32::TRANSPARENT,
            p.on_surface,
            Stroke::new(1.0_f32, p.outline_variant),
        ),
    };

    let (hover_t, press_t) = animate_button_state(
        ui.ctx(),
        resp.id,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    let fill = apply_animated_state(base_fill, p, hover_t, press_t);

    let rounding = Rounding::same(height * 0.5);
    let painter = ui.painter();
    painter.rect(rect, rounding, fill, stroke);
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
    resp
}

#[derive(Clone, Copy)]
pub(super) enum IconKind {
    Copy,
    Check,
    Trash,
}

/// 极简圆形 SVG 风格矢量图标按钮（32×32，带悬停提示与平滑渐暗渐亮动效）。
pub(super) fn draw_m3_icon_button(
    ui: &mut Ui,
    p: &M3Palette,
    icon: IconKind,
    tooltip: &str,
    variant: ButtonVariant,
) -> Response {
    let size = 32.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let resp = resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip);

    let (base_fill, fg, stroke) = match variant {
        ButtonVariant::Filled => (p.primary, p.on_primary, Stroke::NONE),
        ButtonVariant::Tonal => (p.surface_container_high, p.on_surface, Stroke::NONE),
        ButtonVariant::Outlined => (
            Color32::TRANSPARENT,
            p.on_surface_variant,
            Stroke::new(1.0_f32, p.outline_variant),
        ),
    };
    let (hover_t, press_t) = animate_button_state(
        ui.ctx(),
        resp.id,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    let fill = apply_animated_state(base_fill, p, hover_t, press_t);

    let painter = ui.painter();
    painter.rect(rect, Rounding::same(size * 0.5), fill, stroke);

    let icon_fg = match icon {
        IconKind::Check => p.log_info,
        _ => fg,
    };
    let c = rect.center();
    match icon {
        IconKind::Copy => paint_copy_icon(painter, c, 15.0, icon_fg),
        IconKind::Check => paint_check_icon(painter, c, 15.0, icon_fg),
        IconKind::Trash => paint_trash_icon(painter, c, 15.0, icon_fg),
    }

    resp
}

pub(super) fn paint_copy_icon(painter: &egui::Painter, c: Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.45_f32, color);
    let w = size * 0.54;
    let h = size * 0.64;
    // 前层矩形（右下偏移）
    let front = Rect::from_min_size(Pos2::new(c.x - w * 0.30, c.y - h * 0.34), Vec2::new(w, h));
    painter.rect_stroke(front, Rounding::same(2.0), s);
    // 后层轮廓（左上偏移的 L 形边）
    let bx = front.left() - size * 0.18;
    let by = front.top() - size * 0.18;
    painter.line_segment([Pos2::new(bx, by + h * 0.72), Pos2::new(bx, by)], s);
    painter.line_segment([Pos2::new(bx, by), Pos2::new(bx + w * 0.76, by)], s);
}

pub(super) fn paint_check_icon(painter: &egui::Painter, c: Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.8_f32, color);
    let p1 = Pos2::new(c.x - size * 0.34, c.y + size * 0.02);
    let p2 = Pos2::new(c.x - size * 0.08, c.y + size * 0.28);
    let p3 = Pos2::new(c.x + size * 0.36, c.y - size * 0.26);
    painter.line_segment([p1, p2], s);
    painter.line_segment([p2, p3], s);
}

pub(super) fn paint_trash_icon(painter: &egui::Painter, c: Pos2, size: f32, color: Color32) {
    let s = Stroke::new(1.45_f32, color);
    let half_w = size * 0.36;
    let top_y = c.y - size * 0.24;
    let bot_y = c.y + size * 0.38;
    // 桶盖与提手
    painter.line_segment(
        [
            Pos2::new(c.x - half_w - 1.5, top_y),
            Pos2::new(c.x + half_w + 1.5, top_y),
        ],
        s,
    );
    painter.line_segment(
        [
            Pos2::new(c.x - size * 0.14, top_y - 2.3),
            Pos2::new(c.x + size * 0.14, top_y - 2.3),
        ],
        s,
    );
    // 桶身
    let body = Rect::from_min_max(
        Pos2::new(c.x - half_w + 1.0, top_y),
        Pos2::new(c.x + half_w - 1.0, bot_y),
    );
    painter.rect_stroke(body, Rounding::same(2.0), s);
    // 内部两条竖纹
    let inner_top = top_y + size * 0.16;
    let inner_bot = bot_y - size * 0.14;
    painter.line_segment(
        [
            Pos2::new(c.x - size * 0.12, inner_top),
            Pos2::new(c.x - size * 0.12, inner_bot),
        ],
        Stroke::new(1.2_f32, color),
    );
    painter.line_segment(
        [
            Pos2::new(c.x + size * 0.12, inner_top),
            Pos2::new(c.x + size * 0.12, inner_bot),
        ],
        Stroke::new(1.2_f32, color),
    );
}

/// 带外链矢量箭头的 M3 主按钮（用于“前往 GitHub 仓库”）。
pub(super) fn draw_m3_external_link_button(ui: &mut Ui, p: &M3Palette, label: &str) -> Response {
    let font = font_medium(14.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), p.on_primary);
    let height = 40.0;
    let width = galley.size().x + 52.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let (hover_t, press_t) = animate_button_state(
        ui.ctx(),
        resp.id,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    let fill = apply_animated_state(p.primary, p, hover_t, press_t);

    let painter = ui.painter();
    painter.rect_filled(rect, Rounding::same(height * 0.5), fill);

    let text_x = rect.left() + 20.0;
    painter.text(
        Pos2::new(text_x, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        p.on_primary,
    );

    // 右侧自绘矢量外链箭头
    let ax = rect.right() - 21.0;
    let ay = rect.center().y;
    let s = Stroke::new(1.7_f32, p.on_primary);
    painter.line_segment(
        [Pos2::new(ax - 4.0, ay + 4.0), Pos2::new(ax + 4.0, ay - 4.0)],
        s,
    );
    painter.line_segment(
        [Pos2::new(ax - 1.5, ay - 4.0), Pos2::new(ax + 4.0, ay - 4.0)],
        s,
    );
    painter.line_segment(
        [Pos2::new(ax + 4.0, ay - 4.0), Pos2::new(ax + 4.0, ay + 1.5)],
        s,
    );

    resp
}

/// M3 筛选标签 Chip（支持语义色小圆点与激活态高亮）。
pub(super) fn draw_m3_filter_chip(
    ui: &mut Ui,
    p: &M3Palette,
    label: &str,
    selected: bool,
    accent: Color32,
) -> Response {
    let font = if selected {
        font_medium(13.0)
    } else {
        font_regular(13.0)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), p.on_surface);
    let height = 32.0;
    let width = galley.size().x + 34.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let base_fill = if selected {
        p.primary_container
    } else {
        p.surface
    };
    let (hover_t, press_t) = animate_button_state(
        ui.ctx(),
        resp.id,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    let fill = apply_animated_state(base_fill, p, hover_t, press_t);
    let stroke = if selected {
        Stroke::NONE
    } else {
        Stroke::new(1.0_f32, p.outline_variant)
    };
    let fg = if selected {
        p.on_primary_container
    } else {
        p.on_surface
    };

    let painter = ui.painter();
    painter.rect(rect, Rounding::same(16.0), fill, stroke);
    painter.circle_filled(Pos2::new(rect.left() + 13.0, rect.center().y), 3.6, accent);
    painter.text(
        Pos2::new(rect.left() + 22.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        fg,
    );
    resp
}

/// M3 切换胶囊按钮（带激活状态指示点）。
pub(super) fn draw_m3_toggle_pill(
    ui: &mut Ui,
    p: &M3Palette,
    label: &str,
    on: bool,
    accent: Color32,
) -> Response {
    let font = if on {
        font_medium(13.0)
    } else {
        font_regular(13.0)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), p.on_surface);
    let height = 32.0;
    let width = galley.size().x + 34.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let base_fill = if on {
        p.primary_container
    } else {
        p.surface_container_high
    };
    let (hover_t, press_t) = animate_button_state(
        ui.ctx(),
        resp.id,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    let fill = apply_animated_state(base_fill, p, hover_t, press_t);
    let fg = if on {
        p.on_primary_container
    } else {
        p.on_surface_variant
    };
    let dot_color = if on { accent } else { p.outline };

    let painter = ui.painter();
    painter.rect_filled(rect, Rounding::same(16.0), fill);
    painter.circle_filled(
        Pos2::new(rect.left() + 13.0, rect.center().y),
        3.6,
        dot_color,
    );
    painter.text(
        Pos2::new(rect.left() + 22.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        fg,
    );
    resp
}

/// 轻量 M3 信息徽章（用于日志总数、色相角度等）。
pub(crate) fn draw_m3_badge(ui: &mut Ui, p: &M3Palette, text: &str) {
    let font = font_medium(12.0);
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_string(), font.clone(), p.on_secondary_container);
    let desired = Vec2::new(galley.size().x + 16.0, 22.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    ui.painter()
        .rect_filled(rect, Rounding::same(11.0), p.secondary_container);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        font,
        p.on_secondary_container,
    );
}

/// M3 圆角胶囊搜索框（统一 32px 高度，带放大镜图标与一键清空）。
pub(super) fn draw_m3_search_box(
    ui: &mut Ui,
    p: &M3Palette,
    query: &mut String,
    hint: &str,
    width: f32,
) {
    let height = 32.0;
    Frame::none()
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, p.outline_variant))
        .rounding(Rounding::same(16.0))
        .inner_margin(Margin::symmetric(10.0, 0.0))
        .show(ui, |ui| {
            ui.set_height(height);
            ui.set_width((width - 20.0).max(110.0));
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                // 自绘放大镜图标
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                let c = Pos2::new(icon_rect.center().x - 1.5, icon_rect.center().y - 1.5);
                let s = Stroke::new(1.4_f32, p.on_surface_variant);
                ui.painter().circle_stroke(c, 4.3, s);
                ui.painter().line_segment(
                    [
                        Pos2::new(c.x + 3.1, c.y + 3.1),
                        Pos2::new(c.x + 6.4, c.y + 6.4),
                    ],
                    s,
                );

                let clear_w = if query.is_empty() { 0.0 } else { 18.0 };
                let edit_w = (ui.available_width() - clear_w).max(60.0);
                ui.add_sized(
                    Vec2::new(edit_w, 22.0),
                    TextEdit::singleline(query)
                        .frame(false)
                        .font(font_regular(13.0))
                        .hint_text(hint),
                );

                if !query.is_empty() {
                    let (cr, cresp) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                    let cresp = cresp.on_hover_cursor(CursorIcon::PointingHand);
                    let cs = Stroke::new(1.5_f32, p.on_surface_variant);
                    let cc = cr.center();
                    ui.painter().line_segment(
                        [
                            Pos2::new(cc.x - 3.5, cc.y - 3.5),
                            Pos2::new(cc.x + 3.5, cc.y + 3.5),
                        ],
                        cs,
                    );
                    ui.painter().line_segment(
                        [
                            Pos2::new(cc.x + 3.5, cc.y - 3.5),
                            Pos2::new(cc.x - 3.5, cc.y + 3.5),
                        ],
                        cs,
                    );
                    if cresp.clicked() {
                        query.clear();
                    }
                }
            });
        });
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_config_section(
    ui: &mut Ui,
    p: &M3Palette,
    title: &str,
    path_hint: &str,
    fields: &mut [ConfigField],
    filter: &str,
    narrow: bool,
    card_outer_w: f32,
    is_zh: bool,
) {
    let content_w = (card_outer_w - 38.0).max(200.0);
    m3_card(p).show(ui, |ui| {
        ui.set_width(content_w);
        ui.set_max_width(content_w);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(title)
                    .font(font_medium(16.5))
                    .color(p.on_surface),
            );
            ui.add_space(6.0);
            let count_txt = if is_zh {
                format!("{} 项", fields.len())
            } else {
                format!("{} items", fields.len())
            };
            draw_m3_badge(ui, p, &count_txt);
            ui.add_space(6.0);
            ui.label(
                RichText::new(path_hint)
                    .font(font_mono(11.5))
                    .color(p.on_surface_variant),
            );
        });
        ui.add_space(12.0);

        let mut shown = 0usize;
        for field in fields.iter_mut() {
            if !filter.is_empty()
                && !field.key.to_ascii_lowercase().contains(filter)
                && !field.desc.to_ascii_lowercase().contains(filter)
                && !field.desc_en.to_ascii_lowercase().contains(filter)
                && !field.value.to_ascii_lowercase().contains(filter)
            {
                continue;
            }
            if shown > 0 {
                ui.add_space(10.0);
                let line_w = content_w.max(10.0);
                let (r, _) = ui.allocate_exact_size(Vec2::new(line_w, 1.0), Sense::hover());
                ui.painter().line_segment(
                    [r.left_center(), r.right_center()],
                    Stroke::new(0.8_f32, p.outline_variant),
                );
                ui.add_space(10.0);
            }
            shown += 1;

            let desc_text = field.desc_for(is_zh).to_string();
            let inner_w = content_w;
            if narrow {
                // 窄屏自动切换为：说明 + 配置项在上，多行自动拉长输入框在下
                ui.vertical(|ui| {
                    ui.set_width(inner_w);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&desc_text)
                                .font(font_regular(12.0))
                                .color(p.on_surface_variant),
                        )
                        .wrap(),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(&field.key)
                            .font(font_mono_bold(13.5))
                            .color(p.on_surface),
                    );
                    ui.add_space(6.0);
                    draw_autogrow_input(ui, p, &mut field.value, inner_w);
                });
            } else {
                // 宽屏：左侧说明+配置项，右侧圆角多行自动向下拉长输入框（精确对齐卡片宽度）
                let gap = 14.0;
                let left_w = (inner_w * 0.38).clamp(170.0, 300.0);
                let right_w = (inner_w - left_w - gap).max(160.0);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.allocate_ui_with_layout(
                        Vec2::new(left_w, 0.0),
                        Layout::top_down(Align::LEFT),
                        |ui| {
                            ui.set_width(left_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&desc_text)
                                        .font(font_regular(12.0))
                                        .color(p.on_surface_variant),
                                )
                                .wrap(),
                            );
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(&field.key)
                                    .font(font_mono_bold(13.5))
                                    .color(p.on_surface),
                            );
                        },
                    );
                    draw_autogrow_input(ui, p, &mut field.value, right_w);
                });
            }
        }

        if shown == 0 {
            ui.label(
                RichText::new(if is_zh {
                    "该配置文件中无匹配项"
                } else {
                    "No matching entries in this file"
                })
                .font(font_regular(13.0))
                .color(p.on_surface_variant),
            );
        }
    });
}

/// 圆角多行输入框，随内容自动向下拉长，聚焦时呈现 M3 主色描边。
pub(super) fn draw_autogrow_input(ui: &mut Ui, p: &M3Palette, value: &mut String, width: f32) {
    let edit_w = (width - 26.0).max(80.0);
    let inner = Frame::none()
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, p.outline_variant))
        .rounding(Rounding::same(14.0))
        .inner_margin(Margin::symmetric(12.0, 8.0))
        .show(ui, |ui| {
            ui.add_sized(
                Vec2::new(edit_w, 22.0),
                TextEdit::multiline(value)
                    .frame(false)
                    .desired_rows(1)
                    .desired_width(edit_w)
                    .font(font_mono(13.0))
                    .lock_focus(false),
            )
        });

    if inner.inner.has_focus() {
        ui.painter().rect_stroke(
            inner.response.rect,
            Rounding::same(14.0),
            Stroke::new(1.5_f32, p.primary),
        );
    }
}

/// 深色日志终端面板内的高对比度三色映射：正常（绿）、运行错误（黄）、运行异常（红）。
pub(super) fn terminal_log_color_for(level: &str) -> Color32 {
    match level.to_ascii_uppercase().as_str() {
        "EXCEPTION" | "FATAL" | "PANIC" => Color32::from_rgb(255, 114, 114),
        "WARN" | "ERROR" => Color32::from_rgb(255, 212, 102),
        _ => Color32::from_rgb(122, 224, 145),
    }
}

/// 精致的自定义 M3 分段切换控件（带平滑滑动胶囊指示器，无生硬方框悬停边）。
pub(super) fn draw_m3_segmented<T: Copy + PartialEq>(
    ui: &mut Ui,
    p: &M3Palette,
    id_salt: &str,
    current: &mut T,
    options: &[(T, &str)],
) -> bool {
    let mut changed = false;
    let count = options.len().max(1);
    let active_idx = options
        .iter()
        .position(|(v, _)| *v == *current)
        .unwrap_or(0);

    let font = font_medium(13.0);
    let max_text_w = options
        .iter()
        .map(|(_, label)| {
            ui.painter()
                .layout_no_wrap((*label).to_string(), font.clone(), p.on_surface)
                .size()
                .x
        })
        .fold(0.0_f32, f32::max);

    let seg_w = (max_text_w + 30.0).max(84.0);
    let seg_h = 30.0;
    let pad = 3.0;
    let total_size = Vec2::new(seg_w * count as f32 + pad * 2.0, seg_h + pad * 2.0);
    let (outer_rect, _) = ui.allocate_exact_size(total_size, Sense::hover());

    let painter = ui.painter();
    painter.rect(
        outer_rect,
        Rounding::same(total_size.y * 0.5),
        p.surface_container_high,
        Stroke::new(1.0_f32, p.outline_variant),
    );

    let anim_idx =
        ui.ctx()
            .animate_value_with_time(ui.make_persistent_id(id_salt), active_idx as f32, 0.16);
    let indicator_x = outer_rect.left() + pad + anim_idx * seg_w;
    let indicator_rect = Rect::from_min_size(
        Pos2::new(indicator_x, outer_rect.top() + pad),
        Vec2::new(seg_w, seg_h),
    );
    painter.rect_filled(indicator_rect, Rounding::same(seg_h * 0.5), p.primary);

    for (idx, &(val, label)) in options.iter().enumerate() {
        let seg_rect = Rect::from_min_size(
            Pos2::new(
                outer_rect.left() + pad + idx as f32 * seg_w,
                outer_rect.top() + pad,
            ),
            Vec2::new(seg_w, seg_h),
        );
        let resp = ui
            .interact(
                seg_rect,
                ui.make_persistent_id((id_salt, idx)),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);

        let is_active = idx == active_idx;
        let (hover_t, press_t) = animate_button_state(
            ui.ctx(),
            resp.id,
            !is_active && resp.hovered(),
            !is_active && resp.is_pointer_button_down_on(),
        );
        let seg_overlay = apply_animated_state(Color32::TRANSPARENT, p, hover_t, press_t);
        if seg_overlay != Color32::TRANSPARENT {
            painter.rect_filled(seg_rect, Rounding::same(seg_h * 0.5), seg_overlay);
        }
        if resp.clicked() && !is_active {
            *current = val;
            changed = true;
        }

        let fg = if is_active {
            p.on_primary
        } else {
            p.on_surface
        };
        let label_font = if is_active {
            font_medium(13.0)
        } else {
            font_regular(13.0)
        };
        painter.text(
            seg_rect.center(),
            Align2::CENTER_CENTER,
            label,
            label_font,
            fg,
        );
    }

    changed
}

/// 彩虹色相滑块（中间透明圆环滑钮，可透出所选色调）。
pub(super) fn draw_hue_slider(ui: &mut Ui, hue: &mut f32, width: f32) -> Response {
    let height = 32.0;
    let (rect, mut resp) =
        ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    if (resp.dragged() || resp.clicked())
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let t = ((pos.x - (rect.left() + 12.0)) / (rect.width() - 24.0)).clamp(0.0, 1.0);
        *hue = (t * 360.0).round().clamp(0.0, 360.0);
        resp.mark_changed();
    }

    let painter = ui.painter();
    let track = Rect::from_min_max(
        Pos2::new(rect.left() + 12.0, rect.center().y - 5.5),
        Pos2::new(rect.right() - 12.0, rect.center().y + 5.5),
    );

    // 两侧半圆端盖 + 中间平滑彩虹网格
    painter.circle_filled(
        Pos2::new(track.left(), rect.center().y),
        5.5,
        hsl(0.0, 0.85, 0.55),
    );
    painter.circle_filled(
        Pos2::new(track.right(), rect.center().y),
        5.5,
        hsl(360.0, 0.85, 0.55),
    );

    let steps = 48usize;
    let mut mesh = Mesh::default();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x = egui::lerp(track.left()..=track.right(), t);
        let c = hsl(t * 360.0, 0.85, 0.55);
        mesh.colored_vertex(Pos2::new(x, track.top()), c);
        mesh.colored_vertex(Pos2::new(x, track.bottom()), c);
        if i < steps {
            let base = (i * 2) as u32;
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base + 1, base + 3, base + 2);
        }
    }
    painter.add(Shape::mesh(mesh));

    let t = (hue.rem_euclid(360.0) / 360.0).clamp(0.0, 1.0);
    let cx = egui::lerp(track.left()..=track.right(), t);
    let center = Pos2::new(cx, rect.center().y);

    if resp.hovered() || resp.dragged() {
        painter.circle_filled(center, 15.0, Color32::from_black_alpha(18));
    }

    // 透明中空圆环滑钮（可看到下方彩虹颜色）
    painter.circle_stroke(
        center,
        11.0,
        Stroke::new(1.5_f32, Color32::from_black_alpha(110)),
    );
    painter.circle_stroke(center, 9.2, Stroke::new(2.8_f32, Color32::WHITE));

    resp
}

/// M3 刻度滑块（用于日志字号 `10..=20 pt`，下方带离散刻度点）。
pub(super) fn draw_tick_slider(
    ui: &mut Ui,
    p: &M3Palette,
    value: &mut f32,
    min: f32,
    max: f32,
    width: f32,
) -> Response {
    let height = 34.0;
    let (rect, mut resp) =
        ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let track_left = rect.left() + 12.0;
    let track_right = rect.right() - 12.0;
    let track_y = rect.top() + 13.0;

    if (resp.dragged() || resp.clicked())
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let t = ((pos.x - track_left) / (track_right - track_left)).clamp(0.0, 1.0);
        let snapped = (min + t * (max - min)).round().clamp(min, max);
        if (*value - snapped).abs() > f32::EPSILON {
            *value = snapped;
            resp.mark_changed();
        }
    }

    let painter = ui.painter();
    let t = ((*value - min) / (max - min)).clamp(0.0, 1.0);
    let knob_x = egui::lerp(track_left..=track_right, t);

    let inactive_rect = Rect::from_min_max(
        Pos2::new(track_left, track_y - 3.0),
        Pos2::new(track_right, track_y + 3.0),
    );
    painter.rect_filled(inactive_rect, Rounding::same(3.0), p.outline_variant);

    let active_rect = Rect::from_min_max(
        Pos2::new(track_left, track_y - 3.0),
        Pos2::new(knob_x, track_y + 3.0),
    );
    painter.rect_filled(active_rect, Rounding::same(3.0), p.primary);

    // 底部离散刻度圆点
    let steps = (max - min).round() as usize;
    let dot_y = track_y + 13.0;
    for i in 0..=steps {
        let dt = i as f32 / steps.max(1) as f32;
        let dx = egui::lerp(track_left..=track_right, dt);
        painter.circle_filled(Pos2::new(dx, dot_y), 1.6, p.outline);
    }

    if resp.hovered() || resp.dragged() {
        let halo = Rect::from_center_size(Pos2::new(knob_x, track_y), Vec2::new(30.0, 24.0));
        painter.rect_filled(halo, Rounding::same(12.0), p.state_hover());
    }

    // M3 白色圆角滑钮（带轻微投影）
    let shadow = Rect::from_center_size(Pos2::new(knob_x, track_y + 1.0), Vec2::new(22.0, 16.0));
    painter.rect_filled(shadow, Rounding::same(8.0), Color32::from_black_alpha(28));
    let knob = Rect::from_center_size(Pos2::new(knob_x, track_y), Vec2::new(22.0, 16.0));
    painter.rect_filled(knob, Rounding::same(8.0), Color32::WHITE);
    painter.rect_stroke(
        knob,
        Rounding::same(8.0),
        Stroke::new(1.0_f32, Color32::from_black_alpha(38)),
    );

    resp
}

/// M3 胶囊开关组件（用于自动换行等布尔切换）。
pub(crate) fn draw_m3_switch(ui: &mut Ui, p: &M3Palette, on: &mut bool) -> Response {
    let desired = Vec2::new(48.0, 26.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired, Sense::click());
    resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }

    let t = ui.ctx().animate_bool(resp.id, *on);
    let painter = ui.painter();
    let (hover_t, press_t) = animate_button_state(
        ui.ctx(),
        resp.id,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    let track_base = if *on {
        p.primary
    } else {
        p.surface_container_high
    };
    let track_fill = apply_animated_state(track_base, p, hover_t, press_t);
    let track_stroke = if *on {
        Stroke::NONE
    } else {
        Stroke::new(1.5_f32, p.outline)
    };
    painter.rect(rect, Rounding::same(13.0), track_fill, track_stroke);

    let cx = egui::lerp((rect.left() + 13.0)..=(rect.right() - 13.0), t);
    let thumb_r = if *on { 9.5 } else { 7.5 };
    let thumb_color = if *on { p.on_primary } else { p.outline };
    painter.circle_filled(Pos2::new(cx, rect.center().y), thumb_r, thumb_color);

    resp
}

/// 绘制左侧导航栏“日志”文档图标。
pub(super) fn paint_doc_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let half = size * 0.5;
    let w = size * 0.78;
    let l = center.x - w * 0.5;
    let r = center.x + w * 0.5;
    let t = center.y - half;
    let b = center.y + half;
    let fold = size * 0.28;
    let stroke = Stroke::new(1.6_f32, color);

    let pts = vec![
        Pos2::new(l, t),
        Pos2::new(r - fold, t),
        Pos2::new(r, t + fold),
        Pos2::new(r, b),
        Pos2::new(l, b),
        Pos2::new(l, t),
    ];
    painter.add(Shape::line(pts, stroke));
    painter.line_segment(
        [Pos2::new(r - fold, t), Pos2::new(r - fold, t + fold)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(r - fold, t + fold), Pos2::new(r, t + fold)],
        stroke,
    );
    let pad = size * 0.16;
    painter.line_segment(
        [
            Pos2::new(l + pad, center.y + 1.0),
            Pos2::new(r - pad, center.y + 1.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(l + pad, center.y + 5.0),
            Pos2::new(r - pad, center.y + 5.0),
        ],
        stroke,
    );
}

/// 绘制左侧导航栏“设置”齿轮图标。
pub(super) fn paint_gear_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let stroke = Stroke::new(1.6_f32, color);
    let r_outer = size * 0.44;
    let r_mid = size * 0.32;
    let r_inner = size * 0.15;
    painter.circle_stroke(center, r_mid, stroke);
    painter.circle_stroke(center, r_inner, stroke);
    for i in 0..8 {
        let angle = (i as f32) * std::f32::consts::FRAC_PI_4;
        let dir = Vec2::new(angle.cos(), angle.sin());
        painter.line_segment([center + dir * r_mid, center + dir * r_outer], stroke);
    }
}

/// 绘制左侧导航栏“浏览器”地球图标。
pub(super) fn paint_globe_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.44;
    let stroke = Stroke::new(1.5_f32, color);
    painter.circle_stroke(center, r, stroke);
    // 赤道横线
    painter.line_segment(
        [
            Pos2::new(center.x - r, center.y),
            Pos2::new(center.x + r, center.y),
        ],
        Stroke::new(1.25_f32, color),
    );
    // 经线椭圆（用左右弧线近似）
    let mut left_arc = Vec::with_capacity(13);
    let mut right_arc = Vec::with_capacity(13);
    for i in 0..=12 {
        let t = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * (i as f32 / 12.0);
        let y = center.y + r * t.sin();
        let dx = r * 0.48 * t.cos();
        left_arc.push(Pos2::new(center.x - dx, y));
        right_arc.push(Pos2::new(center.x + dx, y));
    }
    painter.add(egui::Shape::line(left_arc, Stroke::new(1.2_f32, color)));
    painter.add(egui::Shape::line(right_arc, Stroke::new(1.2_f32, color)));
}

/// 绘制左侧导航栏“关于”信息圆圈图标。
pub(super) fn paint_info_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let stroke = Stroke::new(1.6_f32, color);
    painter.circle_stroke(center, size * 0.45, stroke);
    painter.circle_filled(Pos2::new(center.x, center.y - size * 0.18), 1.3, color);
    painter.line_segment(
        [
            Pos2::new(center.x, center.y - size * 0.04),
            Pos2::new(center.x, center.y + size * 0.24),
        ],
        Stroke::new(1.8_f32, color),
    );
}

/// 侧栏左下角日 / 夜间圆点切换按钮（太阳 ↔ 弯月平滑形变）。
pub(super) fn draw_theme_orb_button(
    ui: &mut Ui,
    p: &M3Palette,
    is_dark: bool,
    is_zh: bool,
) -> Response {
    let size = 38.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let tip = match (is_dark, is_zh) {
        (true, true) => "切换至日间模式",
        (false, true) => "切换至夜间模式",
        (true, false) => "Switch to Light Mode",
        (false, false) => "Switch to Dark Mode",
    };
    let resp = resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip);

    let base_fill = p.surface_container_high;
    let (hover_t, press_t) = animate_button_state(
        ui.ctx(),
        resp.id,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    let fill = apply_animated_state(base_fill, p, hover_t, press_t);

    let center = rect.center();
    let painter = ui.painter();
    painter.circle_filled(center, size * 0.5, fill);
    painter.circle_stroke(center, size * 0.5, Stroke::new(1.0_f32, p.outline_variant));

    let t = p.dark_t;
    let icon_color = lerp_color(p.primary, p.on_secondary_container, t);

    // 日间太阳光芒（随 dark_t 平滑收缩淡出）
    let ray_vis = (1.0 - t * 1.6).clamp(0.0, 1.0);
    if ray_vis > 0.02 {
        let ray_color = Color32::from_rgba_unmultiplied(
            icon_color.r(),
            icon_color.g(),
            icon_color.b(),
            (255.0 * ray_vis).round() as u8,
        );
        let r_in = 6.2;
        let r_out = 6.2 + 2.8 * ray_vis;
        let rot = t * 0.6;
        for i in 0..8 {
            let a = rot + (i as f32) * std::f32::consts::FRAC_PI_4;
            let dir = Vec2::new(a.cos(), a.sin());
            painter.line_segment(
                [center + dir * r_in, center + dir * r_out],
                Stroke::new(1.6_f32, ray_color),
            );
        }
    }

    // 核心圆盘（日间为太阳圆盘，夜间通过偏移遮罩平滑变为弯月）
    let disc_r = egui::lerp(4.4..=7.2, t);
    painter.circle_filled(center, disc_r, icon_color);

    if t > 0.05 {
        let cut_offset = Vec2::new(egui::lerp(11.5..=3.3, t), egui::lerp(-11.5..=-2.7, t));
        let cut_r = egui::lerp(3.0..=6.2, t);
        painter.circle_filled(center + cut_offset, cut_r, fill);
    }

    // 夜间点缀小星点（随 dark_t 淡入）
    let star_vis = ((t - 0.55) / 0.45).clamp(0.0, 1.0);
    if star_vis > 0.02 {
        let star_color = Color32::from_rgba_unmultiplied(
            icon_color.r(),
            icon_color.g(),
            icon_color.b(),
            (220.0 * star_vis).round() as u8,
        );
        painter.circle_filled(center + Vec2::new(5.6, -5.0), 1.15 * star_vis, star_color);
        painter.circle_filled(center + Vec2::new(7.4, -1.6), 0.85 * star_vis, star_color);
    }

    resp
}
