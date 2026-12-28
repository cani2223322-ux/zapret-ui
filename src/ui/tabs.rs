use crate::lists::{count_entries, format_entries_count, DOMAIN_PRESETS};
use crate::tools::open_github_url;
use crate::ui::theme::{
    action_button, glass_card_full, pill_badge, segmented_control, status_dot, toggle_switch,
    BtnKind, ACCENT_ACTIVE_BRIGHT, ACCENT_AMBER, ACCENT_ERROR, ACCENT_MINT, ACCENT_ROSE,
    ACCENT_SKY, ACCENT_WARN, CARD_BORDER, INPUT_BG, MODAL_BG, TEXT_MUTED, TEXT_PRIMARY,
    TEXT_SECONDARY,
};
use crate::ui::{ActiveTab, ZapretApp};
use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui, Vec2};
use std::time::{Duration, Instant};

// ============================================================================
// Вкладка 2: Фильтры и режимы
// ============================================================================
pub fn render_filters_tab(app: &mut ZapretApp, ui: &mut Ui) {
    let controls_enabled = !app.autotest.active && !app.filter_busy && !app.busy;

    egui::ScrollArea::vertical()
        .id_salt("filters_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(2.0);

            if app.autotest.active {
                info_banner(
                    ui,
                    "Во время автоподбора стратегий изменение фильтров временно заблокировано.",
                    ACCENT_SKY,
                );
                ui.add_space(6.0);
            }

            let Some(filters) = app.filters.clone() else {
                glass_card_full(ui, None, |ui| {
                    if app.zapret_dir.is_none() {
                        ui.label(
                            RichText::new("Папка zapret не выбрана — подключите её на вкладке «Главная».")
                                .size(12.0)
                                .color(TEXT_SECONDARY),
                        );
                    } else {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Загрузка настроек фильтров...")
                                    .size(12.0)
                                    .color(TEXT_SECONDARY),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if action_button(ui, "Повторить", BtnKind::Normal, true).clicked() {
                                    app.core.spawn_load_filters();
                                }
                            });
                        });
                    }
                });
                return;
            };

            // 1. Game Filter
            glass_card_full(ui, None, |ui| {
                ui.label(RichText::new("Game Filter").size(13.0).strong().color(TEXT_PRIMARY));
                ui.label(
                    RichText::new("Обход игровых портов 1024–65535 (отключите, если лагают игры)")
                        .size(11.5)
                        .color(TEXT_SECONDARY),
                );
                ui.add_space(5.0);
                if let Some(next) = segmented_control(
                    ui,
                    "seg_game",
                    &[
                        ("disabled", "Выкл"),
                        ("tcp", "TCP"),
                        ("udp", "UDP"),
                        ("all", "Все"),
                    ],
                    &filters.game_filter,
                    controls_enabled,
                ) {
                    let label = match next {
                        "disabled" => "Game Filter: Выкл",
                        "tcp" => "Game Filter: TCP",
                        "udp" => "Game Filter: UDP",
                        _ => "Game Filter: Все",
                    };
                    app.filter_busy = true;
                    app.core
                        .spawn_set_game_filter(next.to_string(), label.to_string());
                }
            });

            ui.add_space(6.0);

            // 2. IPSet Filter
            glass_card_full(ui, None, |ui| {
                ui.label(RichText::new("IPSet Filter").size(13.0).strong().color(TEXT_PRIMARY));
                ui.label(
                    RichText::new("Фильтрация по списку подсетей (none — если ломаются сайты)")
                        .size(11.5)
                        .color(TEXT_SECONDARY),
                );
                ui.add_space(5.0);
                if let Some(next) = segmented_control(
                    ui,
                    "seg_ipset",
                    &[
                        ("none", "Выкл (none)"),
                        ("loaded", "Список"),
                        ("any", "Любой (any)"),
                    ],
                    &filters.ipset_filter,
                    controls_enabled,
                ) {
                    let label = match next {
                        "none" => "IPSet Filter: Выкл (none)",
                        "loaded" => "IPSet Filter: Список",
                        _ => "IPSet Filter: Любой (any)",
                    };
                    app.filter_busy = true;
                    app.core
                        .spawn_set_ipset_filter(next.to_string(), label.to_string());
                }
            });

            ui.add_space(6.0);

            // 3. YouTube WS Mode
            glass_card_full(ui, None, |ui| {
                ui.label(
                    RichText::new("YouTube WS Mode")
                        .size(13.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                let desc = if filters.youtube_ws_supported {
                    "Профиль ускорения видео googlevideo (zapret 2.0)"
                } else {
                    "Не поддерживается текущей папкой zapret (нужен zapret 2.0 с Lua)"
                };
                ui.label(RichText::new(desc).size(11.5).color(TEXT_SECONDARY));
                ui.add_space(5.0);
                if let Some(next) = segmented_control(
                    ui,
                    "seg_ytws",
                    &[
                        ("disabled", "Выкл"),
                        ("ws-disorder", "disorder"),
                        ("ws-disorder2", "disorder2"),
                        ("ws-fake", "fake"),
                    ],
                    &filters.youtube_ws,
                    controls_enabled && filters.youtube_ws_supported,
                ) {
                    let label = match next {
                        "disabled" => "YouTube WS: Выкл".to_string(),
                        other => format!("YouTube WS: {other}"),
                    };
                    app.filter_busy = true;
                    app.core.spawn_set_youtube_ws(next.to_string(), label);
                }
            });

            ui.add_space(6.0);

            // 4. Замена фейков UDP (строго 2 равные колонки, одна строка с усечением)
            glass_card_full(ui, None, |ui| {
                ui.label(
                    RichText::new("Замена фейков UDP")
                        .size(13.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new("Бинарные шаблоны пакетов из папки bin\\")
                        .size(11.5)
                        .color(TEXT_SECONDARY),
                );
                ui.add_space(5.0);

                let mut discord_pick: Option<String> = None;
                let mut game_pick: Option<String> = None;

                ui.columns(2, |cols| {
                    let w0 = cols[0].available_width();
                    discord_pick = render_fake_selector(
                        &mut cols[0],
                        "fake_discord",
                        "Discord UDP (голос)",
                        filters.discord_fake.as_deref(),
                        &filters.available_fakes,
                        w0,
                        controls_enabled,
                    );

                    let w1 = cols[1].available_width();
                    game_pick = render_fake_selector(
                        &mut cols[1],
                        "fake_game",
                        "GameFilter UDP",
                        filters.game_fake.as_deref(),
                        &filters.available_fakes,
                        w1,
                        controls_enabled,
                    );
                });

                if let Some(chosen) = discord_pick {
                    app.filter_busy = true;
                    app.core.spawn_set_active_fake(
                        "discord".to_string(),
                        chosen,
                        "Фейк Discord UDP обновлён".to_string(),
                    );
                }
                if let Some(chosen) = game_pick {
                    app.filter_busy = true;
                    app.core.spawn_set_active_fake(
                        "game".to_string(),
                        chosen,
                        "Фейк GameFilter UDP обновлён".to_string(),
                    );
                }
            });

            ui.add_space(6.0);
        });
}

