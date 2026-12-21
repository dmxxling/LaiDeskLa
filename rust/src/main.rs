#![cfg_attr(windows, windows_subsystem = "windows")]

use laideskla::{config::ConfigDocument, selftest};
#[cfg(any(windows, test))]
mod bounded_cache;
pub(crate) use laideskla::VERSION_LABEL;

#[cfg(windows)]
mod autostart;
#[cfg(windows)]
mod theme;
#[cfg(windows)]
mod win32_host;
#[cfg(windows)]
mod win32_icon_repair;
#[cfg(windows)]
mod win32_menu;
#[cfg(windows)]
mod win32_shell;
#[cfg(windows)]
mod win32_shortcut_review;
#[cfg(windows)]
mod win32_system;
#[cfg(windows)]
mod windows_ui;

fn main() {
    // Startup timing origin: every phase logged by windows_ui::run reports
    // milliseconds elapsed since this first line, so the log covers argument
    // parsing, single-instance check, config load and the whole UI startup.
    #[cfg(windows)]
    let startup_origin = std::time::Instant::now();
    #[cfg(windows)]
    windows_ui::log_startup_ts("process-start", startup_origin, "");
    std::panic::set_hook(Box::new(|info| {
        let base = std::env::var_os("TEMP")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let _ = std::fs::write(
            base.join("LaiDeskLa-rust-panic.txt"),
            format!("panic: {info}"),
        );
    }));

    #[cfg(windows)]
    {
        let arguments = std::env::args_os().collect::<Vec<_>>();
        if let Some(index) = arguments
            .iter()
            .position(|argument| argument == "--watchdog-guard")
        {
            let parent_pid = arguments
                .get(index + 1)
                .and_then(|argument| argument.to_string_lossy().parse::<u32>().ok())
                .unwrap_or(0);
            win32_system::run_watchdog_guardian(parent_pid);
            return;
        }
    }

    if std::env::args().any(|argument| argument.eq_ignore_ascii_case("--selftest")) {
        match selftest() {
            Ok(()) => {
                #[cfg(not(windows))]
                println!("LaiDeskLa Rust selftest: PASS (25/25)");
                #[cfg(windows)]
                write_selftest_log("PASS (25/25)");
            }
            Err(error) => {
                #[cfg(not(windows))]
                eprintln!("LaiDeskLa Rust selftest: FAIL: {error}");
                #[cfg(windows)]
                write_selftest_log(&format!("FAIL: {error}"));
                std::process::exit(1);
            }
        }
        return;
    }

    if std::env::args().any(|argument| argument.eq_ignore_ascii_case("--first-run-probe")) {
        // Headless first-run check: bootstrap against LAIDESKLA_CONFIG_DIR /
        // LAIDESKLA_ROOT (or the real defaults) and report what exists.
        let mut config = ConfigDocument::load_default();
        let root = config.partition_root_or_default();
        match config.ensure_first_run(&root) {
            Ok(created) => {
                let report = format!(
                    "PASS root={} created={} fences={}",
                    root.display(),
                    created.len(),
                    config.fences().len()
                );
                #[cfg(not(windows))]
                println!("LaiDeskLa first-run probe: {report}");
                #[cfg(windows)]
                write_probe_log("LaiDeskLa-first-run-probe.txt", &report);
            }
            Err(error) => {
                #[cfg(not(windows))]
                eprintln!("LaiDeskLa first-run probe: FAIL: {error}");
                #[cfg(windows)]
                write_probe_log("LaiDeskLa-first-run-probe.txt", &format!("FAIL: {error}"));
                std::process::exit(1);
            }
        }
        return;
    }

    #[cfg(windows)]
    {
        let arguments = std::env::args_os().collect::<Vec<_>>();
        for (option, log_name) in [
            ("--icon-probe", "LaiDeskLa-rust-icon-probe.txt"),
            ("--shellmenu-probe", "LaiDeskLa-rust-shellmenu-probe.txt"),
        ] {
            let Some(index) = arguments.iter().position(|argument| argument == option) else {
                continue;
            };
            let Some(path) = arguments.get(index + 1).map(std::path::PathBuf::from) else {
                write_probe_log(log_name, &format!("Missing path after {option}"));
                std::process::exit(2);
            };
            let result = if option == "--icon-probe" {
                win32_shortcut_review::run_icon_probe(&path)
            } else {
                windows_ui::run_shellmenu_probe(&path)
                    .map(|action| format!("Shell menu closed: {action:?}"))
            };
            write_probe_log(
                log_name,
                &match result {
                    Ok(report) => format!("PASS: {report}"),
                    Err(error) => format!("FAIL: {error}"),
                },
            );
            return;
        }
    }

    #[cfg(windows)]
    {
        let instance = match win32_system::acquire_single_instance() {
            Ok(Some(handle)) => handle,
            Ok(None) => {
                if let Err(error) = win32_system::wake_existing_instance() {
                    write_selftest_log(&format!("existing instance wake failed: {error}"));
                }
                return;
            }
            Err(error) => {
                write_selftest_log(&format!("single-instance error: {error}"));
                std::process::exit(1);
            }
        };
        let config_load_started = std::time::Instant::now();
        let config = ConfigDocument::load_default();
        let config_load_ms = config_load_started.elapsed().as_secs_f64() * 1000.0;
        let watchdog_managed = std::env::args_os().any(|argument| argument == "--watchdog-managed");
        if config.watchdog_enabled() && !watchdog_managed {
            if let Err(error) = win32_system::spawn_watchdog_guardian(std::process::id()) {
                write_selftest_log(&format!("watchdog guardian startup failed: {error}"));
            }
        }
        let result = windows_ui::run(config, startup_origin, config_load_ms);
        win32_system::release_single_instance(instance);
        if let Err(error) = result {
            write_selftest_log(&format!("startup error: {error}"));
            std::process::exit(1);
        }
    }
    #[cfg(not(windows))]
    let config = ConfigDocument::load_default();
    #[cfg(not(windows))]
    {
        let workspace = config.workspace_path_or_default();
        println!("LaiDeskLa 来桌面啦 {VERSION_LABEL}");
        println!("Windows desktop preview: build and run on Windows");
        println!("workspace config: {}", workspace.display());
    }
}

#[cfg(windows)]
fn write_selftest_log(message: &str) {
    write_probe_log("LaiDeskLa-rust-selftest.txt", message);
}

#[cfg(windows)]
fn write_probe_log(file_name: &str, message: &str) {
    let base = std::env::var_os("TEMP")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("TMP").map(std::path::PathBuf::from))
        .unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::write(base.join(file_name), message);
}
