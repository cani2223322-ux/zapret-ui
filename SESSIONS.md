# Журнал сессий — Zapret UI

## 2026-12-12 — Каркас и MVP-версия Zapret UI (Tauri v2)
- Сделано:
  - Изучен `Flowseal/zapret-discord-youtube` (включая v2.0.0 на `zapret2` / `winws2.exe`).
  - Составлен и согласован план реализации, реализован MVP-клиент **Zapret UI** на Tauri v2 (Rust + чистый HTML/CSS/JS) в тёмном glassmorphism-дизайне (`440×660`).
  - Реализованы: проверка прав администратора (WinAPI `TokenElevation`), автопоиск/выбор папки `zapret`, парсер стратегий `general*.bat` (v1.x `winws.exe` и v2.0.0 `winws2.exe`), запуск/остановка дочернего процесса с `CREATE_NO_WINDOW` и Windows Job Object (`KILL_ON_JOB_CLOSE`), асинхронная проверка Discord и YouTube с замером задержки.
  - Проверки: `cargo check` (0 ошибок, 0 предупреждений), `cargo test` (4/4 тестов пройдено), визуальная проверка UI в `440×660` (исправлены перекрытие выпадающего списка стратегий и вертикальный ритм с баннером администратора).
  - Вшит актуальный релиз `Flowseal/zapret-discord-youtube` **v2.0.0** (`src-tauri/resources/zapret/`, 24 стратегии, `winws2.exe`, `WinDivert64.sys`, `lua/`, `lists/`), добавлен модуль `bundled.rs` с автосинхронизацией в ASCII-путь `%LOCALAPPDATA%` без кириллицы, доработан парсер `strategy.rs` под реальный формат 2.0.0 (пустые строки после `^`, `YoutubeWSOptions`/`YoutubeWSProfile`, `GameFilter`, натуральная сортировка), обновлён UI (переключение «Встроенные» ↔ «Своя папка»).
  - Реализован полный набор функций (**v0.2.0**): автоматический подбор лучшей стратегии (`autotest.rs` — прогон всех стратегий с оценкой Discord + YouTube + YouTube Media и минимального пинга, живой прогресс-бар и кнопка «Стоп»), вкладка **Фильтры** (`filters.rs`: Game Filter, IPSet Filter, YouTube WS Mode, замена активных фейков UDP, тумблер трея), вкладка **Списки** (`lists.rs`: редактор `list-general-user.txt` / `list-exclude-user.txt` / `ipset-exclude-user.txt` + быстрое добавление), вкладка **Сервис** (`tools.rs`: проверка и обновление пакета/IPSet с GitHub, диагностика 7 пунктов с копированием отчёта, очистка кэша Discord) и **системный трей** (`tray.rs`: сворачивание в трей, Вкл/Выкл и быстрое переключение стратегий ПКМ).
  - Проверки: `cargo check` (0 ошибок, 0 предупреждений), `cargo test` (8/8 тестов пройдено), визуальная проверка всех 4 вкладок в `460×680` (0 ошибок консоли, без переполнения).
  - Собраны релизные установщики **v0.2.0** (`npm.cmd run build`): NSIS (`Zapret UI_0.2.0_x64-setup.exe`, 4.61 MiB) и MSI (`Zapret UI_0.2.0_x64_en-US.msi`, 6.42 MiB). Исправлен маппинг `resources` в `tauri.conf.json` (`zapret-bundle/`), проверена полная структура `bin/`, `lists/`, `lua/`, `utils/` и всех 24 `general*.bat` внутри сборки.
  - Исправлено перетаскивание окна по рабочему столу: заменён `data-tauri-drag-region` на прямой `mousedown` → `getCurrentWindow().startDragging()` по всей шапке (`pointer-events: none` на дочерние элементы бренда) и убран тяжёлый `filter: blur(72px)` / `backdrop-filter` с шапки.
  - Выпущена версия **v0.3.0**: добавлено автообновление Zapret UI через GitHub Releases (`cani2223322-ux/zapret-ui`), меню «О разработчике» (`ⓘ`) со ссылками на `cani2223322-ux`, `Flowseal/zapret-discord-youtube` и `bol-van/zapret`, оформлены `.gitignore`, `README.md`, `CHANGELOG.md`; `cargo test` (9/9), визуальная проверка и сборка `Zapret UI_0.3.0_x64-setup.exe` (4.63 MiB) прошли без ошибок.
- Осталось / next steps:
  - Живой тест на реальной папке `Flowseal/zapret-discord-youtube` с запуском от имени администратора; при желании — сборка релизного `.exe` (`npm.cmd run build`) и добавление расширенных функций (автоподбор стратегий, фильтры, трей).