fn render_fake_selector(
    ui: &mut Ui,
    id_salt: &str,
    title: &str,
    current: Option<&str>,
    available: &[String],
    width: f32,
    enabled: bool,
) -> Option<String> {
    let mut picked: Option<String> = None;
    ui.label(RichText::new(title).size(11.5).color(TEXT_SECONDARY));
    ui.add_space(3.0);

    let selected_text = if available.is_empty() {
        "Не найдено .bin"
    } else {
        current.unwrap_or("Кастомный / не выбран")
    };

    ui.add_enabled_ui(enabled && !available.is_empty(), |ui| {
        egui::ComboBox::from_id_salt(id_salt)
            .width(width)
            .wrap_mode(egui::TextWrapMode::Truncate)
            .selected_text(RichText::new(selected_text).size(11.5).color(
                if current.is_some() {
                    TEXT_PRIMARY
                } else {
                    ACCENT_AMBER
                },
            ))
            .show_ui(ui, |ui| {
                for name in available {
                    let is_sel = current == Some(name.as_str());
                    if ui
                        .selectable_label(is_sel, RichText::new(name).size(11.5))
                        .clicked()
                        && !is_sel
                    {
                        picked = Some(name.clone());
                    }
                }
            });
    });

    picked
}

// ============================================================================
// Вкладка 3: Редактор списков
// ============================================================================
pub fn render_lists_tab(app: &mut ZapretApp, ui: &mut Ui) {
    let controls_enabled = !app.autotest.active && !app.list_busy;

    ui.add_space(2.0);

    if app.autotest.active {
        info_banner(
            ui,
            "Во время автоподбора сохранение списков временно заблокировано.",
            ACCENT_SKY,
        );
        ui.add_space(6.0);
    }

    if let Some(next_kind) = segmented_control(
        ui,
        "seg_lists",
        &[
            ("general", "Свои домены"),
            ("exclude", "Исключения"),
            ("ipset_exclude", "Исключения IP"),
        ],
        &app.current_list_kind,
        !app.list_busy,
    ) {
        if app.is_list_dirty() {
            app.pending_list_switch = Some(next_kind.to_string());
        } else {
            app.switch_list_kind(next_kind.to_string());
        }
    }

    if let Some(target_kind) = app.pending_list_switch.clone() {
        ui.add_space(6.0);
        let full_w = ui.available_width();
        Frame::new()
            .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 24))
            .stroke(Stroke::new(
                1.0,
                Color32::from_rgba_unmultiplied(245, 158, 11, 95),
            ))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_width((full_w - 20.0).max(120.0));
                ui.label(
                    RichText::new("Есть несохранённые изменения в текущем списке.")
                        .size(11.5)
                        .color(ACCENT_AMBER),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if action_button(ui, "Сохранить и перейти", BtnKind::Accent, controls_enabled)
                        .clicked()
                    {
                        app.save_current_list(Some(target_kind.clone()));
                    }
                    if action_button(ui, "Отбросить", BtnKind::Danger, true).clicked() {
                        app.pending_list_switch = None;
                        app.switch_list_kind(target_kind);
                    }
                    if action_button(ui, "Отмена", BtnKind::Normal, true).clicked() {
                        app.pending_list_switch = None;
                    }
                });
            });
    }

    ui.add_space(8.0);

    let is_ipset = app.current_list_kind == "ipset_exclude";
    let hint = if is_ipset {
        "Добавить IP/подсеть, напр. 1.1.1.1/32"
    } else {
        "Домен, напр. chatgpt.com"
    };

    let mut trigger_quick_add = false;
    let mut trigger_check_site = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let btn_reserve = if is_ipset { 112.0 } else { 214.0 };
        let input_w = (ui.available_width() - btn_reserve).max(110.0);
        let te = ui.add_enabled(
            controls_enabled,
            egui::TextEdit::singleline(&mut app.quick_add_input)
                .hint_text(hint)
                .desired_width(input_w)
                .margin(Margin::symmetric(10, 7)),
        );
        if te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            trigger_quick_add = true;
        }
        if !is_ipset {
            let check_lbl = if app.checking_custom_site {
                "..."
            } else {
                "Проверить"
            };
            if action_button(
                ui,
                check_lbl,
                BtnKind::Normal,
                !app.checking_custom_site && !app.quick_add_input.trim().is_empty(),
            )
            .on_hover_text("Проверить доступность сайта с текущим обходом")
            .clicked()
            {
                trigger_check_site = true;
            }
        }
        if action_button(ui, "Добавить", BtnKind::Accent, controls_enabled).clicked() {
            trigger_quick_add = true;
        }
    });

    if trigger_check_site {
        let raw = app.quick_add_input.trim().to_string();
        if !raw.is_empty() {
            app.checking_custom_site = true;
            app.core.spawn_check_custom_site(raw);
        }
    }

    if trigger_quick_add && controls_enabled {
        let entry = app.quick_add_input.trim().to_string();
        if !entry.is_empty() {
            if app.is_list_dirty() {
                app.show_toast(
                    "Сначала сохраните или отмените ручные правки в редакторе ниже",
                    true,
                );
            } else {
                app.list_busy = true;
                app.core
                    .spawn_add_user_list_entry(app.current_list_kind.clone(), entry);
            }
        }
    }

    // Результат проверки произвольного сайта
    if !is_ipset {
        if let Some(res) = app.custom_site_result.clone() {
            ui.add_space(6.0);
            let is_online = res.status == "online";
            let (dot_c, border_c, status_text, text_c) = if is_online {
                let ms_part = res
                    .latency_ms
                    .map(|ms| format!("Онлайн • {ms} мс"))
                    .unwrap_or_else(|| "Онлайн".to_string());
                (
                    ACCENT_ACTIVE_BRIGHT,
                    Color32::from_rgba_unmultiplied(16, 185, 129, 95),
                    ms_part,
                    ACCENT_MINT,
                )
            } else {
                (
                    ACCENT_ERROR,
                    Color32::from_rgba_unmultiplied(239, 68, 68, 95),
                    res.error.clone().unwrap_or_else(|| "Недоступен".to_string()),
                    ACCENT_ROSE,
                )
            };

            let already_in_list = list_contains_domain(&app.list_editor_text, &res.domain);
            let full_w = ui.available_width();
            let mut add_checked_domain: Option<String> = None;
            let mut clear_checked_domain = false;

            Frame::new()
                .fill(INPUT_BG)
                .stroke(Stroke::new(1.0, border_c))
                .corner_radius(CornerRadius::same(9))
                .inner_margin(Margin::symmetric(9, 6))
                .show(ui, |ui| {
                    ui.set_width((full_w - 18.0).max(120.0));
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("×").size(13.0).color(TEXT_SECONDARY),
                                    )
                                    .frame(false),
                                )
                                .on_hover_text("Скрыть результат")
                                .clicked()
                            {
                                clear_checked_domain = true;
                            }

                            if !already_in_list {
                                if compact_button(ui, "В список", BtnKind::Accent, controls_enabled)
                                    .clicked()
                                {
                                    add_checked_domain = Some(res.domain.clone());
                                }
                            } else {
                                pill_badge(
                                    ui,
                                    "В списке",
                                    Color32::from_rgba_unmultiplied(16, 185, 129, 28),
                                    Color32::from_rgba_unmultiplied(16, 185, 129, 80),
                                    ACCENT_MINT,
                                );
                            }

                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                status_dot(ui, dot_c, 7.0);
                                let full_tip = format!("{} — {}", res.domain, status_text);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&res.domain)
                                            .monospace()
                                            .size(11.2)
                                            .color(TEXT_PRIMARY),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&full_tip);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&status_text).size(11.0).color(text_c),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&full_tip);
                            });
                        });
                    });
                });

            if clear_checked_domain {
                app.custom_site_result = None;
            } else if let Some(domain) = add_checked_domain {
                if app.is_list_dirty() {
                    app.show_toast(
                        "Сначала сохраните или отмените ручные правки в редакторе ниже",
                        true,
                    );
                } else {
                    app.list_busy = true;
                    app.core
                        .spawn_add_user_list_entry(app.current_list_kind.clone(), domain);
                }
            }
        }
    }

    // Быстрые пресеты доменов для пользовательского списка general
    if app.current_list_kind == "general" {
        ui.add_space(6.0);
        let mut clicked_preset: Option<(&'static str, Vec<String>)> = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
            ui.spacing_mut().button_padding = Vec2::new(7.0, 2.0);
            for preset in DOMAIN_PRESETS {
                let all_present = preset
                    .domains
                    .iter()
                    .all(|d| list_contains_domain(&app.list_editor_text, d));
                let (fill, stroke, text_c, text) = if all_present {
                    (
                        Color32::from_rgba_unmultiplied(16, 185, 129, 24),
                        Color32::from_rgba_unmultiplied(16, 185, 129, 82),
                        ACCENT_MINT,
                        preset.label.to_string(),
                    )
                } else {
                    (
                        Color32::from_rgb(24, 31, 45),
                        Color32::from_rgb(52, 63, 82),
                        TEXT_SECONDARY,
                        format!("+ {}", preset.label),
                    )
                };
                let chip = egui::Button::new(
                    RichText::new(text)
                        .size(10.5)
                        .color(if controls_enabled { text_c } else { TEXT_MUTED }),
                )
                .fill(fill)
                .stroke(Stroke::new(1.0, stroke))
                .corner_radius(CornerRadius::same(99))
                .min_size(Vec2::new(0.0, 21.0));

                let tip = if all_present {
                    format!("Все домены уже в списке:\n{}", preset.domains.join("\n"))
                } else {
                    format!("Добавить домены:\n{}", preset.domains.join("\n"))
                };

                if ui
                    .add_enabled(controls_enabled, chip)
                    .on_hover_text(tip)
                    .clicked()
                {
                    clicked_preset = Some((
                        preset.label,
                        preset.domains.iter().map(|s| (*s).to_string()).collect(),
                    ));
                }
            }
        });

        if let Some((label, domains)) = clicked_preset {
            if app.is_list_dirty() {
                app.show_toast(
                    "Сначала сохраните или отмените ручные правки в редакторе ниже",
                    true,
                );
            } else {
                app.list_busy = true;
                app.core
                    .spawn_add_user_list_preset("general".to_string(), label.to_string(), domains);
            }
        }
    }

    ui.add_space(8.0);

    let avail_h = (ui.available_height() - 4.0).max(150.0);
    glass_card_full(ui, None, |ui| {
        ui.set_min_height(avail_h - 20.0);
        let live_count = count_entries(&app.list_editor_text);

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(&app.list_file_name)
                    .monospace()
                    .size(11.5)
                    .color(ACCENT_MINT),
            );
            if app.is_list_dirty() {
                pill_badge(
                    ui,
                    "Не сохранено",
                    Color32::from_rgba_unmultiplied(245, 158, 11, 35),
                    Color32::from_rgba_unmultiplied(245, 158, 11, 100),
                    ACCENT_AMBER,
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format_entries_count(live_count))
                        .size(11.5)
                        .color(TEXT_MUTED),
                );
            });
        });

        ui.add_space(6.0);

        let editor_h = (ui.available_height() - 40.0).max(100.0);
        Frame::new()
            .fill(INPUT_BG)
            .stroke(Stroke::new(1.0, CARD_BORDER))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("list_editor_scroll")
                    .max_height(editor_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_enabled(
                            controls_enabled,
                            egui::TextEdit::multiline(&mut app.list_editor_text)
                                .code_editor()
                                .frame(Frame::NONE)
                                .desired_width(f32::INFINITY)
                                .min_size(Vec2::new(ui.available_width(), editor_h - 12.0))
                                .hint_text("По одному домену или подсети на строку..."),
                        );
                    });
            });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let hint_text = if !app.list_loaded_once && app.list_busy {
                "Загрузка списка..."
            } else if app.is_list_dirty() {
                "Нажмите «Сохранить» для применения"
            } else {
                "При сохранении обход перезапустится"
            };
            ui.label(RichText::new(hint_text).size(11.0).color(TEXT_MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let save_label = if app.list_busy {
                    "Сохранение..."
                } else {
                    "Сохранить"
                };
                if action_button(
                    ui,
                    save_label,
                    BtnKind::Accent,
                    controls_enabled && app.is_list_dirty(),
                )
                .clicked()
                {
                    app.save_current_list(None);
                }
                if app.is_list_dirty()
                    && action_button(ui, "Сбросить", BtnKind::Normal, !app.list_busy).clicked()
                {
                    app.list_editor_text = app.list_saved_text.clone();
                    app.pending_list_switch = None;
                }
            });
        });
    });
}

