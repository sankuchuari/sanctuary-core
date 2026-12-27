//! 桌面 GUI 各主功能页面（日志、设置、关于、反馈弹窗、内置浏览器）。

use super::browser_worker::{BrowserCommand, BrowserEvent};
use super::config_schema::{
    LanguageChoice, hue_preset_display, load_app_setting_fields, load_zone_setting_fields,
    save_app_setting_fields, save_zone_setting_fields,
};
use super::platform::{
    linux_window_rounding, open_dir_in_file_manager, open_url_in_browser, platform_label,
};
use super::theme::{
    DEFAULT_HUE, HUE_PRESETS, M3Palette, font_medium, font_mono, font_regular, hsl, lerp_color,
    m3_card,
};
use super::widgets::{
    ButtonVariant, IconKind, draw_config_section, draw_hue_slider, draw_m3_badge,
    draw_m3_external_link_button, draw_m3_filter_chip, draw_m3_icon_button, draw_m3_pill_button,
    draw_m3_search_box, draw_m3_segmented, draw_m3_switch, draw_m3_text_input,
    draw_m3_toggle_pill, draw_tick_slider, terminal_log_color_for,
};
use super::{
    GITHUB_ISSUES_NEW_URL, GITHUB_REPO_URL, LogLevelFilter, SanctuaryGuiApp, SettingsSubTab,
    StatusNotice,
};
use crate::config;
use crate::logger::{self, LogEntry};
use egui::{
    Align, Align2, Color32, Context, CursorIcon, Frame, Layout, Margin, Pos2, Rect, RichText,
    Rounding, ScrollArea, Sense, Stroke, Ui, Vec2,
};
use std::time::{Duration, Instant};

