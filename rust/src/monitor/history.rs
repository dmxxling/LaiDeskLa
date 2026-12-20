//! v2.10.25: lightweight in-memory monitor history for the detail popups.
//!
//! Every monitor refresh (one published [`Snapshot`]) pushes one
//! [`MonitorSample`] into a fixed-size ring buffer, so the CPU / GPU / disk
//! detail popups can draw a real-time temperature curve of roughly the last
//! minute (60 samples) without keeping every frame. Missing sensors are stored
//! as `None` and never turned into fake numbers.

use std::collections::VecDeque;

use crate::monitor::model::Snapshot;

/// Number of samples kept (≈ 60 s at the default 1 s refresh interval).
pub const HISTORY_CAPACITY: usize = 60;

/// One history sample. Every reading is optional: an unavailable sensor stays
/// `None` and the chart simply does not draw a point for it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MonitorSample {
    pub cpu_temp_c: Option<f32>,
    pub gpu_temp_c: Option<f32>,
    pub disk_temp_c: Option<f32>,
    pub cpu_percent: Option<f32>,
    pub gpu_percent: Option<f32>,
}

impl MonitorSample {
    /// Builds one sample from a published snapshot: CPU temperature, the
    /// followed GPU's temperature, the primary disk's temperature, and the CPU
    /// / GPU utilisation (used when a temperature sensor is missing).
    pub fn from_snapshot(snapshot: &Snapshot) -> Self {
        let finite = |value: Option<f64>| -> Option<f32> {
            value
                .filter(|number| number.is_finite())
                .map(|number| number as f32)
        };
        Self {
            cpu_temp_c: finite(snapshot.cpu_temp_c.map(f64::from)),
            gpu_temp_c: finite(snapshot.gpu.temp_c.map(f64::from)),
            disk_temp_c: finite(snapshot.primary_disk().and_then(|disk| disk.temp_c).map(f64::from)),
            cpu_percent: finite(snapshot.cpu_percent),
            gpu_percent: finite(snapshot.gpu.util_percent),
        }
    }
}

/// Fixed-capacity ring buffer of [`MonitorSample`]s (oldest first).
#[derive(Clone, Debug, PartialEq)]
pub struct History {
    capacity: usize,
    samples: VecDeque<MonitorSample>,
}

impl History {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            capacity,
            samples: VecDeque::with_capacity(capacity),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Appends one sample, dropping the oldest once the capacity is reached.
    pub fn push(&mut self, sample: MonitorSample) {
        while self.samples.len() >= self.capacity {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
    }

    pub fn samples(&self) -> &VecDeque<MonitorSample> {
        &self.samples
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }

    fn series(&self, mut pick: impl FnMut(&MonitorSample) -> Option<f32>) -> Vec<Option<f32>> {
        self.samples.iter().map(|sample| pick(sample)).collect()
    }

    pub fn cpu_temps(&self) -> Vec<Option<f32>> {
        self.series(|sample| sample.cpu_temp_c)
    }

    pub fn gpu_temps(&self) -> Vec<Option<f32>> {
        self.series(|sample| sample.gpu_temp_c)
    }

    pub fn disk_temps(&self) -> Vec<Option<f32>> {
        self.series(|sample| sample.disk_temp_c)
    }

    pub fn cpu_usage(&self) -> Vec<Option<f32>> {
        self.series(|sample| sample.cpu_percent)
    }

    pub fn gpu_usage(&self) -> Vec<Option<f32>> {
        self.series(|sample| sample.gpu_percent)
    }
}

impl Default for History {
    fn default() -> Self {
        Self::new(HISTORY_CAPACITY)
    }
}

/// Summary of one optional-valued series: valid (finite) point count, the
/// latest valid reading and its min / max. All `None` when no valid sample
/// exists — callers show the friendly “暂无温度读数” placeholder instead.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SeriesStats {
    pub slots: usize,
    pub valid: usize,
    pub latest: Option<f32>,
    pub min: Option<f32>,
    pub max: Option<f32>,
}

