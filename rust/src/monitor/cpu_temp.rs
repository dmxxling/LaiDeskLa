//! v2.10.27: CPU Package temperature from real DTS / digital sensor sources.
//!
//! v2.10.26 and earlier reported `MSAcpi_ThermalZoneTemperature` (firmware ACPI
//! thermal zone). On real hardware that value runs about 13 °C above the CPU
//! package sensor (ACPI 80 °C vs AIDA64 CPU Package 67 °C), so this module
//! replaces the ACPI reading with a **CPU Package-first** chain:
//!
//! 1. **AIDA64 shared memory** `AIDA64_SensorValues` (pseudo-XML `<temp>` list)
//!    and the AIDA64 registry mirror `HKCU\Software\FinalWire\AIDA64\SensorValues`.
//! 2. **HWiNFO shared memory** `Global\HWiNFO_SENS_SM2` (v1/v2 packaged
//!    header, temp readings only).
//! 3. **LibreHardwareMonitor / OpenHardwareMonitor WMI** (`root\LibreHardwareMonitor`
//!    / `root\OpenHardwareMonitor`, class `Sensor`, `SensorType='Temperature'`)
//!    through one persistent, windowless PowerShell CIM helper.
//!
//! Every source is read-only and needs no driver installation, no elevation and
//! no Explorer injection. Label matching is strict and ranked:
//! `CPU Package` > `Core (Tctl/Tdie)` / `Tctl/Tdie` > `Tdie` > `CPU Die`;
//! anything mentioning ACPI / Thermal Zone is explicitly rejected.
//!
//! When no real package source is available the probe returns `None` (the bar
//! shows `--`) and logs `cpu-temp: src=none reason=... probes=... acpi_diag_c=...`
//! — the firmware thermal zone is kept **only** as a diagnostic field and never
//! shown as the CPU temperature. Reading DTS registers directly would need a
//! kernel driver (PawnIO / LibreHardwareMonitorLib driver); this build does not
//! install drivers.
//!
//! Pure parsers are compiled and unit-tested on every host; the Windows probe
//! is behind `#[cfg(windows)]`.

/// Label ranking for a candidate sensor name. `None` = not a CPU Package source.
pub fn package_label_rank(label: &str) -> Option<i32> {
    let raw = label.trim();
    if raw.is_empty() {
        return None;
    }
    let lower = raw.to_lowercase();
    // Firmware thermal zones are never CPU Package (v2.10.27 root cause).
    if lower.contains("acpi")
        || lower.contains("thermal zone")
        || lower.contains("thermalzone")
        || lower.starts_with("thm")
        || lower.starts_with("tz0")
    {
        return None;
    }
    let compact: String = lower.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact == "cpu package" {
        return Some(100);
    }
    if compact.contains("cpu package") {
        return Some(95);
    }
    if compact.contains("tctl/tdie") || compact.contains("tctl / tdie") {
        return Some(90);
    }
    if compact == "tdie" || compact.contains("(tdie)") || compact.contains("tdie") {
        return Some(88);
    }
    if compact == "tctl" || compact.contains("(tctl)") {
        return Some(86);
    }
    if compact == "cpu die" || compact.contains("cpu die") {
        return Some(85);
    }
    None
}

/// Rounded Celsius for a candidate reading, rejecting non-finite / implausible
/// values (sentinels such as 0 or 255 and out-of-range garbage).
pub fn plausible_package_c(value: f64) -> Option<i32> {
    if value.is_finite() && (1.0..=130.0).contains(&value) {
        Some(value.round() as i32)
    } else {
        None
    }
}

/// One accepted CPU Package candidate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageReading {
    pub value_c: i32,
    pub label: String,
    pub rank: i32,
}

impl PackageReading {
    fn better_than(&self, other: Option<&PackageReading>) -> bool {
        match other {
            None => true,
            Some(current) => self.rank > current.rank,
        }
    }
}

fn consider(best: &mut Option<PackageReading>, label: &str, raw_value: f64) {
    let Some(rank) = package_label_rank(label) else {
        return;
    };
    let Some(value_c) = plausible_package_c(raw_value) else {
        return;
    };
    let reading = PackageReading {
        value_c,
        label: label.trim().to_owned(),
        rank,
    };
    if reading.better_than(best.as_ref()) {
        *best = Some(reading);
    }
}

/// Extracts the text of the first `<tag>...</tag>` inside `block` (AIDA64's
/// pseudo-XML shared memory has no root element and plain ASCII text).
fn xml_tag(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = block.find(&open)? + open.len();
    let end = block[start..].find(&close)? + start;
    Some(block[start..end].trim().to_owned())
}

