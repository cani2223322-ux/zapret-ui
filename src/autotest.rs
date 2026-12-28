use crate::config::{save_config, AppConfig, StrategyAutotestScore};
use crate::probe::probe_for_autotest;
use crate::process::{start_process, ProcessExitCallback, ProcessManager, ProcessStatus};
use crate::strategy::{parse_strategy_bat, StrategyItem};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutotestMode {
    Full,
    FastTop5,
}

#[derive(Debug, Clone, Serialize)]
pub struct CandidateScore {
    pub file_name: String,
    pub display_name: String,
    pub tier: u8,
    pub avg_latency_ms: u64,
    pub discord_ok: bool,
    pub youtube_ok: bool,
    pub custom_sites_ok: usize,
    pub custom_sites_total: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct AutotestProgress {
    pub current_index: usize,
    pub total: usize,
    pub current_file: String,
    pub current_name: String,
    pub passed_count: usize,
    pub best_name: Option<String>,
    pub best_latency_ms: Option<u64>,
    pub best_tier: u8,
}

#[derive(Debug, Clone, Serialize)]
pub struct AutotestFinished {
    pub cancelled: bool,
    pub applied: bool,
    pub tested_count: usize,
    pub passed_count: usize,
    pub total: usize,
    pub best_file: Option<String>,
    pub best_name: Option<String>,
    pub best_latency_ms: Option<u64>,
    pub best_tier: u8,
    pub process: ProcessStatus,
    pub message: String,
    pub results: BTreeMap<String, StrategyAutotestScore>,
}

pub struct AutotestController {
    pub running: Arc<AtomicBool>,
    pub cancel: Arc<AtomicBool>,
}

impl Default for AutotestController {
    fn default() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}

pub fn is_better_candidate(new: &CandidateScore, current: Option<&CandidateScore>) -> bool {
    if new.tier == 0 {
        return false;
    }
    match current {
        None => true,
        Some(prev) => {
            if new.tier != prev.tier {
                new.tier > prev.tier
            } else if new.custom_sites_total > 0 && new.custom_sites_ok != prev.custom_sites_ok {
                new.custom_sites_ok > prev.custom_sites_ok
            } else {
                new.avg_latency_ms < prev.avg_latency_ms
            }
        }
    }
}

/// Подбирает до `limit` лучших кандидатов для быстрого автоподбора:
/// сначала лучшие по прошлой истории (`tier DESC`, `latency_ms ASC`),
/// затем текущую выбранную, затем добирает из общего списка.
pub fn select_fast_top_strategies(
    all: &[StrategyItem],
    saved_results: &BTreeMap<String, StrategyAutotestScore>,
    current: Option<&str>,
    limit: usize,
) -> Vec<StrategyItem> {
    if limit == 0 || all.is_empty() {
        return Vec::new();
    }
    let mut picked: Vec<StrategyItem> = Vec::with_capacity(limit.min(all.len()));
    let mut ranked: Vec<(&String, &StrategyAutotestScore)> = saved_results.iter().collect();
    ranked.sort_by(|(a_name, a), (b_name, b)| {
        b.tier
            .cmp(&a.tier)
            .then_with(|| a.latency_ms.cmp(&b.latency_ms))
            .then_with(|| a_name.cmp(b_name))
    });

    for (name, _) in ranked {
        if picked.len() >= limit {
            break;
        }
        if let Some(item) = all.iter().find(|s| &s.file_name == name) {
            if !picked.iter().any(|p| p.file_name == item.file_name) {
                picked.push(item.clone());
            }
        }
    }

    if let Some(cur) = current {
        if picked.len() < limit {
            if let Some(item) = all.iter().find(|s| s.file_name == cur) {
                if !picked.iter().any(|p| p.file_name == item.file_name) {
                    picked.push(item.clone());
                }
            }
        }
    }

    for item in all {
        if picked.len() >= limit {
            break;
        }
        if !picked.iter().any(|p| p.file_name == item.file_name) {
            picked.push(item.clone());
        }
    }

    picked
}

pub(crate) fn merge_autotest_results(
    existing: &mut BTreeMap<String, StrategyAutotestScore>,
    tested_files: &[String],
    fresh: &BTreeMap<String, StrategyAutotestScore>,
) -> bool {
    let mut changed = false;
    for name in tested_files {
        if !fresh.contains_key(name) && existing.remove(name).is_some() {
            changed = true;
        }
    }
    for (k, v) in fresh {
        if existing.get(k) != Some(v) {
            existing.insert(k.clone(), v.clone());
            changed = true;
        }
    }
    changed
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_autotest(
    rt: tokio::runtime::Handle,
    zapret_dir: PathBuf,
    strategies: Vec<StrategyItem>,
    extra_domains: Vec<String>,
    merge_results: bool,
    config_path: PathBuf,
    config: Arc<Mutex<AppConfig>>,
    process: Arc<Mutex<ProcessManager>>,
    running_flag: Arc<AtomicBool>,
    cancel_flag: Arc<AtomicBool>,
    on_progress: Arc<dyn Fn(AutotestProgress) + Send + Sync + 'static>,
    on_finished: Arc<dyn Fn(AutotestFinished) + Send + Sync + 'static>,
    on_winner_exit: Option<ProcessExitCallback>,
    op_guard: tokio::sync::OwnedMutexGuard<()>,
) {
    rt.spawn(async move {
        let _op_guard = op_guard;
        let total = strategies.len();
        let mut best: Option<CandidateScore> = None;
        let mut results: BTreeMap<String, StrategyAutotestScore> = BTreeMap::new();
        let mut tested_files: Vec<String> = Vec::new();
        let mut passed_count = 0usize;
        let mut tested_count = 0usize;
        let mut cancelled = false;

        for (idx, item) in strategies.iter().enumerate() {
            if cancel_flag.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }

            tested_count = idx + 1;
            let progress = AutotestProgress {
                current_index: tested_count,
                total,
                current_file: item.file_name.clone(),
                current_name: item.display_name.clone(),
                passed_count,
                best_name: best.as_ref().map(|b| b.display_name.clone()),
                best_latency_ms: best.as_ref().map(|b| b.avg_latency_ms),
                best_tier: best.as_ref().map(|b| b.tier).unwrap_or(0),
            };
            on_progress(progress);

            let parsed = match parse_strategy_bat(&zapret_dir, &item.file_name) {
                Ok(p) => p,
                Err(_) => continue,
            };

            let proc_arc = Arc::clone(&process);
            let file_clone = item.file_name.clone();
            // Во время тестового прогона не шлём on_exit в UI, чтобы не мигать ошибками.
            let start_res = tokio::task::spawn_blocking(move || {
                start_process(&proc_arc, None, file_clone, parsed)
            })
            .await;

            let started_ok = match start_res {
                Ok(st) => st.state == "running",
                Err(_) => false,
            };

            if !started_ok {
                continue;
            }

            if cancel_flag.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }

            // Short warm-up for WinDivert filter activation before probing endpoints.
            tokio::time::sleep(Duration::from_millis(450)).await;

            if cancel_flag.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }

            let probe = probe_for_autotest(&extra_domains).await;
            tested_files.push(item.file_name.clone());
            let tier = probe.tier();

            if tier > 0 {
                let avg_ms = probe.avg_latency_ms().unwrap_or(9999);
                results.insert(
                    item.file_name.clone(),
                    StrategyAutotestScore {
                        tier,
                        latency_ms: avg_ms,
                    },
                );
                if tier >= 2 {
                    passed_count += 1;
                }
                let candidate = CandidateScore {
                    file_name: item.file_name.clone(),
                    display_name: item.display_name.clone(),
                    tier,
                    avg_latency_ms: avg_ms,
                    discord_ok: probe.discord.status == "online",
                    youtube_ok: probe.youtube.status == "online",
                    custom_sites_ok: probe.custom_sites_ok,
                    custom_sites_total: probe.custom_sites_total,
                };
                if is_better_candidate(&candidate, best.as_ref()) {
                    best = Some(candidate);
                }
            }
        }

        // Сохраняем результаты всех рабочих стратегий в config.json,
        // чтобы они отображались в списке стратегий и в меню трея.
        let saved_results = if merge_results {
            if !tested_files.is_empty() && (!cancelled || !results.is_empty()) {
                let mut cfg = config.lock().unwrap();
                if merge_autotest_results(&mut cfg.last_autotest_results, &tested_files, &results) {
                    let _ = save_config(&config_path, &cfg);
                }
                cfg.last_autotest_results.clone()
            } else {
                config.lock().unwrap().last_autotest_results.clone()
            }
        } else if !results.is_empty() {
            let mut cfg = config.lock().unwrap();
            cfg.last_autotest_results = results.clone();
            let _ = save_config(&config_path, &cfg);
            cfg.last_autotest_results.clone()
        } else {
            config.lock().unwrap().last_autotest_results.clone()
        };

        // Apply best candidate if found and not cancelled; otherwise stop cleanly.
        let (applied, final_status, message) = if cancelled {
            let proc_arc = Arc::clone(&process);
            let st = tokio::task::spawn_blocking(move || proc_arc.lock().unwrap().stop())
                .await
                .unwrap_or_default();
            (
                false,
                st,
                "Автоподбор остановлен пользователем".to_string(),
            )
        } else if let Some(ref winner) = best {
            {
                let mut cfg = config.lock().unwrap();
                cfg.last_strategy = Some(winner.file_name.clone());
                let _ = save_config(&config_path, &cfg);
            }

            let parsed_winner = parse_strategy_bat(&zapret_dir, &winner.file_name);
            match parsed_winner {
                Ok(parsed) => {
                    let proc_arc = Arc::clone(&process);
                    let winner_file = winner.file_name.clone();
                    let exit_cb = on_winner_exit.clone();
                    let st = tokio::task::spawn_blocking(move || {
                        start_process(&proc_arc, exit_cb, winner_file, parsed)
                    })
                    .await
                    .unwrap_or_default();

                    let sites_suffix = if winner.custom_sites_total > 0 {
                        format!(", сайты {}/{}", winner.custom_sites_ok, winner.custom_sites_total)
                    } else {
                        String::new()
                    };
                    let msg = if winner.tier >= 2 {
                        format!(
                            "Лучшая: {} ({} мс{})",
                            winner.display_name, winner.avg_latency_ms, sites_suffix
                        )
                    } else {
                        format!(
                            "Частично: {} ({} мс{})",
                            winner.display_name, winner.avg_latency_ms, sites_suffix
                        )
                    };
                    (st.state == "running", st, msg)
                }
                Err(e) => {
                    let proc_arc = Arc::clone(&process);
                    let st = tokio::task::spawn_blocking(move || proc_arc.lock().unwrap().stop())
                        .await
                        .unwrap_or_default();
                    (false, st, e)
                }
            }
        } else {
            let proc_arc = Arc::clone(&process);
            let st = tokio::task::spawn_blocking(move || proc_arc.lock().unwrap().stop())
                .await
                .unwrap_or_default();
            (
                false,
                st,
                "Не удалось найти рабочую стратегию. Проверьте сеть или DNS.".to_string(),
            )
        };

        running_flag.store(false, Ordering::SeqCst);
        cancel_flag.store(false, Ordering::SeqCst);

        let finished = AutotestFinished {
            cancelled,
            applied,
            tested_count,
            passed_count,
            total,
            best_file: best.as_ref().map(|b| b.file_name.clone()),
            best_name: best.as_ref().map(|b| b.display_name.clone()),
            best_latency_ms: best.as_ref().map(|b| b.avg_latency_ms),
            best_tier: best.as_ref().map(|b| b.tier).unwrap_or(0),
            process: final_status,
            message,
            results: saved_results,
        };
        on_finished(finished);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(name: &str, tier: u8, ms: u64) -> CandidateScore {
        CandidateScore {
            file_name: format!("general ({name}).bat"),
            display_name: name.to_string(),
            tier,
            avg_latency_ms: ms,
            discord_ok: tier >= 2,
            youtube_ok: tier >= 2,
            custom_sites_ok: 0,
            custom_sites_total: 0,
        }
    }

    #[test]
    fn picks_higher_tier_then_lower_latency() {
        let zero = cand("FAIL", 0, 10);
        assert!(!is_better_candidate(&zero, None));

        let partial = cand("PARTIAL", 1, 50);
        assert!(is_better_candidate(&partial, None));

        let both_slow = cand("ALT", 2, 220);
        assert!(is_better_candidate(&both_slow, Some(&partial)));

        let both_fast = cand("ALT4", 2, 110);
        assert!(is_better_candidate(&both_fast, Some(&both_slow)));
        assert!(!is_better_candidate(&both_slow, Some(&both_fast)));

        let full_with_media = cand("FAKE TLS", 3, 180);
        assert!(is_better_candidate(&full_with_media, Some(&both_fast)));

        let mut custom_more = cand("CUSTOM2", 3, 250);
        custom_more.custom_sites_ok = 2;
        custom_more.custom_sites_total = 2;
        let mut custom_less = cand("CUSTOM1", 3, 90);
        custom_less.custom_sites_ok = 1;
        custom_less.custom_sites_total = 2;
        assert!(is_better_candidate(&custom_more, Some(&custom_less)));
    }

    #[test]
    fn select_fast_top_strategies_prioritizes_saved_and_current() {
        let strat = |name: &str| StrategyItem {
            file_name: name.to_string(),
            display_name: name.to_string(),
            engine: "winws2".to_string(),
        };
        let all = vec![
            strat("a.bat"),
            strat("b.bat"),
            strat("c.bat"),
            strat("d.bat"),
            strat("e.bat"),
            strat("f.bat"),
        ];
        let mut saved = BTreeMap::new();
        saved.insert(
            "d.bat".to_string(),
            StrategyAutotestScore {
                tier: 3,
                latency_ms: 80,
            },
        );
        saved.insert(
            "b.bat".to_string(),
            StrategyAutotestScore {
                tier: 2,
                latency_ms: 50,
            },
        );
        saved.insert(
            "missing.bat".to_string(),
            StrategyAutotestScore {
                tier: 3,
                latency_ms: 10,
            },
        );

        let top = select_fast_top_strategies(&all, &saved, Some("f.bat"), 5);
        let names: Vec<&str> = top.iter().map(|s| s.file_name.as_str()).collect();
        assert_eq!(names, vec!["d.bat", "b.bat", "f.bat", "a.bat", "c.bat"]);
    }

    #[test]
    fn merge_autotest_results_evicts_failed_tested_and_keeps_untested() {
        let mut existing = BTreeMap::new();
        existing.insert(
            "failed_now.bat".to_string(),
            StrategyAutotestScore {
                tier: 3,
                latency_ms: 40,
            },
        );
        existing.insert(
            "updated.bat".to_string(),
            StrategyAutotestScore {
                tier: 2,
                latency_ms: 120,
            },
        );
        existing.insert(
            "untested.bat".to_string(),
            StrategyAutotestScore {
                tier: 3,
                latency_ms: 90,
            },
        );

        let tested = vec!["failed_now.bat".to_string(), "updated.bat".to_string()];
        let mut fresh = BTreeMap::new();
        fresh.insert(
            "updated.bat".to_string(),
            StrategyAutotestScore {
                tier: 3,
                latency_ms: 65,
            },
        );

        let changed = merge_autotest_results(&mut existing, &tested, &fresh);
        assert!(changed);
        assert!(!existing.contains_key("failed_now.bat"));
        assert_eq!(
            existing.get("updated.bat"),
            Some(&StrategyAutotestScore {
                tier: 3,
                latency_ms: 65,
            })
        );
        assert_eq!(
            existing.get("untested.bat"),
            Some(&StrategyAutotestScore {
                tier: 3,
                latency_ms: 90,
            })
        );
    }
}
