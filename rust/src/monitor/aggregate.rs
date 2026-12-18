//! GPU utilisation folding and adapter selection (pure logic, no Win32).
//!
//! PDH instantiates `\GPU Engine(*)\Utilization Percentage` per process and engine
//! (3D, VideoDecode, VideoEncode, Copy, Compute, Graphics, …), with names like
//! `pid_4120_luid_0x00000000_0x0000C1F2_phys_0_eng_0_engtype_3D`. Values of the same
//! engine add up to that engine's busy percentage, and one adapter's reading is the
//! busiest engine on that adapter — summing every instance would report hundreds of
//! percent. v2.9.4 groups the instances by adapter LUID so a machine with an
//! integrated plus a discrete GPU can choose which card the single top-bar GPU field
//! follows (`gpuAdapter` in config.json).

use std::collections::BTreeMap;

use crate::monitor::model::GpuAdapterInfo;

/// Engine identity of an instance name: everything from `luid_` on, i.e. without the
/// `pid_<n>_` prefix. Unrecognised names are kept whole rather than dropped.
pub fn engine_key(instance_name: &str) -> &str {
    match instance_name.find("luid_") {
        Some(index) => &instance_name[index..],
        None => instance_name,
    }
}

fn parse_hex(token: &str) -> Option<u32> {
    let token = token.trim();
    let token = token
        .strip_prefix("0x")
        .or_else(|| token.strip_prefix("0X"))
        .unwrap_or(token);
    if token.is_empty() {
        return None;
    }
    u32::from_str_radix(token, 16).ok()
}

/// Adapter LUID `(high, low)` from a PDH GPU Engine instance name:
/// `pid_4120_luid_0x00000000_0x0000C1F2_phys_0_eng_0_engtype_3D` →
/// `(0x00000000, 0x0000C1F2)`. The first hex group is the LUID high part.
pub fn parse_luid(instance_name: &str) -> Option<(u32, u32)> {
    let start = instance_name.find("luid_")? + "luid_".len();
    let mut parts = instance_name[start..].split('_');
    let high = parse_hex(parts.next()?)?;
    let low = parse_hex(parts.next()?)?;
    Some((high, low))
}

/// Canonical lowercase LUID key shared by PDH instance names, DXGI adapters and
/// the `gpuAdapter` config value: `luid_0x<high>_0x<low>`.
pub fn format_luid(high: u32, low: u32) -> String {
    format!("luid_0x{high:08x}_0x{low:08x}")
}

/// `(instance name, utilisation)` → `(busiest engine, instances seen)`.
pub fn gpu_util(instances: &[(String, f64)]) -> (Option<f64>, usize) {
    if instances.is_empty() {
        return (None, 0);
    }
    let mut per_engine: BTreeMap<&str, f64> = BTreeMap::new();
    for (name, value) in instances {
        if !value.is_finite() {
            continue;
        }
        *per_engine.entry(engine_key(name)).or_insert(0.0) += value.max(0.0);
    }
    let busiest = per_engine
        .values()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    if !busiest.is_finite() {
        return (None, instances.len());
    }
    (Some(busiest.clamp(0.0, 100.0)), instances.len())
}

/// One adapter's folded reading: busiest engine utilisation and how many process
/// instances contributed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuUtil {
    pub util_percent: Option<f64>,
    pub instances: usize,
}

/// Everything one PDH engine snapshot says, grouped by adapter LUID.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuReadings {
    /// LUID key (`luid_0x…_0x…`) → that adapter's reading.
    pub by_luid: BTreeMap<String, GpuUtil>,
    /// Busiest engine across every adapter (used when DXGI enumeration is empty).
    pub overall_util: Option<f64>,
    /// Total process-engine instances seen.
    pub total_instances: usize,
}

