use crate::tg_proxy::{
    crypto::normalize_secret_hex, format_bytes, generate_random_secret_hex,
    transport::parse_domain_list_strict, TgProxyConfig,
};
use crate::ui::theme::{
    action_button, glass_card_full, pill_badge, segmented_control, toggle_switch, BtnKind,
    ACCENT_ACTIVE_BRIGHT, ACCENT_AMBER, ACCENT_MINT, ACCENT_ROSE, ACCENT_SKY, CARD_BORDER,
    INPUT_BG, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::ui::ZapretApp;
use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui, Vec2};
use std::time::{Duration, Instant};

pub fn render_telegram_tab(app: &mut ZapretApp, ui: &mut Ui) {
    let is_running = app.tg_proxy_status.state == "running";
    let draining_active = !is_running && app.tg_proxy_status.active_connections > 0;
    if is_running || draining_active {
        let interval = if is_running {
            Duration::from_millis(1500)
        } else {
            Duration::from_millis(400)
        };
        if app.tg_status_last_refresh.elapsed() >= interval {
            app.tg_proxy_status = app.core.tg_proxy_status_snapshot();
            app.tg_status_last_refresh = Instant::now();
            if app.tg_log_expanded {
                app.tg_log_text = app.core.tg_proxy_logs_snapshot();
            }
        }
        ui.ctx().request_repaint_after(interval);
    }

    egui::ScrollArea::vertical()
        .id_salt("telegram_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(2.0);

            // 1. Статус и быстрые действия
            let (badge_text, badge_bg, badge_border, badge_fg) =
                match app.tg_proxy_status.state.as_str() {
                    "running" => (
                        "Активно",
                        Color32::from_rgba_unmultiplied(16, 185, 129, 40),
                        Color32::from_rgba_unmultiplied(16, 185, 129, 110),
                        ACCENT_MINT,
                    ),
                    "starting" => (
                        "Запуск...",
                        Color32::from_rgba_unmultiplied(245, 158, 11, 36),
                        Color32::from_rgba_unmultiplied(245, 158, 11, 100),
                        ACCENT_AMBER,
                    ),
                    "error" => (
                        "Ошибка",
                        Color32::from_rgba_unmultiplied(239, 68, 68, 36),
                        Color32::from_rgba_unmultiplied(239, 68, 68, 100),
                        ACCENT_ROSE,
                    ),
                    _ => (
                        "Отключён",
                        Color32::from_rgba_unmultiplied(100, 116, 139, 30),
                        Color32::from_rgba_unmultiplied(100, 116, 139, 85),
                        TEXT_SECONDARY,
                    ),
                };

            glass_card_full(ui, None, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Локальный Telegram Proxy")
                                    .size(13.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            pill_badge(ui, badge_text, badge_bg, badge_border, badge_fg);
                        });
                        ui.label(
                            RichText::new(format!(
                                "127.0.0.1:{} • MTProto -> WS / CF / H2",
                                app.tg_proxy_status.port
                            ))
                            .size(11.0)
                            .color(TEXT_SECONDARY),
                        );
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (lbl, kind) = if is_running {
                            ("Отключить", BtnKind::Danger)
                        } else if app.tg_proxy_busy {
                            ("...", BtnKind::Accent)
                        } else {
                            ("Включить", BtnKind::Accent)
                        };
                        if action_button(ui, lbl, kind, !app.tg_proxy_busy).clicked() {
                            app.toggle_tg_proxy();
                        }
                    });
                });

                if let Some(ref err) = app.tg_proxy_status.error {
                    ui.add_space(5.0);
                    ui.add(
                        egui::Label::new(RichText::new(err).size(11.0).color(ACCENT_ROSE)).wrap(),
                    );
                }

                ui.add_space(7.0);
                ui.horizontal_wrapped(|ui| {
                    if action_button(
                        ui,
                        "Открыть в Telegram",
                        BtnKind::Accent,
                        is_running && !app.tg_proxy_busy,
                    )
                    .on_hover_text("Автоматически настроить прокси в Telegram Desktop")
                    .clicked()
                    {
                        if let Err(err) = app.core.open_tg_proxy_in_telegram() {
                            app.show_toast(err, true);
                        }
                    }
                    if action_button(ui, "Копировать ссылку", BtnKind::Normal, true).clicked() {
                        let link = app.tg_proxy_status.link.clone();
                        ui.ctx().copy_text(link);
                        app.show_toast("Ссылка tg://proxy скопирована", false);
                    }
                    if is_running
                        && action_button(ui, "Перезапустить", BtnKind::Normal, !app.tg_proxy_busy)
                            .clicked()
                    {
                        app.tg_proxy_busy = true;
                        app.tg_proxy_status.state = "starting".to_string();
                        app.core.spawn_restart_tg_proxy();
                    }
                });

                if is_running || app.tg_proxy_status.total_connections > 0 {
                    ui.add_space(7.0);
                    let w = ui.available_width();
                    Frame::new()
                        .fill(INPUT_BG)
                        .stroke(Stroke::new(1.0, CARD_BORDER))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::symmetric(9, 6))
                        .show(ui, |ui| {
                            ui.set_width((w - 18.0).max(120.0));
                            ui.columns(3, |cols| {
                                stat_cell(
                                    &mut cols[0],
                                    "Сессии",
                                    &format!(
                                        "{} / {}",
                                        app.tg_proxy_status.active_connections,
                                        app.tg_proxy_status.total_connections
                                    ),
                                    ACCENT_ACTIVE_BRIGHT,
                                );
                                stat_cell(
                                    &mut cols[1],
                                    "WS / CF / H2 / TCP",
                                    &format!(
                                        "{} / {} / {} / {}",
                                        app.tg_proxy_status.ws_connections,
                                        app.tg_proxy_status.cf_connections,
                                        app.tg_proxy_status.h2_requests,
                                        app.tg_proxy_status.tcp_fallbacks
                                    ),
                                    ACCENT_SKY,
                                );
                                stat_cell(
                                    &mut cols[2],
                                    "Трафик (вх/исх)",
                                    &format!(
                                        "{} / {}",
                                        format_bytes(app.tg_proxy_status.bytes_down),
                                        format_bytes(app.tg_proxy_status.bytes_up)
                                    ),
                                    ACCENT_MINT,
                                );
                            });
                        });
                }
            });

            ui.add_space(7.0);

            // 2. Настройки прокси
            let dirty = app.is_tg_form_dirty();
            glass_card_full(ui, None, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Настройки прокси")
                            .size(13.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    if dirty {
                        pill_badge(
                            ui,
                            "Изменено",
                            Color32::from_rgba_unmultiplied(245, 158, 11, 35),
                            Color32::from_rgba_unmultiplied(245, 158, 11, 100),
                            ACCENT_AMBER,
                        );
                    }
                });
                ui.add_space(5.0);

                // Автозапуск TG Proxy
                {
                    let total_w = ui.available_width();
                    let text_w = (total_w - 52.0).max(120.0);
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(text_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.label(
                                    RichText::new("Автозапуск TG Proxy")
                                        .size(12.0)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.label(
                                    RichText::new("Запускать при старте Zapret UI (без админа)")
                                        .size(10.8)
                                        .color(TEXT_SECONDARY),
                                );
                            },
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            toggle_switch(ui, &mut app.tg_auto_start, true);
                        });
                    });
                }

                ui.add_space(6.0);

                // Порт и Secret
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Порт").size(11.0).color(TEXT_SECONDARY));
                        ui.add(
                            egui::TextEdit::singleline(&mut app.tg_port_input)
                                .desired_width(64.0)
                                .margin(Margin::symmetric(8, 5)),
                        );
                    });
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Secret (32 hex)").size(11.0).color(TEXT_SECONDARY));
                        ui.horizontal(|ui| {
                            let sec_w = (ui.available_width() - 88.0).max(100.0);
                            ui.add(
                                egui::TextEdit::singleline(&mut app.tg_secret_input)
                                    .font(egui::FontId::monospace(10.5))
                                    .desired_width(sec_w)
                                    .margin(Margin::symmetric(8, 5)),
                            );
                            if action_button(ui, "Новый", BtnKind::Normal, true).clicked() {
                                app.tg_secret_input = generate_random_secret_hex();
                            }
                        });
                    });
                });

                ui.add_space(6.0);

                // DC -> IP редирект
                ui.label(RichText::new("DC -> IP редирект").size(11.0).color(TEXT_SECONDARY));
                ui.add_space(2.0);
                if let Some(next_mode) = segmented_control(
                    ui,
                    "seg_tg_dc",
                    &[
                        ("auto", "Авто (2 и 4)"),
                        ("dc4", "Только DC 4"),
                        ("none", "Без редиректа"),
                    ],
                    &app.tg_dc_mode,
                    true,
                ) {
                    app.tg_dc_mode = next_mode.to_string();
                }
                if app.tg_dc_mode == "custom" {
                    ui.label(
                        RichText::new(
                            "Активны пользовательские DC-редиректы из config.json (выберите режим выше, чтобы заменить).",
                        )
                        .size(10.4)
                        .color(ACCENT_AMBER),
                    );
                } else {
                    ui.label(
                        RichText::new(
                            "Если не грузятся фото/видео без Premium — выберите «Только DC 4».",
                        )
                        .size(10.4)
                        .color(TEXT_MUTED),
                    );
                }

                ui.add_space(6.0);

                // CF Proxy и HTTP/2 медиа
                ui.columns(2, |cols| {
                    cols[0].horizontal(|ui| {
                        toggle_switch(ui, &mut app.tg_cf_proxy, true);
                        ui.label(RichText::new("CF Proxy").size(11.5).color(TEXT_PRIMARY));
                    });
                    cols[1].horizontal(|ui| {
                        toggle_switch(ui, &mut app.tg_h2_media, app.tg_cf_proxy);
                        ui.label(
                            RichText::new("HTTP/2 медиа")
                                .size(11.5)
                                .color(if app.tg_cf_proxy {
                                    TEXT_PRIMARY
                                } else {
                                    TEXT_MUTED
                                }),
                        );
                    });
                });

                ui.add_space(6.0);

                // Cloudflare Worker
                ui.label(
                    RichText::new("Cloudflare Worker (опционально)")
                        .size(11.0)
                        .color(TEXT_SECONDARY),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut app.tg_worker_input)
                        .hint_text("my-worker.workers.dev, через запятую")
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(8, 5)),
                );
                ui.label(
                    RichText::new("Для доступа к workers.dev добавьте пресет CF Worker во вкладке «Списки».")
                        .size(10.3)
                        .color(TEXT_MUTED),
                );

                ui.add_space(5.0);

                // Свои CF-домены
                ui.label(
                    RichText::new("Свои CF-домены (пусто = автопул)")
                        .size(11.0)
                        .color(TEXT_SECONDARY),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut app.tg_user_domains_input)
                        .hint_text("example.com, через запятую")
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(8, 5)),
                );

                ui.add_space(7.0);
                ui.horizontal(|ui| {
                    let hint = if is_running {
                        "При сохранении прокси перезапустится"
                    } else {
                        "Без прав администратора и без WinDivert"
                    };
                    ui.label(RichText::new(hint).size(10.6).color(TEXT_MUTED));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        if action_button(
                            ui,
                            "Сохранить",
                            BtnKind::Accent,
                            !app.tg_proxy_busy && dirty,
                        )
                        .clicked()
                        {
                            match build_config_from_ui(app) {
                                Ok(cfg) => {
                                    app.tg_proxy_busy = true;
                                    app.core.spawn_save_tg_proxy_config(cfg);
                                }
                                Err(err) => app.show_toast(err, true),
                            }
                        }
                        if dirty
                            && action_button(ui, "Сбросить", BtnKind::Normal, !app.tg_proxy_busy)
                                .clicked()
                        {
                            let cfg = app.tg_proxy_config.clone();
                            app.tg_auto_start = cfg.auto_start;
                            app.tg_port_input = cfg.port.to_string();
                            app.tg_secret_input = cfg.secret;
                            app.tg_dc_mode = dc_mode_from_redirects(&cfg.dc_redirects).to_string();
                            app.tg_cf_proxy = cfg.enable_cf_proxy;
                            app.tg_h2_media = cfg.enable_h2_media;
                            app.tg_worker_input = cfg.cf_worker_domains.join(", ");
                            app.tg_user_domains_input = cfg.cf_user_domains.join(", ");
                        }
                    });
                });
            });

            ui.add_space(7.0);

            // 3. Сворачиваемый лог Telegram Proxy
            glass_card_full(ui, None, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Лог Telegram Proxy")
                                .size(13.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new("Подключения и маршруты (WS / CF / H2 / TCP)")
                                .size(11.0)
                                .color(TEXT_SECONDARY),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let lbl = if app.tg_log_expanded {
                            "Скрыть"
                        } else {
                            "Показать"
                        };
                        if action_button(ui, lbl, BtnKind::Normal, true).clicked() {
                            app.tg_log_expanded = !app.tg_log_expanded;
                            if app.tg_log_expanded {
                                app.tg_log_text = app.core.tg_proxy_logs_snapshot();
                            }
                        }
                    });
                });

                if app.tg_log_expanded {
                    ui.add_space(7.0);
                    ui.horizontal(|ui| {
                        if action_button(ui, "Обновить", BtnKind::Normal, true).clicked() {
                            app.tg_log_text = app.core.tg_proxy_logs_snapshot();
                        }
                        if action_button(
                            ui,
                            "Копировать",
                            BtnKind::Normal,
                            !app.tg_log_text.is_empty(),
                        )
                        .clicked()
                        {
                            ui.ctx().copy_text(app.tg_log_text.clone());
                            app.show_toast("Лог Telegram Proxy скопирован", false);
                        }
                        if action_button(
                            ui,
                            "Очистить",
                            BtnKind::Danger,
                            !app.tg_log_text.is_empty(),
                        )
                        .clicked()
                        {
                            app.core.clear_tg_proxy_logs();
                            app.tg_log_text.clear();
                        }
                    });

                    ui.add_space(6.0);
                    let log_w = ui.available_width();
                    Frame::new()
                        .fill(INPUT_BG)
                        .stroke(Stroke::new(1.0, CARD_BORDER))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width((log_w - 16.0).max(120.0));
                            egui::ScrollArea::vertical()
                                .id_salt("tg_log_scroll")
                                .max_height(135.0)
                                .auto_shrink([false, true])
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    if app.tg_log_text.trim().is_empty() {
                                        ui.label(
                                            RichText::new("Лог пуст — включите TG Proxy и откройте Telegram.")
                                                .size(11.0)
                                                .color(TEXT_MUTED),
                                        );
                                    } else {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&app.tg_log_text)
                                                    .monospace()
                                                    .size(10.3)
                                                    .color(TEXT_SECONDARY),
                                            )
                                            .selectable(true)
                                            .wrap(),
                                        );
                                    }
                                });
                        });
                }
            });

            ui.add_space(8.0);
        });
}

