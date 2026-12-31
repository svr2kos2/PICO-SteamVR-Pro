//! Controller-only ABBA experiment. Keep the stream worker and the XR submission
//! path free of disk I/O. Tick from the local IPC loop even with a hidden tray.
use super::{Controller, Shared, Video, lab, telemetry::Telemetry};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const WARMUP: u32 = 15;
const BLOCK: u32 = 30;
const TOTAL: u32 = WARMUP + 4 * BLOCK;
const STAGES: [&str; 5] = ["预热", "A1 · 基线", "B1 · 实验", "B2 · 实验", "A2 · 基线"];
const SETTLE: Duration = Duration::from_secs(2);

#[derive(Serialize, Default)]
pub struct Progress {
    pub running: bool,
    stage: &'static str,
    remaining_s: u32,
    samples: u32,
    report: Option<String>,
    error: Option<String>,
}

#[derive(Default)]
pub(super) struct Runner {
    progress: Progress,
    active: Option<Run>,
}

struct Run {
    started: Instant,
    switched: Instant,
    revision: u64,
    stage: usize,
    selected: lab::Settings,
    video: Video,
    rows: Vec<Row>,
}

struct Row {
    stage: usize,
    elapsed_ms: u64,
    data: Telemetry,
}

fn condition(stage: usize) -> &'static str {
    match stage {
        2 | 3 => "B",
        _ => "A",
    }
}

impl Controller {
    pub fn benchmark_status(&self) -> &Progress {
        &self.benchmark.progress
    }

    pub fn start_benchmark(&mut self) -> Result<(), String> {
        self.benchmark.start(&self.shared, Instant::now())
    }

    pub fn stop_benchmark(&mut self) {
        self.benchmark.stop(&self.shared, None);
    }

    pub fn tick_benchmark(&mut self) {
        self.benchmark.tick(
            &self.shared,
            Instant::now(),
            &self.path.with_file_name("benchmarks"),
        );
    }
}

impl Runner {
    pub(super) fn require_idle(&self) -> Result<(), String> {
        if self.active.is_some() {
            return Err("请先停止对照测试，再调整实验或画面设置。".into());
        }
        Ok(())
    }

    fn start(&mut self, shared: &Shared, now: Instant) -> Result<(), String> {
        self.require_idle()?;
        let revision = shared
            .telemetry()
            .ok_or("需要串流中的实验版头显回传统计。")?
            .revision;
        let selected = shared.lab();
        if selected.flags == 0 && selected.gaze_steps == 0 && selected.abr == 0 {
            return Err("请先选择要与基线对比的实验。".into());
        }
        let video = shared.video();
        self.active = Some(Run {
            started: now,
            switched: now,
            revision,
            stage: 0,
            selected,
            video,
            rows: Vec::with_capacity(120),
        });
        self.progress = Progress {
            running: true,
            stage: STAGES[0],
            remaining_s: TOTAL,
            ..Progress::default()
        };
        *shared.lab.lock().unwrap() = lab::Settings::default();
        Ok(())
    }

    // Always restore B before writing reports, including the I/O failure case.
    fn stop(&mut self, shared: &Shared, error: Option<&str>) -> Option<Run> {
        let run = self.active.take()?;
        *shared.lab.lock().unwrap() = run.selected;
        self.progress.running = false;
        self.progress.remaining_s = 0;
        self.progress.stage = "已停止";
        self.progress.error = error.map(str::to_owned);
        Some(run)
    }

