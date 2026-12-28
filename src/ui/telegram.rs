use crate::tg_proxy::{
    crypto::normalize_secret_hex, detect_lan_ipv4, format_bytes, generate_random_secret_hex,
    transport::{parse_domain_list_strict, CF_WORKER_JS},
    TgProxyConfig,
};
use crate::ui::theme::{
    action_button, glass_card_full, pill_badge, segmented_control, status_dot, toggle_switch,
    BtnKind, ACCENT_ACTIVE_BRIGHT, ACCENT_AMBER, ACCENT_ERROR, ACCENT_MINT, ACCENT_ROSE,
    ACCENT_SKY, CARD_BORDER, INPUT_BG, MODAL_BG, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::ui::{ActiveTab, ZapretApp};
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
                        let addr_label = if app.tg_proxy_status.allow_lan {
                            format!("0.0.0.0:{} (LAN)", app.tg_proxy_status.port)
                        } else {
                            format!("127.0.0.1:{}", app.tg_proxy_status.port)
                        };
                        ui.label(
                            RichText::new(format!("{addr_label} • MTProto -> WS / CF / H2"))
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
                    if action_button(ui, "QR (телефон)", BtnKind::Normal, true)
                        .on_hover_text("Показать QR-код для подключения Telegram на телефоне по Wi-Fi")
                        .clicked()
                    {
                        app.tg_cached_lan_ip =
                            app.tg_proxy_status.lan_ip.clone().or_else(detect_lan_ipv4);
                        app.tg_show_worker_modal = false;
                        app.show_about = false;
                        app.tg_show_qr_modal = true;
                    }
                    let probe_lbl = if app.tg_probing_routes {
                        "Проверка..."
                    } else {
                        "Проверить маршруты"
                    };
                    if action_button(ui, probe_lbl, BtnKind::Normal, !app.tg_probing_routes)
                        .on_hover_text("Быстро проверить Direct WS, Domain Fronting, CF Proxy и CF Worker")
                        .clicked()
                    {
                        if app.is_tg_form_dirty() {
                            match build_config_from_ui(app) {
                                Ok(cfg) => {
                                    app.tg_probing_routes = true;
                                    app.core.spawn_probe_tg_routes(Some(cfg));
                                }
                                Err(err) => app.show_toast(err, true),
                            }
                        } else {
                            app.tg_probing_routes = true;
                            app.core.spawn_probe_tg_routes(None);
                        }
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

                if let Some(report) = app.tg_route_report.clone() {
                    ui.add_space(7.0);
                    let rw = ui.available_width();
                    Frame::new()
                        .fill(INPUT_BG)
                        .stroke(Stroke::new(1.0, CARD_BORDER))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::symmetric(9, 7))
                        .show(ui, |ui| {
                            ui.set_width((rw - 18.0).max(120.0));
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.horizontal(|ui| {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("×")
                                                        .size(13.0)
                                                        .color(TEXT_SECONDARY),
                                                )
                                                .frame(false),
                                            )
                                            .clicked()
                                        {
                                            app.tg_route_report = None;
                                        }
                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&report.summary)
                                                            .size(10.8)
                                                            .strong()
                                                            .color(TEXT_PRIMARY),
                                                    )
                                                    .wrap(),
                                                );
                                            },
                                        );
                                    },
                                );
                            });
                            for item in &report.items {
                                let dot_c = match item.status.as_str() {
                                    "ok" => ACCENT_ACTIVE_BRIGHT,
                                    "fail" => ACCENT_ERROR,
                                    _ => TEXT_MUTED,
                                };
                                let right_txt = if let Some(ms) = item.latency_ms {
                                    format!("{ms} мс")
                                } else if item.status == "skipped" {
                                    "—".to_string()
                                } else {
                                    "Ошибка".to_string()
                                };
                                let right_c = match item.status.as_str() {
                                    "ok" => ACCENT_MINT,
                                    "fail" => ACCENT_ROSE,
                                    _ => TEXT_MUTED,
                                };
                                let row = ui.horizontal(|ui| {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(right_txt)
                                                    .size(10.5)
                                                    .strong()
                                                    .color(right_c),
                                            );
                                            ui.with_layout(
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    status_dot(ui, dot_c, 6.0);
                                                    ui.label(
                                                        RichText::new(&item.name)
                                                            .size(10.8)
                                                            .strong()
                                                            .color(TEXT_PRIMARY),
                                                    );
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(&item.detail)
                                                                .size(10.4)
                                                                .color(TEXT_SECONDARY),
                                                        )
                                                        .truncate(),
                                                    );
                                                },
                                            );
                                        },
                                    );
                                });
                                if let Some(ref note) = item.note {
                                    row.response.on_hover_text(note);
                                }
                            }
                        });
                }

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
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Статистика")
                                        .size(9.8)
                                        .strong()
                                        .color(TEXT_MUTED),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let has_stats = app.tg_proxy_status.total_connections > 0
                                            || app.tg_proxy_status.ws_connections > 0
                                            || app.tg_proxy_status.cf_connections > 0
                                            || app.tg_proxy_status.h2_requests > 0
                                            || app.tg_proxy_status.tcp_fallbacks > 0
                                            || app.tg_proxy_status.bytes_up > 0
                                            || app.tg_proxy_status.bytes_down > 0;
                                        let reset_btn = egui::Button::new(
                                            RichText::new("Сброс").size(10.0).color(if has_stats {
                                                TEXT_SECONDARY
                                            } else {
                                                TEXT_MUTED
                                            }),
                                        )
                                        .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 10))
                                        .stroke(Stroke::new(1.0, CARD_BORDER))
                                        .corner_radius(CornerRadius::same(6))
                                        .min_size(Vec2::new(0.0, 19.0));
                                        if ui
                                            .add_enabled(has_stats, reset_btn)
                                            .on_hover_text("Сбросить счётчики трафика и сессий без перезапуска")
                                            .clicked()
                                        {
                                            app.tg_proxy_status = app.core.reset_tg_proxy_stats();
                                            app.tg_status_last_refresh = Instant::now();
                                            app.show_toast("Статистика TG Proxy сброшена", false);
                                        }
                                    },
                                );
                            });
                            ui.add_space(2.0);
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

                // Доступ из локальной сети (LAN для телефона)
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
                                    RichText::new("Доступ из локальной сети (LAN)")
                                        .size(12.0)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.label(
                                    RichText::new("Слушать 0.0.0.0 для подключения телефона по Wi-Fi")
                                        .size(10.8)
                                        .color(TEXT_SECONDARY),
                                );
                            },
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            toggle_switch(ui, &mut app.tg_allow_lan, true);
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
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Cloudflare Worker (опционально)")
                            .size(11.0)
                            .color(TEXT_SECONDARY),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let code_btn = egui::Button::new(
                            RichText::new("Код Worker").size(10.2).color(ACCENT_SKY),
                        )
                        .fill(Color32::from_rgba_unmultiplied(56, 189, 248, 22))
                        .stroke(Stroke::new(
                            1.0,
                            Color32::from_rgba_unmultiplied(56, 189, 248, 80),
                        ))
                        .corner_radius(CornerRadius::same(6))
                        .min_size(Vec2::new(0.0, 19.0));
                        if ui
                            .add(code_btn)
                            .on_hover_text("Готовый JS-код и инструкция для деплоя на Cloudflare Workers")
                            .clicked()
                        {
                            app.tg_show_qr_modal = false;
                            app.show_about = false;
                            app.tg_show_worker_modal = true;
                        }
                    });
                });
                ui.add_space(2.0);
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
                            app.tg_allow_lan = cfg.allow_lan;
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
        allow_lan: app.tg_allow_lan,
    };
    cfg.validate()?;
    Ok(cfg)
}

