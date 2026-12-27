//! 初始化向导桌面 GUI 界面（egui / eframe）。

use super::config_ops::{
    apply_wizard_config_lang, generate_random_secret, load_agreement_text, load_usage_text,
    validate_core_step_lang,
};
use super::{WizardDraft, WizardLang, WizardOutcome, detect_system_lang, step_titles};
use crate::app::gui::{
    ButtonVariant, DEFAULT_HUE, M3Palette, apply_m3_theme, build_app_icon_data, draw_m3_badge,
    draw_m3_pill_button, draw_m3_switch, font_medium, font_mono, font_regular, install_cjk_fonts,
    install_m3_spacing, m3_card,
};
use crate::config;
use crate::paths;
use egui::{
    Align, Context, Frame, Layout, Margin, RichText, Rounding, ScrollArea, Stroke, TextEdit, Ui,
    Vec2,
};
use std::sync::{Arc, Mutex};

struct SetupWizardApp {
    lang: WizardLang,
    step: usize,
    palette: M3Palette,
    agreement_text: String,
    usage_text: String,
    agreement_scrolled_bottom: bool,
    agreement_checked: bool,
    show_passwords: bool,
    draft: WizardDraft,
    saved_to_disk: bool,
    error_banner: Option<String>,
    outcome: Arc<Mutex<WizardOutcome>>,
}