    fn tick(&mut self, shared: &Shared, now: Instant, root: &Path) {
        let Some(run) = self.active.as_mut() else {
            return;
        };
        let Some(data) = shared.telemetry() else {
            self.stop(shared, Some("串流断开或头显统计过期，对照测试已停止。"));
            return;
        };
        if data.revision < run.revision {
            self.stop(shared, Some("头显统计已重置，对照测试已停止。"));
            return;
        }
        let elapsed = now.duration_since(run.started);
        let seconds = elapsed.as_secs();
        if seconds >= u64::from(TOTAL) {
            let done = self.stop(shared, None).unwrap();
            match done.save(root) {
                Ok(path) => {
                    self.progress.stage = "已完成";
                    self.progress.report = Some(path.to_string_lossy().into_owned());
                }
                Err(error) => self.progress.error = Some(format!("对照测试未生成报告。{error}")),
            }
            return;
        }
        let seconds = seconds as u32;
        self.progress.remaining_s = TOTAL - seconds;
        let stage = if seconds < WARMUP {
            0
        } else {
            1 + ((seconds - WARMUP) / BLOCK) as usize
        };
        if stage != run.stage {
            run.stage = stage;
            run.switched = now;
            self.progress.stage = STAGES[stage];
            *shared.lab.lock().unwrap() = if condition(stage) == "B" {
                run.selected
            } else {
                lab::Settings::default()
            };
        }
        if data.revision == run.revision {
            return;
        }
        run.revision = data.revision;
        // Consume revisions even while settling so a straddling 1 s window
        // cannot be recorded on the next timer tick.
        if stage > 0 && now.duration_since(run.switched) >= SETTLE {
            run.rows.push(Row {
                stage,
                elapsed_ms: elapsed.as_millis() as u64,
                data,
            });
            self.progress.samples += 1;
        }
    }
}