## 2026-12-17 — Полный комплекс защиты от подмены (SHA-256, Authenticode, Ed25519)
- Сделано:
  - Добавлен вшиваемый на этапе сборки (`src-tauri/build.rs`) SHA-256 манифест всех критичных файлов встроенного пакета (`bin/*.exe|dll|sys`, `lua/*.lua`, `general*.bat`) и модуль `src-tauri/src/integrity.rs`.
  - Встроена обязательная проверка целостности перед каждым запуском (`verify_before_launch` в `lib.rs` и `bundled.rs`): автовосстановление повреждённых встроенных файлов из проверенных ресурсов, блокировка при подмене ресурсов/обновлённого пакета и проверка цифровой подписи `WinDivert64.sys` через Windows Authenticode (`WinVerifyTrust`) во всех режимах.
  - Усилен парсер стратегий (`strategy.rs`): запрещён запуск бинарников вне `bin\`, загрузка `--lua-init`/файлов вне папки `zapret`, path traversal (`..`) и сетевые UNC-пути; учтена канонизация коротких Windows 8.3 путей.
  - Автообновление Zapret UI (`tools.rs`, `lib.rs`) переведено на обязательную проверку криптографической подписи **Ed25519** (`.sig`) встроенным публичным ключом + строгие URL GitHub + повторная сверка SHA-256 установщика на диске перед запуском; обновление пакета Flowseal распаковывается в изолированную staging-папку с `enclosed_name()` и проверкой подписи `WinDivert64.sys` + сохранением хэшей в `zapret-hashes.json`.
  - Добавлен 8-й пункт диагностики «Целостность и подписи» во вкладке «Сервис».
  - Создана утилита `src-tauri/src/bin/sign_release.rs` и скрипт `scripts/sign-release.ps1`; сгенерирована локальная пара ключей Ed25519 вне репозитория (`%USERPROFILE%\.zapret-ui-signing\ed25519-private.key`, права ограничены ACL).
  - Проверки: `cargo test` (14/14 пройдено, включая реальную проверку `WinVerifyTrust` и манифеста встроенных ресурсов), `cargo check --all-targets` (0 ошибок, 0 предупреждений), smoke-тест подписи и верификации `sign_release`.
  - Выпущена версия **v0.4.0**: поднята версия в `package.json`, `Cargo.toml`, `tauri.conf.json`, `ui/index.html`, `ui/app.js`, собран релиз (`npm.cmd run build` — NSIS 4.88 MiB, MSI 6.79 MiB), подписан локальным ключом Ed25519 (`*.sig`, `SHA256SUMS.txt`, `SHA256SUMS.txt.sig`) и опубликован на GitHub Releases (`v0.4.0`).
- Осталось / next steps:
  - При выходе следующих версий собирать `npm.cmd run build`, подписывать через `powershell -ExecutionPolicy Bypass -File .\scripts\sign-release.ps1` и выкладывать вместе с `.sig` и `SHA256SUMS.txt`.


## 2026-12-26 — Перенос на нативный Rust GUI (без Microsoft Edge), авто-админ и исправление багов UI
- Сделано:
  - Проведён полный аудит UI и связки UI ↔ backend; найдены и исправлены 11+ багов: перезапуск обхода после `update_zapret_from_github` (`was_running`), синхронизация трея после автоподбора, удаление лишней проверки обновлений при завершении автоподбора, возврат статуса процесса при сохранении списков и обновлении IPSet, декодирование OEM CP866 (`MultiByteToWideChar`) и поддержка `allowed` в диагностике TCP Timestamps на Windows 11, защита от повторного запуска (`SingleInstanceGuard` через Named Mutex + активация окна из трея), защита несохранённых правок/дубликатов/склонений во вкладке «Списки», честный placeholder для фейков UDP при `None`, отображение `dir_error` и копирование длинных ошибок, блокировка конфликтующих вкладок во время автоподбора, скрытие кнопки автоустановки без `.sig`.
  - Полностью убрана зависимость от Microsoft Edge / WebView2 и Node.js: интерфейс перенесён с Tauri v2 на нативный Rust GUI (`egui`/`eframe` 0.38 + `tray-icon` + `rfd`) с сохранением тёмного дизайна, всех 4 вкладок, модалки «О разработчике», системного трея, всех модулей безопасности (SHA-256, Authenticode, Ed25519) и путей настроек `%APPDATA%\com.zapretui.app`.
  - Реализован автоматический запуск от имени администратора: в `zapret-ui.exe` вшит Windows UAC-манифест `<requestedExecutionLevel level="requireAdministrator" uiAccess="false"/>` (`build.rs` / `winresource`) + программный fallback через `ShellExecuteW("runas")` и кнопка «От админа» в UI.
  - Написан чистый NSIS-установщик без WebView2 (`installer/zapret-ui.nsi`, `scripts/build-installer.ps1`), обновлён `scripts/sign-release.ps1`; удалены старые файлы Tauri и веб-UI (`ui/`, `src-tauri/`, `package.json`, `package-lock.json`, `node_modules/`).
  - Проверки: `cargo check --all-targets` (0 ошибок, 0 предупреждений), `cargo test` (16/16 пройдено), визуальная проверка всех 5 экранов в `460×690` (`EdgeChildren=0`, single-instance тест пройден), собраны `target\release\zapret-ui.exe` (13.93 MiB, проверен `requireAdministrator` и отсутствие `WebView2Loader`/`msedgewebview2`) и NSIS-установщик `Zapret UI_0.5.0_x64-setup.exe` (5.75 MiB, UTF-8).
- Осталось / next steps:
  - При команде на выпуск релиза `v0.5.0` — подписать `Zapret UI_0.5.0_x64-setup.exe` через `.\scripts\sign-release.ps1`, создать тег `v0.5.0` и опубликовать GitHub Release.

## 2026-12-26 (часть 2) — Предрелизный аудит и исправление 12 багов
- Сделано:
  - Статическая линковка MSVC CRT (`.cargo/config.toml` → `+crt-static`): убрана зависимость от `VCRUNTIME140.dll` (подтверждено `dumpbin /DEPENDENTS`).
  - Исправлен потенциальный дедлок `stdout`/`stderr` pipe у `winws2.exe` (`src/process.rs`): постоянный фоновый дренаж в кольцевой буфер (последние 8 КБ) + тест `drains_large_stdout_without_deadlock`.
  - Переделано пробуждение единственного экземпляра (`src/single_instance.rs`): Win32 Named Event (`Local\ZapretUI_WakeEvent_v1`) + `AllowSetForegroundWindow` + поиск собственного `HWND` через `EnumWindows` по PID и заголовку.
  - В `src/backend.rs` добавлен `process_op_lock: tokio::sync::Mutex<()>` для сериализации операций с процессом, убраны тихие ранние `return`, добавлены `UiEvent::DirPickerCancelled` и отслеживание `window_minimized`; в `src/main.rs` добавлены запись `last-error.log` и диалог `MessageBoxW` при фатальной ошибке запуска.
  - В `src/bundled.rs` fallback `CARGO_MANIFEST_DIR` ограничен `#[cfg(any(debug_assertions, test))]`; в `src/tools.rs` очистка кэша Discord проверяет наличие папок кэша до `taskkill`.
  - В UI исправлен порядок отрисовки hover-фона в `ComboBox` стратегий (`Shape::Noop` + `painter.set`), добавлены перенос строк в toast-уведомлениях, блокировка кнопок выбора папки (`picking_dir`), показ ошибок открытия ссылок и статус «Загрузка списка...».
  - В `installer/zapret-ui.nsi` добавлены очистка старого `zapret-bundle`, мягкое удаление старой per-user установки Tauri (v0.1–v0.4) без удаления `com.zapretui.app` и `SetOutPath` перед автозапуском.
  - Проверки: `cargo check --all-targets` (0 ошибок, 0 предупреждений), `cargo test` (17/17), `dumpbin /DEPENDENTS` (только системные DLL Windows, 0 `WebView2`/`msedge`/`VCRUNTIME140.dll`), release `zapret-ui.exe` (14.19 MiB, `requireAdministrator=True`, `resources` dev path отсутствует), NSIS `Zapret UI_0.5.0_x64-setup.exe` (5.84 MiB), визуальный smoke-тест всех 5 экранов (`EdgeChildren=0`, `SINGLE_INSTANCE_TEST` пройден).
