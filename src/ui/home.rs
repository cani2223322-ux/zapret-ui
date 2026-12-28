use crate::admin;
use crate::autotest::AutotestMode;
use crate::process::format_uptime;
use crate::ui::theme::{
    action_button, glass_card_full, paint_folder_icon, paint_power_stage, paint_service_badge,
    paint_star_icon, paint_warn_icon, pill_badge, state_accent, status_dot, BtnKind,
    ACCENT_ACTIVE_BRIGHT, ACCENT_AMBER, ACCENT_ERROR, ACCENT_MINT, ACCENT_ROSE, ACCENT_SKY,
    ACCENT_WARN, CARD_BORDER, INPUT_BG, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::ui::{ActiveTab, ServiceUiState, ZapretApp};
use egui::{Color32, CornerRadius, Frame, Margin, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};

pub fn render_home_tab(app: &mut ZapretApp, ui: &mut Ui) {
    let is_testing = app.autotest.active;
    let proc_state_owned = if is_testing {
        "testing".to_string()
    } else {
        app.process.state.clone()
    };
    let proc_state = proc_state_owned.as_str();

    if matches!(proc_state, "running" | "starting" | "testing") {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(33));
    }

    egui::ScrollArea::vertical()
        .id_salt("home_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(2.0);

            // 1. Баннер отсутствия прав администратора (с кнопкой перезапуска от админа)
            if !app.is_admin {
                let full_w = ui.available_width();
                Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 26))
                    .stroke(Stroke::new(
                        1.0,
                        Color32::from_rgba_unmultiplied(245, 158, 11, 90),
                    ))
                    .corner_radius(CornerRadius::same(11))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width((full_w - 20.0).max(120.0));
                        ui.horizontal(|ui| {
                            paint_warn_icon(ui, ACCENT_WARN);
                            ui.label(
                                RichText::new("Нужны права администратора для WinDivert")
                                    .size(11.5)
                                    .color(ACCENT_AMBER),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if action_button(ui, "От админа", BtnKind::Accent, true)
                                        .on_hover_text(
                                            "Перезапустить Zapret UI с правами администратора",
                                        )
                                        .clicked()
                                    {
                                        match admin::relaunch_as_admin() {
                                            Ok(()) => app.core.request_graceful_exit(),
                                            Err(err) => app.show_toast(err, true),
                                        }
                                    }
                                },
                            );
                        });
                    });
                ui.add_space(4.0);
            }

            // 2. Баннер dir_error (если пользовательская папка пропала/повреждена)
            if let Some(dir_err) = app.dir_error.clone() {
                let full_w = ui.available_width();
                Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(239, 68, 68, 22))
                    .stroke(Stroke::new(
                        1.0,
                        Color32::from_rgba_unmultiplied(239, 68, 68, 82),
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width((full_w - 20.0).max(120.0));
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&dir_err).size(11.0).color(ACCENT_ROSE),
                                )
                                .wrap(),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("×").size(13.0).color(ACCENT_ROSE),
                                            )
                                            .frame(false),
                                        )
                                        .clicked()
                                    {
                                        app.dir_error = None;
                                    }
                                },
                            );
                        });
                    });
                ui.add_space(4.0);
            }

            // 3. Главная секция: кнопка питания и статус
            ui.add_space(if app.is_admin && app.dir_error.is_none() {
                14.0
            } else {
                4.0
            });
            ui.vertical_centered(|ui| {
                let time = ui.input(|i| i.time);
                let power_disabled = is_testing || app.busy;
                let resp = paint_power_stage(ui, proc_state, power_disabled, time);
                if resp.clicked() && !power_disabled {
                    app.toggle_power();
                }

                ui.add_space(6.0);

                let (title, subtitle, full_error) = build_status_texts(app, proc_state);
                let title_galley = ui.painter().layout_no_wrap(
                    title.clone(),
                    egui::FontId::proportional(19.0),
                    TEXT_PRIMARY,
                );
                let row_w = title_galley.size().x + 20.0;
                ui.horizontal(|ui| {
                    let pad = ((ui.available_width() - row_w) * 0.5).max(0.0);
                    ui.add_space(pad);
                    status_dot(ui, state_accent(proc_state), 8.0);
                    ui.label(
                        RichText::new(title)
                            .size(19.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                });

                ui.add_space(2.0);
                let sub_color = if proc_state == "error" {
                    ACCENT_ROSE
                } else {
                    TEXT_SECONDARY
                };
                let sub_resp = ui.add(
                    egui::Label::new(RichText::new(&subtitle).size(12.0).color(sub_color)).wrap(),
                );
                if let Some(ref err_text) = full_error {
                    sub_resp.on_hover_text(err_text);
                    if err_text.chars().count() > 64 {
                        ui.add_space(2.0);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Скопировать полный текст ошибки")
                                        .size(11.0)
                                        .color(ACCENT_SKY),
                                )
                                .frame(false),
                            )
                            .clicked()
                        {
                            ui.ctx().copy_text(err_text.clone());
                            app.show_toast("Текст ошибки скопирован", false);
                        }
                    }
                }
            });

            ui.add_space(10.0);

            // 4. Блок «Статус сервисов» (Discord + YouTube строго в 2 ровные колонки)
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("СТАТУС СЕРВИСОВ")
                        .size(10.5)
                        .strong()
                        .color(TEXT_MUTED),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let refresh_label = if app.checking_services {
                        "Проверка..."
                    } else {
                        "Обновить"
                    };
                    if action_button(ui, refresh_label, BtnKind::Normal, !app.checking_services)
                        .clicked()
                    {
                        app.trigger_refresh_services();
                    }
                });
            });
            ui.add_space(5.0);

            let discord_snap = app.discord_state.clone();
            let discord_voice_snap = app.discord_voice_state.clone();
            let discord_voice_detail = app.discord_voice_detail.clone();
            let youtube_snap = app.youtube_state.clone();
            ui.columns(2, |cols| {
                cols[0].spacing_mut().item_spacing.y = 4.0;
                render_service_card(
                    &mut cols[0],
                    "Discord",
                    true,
                    &discord_snap,
                    Some((&discord_voice_snap, discord_voice_detail.as_deref())),
                );
                cols[1].spacing_mut().item_spacing.y = 4.0;
                render_service_card(&mut cols[1], "YouTube", false, &youtube_snap, None);
            });

            ui.add_space(6.0);

            // Компактная строка статуса встроенного Telegram Proxy
            {
                let tg_running = app.tg_proxy_status.state == "running";
                let tg_starting = app.tg_proxy_status.state == "starting";
                let tg_err = app.tg_proxy_status.state == "error";
                let (dot_c, border_tint, sub_text, sub_color) = if tg_running {
                    let text = if app.tg_proxy_status.allow_lan {
                        format!("LAN :{}", app.tg_proxy_status.port)
                    } else {
                        format!("127.0.0.1:{}", app.tg_proxy_status.port)
                    };
                    (
                        ACCENT_ACTIVE_BRIGHT,
                        Some(Color32::from_rgba_unmultiplied(16, 185, 129, 60)),
                        text,
                        ACCENT_MINT,
                    )
                } else if tg_starting {
                    (
                        ACCENT_AMBER,
                        Some(Color32::from_rgba_unmultiplied(245, 158, 11, 55)),
                        "Запуск...".to_string(),
                        ACCENT_AMBER,
                    )
                } else if tg_err {
                    (
                        ACCENT_ERROR,
                        Some(Color32::from_rgba_unmultiplied(239, 68, 68, 65)),
                        "Ошибка".to_string(),
                        ACCENT_ROSE,
                    )
                } else {
                    (TEXT_MUTED, None, "Выкл".to_string(), TEXT_MUTED)
                };
                glass_card_full(ui, border_tint, |ui| {
                    ui.horizontal(|ui| {
                        status_dot(ui, dot_c, 7.0);
                        ui.label(
                            RichText::new("Telegram Proxy")
                                .size(12.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        let sub_resp =
                            ui.label(RichText::new(sub_text).size(11.0).color(sub_color));
                        if tg_err {
                            if let Some(ref err) = app.tg_proxy_status.error {
                                sub_resp.on_hover_text(err);
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            if tg_running {
                                if action_button(ui, "Выкл", BtnKind::Danger, !app.tg_proxy_busy)
                                    .clicked()
                                {
                                    app.toggle_tg_proxy();
                                }
                                if action_button(ui, "В TG", BtnKind::Accent, !app.tg_proxy_busy)
                                    .on_hover_text("Открыть настройку прокси в Telegram Desktop")
                                    .clicked()
                                {
                                    if let Err(err) = app.core.open_tg_proxy_in_telegram() {
                                        app.show_toast(err, true);
                                    }
                                }
                            } else {
                                if action_button(ui, "Настроить", BtnKind::Normal, true).clicked() {
                                    app.switch_tab(ActiveTab::Telegram);
                                }
                                let enable_lbl = if tg_starting || app.tg_proxy_busy {
                                    "..."
                                } else {
                                    "Вкл"
                                };
                                if action_button(
                                    ui,
                                    enable_lbl,
                                    BtnKind::Accent,
                                    !app.tg_proxy_busy,
                                )
                                .clicked()
                                {
                                    app.toggle_tg_proxy();
                                }
                            }
                        });
                    });
                });
            }

            ui.add_space(10.0);

            // 5. Блок «Стратегия обхода» и папка zapret
            glass_card_full(ui, None, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("СТРАТЕГИЯ ОБХОДА")
                            .size(10.5)
                            .strong()
                            .color(TEXT_MUTED),
                    );
                    pill_badge(
                        ui,
                        &app.strategies.len().to_string(),
                        Color32::from_rgba_unmultiplied(255, 255, 255, 16),
                        CARD_BORDER,
                        TEXT_SECONDARY,
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        let autotest_enabled = !app.strategies.is_empty()
                            && (!app.busy || is_testing)
                            && !app.autotest.cancelling;
                        let (btn_text, btn_kind) = if is_testing {
                            (
                                if app.autotest.cancelling {
                                    "Стоп..."
                                } else {
                                    "Стоп"
                                },
                                BtnKind::Danger,
                            )
                        } else {
                            ("Автоподбор", BtnKind::Accent)
                        };
                        if action_button(ui, btn_text, btn_kind, autotest_enabled)
                            .on_hover_text(
                                "Автоматически проверить все стратегии и выбрать самую быструю рабочую",
                            )
                            .clicked()
                        {
                            app.toggle_autotest(AutotestMode::Full);
                        }
                        if !is_testing
                            && action_button(ui, "Топ-5", BtnKind::Normal, autotest_enabled)
                                .on_hover_text(
                                    "Быстрый тест 5 лучших стратегий по прошлой истории (~15–20 с)",
                                )
                                .clicked()
                        {
                            app.toggle_autotest(AutotestMode::FastTop5);
                        }
                    });
                });

                ui.add_space(7.0);

                if is_testing {
                    render_autotest_bar(ui, app);
                } else {
                    render_strategy_combo(ui, app);
                }

                ui.add_space(8.0);
                let sep_y = ui.cursor().top();
                ui.painter().line_segment(
                    [
                        egui::Pos2::new(ui.cursor().left(), sep_y),
                        egui::Pos2::new(ui.cursor().left() + ui.available_width(), sep_y),
                    ],
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 18)),
                );
                ui.add_space(7.0);

                ui.horizontal(|ui| {
                    let (folder_text, folder_tooltip) = if app.using_bundled {
                        (
                            format!("Встроенные (zapret v{})", app.local_version),
                            app.zapret_dir
                                .clone()
                                .unwrap_or_else(|| "Встроенный пакет стратегий".to_string()),
                        )
                    } else {
                        (
                            shorten_path(app.zapret_dir.as_deref()),
                            app.zapret_dir.clone().unwrap_or_default(),
                        )
                    };

                    let folder_enabled = !is_testing && !app.busy && !app.picking_dir;

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let pick_label = if app.using_bundled {
                            "Своя папка"
                        } else if app.zapret_dir.is_some() {
                            "Сменить"
                        } else {
                            "Выбрать"
                        };
                        if action_button(ui, pick_label, BtnKind::Normal, folder_enabled).clicked()
                        {
                            app.picking_dir = true;
                            app.core.spawn_pick_zapret_dir();
                        }

                        if !app.using_bundled && app.bundled_available {
                            if action_button(ui, "Встроенные", BtnKind::Accent, folder_enabled)
                                .on_hover_text("Вернуться на встроенные стратегии")
                                .clicked()
                            {
                                app.picking_dir = true;
                                app.core.spawn_use_bundled();
                            }
                        }

                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            paint_folder_icon(ui, TEXT_MUTED);
                            let lbl = ui.add(
                                egui::Label::new(
                                    RichText::new(folder_text)
                                        .size(11.5)
                                        .color(TEXT_SECONDARY),
                                )
                                .truncate(),
                            );
                            if !folder_tooltip.is_empty() {
                                lbl.on_hover_text(folder_tooltip);
                            }
                        });
                    });
                });
            });

            ui.add_space(4.0);
        });
}