impl SanctuaryGuiApp {
    pub(super) fn draw_logs_page(&mut self, ui: &mut Ui, p: &M3Palette) {
        let is_zh = self.is_zh();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(if is_zh {
                    "运行日志"
                } else {
                    "Runtime Logs"
                })
                .font(font_medium(21.0))
                .color(p.on_surface),
            );
            ui.add_space(6.0);
            let count_badge = if is_zh {
                format!("{} 条", self.logs.len())
            } else {
                format!("{} entries", self.logs.len())
            };
            draw_m3_badge(ui, p, &count_badge);
        });

        ui.add_space(10.0);

        // 顶部筛选与操作栏（统一 32px 控件高度，垂直居中对齐）
        m3_card(p)
            .inner_margin(Margin::symmetric(14.0, 10.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(7.0, 7.0);

                    draw_m3_search_box(
                        ui,
                        p,
                        &mut self.log_search,
                        if is_zh { "按标签或关键字筛选..." } else { "Filter by tag or keyword..." },
                        196.0,
                    );

                    for (filter, title, accent) in [
                        (LogLevelFilter::All, if is_zh { "全部" } else { "All" }, p.primary),
                        (LogLevelFilter::Info, if is_zh { "正常" } else { "Info" }, p.log_info),
                        (LogLevelFilter::Error, if is_zh { "错误" } else { "Error" }, p.log_warn_err),
                        (LogLevelFilter::Exception, if is_zh { "异常" } else { "Exception" }, p.log_exception),
                    ] {
                        let selected = self.log_level_filter == filter;
                        if draw_m3_filter_chip(ui, p, title, selected, accent).clicked() {
                            self.log_level_filter = filter;
                        }
                    }

                    ui.add_space(4.0);

                    if draw_m3_toggle_pill(
                        ui,
                        p,
                        if is_zh { "自动滚动" } else { "Auto-scroll" },
                        self.log_auto_scroll,
                        p.primary,
                    )
                    .clicked()
                    {
                        self.log_auto_scroll = !self.log_auto_scroll;
                    }

                    let rescan_busy = crate::sync::is_global_rescan_running();
                    let rescan_label = if rescan_busy {
                        if is_zh { "正在全局扫描..." } else { "Rescanning..." }
                    } else {
                        if is_zh { "全局重扫动态" } else { "Global Rescan" }
                    };
                    if draw_m3_toggle_pill(
                        ui,
                        p,
                        rescan_label,
                        rescan_busy,
                        p.primary,
                    )
                    .on_hover_text(if is_zh {
                        "重新扫描起始时间后的所有 QQ 空间说说与 X 推文并补录遗漏动态"
                    } else {
                        "Rescan QZone moments and X posts since start date to backfill missing items"
                    })
                    .clicked()
                        && !rescan_busy
                        && let Err(err) = crate::sync::trigger_global_rescan_background() {
                            logger::error(format!("[Global Rescan] {}", err));
                        }

                    let (copy_icon, copy_tip) = if self.log_copied_hint {
                        (IconKind::Check, if is_zh { "已复制" } else { "Copied" })
                    } else {
                        (IconKind::Copy, if is_zh { "复制全部" } else { "Copy All" })
                    };
                    if draw_m3_icon_button(ui, p, copy_icon, copy_tip, ButtonVariant::Tonal)
                        .clicked()
                    {
                        let all_text = self
                            .logs
                            .iter()
                            .map(LogEntry::formatted_line)
                            .collect::<Vec<_>>()
                            .join("\n");
                        ui.ctx().copy_text(all_text);
                        self.log_copied_hint = true;
                    }

                    if draw_m3_icon_button(
                        ui,
                        p,
                        IconKind::Trash,
                        if is_zh { "清空日志" } else { "Clear Logs" },
                        ButtonVariant::Outlined,
                    )
                        .clicked()
                    {
                        logger::clear();
                        self.logs.clear();
                        self.log_copied_hint = false;
                    }
                });
            });

        ui.add_space(10.0);

        let query = self.log_search.trim().to_ascii_lowercase();
        let filtered: Vec<&LogEntry> = self
            .logs
            .iter()
            .filter(|entry| {
                let lvl = entry.level.to_ascii_uppercase();
                let level_ok = match self.log_level_filter {
                    LogLevelFilter::All => true,
                    LogLevelFilter::Info => lvl == "INFO",
                    LogLevelFilter::Error => lvl == "WARN" || lvl == "ERROR",
                    LogLevelFilter::Exception => {
                        lvl == "EXCEPTION" || lvl == "FATAL" || lvl == "PANIC"
                    }
                };
                if !level_ok {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                entry.tag.to_ascii_lowercase().contains(&query)
                    || entry.message.to_ascii_lowercase().contains(&query)
                    || entry.time_str.contains(&query)
            })
            .collect();

        // 日志输出面板始终采用深色调终端风格（日/夜模式间平滑微调深灰层次）
        let log_bg = lerp_color(
            Color32::from_rgb(22, 25, 32),
            Color32::from_rgb(13, 15, 20),
            p.dark_t,
        );
        let log_border = lerp_color(Color32::from_rgb(46, 51, 64), p.outline_variant, p.dark_t);
        let log_rect = ui.available_rect_before_wrap();
        ui.painter().rect(
            log_rect,
            Rounding::same(16.0),
            log_bg,
            Stroke::new(1.0_f32, log_border),
        );
        let log_inner = log_rect.shrink(14.0);
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(log_inner), |ui| {
            ui.set_clip_rect(log_inner);
            let scroll = if self.gui_setting.log_wrap {
                ScrollArea::vertical()
            } else {
                ScrollArea::both()
            };

            scroll
                .id_salt("sanctuary_logs_scroll")
                .auto_shrink([false, false])
                .stick_to_bottom(self.log_auto_scroll)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let font_size = self.gui_setting.log_font_size;
                    if filtered.is_empty() {
                        ui.label(
                            RichText::new(if is_zh {
                                "暂无匹配的运行日志"
                            } else {
                                "No matching logs"
                            })
                            .font(font_regular(font_size + 1.0))
                            .color(Color32::from_rgb(142, 150, 166)),
                        );
                        return;
                    }
                    for entry in &filtered {
                        let color = terminal_log_color_for(&entry.level);
                        let line = entry.formatted_line();
                        let mut label = egui::Label::new(
                            RichText::new(line).font(font_mono(font_size)).color(color),
                        )
                        .selectable(true);
                        if self.gui_setting.log_wrap {
                            label = label.wrap();
                        } else {
                            label = label.extend();
                        }
                        ui.add(label);
                    }
                });
        });
    }

    pub(super) fn draw_settings_page(&mut self, ui: &mut Ui, p: &M3Palette) {
        let is_zh = self.is_zh();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(if is_zh { "设置" } else { "Settings" })
                    .font(font_medium(21.0))
                    .color(p.on_surface),
            );
            ui.add_space(14.0);
            draw_m3_segmented(
                ui,
                p,
                "settings_sub_tab",
                &mut self.settings_sub,
                &[
                    (
                        SettingsSubTab::Appearance,
                        if is_zh { "界面设置" } else { "Appearance" },
                    ),
                    (
                        SettingsSubTab::Config,
                        if is_zh {
                            "配置设置"
                        } else {
                            "Configuration"
                        },
                    ),
                ],
            );
        });

        ui.add_space(14.0);

        match self.settings_sub {
            SettingsSubTab::Appearance => self.draw_appearance_settings(ui, p),
            SettingsSubTab::Config => self.draw_config_settings(ui, p),
        }
    }

    fn draw_appearance_settings(&mut self, ui: &mut Ui, p: &M3Palette) {
        let mut changed = false;
        let is_zh = self.is_zh();

        ScrollArea::vertical()
            .id_salt("appearance_settings_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 0. 语言设置卡片（与 setting.json 的 language 字段同步）
                m3_card(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(if is_zh { "语言" } else { "Language" })
                            .font(font_medium(16.0))
                            .color(p.on_surface),
                    );
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(if is_zh {
                                "界面与命令行语言"
                            } else {
                                "Interface & CLI Language"
                            })
                            .font(font_regular(14.0))
                            .color(p.on_surface),
                        );
                        ui.add_space(10.0);
                        let auto_label = if is_zh { "跟随系统" } else { "Auto" };
                        if draw_m3_segmented(
                            ui,
                            p,
                            "ui_language_choice",
                            &mut self.language_choice,
                            &[
                                (LanguageChoice::Auto, auto_label),
                                (LanguageChoice::Zh, "中文"),
                                (LanguageChoice::En, "English"),
                            ],
                        ) {
                            let val = self.language_choice.as_setting();
                            if let Err(err) = config::set_setting_language(val) {
                                logger::tagged_error(
                                    "Config",
                                    format!("保存语言设置失败: {}", err),
                                );
                            } else {
                                if let Some(field) =
                                    self.app_fields.iter_mut().find(|f| f.key == "language")
                                {
                                    field.value = val.to_string();
                                }
                            }
                        }
                    });
                });

                ui.add_space(14.0);

                // 1. 外观与色调卡片
                m3_card(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(if is_zh {
                            "外观与色调"
                        } else {
                            "Appearance & Accent"
                        })
                        .font(font_medium(16.0))
                        .color(p.on_surface),
                    );
                    ui.add_space(14.0);

                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(if is_zh { "界面色调" } else { "Accent Hue" })
                                .font(font_regular(14.0))
                                .color(p.on_surface),
                        );
                        ui.add_space(6.0);
                        draw_m3_badge(ui, p, &format!("{}°", self.gui_setting.hue.round() as i32));
                    });

                    ui.add_space(12.0);

                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let swatch_l = egui::lerp(0.48..=0.62, p.dark_t);
                        for &(name, h) in HUE_PRESETS {
                            let swatch = hsl(h, 0.72, swatch_l);
                            let selected = (self.gui_setting.hue - h).abs() < 2.5;
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
                            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                            let painter = ui.painter();
                            if selected {
                                painter.circle_stroke(
                                    rect.center(),
                                    14.0,
                                    Stroke::new(2.0_f32, swatch),
                                );
                                painter.circle_filled(rect.center(), 10.2, swatch);
                            } else {
                                let r = if resp.hovered() { 12.2 } else { 11.2 };
                                painter.circle_filled(rect.center(), r, swatch);
                                if resp.hovered() {
                                    painter.circle_stroke(
                                        rect.center(),
                                        14.0,
                                        Stroke::new(1.2_f32, p.outline),
                                    );
                                }
                            }
                            if resp
                                .on_hover_text(hue_preset_display(name, is_zh))
                                .clicked()
                            {
                                self.gui_setting.hue = h;
                                changed = true;
                            }
                        }
                    });

                    ui.add_space(12.0);

                    ui.horizontal(|ui| {
                        let slider_w = (ui.available_width() - 108.0).clamp(160.0, 440.0);
                        if draw_hue_slider(ui, &mut self.gui_setting.hue, slider_w).changed() {
                            changed = true;
                        }
                        ui.add_space(10.0);
                        if draw_m3_pill_button(
                            ui,
                            p,
                            if is_zh { "恢复默认" } else { "Reset" },
                            ButtonVariant::Tonal,
                            32.0,
                        )
                        .clicked()
                        {
                            self.gui_setting.hue = DEFAULT_HUE;
                            changed = true;
                        }
                    });
                });

                ui.add_space(14.0);

                // 2. 日志显示设置卡片（日志字号刻度滑块 + 自动换行 M3 开关）
                m3_card(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(if is_zh { "日志" } else { "Logs" })
                                .font(font_medium(16.0))
                                .color(p.on_surface),
                        );
                        ui.add_space(10.0);
                        let line_w = ui.available_width().max(20.0);
                        let (r, _) = ui.allocate_exact_size(Vec2::new(line_w, 1.0), Sense::hover());
                        ui.painter().line_segment(
                            [r.left_center(), r.right_center()],
                            Stroke::new(1.0_f32, p.outline_variant),
                        );
                    });

                    ui.add_space(14.0);

                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(96.0, 34.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new(if is_zh {
                                        "日志字号"
                                    } else {
                                        "Log Font Size"
                                    })
                                    .font(font_regular(14.0))
                                    .color(p.on_surface),
                                );
                            },
                        );

                        let slider_w = (ui.available_width() - 78.0).clamp(140.0, 400.0);
                        if draw_tick_slider(
                            ui,
                            p,
                            &mut self.gui_setting.log_font_size,
                            10.0,
                            20.0,
                            slider_w,
                        )
                        .changed()
                        {
                            changed = true;
                        }

                        ui.add_space(12.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(48.0, 34.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{} pt",
                                        self.gui_setting.log_font_size as i32
                                    ))
                                    .font(font_medium(13.5))
                                    .color(p.on_surface),
                                );
                            },
                        );
                    });

                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(96.0, 28.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new(if is_zh { "自动换行" } else { "Word Wrap" })
                                        .font(font_regular(14.0))
                                        .color(p.on_surface),
                                );
                            },
                        );

                        if draw_m3_switch(ui, p, &mut self.gui_setting.log_wrap).changed() {
                            changed = true;
                        }
                    });
                });
            });

        if changed {
            self.gui_setting.save();
        }
    }

    fn draw_config_settings(&mut self, ui: &mut Ui, p: &M3Palette) {
        let is_zh = self.is_zh();
        // 顶部操作栏
        m3_card(p)
            .inner_margin(Margin::symmetric(14.0, 10.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);

                    if draw_m3_pill_button(
                        ui,
                        p,
                        if is_zh { "保存配置" } else { "Save Config" },
                        ButtonVariant::Filled,
                        34.0,
                    )
                    .clicked()
                    {
                        match save_app_setting_fields(&self.app_fields)
                            .and_then(|_| save_zone_setting_fields(&self.zone_fields))
                        {
                            Ok(_) => {
                                if let Some(lf) = self.app_fields.iter().find(|f| f.key == "language") {
                                    self.language_choice = LanguageChoice::from_setting(&lf.value);
                                }
                                logger::tagged_info(
                                    "Config",
                                    "已通过原生 GUI 保存 setting.json 与 owner_source/zone_setting.toml",
                                );
                                self.config_notice = Some(StatusNotice::Ok(
                                    if self.is_zh() {
                                        "配置已保存至磁盘（端口、TLS 与反 DDoS 等启动参数需重启后生效）"
                                    } else {
                                        "Configuration saved (port, TLS, and anti-DDoS changes require restart)"
                                    }
                                    .to_string(),
                                ));
                            }
                            Err(err) => {
                                logger::tagged_error("Config", format!("保存配置失败: {}", err));
                                self.config_notice = Some(StatusNotice::Err(err));
                            }
                        }
                    }

                    if draw_m3_pill_button(
                        ui,
                        p,
                        if is_zh { "重新加载" } else { "Reload" },
                        ButtonVariant::Tonal,
                        34.0,
                    )
                    .clicked()
                    {
                        self.app_fields = load_app_setting_fields();
                        self.zone_fields = load_zone_setting_fields();
                        self.language_choice = LanguageChoice::from_setting(&config::setting_language_raw());
                        self.config_notice = Some(StatusNotice::Ok(
                            if self.is_zh() {
                                "已从磁盘重新加载最新配置文件"
                            } else {
                                "Reloaded latest configuration files from disk"
                            }
                            .to_string(),
                        ));
                    }

                    draw_m3_search_box(
                        ui,
                        p,
                        &mut self.config_search,
                        if is_zh { "筛选配置项或说明..." } else { "Filter keys or descriptions..." },
                        220.0,
                    );
                });

                if let Some(notice) = &self.config_notice {
                    ui.add_space(8.0);
                    let (txt, color) = match notice {
                        StatusNotice::Ok(m) => (m.as_str(), p.log_info),
                        StatusNotice::Err(m) => (m.as_str(), p.log_exception),
                    };
                    ui.label(RichText::new(txt).font(font_regular(12.5)).color(color));
                }
            });

        ui.add_space(12.0);

        let filter = self.config_search.trim().to_ascii_lowercase();
        let card_outer_w = (ui.available_width() - 6.0).max(240.0);
        let narrow = card_outer_w < 580.0;

        ScrollArea::vertical()
            .id_salt("config_settings_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(card_outer_w);
                draw_config_section(
                    ui,
                    p,
                    "setting.json",
                    &config::setting_json_path().display().to_string(),
                    &mut self.app_fields,
                    &filter,
                    narrow,
                    card_outer_w,
                    is_zh,
                );

                ui.add_space(16.0);

                draw_config_section(
                    ui,
                    p,
                    "zone_setting.toml",
                    &config::zone_setting_path().display().to_string(),
                    &mut self.zone_fields,
                    &filter,
                    narrow,
                    card_outer_w,
                    is_zh,
                );

                ui.add_space(16.0);
            });
    }

    pub(super) fn draw_about_page(&mut self, ui: &mut Ui, p: &M3Palette) {
        let is_zh = self.is_zh();
        ui.add_space(6.0);
        m3_card(p).inner_margin(Margin::same(26.0)).show(ui, |ui| {
            ui.set_width(ui.available_width().min(540.0));

            ui.label(
                RichText::new(format!("Sanctuary Core ({})", platform_label()))
                    .font(font_medium(23.0))
                    .color(p.on_surface),
            );
            ui.add_space(12.0);

            ui.label(
                RichText::new(if is_zh {
                    format!("版本: {}", env!("CARGO_PKG_VERSION"))
                } else {
                    format!("Version: {}", env!("CARGO_PKG_VERSION"))
                })
                .font(font_regular(14.5))
                .color(p.on_surface),
            );
            ui.add_space(8.0);

            ui.label(
                RichText::new(if is_zh {
                    "版权所有 © 2025-2026 Sanctuary Project (BSD-3-Clause)"
                } else {
                    "Copyright © 2025-2026 Sanctuary Project (BSD-3-Clause)"
                })
                .font(font_regular(13.5))
                .color(p.on_surface_variant),
            );

            ui.add_space(22.0);

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);

                if draw_m3_external_link_button(
                    ui,
                    p,
                    if is_zh {
                        "前往 GitHub 仓库"
                    } else {
                        "Open GitHub Repository"
                    },
                )
                .clicked()
                {
                    match open_url_in_browser(GITHUB_REPO_URL) {
                        Ok(_) => {
                            self.about_notice = Some(StatusNotice::Ok(if is_zh {
                                format!("已在浏览器打开 {}", GITHUB_REPO_URL)
                            } else {
                                format!("Opened {} in browser", GITHUB_REPO_URL)
                            }));
                        }
                        Err(e) => {
                            logger::tagged_error("GUI", format!("打开浏览器失败: {}", e));
                            self.about_notice = Some(StatusNotice::Err(if is_zh {
                                format!("无法打开浏览器: {}", e)
                            } else {
                                format!("Failed to open browser: {}", e)
                            }));
                        }
                    }
                }

                if draw_m3_pill_button(
                    ui,
                    p,
                    if is_zh {
                        "提交反馈"
                    } else {
                        "Send Feedback"
                    },
                    ButtonVariant::Tonal,
                    40.0,
                )
                .clicked()
                {
                    self.feedback_dialog_open = true;
                }
            });

            if let Some(notice) = &self.about_notice {
                ui.add_space(10.0);
                let (txt, color) = match notice {
                    StatusNotice::Ok(m) => (m.as_str(), p.log_info),
                    StatusNotice::Err(m) => (m.as_str(), p.log_exception),
                };
                ui.label(RichText::new(txt).font(font_regular(12.5)).color(color));
            }
        });
    }

    pub(super) fn draw_feedback_modal(&mut self, ctx: &Context, p: &M3Palette) {
        if !self.feedback_dialog_open {
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.feedback_dialog_open = false;
            return;
        }
        let is_zh = self.is_zh();

        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("sanctuary_feedback_backdrop"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                let scrim = Color32::from_black_alpha(if p.dark { 150 } else { 92 });
                ui.painter()
                    .rect_filled(rect, linux_window_rounding(ctx), scrim);
                if resp.clicked() {
                    self.feedback_dialog_open = false;
                }
            });

        egui::Area::new(egui::Id::new("sanctuary_feedback_modal"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                Frame::none()
                    .fill(p.surface_container_high)
                    .stroke(Stroke::new(1.0_f32, p.outline_variant))
                    .rounding(Rounding::same(20.0))
                    .inner_margin(Margin::symmetric(24.0, 22.0))
                    .show(ui, |ui| {
                        ui.set_width(340.0);

                        ui.label(
                            RichText::new(if is_zh {
                                "提交反馈"
                            } else {
                                "Send Feedback"
                            })
                            .font(font_medium(18.0))
                            .color(p.on_surface),
                        );
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(if is_zh {
                                "如遇崩溃或功能异常，请附带最近的log文件"
                            } else {
                                "Please attach recent log files when reporting a crash or bug."
                            })
                            .font(font_regular(14.0))
                            .color(p.on_surface_variant),
                        );

                        ui.add_space(22.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
                            if draw_m3_pill_button(
                                ui,
                                p,
                                if is_zh { "查看日志" } else { "Open Logs" },
                                ButtonVariant::Outlined,
                                36.0,
                            )
                            .clicked()
                            {
                                let dir = logger::log_dir();
                                match open_dir_in_file_manager(&dir) {
                                    Ok(_) => {
                                        self.about_notice = Some(StatusNotice::Ok(if is_zh {
                                            format!("已打开日志目录 {}", dir.display())
                                        } else {
                                            format!("Opened logs folder {}", dir.display())
                                        }));
                                    }
                                    Err(e) => {
                                        logger::tagged_error(
                                            "GUI",
                                            format!("打开日志目录失败: {}", e),
                                        );
                                        self.about_notice = Some(StatusNotice::Err(if is_zh {
                                            format!("无法打开日志目录: {}", e)
                                        } else {
                                            format!("Failed to open logs folder: {}", e)
                                        }));
                                    }
                                }
                            }

                            if draw_m3_pill_button(
                                ui,
                                p,
                                if is_zh { "提交反馈" } else { "Open Issues" },
                                ButtonVariant::Filled,
                                36.0,
                            )
                            .clicked()
                            {
                                match open_url_in_browser(GITHUB_ISSUES_NEW_URL) {
                                    Ok(_) => {
                                        self.about_notice = Some(StatusNotice::Ok(if is_zh {
                                            format!("已在浏览器打开 {}", GITHUB_ISSUES_NEW_URL)
                                        } else {
                                            format!("Opened {} in browser", GITHUB_ISSUES_NEW_URL)
                                        }));
                                        self.feedback_dialog_open = false;
                                    }
                                    Err(e) => {
                                        logger::tagged_error(
                                            "GUI",
                                            format!("打开反馈页面失败: {}", e),
                                        );
                                        self.about_notice = Some(StatusNotice::Err(if is_zh {
                                            format!("无法打开浏览器: {}", e)
                                        } else {
                                            format!("Failed to open browser: {}", e)
                                        }));
                                    }
                                }
                            }
                        });
                    });
            });
    }

    pub(super) fn drain_browser_events(&mut self, ctx: &Context) {
        while let Ok(evt) = self.browser_evt_rx.try_recv() {
            match evt {
                BrowserEvent::Frame(img, w, h) => {
                    self.browser_capture_in_flight = false;
                    self.browser_frame_size = (w.max(1), h.max(1));
                    if let Some(tex) = &mut self.browser_texture {
                        tex.set(img, egui::TextureOptions::LINEAR);
                    } else {
                        self.browser_texture = Some(ctx.load_texture(
                            "chromium_live_viewport",
                            img,
                            egui::TextureOptions::LINEAR,
                        ));
                    }
                }
                BrowserEvent::CaptureDone => {
                    self.browser_capture_in_flight = false;
                }
                BrowserEvent::Notice(notice) => {
                    self.browser_notice = Some(notice);
                }
            }
        }
    }

    fn request_browser_capture(&mut self, force: bool) {
        if self.browser_capture_in_flight && !force {
            return;
        }
        if !force && self.browser_last_capture.elapsed() < Duration::from_millis(520) {
            return;
        }
        self.browser_capture_in_flight = true;
        self.browser_last_capture = Instant::now();
        let _ = self.browser_cmd_tx.send(BrowserCommand::Capture);
    }

    pub(super) fn draw_browser_page(&mut self, ui: &mut Ui, p: &M3Palette) {
        let is_zh = self.is_zh();
        let status = crate::sync::qzone_sync::chromium_status_snapshot();
        if !status.url.is_empty() && status.url != self.browser_synced_url {
            self.browser_synced_url = status.url.clone();
            if self.browser_url_input.trim().is_empty() {
                self.browser_url_input = status.url.clone();
            }
        }

        if status.running {
            self.request_browser_capture(false);
        }

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(if is_zh {
                    "Chromium 浏览器"
                } else {
                    "Chromium Browser"
                })
                .font(font_medium(21.0))
                .color(p.on_surface),
            );
            ui.add_space(6.0);
            let badge_text = if status.needs_login {
                if is_zh {
                    format!("等待登录验证 · CDP :{}", status.port)
                } else {
                    format!("Login Required · CDP :{}", status.port)
                }
            } else if status.running {
                if is_zh {
                    format!("运行中 · CDP :{}", status.port)
                } else {
                    format!("Running · CDP :{}", status.port)
                }
            } else if is_zh {
                "未运行".to_string()
            } else {
                "Stopped".to_string()
            };
            draw_m3_badge(ui, p, &badge_text);
        });

        ui.add_space(10.0);

        m3_card(p)
            .inner_margin(Margin::symmetric(14.0, 10.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(7.0, 7.0);

                    let url_w = (ui.available_width() - 290.0).clamp(160.0, 420.0);
                    let resp = draw_m3_text_input(
                        ui,
                        p,
                        &mut self.browser_url_input,
                        "https://user.qzone.qq.com",
                        url_w,
                    );
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        let u = self.browser_url_input.trim().to_string();
                        if !u.is_empty() {
                            if status.running {
                                let _ = self.browser_cmd_tx.send(BrowserCommand::Navigate(u));
                            } else {
                                let _ = self.browser_cmd_tx.send(BrowserCommand::Start(Some(u)));
                            }
                        }
                    }

                    if draw_m3_pill_button(
                        ui,
                        p,
                        if is_zh { "前往" } else { "Go" },
                        ButtonVariant::Tonal,
                        32.0,
                    )
                    .clicked()
                    {
                        let u = self.browser_url_input.trim().to_string();
                        let target = if u.is_empty() { None } else { Some(u.clone()) };
                        if status.running {
                            if let Some(go) = target {
                                let _ = self.browser_cmd_tx.send(BrowserCommand::Navigate(go));
                            }
                        } else {
                            let _ = self.browser_cmd_tx.send(BrowserCommand::Start(target));
                        }
                    }

                    if status.running {
                        if draw_m3_pill_button(
                            ui,
                            p,
                            if is_zh { "刷新" } else { "Reload" },
                            ButtonVariant::Outlined,
                            32.0,
                        )
                        .clicked()
                        {
                            let _ = self.browser_cmd_tx.send(BrowserCommand::Reload);
                        }
                        if status.manual
                            && draw_m3_pill_button(
                                ui,
                                p,
                                if is_zh { "关闭" } else { "Stop" },
                                ButtonVariant::Outlined,
                                32.0,
                            )
                            .clicked()
                            {
                                let _ = self.browser_cmd_tx.send(BrowserCommand::Stop);
                                self.browser_texture = None;
                            }
                    } else if draw_m3_pill_button(
                        ui,
                        p,
                        if is_zh {
                            "启动浏览器"
                        } else {
                            "Launch Browser"
                        },
                        ButtonVariant::Filled,
                        32.0,
                    )
                    .clicked()
                    {
                        let target = if self.browser_url_input.trim().is_empty() {
                            None
                        } else {
                            Some(self.browser_url_input.trim().to_string())
                        };
                        let _ = self.browser_cmd_tx.send(BrowserCommand::Start(target));
                    }
                });

                if status.running {
                    ui.add_space(7.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(7.0, 6.0);
                        let input_w = (ui.available_width() - 240.0).clamp(140.0, 320.0);
                        let text_resp = draw_m3_text_input(
                            ui,
                            p,
                            &mut self.browser_text_input,
                            if is_zh {
                                "向页面焦点输入框发送文字..."
                            } else {
                                "Send text to focused input..."
                            },
                            input_w,
                        );
                        let send_enter =
                            text_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if send_enter
                            || draw_m3_pill_button(
                                ui,
                                p,
                                if is_zh { "输入" } else { "Type" },
                                ButtonVariant::Tonal,
                                30.0,
                            )
                            .clicked()
                        {
                            let txt = std::mem::take(&mut self.browser_text_input);
                            if !txt.is_empty() {
                                let _ = self.browser_cmd_tx.send(BrowserCommand::InsertText(txt));
                            }
                        }
                        if draw_m3_pill_button(
                            ui,
                            p,
                            if is_zh { "回车" } else { "Enter" },
                            ButtonVariant::Outlined,
                            30.0,
                        )
                        .clicked()
                        {
                            let _ = self
                                .browser_cmd_tx
                                .send(BrowserCommand::PressKey("Enter".to_string()));
                        }
                        if draw_m3_pill_button(
                            ui,
                            p,
                            if is_zh { "退格" } else { "Backspace" },
                            ButtonVariant::Outlined,
                            30.0,
                        )
                        .clicked()
                        {
                            let _ = self
                                .browser_cmd_tx
                                .send(BrowserCommand::PressKey("Backspace".to_string()));
                        }
                    });
                }

                if let Some(notice) = &self.browser_notice {
                    ui.add_space(6.0);
                    let (txt, color) = match notice {
                        StatusNotice::Ok(s) => (s.as_str(), p.log_info),
                        StatusNotice::Err(s) => (s.as_str(), p.log_exception),
                    };
                    ui.label(RichText::new(txt).font(font_regular(12.5)).color(color));
                }
            });

        ui.add_space(10.0);

        let avail_h = ui.available_height().max(220.0);
        Frame::none()
            .fill(p.surface_container)
            .stroke(Stroke::new(1.0_f32, p.outline_variant))
            .rounding(Rounding::same(16.0))
            .inner_margin(Margin::same(8.0))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(ui.available_width(), (avail_h - 18.0).max(200.0)));
                if status.running {
                    if let Some(tex) = &self.browser_texture {
                        let (fw, fh) = self.browser_frame_size;
                        let aspect = fw as f32 / fh.max(1) as f32;
                        let max_w = ui.available_width().max(120.0);
                        let max_h = ui.available_height().max(120.0);
                        let (disp_w, disp_h) = if max_w / max_h > aspect {
                            (max_h * aspect, max_h)
                        } else {
                            (max_w, max_w / aspect)
                        };
                        ui.centered_and_justified(|ui| {
                            let (img_rect, resp) = ui.allocate_exact_size(
                                Vec2::new(disp_w, disp_h),
                                Sense::click(),
                            );
                            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                            ui.painter().image(
                                tex.id(),
                                img_rect,
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );

                            if resp.clicked()
                                && let Some(pos) = resp.interact_pointer_pos() {
                                    let nx = ((pos.x - img_rect.left()) / img_rect.width())
                                        .clamp(0.0, 1.0);
                                    let ny = ((pos.y - img_rect.top()) / img_rect.height())
                                        .clamp(0.0, 1.0);
                                    let cx = nx as f64 * fw as f64;
                                    let cy = ny as f64 * fh as f64;
                                    let _ = self
                                        .browser_cmd_tx
                                        .send(BrowserCommand::Click(cx, cy));
                                }

                            if resp.hovered() {
                                let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
                                if scroll_y.abs() > 1.0
                                    && let Some(pos) = ui.input(|i| i.pointer.hover_pos()) {
                                        let nx = ((pos.x - img_rect.left()) / img_rect.width())
                                            .clamp(0.0, 1.0);
                                        let ny = ((pos.y - img_rect.top()) / img_rect.height())
                                            .clamp(0.0, 1.0);
                                        let cx = nx as f64 * fw as f64;
                                        let cy = ny as f64 * fh as f64;
                                        let _ = self.browser_cmd_tx.send(BrowserCommand::Scroll(
                                            cx,
                                            cy,
                                            (-scroll_y * 2.5) as f64,
                                        ));
                                    }
                            }
                        });
                    } else {
                        ui.centered_and_justified(|ui| {
                            ui.label(
                                RichText::new(if is_zh {
                                    "正在连接后台 Chromium 画面..."
                                } else {
                                    "Connecting to headless Chromium viewport..."
                                })
                                .font(font_regular(14.0))
                                .color(p.on_surface_variant),
                            );
                        });
                    }
                } else {
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(if is_zh {
                                    "后台 Chromium 当前未运行"
                                } else {
                                    "Background Chromium is not running"
                                })
                                .font(font_medium(15.0))
                                .color(p.on_surface),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(if is_zh {
                                    "点击上方「启动浏览器」可手动登录 QQ 空间；当 QZone Sync 需要扫码验证时，也会自动在此处显示画面。"
                                } else {
                                    "Click Launch Browser above to sign in to QZone manually, or wait for QZone Sync to open it automatically when login verification is needed."
                                })
                                .font(font_regular(13.0))
                                .color(p.on_surface_variant),
                            );
                        });
                    });
                }
            });
    }
}