/// Parses the AIDA64 `AIDA64_SensorValues` shared-memory string:
/// a flat list of `<temp><id>..</id><label>..</label><value>..</value></temp>`
/// blocks (also other tags are ignored). Returns the best ranked CPU Package
/// candidate; `None` when no matching/plausible sensor exists.
pub fn parse_aida64_sensors(text: &str) -> Option<PackageReading> {
    let mut best: Option<PackageReading> = None;
    let mut rest = text;
    while let Some(start) = rest.find("<temp>") {
        let after = &rest[start + "<temp>".len()..];
        let end = after.find("</temp>").unwrap_or(after.len());
        let block = &after[..end];
        if let (Some(label), Some(value)) = (xml_tag(block, "label"), xml_tag(block, "value")) {
            if let Ok(parsed) = value.trim().parse::<f64>() {
                consider(&mut best, &label, parsed);
            }
        }
        rest = &after[end..];
    }
    best
}

/// Parses AIDA64 registry mirror pairs (`Label.<id>` / `Value.<id>` value
/// names with string data). Returns the best ranked CPU Package candidate.
pub fn parse_aida64_registry_pairs(pairs: &[(String, String)]) -> Option<PackageReading> {
    let label_for = |id: &str| -> Option<&str> {
        let key = format!("Label.{id}");
        pairs
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(&key))
            .map(|(_, value)| value.as_str())
    };
    let mut best: Option<PackageReading> = None;
    for (name, value) in pairs {
        let Some(id) = name.strip_prefix("Value.") else {
            continue;
        };
        let Some(label) = label_for(id) else {
            continue;
        };
        if let Ok(parsed) = value.trim().parse::<f64>() {
            consider(&mut best, label, parsed);
        }
    }
    best
}

fn read_le_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_le_f64(bytes: &[u8], offset: usize) -> Option<f64> {
    let slice = bytes.get(offset..offset + 8)?;
    let mut raw = [0u8; 8];
    raw.copy_from_slice(slice);
    Some(f64::from_le_bytes(raw))
}

fn fixed_c_string(bytes: &[u8], offset: usize, len: usize) -> Option<String> {
    let slice = bytes.get(offset..offset + len)?;
    let end = slice.iter().position(|byte| *byte == 0).unwrap_or(len);
    if end == 0 {
        return None;
    }
    let text = String::from_utf8_lossy(&slice[..end]).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// Parses the HWiNFO shared memory v2 structure (`Global\HWiNFO_SENS_SM2`).
/// Header (44 bytes): "HWiS", version, revision, poll time, sensor section
/// offset/size/count, reading section offset/size/count. Reading elements with
/// `tReading == 1` (TEMP) carry `Value: f64` at +0x11C; v2 adds UTF-8 label at
/// +0x13C. Element strides always come from the header fields.
pub fn parse_hwinfo_sm2(bytes: &[u8]) -> Option<PackageReading> {
    if bytes.len() < 44 || &bytes[0..4] != b"HWiS" {
        return None;
    }
    let version = read_le_u32(bytes, 4)?;
    let sensor_size = read_le_u32(bytes, 24)? as usize;
    let sensor_count = read_le_u32(bytes, 28)? as usize;
    let reading_offset = read_le_u32(bytes, 32)? as usize;
    let reading_size = read_le_u32(bytes, 36)? as usize;
    let reading_count = read_le_u32(bytes, 40)? as usize;
    if sensor_size < 0x108 || reading_size < 0x13C {
        return None;
    }
    if sensor_count == 0 || reading_count == 0 || reading_count > 8192 {
        return None;
    }
    let reading_end = reading_offset.checked_add(reading_size.checked_mul(reading_count)?)?;
    if reading_offset < 44 || reading_end > bytes.len() {
        return None;
    }
    let mut best: Option<PackageReading> = None;
    for index in 0..reading_count {
        let base = reading_offset + index * reading_size;
        let kind = read_le_u32(bytes, base).unwrap_or(0);
        if kind != 1 {
            // 1 = SENSOR_TYPE_TEMP
            continue;
        }
        let elem = bytes.get(base..base + reading_size)?;
        let mut label = if version >= 2 && reading_size >= 0x13C + 128 {
            fixed_c_string(elem, 0x13C, 128)
        } else {
            None
        };
        if label.is_none() {
            label = fixed_c_string(elem, 0x8C, 128).or_else(|| fixed_c_string(elem, 0x0C, 128));
        }
        let Some(label) = label else { continue };
        let Some(value) = read_le_f64(elem, 0x11C) else {
            continue;
        };
        consider(&mut best, &label, value);
    }
    best
}

/// Parses one batch of the PowerShell LHM/OHM WMI helper output:
/// `SENSOR|<namespace>|<name>|<value>` lines. Returns the best ranked CPU
/// Package candidate together with the source tag (`lhm-wmi` / `ohm-wmi`).
pub fn parse_wmi_sensor_lines(text: &str) -> Option<(PackageReading, &'static str)> {
    let mut best: Option<PackageReading> = None;
    let mut source = "lhm-wmi";
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("SENSOR|") else {
            continue;
        };
        let mut fields = rest.splitn(3, '|');
        let namespace = fields.next().unwrap_or("");
        let name = fields.next().unwrap_or("");
        let value = fields.next().unwrap_or("");
        let Ok(parsed) = value.trim().parse::<f64>() else {
            continue;
        };
        let Some(rank) = package_label_rank(name) else {
            continue;
        };
        let Some(value_c) = plausible_package_c(parsed) else {
            continue;
        };
        let candidate = PackageReading {
            value_c,
            label: name.trim().to_owned(),
            rank,
        };
        if candidate.better_than(best.as_ref()) {
            source = if namespace.to_lowercase().contains("librehardwaremonitor") {
                "lhm-wmi"
            } else {
                "ohm-wmi"
            };
            best = Some(candidate);
        }
    }
    best.map(|reading| (reading, source))
}