fn stat_cell(ui: &mut Ui, title: &str, value: &str, color: Color32) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(RichText::new(title).size(9.8).color(TEXT_MUTED));
        ui.label(RichText::new(value).size(11.2).strong().color(color));
    });
}

pub fn dc_mode_from_redirects(redirects: &[String]) -> &'static str {
    let norm: Vec<String> = redirects
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if norm.is_empty() {
        return "none";
    }
    if norm.len() == 1 && norm[0] == "4:149.154.167.220" {
        return "dc4";
    }
    if norm.len() == 2
        && norm.iter().any(|s| s == "2:149.154.167.220")
        && norm.iter().any(|s| s == "4:149.154.167.220")
    {
        return "auto";
    }
    "custom"
}

pub fn redirects_from_dc_mode(mode: &str) -> Vec<String> {
    match mode {
        "dc4" => vec!["4:149.154.167.220".to_string()],
        "none" => Vec::new(),
        _ => vec![
            "2:149.154.167.220".to_string(),
            "4:149.154.167.220".to_string(),
        ],
    }
}

fn build_config_from_ui(app: &ZapretApp) -> Result<TgProxyConfig, String> {
    let port: u16 = app
        .tg_port_input
        .trim()
        .parse()
        .map_err(|_| "Порт должен быть числом от 1024 до 65535.".to_string())?;
    let secret = normalize_secret_hex(&app.tg_secret_input)?;
    let dc_redirects = if app.tg_dc_mode == "custom" {
        app.tg_proxy_config.dc_redirects.clone()
    } else {
        redirects_from_dc_mode(&app.tg_dc_mode)
    };
    let worker_domains = parse_domain_list_strict(&app.tg_worker_input)?;
    let user_domains = parse_domain_list_strict(&app.tg_user_domains_input)?;
    let cfg = TgProxyConfig {
        port,
        secret,
        auto_start: app.tg_auto_start,
        dc_redirects,
        enable_cf_proxy: app.tg_cf_proxy,
        enable_h2_media: app.tg_h2_media,
        cf_user_domains: user_domains,
        cf_worker_domains: worker_domains,
    };
    cfg.validate()?;
    Ok(cfg)
}
