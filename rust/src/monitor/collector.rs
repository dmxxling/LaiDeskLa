//! Sampling loop: one long-lived thread owns every PDH query, the NVML handle and the
//! CPU/network baselines, publishes a [`Snapshot`] and tells the top bar to repaint.
//!
//! Nothing here touches a window other than `PostMessageW`, so a slow `PdhCollectQueryData`,
//! `DeviceIoControl` or NVML call can never stall the UI thread. `stop()` signals the
//! thread through a condvar (no waiting for a full interval) and joins it, which drops the
//! PDH query and calls `nvmlShutdown` before the process exits.

use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::monitor::cpu_temp::Probe as CpuTempProbe;
use crate::monitor::aggregate;
use crate::monitor::disk_temp;
use crate::monitor::dxgi;
use crate::monitor::model::{DiskIo, DiskTemp, Gpu, GpuAdapterInfo, GpuDetail, Snapshot};
use crate::monitor::net::{self, Counters, SessionTraffic};
use crate::monitor::nvml::{DeviceReading, Nvml};
use crate::monitor::pdh::{self, Counter, Query};
use crate::monitor::sysinfo::{self, CpuTimes};
use crate::monitor::{publish, WM_MONITOR_UPDATE};

/// Hard disk temperature is re-probed at this interval: opening a physical drive every
/// second would burn handles and can wake a spun-down disk.
const TEMP_REFRESH: Duration = Duration::from_secs(30);
/// Bounds for the configured interval; the UI thread never runs faster than this.
const MIN_INTERVAL_MS: u64 = 250;
const MAX_INTERVAL_MS: u64 = 10_000;

struct Collector {
    prev_cpu: Option<CpuTimes>,
    prev_net: Option<(Instant, Counters)>,
    query: Option<Query>,
    disk_read: Option<Counter>,
    disk_write: Option<Counter>,
    disk_time: Option<Counter>,
    disk_idle: Option<Counter>,
    gpu: Option<Counter>,
    nvml: Option<Nvml>,
    /// Physical GPU adapters enumerated once at start via DXGI (v2.9.4).
    adapters: Vec<GpuAdapterInfo>,
    /// Session upload/download byte totals for the detailed-traffic popup.
    session: SessionTraffic,
    /// Temperatures attached to volumes, refreshed every [`TEMP_REFRESH`].
    volume_temps: Vec<DiskTemp>,
    /// Friendly volume names (physical disk model / volume label), cached per
    /// mount point and re-read with the 30 s temperature refresh (v2.9.6).
    volume_names: BTreeMap<String, String>,
    cpu_temp: Option<CpuTempProbe>,
    disk_temps_at: Instant,
    notes: Vec<String>,
    gpu_source: &'static str,
}

impl Collector {
    fn new<F>(log: F) -> Collector
    where
        F: Fn(&str) + Send + Clone + 'static,
    {
        let mut notes: Vec<String> = Vec::new();
        let query = match Query::open() {
            Ok(query) => Some(query),
            Err(error) => {
                notes.push(format!(
                    "PDH unavailable ({error}): disk I/O and GPU load will be missing"
                ));
                None
            }
        };
        let add = |path: &str, notes: &mut Vec<String>| -> Option<Counter> {
            let query = query.as_ref()?;
            match query.add(path) {
                Ok(counter) => Some(counter),
                Err(error) => {
                    notes.push(format!("{error}: that metric will be missing"));
                    None
                }
            }
        };
        let disk_read = add(pdh::PATH_DISK_READ, &mut notes);
        let disk_write = add(pdh::PATH_DISK_WRITE, &mut notes);
        let disk_time = add(pdh::PATH_DISK_TIME, &mut notes);
        let disk_idle = add(pdh::PATH_DISK_IDLE, &mut notes);
        let gpu = add(pdh::PATH_GPU_ENGINE, &mut notes);
        let adapters = dxgi::enumerate();
        if adapters.is_empty() {
            notes.push("DXGI adapter enumeration returned no physical GPU".to_owned());
        } else {
            let names: Vec<String> = adapters
                .iter()
                .map(|adapter| {
                    format!("GPU {}: {} ({})", adapter.index + 1, adapter.name, adapter.luid)
                })
                .collect();
            notes.push(format!("DXGI GPU adapters: {}", names.join("; ")));
        }

        let nvml = match Nvml::load() {
            Ok(nvml) => Some(nvml),
            Err(reason) => {
                notes.push(reason);
                None
            }
        };
        let gpu_source = match (&gpu, &nvml) {
            (Some(_), Some(_)) => "pdh+nvml",
            (Some(_), None) => "pdh",
            (None, Some(_)) => "nvml",
            (None, None) => "none",
        };
        if nvml.is_some() {
            notes.push("nvml loaded: NVIDIA GPU temperature available".to_owned());
        }

        let (volume_temps, temp_notes) = disk_temp::probe();
        notes.extend(temp_notes);
        let cpu_temp = Some(CpuTempProbe::start(log));
        notes.push(
            "CPU temperature prefers CPU Package (AIDA64/HWiNFO shared memory or LibreHardwareMonitor/OpenHardwareMonitor WMI); ACPI thermal zone is diagnostic only"
                .to_owned(),
        );

        Collector {
            prev_cpu: None,
            prev_net: None,
            query,
            disk_read,
            disk_write,
            disk_time,
            disk_idle,
            gpu,
            nvml,
            adapters,
            session: SessionTraffic::default(),
            volume_temps,
            volume_names: BTreeMap::new(),
            cpu_temp,
            disk_temps_at: Instant::now(),
            notes,
            gpu_source,
        }
    }