/// Fold `(instance, value)` pairs per engine, then per adapter LUID. The busiest
/// engine on each adapter is that adapter's utilisation; every adapter's reading
/// is clamped to 0..=100.
pub fn summarize_gpu(instances: &[(String, f64)]) -> GpuReadings {
    let mut readings = GpuReadings {
        total_instances: instances.len(),
        ..Default::default()
    };
    let mut per_engine: BTreeMap<&str, f64> = BTreeMap::new();
    for (name, value) in instances {
        if let Some((high, low)) = parse_luid(name) {
            let entry = readings
                .by_luid
                .entry(format_luid(high, low))
                .or_default();
            entry.instances += 1;
        }
        if !value.is_finite() {
            continue;
        }
        *per_engine.entry(engine_key(name)).or_insert(0.0) += value.max(0.0);
    }
    for (engine, value) in &per_engine {
        if let Some((high, low)) = parse_luid(engine) {
            let key = format_luid(high, low);
            let entry = readings.by_luid.entry(key).or_default();
            let clamped = value.clamp(0.0, 100.0);
            entry.util_percent = Some(match entry.util_percent {
                Some(previous) => previous.max(clamped),
                None => clamped,
            });
        }
    }
    let busiest = per_engine
        .values()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    if busiest.is_finite() {
        readings.overall_util = Some(busiest.clamp(0.0, 100.0));
    }
    readings
}

/// How `gpuAdapter` asks for an adapter: `"auto"`, `"luid:0x<high>:0x<low>"`
/// (also accepts `luid:luid_0x…_0x…`) or `"index:<n>"`. Anything else is `auto`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuPreference {
    Auto,
    Luid(u32, u32),
    Index(u32),
}

pub fn parse_gpu_preference(raw: &str) -> GpuPreference {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() || lower == "auto" {
        return GpuPreference::Auto;
    }
    if let Some(rest) = lower.strip_prefix("index:") {
        return match rest.trim().parse::<u32>() {
            Ok(index) => GpuPreference::Index(index),
            Err(_) => GpuPreference::Auto,
        };
    }
    let rest = lower
        .strip_prefix("luid:")
        .or_else(|| lower.strip_prefix("luid_"));
    if let Some(rest) = rest {
        let rest = rest.trim_start_matches("luid_");
        let tokens: Vec<&str> = rest
            .split([':', '_'])
            .filter(|token| !token.is_empty())
            .collect();
        if tokens.len() == 2 {
            if let (Some(high), Some(low)) = (parse_hex(tokens[0]), parse_hex(tokens[1])) {
                return GpuPreference::Luid(high, low);
            }
        }
    }
    GpuPreference::Auto
}

/// Canonical stored form of `gpuAdapter`: `"auto"`, `"luid:0x<high>:0x<low>"`
/// or `"index:<n>"`.
pub fn normalize_gpu_adapter(raw: &str) -> String {
    match parse_gpu_preference(raw) {
        GpuPreference::Auto => "auto".to_owned(),
        GpuPreference::Luid(high, low) => format!("luid:0x{high:08x}:0x{low:08x}"),
        GpuPreference::Index(index) => format!("index:{index}"),
    }
}

/// Which adapter the bar should show, plus its folded reading.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuChoice {
    /// Index into the `adapters` slice (DXGI order); `None` without DXGI data.
    pub adapter_index: Option<usize>,
    pub luid: Option<String>,
    pub util_percent: Option<f64>,
    pub instances: usize,
}

/// Discrete add-in cards are preferred by `auto`: NVIDIA (0x10DE) and AMD (0x1002);
/// Intel (0x8086) is treated as the integrated GPU.
fn is_discrete(adapter: &GpuAdapterInfo) -> bool {
    adapter.is_nvidia || adapter.vendor_id == 0x1002
}

fn choice_for_adapter(
    adapters: &[GpuAdapterInfo],
    readings: &GpuReadings,
    index: usize,
) -> GpuChoice {
    let adapter = &adapters[index];
    let reading = readings.by_luid.get(&adapter.luid);
    GpuChoice {
        adapter_index: Some(index),
        luid: Some(adapter.luid.clone()),
        util_percent: reading.and_then(|entry| entry.util_percent),
        instances: reading.map(|entry| entry.instances).unwrap_or(0),
    }
}