impl SetupWizardApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        outcome: Arc<Mutex<WizardOutcome>>,
        lang: WizardLang,
    ) -> Self {
        install_cjk_fonts(&cc.egui_ctx);
        let palette = M3Palette::from_hue(DEFAULT_HUE, false);
        install_m3_spacing(&cc.egui_ctx);
        apply_m3_theme(&cc.egui_ctx, &palette);
        Self {
            lang,
            step: 0,
            palette,
            agreement_text: load_agreement_text(lang),
            usage_text: load_usage_text(lang),
            agreement_scrolled_bottom: false,
            agreement_checked: false,
            show_passwords: false,
            draft: WizardDraft::default(),
            saved_to_disk: false,
            error_banner: None,
            outcome,
        }
    }

    fn toggle_lang(&mut self, ctx: &Context) {
        self.lang = self.lang.toggle();
        self.agreement_text = load_agreement_text(self.lang);
        self.usage_text = load_usage_text(self.lang);
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(
            self.lang
                .t(
                    "Sanctuary Core 初始化配置向导",
                    "Sanctuary Core Setup Wizard",
                )
                .to_string(),
        ));
    }

    fn set_outcome_and_close(&self, ctx: &Context, result: WizardOutcome) {
        if let Ok(mut guard) = self.outcome.lock() {
            *guard = result;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn build_inline_markdown_job(
        p: &M3Palette,
        text: &str,
        font_size: f32,
        base_color: egui::Color32,
        base_bold: bool,
    ) -> egui::text::LayoutJob {
        let mut job = egui::text::LayoutJob::default();
        let bytes = text.as_bytes();
        let mut i = 0usize;
        let mut bold = base_bold;
        let mut buf = String::new();

        let flush_buf = |job: &mut egui::text::LayoutJob, buf: &mut String, is_bold: bool| {
            if buf.is_empty() {
                return;
            }
            let fmt = egui::TextFormat {
                font_id: if is_bold {
                    font_medium(font_size)
                } else {
                    font_regular(font_size)
                },
                color: if is_bold && !base_bold {
                    p.on_surface
                } else {
                    base_color
                },
                ..Default::default()
            };
            job.append(buf, 0.0, fmt);
            buf.clear();
        };

        while i < bytes.len() {
            if bytes[i] == b'`'
                && let Some(rel_end) = text[i + 1..].find('`') {
                    flush_buf(&mut job, &mut buf, bold);
                    let code_str = &text[i + 1..i + 1 + rel_end];
                    let fmt = egui::TextFormat {
                        font_id: font_mono((font_size - 0.8).max(11.0)),
                        color: p.primary,
                        background: p.surface_container_high,
                        ..Default::default()
                    };
                    job.append(code_str, 0.0, fmt);
                    i = i + 1 + rel_end + 1;
                    continue;
                }
            if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'*' {
                flush_buf(&mut job, &mut buf, bold);
                bold = !bold;
                i += 2;
                continue;
            }
            let ch = text[i..].chars().next().unwrap();
            buf.push(ch);
            i += ch.len_utf8();
        }
        flush_buf(&mut job, &mut buf, bold);
        job
    }

    fn parse_table_row(line: &str) -> Vec<String> {
        let trimmed = line.trim();
        let inner = trimmed
            .strip_prefix('|')
            .unwrap_or(trimmed)
            .strip_suffix('|')
            .unwrap_or(trimmed.strip_prefix('|').unwrap_or(trimmed));
        let mut cells = Vec::new();
        let mut cur = String::new();
        let mut chars = inner.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\\' && chars.peek() == Some(&'|') {
                chars.next();
                cur.push('|');
            } else if c == '|' {
                cells.push(cur.trim().to_string());
                cur.clear();
            } else {
                cur.push(c);
            }
        }
        cells.push(cur.trim().to_string());
        cells
    }

    fn is_table_separator(line: &str) -> bool {
        let trimmed = line.trim();
        if !trimmed.contains('|') {
            return false;
        }
        let cells = Self::parse_table_row(trimmed);
        !cells.is_empty()
            && cells.iter().all(|c| {
                let s = c.trim();
                !s.is_empty()
                    && s.chars().all(|ch| ch == '-' || ch == ':' || ch == ' ')
                    && s.contains('-')
            })
    }

    fn draw_markdown_table(ui: &mut Ui, p: &M3Palette, headers: &[String], rows: &[Vec<String>]) {
        let col_count = headers.len().max(1);
        let avail_w = (ui.available_width() - 4.0).max(320.0);
        let weights: Vec<f32> = match col_count {
            3 => vec![0.20, 0.32, 0.48],
            4 => vec![0.15, 0.27, 0.30, 0.28],
            5 => vec![0.13, 0.22, 0.16, 0.10, 0.39],
            n => vec![1.0 / n as f32; n],
        };
        let cell_pad_x = 8.0;
        let col_widths: Vec<f32> = weights
            .iter()
            .map(|w| (avail_w * w - cell_pad_x * 2.0).max(52.0))
            .collect();

        ui.add_space(4.0);
        Frame::none()
            .fill(p.surface)
            .stroke(Stroke::new(1.0_f32, p.outline_variant))
            .rounding(Rounding::same(10.0))
            .inner_margin(Margin::same(0.0))
            .show(ui, |ui| {
                ui.set_min_width(avail_w);
                ui.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);

                Frame::none()
                    .fill(p.primary_container)
                    .rounding(Rounding {
                        nw: 9.0,
                        ne: 9.0,
                        sw: 0.0,
                        se: 0.0,
                    })
                    .inner_margin(Margin::symmetric(0.0, 7.0))
                    .show(ui, |ui| {
                        ui.set_width(avail_w);
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            for (idx, h) in headers.iter().enumerate() {
                                let w = col_widths.get(idx).copied().unwrap_or(80.0);
                                ui.add_space(cell_pad_x);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(w, 0.0),
                                    Layout::top_down(Align::LEFT),
                                    |ui| {
                                        ui.set_width(w);
                                        let job = Self::build_inline_markdown_job(
                                            p,
                                            h,
                                            12.5,
                                            p.on_primary_container,
                                            true,
                                        );
                                        ui.add(egui::Label::new(job).wrap());
                                    },
                                );
                                ui.add_space(cell_pad_x);
                            }
                        });
                    });

                for (row_idx, row) in rows.iter().enumerate() {
                    let row_bg = if row_idx % 2 == 0 {
                        p.surface
                    } else {
                        p.surface_container
                    };
                    let is_last = row_idx + 1 == rows.len();
                    let (sep_rect, _) =
                        ui.allocate_exact_size(Vec2::new(avail_w, 1.0), egui::Sense::hover());
                    ui.painter().rect_filled(sep_rect, 0.0, p.outline_variant);

                    Frame::none()
                        .fill(row_bg)
                        .rounding(if is_last {
                            Rounding {
                                nw: 0.0,
                                ne: 0.0,
                                sw: 9.0,
                                se: 9.0,
                            }
                        } else {
                            Rounding::ZERO
                        })
                        .inner_margin(Margin::symmetric(0.0, 6.0))
                        .show(ui, |ui| {
                            ui.set_width(avail_w);
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                for idx in 0..col_count {
                                    let w = col_widths.get(idx).copied().unwrap_or(80.0);
                                    let cell = row.get(idx).map(|s| s.as_str()).unwrap_or("");
                                    ui.add_space(cell_pad_x);
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(w, 0.0),
                                        Layout::top_down(Align::LEFT),
                                        |ui| {
                                            ui.set_width(w);
                                            let job = Self::build_inline_markdown_job(
                                                p,
                                                cell,
                                                12.5,
                                                p.on_surface_variant,
                                                false,
                                            );
                                            ui.add(egui::Label::new(job).wrap());
                                        },
                                    );
                                    ui.add_space(cell_pad_x);
                                }
                            });
                        });
                }
            });
        ui.add_space(6.0);
    }

    fn draw_markdown_reader(ui: &mut Ui, p: &M3Palette, text: &str) {
        let lines: Vec<&str> = text.lines().collect();
        let mut i = 0usize;

        while i < lines.len() {
            let raw = lines[i].trim_end();
            let trimmed = raw.trim();

            if trimmed.is_empty() {
                ui.add_space(5.0);
                i += 1;
                continue;
            }

            if let Some(lang) = trimmed.strip_prefix("```") {
                let lang = lang.trim();
                let mut code_lines = Vec::new();
                i += 1;
                while i < lines.len() && !lines[i].trim().starts_with("```") {
                    code_lines.push(lines[i]);
                    i += 1;
                }
                if i < lines.len() {
                    i += 1;
                }
                ui.add_space(4.0);
                Frame::none()
                    .fill(p.surface_container_high)
                    .stroke(Stroke::new(1.0_f32, p.outline_variant))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::symmetric(12.0, 8.0))
                    .show(ui, |ui| {
                        ui.set_min_width((ui.available_width() - 4.0).max(200.0));
                        if !lang.is_empty() {
                            ui.label(RichText::new(lang).font(font_mono(11.0)).color(p.primary));
                            ui.add_space(3.0);
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(code_lines.join("\n"))
                                    .font(font_mono(12.5))
                                    .color(p.on_surface),
                            )
                            .wrap(),
                        );
                    });
                ui.add_space(6.0);
                continue;
            }

            if trimmed.starts_with('|')
                && i + 1 < lines.len()
                && Self::is_table_separator(lines[i + 1])
            {
                let headers = Self::parse_table_row(trimmed);
                i += 2;
                let mut rows = Vec::new();
                while i < lines.len() {
                    let row_trimmed = lines[i].trim();
                    if row_trimmed.is_empty() || !row_trimmed.starts_with('|') {
                        break;
                    }
                    rows.push(Self::parse_table_row(row_trimmed));
                    i += 1;
                }
                Self::draw_markdown_table(ui, p, &headers, &rows);
                continue;
            }

            if trimmed.starts_with("> ") {
                let mut quote_lines = Vec::new();
                while i < lines.len() {
                    if let Some(q) = lines[i].trim().strip_prefix("> ") {
                        quote_lines.push(q.trim());
                        i += 1;
                    } else {
                        break;
                    }
                }
                ui.add_space(4.0);
                Frame::none()
                    .fill(p.surface_container)
                    .stroke(Stroke::new(1.0_f32, p.outline_variant))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::symmetric(12.0, 8.0))
                    .show(ui, |ui| {
                        let job = Self::build_inline_markdown_job(
                            p,
                            &quote_lines.join("\n"),
                            13.0,
                            p.on_surface_variant,
                            false,
                        );
                        ui.add(egui::Label::new(job).wrap());
                    });
                ui.add_space(6.0);
                continue;
            }

            if let Some(h1) = trimmed.strip_prefix("# ") {
                ui.add_space(6.0);
                let job = Self::build_inline_markdown_job(p, h1, 18.0, p.primary, true);
                ui.add(egui::Label::new(job).wrap());
                ui.add_space(4.0);
                i += 1;
                continue;
            }
            if let Some(h2) = trimmed.strip_prefix("## ") {
                ui.add_space(8.0);
                let job = Self::build_inline_markdown_job(p, h2, 15.5, p.on_surface, true);
                ui.add(egui::Label::new(job).wrap());
                ui.add_space(3.0);
                i += 1;
                continue;
            }
            if let Some(h3) = trimmed.strip_prefix("### ") {
                ui.add_space(6.0);
                let job = Self::build_inline_markdown_job(p, h3, 14.0, p.on_surface, true);
                ui.add(egui::Label::new(job).wrap());
                ui.add_space(2.0);
                i += 1;
                continue;
            }

            let leading_spaces = raw.len() - raw.trim_start().len();
            if let Some(item) = raw.trim_start().strip_prefix("- ") {
                let indent = (leading_spaces as f32 * 6.0).min(36.0);
                ui.horizontal_top(|ui| {
                    ui.add_space(indent + 6.0);
                    ui.label(RichText::new("•").font(font_medium(13.5)).color(p.primary));
                    let job = Self::build_inline_markdown_job(
                        p,
                        item.trim(),
                        13.5,
                        p.on_surface_variant,
                        false,
                    );
                    ui.add(egui::Label::new(job).wrap());
                });
                i += 1;
                continue;
            }

            let job =
                Self::build_inline_markdown_job(p, trimmed, 13.5, p.on_surface_variant, false);
            ui.add(egui::Label::new(job).wrap());
            i += 1;
        }
    }

    fn draw_step_header(&mut self, ctx: &Context, ui: &mut Ui) {
        let p = self.palette;
        let lang = self.lang;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(lang.t(
                    "Sanctuary Core 初始化配置向导",
                    "Sanctuary Core Setup Wizard",
                ))
                .font(font_medium(19.0))
                .color(p.on_surface),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if draw_m3_pill_button(ui, &p, lang.toggle_label(), ButtonVariant::Tonal, 26.0)
                    .clicked()
                {
                    self.toggle_lang(ctx);
                }
                ui.add_space(8.0);
                let badge = match lang {
                    WizardLang::Zh => format!("步骤 {} / 8", self.step + 1),
                    WizardLang::En => format!("Step {} / 8", self.step + 1),
                };
                draw_m3_badge(ui, &p, &badge);
            });
        });
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            for (idx, title) in step_titles(self.lang).iter().enumerate() {
                let active = idx == self.step;
                let done = idx < self.step;
                let bg = if active {
                    p.primary
                } else if done {
                    p.primary_container
                } else {
                    p.surface_container_high
                };
                let fg = if active {
                    p.on_primary
                } else if done {
                    p.on_primary_container
                } else {
                    p.on_surface_variant
                };
                Frame::none()
                    .fill(bg)
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Margin::symmetric(8.0, 4.0))
                    .show(ui, |ui| {
                        ui.label(RichText::new(*title).font(font_regular(11.5)).color(fg));
                    });
            }
        });
    }

    fn draw_labeled_input(
        ui: &mut Ui,
        p: &M3Palette,
        label: &str,
        hint: &str,
        value: &mut String,
        password: bool,
    ) {
        ui.horizontal(|ui| {
            ui.add_sized(
                Vec2::new(205.0, 28.0),
                egui::Label::new(
                    RichText::new(label)
                        .font(font_medium(13.5))
                        .color(p.on_surface),
                ),
            );
            let mut edit = TextEdit::singleline(value)
                .desired_width(ui.available_width().max(200.0))
                .hint_text(hint)
                .font(font_mono(13.0));
            if password {
                edit = edit.password(true);
            }
            ui.add(edit);
        });
        ui.add_space(6.0);
    }

    fn draw_step_body(&mut self, ui: &mut Ui) {
        let p = self.palette;
        let lang = self.lang;
        match self.step {
            0 => {
                ui.label(
                    RichText::new(lang.t(
                        "请完整阅读以下基础协议与免责条款（需滑动至底部后方可继续）",
                        "Please read the License Agreement & Terms of Use in full (scroll to the bottom to continue)",
                    ))
                    .font(font_medium(14.5))
                    .color(p.on_surface),
                );
                ui.add_space(8.0);
                let scroll_h = (ui.available_height() - 52.0).max(200.0);
                m3_card(&p).show(ui, |ui| {
                    let output = ScrollArea::vertical()
                        .id_salt("wizard_agreement_scroll")
                        .max_height(scroll_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            Self::draw_markdown_reader(ui, &p, &self.agreement_text);
                        });
                    if output.content_size.y <= output.inner_rect.height() + 4.0
                        || output.state.offset.y + output.inner_rect.height()
                            >= output.content_size.y - 24.0
                    {
                        self.agreement_scrolled_bottom = true;
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(self.agreement_scrolled_bottom, |ui| {
                        ui.checkbox(
                            &mut self.agreement_checked,
                            RichText::new(lang.t(
                                "我已完整阅读并同意《Sanctuary Core 基础协议与免责条款》",
                                "I have read and agree to the Sanctuary Core License Agreement & Terms of Use",
                            ))
                            .font(font_medium(13.5))
                            .color(p.on_surface),
                        );
                    });
                    if !self.agreement_scrolled_bottom {
                        draw_m3_badge(ui, &p, lang.t("请滑动到底部", "Scroll to bottom"));
                    } else {
                        draw_m3_badge(ui, &p, lang.t("已阅读至底部", "Reached bottom"));
                    }
                });
            }
            1 => {
                let paths = paths::app_paths();
                ui.label(
                    RichText::new(lang.t("安装与运行目录确认", "Runtime Directories"))
                        .font(font_medium(15.5))
                        .color(p.on_surface),
                );
                ui.add_space(8.0);
                m3_card(&p).show(ui, |ui| {
                    for (name, val) in [
                        (
                            lang.t("配置文件目录", "Config Directory"),
                            paths.config_dir.display().to_string(),
                        ),
                        (
                            lang.t("持久化数据目录", "Data Directory"),
                            paths.data_dir.display().to_string(),
                        ),
                        (
                            lang.t("数据库目录", "Database Directory"),
                            paths.db_dir.display().to_string(),
                        ),
                        (
                            lang.t("运行日志目录", "Log Directory"),
                            paths.log_dir.display().to_string(),
                        ),
                        (
                            lang.t("协议与使用说明目录", "Docs Directory"),
                            paths.doc_dir.display().to_string(),
                        ),
                    ] {
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                Vec2::new(150.0, 22.0),
                                egui::Label::new(
                                    RichText::new(name)
                                        .font(font_medium(13.0))
                                        .color(p.on_surface),
                                ),
                            );
                            ui.label(
                                RichText::new(val)
                                    .font(font_mono(12.5))
                                    .color(p.on_surface_variant),
                            );
                        });
                        ui.add_space(4.0);
                    }
                });
                ui.add_space(12.0);
                m3_card(&p).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        draw_m3_switch(ui, &p, &mut self.draft.create_desktop_shortcut);
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(lang.t(
                                "安装完成后在桌面添加 Sanctuary Core 快捷方式",
                                "Create a Desktop shortcut for Sanctuary Core",
                            ))
                            .font(font_medium(14.0))
                            .color(p.on_surface),
                        );
                    });
                });
            }
            2 => {
                ui.label(
                    RichText::new(lang.t(
                        "博主账号、服务端口与样式包配置",
                        "Owner Account, Server Port & Theme Pack",
                    ))
                    .font(font_medium(15.5))
                    .color(p.on_surface),
                );
                ui.add_space(8.0);
                ScrollArea::vertical()
                    .id_salt("wizard_core_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        m3_card(&p).show(ui, |ui| {
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("博主用户名 (owner_username)", "Owner Username"),
                                lang.t("例如：owner_name", "e.g. owner_name"),
                                &mut self.draft.owner_username,
                                false,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("博主登录密码 (owner_password)", "Owner Password"),
                                lang.t(
                                    "至少 8 位，需同时包含大小写字母、数字和标点符号",
                                    "At least 8 chars: upper, lower, digit & symbol",
                                ),
                                &mut self.draft.owner_password,
                                !self.show_passwords,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("确认博主密码", "Confirm Password"),
                                lang.t("请再次输入博主登录密码", "Re-enter owner password"),
                                &mut self.draft.owner_password_confirm,
                                !self.show_passwords,
                            );
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    Vec2::new(205.0, 28.0),
                                    egui::Label::new(
                                        RichText::new(lang.t(
                                            "管理密钥 (owner_secret)",
                                            "Owner Secret (owner_secret)",
                                        ))
                                        .font(font_medium(13.5))
                                        .color(p.on_surface),
                                    ),
                                );
                                let avail = (ui.available_width() - 104.0).max(160.0);
                                ui.add(
                                    TextEdit::singleline(&mut self.draft.owner_secret)
                                        .desired_width(avail)
                                        .font(font_mono(13.0)),
                                );
                                if draw_m3_pill_button(
                                    ui,
                                    &p,
                                    lang.t("随机生成", "Generate"),
                                    ButtonVariant::Tonal,
                                    28.0,
                                )
                                .clicked()
                                {
                                    self.draft.owner_secret = generate_random_secret();
                                }
                            });
                            ui.add_space(6.0);
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("服务监听端口 (server_port)", "Server Port (server_port)"),
                                lang.t("默认 30087", "Default 30087"),
                                &mut self.draft.server_port,
                                false,
                            );
                            ui.checkbox(
                                &mut self.show_passwords,
                                RichText::new(lang.t("显示明文密码", "Show passwords"))
                                    .font(font_regular(12.5))
                                    .color(p.on_surface_variant),
                            );
                        });
                        ui.add_space(10.0);
                        m3_card(&p).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                draw_m3_switch(ui, &p, &mut self.draft.import_style_pack);
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new(lang.t(
                                        "导入个性化 style_pack 样式包（可选）",
                                        "Import custom style_pack theme (optional)",
                                    ))
                                    .font(font_medium(14.0))
                                    .color(p.on_surface),
                                );
                            });
                            if self.draft.import_style_pack {
                                ui.add_space(8.0);
                                Self::draw_labeled_input(
                                    ui,
                                    &p,
                                    lang.t("本地 .style 文件夹路径", "Local .style Folder Path"),
                                    lang.t(
                                        "例如：/path/to/MyTheme.style（需包含 style.toml）",
                                        "e.g. /path/to/MyTheme.style (must contain style.toml)",
                                    ),
                                    &mut self.draft.style_pack_source_dir,
                                    false,
                                );
                            } else {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(match lang {
                                        WizardLang::Zh => format!(
                                            "未导入外部样式包，将使用默认样式包：{}",
                                            self.draft.style_pack_name
                                        ),
                                        WizardLang::En => format!(
                                            "Using default built-in style pack: {}",
                                            self.draft.style_pack_name
                                        ),
                                    })
                                    .font(font_regular(12.5))
                                    .color(p.on_surface_variant),
                                );
                            }
                        });
                    });
            }
            3 => {
                ui.label(
                    RichText::new(lang.t(
                        "可选功能开关（可点击「跳过并保持默认」）",
                        "Optional Features (or click \"Skip & Use Defaults\")",
                    ))
                    .font(font_medium(15.5))
                    .color(p.on_surface),
                );
                ui.add_space(10.0);
                m3_card(&p).show(ui, |ui| {
                    for (flag, title, desc) in [
                        (
                            &mut self.draft.enable_music,
                            lang.t(
                                "内置音乐曲库与播放功能 (enable_music)",
                                "Built-in Music Library & Player (enable_music)",
                            ),
                            lang.t(
                                "开启后可上传、管理音频曲库并在站点内播放背景音乐。",
                                "Upload, manage, and play audio tracks directly on your site.",
                            ),
                        ),
                        (
                            &mut self.draft.enable_sync,
                            lang.t(
                                "X / QQ 空间内容同步功能 (enable_sync)",
                                "X / Qzone Content Sync (enable_sync)",
                            ),
                            lang.t(
                                "开启后按配置定时同步 X 推文或 QQ 空间说说、日志与相册。",
                                "Periodically sync posts, diaries, and albums from X or Qzone.",
                            ),
                        ),
                        (
                            &mut self.draft.enable_x_login,
                            lang.t(
                                "通过 X 登录与绑定功能 (enable_x_login)",
                                "Sign in with X (enable_x_login)",
                            ),
                            lang.t(
                                "开启后访客可通过 Supabase OAuth 使用 X 账号登录与绑定。",
                                "Allow visitors to sign in with X via Supabase OAuth.",
                            ),
                        ),
                    ] {
                        ui.horizontal(|ui| {
                            draw_m3_switch(ui, &p, flag);
                            ui.add_space(10.0);
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(title)
                                        .font(font_medium(14.0))
                                        .color(p.on_surface),
                                );
                                ui.label(
                                    RichText::new(desc)
                                        .font(font_regular(12.5))
                                        .color(p.on_surface_variant),
                                );
                            });
                        });
                        ui.add_space(10.0);
                    }
                });
            }
            4 => {
                ui.label(
                    RichText::new(lang.t(
                        "X、QQ 账号与同步凭据配置（可点击「跳过并保持默认」）",
                        "X / QQ Sync Credentials (or click \"Skip & Use Defaults\")",
                    ))
                    .font(font_medium(15.5))
                    .color(p.on_surface),
                );
                ui.add_space(8.0);
                Frame::none()
                    .fill(p.primary_container)
                    .stroke(Stroke::new(1.5_f32, p.primary))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::symmetric(14.0, 10.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(lang.t(
                                "不会上传任何个人信息到在线服务器，若有顾虑请勿填写",
                                "No personal information is uploaded to any online server. Leave blank if you prefer.",
                            ))
                            .font(font_medium(14.0))
                            .strong()
                            .color(p.on_primary_container),
                        );
                    });
                ui.add_space(10.0);
                ScrollArea::vertical()
                    .id_salt("wizard_cred_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        m3_card(&p).show(ui, |ui| {
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("X 用户名 (x_username)", "X Username (x_username)"),
                                lang.t("不含 @，留空不启用", "Without @, leave blank to disable"),
                                &mut self.draft.x_username,
                                false,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                "X API Bearer Token",
                                lang.t("留空则不通过 X API 拉取", "Optional"),
                                &mut self.draft.x_bearer_token,
                                !self.show_passwords,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("X RSS 地址 (x_rss_url)", "X RSS URL (x_rss_url)"),
                                lang.t("可选 RSS 同步地址", "Optional RSS feed URL"),
                                &mut self.draft.x_rss_url,
                                false,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                "Supabase URL",
                                lang.t("用于通过 X 登录，留空关闭", "For X OAuth login, optional"),
                                &mut self.draft.supabase_url,
                                false,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                "Supabase Publishable Key",
                                lang.t("留空关闭", "Optional"),
                                &mut self.draft.supabase_publishable_key,
                                !self.show_passwords,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("QQ 号 (qq_number)", "QQ Number (qq_number)"),
                                lang.t("留空关闭 QQ 空间同步", "Leave blank to disable Qzone sync"),
                                &mut self.draft.qq_number,
                                false,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("QQ 密码 (qq_password)", "QQ Password (qq_password)"),
                                lang.t("仅保存在本地 setting.json", "Stored locally only"),
                                &mut self.draft.qq_password,
                                !self.show_passwords,
                            );
                            Self::draw_labeled_input(
                                ui,
                                &p,
                                lang.t("QQ 空间地址 (qzone_base_url)", "Qzone Base URL"),
                                "https://user.qzone.qq.com",
                                &mut self.draft.qzone_base_url,
                                false,
                            );
                        });
                    });
            }
            5 => {
                ui.label(
                    RichText::new(lang.t(
                        "社区发言规范与反刷屏参数（可点击「跳过并保持默认」）",
                        "Community Anti-Spam Rules (or click \"Skip & Use Defaults\")",
                    ))
                    .font(font_medium(15.5))
                    .color(p.on_surface),
                );
                ui.add_space(10.0);
                m3_card(&p).show(ui, |ui| {
                    Self::draw_labeled_input(
                        ui,
                        &p,
                        lang.t("1 分钟最大发言条数", "Max posts per 1 min"),
                        lang.t("默认 10（<=0 表示关闭检测）", "Default 10 (<=0 disables)"),
                        &mut self.draft.spam_max_per_min,
                        false,
                    );
                    Self::draw_labeled_input(
                        ui,
                        &p,
                        lang.t("5 分钟最大发言条数", "Max posts per 5 min"),
                        lang.t("默认 25（<=0 表示关闭检测）", "Default 25 (<=0 disables)"),
                        &mut self.draft.spam_max_per_5min,
                        false,
                    );
                    Self::draw_labeled_input(
                        ui,
                        &p,
                        lang.t("触发刷屏后自动禁言时长（秒）", "Auto-mute duration (secs)"),
                        lang.t(
                            "默认 7200（即 2 小时，最小 60 秒）",
                            "Default 7200 (min 60s)",
                        ),
                        &mut self.draft.spam_mute_secs,
                        false,
                    );
                });
            }
            6 => {
                ui.label(
                    RichText::new(lang.t(
                        "使用说明（配置已保存，请查阅日常使用与 OBS 推流指引）",
                        "Usage Guide (Configuration saved — review daily usage & OBS streaming guide)",
                    ))
                    .font(font_medium(15.5))
                    .color(p.on_surface),
                );
                ui.add_space(8.0);
                let scroll_h = (ui.available_height() - 12.0).max(200.0);
                m3_card(&p).show(ui, |ui| {
                    ScrollArea::vertical()
                        .id_salt("wizard_usage_scroll")
                        .max_height(scroll_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            Self::draw_markdown_reader(ui, &p, &self.usage_text);
                        });
                });
            }
            _ => {
                let paths = paths::app_paths();
                ui.add_space(16.0);
                m3_card(&p).show(ui, |ui| {
                    ui.label(
                        RichText::new(lang.t(
                            "Sanctuary Core 初始化配置已完成",
                            "Sanctuary Core Setup Complete",
                        ))
                        .font(font_medium(18.0))
                        .color(p.primary),
                    );
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(match lang {
                            WizardLang::Zh => format!(
                                "博主账号：{}    服务端口：{}",
                                self.draft.owner_username.trim(),
                                self.draft.server_port.trim()
                            ),
                            WizardLang::En => format!(
                                "Owner: {}    Port: {}",
                                self.draft.owner_username.trim(),
                                self.draft.server_port.trim()
                            ),
                        })
                        .font(font_medium(14.0))
                        .color(p.on_surface),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(match lang {
                            WizardLang::Zh => format!(
                                "配置文件：{}\n文档目录：{}",
                                config::setting_json_path().display(),
                                paths.doc_dir.display()
                            ),
                            WizardLang::En => format!(
                                "Config File: {}\nDocs Directory: {}",
                                config::setting_json_path().display(),
                                paths.doc_dir.display()
                            ),
                        })
                        .font(font_mono(12.5))
                        .color(p.on_surface_variant),
                    );
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new(lang.t(
                            "您可以现在立即启动 Sanctuary Core，或关闭安装向导稍后手动打开。",
                            "You can launch Sanctuary Core right now or close the wizard and open it later.",
                        ))
                        .font(font_regular(13.5))
                        .color(p.on_surface_variant),
                    );
                });
            }
        }
    }

    fn try_commit_and_advance(&mut self) {
        if !self.saved_to_disk {
            match apply_wizard_config_lang(&self.draft, self.lang) {
                Ok(()) => {
                    self.saved_to_disk = true;
                    self.error_banner = None;
                    self.step = 6;
                }
                Err(e) => {
                    self.error_banner = Some(e);
                }
            }
        } else {
            self.error_banner = None;
            self.step = 6;
        }
    }
}