    /// Store the baselines the first real frame needs (CPU deltas, network deltas and
    /// one PDH collect so rate counters produce a value).
    fn prime(&mut self) {
        self.prev_cpu = sysinfo::cpu_times();
        self.prev_net = net::read_counters().ok().map(|c| (Instant::now(), c));
        if let Some(query) = &self.query {
            let _ = query.collect();
        }
    }

    fn sample(&mut self) -> Snapshot {
        let mut snapshot = Snapshot {
            notes: self.notes.clone(),
            cpu_temp_c: self.cpu_temp.as_ref().and_then(CpuTempProbe::latest),
            ..Default::default()
        };

        let current_cpu = sysinfo::cpu_times();
        if let (Some(prev), Some(current)) = (self.prev_cpu, current_cpu) {
            snapshot.cpu_percent = sysinfo::cpu_percent(prev, current);
        }
        if current_cpu.is_some() {
            self.prev_cpu = current_cpu;
        }

        match net::read_counters() {
            Ok(current) => {
                if let Some((at, prev)) = &self.prev_net {
                    let mut net = current.rates(prev, at.elapsed().as_secs_f64());
                    self.session.accumulate(&mut net);
                    snapshot.net = Some(net);
                }
                self.prev_net = Some((Instant::now(), current));
            }
            Err(error) => snapshot.notes.push(error),
        }

        snapshot.mem = sysinfo::memory();
        snapshot.disks = sysinfo::volumes();

        if self.disk_temps_at.elapsed() >= TEMP_REFRESH {
            // A refresh finding nothing new is not worth a second note: the probe at
            // startup already explained why temperatures are missing.
            let (temps, _) = disk_temp::probe();
            self.volume_temps = temps;
            // Re-read friendly names too, so a swapped USB drive is picked up.
            self.volume_names.clear();
            self.disk_temps_at = Instant::now();
        }
        disk_temp::attach_to_volumes(&mut snapshot.disks, &self.volume_temps);
        for disk in snapshot.disks.iter_mut() {
            let mount = disk.mount.clone();
            let name = self
                .volume_names
                .entry(mount.clone())
                .or_insert_with(|| disk_temp::volume_name(&mount));
            disk.name = name.clone();
        }
        // v2.9.6: the single top-bar DISK field follows `diskDrive` (auto =
        // system drive / first volume); a missing drive falls back to auto.
        crate::monitor::model::apply_disk_preference(
            &mut snapshot.disks,
            &crate::monitor::disk_drive_preference(),
        );
        snapshot.disk_temps = self.volume_temps.clone();

        let mut gpu_readings = aggregate::GpuReadings::default();
        if let Some(query) = &self.query {
            match query.collect() {
                Ok(()) => {
                    snapshot.io = DiskIo {
                        read_bps: self.disk_read.as_ref().and_then(pdh::read_double),
                        write_bps: self.disk_write.as_ref().and_then(pdh::read_double),
                        disk_time_percent: self.disk_time.as_ref().and_then(pdh::read_double),
                        busy_percent: self
                            .disk_idle
                            .as_ref()
                            .and_then(pdh::read_double)
                            .map(|idle| (100.0 - idle).clamp(0.0, 100.0)),
                    };
                    if let Some(counter) = &self.gpu {
                        match pdh::read_array(counter) {
                            Ok(instances) => {
                                gpu_readings = aggregate::summarize_gpu(&instances);
                            }
                            Err(error) => snapshot.notes.push(error),
                        }
                    }
                }
                Err(error) => snapshot.notes.push(error),
            }
        }

        // v2.9.4 multi-GPU: fold all GPU engines per adapter LUID and show the
        // one card chosen by `gpuAdapter` (auto = discrete/busiest preferred).
        let preference = crate::monitor::gpu_adapter_preference();
        let choice = aggregate::select_gpu(&preference, &self.adapters, &gpu_readings);
        snapshot.gpu.util_percent = choice.util_percent;
        snapshot.gpu.engine_instances = choice.instances;
        snapshot.gpu_adapters = self.adapters.clone();

        let devices: Vec<DeviceReading> = self
            .nvml
            .as_ref()
            .map(Nvml::read)
            .unwrap_or_default();
        if self.nvml.is_some() {
            let selected = choice
                .adapter_index
                .and_then(|index| self.adapters.get(index));
            // Temperature must follow the selected card: only an NVIDIA adapter
            // (matched by name, else by NVIDIA ordinal) reads an NVML sensor;
            // an Intel/AMD selection leaves the temperature blank instead of
            // showing the discrete NVIDIA card's reading.
            let reading = match selected {
                Some(adapter) if adapter.is_nvidia => {
                    nvml_device_for(adapter, &self.adapters, &devices)
                }
                Some(_) => None,
                None => devices.first(),
            };
            if let Some(device) = reading {
                snapshot.gpu.temp_c = device.temp_c;
                if snapshot.gpu.util_percent.is_none()
                    && selected.map_or(true, |adapter| adapter.is_nvidia)
                {
                    snapshot.gpu.util_percent = device.util_percent.map(f64::from);
                }
            }
        }
        // v2.9.4 GPU details popup: every enumerated physical adapter's own
        // live reading. Utilisation is that adapter's busiest engine from the
        // per-LUID fold (falling back to NVML for an NVIDIA card when PDH has
        // no reading); temperature is read from NVML only for NVIDIA adapters,
        // so Intel/AMD cards stay `--` instead of borrowing another sensor's
        // value. `is_selected` marks the card the top-bar GPU field follows.
        snapshot.gpu_details = self
            .adapters
            .iter()
            .enumerate()
            .map(|(position, adapter)| {
                let device = if adapter.is_nvidia {
                    nvml_device_for(adapter, &self.adapters, &devices)
                } else {
                    None
                };
                let mut util_percent = gpu_readings
                    .by_luid
                    .get(&adapter.luid)
                    .and_then(|entry| entry.util_percent);
                if util_percent.is_none() {
                    util_percent = device.and_then(|device| device.util_percent.map(f64::from));
                }
                GpuDetail {
                    index: adapter.index,
                    name: adapter.name.clone(),
                    util_percent,
                    temp_c: device.and_then(|device| device.temp_c),
                    is_selected: choice.adapter_index == Some(position)
                        || (choice.adapter_index.is_none()
                            && choice.luid.as_deref() == Some(adapter.luid.as_str())),
                }
            })
            .collect();
        snapshot.gpu = Gpu {
            source: self.gpu_source,
            ..snapshot.gpu
        };

        snapshot
    }
}