fn build_status_texts(app: &ZapretApp, proc_state: &str) -> (String, String, Option<String>) {
    let current_strat = app.selected_strategy_obj();

    if app.autotest.active {
        let idx = app.autotest.current_index.max(1);
        let total = if app.autotest.total > 0 {
            app.autotest.total
        } else {
            app.strategies.len().max(1)
        };
        let title = if app.autotest.cancelling {
            "Остановка...".to_string()
        } else {
            format!("Подбор {idx} / {total}")
        };
        let sub = if let Some(ref best) = app.autotest.best_name {
            let ms = app.autotest.best_latency_ms.unwrap_or(0);
            format!("Лучшая пока: {best} ({ms} мс)")
        } else if !app.autotest.current_name.is_empty() {
            format!("Проверяем: {}", app.autotest.current_name)
        } else {
            "Ищем рабочую стратегию...".to_string()
        };
        return (title, sub, None);
    }

    match proc_state {
        "starting" => {
            let sub = current_strat
                .map(|s| format!("Применяем стратегию «{}»", s.display_name))
                .unwrap_or_else(|| "Запускаем процесс обхода...".to_string());
            ("Запуск...".to_string(), sub, None)
        }
        "running" => {
            let base = app
                .autotest
                .last_message
                .clone()
                .or_else(|| current_strat.map(|s| format!("Стратегия: {}", s.display_name)))
                .unwrap_or_else(|| "Обход DPI работает".to_string());
            let sub = if let Some(started) = app.process.started_at {
                format!("{base} • {}", format_uptime(started.elapsed()))
            } else {
                base
            };
            ("Активно".to_string(), sub, None)
        }
        "error" => {
            let full = app
                .process
                .error
                .clone()
                .unwrap_or_else(|| "Не удалось запустить процесс обхода".to_string());
            let short = if full.chars().count() > 110 {
                let truncated: String = full.chars().take(108).collect();
                format!("{truncated}…")
            } else {
                full.clone()
            };
            ("Ошибка".to_string(), short, Some(full))
        }
        _ => {
            let sub = app
                .autotest
                .last_message
                .clone()
                .unwrap_or_else(|| {
                    if app.zapret_dir.is_some() {
                        "Нажмите на кнопку для запуска обхода".to_string()
                    } else {
                        "Укажите папку с zapret-discord-youtube ниже".to_string()
                    }
                });
            ("Отключено".to_string(), sub, None)
        }
    }
}

