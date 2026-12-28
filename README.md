# Zapret UI

Нативное Windows-приложение на **Rust (`egui` / `eframe`)** с тёмным интерфейсом для удобного управления обходом DPI на базе [Flowseal/zapret-discord-youtube](https://github.com/Flowseal/zapret-discord-youtube) и [bol-van/zapret](https://github.com/bol-van/zapret).

**Без Microsoft Edge / WebView2 и без Node.js** — приложение работает полностью автономно даже на сборках Windows с удалённым Edge.

## Возможности

- **Полная независимость от Microsoft Edge** — нативный интерфейс на Rust (`egui`/`eframe` + DirectX 12 / WARP), без `WebView2` и фоновых процессов `msedgewebview2.exe`.
- **Автоматический запуск от имени администратора и автозапуск с Windows без UAC** — в `.exe` вшит Windows UAC-манифест `requireAdministrator` (с запасным авто-повышением через `runas` и кнопкой перезапуска от админа в интерфейсе). Во вкладке «Сервис» → «Приложение и автозапуск» можно включить тихий автозапуск с Windows через Планировщик задач (`HighestAvailable`), старт свёрнутым в трей, автовключение обхода и автовосстановление обхода после сна ПК или обрыва связи.
- **Защита от повторного запуска** — повторное открытие ярлыка выводит на экран уже запущенное (или свёрнутое в трей) окно вместо создания второй копии.
- **Встроенный локальный Telegram Proxy** — нативный Rust-модуль (без Python и сторонних `.exe`, по протоколу MIT-проекта `Flowseal/tg-ws-proxy`): локальный MTProto-прокси на `127.0.0.1:1443` с переключением маршрутов `WebSocket (TLS / Domain Fronting)` → `Cloudflare Worker` → `Cloudflare Proxy (HTTP/2 медиа и WS)` → `Direct TCP`, подключением в 1 клик через `tg://proxy`, живой статистикой и логом.
- **Работа из коробки** — в установщик вшиты 24 актуальные стратегии `zapret-discord-youtube v2.0.0` (`winws2.exe`, `WinDivert64.sys`, `lua/`, `lists/`), автоматически синхронизируемые в безопасный ASCII-путь в `%LOCALAPPDATA%`.
- **Автоподбор лучшей стратегии** — автоматический прогон всех стратегий с проверкой Discord, YouTube и YouTube Media (`ytimg`), живым прогресс-баром, применением самой быстрой рабочей стратегии и сохранением пингов всех рабочих вариантов в списке стратегий и меню трея.
- **Живой статус сервисов** — проверка доступности и задержки (мс) Discord и YouTube.
- **Фильтры и режимы** — `Game Filter` (Выкл / TCP / UDP / Все), `IPSet Filter` (`none` / `loaded` / `any`), `YouTube WS Mode` (`disabled` / `ws-disorder` / `ws-disorder2` / `ws-fake`), замена активных фейков UDP (`Discord UDP` и `GameFilter UDP`).
- **Редактор пользовательских списков** — управление `list-general-user.txt`, `list-exclude-user.txt` и `ipset-exclude-user.txt` с быстрым добавлением доменов, проверкой доступности любого сайта (с пингом и кнопкой «В список»), пресетами популярных сервисов (`ChatGPT`, `Twitch`, `SoundCloud`, `Instagram`, `Spotify`), защитой от потери несохранённых правок и защитой от пустых файлов.
- **Диагностика, обслуживание и лог движка** — проверка прав администратора, службы BFE, TCP Timestamps (с поддержкой Windows 11 `allowed` и русской OEM-кодировки CP866), системного прокси, конфликтующего ПО/служб, целостности файлов и цифровых подписей с кнопками исправления в 1 клик, копированием отчёта, очисткой кэша Discord и сворачиваемым логом `stdout`/`stderr` движка `winws2` (последние 8 КБ).
- **Защита от подмены** — вшитый на этапе сборки SHA-256 манифест встроенного пакета (`bin/*.exe|dll|sys`, `lua/*.lua`, `general*.bat`) с автовосстановлением при повреждении, проверка цифровой подписи драйвера `WinDivert64.sys` через Windows Authenticode (`WinVerifyTrust`), изоляция путей в парсере стратегий и криптографическая проверка автообновлений встроенным ключом **Ed25519**.
- **Автообновления** — проверка и установка новых версий **Zapret UI** (только с валидной подписью `.sig` Ed25519) и обновление пакета стратегий / `ipset-all.txt` с GitHub.
- **Умный системный трей** — цветная точка-индикатор статуса на иконке (зелёный / серый / янтарный / голубой / красный), сворачивание в трей, строка статуса, включение/выключение, перезапуск обхода, автоподбор и быстрое переключение стратегий (с пингом из последнего автоподбора) правой кнопкой мыши.

## Установка

1. Скачайте последний `Zapret UI_x.x.x_x64-setup.exe` из раздела [Releases](https://github.com/cani2223322-ux/zapret-ui/releases).
2. *(Опционально)* Сверьте SHA-256 скачанного файла с `SHA256SUMS.txt` из релиза.
3. Установите приложение — оно не требует Microsoft Edge или WebView2 и при запуске автоматически запросит права администратора (UAC) для WinDivert.
4. Нажмите **«Автоподбор»** на главном экране или выберите стратегию вручную.

## Сборка и подпись релизов

Требуется только **Rust (MSVC)** (и **NSIS / `makensis.exe`** для упаковки установщика; Node.js и WebView2 больше не нужны).

```powershell
# Проверка и прогон всех юнит-тестов
cargo test

# Сборка release-бинарника с UAC-манифестом requireAdministrator
cargo build --release --bin zapret-ui

# Сборка чистого NSIS-установщика без WebView2 (target\release\bundle\nsis\)
powershell -ExecutionPolicy Bypass -File .\scripts\build-installer.ps1

# Подпись собранного установщика локальным приватным ключом Ed25519 (создаёт *.sig и SHA256SUMS.txt)
powershell -ExecutionPolicy Bypass -File .\scripts\sign-release.ps1
```

## Поддержать проект

Проект бесплатный и развивается в свободное время. Если Zapret UI оказался полезным, можно поддержать разработку донатом:

- **USDT (сеть BEP20 / BNB Smart Chain):** `0x104EA56eC97149d33E1C9d3098bd24E0664ea5D5`
  > Отправляйте только USDT и только в сети BEP20 — перевод в другой сети или другой монетой может потеряться.

## Благодарности

- [bol-van/zapret](https://github.com/bol-van/zapret) — оригинальное ядро обхода DPI (`winws2`).
- [Flowseal/zapret-discord-youtube](https://github.com/Flowseal/zapret-discord-youtube) — готовые стратегии, Lua-скрипты и списки для Discord и YouTube.
- [Flowseal/tg-ws-proxy](https://github.com/Flowseal/tg-ws-proxy) — протокол и архитектура локального MTProto → WebSocket / CF Proxy (MIT).