/// Pick the NVML device that belongs to `adapter`: match by device name first
/// (DXGI and NVML usually report the same `NVIDIA GeForce …` string), else by
/// the adapter's ordinal among NVIDIA adapters in DXGI order.
fn nvml_device_for<'a>(
    adapter: &GpuAdapterInfo,
    adapters: &[GpuAdapterInfo],
    devices: &'a [DeviceReading],
) -> Option<&'a DeviceReading> {
    let target = adapter.name.to_lowercase();
    if let Some(device) = devices.iter().find(|device| {
        let name = device.name.to_lowercase();
        !name.is_empty() && (target.contains(&name) || name.contains(&target))
    }) {
        return Some(device);
    }
    let ordinal = adapters
        .iter()
        .filter(|candidate| candidate.is_nvidia)
        .position(|candidate| candidate.index == adapter.index)?;
    devices.get(ordinal)
}

/// Handle to the sampling thread. Dropping it stops and joins the thread.
pub struct MonitorThread {
    stop: Arc<(Mutex<bool>, Condvar)>,
    handle: Option<JoinHandle<()>>,
    interval_ms: u64,
}

impl MonitorThread {
    pub fn interval_ms(&self) -> u64 {
        self.interval_ms
    }

    /// Ask the thread to finish and wait for it, so PDH/NVML are released before exit.
    pub fn stop(&mut self) {
        {
            let (flag, condvar) = &*self.stop;
            if let Ok(mut stopping) = flag.lock() {
                *stopping = true;
                condvar.notify_all();
            }
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for MonitorThread {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Start sampling every `interval_ms` (clamped to 250…10000 ms). `owner` is the top-bar
/// window that receives [`WM_MONITOR_UPDATE`]; `log` receives the degradation notes that
/// are fixed once at startup.
pub fn spawn<F>(owner: usize, interval_ms: u64, log: F) -> MonitorThread
where
    F: Fn(&str) + Send + Clone + 'static,
{
    let interval_ms = interval_ms.clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
    let stop = Arc::new((Mutex::new(false), Condvar::new()));
    let stop_signal = Arc::clone(&stop);
    let handle = std::thread::spawn(move || {
        let mut collector = Collector::new(log.clone());
        for note in &collector.notes {
            log(&format!("monitor: {note}"));
        }
        collector.prime();
        let interval = Duration::from_millis(interval_ms);
        loop {
            // Sleep the interval, but wake immediately on stop.
            let (flag, condvar) = &*stop_signal;
            if let Ok(stopping) = flag.lock() {
                let (stopping, _) = condvar
                    .wait_timeout_while(stopping, interval, |stopping| !*stopping)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if *stopping {
                    break;
                }
            } else {
                break;
            }
            let snapshot = collector.sample();
            publish(snapshot);
            let hwnd = owner as *mut core::ffi::c_void;
            unsafe {
                PostMessageW(hwnd, WM_MONITOR_UPDATE, 0, 0);
            }
        }
    });
    MonitorThread {
        stop,
        handle: Some(handle),
        interval_ms,
    }
}