fn render_service_card(
    ui: &mut Ui,
    name: &str,
    is_discord: bool,
    st: &ServiceUiState,
    voice: Option<(&ServiceUiState, Option<&str>)>,
) {
    let (border_tint, dot_color, state_color) = match st.status.as_str() {
        "online" => (
            Some(Color32::from_rgba_unmultiplied(16, 185, 129, 70)),
            ACCENT_ACTIVE_BRIGHT,
            ACCENT_MINT,
        ),
        "offline" => (
            Some(Color32::from_rgba_unmultiplied(239, 68, 68, 70)),
            ACCENT_ERROR,
            ACCENT_ROSE,
        ),
        _ => (None, ACCENT_WARN, TEXT_SECONDARY),
    };

    glass_card_full(ui, border_tint, |ui| {
        ui.horizontal(|ui| {
            paint_service_badge(ui, is_discord);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                status_dot(ui, dot_color, 8.0);
                if let Some((vst, vdetail)) = voice {
                    let (label, bg, border, fg) = match vst.status.as_str() {
                        "online" => (
                            vst.latency_ms
                                .map(|ms| format!("Голос • {ms} мс"))
                                .unwrap_or_else(|| "Голос • ОК".to_string()),
                            Color32::from_rgba_unmultiplied(16, 185, 129, 32),
                            Color32::from_rgba_unmultiplied(16, 185, 129, 90),
                            ACCENT_MINT,
                        ),
                        "degraded" => (
                            "Голос • част.".to_string(),
                            Color32::from_rgba_unmultiplied(245, 158, 11, 30),
                            Color32::from_rgba_unmultiplied(245, 158, 11, 90),
                            ACCENT_AMBER,
                        ),
                        "offline" => (
                            "Голос • нет".to_string(),
                            Color32::from_rgba_unmultiplied(239, 68, 68, 30),
                            Color32::from_rgba_unmultiplied(239, 68, 68, 90),
                            ACCENT_ROSE,
                        ),
                        _ => (
                            "Голос...".to_string(),
                            Color32::from_rgba_unmultiplied(255, 255, 255, 12),
                            CARD_BORDER,
                            TEXT_MUTED,
                        ),
                    };
                    let tip = vdetail.unwrap_or("Проверка Discord Gateway WSS и RTC-узлов");
                    let galley = ui.painter().layout_no_wrap(
                        label,
                        egui::FontId::proportional(9.5),
                        fg,
                    );
                    let badge_size = Vec2::new(galley.size().x + 12.0, 18.0);
                    let (badge_rect, badge_resp) =
                        ui.allocate_exact_size(badge_size, Sense::hover());
                    let painter = ui.painter();
                    painter.rect_filled(badge_rect, CornerRadius::same(7), bg);
                    painter.rect_stroke(
                        badge_rect,
                        CornerRadius::same(7),
                        Stroke::new(1.0, border),
                        StrokeKind::Inside,
                    );
                    painter.galley(
                        egui::Pos2::new(
                            badge_rect.center().x - galley.size().x * 0.5,
                            badge_rect.center().y - galley.size().y * 0.5,
                        ),
                        galley,
                        fg,
                    );
                    badge_resp.on_hover_text(tip);
                }
            });
        });
        ui.add_space(4.0);
        ui.label(RichText::new(name).size(13.5).strong().color(TEXT_PRIMARY));
        ui.add_space(1.0);
        ui.horizontal(|ui| {
            let ping_text = st
                .latency_ms
                .map(|ms| format!("{ms} мс"))
                .unwrap_or_else(|| "—".to_string());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(ping_text).size(11.0).strong().color(TEXT_MUTED));
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(&st.label).size(11.5).color(state_color))
                            .truncate(),
                    );
                });
            });
        });
    });
}

