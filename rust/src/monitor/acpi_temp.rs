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
    use super::celsius_from_tenths_kelvin;
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    const REFRESH_INTERVAL: Duration = Duration::from_secs(30);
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
            let worker = thread::spawn(move || loop {
                let value = query_once();
                if let Ok(mut current) = latest_worker.lock() {
                    *current = value;
                }

                let (flag, condvar) = &*stop_worker;
                let Ok(stopping) = flag.lock() else {
                    break;
                };
                let (stopping, _) = condvar
                    .wait_timeout_while(stopping, REFRESH_INTERVAL, |stopping| !*stopping)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if *stopping {
                    break;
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
    use super::celsius_from_tenths_kelvin;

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
}