- Осталось / next steps:
  - По команде пользователя — подписать `Zapret UI_0.5.0_x64-setup.exe` через `.\scripts\sign-release.ps1` и выпустить релиз `v0.5.0` на GitHub.

## 2026-12-26 (выпуск) — Релиз Zapret UI v0.5.0
- Сделано:
  - Подписан установщик `Zapret UI_0.5.0_x64-setup.exe` (5.84 MiB, SHA-256 `daccd0fb8e34be015edabd22c0627acb00f394b7e4a87a74874b0239b1786a7f`) локальным ключом Ed25519; обе подписи (`.exe.sig` и `SHA256SUMS.txt.sig`) проверены встроенным публичным ключом (`VERIFIED OK`).
  - Обновлён `CHANGELOG.md` (`0.5.0 — 2026-12-26`), создан тег `v0.5.0` и опубликован GitHub Release `v0.5.0` (с 4 подписанными ассетами).
- Осталось / next steps:
  - Проверить автообновление с установленной `v0.4.0` до `v0.5.0` при желании.

## 2026-12-27 — Автозапуск без UAC, умный трей, иконки вкладок и пинги стратегий
- Сделано:
  - Добавлен модуль `src/autostart.rs` — регистрация задачи в Планировщике задач Windows (`ZapretUI_AutoStart`, `HighestAvailable`, `--autostart`, без ограничений на батарею) и удаление задачи при деинсталляции в `installer/zapret-ui.nsi`.
  - Расширен `AppConfig` (`src/config.rs`) полями `auto_start_bypass`, `start_minimized` и `last_autotest_results` с `#[serde(default)]` (обратная совместимость со старым `config.json`); `src/autotest.rs` сохраняет результаты всех рабочих стратегий.
  - Обновлён системный трей (`src/tray.rs`): цветная точка-индикатор состояния на иконке (зелёный / серый / янтарный / голубой / красный) с кэшированием `last_state`, расширенное ПКМ-меню (строка статуса, «Перезапустить обход», «Автоподбор стратегии», пинг рабочих стратегий).
  - Расширен `AppCore` (`src/backend.rs`, `src/lib.rs`): поддержка `--autostart` + скрытый старт в трей, методы `set_auto_start_bypass`, `set_start_minimized`, `spawn_set_autostart_with_windows`, `spawn_restart_zapret`, `spawn_toggle_autotest_from_tray`, сброс прошлых результатов автоподбора при смене папки.
  - Обновлён UI (`src/ui/theme.rs`, `src/ui/mod.rs`, `src/ui/home.rs`, `src/ui/tabs.rs`): векторные мини-иконки на всех 4 вкладках + точки-индикаторы (жёлтая на «Списках» при несохранённых правках, зелёная на «Сервисе» при обновлении), компактная кликабельная статус-пилюля в шапке на не-главных вкладках, отображение пинга и `★` в списке стратегий, новая карточка «Приложение и автозапуск» (4 тумблера) во вкладке «Сервис» (убрана из «Фильтров»).
  - Обновлены `CHANGELOG.md` (`## Не выпущено`) и `README.md`.
  - Проверки: `cargo check --all-targets` (0 ошибок, 0 предупреждений), `cargo test` (20/20, включая новые тесты `autostart`, обратной совместимости `config` и цветных иконок `tray`), release-сборка `zapret-ui.exe` и NSIS `Zapret UI_0.5.0_x64-setup.exe` (5.85 MiB). Скриншоты не переснимались, т.к. у пользователя был запущен `zapret-ui.exe` (PID 11256, повышенные права) с активным single-instance мьютексом — процесс намеренно не завершался.
- Осталось / next steps:
  - Визуально проверить обновлённые экраны после закрытия запущенного `zapret-ui.exe`; по команде пользователя — поднять версию (напр. `0.6.0`), подписать и выпустить релиз на GitHub.

## 2026-12-27 (часть 2) — Автовосстановление, исправления диагностики, проверка сайтов и лог движка
- Сделано:
  - Добавлено **автовосстановление обхода** (`auto_recover_bypass` в `src/config.rs`, `check_internet_alive` в `src/probe.rs`, фоновый watchdog и `select_fallback_strategy` в `src/backend.rs`, запуск в `src/lib.rs`): отслеживает выход из сна ПК и двойной сбой Discord+YouTube при живом интернете, мягко перезапускает стратегию и при повторном сбое переключается на лучшую рабочую альтернативу из результатов автоподбора.
  - Добавлены **кнопки исправления в 1 клик в «Диагностике системы»** (`src/tools.rs`, `src/ui/tabs.rs`): `start_bfe`, `enable_tcp_timestamps`, `open_proxy_settings` (`ms-settings:network-proxy`) и `stop_bypass_services:<csv>` по строгому allowlist с последующим авто-пересканированием.
  - Добавлены **проверка произвольного сайта и быстрые пресеты доменов во вкладке «Списки»** (`normalize_probe_domain` / `check_custom_site` в `src/probe.rs`, `DOMAIN_PRESETS` / `add_user_list_entries_batch` в `src/lists.rs`, UI-строка результата с «В список» и чипы `ChatGPT`/`Twitch`/`SoundCloud`/`Instagram`/`Spotify` в `src/ui/tabs.rs`).
  - Добавлен **сворачиваемый «Лог движка winws2» во вкладке «Сервис»** (`recent_logs` / `clear_logs` в `src/process.rs`, сохранение буфера `stdout`/`stderr` до 8 КБ после выхода процесса, кнопки «Обновить»/«Копировать»/«Очистить»).
  - Обновлены `CHANGELOG.md` (`## Не выпущено`) и `README.md`.
  - Проверки: `cargo check --all-targets` (0 ошибок, 0 предупреждений), `cargo test` (**25/25** — добавлены тесты `normalizes_valid_probe_domains_and_rejects_invalid`, `batch_adds_presets_without_duplicates`, `validates_diagnostic_fix_action_allowlist`, `recent_logs_captures_output_and_survives_exit`, `selects_best_fallback_strategy_skipping_current_and_missing`), `dumpbin /DEPENDENTS` (только системные DLL Windows, 0 `WebView2`/`msedge`/`VCRUNTIME140.dll`), сборка NSIS `Zapret UI_0.5.0_x64-setup.exe` (**5.89 MiB**). Скриншоты не переснимались, т.к. у пользователя запущен повышенный `zapret-ui.exe` (PID `11256`) — процесс не завершался.