fn render_autotest_bar(ui: &mut Ui, app: &ZapretApp) {
    let total = if app.autotest.total > 0 {
        app.autotest.total
    } else {
        app.strategies.len().max(1)
    };
    let pct = (app.autotest.current_index as f32 / total as f32).clamp(0.0, 1.0);
    let avail_w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, 36.0), Sense::hover());

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(10), INPUT_BG);

    let fill_w = rect.width() * pct;
    if fill_w > 2.0 {
        let fill_rect = egui::Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height()));
        painter.rect_filled(
            fill_rect,
            CornerRadius::same(10),
            Color32::from_rgba_unmultiplied(16, 185, 129, 72),
        );
    }

    painter.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(56, 189, 248, 95)),
        StrokeKind::Inside,
    );

    let current_text = if app.autotest.current_name.is_empty() {
        "Подготовка..."
    } else {
        app.autotest.current_name.as_str()
    };
    let stats_text = format!("рабочих: {}", app.autotest.passed_count);

    painter.text(
        egui::Pos2::new(rect.left() + 12.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        current_text,
        egui::FontId::proportional(12.5),
        TEXT_PRIMARY,
    );
    painter.text(
        egui::Pos2::new(rect.right() - 12.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        stats_text,
        egui::FontId::proportional(11.5),
        ACCENT_SKY,
    );
}

fn render_strategy_combo(ui: &mut Ui, app: &mut ZapretApp) {
    let avail_w = ui.available_width();
    let enabled = !app.strategies.is_empty() && !app.busy && !app.autotest.active;

    // Определяем лучшую рабочую стратегию по сохранённым результатам последнего автоподбора.
    let best_file: Option<&str> = app
        .autotest_results
        .iter()
        .filter(|(_, sc)| sc.tier >= 2)
        .max_by(|a, b| {
            a.1.tier
                .cmp(&b.1.tier)
                .then_with(|| b.1.latency_ms.cmp(&a.1.latency_ms))
        })
        .map(|(k, _)| k.as_str());

    let selected_label = app
        .selected_strategy_obj()
        .map(|s| {
            if let Some(sc) = app.autotest_results.get(&s.file_name) {
                if sc.tier >= 2 {
                    return format!("{} • {} мс", s.display_name, sc.latency_ms);
                }
            }
            s.display_name.clone()
        })
        .unwrap_or_else(|| "Сначала выберите папку zapret".to_string());

    let mut newly_selected: Option<String> = None;
    let mut popup_rendered = false;
    let should_scroll_to_selected = !app.strategy_popup_was_open;

    ui.add_enabled_ui(enabled, |ui| {
        egui::ComboBox::from_id_salt("strategy_selector")
            .width(avail_w)
            .height(240.0)
            .wrap_mode(egui::TextWrapMode::Truncate)
            .selected_text(RichText::new(&selected_label).size(12.5).color(TEXT_PRIMARY))
            .show_ui(ui, |ui| {
                popup_rendered = true;
                ui.set_min_width((avail_w - 16.0).max(200.0));
                for item in &app.strategies {
                    let is_selected = app.selected_strategy.as_deref() == Some(&item.file_name);
                    let score = app.autotest_results.get(&item.file_name);
                    let is_best = best_file == Some(item.file_name.as_str());

                    let row_bg = if is_selected {
                        Color32::from_rgba_unmultiplied(16, 185, 129, 38)
                    } else {
                        Color32::TRANSPARENT
                    };
                    let text_c = if is_selected {
                        ACCENT_MINT
                    } else {
                        TEXT_PRIMARY
                    };

                    let bg_idx = ui.painter().add(egui::Shape::Noop);
                    let resp = Frame::new()
                        .fill(row_bg)
                        .stroke(if is_best && !is_selected {
                            Stroke::new(1.0, Color32::from_rgba_unmultiplied(16, 185, 129, 75))
                        } else {
                            Stroke::NONE
                        })
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(8, 5))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.set_width((avail_w - 42.0).max(160.0));
                                if is_best {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    paint_star_icon(ui, ACCENT_MINT);
                                }
                                ui.label(RichText::new(&item.display_name).size(12.5).color(text_c));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 5.0;
                                        pill_badge(
                                            ui,
                                            &item.engine,
                                            if is_selected {
                                                Color32::from_rgba_unmultiplied(16, 185, 129, 55)
                                            } else {
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 14)
                                            },
                                            Color32::TRANSPARENT,
                                            if is_selected {
                                                ACCENT_MINT
                                            } else {
                                                TEXT_MUTED
                                            },
                                        );
                                        if let Some(sc) = score {
                                            let (badge_text, bg, fg) = if sc.tier >= 2 {
                                                (
                                                    format!("{} мс", sc.latency_ms),
                                                    Color32::from_rgba_unmultiplied(16, 185, 129, 40),
                                                    ACCENT_MINT,
                                                )
                                            } else {
                                                (
                                                    format!("~{} мс", sc.latency_ms),
                                                    Color32::from_rgba_unmultiplied(245, 158, 11, 36),
                                                    ACCENT_AMBER,
                                                )
                                            };
                                            pill_badge(ui, &badge_text, bg, Color32::TRANSPARENT, fg);
                                        }
                                    },
                                );
                            });
                        })
                        .response
                        .interact(Sense::click());

                    let resp = if let Some(sc) = score {
                        let tier_desc = match sc.tier {
                            3 => "Discord + YouTube + Media",
                            2 => "Discord + YouTube",
                            _ => "Частичная доступность",
                        };
                        resp.on_hover_text(format!("{tier_desc} • {} мс", sc.latency_ms))
                    } else {
                        resp
                    };

                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        if !is_selected {
                            ui.painter().set(
                                bg_idx,
                                egui::Shape::rect_filled(
                                    resp.rect,
                                    CornerRadius::same(7),
                                    Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                                ),
                            );
                        }
                    }

                    if is_selected && should_scroll_to_selected {
                        resp.scroll_to_me(Some(egui::Align::Center));
                    }

                    if resp.clicked() && !is_selected {
                        newly_selected = Some(item.file_name.clone());
                        ui.close();
                    }
                }
            });
    });

    app.strategy_popup_was_open = popup_rendered;

    if let Some(file_name) = newly_selected {
        app.select_strategy(file_name);
    }
}

fn shorten_path(full_path: Option<&str>) -> String {
    let Some(full) = full_path else {
        return "Папка zapret не выбрана".to_string();
    };
    let normalized = full.replace('/', "\\");
    let parts: Vec<&str> = normalized.split('\\').filter(|p| !p.is_empty()).collect();
    if parts.len() <= 2 {
        return normalized;
    }
    format!("{}\\…\\{}", parts[0], parts[parts.len() - 1])
}