// ============================================================================
// Вкладка 4: Сервис (все карточки строго на 100% ширины, 0 наложений)
// ============================================================================
pub fn render_tools_tab(app: &mut ZapretApp, ui: &mut Ui) {
    let not_testing = !app.autotest.active;

    egui::ScrollArea::vertical()
        .id_salt("tools_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(2.0);

            // 0. Приложение и автозапуск
            glass_card_full(ui, None, |ui| {
                ui.label(
                    RichText::new("Приложение и автозапуск")
                        .size(13.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(6.0);

                // 1) Запускать с Windows (Планировщик задач без UAC)
                {
                    let mut val = app.autostart_with_windows;
                    let enabled = app.is_admin && !app.autostart_busy;
                    let tip = if !app.is_admin {
                        Some("Требуются права администратора")
                    } else {
                        None
                    };
                    if setting_toggle_row(
                        ui,
                        "Запускать с Windows",
                        "Автозапуск с правами админа без окна UAC",
                        &mut val,
                        enabled,
                        tip,
                    ) {
                        app.autostart_busy = true;
                        app.core.spawn_set_autostart_with_windows(val);
                    }
                }

                row_divider(ui);

                // 2) Скрывать в трей при автозапуске
                {
                    let mut val = app.start_minimized;
                    if setting_toggle_row(
                        ui,
                        "Скрывать в трей при автозапуске",
                        "Стартовать сразу в системном трее при входе в Windows",
                        &mut val,
                        true,
                        None,
                    ) {
                        match app.core.set_start_minimized(val) {
                            Ok(saved) => {
                                app.start_minimized = saved;
                                app.show_toast(
                                    if saved {
                                        "При автозапуске окно будет скрыто в трей"
                                    } else {
                                        "При автозапуске окно откроется сразу"
                                    },
                                    false,
                                );
                            }
                            Err(err) => app.show_toast(err, true),
                        }
                    }
                }

                row_divider(ui);

                // 3) Автовключение обхода
                {
                    let mut val = app.auto_start_bypass;
                    if setting_toggle_row(
                        ui,
                        "Автовключение обхода",
                        "Автоматически запускать стратегию при старте приложения",
                        &mut val,
                        true,
                        None,
                    ) {
                        match app.core.set_auto_start_bypass(val) {
                            Ok(saved) => {
                                app.auto_start_bypass = saved;
                                app.show_toast(
                                    if saved {
                                        "Обход будет включаться автоматически"
                                    } else {
                                        "Автовключение обхода отключено"
                                    },
                                    false,
                                );
                            }
                            Err(err) => app.show_toast(err, true),
                        }
                    }
                }

                row_divider(ui);

                // 4) Сворачивать в трей по «×»
                {
                    let mut val = app.minimize_to_tray;
                    if setting_toggle_row(
                        ui,
                        "Сворачивать в трей по «×»",
                        "При нажатии «×» прятать окно в системный трей",
                        &mut val,
                        true,
                        None,
                    ) {
                        match app.core.set_minimize_to_tray(val) {
                            Ok(saved) => {
                                app.minimize_to_tray = saved;
                                app.show_toast(
                                    if saved {
                                        "Закрытие сворачивает в трей"
                                    } else {
                                        "Закрытие завершает приложение"
                                    },
                                    false,
                                );
                            }
                            Err(err) => app.show_toast(err, true),
                        }
                    }
                }

                row_divider(ui);

                // 5) Автовосстановление обхода
                {
                    let mut val = app.auto_recover_bypass;
                    let enabled = app.is_admin;
                    let tip = if !app.is_admin {
                        Some("Требуются права администратора")
                    } else {
                        None
                    };
                    if setting_toggle_row(
                        ui,
                        "Автовосстановление обхода",
                        "Перезапускать обход после сна ПК или обрыва связи",
                        &mut val,
                        enabled,
                        tip,
                    ) {
                        match app.core.set_auto_recover_bypass(val) {
                            Ok(saved) => {
                                app.auto_recover_bypass = saved;
                                app.show_toast(
                                    if saved {
                                        "Автовосстановление обхода включено"
                                    } else {
                                        "Автовосстановление обхода отключено"
                                    },
                                    false,
                                );
                            }
                            Err(err) => app.show_toast(err, true),
                        }
                    }
                }

                row_divider(ui);

                // 6) Уведомления в трее
                {
                    let mut val = app.tray_notifications;
                    if setting_toggle_row(
                        ui,
                        "Уведомления в трее",
                        "Сообщать о сбоях, автовосстановлении и обновлениях при скрытом окне",
                        &mut val,
                        true,
                        None,
                    ) {
                        match app.core.set_tray_notifications(val) {
                            Ok(saved) => {
                                app.tray_notifications = saved;
                                app.show_toast(
                                    if saved {
                                        "Уведомления в трее включены"
                                    } else {
                                        "Уведомления в трее отключены"
                                    },
                                    false,
                                );
                            }
                            Err(err) => app.show_toast(err, true),
                        }
                    }
                }

                row_divider(ui);

                // 7) Учитывать пользовательский список в автоподборе
                {
                    let mut val = app.autotest_include_user_sites;
                    if setting_toggle_row(
                        ui,
                        "Учитывать мой список в автоподборе",
                        "Дополнительно проверять домены из list-general-user.txt (до 4 шт.)",
                        &mut val,
                        true,
                        None,
                    ) {
                        match app.core.set_autotest_include_user_sites(val) {
                            Ok(saved) => {
                                app.autotest_include_user_sites = saved;
                                app.show_toast(
                                    if saved {
                                        "Пользовательские сайты учитываются в автоподборе"
                                    } else {
                                        "Проверка пользовательских сайтов в автоподборе отключена"
                                    },
                                    false,
                                );
                            }
                            Err(err) => app.show_toast(err, true),
                        }
                    }
                }
            });

            ui.add_space(7.0);

            // 1. Автообновление Zapret UI
            glass_card_full(ui, None, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Обновление Zapret UI")
                                .size(13.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new(format!(
                                "cani2223322-ux/zapret-ui • v{}",
                                app.app_version
                            ))
                            .size(11.5)
                            .color(TEXT_SECONDARY),
                        );
                    });
                    if let Some(ref upd) = app.app_update_info {
                        if upd.update_available {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    pill_badge(
                                        ui,
                                        &format!("v{}", upd.latest_version),
                                        Color32::from_rgba_unmultiplied(16, 185, 129, 46),
                                        Color32::from_rgba_unmultiplied(16, 185, 129, 110),
                                        ACCENT_MINT,
                                    );
                                },
                            );
                        }
                    }
                });

                ui.add_space(7.0);
                ui.horizontal_wrapped(|ui| {
                    let check_lbl = if app.checking_app_update {
                        "Проверка..."
                    } else {
                        "Проверить"
                    };
                    if action_button(
                        ui,
                        check_lbl,
                        BtnKind::Normal,
                        !app.checking_app_update && !app.installing_app_update,
                    )
                    .clicked()
                    {
                        app.trigger_check_app_update(false);
                    }

                    if let Some(ref upd) = app.app_update_info {
                        if upd.update_available {
                            if upd.installer_url.is_some() && upd.signature_present {
                                let inst_lbl = if app.installing_app_update {
                                    "Загрузка...".to_string()
                                } else {
                                    format!("Установить v{}", upd.latest_version)
                                };
                                if action_button(
                                    ui,
                                    &inst_lbl,
                                    BtnKind::Accent,
                                    !app.installing_app_update && !app.checking_app_update,
                                )
                                .clicked()
                                {
                                    app.installing_app_update = true;
                                    app.app_update_status = Some(
                                        "Скачиваем установщик и проверяем подпись Ed25519..."
                                            .to_string(),
                                    );
                                    app.core.spawn_install_app_update();
                                }
                            } else if action_button(ui, "Открыть релиз ↗", BtnKind::Accent, true)
                                .clicked()
                            {
                                if let Err(e) = open_github_url(&upd.release_url) {
                                    app.show_toast(e, true);
                                }
                            }
                        }
                    }

                    if action_button(ui, "GitHub ↗", BtnKind::Normal, true).clicked() {
                        if let Err(e) =
                            open_github_url("https://github.com/cani2223322-ux/zapret-ui")
                        {
                            app.show_toast(e, true);
                        }
                    }
                });

                if let Some(ref msg) = app.app_update_status {
                    ui.add_space(6.0);
                    status_box(ui, msg);
                }
            });

            ui.add_space(7.0);

            // 2. Обновление стратегий Zapret (Flowseal)
            glass_card_full(ui, None, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Обновление стратегий Zapret")
                                .size(13.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new(format!(
                                "Flowseal/zapret-discord-youtube • v{}",
                                app.local_version
                            ))
                            .size(11.5)
                            .color(TEXT_SECONDARY),
                        );
                    });
                    if app.zapret_update_available {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            pill_badge(
                                ui,
                                "Есть новая",
                                Color32::from_rgba_unmultiplied(16, 185, 129, 46),
                                Color32::from_rgba_unmultiplied(16, 185, 129, 110),
                                ACCENT_MINT,
                            );
                        });
                    }
                });

                ui.add_space(7.0);
                let busy_upd =
                    app.checking_zapret_update || app.updating_zapret || app.updating_ipset;
                ui.horizontal_wrapped(|ui| {
                    if action_button(
                        ui,
                        if app.checking_zapret_update {
                            "Проверка..."
                        } else {
                            "Проверить"
                        },
                        BtnKind::Normal,
                        !busy_upd,
                    )
                    .clicked()
                    {
                        app.trigger_check_zapret_update(false);
                    }

                    if action_button(
                        ui,
                        if app.updating_zapret {
                            "Обновление..."
                        } else {
                            "Обновить пакет"
                        },
                        BtnKind::Accent,
                        !busy_upd && not_testing,
                    )
                    .clicked()
                    {
                        app.updating_zapret = true;
                        app.zapret_update_status =
                            Some("Скачиваем и проверяем свежий релиз zapret...".to_string());
                        app.core.spawn_update_zapret();
                    }

                    if action_button(
                        ui,
                        if app.updating_ipset {
                            "Загрузка..."
                        } else {
                            "Обновить IPSet"
                        },
                        BtnKind::Normal,
                        !busy_upd && not_testing,
                    )
                    .clicked()
                    {
                        app.updating_ipset = true;
                        app.zapret_update_status =
                            Some("Загружаем свежий ipset-all.txt...".to_string());
                        app.core.spawn_update_ipset();
                    }
                });

                if let Some(ref msg) = app.zapret_update_status {
                    ui.add_space(6.0);
                    status_box(ui, msg);
                }
            });

            ui.add_space(7.0);

            // 2.5. Резервная копия настроек (экспорт / импорт)
            glass_card_full(ui, None, |ui| {
                ui.label(
                    RichText::new("Резервная копия настроек")
                        .size(13.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new("Конфиг, secret Telegram Proxy и пользовательские списки в один JSON")
                        .size(11.3)
                        .color(TEXT_SECONDARY),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if action_button(
                        ui,
                        if app.backup_busy {
                            "Ожидание..."
                        } else {
                            "Экспорт в файл"
                        },
                        BtnKind::Normal,
                        !app.backup_busy,
                    )
                    .clicked()
                    {
                        app.backup_busy = true;
                        app.core.spawn_export_backup();
                    }
                    if action_button(
                        ui,
                        "Импорт из файла",
                        BtnKind::Accent,
                        !app.backup_busy && not_testing,
                    )
                    .clicked()
                    {
                        app.backup_busy = true;
                        app.core.spawn_import_backup();
                    }
                });
            });

            ui.add_space(7.0);

            // 3. Диагностика системы (единый макет: заголовок + описание -> кнопки -> список на 100% ширины)
            glass_card_full(ui, None, |ui| {
                ui.label(
                    RichText::new("Диагностика системы")
                        .size(13.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new("WinDivert, DNS (DoH), Discord Voice, прокси, подписи и конфликты")
                        .size(11.5)
                        .color(TEXT_SECONDARY),
                );
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    if action_button(
                        ui,
                        if app.running_diag {
                            "Проверка..."
                        } else {
                            "Проверить"
                        },
                        BtnKind::Accent,
                        !app.running_diag,
                    )
                    .clicked()
                    {
                        app.running_diag = true;
                        app.core.spawn_run_diagnostics();
                    }

                    if !app.last_diag_report.is_empty()
                        && action_button(ui, "Копировать отчёт", BtnKind::Normal, true).clicked()
                    {
                        ui.ctx().copy_text(app.last_diag_report.clone());
                        app.show_toast("Отчёт диагностики скопирован в буфер", false);
                    }
                });

                ui.add_space(7.0);

                if app.diag_items.is_empty() {
                    ui.label(
                        RichText::new("Нажмите «Проверить» для сканирования системы")
                            .size(11.5)
                            .color(TEXT_MUTED),
                    );
                } else {
                    let row_w = ui.available_width();
                    let mut clicked_fix: Option<(String, String)> = None;
                    for item in &app.diag_items {
                        let dot_c = match item.status.as_str() {
                            "ok" => ACCENT_ACTIVE_BRIGHT,
                            "warn" => ACCENT_WARN,
                            _ => ACCENT_ERROR,
                        };
                        Frame::new()
                            .fill(Color32::from_rgba_unmultiplied(11, 14, 20, 155))
                            .stroke(Stroke::new(
                                1.0,
                                Color32::from_rgba_unmultiplied(255, 255, 255, 16),
                            ))
                            .corner_radius(CornerRadius::same(9))
                            .inner_margin(Margin::symmetric(9, 6))
                            .show(ui, |ui| {
                                ui.set_width((row_w - 18.0).max(120.0));
                                ui.horizontal_top(|ui| {
                                    status_dot(ui, dot_c, 7.5);
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 2.0;
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(&item.title)
                                                    .size(12.0)
                                                    .strong()
                                                    .color(TEXT_PRIMARY),
                                            );
                                            if let Some(ref action) = item.fix_action {
                                                let needs_admin = !matches!(
                                                    action.as_str(),
                                                    "open_proxy_settings" | "open_network_settings"
                                                );
                                                let is_fixing = app.fixing_diag_id.as_deref()
                                                    == Some(item.id.as_str());
                                                let btn_enabled = !app.running_diag
                                                    && app.fixing_diag_id.is_none()
                                                    && (!needs_admin || app.is_admin);
                                                let lbl = if is_fixing {
                                                    "..."
                                                } else {
                                                    item.fix_label
                                                        .as_deref()
                                                        .unwrap_or("Исправить")
                                                };
                                                let kind = if needs_admin {
                                                    BtnKind::Accent
                                                } else {
                                                    BtnKind::Normal
                                                };
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        let mut resp = compact_button(
                                                            ui,
                                                            lbl,
                                                            kind,
                                                            btn_enabled,
                                                        );
                                                        if needs_admin && !app.is_admin {
                                                            resp = resp.on_hover_text(
                                                                "Требуются права администратора",
                                                            );
                                                        }
                                                        if resp.clicked() {
                                                            clicked_fix = Some((
                                                                item.id.clone(),
                                                                action.clone(),
                                                            ));
                                                        }
                                                    },
                                                );
                                            }
                                        });
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&item.detail)
                                                    .size(11.0)
                                                    .color(TEXT_SECONDARY),
                                            )
                                            .wrap(),
                                        );
                                    });
                                });
                            });
                        ui.add_space(4.0);
                    }

                    if let Some((id, action)) = clicked_fix {
                        app.fixing_diag_id = Some(id);
                        app.core.spawn_apply_diagnostic_fix(action);
                    }
                }
            });

            ui.add_space(7.0);

            // 4. Кэш Discord
            glass_card_full(ui, None, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Кэш Discord")
                                .size(13.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new("Если Discord завис на «Checking for updates»")
                                .size(11.5)
                                .color(TEXT_SECONDARY),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let now = ui.input(|i| i.time);
                        if let Some(until) = app.confirm_clear_discord_until {
                            if now > until {
                                app.confirm_clear_discord_until = None;
                            } else {
                                ui.ctx().request_repaint_after(
                                    std::time::Duration::from_millis(200),
                                );
                            }
                        }

                        let lbl = if app.clearing_discord {
                            "Очистка..."
                        } else if app.confirm_clear_discord_until.is_some() {
                            "Точно очистить?"
                        } else {
                            "Очистить"
                        };

                        if action_button(ui, lbl, BtnKind::Danger, !app.clearing_discord).clicked()
                        {
                            if app.confirm_clear_discord_until.is_none() {
                                app.confirm_clear_discord_until = Some(now + 3.5);
                            } else {
                                app.confirm_clear_discord_until = None;
                                app.clearing_discord = true;
                                app.core.spawn_clear_discord_cache();
                            }
                        }
                    });
                });
            });

            ui.add_space(7.0);

            // 5. Лог движка winws2 (сворачиваемый)
            glass_card_full(ui, None, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Лог движка winws2")
                                .size(13.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new("Последние 8 КБ вывода stdout / stderr")
                                .size(11.5)
                                .color(TEXT_SECONDARY),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let toggle_lbl = if app.engine_log_expanded {
                            "Скрыть"
                        } else {
                            "Показать"
                        };
                        if action_button(ui, toggle_lbl, BtnKind::Normal, true).clicked() {
                            app.engine_log_expanded = !app.engine_log_expanded;
                            if app.engine_log_expanded {
                                app.engine_log_text = app.core.engine_logs_snapshot();
                                app.engine_log_last_refresh = Instant::now();
                            }
                        }
                    });
                });

                if app.engine_log_expanded {
                    if app.process.state == "running" {
                        if app.engine_log_last_refresh.elapsed() >= Duration::from_secs(2) {
                            app.engine_log_text = app.core.engine_logs_snapshot();
                            app.engine_log_last_refresh = Instant::now();
                        }
                        ui.ctx().request_repaint_after(Duration::from_secs(2));
                    }

                    ui.add_space(7.0);
                    ui.horizontal(|ui| {
                        if action_button(ui, "Обновить", BtnKind::Normal, true).clicked() {
                            app.engine_log_text = app.core.engine_logs_snapshot();
                            app.engine_log_last_refresh = Instant::now();
                        }
                        if action_button(
                            ui,
                            "Копировать",
                            BtnKind::Normal,
                            !app.engine_log_text.is_empty(),
                        )
                        .clicked()
                        {
                            ui.ctx().copy_text(app.engine_log_text.clone());
                            app.show_toast("Лог движка скопирован в буфер", false);
                        }
                        if action_button(
                            ui,
                            "Очистить",
                            BtnKind::Danger,
                            !app.engine_log_text.is_empty(),
                        )
                        .clicked()
                        {
                            app.core.clear_engine_logs();
                            app.engine_log_text.clear();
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
                                .id_salt("engine_log_scroll")
                                .max_height(150.0)
                                .auto_shrink([false, true])
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    if app.engine_log_text.trim().is_empty() {
                                        let empty_hint = if app.process.state == "running" {
                                            "Движок запущен, новых сообщений в stdout/stderr пока нет."
                                        } else {
                                            "Лог пуст — запустите обход, чтобы увидеть вывод движка."
                                        };
                                        ui.label(
                                            RichText::new(empty_hint)
                                                .size(11.0)
                                                .color(TEXT_MUTED),
                                        );
                                    } else {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&app.engine_log_text)
                                                    .monospace()
                                                    .size(10.5)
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

// ============================================================================
// Модальное окно «О разработчике»
// ============================================================================
const DONATE_USDT_BEP20: &str = "0x104EA56eC97149d33E1C9d3098bd24E0664ea5D5";

pub fn render_about_modal(app: &mut ZapretApp, ctx: &egui::Context) {
    if !app.show_about {
        return;
    }

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.show_about = false;
        return;
    }

    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("about_backdrop"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let resp = ui.allocate_response(screen.size(), egui::Sense::click());
            ui.painter()
                .rect_filled(screen, 0.0, Color32::from_rgba_unmultiplied(6, 9, 14, 198));
            if resp.clicked() {
                app.show_about = false;
            }
        });

    egui::Window::new("О разработчике")
        .id(egui::Id::unique("about_modal_window"))
        .order(egui::Order::Tooltip)
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(392.0, 0.0))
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
                        RichText::new("Zapret UI")
                            .size(16.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new(format!(
                            "Версия v{} • Windows (Native Rust, без Edge)",
                            app.app_version
                        ))
                        .size(11.5)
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
                        app.show_about = false;
                    }
                });
            });

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            ui.label(
                RichText::new("РАЗРАБОТЧИК ZAPRET UI")
                    .size(10.5)
                    .strong()
                    .color(TEXT_MUTED),
            );
            ui.label(
                RichText::new("cani2223322-ux")
                    .size(14.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let half = (ui.available_width() - 8.0) * 0.5;
                if link_card_btn(ui, "Профиль GitHub", None, half, false).clicked() {
                    if let Err(e) = open_github_url("https://github.com/cani2223322-ux") {
                        app.show_toast(e, true);
                    }
                }
                if link_card_btn(ui, "Репозиторий UI", None, half, true).clicked() {
                    if let Err(e) = open_github_url("https://github.com/cani2223322-ux/zapret-ui") {
                        app.show_toast(e, true);
                    }
                }
            });

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            ui.label(
                RichText::new("НА БАЗЕ ПРОЕКТОВ ZAPRET")
                    .size(10.5)
                    .strong()
                    .color(TEXT_MUTED),
            );
            ui.add_space(4.0);
            let full_w = ui.available_width();
            if link_card_btn(
                ui,
                "Flowseal / zapret-discord-youtube",
                Some("Стратегии обхода для Discord и YouTube"),
                full_w,
                false,
            )
            .clicked()
            {
                if let Err(e) =
                    open_github_url("https://github.com/Flowseal/zapret-discord-youtube")
                {
                    app.show_toast(e, true);
                }
            }
            ui.add_space(4.0);
            if link_card_btn(
                ui,
                "bol-van / zapret",
                Some("Оригинальное ядро DPI-обхода (winws2)"),
                full_w,
                false,
            )
            .clicked()
            {
                if let Err(e) = open_github_url("https://github.com/bol-van/zapret") {
                    app.show_toast(e, true);
                }
            }

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            ui.label(
                RichText::new("ПОДДЕРЖАТЬ РАЗРАБОТКУ")
                    .size(10.5)
                    .strong()
                    .color(TEXT_MUTED),
            );
            ui.add_space(4.0);
            let donate_w = ui.available_width();
            Frame::new()
                .fill(INPUT_BG)
                .stroke(Stroke::new(1.0, CARD_BORDER))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width((donate_w - 20.0).max(120.0));
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("USDT (BEP20 / BNB Smart Chain)")
                                .size(11.5)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if compact_button(ui, "Копировать", BtnKind::Accent, true).clicked() {
                                ui.ctx().copy_text(DONATE_USDT_BEP20.to_string());
                                app.show_toast("Адрес USDT (BEP20) скопирован", false);
                            }
                        });
                    });
                    ui.add(
                        egui::Label::new(
                            RichText::new(DONATE_USDT_BEP20)
                                .monospace()
                                .size(10.5)
                                .color(ACCENT_MINT),
                        )
                        .selectable(true)
                        .wrap(),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Отправляйте только USDT в сети BEP20 — перевод в другой сети может потеряться.",
                            )
                            .size(10.2)
                            .color(TEXT_MUTED),
                        )
                        .wrap(),
                    );
                });

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if action_button(ui, "Закрыть", BtnKind::Normal, true).clicked() {
                    app.show_about = false;
                }
                if action_button(ui, "Проверить обновления", BtnKind::Accent, true).clicked() {
                    app.show_about = false;
                    app.switch_tab(ActiveTab::Tools);
                    app.trigger_check_app_update(false);
                }
            });
        });
}