- Осталось / next steps:
  - Визуально проверить обновлённые вкладки «Списки» и «Сервис» после закрытия запущенного `zapret-ui.exe`; по команде пользователя — поднять версию (`0.6.0`), подписать и выпустить релиз на GitHub.

## 2026-12-27 (аудит) — Исправление 11 багов во всех изменениях после v0.5.0
- Сделано:
  - Системный трей переведён на выделенный Win32-поток (`src/tray.rs`) с `MsgWaitForMultipleObjects` и прямой привязкой к `AppCore::bind_tray` (без `UiEvent::SyncTray` через скрытое окно); добавлен `close_own_window_by_title` (`src/single_instance.rs`) для гарантированного закрытия скрытого окна при выходе из трея.
  - Исправлен `src/autostart.rs`: двойные кавычки вокруг пути в XML задачи Планировщика и проверка статуса `disabled`/`отключено` в `is_autostart_enabled()` (`/FO LIST`).
  - Исправлен `src/tools.rs`: строгая проверка токена `0x1` для `ProxyEnable`, ожидание фактической остановки служб (до 1.5 с) и fallback `rundll32.exe shell32.dll,Control_RunDLL inetcpl.cpl,,4` для Windows LTSC.
  - Исправлен `src/process.rs`: добавлена `trim_leading_utf8_continuations` после обрезки 8 КБ хвоста `stdout`/`stderr` + тест `trim_leading_utf8_continuations_keeps_valid_cyrillic_utf8`.
  - Исправлены `src/autotest.rs`, `src/backend.rs`, `src/lib.rs`: удержание `OwnedMutexGuard` на время автоподбора, ранние проверки `autotest.running` до `process_op_lock.lock().await`, один вызов `initial_snapshot()` при старте, `services_check_seq` против устаревших ответов, `UiEvent::AutotestCancelling`, доработанный watchdog (`running -> error`, `tried_fallbacks`, сброс при ручной смене стратегии).
  - Исправлен UI (`src/ui/theme.rs`, `src/ui/home.rs`, `src/ui/mod.rs`, `src/ui/tabs.rs`): векторная 5-конечная звёздочка вместо `U+2605`, две неперекрывающиеся зоны перетаскивания шапки вокруг статус-пилюли, `refresh_engine_log_if_open` на всех перезапусках, защита `trigger_quick_add && controls_enabled`, вёрстка `custom_site_result` с усечением длинного домена, компактный ряд пресетов, уменьшенные минимумы высоты редактора и честная подсказка пустого лога при активном движке.
  - Проверки: `cargo check --all-targets` (0 ошибок, 0 предупреждений), `cargo test` (**26/26**), `dumpbin /DEPENDENTS` (только системные DLL Windows, 0 `WebView2`/`msedge`/`VCRUNTIME140.dll`), сборка NSIS `Zapret UI_0.5.0_x64-setup.exe` (**5.9 MiB**).
- Осталось / next steps:
  - Визуально проверить обновлённые экраны после закрытия запущенного `zapret-ui.exe` (PID `11256`); по команде пользователя — выпустить релиз `v0.6.0`.

## 2026-12-27 (выпуск) — Релиз Zapret UI v0.6.0
- Сделано:
  - Поднята версия до `0.6.0` в `Cargo.toml`, `Cargo.lock`, `installer/zapret-ui.nsi` и `build.rs`; оформлен раздел `0.6.0 — 2026-12-27` в `CHANGELOG.md`.
  - Проверки: `cargo check --all-targets` (0 ошибок, 0 предупреждений), `cargo test` (**26/26**), `dumpbin /DEPENDENTS` (только системные DLL Windows, 0 `WebView2`/`msedge`/`VCRUNTIME140.dll`).
  - Собран NSIS-установщик `Zapret UI_0.6.0_x64-setup.exe` (**5.9 MiB**, SHA-256 `debf823b03b30bd6f851d59c8b89efdf4c924040fd722aeff0b3d66e4971bd45`), подписан локальным ключом Ed25519; обе подписи (`.exe.sig` и `SHA256SUMS.txt.sig`) проверены встроенным публичным ключом (`VERIFIED OK`).
  - Создан тег `v0.6.0`, отправлены ветка и тег в `origin`, опубликован GitHub Release `v0.6.0` с 4 подписанными ассетами.
- Осталось / next steps:
  - При желании проверить автообновление с установленной `v0.5.0` до `v0.6.0` и визуально осмотреть новые вкладки «Списки» и «Сервис».

## 2026-12-27 (донаты) — Кошелёк USDT (BEP20) в README и окне «О разработчике»
- Сделано:
  - Взял адрес `0x104EA56eC97149d33E1C9d3098bd24E0664ea5D5` (USDT, сеть BEP20 / BNB Smart Chain) из `SiliconAge/README.md` и `SiliconAgeSite/support.html`.
  - Добавил раздел «Поддержать проект» в `README.md` и компактный блок «ПОДДЕРЖАТЬ РАЗРАБОТКУ» с кнопкой «Копировать» в модальное окно «О разработчике» (`src/ui/tabs.rs`).
  - Обновлены `CHANGELOG.md` (`## Не выпущено`) и `SESSIONS.md`.
- Осталось / next steps:
  - Изменения войдут в следующий релиз при команде пользователя (на странице GitHub уже видны в `README.md`).