/// Extracts the ACPI diagnostic raw value (`ACPI|<tenths K>`) from one helper
/// line; converted to rounded Celsius with the legacy helper.
#[cfg(any(windows, test))]
fn parse_wmi_acpi_line(line: &str) -> Option<i32> {
    let raw = line.trim().strip_prefix("ACPI|")?.trim().parse::<i64>().ok()?;
    crate::monitor::acpi_temp::celsius_from_tenths_kelvin(raw)
}

#[cfg(windows)]
mod windows {
    use super::{
        parse_aida64_registry_pairs, parse_aida64_sensors, parse_hwinfo_sm2, parse_wmi_acpi_line,
        parse_wmi_sensor_lines, PackageReading,
    };
    use std::ffi::c_void;
    use std::io::{BufRead, BufReader};
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Memory::{
        MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, VirtualQuery, FILE_MAP_READ,
        MEMORY_BASIC_INFORMATION, MEMORY_MAPPED_VIEW_ADDRESS,
    };
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_SZ,
    };

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CAP_SAMPLE_BYTES: usize = 1024 * 1024;

    /// Probe status of the cheap in-process sources for diagnostics.
    #[derive(Clone, Debug, Default)]
    pub struct CheapProbes {
        pub aida64_shm: &'static str,
        pub aida64_reg: &'static str,
        pub hwinfo_sm2: &'static str,
    }

    impl CheapProbes {
        pub fn summary(&self) -> String {
            format!(
                "aida64-shm={},aida64-reg={},hwinfo-sm2={}",
                self.aida64_shm, self.aida64_reg, self.hwinfo_sm2
            )
        }
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Maps a named shared-memory block read-only and copies at most
    /// `CAP_SAMPLE_BYTES` of its mapped region into a Vec. Never reads past the
    /// view's real `VirtualQuery` region size (AIDA64's mapping size varies).
    unsafe fn read_shared_memory(name: &str) -> Option<Vec<u8>> {
        let wide_name = wide(name);
        let handle = OpenFileMappingW(FILE_MAP_READ, 0, wide_name.as_ptr());
        if handle.is_null() {
            return None;
        }
        let view: MEMORY_MAPPED_VIEW_ADDRESS = MapViewOfFile(handle, FILE_MAP_READ, 0, 0, 0);
        let base = view.Value;
        let mut out = None;
        if !base.is_null() {
            let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
            let queried = VirtualQuery(
                base as *const c_void,
                &mut info,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            );
            let region = if queried != 0 {
                info.RegionSize
            } else {
                0
            };
            if region > 0 {
                let len = region.min(CAP_SAMPLE_BYTES);
                out = Some(std::slice::from_raw_parts(base as *const u8, len).to_vec());
            }
            let _ = UnmapViewOfFile(view);
        }
        let _ = CloseHandle(handle);
        out
    }

    fn probe_aida64_shared() -> Result<Option<PackageReading>, &'static str> {
        let Some(bytes) = (unsafe { read_shared_memory("AIDA64_SensorValues") }) else {
            return Err("no-map");
        };
        let end = bytes
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(bytes.len());
        let text = String::from_utf8_lossy(&bytes[..end]);
        Ok(parse_aida64_sensors(&text))
    }

    unsafe fn probe_aida64_registry() -> Result<Option<PackageReading>, &'static str> {
        let subkey = wide("Software\\FinalWire\\AIDA64\\SensorValues");
        let mut key: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut key) != 0 {
            return Err("absent");
        }
        let mut pairs: Vec<(String, String)> = Vec::new();
        let mut index = 0u32;
        loop {
            let mut name_buf = [0u16; 256];
            let mut name_len = name_buf.len() as u32;
            let mut kind = 0u32;
            let mut data_buf = [0u8; 512];
            let mut data_len = data_buf.len() as u32;
            let status = RegEnumValueW(
                key,
                index,
                name_buf.as_mut_ptr(),
                &mut name_len,
                std::ptr::null(),
                &mut kind,
                data_buf.as_mut_ptr(),
                &mut data_len,
            );
            if status != 0 {
                break;
            }
            index += 1;
            if kind != REG_SZ {
                continue;
            }
            let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            let u16_len = (data_len as usize / 2).min(data_buf.len() / 2);
            let mut units = Vec::with_capacity(u16_len);
            for chunk in data_buf[..u16_len * 2].chunks_exact(2) {
                units.push(u16::from_le_bytes([chunk[0], chunk[1]]));
            }
            let raw = String::from_utf16_lossy(&units);
            let value = raw.trim_end_matches('\0').to_owned();
            pairs.push((name, value));
        }
        let _ = RegCloseKey(key);
        let reading = parse_aida64_registry_pairs(&pairs);
        Ok(reading)
    }

    fn probe_hwinfo() -> Result<Option<PackageReading>, &'static str> {
        let Some(bytes) = (unsafe { read_shared_memory("Global\\HWiNFO_SENS_SM2") }) else {
            return Err("no-map");
        };
        if bytes.len() >= 4 && &bytes[0..4] == b"DEAD" {
            return Err("dead");
        }
        Ok(parse_hwinfo_sm2(&bytes))
    }

    /// Tries the three cheap in-process sources in order. Returns the reading
    /// with its source tag and the per-source probe status for logging.
    pub fn probe_cheap() -> (Option<(PackageReading, &'static str)>, CheapProbes) {
        let mut probes = CheapProbes::default();
        match probe_aida64_shared() {
            Ok(Some(reading)) => {
                probes.aida64_shm = "ok";
                return (Some((reading, "aida64-shm")), probes);
            }
            Ok(None) => probes.aida64_shm = "no-label",
            Err(reason) => probes.aida64_shm = reason,
        }
        let registry = unsafe { probe_aida64_registry() };
        match registry {
            Ok(Some(reading)) => {
                probes.aida64_reg = "ok";
                return (Some((reading, "aida64-reg")), probes);
            }
            Ok(None) => probes.aida64_reg = "no-label",
            Err(reason) => probes.aida64_reg = reason,
        }
        match probe_hwinfo() {
            Ok(Some(reading)) => {
                probes.hwinfo_sm2 = "ok";
                return (Some((reading, "hwinfo-sm2")), probes);
            }
            Ok(None) => probes.hwinfo_sm2 = "no-label",
            Err(reason) => probes.hwinfo_sm2 = reason,
        }
        (None, probes)
    }

    const WMI_SCRIPT: &str = r##"
$ErrorActionPreference = 'SilentlyContinue'
try {
  $a = @(Get-CimInstance -Namespace 'root\WMI' -ClassName 'MSAcpi_ThermalZoneTemperature' -ErrorAction Stop | ForEach-Object { [int64]$_.CurrentTemperature })
  if ($a.Count -gt 0) { $m = ($a | Measure-Object -Maximum).Maximum; [Console]::Out.WriteLine("ACPI|$m") }
} catch {}
$namespaces = @('root\LibreHardwareMonitor', 'root\OpenHardwareMonitor')
$available = @()
foreach ($n in $namespaces) {
  try { $null = Get-CimInstance -Namespace $n -ClassName Sensor -Filter "SensorType='Temperature'" -ErrorAction Stop; $available += $n } catch {}
}
if ($available.Count -eq 0) {
  [Console]::Out.WriteLine('NOSOURCE')
  [Console]::Out.Flush()
  exit 0
}
while ($true) {
  foreach ($n in $available) {
    try {
      $sensors = Get-CimInstance -Namespace $n -ClassName Sensor -Filter "SensorType='Temperature'" -ErrorAction Stop
      foreach ($s in $sensors) { [Console]::Out.WriteLine("SENSOR|$n|$($s.Name)|$($s.Value)") }
    } catch {}
  }
  [Console]::Out.WriteLine('END')
  [Console]::Out.Flush()
  Start-Sleep -Milliseconds 1500
}
"##;

    struct WmiSession {
        child: Child,
        lines: Receiver<String>,
        /// Diagnostic ACPI thermal-zone reading (never displayed as CPU temp).
        acpi_c: Option<i32>,
    }

    enum WmiBatch {
        Batch(Vec<String>),
        NoSource,
        Failed,
    }

    impl WmiSession {
        fn start() -> Option<Self> {
            let mut child = Command::new("powershell.exe")
                .args([
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    WMI_SCRIPT,
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let stdout = child.stdout.take()?;
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let reader = BufReader::new(stdout);
                for line in reader.lines().map_while(Result::ok) {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            });
            Some(Self {
                child,
                lines: rx,
                acpi_c: None,
            })
        }

        /// Waits up to `timeout` for one batch (`END`) or `NOSOURCE`/EOF.
        fn poll(&mut self, timeout: Duration) -> WmiBatch {
            let deadline = Instant::now() + timeout;
            let mut batch: Vec<String> = Vec::new();
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return WmiBatch::Failed;
                }
                match self.lines.recv_timeout(remaining) {
                    Ok(line) => {
                        if let Some(celsius) = parse_wmi_acpi_line(&line) {
                            self.acpi_c = Some(celsius);
                            continue;
                        }
                        if line == "NOSOURCE" {
                            return WmiBatch::NoSource;
                        }
                        if line == "END" {
                            return WmiBatch::Batch(batch);
                        }
                        batch.push(line);
                    }
                    Err(RecvTimeoutError::Timeout) => return WmiBatch::Failed,
                    Err(RecvTimeoutError::Disconnected) => {
                        return if batch.is_empty() {
                            WmiBatch::Failed
                        } else {
                            WmiBatch::Batch(batch)
                        }
                    }
                }
            }
        }
    }

    impl Drop for WmiSession {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// Background, low-frequency CPU Package temperature sampler.
    pub struct Probe {
        latest: Arc<Mutex<Option<i32>>>,
        stop: Arc<(Mutex<bool>, Condvar)>,
        worker: Option<JoinHandle<()>>,
    }

    impl Probe {
        pub fn start<F>(log: F) -> Self
        where
            F: Fn(&str) + Send + Clone + 'static,
        {
            let latest = Arc::new(Mutex::new(None));
            let latest_worker = Arc::clone(&latest);
            let stop = Arc::new((Mutex::new(false), Condvar::new()));
            let stop_worker = Arc::clone(&stop);
            let worker = thread::spawn(move || {
                let mut last_signature = String::new();
                let mut last_log_at = Instant::now() - Duration::from_secs(600);
                let mut wmi: Option<WmiSession> = None;
                let mut wmi_backoff = 0u32;
                let mut next_wmi_at = Instant::now();
                let mut acpi_diag_c: Option<i32> = None;
                let mut last_cheap: CheapProbes;
                let mut log_none = |signature: &str| {
                    if signature != last_signature || last_log_at.elapsed() >= Duration::from_secs(300) {
                        log(signature);
                        last_signature = signature.to_owned();
                        last_log_at = Instant::now();
                    }
                };
                loop {
                    if *stop_worker.0.lock().unwrap() {
                        break;
                    }
                    // 1) Cheap in-process shared memory / registry sources (≈1 s cadence).
                    let (cheap, probes) = probe_cheap();
                    last_cheap = probes;
                    if let Some((reading, source)) = cheap {
                        if let Ok(mut current) = latest_worker.lock() {
                            *current = Some(reading.value_c);
                        }
                        wmi = None;
                        wmi_backoff = 0;
                        next_wmi_at = Instant::now();
                        let signature = format!(
                            "cpu-temp: src={source} label=\"{}\" value_c={} acpi_diag_c={}",
                            reading.label,
                            reading.value_c,
                            acpi_diag_c
                                .map(|value| value.to_string())
                                .unwrap_or_else(|| "none".to_owned())
                        );
                        log_none(&signature);
                        if wait_or_stop(&stop_worker, Duration::from_secs(1)) {
                            break;
                        }
                        continue;
                    }
                    // 2) LibreHardwareMonitor / OpenHardwareMonitor WMI helper.
                    if wmi.is_none() && Instant::now() >= next_wmi_at {
                        if let Some(session) = WmiSession::start() {
                            wmi = Some(session);
                        } else {
                            wmi_backoff = wmi_backoff.saturating_add(1);
                            next_wmi_at = Instant::now()
                                + crate::monitor::acpi_temp::retry_delay(wmi_backoff.min(4));
                        }
                    }
                    let mut wmi_found: Option<(PackageReading, &'static str)> = None;
                    let mut wmi_status = "absent";
                    if let Some(session) = wmi.as_mut() {
                        let poll_result = session.poll(Duration::from_millis(6000));
                        if let Some(celsius) = session.acpi_c {
                            acpi_diag_c = Some(celsius);
                        }
                        match poll_result {
                            WmiBatch::Batch(lines) => {
                                let text = lines.join("\n");
                                match parse_wmi_sensor_lines(&text) {
                                    Some((reading, source)) => {
                                        wmi_found = Some((reading, source));
                                        wmi_status = "ok";
                                        wmi_backoff = 0;
                                    }
                                    None => wmi_status = "no-label",
                                }
                            }
                            WmiBatch::NoSource => {
                                wmi_status = "namespace-absent";
                                wmi = None;
                                wmi_backoff = wmi_backoff.saturating_add(1);
                                next_wmi_at =
                                    Instant::now() + crate::monitor::acpi_temp::retry_delay(wmi_backoff.min(4));
                            }
                            WmiBatch::Failed => {
                                wmi_status = "no-read";
                                wmi = None;
                                wmi_backoff = wmi_backoff.saturating_add(1);
                                next_wmi_at =
                                    Instant::now() + crate::monitor::acpi_temp::retry_delay(wmi_backoff.min(4));
                            }
                        }
                    }
                    if let Some((reading, source)) = wmi_found {
                        if let Ok(mut current) = latest_worker.lock() {
                            *current = Some(reading.value_c);
                        }
                        let signature = format!(
                            "cpu-temp: src={source} label=\"{}\" value_c={} acpi_diag_c={}",
                            reading.label,
                            reading.value_c,
                            acpi_diag_c
                                .map(|value| value.to_string())
                                .unwrap_or_else(|| "none".to_owned())
                        );
                        log_none(&signature);
                        if wait_or_stop(&stop_worker, Duration::from_millis(200)) {
                            break;
                        }
                        continue;
                    }
                    // 3) Honest degradation: never show the inflated ACPI zone.
                    if let Ok(mut current) = latest_worker.lock() {
                        *current = None;
                    }
                    let signature = format!(
                        "cpu-temp: src=none reason=no-package-source probes={},wmi={} acpi_diag_c={}",
                        last_cheap.summary(),
                        wmi_status,
                        acpi_diag_c
                            .map(|value| value.to_string())
                            .unwrap_or_else(|| "none".to_owned())
                    );
                    log_none(&signature);
                    if wait_or_stop(&stop_worker, Duration::from_secs(1)) {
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

    /// Condvar wait; returns true when stop was requested.
    fn wait_or_stop(stop: &Arc<(Mutex<bool>, Condvar)>, timeout: Duration) -> bool {
        let (flag, condvar) = &**stop;
        let Ok(stopping) = flag.lock() else {
            return true;
        };
        let (stopping, _) = condvar
            .wait_timeout_while(stopping, timeout, |stopping| !*stopping)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *stopping
    }
}

#[cfg(windows)]
pub use windows::{probe_cheap, Probe};

#[cfg(test)]
mod tests {
    use super::*;

    const AIDA64_SAMPLE: &str = "<sys><id>SCPUCLK</id><label>CPU Clock</label><value>3148</value></sys>\
<temp><id>THDD1</id><label>Example NVMe 1TB</label><value>28</value></temp>\
<temp><id>TCPU</id><label>CPU Package</label><value>67</value></temp>";

    #[test]
    fn v21027_label_rank_prioritizes_package_then_tctl_tdie_then_tdie_then_die() {
        assert_eq!(package_label_rank("CPU Package"), Some(100));
        assert_eq!(package_label_rank("  cpu package "), Some(100));
        assert_eq!(package_label_rank("CPU Package (Average)"), Some(95));
        assert_eq!(package_label_rank("Core (Tctl/Tdie)"), Some(90));
        assert_eq!(package_label_rank("Tdie"), Some(88));
        assert_eq!(package_label_rank("CCD1 (Tdie)"), Some(88));
        assert_eq!(package_label_rank("CPU Die"), Some(85));
        assert_eq!(package_label_rank("Core #1"), None);
        assert_eq!(package_label_rank("CPU"), None);
        assert_eq!(package_label_rank(""), None);
        // ACPI thermal zones are NEVER accepted as CPU Package.
        assert_eq!(package_label_rank("ACPI Thermal Zone"), None);
        assert_eq!(package_label_rank("Thermal Zone"), None);
        assert_eq!(package_label_rank("THM0"), None);
        assert_eq!(package_label_rank("TZ00"), None);
    }

    #[test]
    fn v21027_aida64_shared_memory_parsing_and_priority() {
        let reading = parse_aida64_sensors(AIDA64_SAMPLE).expect("CPU Package picked");
        assert_eq!(reading.value_c, 67);
        assert_eq!(reading.label, "CPU Package");
        assert_eq!(reading.rank, 100);
        // Multiple CPU-ish temps: CPU Package wins over Tdie / CPU Die even later.
        let mixed = "<temp><id>A</id><label>CPU Die</label><value>70</value></temp>\
<temp><id>B</id><label>Core (Tctl/Tdie)</label><value>69</value></temp>\
<temp><id>C</id><label>CPU Package</label><value>67.4</value></temp>";
        let reading = parse_aida64_sensors(mixed).unwrap();
        assert_eq!((reading.value_c, reading.label.as_str()), (67, "CPU Package"));
        // Without CPU Package the ranked fallback applies: Tctl/Tdie > Tdie > die.
        let amd = "<temp><id>B</id><label>CPU Die</label><value>66</value></temp>\
<temp><id>C</id><label>Tdie</label><value>64</value></temp>\
<temp><id>D</id><label>Core (Tctl/Tdie)</label><value>62</value></temp>";
        let reading = parse_aida64_sensors(amd).unwrap();
        assert_eq!((reading.value_c, reading.label.as_str()), (62, "Core (Tctl/Tdie)"));
        let tdie_only = "<temp><id>C</id><label>Tdie</label><value>64</value></temp>\
<temp><id>B</id><label>CPU Die</label><value>66</value></temp>";
        assert_eq!(parse_aida64_sensors(tdie_only).unwrap().value_c, 64);
        // ACPI named temp blocks are ignored.
        let acpi = "<temp><id>ACPI</id><label>ACPI Thermal Zone</label><value>80</value></temp>";
        assert_eq!(parse_aida64_sensors(acpi), None);
        // Implausible / missing values are rejected.
        let bad = "<temp><id>C</id><label>CPU Package</label><value>0</value></temp>";
        assert_eq!(parse_aida64_sensors(bad), None);
        let nan = "<temp><id>C</id><label>CPU Package</label><value>NaN</value></temp>";
        assert_eq!(parse_aida64_sensors(nan), None);
        assert_eq!(parse_aida64_sensors(""), None);
        assert_eq!(parse_aida64_sensors("not xml at all"), None);
    }

    #[test]
    fn v21027_aida64_registry_mirror_parsing() {
        let pairs = vec![
            ("Label.TGPU".to_owned(), "GPU".to_owned()),
            ("Value.TGPU".to_owned(), "45".to_owned()),
            ("Label.TCPU".to_owned(), "CPU Package".to_owned()),
            ("Value.TCPU".to_owned(), "67".to_owned()),
        ];
        let reading = parse_aida64_registry_pairs(&pairs).unwrap();
        assert_eq!((reading.value_c, reading.label.as_str()), (67, "CPU Package"));
        let acpi_only = vec![
            ("Label.TZ00".to_owned(), "ACPI Thermal Zone".to_owned()),
            ("Value.TZ00".to_owned(), "80".to_owned()),
        ];
        assert_eq!(parse_aida64_registry_pairs(&acpi_only), None);
    }

    fn build_hwinfo_sm2(readings: &[(u32, &str, f64)], version: u32) -> Vec<u8> {
        let sensor_offset: u32 = 48;
        let sensor_size: u32 = if version >= 2 { 0x108 + 128 } else { 0x108 };
        let sensor_count: u32 = 1;
        let reading_offset: u32 = sensor_offset + sensor_size * sensor_count;
        let reading_size: u32 = if version >= 2 { 0x13C + 128 + 16 } else { 0x13C };
        let reading_count = readings.len() as u32;
        let total = reading_offset as usize + reading_size as usize * readings.len();
        let mut bytes = vec![0u8; total];
        bytes[0..4].copy_from_slice(b"HWiS");
        bytes[4..8].copy_from_slice(&version.to_le_bytes());
        bytes[8..12].copy_from_slice(&1u32.to_le_bytes());
        bytes[20..24].copy_from_slice(&sensor_offset.to_le_bytes());
        bytes[24..28].copy_from_slice(&sensor_size.to_le_bytes());
        bytes[28..32].copy_from_slice(&sensor_count.to_le_bytes());
        bytes[32..36].copy_from_slice(&reading_offset.to_le_bytes());
        bytes[36..40].copy_from_slice(&reading_size.to_le_bytes());
        bytes[40..44].copy_from_slice(&reading_count.to_le_bytes());
        // Sensor name: CPU [#0]
        let sname = b"CPU [#0]: Test CPU";
        let so = sensor_offset as usize;
        bytes[so + 0x08..so + 0x08 + sname.len()].copy_from_slice(sname);
        for (index, (kind, label, value)) in readings.iter().enumerate() {
            let base = reading_offset as usize + index * reading_size as usize;
            bytes[base..base + 4].copy_from_slice(&kind.to_le_bytes());
            let orig = label.as_bytes();
            bytes[base + 0x0C..base + 0x0C + orig.len()].copy_from_slice(orig);
            bytes[base + 0x8C..base + 0x8C + orig.len()].copy_from_slice(orig);
            bytes[base + 0x11C..base + 0x124].copy_from_slice(&value.to_le_bytes());
            if version >= 2 {
                bytes[base + 0x13C..base + 0x13C + orig.len()].copy_from_slice(orig);
            }
        }
        bytes
    }

    #[test]
    fn v21027_hwinfo_sm2_parsing_v1_and_v2() {
        for version in [1u32, 2] {
            let bytes = build_hwinfo_sm2(
                &[
                    (7, "CPU Usage", 12.0),
                    (1, "CPU Die", 65.0),
                    (1, "CPU Package", 66.6),
                ],
                version,
            );
            let reading = parse_hwinfo_sm2(&bytes).expect("HWiNFO CPU Package");
            assert_eq!(reading.value_c, 67);
            assert_eq!(reading.label, "CPU Package");
        }
        // Non-temp readings and non-package temps are skipped.
        let bytes = build_hwinfo_sm2(&[(1, "Tdie", 61.0), (2, "Voltage", 1.2)], 2);
        assert_eq!(parse_hwinfo_sm2(&bytes).unwrap().value_c, 61);
        let bytes = build_hwinfo_sm2(&[(1, "System", 35.0)], 2);
        assert_eq!(parse_hwinfo_sm2(&bytes), None);
        // Dead / truncated / wrong-signature mappings are rejected safely.
        let mut dead = build_hwinfo_sm2(&[(1, "CPU Package", 60.0)], 2);
        dead[0..4].copy_from_slice(b"DEAD");
        assert_eq!(parse_hwinfo_sm2(&dead), None);
        assert_eq!(parse_hwinfo_sm2(b"HWiS"), None);
        let mut truncated = build_hwinfo_sm2(&[(1, "CPU Package", 60.0)], 2);
        truncated.truncate(truncated.len() - 4);
        assert_eq!(parse_hwinfo_sm2(&truncated), None);
    }

    #[test]
    fn v21027_wmi_sensor_lines_priority_and_acpi_filter() {
        let batch = "SENSOR|root\\LibreHardwareMonitor|CPU Die|66\n\
SENSOR|root\\LibreHardwareMonitor|Core (Tctl/Tdie)|64\n\
SENSOR|root\\LibreHardwareMonitor|CPU Package|67.2\n\
SENSOR|root\\LibreHardwareMonitor|ACPI Thermal Zone|80\n";
        let (reading, source) = parse_wmi_sensor_lines(batch).unwrap();
        assert_eq!((reading.value_c, reading.label.as_str()), (67, "CPU Package"));
        assert_eq!(source, "lhm-wmi");
        // OHM namespace is reported as ohm-wmi; ACPI-only yields None.
        let (reading, source) =
            parse_wmi_sensor_lines("SENSOR|root\\OpenHardwareMonitor|Tdie|59\n").unwrap();
        assert_eq!(reading.value_c, 59);
        assert_eq!(source, "ohm-wmi");
        assert_eq!(
            parse_wmi_sensor_lines("SENSOR|root\\LibreHardwareMonitor|ACPI Thermal Zone|80\n"),
            None
        );
        assert_eq!(parse_wmi_sensor_lines("END\nNONE\n"), None);
        // ACPI diagnostic line conversion (tenths Kelvin → °C, diagnostic only).
        assert_eq!(parse_wmi_acpi_line("ACPI|3532"), Some(80));
        assert_eq!(parse_wmi_acpi_line("ACPI|0"), None);
        assert_eq!(parse_wmi_acpi_line("SENSOR|x|y|1"), None);
    }

    #[test]
    fn v21027_no_source_returns_none_never_substitutes_acpi() {
        // Pure-level guarantee: nothing named ACPI / Thermal Zone can ever pass
        // through the package chain as a package reading.
        let acpi_xml = "<temp><id>ACPI</id><label>ACPI Thermal Zone</label><value>80</value></temp>";
        assert_eq!(parse_aida64_sensors(acpi_xml), None);
        let acpi_lines = "SENSOR|root\\LibreHardwareMonitor|ACPI Thermal Zone|80\n";
        assert_eq!(parse_wmi_sensor_lines(acpi_lines), None);
        // Plausible range rejects sentinels.
        assert_eq!(plausible_package_c(0.0), None);
        assert_eq!(plausible_package_c(-5.0), None);
        assert_eq!(plausible_package_c(255.0), None);
        assert_eq!(plausible_package_c(f64::NAN), None);
        assert_eq!(plausible_package_c(67.0), Some(67));
    }
}