fn link_card_btn(
    ui: &mut Ui,
    title: &str,
    subtitle: Option<&str>,
    width: f32,
    accent: bool,
) -> egui::Response {
    let (fill, stroke, title_c) = if accent {
        (
            Color32::from_rgba_unmultiplied(16, 185, 129, 32),
            Color32::from_rgba_unmultiplied(16, 185, 129, 96),
            ACCENT_MINT,
        )
    } else {
        (
            Color32::from_rgba_unmultiplied(255, 255, 255, 10),
            Color32::from_rgba_unmultiplied(255, 255, 255, 28),
            TEXT_PRIMARY,
        )
    };

    let resp = Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width((width - 22.0).max(80.0));
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(RichText::new(title).size(12.0).strong().color(title_c));
                    if let Some(sub) = subtitle {
                        ui.label(RichText::new(sub).size(10.5).color(TEXT_SECONDARY));
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new("↗").size(13.0).color(TEXT_SECONDARY));
                });
            });
        })
        .response
        .interact(egui::Sense::click());

    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn status_box(ui: &mut Ui, msg: &str) {
    let full_w = ui.available_width();
    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(56, 189, 248, 22))
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(56, 189, 248, 60),
        ))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width((full_w - 20.0).max(100.0));
            ui.add(egui::Label::new(RichText::new(msg).size(11.5).color(ACCENT_SKY)).wrap());
        });
}