## 2026-12-28 — Встроенный нативный Telegram Proxy (MTProto → WS / CF / H2 / Worker / TCP)
- Сделано:
  - Изучен `Flowseal/tg-ws-proxy` (`v1.12.0`, MIT) и реализован нативный аналог на Rust прямо внутри `zapret-ui.exe` (+0.28 MiB к установщику, 0 сторонних `.exe` / Python / новых DLL):
    - `src/tg_proxy/crypto.rs`: obfuscated2 handshake (`abridged`, `intermediate`, `secure`/`dd`), `generate_relay_init`, раздельный `CryptoCtx` (`into_halves`), `MsgSplitter`, обрезка/добавление padding для H2.
    - `src/tg_proxy/ws.rs`: асинхронный `RawWebSocket` поверх TCP/TLS (`tokio-rustls` + `rustls` + `webpki-roots`), безопасный Domain Fronting (`FrontingCertVerifier` проверяет сертификат на настоящий домен Telegram), фрагментация, PING/PONG и корректный CLOSE.
    - `src/tg_proxy/transport.rs`: `WsPool` с предпрогревом и автопереключением fronting, декодер и автообновление 20 доменов `DcBalancer`, `CfConnector` с cooldown, HTTP/2-мост `try_bridge_cf_h2` (`/api`), `connect_cf_worker`, `TcpBackoff`, двусторонние перешифровывающие мосты WS/TCP.
    - `src/tg_proxy/mod.rs`: `TgProxyConfig` (`port`, `secret`, `auto_start`, `dc_redirects`, `enable_cf_proxy`, `enable_h2_media`, `cf_user_domains`, `cf_worker_domains`), `TgProxyManager`, `build_tg_proxy_link`, `open_tg_proxy_link` (`ShellExecuteW`).
  - Интегрировано в `src/config.rs` (обратная совместимость), `src/lists.rs` (пресет `CF Worker`), `src/backend.rs` (`AppCore` + `tg_proxy_op_lock`), `src/tray.rs` («Включить/Отключить TG Proxy» и «Открыть прокси в Telegram»), `src/lib.rs`.
  - Обновлён UI: новая вкладка `src/ui/telegram.rs` (управление, статистика, настройки, сворачиваемый лог), векторная иконка `TabIcon::Telegram` (5 вкладок в шапке), компактная строка статуса Telegram Proxy на «Главной» (`src/ui/home.rs`).
  - Обновлены `CHANGELOG.md` (`## Не выпущено`) и `README.md`.
  - Проверки: `cargo check --all-targets` (0 ошибок, 0 предупреждений), `cargo test` (**32/32**, добавлены 6 новых тестов `tg_proxy`), `dumpbin /DEPENDENTS` (только системные DLL Windows, 0 `WebView2`/`msedge`/`VCRUNTIME140.dll`), сборка NSIS `Zapret UI_0.6.0_x64-setup.exe` (**6.18 MiB**). Скриншоты не переснимались, т.к. у пользователя запущен `zapret-ui.exe` (PID `29816`).
- Осталось / next steps:
  - Визуально проверить 5 вкладок и новую вкладку «Telegram» после закрытия запущенного `zapret-ui.exe`, протестировать живое подключение Telegram Desktop (`tg://proxy`), и по команде пользователя выпустить релиз (например, `v0.7.0`).

## 2026-12-28 — Аудит и исправление багов Telegram Proxy, трея и UI
- Сделано:
  - Проведён аудит всего кода после `v0.6.0` (Telegram Proxy, backend, трей, UI) и проверены протокол `Flowseal/tg-ws-proxy` и реальный TLS-сертификат `149.154.167.220:443`.
  - Исправлено 13 багов:
    - `src/tg_proxy/crypto.rs`: `dc_idx()` для тестовых DC (`dc + 10000`), добавлен `normalize_secret_hex()`.
    - `src/tg_proxy/ws.rs`: `FrontingCertVerifier` fallback на `web.telegram.org` для `*.telegram.org`, явная ошибка при > 8 КБ заголовках, `RawWebSocket::is_alive()`.
    - `src/tg_proxy/transport.rs`: `wait_for_stop`, cache-buster и дедупликация CF-доменов, `WsPool` (`in_flight` дедуп, проверка живости, graceful close при `clear()`), `CfConnector` (единый `h2_client`, cooldown, plain HTTP fallback при RST на TLS), `try_bridge_cf_h2` (`tokio::join!`, обработка ошибок upstream, MTProto-фрейминг ошибок через `encode_mtproto_reply`), `bridge_ws_reencrypt` (отправка `OP_CLOSE` с кодом пира), `bridge_tcp_reencrypt` (отмена по `stop_rx`).
    - `src/tg_proxy/mod.rs`: `ensure_secret()` сохраняет `dd<32hex>` и uppercase, изолированный `Arc<TgProxyStats>` на запуск, `ActiveConnGuard` с `try_update` + `saturating_sub`, сквозной `stop_rx` в `handle_client`, `sync_stopped_config()`.
    - `src/backend.rs`, `src/lib.rs`: `UiEvent::Toast` + `emit_toast()` для ошибок `TrayAction::OpenTgProxyLink`, синхронизация порта/ссылки в остановленном состоянии.
    - `src/ui/telegram.rs`, `src/ui/mod.rs`: фикс ширины строки Secret + «Новый», кнопка «Сбросить», жёлтый бейдж `dirty` на вкладке «Telegram», сохранение `custom` DC-редиректов, вывод реальной ошибки при перезапуске после сохранения конфига.
  - Проверки: `cargo check --all-targets` (0 ошибок, 0 предупреждений), `cargo test` (**38/38** за 0.73 с, +6 новых тестов), пересобран NSIS `Zapret UI_0.6.0_x64-setup.exe` (**6.2 MiB**), `dumpbin /DEPENDENTS` — только системные DLL Windows. Обновлён `CHANGELOG.md` (`## Не выпущено`).
- Осталось / next steps:
  - Визуально проверить 5 вкладок и вкладку «Telegram» после закрытия запущенного `zapret-ui.exe`, протестировать живое подключение Telegram Desktop (`tg://proxy`), и по команде пользователя выпустить релиз (например, `v0.7.0`).