pub fn render_tg_qr_modal(app: &mut ZapretApp, ctx: &egui::Context) {
    if !app.tg_show_qr_modal {
        return;
    }

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.tg_show_qr_modal = false;
        return;
    }

    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("tg_qr_backdrop"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let resp = ui.allocate_response(screen.size(), egui::Sense::click());
            ui.painter()
                .rect_filled(screen, 0.0, Color32::from_rgba_unmultiplied(6, 9, 14, 198));
            if resp.clicked() {
                app.tg_show_qr_modal = false;
            }
        });

    egui::Window::new("QR-код Telegram Proxy")
        .id(egui::Id::unique("tg_qr_modal_window"))
        .order(egui::Order::Tooltip)
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(348.0, 0.0))
        .frame(
            Frame::new()
                .fill(MODAL_BG)
                .stroke(Stroke::new(
                    1.0,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 36),
                ))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::same(16)),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Подключить телефон по Wi-Fi")
                            .size(14.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new("Наведите камеру телефона на QR-код")
                            .size(11.0)
                            .color(TEXT_SECONDARY),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("×").size(16.0).color(TEXT_SECONDARY))
                                .frame(false),
                        )
                        .clicked()
                    {
                        app.tg_show_qr_modal = false;
                    }
                });
            });

            ui.add_space(10.0);

            if !app.tg_proxy_config.allow_lan {
                Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 24))
                    .stroke(Stroke::new(
                        1.0,
                        Color32::from_rgba_unmultiplied(245, 158, 11, 88),
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Включите «Доступ из локальной сети (LAN)» в настройках прокси и нажмите «Сохранить», чтобы телефон смог подключиться к этому ПК.",
                                )
                                .size(11.2)
                                .color(ACCENT_AMBER),
                            )
                            .wrap(),
                        );
                    });
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if action_button(ui, "Закрыть", BtnKind::Normal, true).clicked() {
                        app.tg_show_qr_modal = false;
                    }
                });
                return;
            }

            let lan_ip = app.tg_cached_lan_ip.clone();
            let port = app.tg_proxy_config.port;
            let secret = app.tg_proxy_config.secret.clone();
            let lan_link = lan_ip
                .as_deref()
                .map(|ip| crate::tg_proxy::build_tg_proxy_link_for_host(ip, port, &secret));

            let (Some(ip), Some(link)) = (lan_ip, lan_link) else {
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Не удалось определить локальный IPv4-адрес ПК. Проверьте подключение к Wi-Fi / LAN.",
                        )
                        .size(11.2)
                        .color(ACCENT_ROSE),
                    )
                    .wrap(),
                );
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if action_button(ui, "Закрыть", BtnKind::Normal, true).clicked() {
                        app.tg_show_qr_modal = false;
                    }
                    if action_button(ui, "Обновить IP", BtnKind::Accent, true).clicked() {
                        app.tg_cached_lan_ip = detect_lan_ipv4();
                    }
                });
                return;
            };

            let needs_rebuild = app
                .tg_qr_cache
                .as_ref()
                .map(|(k, _, _)| k != &link)
                .unwrap_or(true);
            if needs_rebuild {
                if let Ok(code) =
                    qrcode::QrCode::with_error_correction_level(link.as_bytes(), qrcode::EcLevel::M)
                {
                    let width = code.width();
                    let mut modules = Vec::with_capacity(width * width);
                    for y in 0..width {
                        for x in 0..width {
                            modules.push(code[(x, y)] == qrcode::Color::Dark);
                        }
                    }
                    app.tg_qr_cache = Some((link.clone(), width, modules));
                } else {
                    app.tg_qr_cache = None;
                }
            }

            ui.vertical_centered(|ui| {
                if let Some((_, width, modules)) = app.tg_qr_cache.as_ref() {
                    let width = *width;
                    let quiet = 3usize;
                    let total_mods = (width + quiet * 2) as f32;
                    let px_size = 200.0;
                    let cell = px_size / total_mods;
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::splat(px_size), egui::Sense::hover());
                    let painter = ui.painter();
                    painter.rect_filled(rect, CornerRadius::same(10), Color32::WHITE);
                    for y in 0..width {
                        for x in 0..width {
                            if modules[y * width + x] {
                                let min = egui::Pos2::new(
                                    rect.left() + (x + quiet) as f32 * cell,
                                    rect.top() + (y + quiet) as f32 * cell,
                                );
                                let mrect =
                                    egui::Rect::from_min_size(min, Vec2::splat(cell + 0.35));
                                painter.rect_filled(mrect, 0.0, Color32::from_rgb(15, 23, 42));
                            }
                        }
                    }
                } else {
                    ui.label(
                        RichText::new("Не удалось сформировать QR-код.")
                            .size(11.0)
                            .color(ACCENT_ROSE),
                    );
                }
            });

            ui.add_space(8.0);
            ui.vertical_centered(|ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{ip}:{port}"))
                            .monospace()
                            .size(12.0)
                            .strong()
                            .color(ACCENT_MINT),
                    );
                    let refresh_btn = egui::Button::new(
                        RichText::new("Обновить IP").size(10.0).color(TEXT_SECONDARY),
                    )
                    .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 10))
                    .stroke(Stroke::new(1.0, CARD_BORDER))
                    .corner_radius(CornerRadius::same(6))
                    .min_size(Vec2::new(0.0, 19.0));
                    if ui.add(refresh_btn).clicked() {
                        app.tg_cached_lan_ip = detect_lan_ipv4();
                    }
                });
            });
            ui.add_space(4.0);
            let box_w = ui.available_width();
            Frame::new()
                .fill(INPUT_BG)
                .stroke(Stroke::new(1.0, CARD_BORDER))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.set_width((box_w - 16.0).max(120.0));
                    ui.add(
                        egui::Label::new(
                            RichText::new(&link)
                                .monospace()
                                .size(9.8)
                                .color(TEXT_SECONDARY),
                        )
                        .selectable(true)
                        .wrap(),
                    );
                });

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if action_button(ui, "Копировать ссылку", BtnKind::Accent, true).clicked() {
                    ui.ctx().copy_text(link.clone());
                    app.show_toast("LAN-ссылка tg://proxy скопирована", false);
                }
                let fw_lbl = if app.tg_firewall_busy {
                    "Настройка..."
                } else {
                    "Открыть порт в Firewall"
                };
                if action_button(
                    ui,
                    fw_lbl,
                    BtnKind::Normal,
                    !app.tg_firewall_busy && app.is_admin,
                )
                .on_hover_text(if app.is_admin {
                    "Добавить разрешающее правило TCP для частной сети Windows"
                } else {
                    "Требуются права администратора"
                })
                .clicked()
                {
                    app.tg_firewall_busy = true;
                    app.core.spawn_open_tg_firewall(port);
                }
            });

            if app.is_tg_form_dirty() {
                ui.add_space(5.0);
                ui.label(
                    RichText::new("Есть несохранённые изменения — сохраните настройки, чтобы обновить QR-код.")
                        .size(10.5)
                        .color(ACCENT_AMBER),
                );
            } else if app.tg_proxy_status.state != "running" {
                ui.add_space(5.0);
                ui.label(
                    RichText::new("Не забудьте включить TG Proxy, чтобы телефон смог подключиться.")
                        .size(10.5)
                        .color(ACCENT_AMBER),
                );
            }

            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if action_button(ui, "Закрыть", BtnKind::Normal, true).clicked() {
                    app.tg_show_qr_modal = false;
                }
            });
        });
}