impl eframe::App for SetupWizardApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let p = self.palette;
        let lang = self.lang;

        egui::TopBottomPanel::top("wizard_top")
            .frame(
                Frame::none()
                    .fill(p.surface)
                    .inner_margin(Margin::symmetric(20.0, 14.0)),
            )
            .show(ctx, |ui| {
                self.draw_step_header(ctx, ui);
            });

        egui::TopBottomPanel::bottom("wizard_bottom")
            .frame(
                Frame::none()
                    .fill(p.surface_container)
                    .stroke(Stroke::new(1.0_f32, p.outline_variant))
                    .inner_margin(Margin::symmetric(20.0, 12.0)),
            )
            .show(ctx, |ui| {
                if let Some(err) = &self.error_banner {
                    ui.label(
                        RichText::new(err)
                            .font(font_medium(13.0))
                            .color(p.log_exception),
                    );
                    ui.add_space(6.0);
                }
                ui.horizontal(|ui| {
                    if self.step > 0 && self.step < 6
                        && draw_m3_pill_button(
                            ui,
                            &p,
                            lang.t("上一步", "Back"),
                            ButtonVariant::Outlined,
                            34.0,
                        )
                        .clicked()
                        {
                            self.error_banner = None;
                            self.step -= 1;
                        }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| match self.step {
                        0 => {
                            let can_next = self.agreement_scrolled_bottom && self.agreement_checked;
                            ui.add_enabled_ui(can_next, |ui| {
                                if draw_m3_pill_button(
                                    ui,
                                    &p,
                                    lang.t("同意并继续", "Agree & Continue"),
                                    ButtonVariant::Filled,
                                    34.0,
                                )
                                .clicked()
                                {
                                    self.error_banner = None;
                                    self.step = 1;
                                }
                            });
                        }
                        1 => {
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("下一步", "Next"),
                                ButtonVariant::Filled,
                                34.0,
                            )
                            .clicked()
                            {
                                self.error_banner = None;
                                self.step = 2;
                            }
                        }
                        2 => {
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("下一步", "Next"),
                                ButtonVariant::Filled,
                                34.0,
                            )
                            .clicked()
                            {
                                match validate_core_step_lang(&self.draft, lang) {
                                    Ok(_) => {
                                        self.error_banner = None;
                                        self.step = 3;
                                    }
                                    Err(e) => self.error_banner = Some(e),
                                }
                            }
                        }
                        3 => {
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("下一步", "Next"),
                                ButtonVariant::Filled,
                                34.0,
                            )
                            .clicked()
                            {
                                self.error_banner = None;
                                self.step = 4;
                            }
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("跳过并保持默认", "Skip & Use Defaults"),
                                ButtonVariant::Tonal,
                                34.0,
                            )
                            .clicked()
                            {
                                self.draft.enable_music = true;
                                self.draft.enable_sync = true;
                                self.draft.enable_x_login = true;
                                self.error_banner = None;
                                self.step = 4;
                            }
                        }
                        4 => {
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("下一步", "Next"),
                                ButtonVariant::Filled,
                                34.0,
                            )
                            .clicked()
                            {
                                self.error_banner = None;
                                self.step = 5;
                            }
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("跳过并保持默认", "Skip & Use Defaults"),
                                ButtonVariant::Tonal,
                                34.0,
                            )
                            .clicked()
                            {
                                self.draft.x_username.clear();
                                self.draft.x_bearer_token.clear();
                                self.draft.x_rss_url.clear();
                                self.draft.supabase_url.clear();
                                self.draft.supabase_publishable_key.clear();
                                self.draft.qq_number.clear();
                                self.draft.qq_password.clear();
                                self.error_banner = None;
                                self.step = 5;
                            }
                        }
                        5 => {
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("保存并继续", "Save & Continue"),
                                ButtonVariant::Filled,
                                34.0,
                            )
                            .clicked()
                            {
                                self.try_commit_and_advance();
                            }
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("跳过并保持默认", "Skip & Use Defaults"),
                                ButtonVariant::Tonal,
                                34.0,
                            )
                            .clicked()
                            {
                                self.draft.spam_max_per_min = "10".to_string();
                                self.draft.spam_max_per_5min = "25".to_string();
                                self.draft.spam_mute_secs = "7200".to_string();
                                self.try_commit_and_advance();
                            }
                        }
                        6 => {
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("下一步", "Next"),
                                ButtonVariant::Filled,
                                34.0,
                            )
                            .clicked()
                            {
                                self.step = 7;
                            }
                        }
                        _ => {
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("立即启动应用", "Launch Sanctuary Core"),
                                ButtonVariant::Filled,
                                34.0,
                            )
                            .clicked()
                            {
                                self.set_outcome_and_close(ctx, WizardOutcome::LaunchApp);
                            }
                            if draw_m3_pill_button(
                                ui,
                                &p,
                                lang.t("关闭安装程序", "Close Wizard"),
                                ButtonVariant::Outlined,
                                34.0,
                            )
                            .clicked()
                            {
                                self.set_outcome_and_close(ctx, WizardOutcome::Exit);
                            }
                        }
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(
                Frame::none()
                    .fill(p.surface)
                    .inner_margin(Margin::symmetric(20.0, 12.0)),
            )
            .show(ctx, |ui| {
                self.draw_step_body(ui);
            });
    }
}

/// 在主线程启动 8 步初始化配置向导，返回用户最终选择（启动应用或退出）。
pub fn run_setup_wizard() -> Result<WizardOutcome, String> {
    let outcome = Arc::new(Mutex::new(WizardOutcome::Exit));
    let outcome_clone = outcome.clone();
    let lang = detect_system_lang();
    let title = lang.t(
        "Sanctuary Core 初始化配置向导",
        "Sanctuary Core Setup Wizard",
    );

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size([860.0, 640.0])
        .with_min_inner_size([640.0, 500.0]);
    if let Some(icon) = build_app_icon_data() {
        viewport = viewport.with_icon(Arc::new(icon));
    }

    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        title,
        native_options,
        Box::new(move |cc| Ok(Box::new(SetupWizardApp::new(cc, outcome_clone, lang)))),
    )
    .map_err(|e| format!("初始化配置向导启动失败: {}", e))?;

    let final_outcome = outcome.lock().map(|g| *g).unwrap_or(WizardOutcome::Exit);
    Ok(final_outcome)
}