pub fn series_stats(values: &[Option<f32>]) -> SeriesStats {
    let mut stats = SeriesStats {
        slots: values.len(),
        ..Default::default()
    };
    for value in values.iter().flatten().copied() {
        if !value.is_finite() {
            continue;
        }
        stats.valid += 1;
        stats.latest = Some(value);
        stats.min = Some(stats.min.map_or(value, |current| current.min(value)));
        stats.max = Some(stats.max.map_or(value, |current| current.max(value)));
    }
    stats
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::model::{Gpu, Volume};

    fn sample(cpu: Option<f32>, gpu: Option<f32>, disk: Option<f32>) -> MonitorSample {
        MonitorSample {
            cpu_temp_c: cpu,
            gpu_temp_c: gpu,
            disk_temp_c: disk,
            cpu_percent: Some(12.0),
            gpu_percent: Some(23.0),
        }
    }

    #[test]
    fn ring_keeps_only_the_latest_capacity_samples_in_order() {
        let mut history = History::new(3);
        for value in 1..=5 {
            history.push(sample(Some(value as f32), None, None));
        }
        assert_eq!(history.len(), 3);
        assert_eq!(history.capacity(), 3);
        assert_eq!(history.cpu_temps(), vec![Some(3.0), Some(4.0), Some(5.0)]);
        assert!(history.gpu_temps().iter().all(Option::is_none));
        history.clear();
        assert!(history.is_empty());
    }

    #[test]
    fn default_history_holds_sixty_samples() {
        let mut history = History::default();
        assert_eq!(history.capacity(), HISTORY_CAPACITY);
        assert_eq!(HISTORY_CAPACITY, 60);
        for index in 0..75 {
            history.push(MonitorSample {
                cpu_percent: Some(index as f32),
                ..Default::default()
            });
        }
        assert_eq!(history.len(), 60);
        assert_eq!(history.cpu_usage().first().copied().flatten(), Some(15.0));
        assert_eq!(history.cpu_usage().last().copied().flatten(), Some(74.0));
    }

    #[test]
    fn sample_from_snapshot_reads_temps_and_usage_and_keeps_gaps() {
        let snapshot = Snapshot {
            cpu_percent: Some(37.5),
            cpu_temp_c: Some(54),
            gpu: Gpu {
                util_percent: Some(23.0),
                temp_c: Some(56),
                ..Default::default()
            },
            disks: vec![
                Volume {
                    mount: "D:\\".to_owned(),
                    primary: false,
                    temp_c: Some(30),
                    ..Default::default()
                },
                Volume {
                    mount: "C:\\".to_owned(),
                    primary: true,
                    temp_c: Some(45),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let sample = MonitorSample::from_snapshot(&snapshot);
        assert_eq!(sample.cpu_temp_c, Some(54.0));
        assert_eq!(sample.gpu_temp_c, Some(56.0));
        assert_eq!(sample.disk_temp_c, Some(45.0), "primary disk follows C:");
        assert_eq!(sample.cpu_percent, Some(37.5));
        assert_eq!(sample.gpu_percent, Some(23.0));
        // Missing sensors stay None (no fabricated 0 °C).
        let empty = MonitorSample::from_snapshot(&Snapshot::default());
        assert_eq!(empty, MonitorSample::default());
    }

    #[test]
    fn series_stats_ignore_missing_and_non_finite_values() {
        let values = [None, Some(50.0), Some(f32::NAN), Some(44.0), None, Some(61.0)];
        let stats = series_stats(&values);
        assert_eq!(stats.slots, 6);
        assert_eq!(stats.valid, 3);
        assert_eq!(stats.latest, Some(61.0));
        assert_eq!(stats.min, Some(44.0));
        assert_eq!(stats.max, Some(61.0));
        let none = series_stats(&[None, None]);
        assert_eq!(none.valid, 0);
        assert_eq!(none.latest, None);
        assert_eq!(none.min, None);
        assert_eq!(none.max, None);
    }
}
