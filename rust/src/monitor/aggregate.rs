//! GPU utilisation folding (pure logic, no Win32).
//!
//! PDH instantiates `\GPU Engine(*engtype_3D)` per process and engine, with names like
//! `pid_4120_luid_0x00000000_0x0000C1F2_phys_0_eng_0_engtype_3D`. Values of the same
//! engine add up to that engine's busy percentage, and the GPU reading is the busiest
//! engine — summing every instance would report hundreds of percent.

use std::collections::BTreeMap;

/// Engine identity of an instance name: everything from `luid_` on, i.e. without the
/// `pid_<n>_` prefix. Unrecognised names are kept whole rather than dropped.
pub fn engine_key(instance_name: &str) -> &str {
    match instance_name.find("luid_") {
        Some(index) => &instance_name[index..],
        None => instance_name,
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn instance(pid: u32, engine: u32, value: f64) -> (String, f64) {
        (
            format!("pid_{pid}_luid_0x00000000_0x0000C1F2_phys_0_eng_{engine}_engtype_3D"),
            value,
        )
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
}