fn busiest_reading(readings: &GpuReadings) -> Option<(String, GpuUtil)> {
    readings
        .by_luid
        .iter()
        .filter(|(_, reading)| reading.util_percent.is_some())
        .max_by(|a, b| {
            a.1.util_percent
                .unwrap_or(-1.0)
                .partial_cmp(&b.1.util_percent.unwrap_or(-1.0))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(key, reading)| (key.clone(), reading.clone()))
}

fn busiest_index<F>(adapters: &[GpuAdapterInfo], readings: &GpuReadings, accept: F) -> Option<usize>
where
    F: Fn(&GpuAdapterInfo) -> bool,
{
    adapters
        .iter()
        .enumerate()
        .filter(|(_, adapter)| accept(adapter))
        .filter(|(_, adapter)| {
            readings
                .by_luid
                .get(&adapter.luid)
                .and_then(|entry| entry.util_percent)
                .is_some()
        })
        .max_by(|a, b| {
            let util = |adapter: &GpuAdapterInfo| {
                readings
                    .by_luid
                    .get(&adapter.luid)
                    .and_then(|entry| entry.util_percent)
                    .unwrap_or(-1.0)
            };
            util(a.1)
                .partial_cmp(&util(b.1))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(index, _)| index)
}

/// Resolve `preference` against the enumerated adapters and PDH readings.
///
/// * `luid:…` / `index:…` follow that exact adapter; a stale value falls back
///   to `auto` so the GPU field keeps working after a card change.
/// * `auto` prefers a discrete GPU (NVIDIA/AMD) that has a reading, then the
///   adapter with the busiest reading, then the first discrete adapter (or the
///   first adapter) so the field still names a card while it idles.
/// * Without DXGI adapters the busiest LUID is used, else the aggregate reading.
pub fn select_gpu(
    preference: &str,
    adapters: &[GpuAdapterInfo],
    readings: &GpuReadings,
) -> GpuChoice {
    match parse_gpu_preference(preference) {
        GpuPreference::Index(index) => {
            if (index as usize) < adapters.len() {
                return choice_for_adapter(adapters, readings, index as usize);
            }
        }
        GpuPreference::Luid(high, low) => {
            let key = format_luid(high, low);
            if let Some(index) = adapters.iter().position(|adapter| adapter.luid == key) {
                return choice_for_adapter(adapters, readings, index);
            }
            if let Some(reading) = readings.by_luid.get(&key) {
                return GpuChoice {
                    adapter_index: None,
                    luid: Some(key),
                    util_percent: reading.util_percent,
                    instances: reading.instances,
                };
            }
        }
        GpuPreference::Auto => {}
    }
    if !adapters.is_empty() {
        if let Some(index) = busiest_index(adapters, readings, is_discrete) {
            return choice_for_adapter(adapters, readings, index);
        }
        if let Some(index) = busiest_index(adapters, readings, |_| true) {
            return choice_for_adapter(adapters, readings, index);
        }
        let fallback = adapters
            .iter()
            .position(is_discrete)
            .unwrap_or(0);
        return choice_for_adapter(adapters, readings, fallback);
    }
    if let Some((luid, reading)) = busiest_reading(readings) {
        return GpuChoice {
            adapter_index: None,
            luid: Some(luid),
            util_percent: reading.util_percent,
            instances: reading.instances,
        };
    }
    GpuChoice {
        adapter_index: None,
        luid: None,
        util_percent: readings.overall_util,
        instances: readings.total_instances,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instance(pid: u32, engine: u32, value: f64) -> (String, f64) {
        (
            format!("pid_{pid}_luid_0x00000000_0x0000C1F2_phys_0_eng_{engine}_engtype_3D"),
            value,
        )
    }

    fn adapter(index: u32, name: &str, luid: &str, vendor: u32) -> GpuAdapterInfo {
        GpuAdapterInfo {
            index,
            name: name.to_owned(),
            luid: luid.to_owned(),
            vendor_id: vendor,
            is_nvidia: vendor == 0x10DE || name.to_lowercase().contains("nvidia"),
        }
    }

    #[test]
    fn key_drops_the_pid_prefix() {
        assert_eq!(
            engine_key("pid_4120_luid_0x0_0xC1F2_phys_0_eng_0_engtype_3D"),
            "luid_0x0_0xC1F2_phys_0_eng_0_engtype_3D"
        );
        assert_eq!(engine_key("weird"), "weird");
    }

    #[test]
    fn luid_is_parsed_from_the_instance_name_in_high_low_order() {
        assert_eq!(
            parse_luid("pid_4120_luid_0x00000001_0x0000C1F2_phys_0_eng_2_engtype_VideoDecode"),
            Some((1, 0x0000_C1F2))
        );
        assert_eq!(format_luid(0, 0xC1F2), "luid_0x00000000_0x0000c1f2");
        assert_eq!(parse_luid("weird_name"), None);
    }

    #[test]
    fn sums_per_engine_then_takes_the_busiest() {
        let data = vec![
            instance(1, 0, 40.0),
            instance(2, 0, 40.0),
            instance(3, 1, 15.0),
        ];
        let (util, count) = gpu_util(&data);
        assert_eq!(count, 3);
        assert!((util.unwrap() - 80.0).abs() < 1e-9);
    }

    #[test]
    fn clamps_at_100() {
        let data = vec![instance(1, 0, 70.0), instance(2, 0, 70.0)];
        assert_eq!(gpu_util(&data).0.unwrap(), 100.0);
    }

    #[test]
    fn empty_and_dirty_input() {
        assert_eq!(gpu_util(&[]), (None, 0));
        let data = vec![instance(1, 0, f64::NAN), instance(2, 0, -5.0)];
        assert_eq!(gpu_util(&data).0.unwrap(), 0.0);
    }

    #[test]
    fn summarize_groups_all_engine_types_per_luid() {
        // Intel iGPU (luid …0x100) and NVIDIA dGPU (luid …0x200): every engine
        // type (`engtype_3D`, `VideoDecode`, `Copy`, ...) counts, each adapter
        // reports its busiest engine, and the two adapters stay separate.
        let data = vec![
            (
                "pid_1_luid_0x00000000_0x00000100_phys_0_eng_0_engtype_3D".to_owned(),
                30.0,
            ),
            (
                "pid_2_luid_0x00000000_0x00000100_phys_0_eng_0_engtype_3D".to_owned(),
                25.0,
            ),
            (
                "pid_1_luid_0x00000000_0x00000200_phys_0_eng_0_engtype_VideoDecode".to_owned(),
                62.0,
            ),
            (
                "pid_3_luid_0x00000000_0x00000200_phys_0_eng_1_engtype_Copy".to_owned(),
                10.0,
            ),
        ];
        let readings = summarize_gpu(&data);
        assert_eq!(readings.total_instances, 4);
        assert_eq!(readings.by_luid.len(), 2);
        let intel = &readings.by_luid["luid_0x00000000_0x00000100"];
        assert!((intel.util_percent.unwrap() - 55.0).abs() < 1e-9);
        assert_eq!(intel.instances, 2);
        let nvidia = &readings.by_luid["luid_0x00000000_0x00000200"];
        assert!((nvidia.util_percent.unwrap() - 62.0).abs() < 1e-9);
        assert_eq!(nvidia.instances, 2);
        assert!((readings.overall_util.unwrap() - 62.0).abs() < 1e-9);
    }

    #[test]
    fn gpu_adapter_preference_parses_and_normalizes() {
        assert_eq!(parse_gpu_preference(" auto "), GpuPreference::Auto);
        assert_eq!(
            parse_gpu_preference("luid:0x00000000:0x0000c1f2"),
            GpuPreference::Luid(0, 0xC1F2)
        );
        assert_eq!(
            parse_gpu_preference("luid:luid_0x00000000_0x0000C1F2"),
            GpuPreference::Luid(0, 0xC1F2)
        );
        assert_eq!(parse_gpu_preference("index:1"), GpuPreference::Index(1));
        assert_eq!(parse_gpu_preference("garbage"), GpuPreference::Auto);
        assert_eq!(parse_gpu_preference("index:x"), GpuPreference::Auto);
        assert_eq!(
            normalize_gpu_adapter("luid:LUID_0x00000000_0x0000C1F2"),
            "luid:0x00000000:0x0000c1f2"
        );
        assert_eq!(normalize_gpu_adapter("index:2"), "index:2");
        assert_eq!(normalize_gpu_adapter(""), "auto");
    }

    fn two_gpu_fixture() -> (Vec<GpuAdapterInfo>, GpuReadings) {
        let adapters = vec![
            adapter(0, "Intel(R) UHD Graphics 770", "luid_0x00000000_0x00000100", 0x8086),
            adapter(1, "NVIDIA GeForce RTX 4070", "luid_0x00000000_0x00000200", 0x10DE),
        ];
        let data = vec![
            (
                "pid_1_luid_0x00000000_0x00000100_phys_0_eng_0_engtype_3D".to_owned(),
                70.0,
            ),
            (
                "pid_2_luid_0x00000000_0x00000200_phys_0_eng_0_engtype_3D".to_owned(),
                5.0,
            ),
        ];
        (adapters, summarize_gpu(&data))
    }

    #[test]
    fn auto_prefers_the_discrete_gpu_then_the_busiest_reading() {
        let (adapters, readings) = two_gpu_fixture();
        let choice = select_gpu("auto", &adapters, &readings);
        assert_eq!(choice.adapter_index, Some(1));
        assert_eq!(choice.luid.as_deref(), Some("luid_0x00000000_0x00000200"));
        assert_eq!(choice.util_percent, Some(5.0));
        // A discrete adapter without any reading still wins over a busy iGPU.
        let empty = GpuReadings::default();
        let choice = select_gpu("auto", &adapters, &empty);
        assert_eq!(choice.adapter_index, Some(1));
        assert_eq!(choice.util_percent, None);
    }

    #[test]
    fn explicit_luid_and_index_override_auto() {
        let (adapters, readings) = two_gpu_fixture();
        let choice = select_gpu("luid:0x00000000:0x00000100", &adapters, &readings);
        assert_eq!(choice.adapter_index, Some(0));
        assert_eq!(choice.util_percent, Some(70.0));
        let choice = select_gpu("index:0", &adapters, &readings);
        assert_eq!(choice.adapter_index, Some(0));
        assert_eq!(choice.util_percent, Some(70.0));
        // A stale LUID falls back to auto instead of blanking the GPU field.
        let choice = select_gpu("luid:0x00000000:0x00000fff", &adapters, &readings);
        assert_eq!(choice.adapter_index, Some(1));
    }

    #[test]
    fn without_dxgi_adapters_the_busiest_luid_or_overall_reading_is_used() {
        let readings = summarize_gpu(&[
            (
                "pid_1_luid_0x00000000_0x00000100_phys_0_eng_0_engtype_3D".to_owned(),
                12.0,
            ),
            (
                "pid_2_luid_0x00000000_0x00000200_phys_0_eng_0_engtype_3D".to_owned(),
                44.0,
            ),
        ]);
        let choice = select_gpu("auto", &[], &readings);
        assert_eq!(choice.adapter_index, None);
        assert_eq!(choice.luid.as_deref(), Some("luid_0x00000000_0x00000200"));
        assert_eq!(choice.util_percent, Some(44.0));
        // Names without a LUID still surface through the aggregate reading.
        let unnamed = summarize_gpu(&[("weird".to_owned(), 33.0)]);
        let choice = select_gpu("auto", &[], &unnamed);
        assert_eq!(choice.luid, None);
        assert_eq!(choice.util_percent, Some(33.0));
    }
}
