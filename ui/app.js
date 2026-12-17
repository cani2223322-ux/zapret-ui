(() => {
  "use strict";

  const hasTauri = Boolean(window.__TAURI__ && window.__TAURI__.core);

  // Mock-данные для визуального превью в браузере
  const mockState = {
    app_version: "0.3.0",
    is_admin: true,
    zapret_dir: "C:\\Users\\User\\AppData\\Local\\com.zapretui.app\\zapret-v2.0.0",
    using_bundled: true,
    bundled_available: true,
    bundled_version: "2.0.0",
    local_version: "2.0.0",
    minimize_to_tray: true,
    strategies: [
      { file_name: "general.bat", display_name: "Стандартная (general)", engine: "winws2" },
      { file_name: "general (ALT).bat", display_name: "ALT", engine: "winws2" },
      { file_name: "general (ALT14).bat", display_name: "ALT14", engine: "winws2" },
      { file_name: "general (FAKE TLS AUTO).bat", display_name: "FAKE TLS AUTO", engine: "winws2" },
      { file_name: "general (FAKE TLS AUTO ALT4).bat", display_name: "FAKE TLS AUTO ALT4", engine: "winws2" },
      { file_name: "general (SIMPLE FAKE).bat", display_name: "SIMPLE FAKE", engine: "winws2" }
    ],
    selected_strategy: "general (FAKE TLS AUTO).bat",
    process: {
      state: "stopped",
      strategy: null,
      engine: null,
      pid: null,
      error: null
    },
    dir_error: null,
    filters: {
      game_filter: "disabled",
      ipset_filter: "loaded",
      ipset_has_backup: true,
      youtube_ws: "ws-disorder",
      youtube_ws_supported: true,
      discord_fake: "stun",
      game_fake: "quic_initial_www_google_com",
      available_fakes: [
        "quic_initial_www_google_com",
        "quic_initial_4pda_to",
        "stun",
        "stun2",
        "tls_clienthello_www_google_com"
      ]
    },
    lists: {
      general: "# Пользовательские домены\nchatgpt.com\nopenai.com\n",
      exclude: "domain.example.abc\n",
      ipset_exclude: "203.0.113.113/32\n"
    }
  };

  async function invokeCmd(cmd, args = {}) {
    if (hasTauri) {
      return window.__TAURI__.core.invoke(cmd, args);
    }

    if (cmd === "get_initial_state") return structuredClone(mockState);
    if (cmd === "set_minimize_to_tray") {
      mockState.minimize_to_tray = Boolean(args.enabled);
      return mockState.minimize_to_tray;
    }
    if (cmd === "toggle_zapret") {
      await delay(300);
      mockState.process = args.enable
        ? { state: "running", strategy: mockState.selected_strategy, engine: "winws2", pid: 14280, error: null }
        : { state: "stopped", strategy: mockState.selected_strategy, engine: null, pid: null, error: null };
      return structuredClone(mockState.process);
    }
    if (cmd === "set_selected_strategy") {
      mockState.selected_strategy = args.fileName;
      if (mockState.process.state === "running") mockState.process.strategy = args.fileName;
      return structuredClone(mockState.process);
    }
    if (cmd === "pick_zapret_dir") return null;
    if (cmd === "use_bundled_zapret") {
      mockState.using_bundled = true;
      return {
        zapret_dir: mockState.zapret_dir,
        using_bundled: true,
        bundled_version: mockState.bundled_version,
        local_version: mockState.local_version,
        strategies: mockState.strategies,
        selected_strategy: mockState.selected_strategy
      };
    }
    if (cmd === "start_autotest") {
      runMockAutotest();
      return mockState.strategies.length;
    }
    if (cmd === "cancel_autotest") {
      mockAutotestCancelled = true;
      return true;
    }
    if (cmd === "check_services") {
      await delay(320);
      const active = mockState.process.state === "running";
      return {
        discord: active
          ? { status: "online", latency_ms: 48, http_code: 200, error: null }
          : { status: "offline", latency_ms: null, http_code: null, error: "Таймаут соединения" },
        youtube: active
          ? { status: "online", latency_ms: 34, http_code: 204, error: null }
          : { status: "offline", latency_ms: null, http_code: null, error: "Таймаут соединения" }
      };
    }
    if (cmd === "get_filters_state") return structuredClone(mockState.filters);
    if (cmd === "set_game_filter") {
      mockState.filters.game_filter = args.mode;
      return { filters: structuredClone(mockState.filters), process: structuredClone(mockState.process), restarted: mockState.process.state === "running" };
    }
    if (cmd === "set_ipset_filter") {
      mockState.filters.ipset_filter = args.mode;
      return { filters: structuredClone(mockState.filters), process: structuredClone(mockState.process), restarted: mockState.process.state === "running" };
    }
    if (cmd === "set_youtube_ws") {
      mockState.filters.youtube_ws = args.mode;
      return { filters: structuredClone(mockState.filters), process: structuredClone(mockState.process), restarted: mockState.process.state === "running" };
    }
    if (cmd === "set_active_fake") {
      if (args.target === "discord") mockState.filters.discord_fake = args.fakeName;
      if (args.target === "game") mockState.filters.game_fake = args.fakeName;
      return { filters: structuredClone(mockState.filters), process: structuredClone(mockState.process), restarted: mockState.process.state === "running" };
    }
    if (cmd === "get_user_list") {
      const content = mockState.lists[args.kind] || "";
      const names = { general: "list-general-user.txt", exclude: "list-exclude-user.txt", ipset_exclude: "ipset-exclude-user.txt" };
      const count = content.split(/\r?\n/).filter((l) => l.trim() && !l.trim().startsWith("#")).length;
      return { kind: args.kind, file_name: names[args.kind], content, entry_count: count };
    }
    if (cmd === "save_user_list_cmd") {
      mockState.lists[args.kind] = args.content;
      return invokeCmd("get_user_list", { kind: args.kind });
    }
    if (cmd === "add_user_list_entry_cmd") {
      mockState.lists[args.kind] = (mockState.lists[args.kind] || "") + args.entry.trim() + "\n";
      return invokeCmd("get_user_list", { kind: args.kind });
    }
    if (cmd === "run_diagnostics_cmd") {
      await delay(260);
      return {
        items: [
          { id: "admin", title: "Права администратора", status: "ok", detail: "Запущено с правами администратора" },
          { id: "bfe", title: "Служба BFE", status: "ok", detail: "Base Filtering Engine работает" },
          { id: "proxy", title: "Системный прокси", status: "ok", detail: "Отключён" },
          { id: "conflicts", title: "Конфликтный софт", status: "ok", detail: "AdGuard / Killer / Check Point / SmartByte не найдены" },
          { id: "path", title: "Путь к zapret", status: "ok", detail: "Корректный ASCII-путь" }
        ],
        text_report: "=== Диагностика Zapret UI ===\n[OK] Все проверки пройдены\n"
      };
    }
    if (cmd === "check_zapret_update_cmd") {
      await delay(260);
      return { local_version: "2.0.0", latest_version: "2.0.0", update_available: false, release_url: "https://github.com/Flowseal/zapret-discord-youtube", zip_url: null };
    }
    if (cmd === "update_zapret_cmd") {
      await delay(400);
      return { ok: true, message: "Обновлено до zapret v2.0.0 (пользовательские списки сохранены)." };
    }
    if (cmd === "update_ipset_cmd") {
      await delay(300);
      return { ok: true, message: "IPSet обновлён (142 подсети), режим: loaded." };
    }
    if (cmd === "clear_discord_cache_cmd") {
      await delay(250);
      return { ok: true, message: "Кэш очищен: Discord." };
    }
    if (cmd === "check_app_update_cmd") {
      await delay(260);
      return {
        current_version: mockState.app_version,
        latest_version: mockState.app_version,
        update_available: false,
        release_url: "https://github.com/cani2223322-ux/zapret-ui/releases",
        installer_url: null,
        installer_name: null,
        release_notes: null
      };
    }
    if (cmd === "install_app_update_cmd") {
      await delay(300);
      return { ok: true, message: "Установщик обновления запущен." };
    }
    if (cmd === "open_external_url") {
      window.open(args.url, "_blank", "noopener");
      return null;
    }
    return null;
  }

  function delay(ms) {
    return new Promise((resolve) => setTimeout(resolve, ms));
  }

  let mockAutotestCancelled = false;
  async function runMockAutotest() {
    mockAutotestCancelled = false;
    const list = mockState.strategies;
    let passed = 0;
    let best = null;
    const mockLatencies = [null, 168, 94, 126, 118, null];
    for (let i = 0; i < list.length; i++) {
      if (mockAutotestCancelled) break;
      const item = list[i];
      handleAutotestProgress({
        current_index: i + 1,
        total: list.length,
        current_file: item.file_name,
        current_name: item.display_name,
        passed_count: passed,
        best_name: best ? best.display_name : null,
        best_latency_ms: best ? best.ms : null,
        best_tier: best ? 3 : 0
      });
      await delay(260);
      const ms = mockLatencies[i % mockLatencies.length];
      if (ms !== null) {
        passed += 1;
        if (!best || ms < best.ms) best = { ...item, ms };
      }
    }
    if (mockAutotestCancelled) {
      handleAutotestFinished({
        cancelled: true,
        applied: false,
        process: { state: "stopped", strategy: mockState.selected_strategy, engine: null, pid: null, error: null },
        message: "Автоподбор остановлен пользователем"
      });
      return;
    }
    if (best) {
      mockState.selected_strategy = best.file_name;
      mockState.process = { state: "running", strategy: best.file_name, engine: "winws2", pid: 15820, error: null };
      handleAutotestFinished({
        cancelled: false,
        applied: true,
        best_file: best.file_name,
        best_name: best.display_name,
        best_latency_ms: best.ms,
        process: structuredClone(mockState.process),
        message: `Лучшая: ${best.display_name} (${best.ms} мс)`
      });
    }
  }

  const state = {
    appVersion: "0.3.0",
    activeTab: "home",
    isAdmin: true,
    zapretDir: null,
    usingBundled: false,
    bundledAvailable: false,
    bundledVersion: "2.0.0",
    localVersion: "2.0.0",
    minimizeToTray: true,
    strategies: [],
    selectedStrategy: null,
    process: { state: "stopped", strategy: null, engine: null, pid: null, error: null },
    busy: false,
    checkingServices: false,
    dropdownOpen: false,
    filters: null,
    currentListKind: "general",
    lastDiagReport: "",
    confirmClearDiscord: false,
    autotest: {
      active: false,
      cancelling: false,
      currentIndex: 0,
      total: 0,
      currentName: "",
      passedCount: 0,
      bestName: null,
      bestLatencyMs: null,
      lastMessage: null
    }
  };

  const els = {
    titlebar: document.getElementById("titlebar"),
    btnTitleUpdate: document.getElementById("btnTitleUpdate"),
    btnAbout: document.getElementById("btnAbout"),
    aboutModal: document.getElementById("aboutModal"),
    aboutVersion: document.getElementById("aboutVersion"),
    btnCloseAbout: document.getElementById("btnCloseAbout"),
    btnAboutOk: document.getElementById("btnAboutOk"),
    btnAboutCheckUpdate: document.getElementById("btnAboutCheckUpdate"),
    appVersionText: document.getElementById("appVersionText"),
    appUpdateBadge: document.getElementById("appUpdateBadge"),
    btnCheckAppUpdate: document.getElementById("btnCheckAppUpdate"),
    btnInstallAppUpdate: document.getElementById("btnInstallAppUpdate"),
    btnOpenAppRepo: document.getElementById("btnOpenAppRepo"),
    appUpdateStatusMsg: document.getElementById("appUpdateStatusMsg"),
    adminBanner: document.getElementById("adminBanner"),
    engineBadge: document.getElementById("engineBadge"),
    btnMinimize: document.getElementById("btnMinimize"),
    btnClose: document.getElementById("btnClose"),
    powerBtn: document.getElementById("powerBtn"),
    statusTitle: document.getElementById("statusTitle"),
    statusSubtitle: document.getElementById("statusSubtitle"),
    btnRefreshServices: document.getElementById("btnRefreshServices"),
    cardDiscord: document.getElementById("cardDiscord"),
    discordStatusText: document.getElementById("discordStatusText"),
    discordLatency: document.getElementById("discordLatency"),
    cardYoutube: document.getElementById("cardYoutube"),
    youtubeStatusText: document.getElementById("youtubeStatusText"),
    youtubeLatency: document.getElementById("youtubeLatency"),
    strategyCount: document.getElementById("strategyCount"),
    btnAutoTest: document.getElementById("btnAutoTest"),
    btnAutoTestLabel: document.getElementById("btnAutoTestLabel"),
    strategyDropdown: document.getElementById("strategyDropdown"),
    strategyTrigger: document.getElementById("strategyTrigger"),
    strategyLabel: document.getElementById("strategyLabel"),
    strategyMenu: document.getElementById("strategyMenu"),
    autotestBar: document.getElementById("autotestBar"),
    autotestFill: document.getElementById("autotestFill"),
    autotestCurrent: document.getElementById("autotestCurrent"),
    autotestStats: document.getElementById("autotestStats"),
    folderPath: document.getElementById("folderPath"),
    btnUseBundled: document.getElementById("btnUseBundled"),
    btnPickFolder: document.getElementById("btnPickFolder"),
    selectDiscordFake: document.getElementById("selectDiscordFake"),
    selectGameFake: document.getElementById("selectGameFake"),
    toggleMinimizeToTray: document.getElementById("toggleMinimizeToTray"),
    listKindTabs: document.getElementById("listKindTabs"),
    quickAddForm: document.getElementById("quickAddForm"),
    quickAddInput: document.getElementById("quickAddInput"),
    listFileName: document.getElementById("listFileName"),
    listEntryCount: document.getElementById("listEntryCount"),
    listEditor: document.getElementById("listEditor"),
    btnSaveList: document.getElementById("btnSaveList"),
    updateVersionText: document.getElementById("updateVersionText"),
    updateBadge: document.getElementById("updateBadge"),
    btnCheckUpdate: document.getElementById("btnCheckUpdate"),
    btnUpdateZapret: document.getElementById("btnUpdateZapret"),
    btnUpdateIpset: document.getElementById("btnUpdateIpset"),
    updateStatusMsg: document.getElementById("updateStatusMsg"),
    btnRunDiag: document.getElementById("btnRunDiag"),
    btnCopyDiag: document.getElementById("btnCopyDiag"),
    diagList: document.getElementById("diagList"),
    btnClearDiscord: document.getElementById("btnClearDiscord"),
    toast: document.getElementById("toast")
  };

  let toastTimer = null;
  function showToast(msg, isError = false) {
    els.toast.textContent = msg;
    els.toast.classList.toggle("error", isError);
    els.toast.classList.remove("hidden");
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => els.toast.classList.add("hidden"), 2600);
  }

  function getSelectedStrategyObj() {
    return state.strategies.find((s) => s.file_name === state.selectedStrategy) || null;
  }

  function shortenPath(fullPath) {
    if (!fullPath) return "Папка zapret не выбрана";
    const normalized = fullPath.replace(/\//g, "\\");
    const parts = normalized.split("\\").filter(Boolean);
    if (parts.length <= 2) return normalized;
    return `${parts[0]}\\…\\${parts[parts.length - 1]}`;
  }

  function switchTab(tabName) {
    state.activeTab = tabName;
    document.querySelectorAll(".nav-tab").forEach((btn) => {
      const active = btn.dataset.tab === tabName;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-selected", String(active));
    });
    document.querySelectorAll(".tab-panel").forEach((panel) => {
      panel.classList.toggle("active", panel.id === `tab-${tabName}`);
    });
    closeDropdown();
    if (tabName === "filters") loadFilters();
    if (tabName === "lists") loadUserList(state.currentListKind);
  }

  function render() {
    const isTesting = state.autotest.active;
    const procState = isTesting ? "testing" : state.process.state || "stopped";
    document.body.dataset.state = procState;

    els.adminBanner.classList.toggle("hidden", state.isAdmin);
    els.btnClose.title = state.minimizeToTray ? "Свернуть в трей" : "Закрыть";
    els.toggleMinimizeToTray.checked = state.minimizeToTray;
    els.appVersionText.textContent = `cani2223322-ux/zapret-ui • v${state.appVersion}`;
    els.aboutVersion.textContent = `Версия v${state.appVersion} • Windows (Tauri)`;
    els.updateVersionText.textContent = `Flowseal/zapret-discord-youtube • v${state.localVersion}`;

    const currentStrat = getSelectedStrategyObj();
    const engine = state.process.engine || (currentStrat ? currentStrat.engine : null);
    if (engine) {
      els.engineBadge.textContent = engine;
      els.engineBadge.classList.remove("hidden");
    } else {
      els.engineBadge.classList.add("hidden");
    }

    const isRunning = !isTesting && procState === "running";
    const isStarting = !isTesting && procState === "starting";
    els.powerBtn.disabled = isTesting;
    els.powerBtn.setAttribute("aria-pressed", String(isRunning));

    if (isTesting) {
      const idx = state.autotest.currentIndex || 1;
      const total = state.autotest.total || state.strategies.length || 1;
      els.statusTitle.textContent = state.autotest.cancelling ? "Остановка..." : `Подбор ${idx} / ${total}`;
      els.statusSubtitle.textContent = state.autotest.bestName
        ? `Лучшая пока: ${state.autotest.bestName} (${state.autotest.bestLatencyMs} мс)`
        : state.autotest.currentName
          ? `Проверяем: ${state.autotest.currentName}`
          : "Ищем рабочую стратегию...";
    } else if (isStarting) {
      els.statusTitle.textContent = "Запуск...";
      els.statusSubtitle.textContent = currentStrat
        ? `Применяем стратегию «${currentStrat.display_name}»`
        : "Запускаем процесс обхода...";
    } else if (isRunning) {
      els.statusTitle.textContent = "Активно";
      els.statusSubtitle.textContent = state.autotest.lastMessage
        ? state.autotest.lastMessage
        : currentStrat
          ? `Стратегия: ${currentStrat.display_name}`
          : "Обход DPI работает";
    } else if (procState === "error") {
      els.statusTitle.textContent = "Ошибка";
      els.statusSubtitle.textContent = state.process.error || "Не удалось запустить процесс обхода";
    } else {
      els.statusTitle.textContent = "Отключено";
      els.statusSubtitle.textContent = state.autotest.lastMessage
        ? state.autotest.lastMessage
        : state.zapretDir
          ? "Нажмите на кнопку для запуска обхода"
          : "Укажите папку с zapret-discord-youtube ниже";
    }

    els.strategyCount.textContent = String(state.strategies.length);
    els.btnAutoTest.disabled = state.strategies.length === 0 || (state.busy && !isTesting) || state.autotest.cancelling;
    els.btnAutoTest.classList.toggle("running", isTesting);
    els.btnAutoTestLabel.textContent = isTesting ? (state.autotest.cancelling ? "Стоп..." : "Стоп") : "Автоподбор";

    if (isTesting) {
      closeDropdown();
      els.strategyDropdown.classList.add("hidden");
      els.autotestBar.classList.remove("hidden");
      const total = Math.max(state.autotest.total || state.strategies.length, 1);
      const pct = Math.min(100, Math.round((state.autotest.currentIndex / total) * 100));
      els.autotestFill.style.width = `${pct}%`;
      els.autotestCurrent.textContent = state.autotest.currentName || "Подготовка...";
      els.autotestStats.textContent = `рабочих: ${state.autotest.passedCount}`;
    } else {
      els.strategyDropdown.classList.remove("hidden");
      els.autotestBar.classList.add("hidden");
    }

    els.btnPickFolder.disabled = isTesting || state.busy;
    els.btnUseBundled.disabled = isTesting || state.busy;

    if (state.usingBundled) {
      els.folderPath.textContent = `Встроенные (zapret v${state.localVersion})`;
      els.folderPath.title = state.zapretDir || "Встроенный пакет стратегий";
      els.btnUseBundled.classList.add("hidden");
      els.btnPickFolder.textContent = "Своя папка";
    } else {
      els.folderPath.textContent = shortenPath(state.zapretDir);
      els.folderPath.title = state.zapretDir || "";
      els.btnUseBundled.classList.toggle("hidden", !state.bundledAvailable);
      els.btnPickFolder.textContent = state.zapretDir ? "Сменить" : "Выбрать";
    }

    if (state.strategies.length > 0 && currentStrat) {
      els.strategyTrigger.disabled = state.busy || isTesting;
      els.strategyLabel.textContent = currentStrat.display_name;
    } else {
      els.strategyTrigger.disabled = true;
      els.strategyLabel.textContent = "Сначала выберите папку zapret";
      closeDropdown();
    }

    renderStrategyMenu();
  }

  function renderStrategyMenu() {
    els.strategyMenu.innerHTML = "";
    for (const item of state.strategies) {
      const li = document.createElement("li");
      li.setAttribute("role", "presentation");
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "dropdown-option";
      btn.setAttribute("role", "option");
      const isSelected = item.file_name === state.selectedStrategy;
      if (isSelected) btn.classList.add("selected");
      btn.setAttribute("aria-selected", String(isSelected));
      btn.title = item.file_name;

      const nameSpan = document.createElement("span");
      nameSpan.className = "dropdown-option-name";
      nameSpan.textContent = item.display_name;

      const engineSpan = document.createElement("span");
      engineSpan.className = "dropdown-option-engine";
      engineSpan.textContent = item.engine;

      btn.appendChild(nameSpan);
      btn.appendChild(engineSpan);
      btn.addEventListener("click", () => selectStrategy(item.file_name));
      li.appendChild(btn);
      els.strategyMenu.appendChild(li);
    }
  }

  function openDropdown() {
    if (els.strategyTrigger.disabled) return;
    state.dropdownOpen = true;
    els.strategyMenu.classList.remove("hidden");
    els.strategyTrigger.setAttribute("aria-expanded", "true");
  }

  function closeDropdown() {
    state.dropdownOpen = false;
    els.strategyMenu.classList.add("hidden");
    els.strategyTrigger.setAttribute("aria-expanded", "false");
  }

  function setServiceCardState(cardEl, textEl, pingEl, status, label, latencyMs) {
    cardEl.dataset.serviceStatus = status;
    textEl.textContent = label;
    pingEl.textContent = typeof latencyMs === "number" ? `${latencyMs} мс` : "—";
  }

  async function refreshServices() {
    if (state.checkingServices) return;
    state.checkingServices = true;
    els.btnRefreshServices.classList.add("loading");
    els.btnRefreshServices.disabled = true;

    setServiceCardState(els.cardDiscord, els.discordStatusText, els.discordLatency, "checking", "Проверка...", null);
    setServiceCardState(els.cardYoutube, els.youtubeStatusText, els.youtubeLatency, "checking", "Проверка...", null);

    try {
      const res = await invokeCmd("check_services");
      if (res?.discord) {
        setServiceCardState(
          els.cardDiscord,
          els.discordStatusText,
          els.discordLatency,
          res.discord.status,
          res.discord.status === "online" ? "Онлайн" : res.discord.error || "Недоступен",
          res.discord.latency_ms
        );
      }
      if (res?.youtube) {
        setServiceCardState(
          els.cardYoutube,
          els.youtubeStatusText,
          els.youtubeLatency,
          res.youtube.status,
          res.youtube.status === "online" ? "Онлайн" : res.youtube.error || "Недоступен",
          res.youtube.latency_ms
        );
      }
    } catch {
      setServiceCardState(els.cardDiscord, els.discordStatusText, els.discordLatency, "offline", "Ошибка проверки", null);
      setServiceCardState(els.cardYoutube, els.youtubeStatusText, els.youtubeLatency, "offline", "Ошибка проверки", null);
    } finally {
      state.checkingServices = false;
      els.btnRefreshServices.classList.remove("loading");
      els.btnRefreshServices.disabled = false;
    }
  }

  async function togglePower() {
    if (state.busy || state.autotest.active) return;
    state.autotest.lastMessage = null;
    const enable = state.process.state !== "running";
    state.busy = true;
    if (enable) {
      state.process = { ...state.process, state: "starting", error: null };
      render();
    }
    try {
      const nextStatus = await invokeCmd("toggle_zapret", { enable });
      if (nextStatus) state.process = nextStatus;
    } catch (err) {
      state.process = { state: "error", strategy: state.selectedStrategy, engine: null, pid: null, error: String(err) };
    } finally {
      state.busy = false;
      render();
      if (state.process.state === "running" || state.process.state === "stopped") refreshServices();
    }
  }

  async function selectStrategy(fileName) {
    closeDropdown();
    if (state.busy || state.autotest.active || fileName === state.selectedStrategy) return;
    state.autotest.lastMessage = null;
    const wasRunning = state.process.state === "running";
    state.selectedStrategy = fileName;
    state.busy = true;
    if (wasRunning) state.process = { ...state.process, state: "starting", error: null };
    render();
    try {
      const nextStatus = await invokeCmd("set_selected_strategy", { fileName });
      if (nextStatus) state.process = nextStatus;
    } catch (err) {
      state.process = { state: "error", strategy: fileName, engine: null, pid: null, error: String(err) };
    } finally {
      state.busy = false;
      render();
      if (wasRunning && state.process.state === "running") refreshServices();
    }
  }

  async function pickFolder() {
    if (state.busy || state.autotest.active) return;
    closeDropdown();
    try {
      const info = await invokeCmd("pick_zapret_dir");
      if (!info) return;
      applyDirInfo(info);
      showToast("Папка zapret подключена");
    } catch (err) {
      showToast(String(err), true);
    }
  }

  async function switchToBundled() {
    if (state.busy || state.autotest.active) return;
    closeDropdown();
    try {
      const info = await invokeCmd("use_bundled_zapret");
      if (!info) return;
      applyDirInfo(info);
      showToast("Включены встроенные стратегии");
    } catch (err) {
      showToast(String(err), true);
    }
  }

  function applyDirInfo(info) {
    state.zapretDir = info.zapret_dir;
    state.usingBundled = Boolean(info.using_bundled);
    state.localVersion = info.local_version || state.bundledVersion;
    state.strategies = info.strategies || [];
    state.selectedStrategy = info.selected_strategy || null;
    state.process = { state: "stopped", strategy: state.selectedStrategy, engine: null, pid: null, error: null };
    render();
  }

  function handleAutotestProgress(payload) {
    if (!payload) return;
    state.autotest.active = true;
    state.autotest.currentIndex = payload.current_index || 0;
    state.autotest.total = payload.total || state.strategies.length;
    state.autotest.currentName = payload.current_name || "";
    state.autotest.passedCount = payload.passed_count || 0;
    state.autotest.bestName = payload.best_name || null;
    state.autotest.bestLatencyMs = payload.best_latency_ms ?? null;
    render();
  }

  function handleAutotestFinished(payload) {
    state.autotest.active = false;
    state.autotest.cancelling = false;
    if (payload) {
      if (payload.best_file && payload.applied) state.selectedStrategy = payload.best_file;
      if (payload.process) state.process = payload.process;
      state.autotest.lastMessage = payload.message || null;
    }
    render();
    refreshServices();
    setTimeout(() => checkAppUpdate(true), 2000);
  }

  async function toggleAutoTest() {
    if (state.autotest.active) {
      if (state.autotest.cancelling) return;
      state.autotest.cancelling = true;
      render();
      try {
        await invokeCmd("cancel_autotest");
      } catch {
        state.autotest.cancelling = false;
        render();
      }
      return;
    }
    if (state.busy || state.strategies.length === 0) return;
    closeDropdown();
    state.autotest.lastMessage = null;
    try {
      const total = await invokeCmd("start_autotest");
      state.autotest.active = true;
      state.autotest.cancelling = false;
      state.autotest.currentIndex = 1;
      state.autotest.total = total || state.strategies.length;
      state.autotest.currentName = state.strategies[0]?.display_name || "";
      state.autotest.passedCount = 0;
      state.autotest.bestName = null;
      state.autotest.bestLatencyMs = null;
      render();
    } catch (err) {
      state.process = { ...state.process, state: "error", error: String(err) };
      render();
    }
  }

  // === ФИЛЬТРЫ ===
  async function loadFilters() {
    try {
      state.filters = await invokeCmd("get_filters_state");
      renderFilters();
    } catch (err) {
      showToast(String(err), true);
    }
  }

  function renderFilters() {
    const f = state.filters;
    if (!f) return;

    const markGroup = (group, activeVal, disabled = false) => {
      document.querySelectorAll(`[data-filter-group="${group}"] .seg-btn`).forEach((btn) => {
        btn.classList.toggle("active", btn.dataset.value === activeVal);
        btn.disabled = disabled;
      });
    };

    markGroup("game", f.game_filter);
    markGroup("ipset", f.ipset_filter);
    markGroup("ytws", f.youtube_ws, !f.youtube_ws_supported);

    const fillSelect = (selectEl, selectedVal) => {
      selectEl.innerHTML = "";
      if (!f.available_fakes || f.available_fakes.length === 0) {
        const opt = document.createElement("option");
        opt.textContent = "Не найдено .bin";
        selectEl.appendChild(opt);
        selectEl.disabled = true;
        return;
      }
      selectEl.disabled = false;
      for (const name of f.available_fakes) {
        const opt = document.createElement("option");
        opt.value = name;
        opt.textContent = name;
        if (name === selectedVal) opt.selected = true;
        selectEl.appendChild(opt);
      }
    };

    fillSelect(els.selectDiscordFake, f.discord_fake);
    fillSelect(els.selectGameFake, f.game_fake);
  }

  async function applyFilterChange(cmd, payload, label) {
    try {
      const res = await invokeCmd(cmd, payload);
      if (res?.filters) {
        state.filters = res.filters;
        renderFilters();
      }
      if (res?.process) {
        state.process = res.process;
        render();
      }
      showToast(res?.restarted ? `${label} (обход перезапущен)` : `${label}`);
    } catch (err) {
      showToast(String(err), true);
    }
  }

  // === СПИСКИ ===
  async function loadUserList(kind) {
    state.currentListKind = kind;
    els.listKindTabs.querySelectorAll(".seg-btn").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.kind === kind);
    });
    els.quickAddInput.placeholder =
      kind === "ipset_exclude"
        ? "Добавить IP/подсеть, напр. 1.1.1.1/32"
        : "Добавить домен, напр. chatgpt.com";
    try {
      const data = await invokeCmd("get_user_list", { kind });
      if (data) renderUserList(data);
    } catch (err) {
      showToast(String(err), true);
    }
  }

  function renderUserList(data) {
    els.listFileName.textContent = data.file_name;
    els.listEntryCount.textContent = `${data.entry_count} записей`;
    els.listEditor.value = data.content;
  }

  // === СЕРВИС / ДИАГНОСТИКА / ОБНОВЛЕНИЯ ===
  async function runDiagnostics() {
    els.btnRunDiag.disabled = true;
    els.btnRunDiag.textContent = "Проверка...";
    try {
      const rep = await invokeCmd("run_diagnostics_cmd");
      if (rep) {
        state.lastDiagReport = rep.text_report || "";
        els.btnCopyDiag.classList.toggle("hidden", !state.lastDiagReport);
        els.diagList.innerHTML = "";
        for (const item of rep.items || []) {
          const row = document.createElement("div");
          row.className = "diag-item";
          const dot = document.createElement("span");
          dot.className = `diag-dot ${item.status}`;
          const textWrap = document.createElement("div");
          const title = document.createElement("div");
          title.className = "diag-title";
          title.textContent = item.title;
          const detail = document.createElement("div");
          detail.className = "diag-detail";
          detail.textContent = item.detail;
          textWrap.appendChild(title);
          textWrap.appendChild(detail);
          row.appendChild(dot);
          row.appendChild(textWrap);
          els.diagList.appendChild(row);
        }
      }
    } catch (err) {
      showToast(String(err), true);
    } finally {
      els.btnRunDiag.disabled = false;
      els.btnRunDiag.textContent = "Проверить";
    }
  }

  function setUpdateStatus(msg) {
    els.updateStatusMsg.textContent = msg;
    els.updateStatusMsg.classList.remove("hidden");
  }

  function setAppUpdateStatus(msg) {
    els.appUpdateStatusMsg.textContent = msg;
    els.appUpdateStatusMsg.classList.remove("hidden");
  }

  function openAboutModal() {
    els.aboutModal.classList.remove("hidden");
  }

  function closeAboutModal() {
    els.aboutModal.classList.add("hidden");
  }

  async function openExternalUrl(url) {
    try {
      await invokeCmd("open_external_url", { url });
    } catch (err) {
      showToast(String(err), true);
    }
  }

  async function checkAppUpdate(silent = false) {
    els.btnCheckAppUpdate.disabled = true;
    if (!silent) {
      setAppUpdateStatus("Проверяем обновления Zapret UI на GitHub...");
    }
    try {
      const res = await invokeCmd("check_app_update_cmd");
      if (!res) return;
      if (res.update_available) {
        els.appUpdateBadge.textContent = `v${res.latest_version}`;
        els.appUpdateBadge.classList.remove("hidden");
        els.btnTitleUpdate.textContent = `v${res.latest_version}`;
        els.btnTitleUpdate.classList.remove("hidden");
        els.btnInstallAppUpdate.textContent = `Установить v${res.latest_version}`;
        els.btnInstallAppUpdate.classList.remove("hidden");
        const notes = res.release_notes ? ` — ${res.release_notes.split(/\r?\n/)[0]}` : "";
        setAppUpdateStatus(`Доступна новая версия v${res.latest_version}${notes}`);
        if (!silent) showToast(`Найдено обновление v${res.latest_version}`);
      } else {
        els.appUpdateBadge.classList.add("hidden");
        els.btnTitleUpdate.classList.add("hidden");
        els.btnInstallAppUpdate.classList.add("hidden");
        if (!silent) {
          setAppUpdateStatus(`Установлена последняя версия Zapret UI v${res.current_version}`);
        }
      }
    } catch (err) {
      if (!silent) setAppUpdateStatus(String(err));
    } finally {
      els.btnCheckAppUpdate.disabled = false;
    }
  }

  // === ОБРАБОТЧИКИ СОБЫТИЙ ===
  document.querySelectorAll(".nav-tab").forEach((btn) => {
    btn.addEventListener("click", () => switchTab(btn.dataset.tab));
  });

  els.titlebar.addEventListener("mousedown", (e) => {
    if (e.button !== 0 || e.target.closest("button")) return;
    e.preventDefault();
    if (hasTauri && window.__TAURI__.window) {
      window.__TAURI__.window.getCurrentWindow().startDragging();
    }
  });

  els.btnMinimize.addEventListener("click", () => {
    if (hasTauri && window.__TAURI__.window) {
      window.__TAURI__.window.getCurrentWindow().minimize();
    }
  });

  els.btnClose.addEventListener("click", () => {
    if (hasTauri && window.__TAURI__.window) {
      window.__TAURI__.window.getCurrentWindow().close();
    }
  });

  els.powerBtn.addEventListener("click", togglePower);
  els.btnRefreshServices.addEventListener("click", refreshServices);
  els.btnAutoTest.addEventListener("click", toggleAutoTest);
  els.btnPickFolder.addEventListener("click", pickFolder);
  els.btnUseBundled.addEventListener("click", switchToBundled);

  els.strategyTrigger.addEventListener("click", () => {
    if (state.dropdownOpen) closeDropdown();
    else openDropdown();
  });

  document.addEventListener("click", (e) => {
    if (state.dropdownOpen && !els.strategyDropdown.contains(e.target)) closeDropdown();
  });

  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      if (!els.aboutModal.classList.contains("hidden")) closeAboutModal();
      else if (state.dropdownOpen) closeDropdown();
    }
  });

  // Модальное окно «О разработчике» и внешние ссылки
  els.btnAbout.addEventListener("click", openAboutModal);
  els.btnCloseAbout.addEventListener("click", closeAboutModal);
  els.btnAboutOk.addEventListener("click", closeAboutModal);
  els.aboutModal.addEventListener("click", (e) => {
    if (e.target === els.aboutModal) closeAboutModal();
  });

  els.btnTitleUpdate.addEventListener("click", () => switchTab("tools"));
  els.btnAboutCheckUpdate.addEventListener("click", () => {
    closeAboutModal();
    switchTab("tools");
    checkAppUpdate(false);
  });

  document.querySelectorAll("[data-external-url]").forEach((btn) => {
    btn.addEventListener("click", () => openExternalUrl(btn.dataset.externalUrl));
  });

  els.btnOpenAppRepo.addEventListener("click", () =>
    openExternalUrl("https://github.com/cani2223322-ux/zapret-ui")
  );
  els.btnCheckAppUpdate.addEventListener("click", () => checkAppUpdate(false));
  els.btnInstallAppUpdate.addEventListener("click", async () => {
    els.btnInstallAppUpdate.disabled = true;
    els.btnCheckAppUpdate.disabled = true;
    setAppUpdateStatus("Скачиваем установщик и проверяем подпись Ed25519...");
    try {
      const res = await invokeCmd("install_app_update_cmd");
      if (res) setAppUpdateStatus(res.message);
      showToast("Подпись проверена, запуск установщика...");
    } catch (err) {
      setAppUpdateStatus(String(err));
      showToast(String(err), true);
      els.btnInstallAppUpdate.disabled = false;
      els.btnCheckAppUpdate.disabled = false;
    }
  });

  // Фильтры
  document.querySelectorAll('[data-filter-group="game"] .seg-btn').forEach((btn) => {
    btn.addEventListener("click", () => applyFilterChange("set_game_filter", { mode: btn.dataset.value }, `Game Filter: ${btn.textContent}`));
  });
  document.querySelectorAll('[data-filter-group="ipset"] .seg-btn').forEach((btn) => {
    btn.addEventListener("click", () => applyFilterChange("set_ipset_filter", { mode: btn.dataset.value }, `IPSet Filter: ${btn.textContent}`));
  });
  document.querySelectorAll('[data-filter-group="ytws"] .seg-btn').forEach((btn) => {
    btn.addEventListener("click", () => applyFilterChange("set_youtube_ws", { mode: btn.dataset.value }, `YouTube WS: ${btn.textContent}`));
  });

  els.selectDiscordFake.addEventListener("change", (e) => {
    applyFilterChange("set_active_fake", { target: "discord", fakeName: e.target.value }, "Фейк Discord UDP обновлён");
  });
  els.selectGameFake.addEventListener("change", (e) => {
    applyFilterChange("set_active_fake", { target: "game", fakeName: e.target.value }, "Фейк GameFilter UDP обновлён");
  });

  els.toggleMinimizeToTray.addEventListener("change", async (e) => {
    try {
      state.minimizeToTray = await invokeCmd("set_minimize_to_tray", { enabled: e.target.checked });
      render();
      showToast(state.minimizeToTray ? "Закрытие сворачивает в трей" : "Закрытие завершает приложение");
    } catch (err) {
      showToast(String(err), true);
    }
  });

  // Списки
  els.listKindTabs.querySelectorAll(".seg-btn").forEach((btn) => {
    btn.addEventListener("click", () => loadUserList(btn.dataset.kind));
  });

  els.quickAddForm.addEventListener("submit", async (e) => {
    e.preventDefault();
    const val = els.quickAddInput.value.trim();
    if (!val) return;
    try {
      const saved = await invokeCmd("add_user_list_entry_cmd", { kind: state.currentListKind, entry: val });
      if (saved) renderUserList(saved);
      els.quickAddInput.value = "";
      showToast(`Добавлено: ${val}`);
    } catch (err) {
      showToast(String(err), true);
    }
  });

  els.btnSaveList.addEventListener("click", async () => {
    try {
      const saved = await invokeCmd("save_user_list_cmd", {
        kind: state.currentListKind,
        content: els.listEditor.value
      });
      if (saved) renderUserList(saved);
      showToast("Список сохранён");
    } catch (err) {
      showToast(String(err), true);
    }
  });

  // Сервис: обновления и диагностика
  els.btnCheckUpdate.addEventListener("click", async () => {
    els.btnCheckUpdate.disabled = true;
    setUpdateStatus("Проверяем релизы на GitHub...");
    try {
      const res = await invokeCmd("check_zapret_update_cmd");
      if (res) {
        els.updateBadge.classList.toggle("hidden", !res.update_available);
        setUpdateStatus(
          res.update_available
            ? `Доступна новая версия v${res.latest_version} (у вас v${res.local_version})`
            : `Установлена актуальная версия v${res.local_version}`
        );
      }
    } catch (err) {
      setUpdateStatus(String(err));
    } finally {
      els.btnCheckUpdate.disabled = false;
    }
  });

  els.btnUpdateZapret.addEventListener("click", async () => {
    els.btnUpdateZapret.disabled = true;
    setUpdateStatus("Скачиваем и распаковываем свежий релиз...");
    try {
      const res = await invokeCmd("update_zapret_cmd");
      if (res) setUpdateStatus(res.message);
      const refreshed = await invokeCmd("get_initial_state");
      if (refreshed) {
        state.strategies = refreshed.strategies || [];
        state.selectedStrategy = refreshed.selected_strategy || null;
        state.localVersion = refreshed.local_version || state.localVersion;
        els.updateBadge.classList.add("hidden");
        render();
      }
      showToast("Пакет zapret обновлён");
    } catch (err) {
      setUpdateStatus(String(err));
      showToast(String(err), true);
    } finally {
      els.btnUpdateZapret.disabled = false;
    }
  });

  els.btnUpdateIpset.addEventListener("click", async () => {
    els.btnUpdateIpset.disabled = true;
    setUpdateStatus("Загружаем свежий ipset-all.txt...");
    try {
      const res = await invokeCmd("update_ipset_cmd");
      if (res) setUpdateStatus(res.message);
      showToast("Список IPSet обновлён");
    } catch (err) {
      setUpdateStatus(String(err));
      showToast(String(err), true);
    } finally {
      els.btnUpdateIpset.disabled = false;
    }
  });

  els.btnRunDiag.addEventListener("click", runDiagnostics);

  els.btnCopyDiag.addEventListener("click", async () => {
    if (!state.lastDiagReport) return;
    try {
      await navigator.clipboard.writeText(state.lastDiagReport);
      showToast("Отчёт скопирован в буфер обмена");
    } catch {
      showToast("Не удалось скопировать отчёт", true);
    }
  });

  let clearConfirmTimer = null;
  els.btnClearDiscord.addEventListener("click", async () => {
    if (!state.confirmClearDiscord) {
      state.confirmClearDiscord = true;
      els.btnClearDiscord.textContent = "Точно очистить?";
      clearTimeout(clearConfirmTimer);
      clearConfirmTimer = setTimeout(() => {
        state.confirmClearDiscord = false;
        els.btnClearDiscord.textContent = "Очистить";
      }, 3500);
      return;
    }

    clearTimeout(clearConfirmTimer);
    state.confirmClearDiscord = false;
    els.btnClearDiscord.disabled = true;
    els.btnClearDiscord.textContent = "Очистка...";
    try {
      const res = await invokeCmd("clear_discord_cache_cmd");
      showToast(res?.message || "Кэш Discord очищен");
    } catch (err) {
      showToast(String(err), true);
    } finally {
      els.btnClearDiscord.disabled = false;
      els.btnClearDiscord.textContent = "Очистить";
    }
  });

  async function init() {
    try {
      const initial = await invokeCmd("get_initial_state");
      if (initial) {
        state.appVersion = initial.app_version || state.appVersion;
        state.isAdmin = Boolean(initial.is_admin);
        state.zapretDir = initial.zapret_dir || null;
        state.usingBundled = Boolean(initial.using_bundled);
        state.bundledAvailable = Boolean(initial.bundled_available);
        state.bundledVersion = initial.bundled_version || "2.0.0";
        state.localVersion = initial.local_version || state.bundledVersion;
        state.minimizeToTray = initial.minimize_to_tray !== false;
        state.strategies = initial.strategies || [];
        state.selectedStrategy = initial.selected_strategy || null;
        if (initial.process) state.process = initial.process;
      }
    } catch (err) {
      state.process = { state: "error", strategy: null, engine: null, pid: null, error: String(err) };
    }

    if (hasTauri && window.__TAURI__.event) {
      window.__TAURI__.event.listen("zapret-state-changed", (event) => {
        if (state.autotest.active) return;
        if (event?.payload) {
          state.process = event.payload;
          render();
          refreshServices();
        }
      });
      window.__TAURI__.event.listen("strategy-changed-from-tray", (event) => {
        if (event?.payload) {
          state.selectedStrategy = event.payload;
          render();
        }
      });
      window.__TAURI__.event.listen("autotest-progress", (event) => handleAutotestProgress(event?.payload));
      window.__TAURI__.event.listen("autotest-finished", (event) => handleAutotestFinished(event?.payload));
    }

    render();
    refreshServices();
    setTimeout(() => checkAppUpdate(true), 2000);
  }

  init();
})();