## 2026-12-28 — Повторный аудит Telegram Proxy и UI
- Сделано:
  - Проведён повторный аудит всего нового кода и сверка с `Flowseal/tg-ws-proxy` (`bridge.py`, `cf_h2.py`, `pool.py`), плюс живой тест WS Upgrade на `149.154.167.220:443` с `SNI=sprinthost.ru` (`HTTP/1.1 101 Switching Protocols`).
  - Исправлено 8 багов:
    - `src/tg_proxy/crypto.rs`: `MAX_SPLITTER_PACKET` (16 МБ) и `saturating_add` в `MsgSplitter::next_packet_len` + тест `msg_splitter_disables_on_oversized_packet_instead_of_stalling`.
    - `src/tg_proxy/transport.rs`: `parse_domain_list_strict()` (+ тест), backoff 15–120 с в `WsPool`, отмена по `stop_rx` в `WsPool::connect_one`, `CfConnector::connect_cf_ws` и `connect_cf_worker`, очистка просроченных `cooldowns`, в `try_bridge_cf_h2` — корректная обработка пустого `200 OK` (`msgs_ack`), проверка `HTTP/2` и `MAX_H2_PACKET`, 5-секундный `drain_deadline` после EOF клиента.
    - `src/tg_proxy/mod.rs`: отмена фонового `fetch_remote_cfproxy_domains()` по `stop_rx`, дренаж `active_connections` до 200 мс в `stop_async`, передача `stop_rx` в `connect_cf_worker`/`connect_cf_ws`.
    - `src/backend.rs`: `is_running()` внутри `tg_proxy_op_lock` в `spawn_toggle_tg_proxy_from_tray`.
    - `src/ui/home.rs`, `src/ui/telegram.rs`, `src/ui/mod.rs`: отображение `Запуск...` на «Главной», строгая проверка доменов в форме и `is_tg_form_dirty`, обновление статистики при `active_connections > 0` после остановки.
  - Проверки: `cargo check --all-targets` (0 ошибок, 0 предупреждений), `cargo test` (**40/40** за 0.85 с), пересобран NSIS `Zapret UI_0.6.0_x64-setup.exe` (**6.21 MiB**), `dumpbin /DEPENDENTS` — только системные DLL Windows. Обновлён `CHANGELOG.md` (`## Не выпущено`).
  - Примечание: `cargo clippy` не установлен в локальном toolchain (`rustup component add clippy`).
- Осталось / next steps:
  - Визуально проверить 5 вкладок и вкладку «Telegram» после закрытия запущенного `zapret-ui.exe`, протестировать живое подключение Telegram Desktop (`tg://proxy`), и по команде пользователя выпустить релиз (например, `v0.7.0`).

## 2026-12-28 — Внедрение 6 новых функций (LAN+QR, проверка маршрутов TG, уведомления, бэкап, Топ-5, аптайм)
- Сделано:
  - Добавлена pure-Rust зависимость `qrcode = "0.14"` (0 новых системных DLL).
  - **П.1 (LAN + QR-код для телефона)**: `TgProxyConfig::allow_lan`, `detect_lan_ipv4()`, `build_tg_proxy_link_for_host()`, `ensure_tg_proxy_firewall_rule()` (только `profile=private`), бинд `0.0.0.0` при `allow_lan`, тумблер во вкладке «Telegram», модалка `render_tg_qr_modal` с векторным QR-кодом и кнопкой открытия порта в Windows Firewall.
  - **П.2 («Проверить маршруты» TG)**: `probe_tg_routes()` в `src/tg_proxy/transport.rs` (параллельная проверка `Direct WS`, `Domain Fronting`, `CF Proxy`, `CF Worker` с пингом) и вывод карточки результатов во вкладке «Telegram».
  - **П.3 (Уведомления в трее)**: `TrayController::notify()` + `show_tray_balloon()` (`Shell_NotifyIconW` / `NIF_INFO`, поиск `HWND` класса `tray_icon_app`), `AppCore::notify_if_hidden()`, тумблер `tray_notifications` в «Сервисе».
  - **П.4 (Автопроверка Flowseal + Экспорт/Импорт)**: тихая проверка обновлений стратегий Flowseal через 2 с после старта; новый модуль `src/backup.rs` (`export_backup`, `import_backup`, лимит 5 МБ, проверка `schema_version` и секрета TG Proxy) и карточка «Резервная копия настроек» в «Сервисе».
  - **П.5 (Топ-5 + пользовательские сайты в автоподборе)**: `AutotestMode::FastTop5`, `select_fast_top_strategies()`, `read_probeable_user_domains()` (до 4 доменов), расширенный `probe_for_autotest()`, кнопка «Топ-5» на «Главной» и тумблер `autotest_include_user_sites` в «Сервисе» (с merge результатов для Топ-5).
  - **П.6 (Аптайм + сброс статистики TG)**: `ProcessStatus::started_at` + `format_uptime()` на «Главной» и `reset_counters_keep_active()` + кнопка «Сброс» во вкладке «Telegram».
  - Проверки: `cargo check --all-targets` (0 ошибок, 0 предупреждений), `cargo test` (**46/46** за 0.83 с, +6 новых тестов), пересобран NSIS `Zapret UI_0.6.0_x64-setup.exe` (**6.27 MiB**), `dumpbin /DEPENDENTS` — только системные DLL Windows. Обновлён `CHANGELOG.md` (`## Не выпущено`).
- Осталось / next steps:
  - Провести аудит/живое тестирование новых функций (LAN+QR, уведомления в трее, «Проверить маршруты», бэкап, Топ-5) после закрытия запущенного `zapret-ui.exe`, и по команде пользователя выпустить `v0.7.0`.

