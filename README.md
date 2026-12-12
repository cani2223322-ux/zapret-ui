# Zapret UI

Современное Windows-приложение на **Tauri v2 (Rust + HTML/CSS/JS)** с тёмным glassmorphism-интерфейсом для удобного управления обходом DPI на базе [Flowseal/zapret-discord-youtube](https://github.com/Flowseal/zapret-discord-youtube) и [bol-van/zapret](https://github.com/bol-van/zapret).

## Возможности

- **Работа из коробки** — в приложение уже вшиты 24 актуальные стратегии `zapret-discord-youtube v2.0.0` (`winws2.exe`, `WinDivert64.sys`, `lua/`, `lists/`), которые автоматически синхронизируются в безопасный ASCII-путь в `%LOCALAPPDATA%`.
- **Автоподбор лучшей стратегии** — автоматический прогон всех стратегий с проверкой Discord, YouTube и YouTube Media (`ytimg`), живым прогресс-баром и автоматическим применением самой быстрой рабочей стратегии.
- **Живой статус сервисов** — проверка доступности и задержки (мс) Discord и YouTube.
- **Фильтры и режимы** — `Game Filter` (Выкл / TCP / UDP / Все), `IPSet Filter` (`none` / `loaded` / `any`), `YouTube WS Mode` (`disabled` / `ws-disorder` / `ws-disorder2` / `ws-fake`), замена активных фейков UDP (`Discord UDP` и `GameFilter UDP`).
- **Редактор пользовательских списков** — управление `list-general-user.txt`, `list-exclude-user.txt` и `ipset-exclude-user.txt` с быстрым добавлением доменов и защитой от пустых файлов.
- **Диагностика и обслуживание** — проверка прав администратора, службы BFE, TCP Timestamps, системного прокси, конфликтующего ПО/служб с копированием отчёта, а также очистка кэша Discord.
- **Автообновления** — проверка и установка новых версий **Zapret UI** и обновление пакета стратегий / `ipset-all.txt` прямо с GitHub.
- **Системный трей** — сворачивание в трей, включение/выключение и быстрое переключение стратегий правой кнопкой мыши.

## Установка

1. Скачайте последний `Zapret UI_x.x.x_x64-setup.exe` из раздела [Releases](https://github.com/cani2223322-ux/zapret-ui/releases).
2. Установите приложение и запустите его **от имени администратора** (требуется для драйвера WinDivert).
3. Нажмите **«Автоподбор»** на главном экране или выберите стратегию вручную.

## Сборка из исходников

Требуются **Node.js** и **Rust (MSVC)** + установленный WebView2 (встроен в Windows 10/11).

```powershell
npm.cmd install
# Запуск в режиме разработки (из PowerShell от имени администратора)
npm.cmd run dev
# Сборка релизного установщика (src-tauri\target\release\bundle\nsis\)
npm.cmd run build
```

## Благодарности

- [bol-van/zapret](https://github.com/bol-van/zapret) — оригинальное ядро обхода DPI (`winws2`).
- [Flowseal/zapret-discord-youtube](https://github.com/Flowseal/zapret-discord-youtube) — готовые стратегии, Lua-скрипты и списки для Discord и YouTube.