fn row_divider(ui: &mut Ui) {
    ui.add_space(5.0);
    let y = ui.cursor().top();
    ui.painter().line_segment(
        [
            egui::Pos2::new(ui.cursor().left(), y),
            egui::Pos2::new(ui.cursor().left() + ui.available_width(), y),
        ],
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 14)),
    );
    ui.add_space(5.0);
}

fn setting_toggle_row(
    ui: &mut Ui,
    title: &str,
    desc: &str,
    value: &mut bool,
    enabled: bool,
    tooltip: Option<&str>,
) -> bool {
    let mut changed = false;
    let total_w = ui.available_width();
    let text_w = (total_w - 52.0).max(120.0);

    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(text_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(RichText::new(title).size(12.2).strong().color(if enabled {
                    TEXT_PRIMARY
                } else {
                    TEXT_SECONDARY
                }));
                ui.add(
                    egui::Label::new(RichText::new(desc).size(11.0).color(TEXT_SECONDARY)).wrap(),
                );
            },
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut resp = toggle_switch(ui, value, enabled);
            if let Some(tip) = tooltip {
                resp = resp.on_hover_text(tip);
            }
            if resp.changed() {
                changed = true;
            }
        });
    });

    changed
}

fn compact_button(ui: &mut Ui, label: &str, kind: BtnKind, enabled: bool) -> egui::Response {
    let (fill, stroke, text) = match kind {
        BtnKind::Normal => (
            Color32::from_rgb(26, 33, 47),
            Color32::from_rgb(54, 65, 85),
            TEXT_PRIMARY,
        ),
        BtnKind::Accent => (
            Color32::from_rgba_unmultiplied(16, 185, 129, 44),
            Color32::from_rgba_unmultiplied(16, 185, 129, 118),
            ACCENT_MINT,
        ),
        BtnKind::Danger => (
            Color32::from_rgba_unmultiplied(239, 68, 68, 38),
            Color32::from_rgba_unmultiplied(239, 68, 68, 110),
            ACCENT_ROSE,
        ),
    };

    let btn = egui::Button::new(RichText::new(label).size(11.0).color(if enabled {
        text
    } else {
        TEXT_MUTED
    }))
    .fill(if enabled {
        fill
    } else {
        Color32::from_rgb(20, 25, 36)
    })
    .stroke(Stroke::new(
        1.0,
        if enabled { stroke } else { CARD_BORDER },
    ))
    .corner_radius(CornerRadius::same(7))
    .min_size(Vec2::new(0.0, 23.0));

    ui.add_enabled(enabled, btn)
}

fn list_contains_domain(content: &str, domain: &str) -> bool {
    let target = domain.trim().to_lowercase();
    content
        .lines()
        .map(str::trim)
        .any(|l| !l.starts_with('#') && l.eq_ignore_ascii_case(&target))
}

fn info_banner(ui: &mut Ui, msg: &str, color: Color32) {
    let full_w = ui.available_width();
    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(
            color.r(),
            color.g(),
            color.b(),
            22,
        ))
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 68),
        ))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width((full_w - 20.0).max(100.0));
            ui.add(egui::Label::new(RichText::new(msg).size(11.5).color(color)).wrap());
        });
}