## 2026-12-28 — Аудит и исправление 9 багов в пакете из 6 новых функций
- Сделано:
  - Проведён полный аудит изменений `5afaa1f` (`backup.rs`, `tray.rs`, `autotest.rs`, `backend.rs`, `transport.rs`, `ui/home.rs`, `ui/mod.rs`, `ui/telegram.rs`).
  - Исправлено 9 багов:
    - `src/tray.rs`: исправлен `uID` в `show_tray_balloon` (`[2, 1, 3, 4, 0]` — `tray-icon 0.29` выдаёт `internal_id = 2`) и обрезка `copy_wide_truncated` по границам `char` (не рвёт суррогатные пары UTF-16).
    - `src/autotest.rs`: `merge_autotest_results()` (+ тест) удаляет провалившиеся проверенные стратегии при merge в режиме «Топ-5», сохраняя непроверенные.
    - `src/backup.rs`, `src/backend.rs`: нормализация доменов TG при импорте, `process_op_lock` и проверка `autotest.running`, `resolve_active_dir`, перезапуск обхода после импорта, вывод ошибки привязки порта TG Proxy, `start_autotest` возвращает `(total, first_name)`, `spawn_probe_tg_routes` принимает `override_cfg`.
    - `src/tg_proxy/transport.rs`: `probe_tg_routes` уважает `enable_h2_media` и добавляет plain HTTP fallback для `CF Proxy` и `CF Worker`.
    - `src/ui/home.rs`, `src/ui/mod.rs`, `src/ui/telegram.rs`: исправлен прогресс-бар и `1 / 5` в «Топ-5», кэширование `tg_cached_lan_ip` и `tg_qr_cache` (+ кнопка «Обновить IP» и подсказка при `dirty`), тест несохранённых настроек в «Проверить маршруты», фикс вёрстки строк маршрутов (обрезка длинного домена без выталкивания пинга и `×`), компактная кнопка «Сброс» статистики.
  - Проверки: `cargo check --all-targets` (0 ошибок, 0 предупреждений), `cargo test` (**47/47** за 1.04 с), пересобран NSIS `Zapret UI_0.6.0_x64-setup.exe` (**6.28 MiB**), `dumpbin /DEPENDENTS` — только системные DLL Windows. Обновлён `CHANGELOG.md` (`## Не выпущено`).
- Осталось / next steps:
  - Протестировать вручную все новые функции после закрытия запущенного `zapret-ui.exe` и по команде пользователя выпустить `v0.7.0`.

## 2026-12-28 — Проверка DNS (DoH), код Cloudflare Worker и Discord Voice
- Сделано:
  - **П.1 (Проверка подмены DNS / DoH)**: в `src/probe.rs` добавлены `parse_doh_a_records()`, `is_bogon_or_stub_ipv4()`, `is_known_cloudflare_discord_ipv4()`, `evaluate_dns_check()` и асинхронный `check_dns_spoofing()` (`1.1.1.1` / `8.8.8.8` / `cloudflare-dns.com`); в `src/tools.rs` добавлены `DiagnosticFixKind::OpenNetworkSettings`, `open_windows_network_settings()` (`ms-settings:network-status`, fallback `ncpa.cpl`) и `append_diagnostic_items()`; в `src/backend.rs` асинхронная проверка запускается параллельно с локальной диагностикой; в `src/ui/tabs.rs` кнопка «Настройки DNS» работает без прав админа.
  - **П.2 (Код Cloudflare Worker)**: в `src/tg_proxy/transport.rs` добавлена `CF_WORKER_JS` (скрипт `Flowseal/tg-ws-proxy` с allowlist IPv4 Telegram DC `149.154.*` / `91.105.192.*` / `91.108.*`); в `src/tools.rs` — `open_cloudflare_dashboard()`; в `src/ui/telegram.rs` и `src/ui/mod.rs` — кнопка «Код Worker» и модалка `render_tg_worker_modal` с 4 шагами, прокручиваемым кодом, 1-клик копированием, открытием Cloudflare и переходом в «Списки».
  - **П.4 (Discord Voice)**: в `src/tg_proxy/ws.rs` добавлен `RawWebSocket::connect_with_protocol()` (опциональный `Sec-WebSocket-Protocol`); в `src/probe.rs` добавлен `check_discord_voice()` (`gateway.discord.gg` WSS + `latency.discord.media/rtc` + гонка TCP:443 по RTC-узлам) и `check_discord_voice_diagnostic()`; на «Главной» (`src/ui/home.rs`, `src/ui/mod.rs`) в карточке Discord отображается компактный бейдж `Голос • <мс>` с тултипом региона/деталей, а в «Диагностике системы» — пункт «Discord Voice (голос)».
  - Проверки: `cargo check --all-targets` (0 ошибок, 0 предупреждений), `cargo test` (**51/51** за 0.59 с, +4 новых теста), `dumpbin /DEPENDENTS` — только системные DLL Windows (0 WebView2/Edge/VCRUNTIME), пересобран NSIS `Zapret UI_0.6.0_x64-setup.exe` (**6.3 MiB**). Обновлены `CHANGELOG.md` (`## Не выпущено`) и `SESSIONS.md`.
- Осталось / next steps:
  - Проверить визуально вёрстку бейджа `Голос` и модалки Worker после закрытия пользовательского `zapret-ui.exe` (PID `29816`); по команде пользователя выпустить `v0.7.0`.

## 2026-12-28 — Аудит и исправление 8 багов (DNS DoH, CF Worker, Discord Voice)
- Сделано:
  - `src/tg_proxy/transport.rs`: закрыт bypass в `isTelegramDcIp()` (строгая проверка 4 октетов IPv4 `0..=255` вместо простого `startsWith`), укорочены длинные строки `CF_WORKER_JS`, усилен тест.
  - `src/probe.rs`: добавлены `is_bogon_or_stub_ipv6()` и `system_bad_ipv6` (`::1`, `::`, ULA, link-local), проверка всех IPv4 из `discord.system_ips`, устранён ложный `ok` при `doh_provider.is_none()` и пустом ответе одного домена, параллельная гонка `1.1.1.1`/`8.8.8.8` DoH через `JoinSet` (`3с/2с`), HTTP 2xx для `latency.discord.media/rtc`, `ws.close().await`, 3 новых сценария в unit-тестах и `#[ignore]` живой тест `live_dns_doh_and_discord_voice_smoke`.
  - `src/tools.rs`, `src/backend.rs`, `src/ui/mod.rs`: `UiEvent::DiagnosticFixApplied { result, rerun_diagnostics }` — отмена пустого пересканирования диагностики после `open_proxy_settings` и `open_network_settings`.
  - `src/ui/telegram.rs`: `ScrollArea::both()` для кода, `.wrap()` на подсказке, вёрстка кнопок через `horizontal_wrapped`, автопереключение на `general` по «К спискам» (если нет несохранённых правок), взаимоисключение модалок QR/Worker/About.
  - `src/ui/home.rs`: ровный бейдж `Голос` высотой `18px` через `allocate_exact_size` + `painter` с тултипом по всей площади.
  - Проверки: `cargo check --all-targets` (0 ошибок, 0 предупреждений), `cargo test` (**51/51** passed, 1 ignored), живой тест `live_dns_doh_and_discord_voice_smoke` (**ok** за 0.69 с: `DoH 1.1.1.1` согласован с системным DNS, `discord.com: 162.159.136.232`; `Discord Voice` онлайн, `helsinki`, `59 мс`), `dumpbin /DEPENDENTS` — только системные DLL Windows, NSIS `Zapret UI_0.6.0_x64-setup.exe` (**6.31 MiB**).