pub fn render_tg_worker_modal(app: &mut ZapretApp, ctx: &egui::Context) {
    if !app.tg_show_worker_modal {
        return;
    }

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.tg_show_worker_modal = false;
        return;
    }

    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("tg_worker_backdrop"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let resp = ui.allocate_response(screen.size(), egui::Sense::click());
            ui.painter()
                .rect_filled(screen, 0.0, Color32::from_rgba_unmultiplied(6, 9, 14, 198));
            if resp.clicked() {
                app.tg_show_worker_modal = false;
            }
        });

    egui::Window::new("Код Cloudflare Worker")
        .id(egui::Id::unique("tg_worker_modal_window"))
        .order(egui::Order::Tooltip)
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(404.0, 0.0))
        .frame(
            Frame::new()
                .fill(MODAL_BG)
                .stroke(Stroke::new(
                    1.0,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 36),
                ))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::same(16)),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Код Cloudflare Worker")
                            .size(14.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new("Личный резервный маршрут для Telegram (бесплатный тариф)")
                            .size(10.8)
                            .color(TEXT_SECONDARY),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("×").size(16.0).color(TEXT_SECONDARY))
                                .frame(false),
                        )
                        .clicked()
                    {
                        app.tg_show_worker_modal = false;
                    }
                });
            });

            ui.add_space(8.0);

            let box_w = ui.available_width();
            Frame::new()
                .fill(Color32::from_rgba_unmultiplied(15, 23, 38, 175))
                .stroke(Stroke::new(1.0, CARD_BORDER))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.set_width((box_w - 20.0).max(120.0));
                    ui.spacing_mut().item_spacing.y = 2.5;
                    for step in [
                        "1. Откройте dash.cloudflare.com → Workers & Pages → Create Worker.",
                        "2. Замените шаблонный код на скрипт ниже и нажмите Deploy.",
                        "3. Вставьте полученный домен (*.workers.dev) в поле «Cloudflare Worker» и сохраните.",
                        "4. Если workers.dev блокируется, добавьте пресет «+ CF Worker» во вкладке «Списки».",
                    ] {
                        ui.add(
                            egui::Label::new(
                                RichText::new(step).size(10.8).color(TEXT_SECONDARY),
                            )
                            .wrap(),
                        );
                    }
                });

            ui.add_space(7.0);

            Frame::new()
                .fill(INPUT_BG)
                .stroke(Stroke::new(1.0, CARD_BORDER))
                .corner_radius(CornerRadius::same(9))
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width((box_w - 16.0).max(120.0));
                    egui::ScrollArea::both()
                        .id_salt("tg_worker_code_scroll")
                        .max_height(185.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(CF_WORKER_JS)
                                        .monospace()
                                        .size(9.8)
                                        .color(TEXT_PRIMARY),
                                )
                                .selectable(true),
                            );
                        });
                });

            ui.add_space(5.0);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Скрипт разрешает подключение только к официальным IP Telegram DC (149.154.*, 91.105.192.*, 91.108.*).",
                    )
                    .size(9.9)
                    .color(TEXT_MUTED),
                )
                .wrap(),
            );

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                if action_button(ui, "Копировать код", BtnKind::Accent, true).clicked() {
                    ui.ctx().copy_text(CF_WORKER_JS.to_string());
                    app.show_toast("Код Cloudflare Worker скопирован", false);
                }
                if action_button(ui, "Cloudflare", BtnKind::Normal, true)
                    .on_hover_text("Открыть dash.cloudflare.com в браузере по умолчанию")
                    .clicked()
                {
                    if let Err(err) = crate::tools::open_cloudflare_dashboard() {
                        app.show_toast(err, true);
                    }
                }
                if action_button(ui, "К спискам", BtnKind::Normal, true)
                    .on_hover_text("Перейти во вкладку «Списки» для добавления пресета CF Worker")
                    .clicked()
                {
                    app.tg_show_worker_modal = false;
                    app.switch_tab(ActiveTab::Lists);
                    if app.current_list_kind != "general" && !app.is_list_dirty() && !app.list_busy
                    {
                        app.switch_list_kind("general".to_string());
                    }
                }
            });
            ui.add_space(6.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if action_button(ui, "Закрыть", BtnKind::Normal, true).clicked() {
                    app.tg_show_worker_modal = false;
                }
            });
        });
}
