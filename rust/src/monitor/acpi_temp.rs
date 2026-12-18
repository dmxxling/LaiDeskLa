//! Optional CPU-area temperature from the firmware's ACPI thermal zones via WMI.
//!
//! Windows does not expose a universal CPU package/core temperature API. This module
//! queries `root\\WMI:MSAcpi_ThermalZoneTemperature` through the built-in PowerShell CIM
//! client, without installing a driver or adding a Rust dependency. ACPI zones are
//! firmware-defined and may not correspond to a CPU core/package sensor; unsupported or
//! invalid readings are represented as `None` and rendered as `--` by the bar.
//!
//! The query is isolated from the UI and monitor sampler, runs at most every 30 seconds,
//! and is killed after three seconds. Dropping the probe signals the worker and joins it.
//!
//! The PowerShell child is started with `CREATE_NO_WINDOW` (`0x0800_0000`). Without
//! it, this GUI process spawning a console-subsystem child made Windows flash a black
//! console window every 30 seconds (reported 2026-12-18 as "一直跳终端"). Consecutive
//! failures back off exponentially (30 s → 10 min) so a machine without ACPI thermal
//! zones does not keep launching PowerShell forever.

use std::time::Duration;

/// Normal refresh cadence while readings succeed.
const REFRESH_INTERVAL: Duration = Duration::from_secs(30);
/// Longest wait after repeated failures (10 minutes).
const MAX_RETRY_INTERVAL: Duration = Duration::from_secs(600);

/// Wait before the next ACPI probe: 30 s after a successful read, doubling after
/// each consecutive failure up to 10 minutes.
pub fn retry_delay(consecutive_failures: u32) -> Duration {
    if consecutive_failures == 0 {
        return REFRESH_INTERVAL;
    }
    let exponent = (consecutive_failures - 1).min(5);
    REFRESH_INTERVAL
        .saturating_mul(1u32 << exponent)
        .min(MAX_RETRY_INTERVAL)
}

/// Convert WMI `CurrentTemperature` (tenths of Kelvin) to rounded Celsius.
///
/// Values outside a broad plausible thermal-zone range are treated as unavailable rather
/// than painting a firmware sentinel or a corrupted reading.
pub fn celsius_from_tenths_kelvin(raw: i64) -> Option<i32> {
    let celsius = raw as f64 / 10.0 - 273.15;
    (celsius.is_finite() && (-50.0..=150.0).contains(&celsius)).then(|| celsius.round() as i32)
}

#[cfg(windows)]
mod windows {
    use super::{celsius_from_tenths_kelvin, retry_delay};
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    /// Windows `CREATE_NO_WINDOW`: the child gets a console without a window, so a
    /// GUI process launching it never flashes a black console box.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const QUERY_TIMEOUT: Duration = Duration::from_secs(3);
    const POLL_INTERVAL: Duration = Duration::from_millis(20);

    const POWERSHELL_QUERY: &str = "$v = @(Get-CimInstance -Namespace 'root\\WMI' -ClassName 'MSAcpi_ThermalZoneTemperature' -ErrorAction Stop | ForEach-Object { [int64]$_.CurrentTemperature }); if ($v.Count -gt 0) { [Console]::Out.Write([string](($v | Measure-Object -Maximum).Maximum)) }";

    fn query_once() -> Option<i32> {
        let mut child = Command::new("powershell.exe")
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                POWERSHELL_QUERY,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;

        let started = Instant::now();
        let status = loop {
            if started.elapsed() >= QUERY_TIMEOUT {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => thread::sleep(POLL_INTERVAL),
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        };
        if !status.success() {
            return None;
        }

        let mut output = String::new();
        child.stdout.take()?.read_to_string(&mut output).ok()?;
        let raw = output.trim().parse::<i64>().ok()?;
        celsius_from_tenths_kelvin(raw)
    }

    /// Background, low-frequency ACPI/WMI temperature sampler.
    pub struct Probe {
        latest: Arc<Mutex<Option<i32>>>,
        stop: Arc<(Mutex<bool>, Condvar)>,
        worker: Option<JoinHandle<()>>,
    }

    impl Probe {
        pub fn start() -> Self {
            let latest = Arc::new(Mutex::new(None));
            let latest_worker = Arc::clone(&latest);
            let stop = Arc::new((Mutex::new(false), Condvar::new()));
            let stop_worker = Arc::clone(&stop);
            let worker = thread::spawn(move || {
                let mut consecutive_failures = 0u32;
                loop {
                    let value = query_once();
                    if value.is_some() {
                        consecutive_failures = 0;
                    } else {
                        consecutive_failures = consecutive_failures.saturating_add(1);
                    }
                    if let Ok(mut current) = latest_worker.lock() {
                        *current = value;
                    }

                    let (flag, condvar) = &*stop_worker;
                    let Ok(stopping) = flag.lock() else {
                        break;
                    };
                    let (stopping, _) = condvar
                        .wait_timeout_while(
                            stopping,
                            retry_delay(consecutive_failures),
                            |stopping| !*stopping,
                        )
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    if *stopping {
                        break;
                    }
                }
            });
            Self {
                latest,
                stop,
                worker: Some(worker),
            }
        }

        pub fn latest(&self) -> Option<i32> {
            self.latest.lock().ok().and_then(|value| *value)
        }

        pub fn stop(&mut self) {
            let (flag, condvar) = &*self.stop;
            if let Ok(mut stopping) = flag.lock() {
                *stopping = true;
                condvar.notify_all();
            }
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }

    impl Drop for Probe {
        fn drop(&mut self) {
            self.stop();
        }
    }
}

#[cfg(windows)]
pub use windows::Probe;

#[cfg(test)]
mod tests {
    use super::{celsius_from_tenths_kelvin, retry_delay};
    use std::time::Duration;

    #[test]
    fn acpi_tenths_kelvin_converts_to_rounded_celsius() {
        assert_eq!(celsius_from_tenths_kelvin(3_000), Some(27));
        assert_eq!(celsius_from_tenths_kelvin(3_100), Some(37));
        assert_eq!(celsius_from_tenths_kelvin(2_732), Some(0));
    }

    #[test]
    fn invalid_or_implausible_acpi_values_are_unavailable() {
        assert_eq!(celsius_from_tenths_kelvin(0), None);
        assert_eq!(celsius_from_tenths_kelvin(2_000), None);
        assert_eq!(celsius_from_tenths_kelvin(5_000), None);
    }

    #[test]
    fn failed_probes_back_off_and_stay_capped() {
        assert_eq!(retry_delay(0), Duration::from_secs(30));
        assert_eq!(retry_delay(1), Duration::from_secs(30));
        assert_eq!(retry_delay(2), Duration::from_secs(60));
        assert_eq!(retry_delay(3), Duration::from_secs(120));
        assert_eq!(retry_delay(4), Duration::from_secs(240));
        assert_eq!(retry_delay(5), Duration::from_secs(480));
        assert_eq!(retry_delay(6), Duration::from_secs(600));
        assert_eq!(retry_delay(50), Duration::from_secs(600));
    }
}