- Осталось / next steps:
  - Визуально проверить бейдж `Голос` и модалку Worker после закрытия пользовательского `zapret-ui.exe` (PID `29816`); по команде пользователя выпустить `v0.7.0`.

## 2026-12-28 — Полный сквозной аудит UI и связки UI ↔ backend (10 багов)
- Сделано:
  - `src/probe.rs`, `src/backend.rs`: добавлена лёгкая `check_basic_services()` для watchdog (без WSS и 5 RTC TCP-коннектов каждые 30 с).
  - `src/backend.rs`, `src/autotest.rs`, `src/ui/mod.rs`: ошибка старта автоподбора из UI/трея больше не останавливает работающий обход и не перетирает `process.state`; `AutotestFinished.results` всегда совпадает с `config.json` и заменяет `self.autotest_results` даже при пустом результате.
  - `src/ui/mod.rs`: перетаскивание шапки считается по фактическим `Rect` пилюли и правых кнопок (без магических чисел); `apply_snapshot(snap, reset_tg_form)` не сбрасывает черновик формы TG при обновлении Flowseal; при `DirChanged` и `BackupImported` полностью сбрасываются `pending_list_after_save`, буферы редактора, `custom_site_result` и (для бэкапа) статус обновлений; `ⓘ` закрывает открытые модалки QR/Worker.
  - `src/ui/tabs.rs`, `src/ui/telegram.rs`, `src/ui/home.rs`: fallback и кнопка «Повторить» при `filters == None`, увеличен `btn_reserve` в «Списках» (`112`/`214`), «Сохранить» активна только при `is_list_dirty()`, валидация несохранённой формы TG перед «Проверить маршруты», тултип ошибки и `...` для `Telegram Proxy` на «Главной».
  - Проверки: `cargo check --all-targets` (0 ошибок, 0 предупреждений), `cargo test` (**51/51** passed, 1 ignored), `dumpbin /DEPENDENTS` — только системные DLL Windows, NSIS `Zapret UI_0.6.0_x64-setup.exe` (**6.31 MiB**).
- Осталось / next steps:
  - Визуально проверить UI после закрытия пользовательского `zapret-ui.exe` (PID `29816`); по команде пользователя выпустить `v0.7.0`.

## 2026-12-28 (выпуск) — Релиз Zapret UI v0.7.0
- Сделано:
  - Поднята версия до `0.7.0` в `Cargo.toml`, `Cargo.lock`, `build.rs` и `installer/zapret-ui.nsi`; актуализирован `README.md`, оформлен раздел `0.7.0 — 2026-12-28` в `CHANGELOG.md`.
  - Проверки: `cargo check --all-targets` (0 ошибок, 0 предупреждений), `cargo test` (**51/51** passed, 1 ignored), `dumpbin /DEPENDENTS` — только системные DLL Windows (0 WebView2 / Edge / `VCRUNTIME140.dll`).
  - Собран NSIS-установщик `Zapret UI_0.7.0_x64-setup.exe` (**6.31 MiB**, SHA-256 `bcf1bae8b8cc3f9608d497846e613f5827aba229ace2034891389faf099cb3ec`), подписан локальным ключом Ed25519; обе подписи (`.exe.sig` и `SHA256SUMS.txt.sig`) проверены встроенным публичным ключом (`VERIFIED OK`).
  - Создан тег `v0.7.0`, отправлены ветка и тег в `origin`, опубликован GitHub Release `v0.7.0` с 4 подписанными ассетами.
- Осталось / next steps:
  - При желании проверить автообновление с установленной `v0.6.0` до `v0.7.0` и протестировать TG Proxy (включая LAN/QR) в живом клиенте.

## 2026-12-31 (выпуск) — Патч-релиз Zapret UI v0.7.1 (WinDivert FWP_E_IN_USE)
- Сделано:
  - Исправлена обработка ошибки `windivert: error opening filter: The object is referenced by other objects so cannot be deleted.` (`FWP_E_IN_USE`).
  - `src/process.rs`: точная классификация ошибок `WinDivert` (`classify_child_failure` — различает `FWP_E_IN_USE`, `marked for deletion`, блокировку/удаление драйвера антивирусом, остановленный `BFE`, блокировку античитом Vanguard/FACEIT и отсутствие прав), однократный автосброс и повторная попытка запуска при `is_recoverable_windivert_error` (+ 2 новых unit-теста).
  - `src/tools.rs`, `src/backend.rs`: `reset_windivert_driver()`, пункт «Драйвер WinDivert» в «Диагностике системы» и кнопка **«Сбросить»** (`reset_windivert`, с остановкой собственного процесса под `process_op_lock`).
  - `installer/zapret-ui.nsi`: очистка служб `WinDivert` и `WinDivert14` при обновлении и удалении.
  - Поднята версия до `0.7.1` (`Cargo.toml`, `Cargo.lock`, `build.rs`, `installer/zapret-ui.nsi`), обновлён `CHANGELOG.md`.
  - Проверки: `cargo check --all-targets` (0 ошибок, 0 предупреждений), `cargo test` (**53/53** passed, 1 ignored), `dumpbin /DEPENDENTS` — только системные DLL Windows.
  - Собран NSIS-установщик `Zapret UI_0.7.1_x64-setup.exe` (**6.32 MiB**, SHA-256 `a959feb2e2c11c48f6269ae64ef1a3e4219e2573951bb429ff2b5e6ae8c192da`), подписан ключом Ed25519 (`VERIFIED OK` для `.exe.sig` и `SHA256SUMS.txt.sig`), создан тег `v0.7.1` и опубликован GitHub Release `v0.7.1`.
- Осталось / next steps:
  - Обновиться с `v0.7.0` до `v0.7.1` через автообновление (или вручную из релиза) и проверить запуск стратегии `ALT3`.