impl Run {
    fn save(&self, root: &Path) -> io::Result<PathBuf> {
        let counts =
            [1, 2, 3, 4].map(|stage| self.rows.iter().filter(|r| r.stage == stage).count());
        if counts.iter().any(|&n| n < 20) {
            return Err(io::Error::other("至少一段的有效统计不足 20 组。"));
        }
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let dir = root.join(format!("{stamp}-{}", std::process::id()));
        fs::create_dir_all(root)?;
        fs::create_dir(&dir)?;
        let mut csv = String::from("elapsed_ms,block,condition");
        // All telemetry members are numeric. Use serde's stable key order to
        // keep the exported schema synchronized with the headset metrics.
        let mut first = true;
        for row in &self.rows {
            let Value::Object(values) = serde_json::to_value(row.data)? else {
                return Err(io::ErrorKind::InvalidData.into());
            };
            if first {
                for key in values.keys() {
                    csv.push(',');
                    csv.push_str(key);
                }
                csv.push('\n');
                first = false;
            }
            csv.push_str(&format!(
                "{},{},{}",
                row.elapsed_ms,
                row.stage,
                condition(row.stage)
            ));
            for value in values.values() {
                csv.push(',');
                csv.push_str(&value.to_string());
            }
            csv.push('\n');
        }
        fs::write(dir.join("samples.csv"), csv)?;
        let mut comparisons = serde_json::Map::new();
        let fields: &[(&str, fn(&Telemetry) -> f32)] = &[
            ("fresh_fps", |d| d.fresh_fps),
            ("reuse_pct", |d| d.reuse_pct),
            ("pose_jitter_pct", |d| d.pose_jitter_pct),
            ("actual_mbps", |d| d.actual_mbps),
            ("send_p95_ms", |d| d.send_p95_ms),
            ("encode_p95_ms", |d| d.encode_p95_ms),
            ("decode_p95_ms", |d| d.decode_p95_ms),
            ("pair_gap_p95_ms", |d| d.pair_gap_p95_ms),
            ("received_gap_p95_ms", |d| d.received_gap_p95_ms),
            ("receive_to_pred_ms", |d| d.receive_to_pred_ms),
            ("pose_to_pred_ms", |d| d.pose_to_pred_ms),
            ("pick_to_pred_ms", |d| d.pick_to_pred_ms),
        ];
        for &(key, value) in fields {
            let [a, b] = ["A", "B"].map(|group| {
                let mut v: Vec<_> = self
                    .rows
                    .iter()
                    .filter(|r| condition(r.stage) == group)
                    .map(|r| value(&r.data))
                    .collect();
                v.sort_unstable_by(f32::total_cmp);
                (v[(v.len() - 1) / 2] + v[v.len() / 2]) / 2.
            });
            comparisons.insert(key.into(), json!({"A":a, "B":b, "B_minus_A":b-a}));
        }
        let summary = dir.join("summary.json");
        fs::write(
            &summary,
            serde_json::to_vec_pretty(&json!({
                "completed_unix_ms": stamp, "order": "ABBA", "warmup_s": WARMUP,
                "block_s": BLOCK, "settle_s": SETTLE.as_secs(), "windows_per_block": counts,
                "video_preferences": self.video, "A": lab::Settings::default(), "B": self.selected,
                "median_of_one_second_windows": comparisons
            }))?,
        )?;
        Ok(summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feedback(shared: &Shared, rev: u64) {
        let baseline = shared.lab() == lab::Settings::default();
        shared.update(|s| {
            s.phase = "streaming";
            s.telemetry = Some(Telemetry {
                revision: rev,
                samples: 90,
                fresh_fps: if baseline { 88. } else { 89. },
                ..Telemetry::default()
            });
            s.telemetry_at = Some(Instant::now());
        });
    }

    fn active() -> (Shared, lab::Settings) {
        let shared = Shared::default();
        let selected = lab::Settings {
            flags: lab::PHASE,
            phase_target_us: -500,
            ..Default::default()
        };
        *shared.lab.lock().unwrap() = selected;
        feedback(&shared, 100);
        (shared, selected)
    }

    #[test]
    fn abba_runs_without_panel_and_records_distinct_settled_windows() {
        let (shared, selected) = active();
        let mut runner = Runner::default();
        let root = std::env::temp_dir().join(format!("psvrp-abba-{}", std::process::id()));
        let start = Instant::now();
        runner.start(&shared, start).unwrap();
        assert!(runner.require_idle().is_err());
        assert!(runner.start(&shared, start).is_err());
        for sec in 0..=135 {
            let now = start + Duration::from_secs(sec);
            feedback(&shared, 100 + sec);
            runner.tick(&shared, now, &root);
            runner.tick(&shared, now + Duration::from_millis(100), &root);
            if sec < 135 {
                assert_eq!(runner.progress.remaining_s, 135 - sec as u32);
                assert_eq!(
                    shared.lab(),
                    if (45..105).contains(&sec) {
                        selected
                    } else {
                        Default::default()
                    }
                );
            }
        }
        assert_eq!(shared.lab(), selected);
        assert!(!runner.progress.running);
        assert_eq!(runner.progress.samples, 112);
        let report = Path::new(runner.progress.report.as_ref().unwrap());
        let json: Value = serde_json::from_slice(&fs::read(report).unwrap()).unwrap();
        assert_eq!(json["windows_per_block"], json!([28, 28, 28, 28]));
        assert_eq!(
            json["median_of_one_second_windows"]["fresh_fps"]["B_minus_A"],
            1.
        );
        let csv = report.with_file_name("samples.csv");
        let raw = fs::read_to_string(&csv).unwrap();
        assert!(raw.starts_with("elapsed_ms,block,condition,"));
        assert_eq!(raw.lines().count(), 113);
        assert!(raw.lines().nth(1).unwrap().starts_with("17000,1,A,"));
        assert!(raw.lines().last().unwrap().starts_with("134000,4,A,"));
        fs::remove_file(report).unwrap();
        fs::remove_file(csv).unwrap();
        fs::remove_dir(report.parent().unwrap()).unwrap();
        let _ = fs::remove_dir(root);
    }

    #[test]
    fn loss_reset_abort_and_insufficient_stats_restore_b() {
        for reason in ["disconnect", "stale", "reset", "abort", "insufficient"] {
            let (shared, selected) = active();
            let start = Instant::now();
            let mut runner = Runner::default();
            runner.start(&shared, start).unwrap();
            assert_eq!(shared.lab(), lab::Settings::default());
            match reason {
                "disconnect" => shared.update(|s| s.phase = "reconnecting"),
                "stale" => shared
                    .update(|s| s.telemetry_at = Some(Instant::now() - Duration::from_secs(3))),
                "reset" => feedback(&shared, 1),
                "abort" => {
                    runner.stop(&shared, None);
                }
                _ => {}
            }
            let seconds = if reason == "insufficient" { 135 } else { 2 };
            runner.tick(
                &shared,
                start + Duration::from_secs(seconds),
                Path::new("."),
            );
            assert_eq!(shared.lab(), selected);
            assert!(runner.require_idle().is_ok());
            assert_eq!(runner.progress.error.is_none(), reason == "abort");
            assert!(runner.progress.report.is_none());
        }
    }

    #[test]
    fn empty_experiment_is_rejected() {
        let (shared, _) = active();
        *shared.lab.lock().unwrap() = lab::Settings::default();
        let mut runner = Runner::default();
        assert!(runner.start(&shared, Instant::now()).is_err());
        assert!(!runner.progress.running);
    }
}
