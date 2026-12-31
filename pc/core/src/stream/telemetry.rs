//! PSPY/Z telemetry. All headset deltas use CLOCK_MONOTONIC. The PC clock
//! only measures host work; no unsynchronised cross-machine subtraction.
use serde::Serialize;
use std::{
    io::{self, Read},
    net::TcpStream,
    os::windows::io::AsRawSocket,
    ptr,
    time::{Duration, Instant},
};

use windows_sys::Win32::Networking::WinSock::{SIO_TCP_INFO, TCP_INFO_v0, WSAIoctl};

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Telemetry {
    /// Advances once per completed interval (~1 s), reset on reconnect.
    pub revision: u64,
    pub samples: u32,
    pub phase_samples: u32,
    pub opaque_pct: f32,
    pub actual_mbps: f32,
    pub send_p95_ms: f32,
    /// Windows TCP snapshot. Excludes separate audio sockets.
    pub tcp_rtt_ms: Option<f32>,
    /// Bytes retransmitted since the preceding successful reporting interval.
    pub tcp_retrans_bytes: Option<u32>,
    pub tcp_in_flight: Option<u32>,
    pub encode_p95_ms: f32,
    pub fresh_fps: f32,
    pub xr_fps: f32,
    pub reuse_pct: f32,
    pub pose_jitter_pct: f32,
    pub decode_left_ms: f32,
    pub decode_right_ms: f32,
    pub decode_p95_ms: f32,
    /// P95 of the absolute difference between the two output callbacks.
    pub pair_gap_p95_ms: f32,
    /// P95 newer decoder inputs at the later eye's output.
    pub backlog: f32,
    pub received_gap_p95_ms: f32,
    pub receive_to_pred_ms: f32,
    pub receive_to_pred_p95_ms: f32,
    pub pose_to_pred_p95_ms: f32,
    pub pick_to_pred_ms: f32,
    pub pose_to_pred_ms: f32,
    /// Median signed pair arrival vs xrWaitFrame, wrapped to ±half a 90 Hz period.
    /// Positive = late. Check phase_samples and phase_spread_us before use.
    pub phase_us: f32,
    /// P90 absolute circular distance from phase_us.
    pub phase_spread_us: f32,
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Sample {
    flags: u32,
    id: u64,
    pose: u64,
    display: u64,
    wake: u64,
    picked: u64,
    arrival: u64,
    received: u64,
    left_us: u32,
    right_us: u32,
    backlog: u32,
    sequence: u32,
    skew_us: u32,
}

impl Sample {
    pub(super) fn read(input: &mut impl Read) -> io::Result<Self> {
        let mut p = [0u8; 84];
        input.read_exact(&mut p[4..])?;
        let word = |i: usize| u32::from_be_bytes(p[i..i + 4].try_into().unwrap());
        let wide = |i: usize| u64::from_be_bytes(p[i..i + 8].try_into().unwrap());
        let row = Self {
            flags: word(4),
            id: wide(8),
            pose: wide(16),
            display: wide(24),
            wake: wide(32),
            picked: wide(40),
            arrival: wide(48),
            received: wide(56),
            left_us: word(64),
            right_us: word(68),
            backlog: word(72),
            sequence: word(76),
            skew_us: word(80),
        };
        if row.flags > 15
            || row.id == 0
            || row.display == 0
            || row.wake == 0
            || row.picked < row.wake
            || row.arrival > row.picked
            || row.received == 0
            || row.received > row.picked
            || row.backlog > 64
            || row.left_us.max(row.right_us) > 65_000_000
            || row.display.abs_diff(row.wake) > 1_000_000_000
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(row)
    }
}

const MAX_SAMPLES: usize = 192;
const PERIOD_NS: u64 = 11_111_111;

/// Owned by the TCP receiver, reset on every connection including resumes.
#[derive(Default)]
pub(super) struct TcpStats {
    last_retrans: Option<u32>,
}

impl TcpStats {
    pub(super) fn sample(&mut self, socket: &TcpStream, report: &mut Telemetry) {
        let version = 0u32;
        let mut info = TCP_INFO_v0::default();
        let mut returned = 0u32;
        let size = size_of::<TCP_INFO_v0>() as u32;
        // SAFETY: synchronous ioctl on a borrowed live socket. Input and output
        // point to distinct stack values of the advertised types and sizes.
        let rc = unsafe {
            WSAIoctl(
                socket.as_raw_socket() as _,
                SIO_TCP_INFO,
                ptr::from_ref(&version).cast(),
                size_of::<u32>() as u32,
                ptr::from_mut(&mut info).cast(),
                size,
                &mut returned,
                ptr::null_mut(),
                None,
            )
        };
        self.apply((rc == 0 && returned == size).then_some(info), report);
    }

    fn apply(&mut self, info: Option<TCP_INFO_v0>, report: &mut Telemetry) {
        report.tcp_rtt_ms = info.map(|i| i.RttUs as f32 / 1000.);
        report.tcp_in_flight = info.map(|i| i.BytesInFlight);
        let retrans = info.map(|i| i.BytesRetrans);
        // BytesRetrans is a per-connection ULONG. Do not bridge an unavailable
        // interval or treat the first cumulative counter as an interval delta.
        report.tcp_retrans_bytes = retrans
            .zip(self.last_retrans)
            .map(|(now, prev)| now.wrapping_sub(prev));
        self.last_retrans = retrans;
    }
}

#[derive(Default)]
pub(super) struct Host {
    since: Option<Instant>,
    bytes: u64,
    encode: Vec<f32>,
    send: Vec<f32>,
}

impl Host {
    pub(super) fn record(&mut self, began: Instant, bytes: usize, encode_us: u32, send: Duration) {
        if self.send.len() >= MAX_SAMPLES {
            *self = Self::default();
        }
        self.since.get_or_insert(began);
        self.bytes += bytes as u64;
        self.encode.push(encode_us as f32 * 0.001);
        self.send.push(send.as_secs_f32() * 1000.);
    }

    pub(super) fn finish(&mut self, t: &mut Telemetry, now: Instant) {
        if let Some(start) = self.since {
            let seconds = now.saturating_duration_since(start).as_secs_f32();
            if seconds > 0. {
                t.actual_mbps = self.bytes as f32 * 8e-6 / seconds;
            }
        }
        t.send_p95_ms = percentile(&mut self.send, 95);
        t.encode_p95_ms = percentile(&mut self.encode, 95);
        self.since = Some(now);
        self.send.clear();
        self.encode.clear();
        self.bytes = 0;
    }
}

fn percentile(values: &mut [f32], pct: usize) -> f32 {
    if values.is_empty() {
        return 0.;
    }
    values.sort_unstable_by(f32::total_cmp);
    values[(values.len() * pct).div_ceil(100) - 1]
}

fn wrap_us(us: f32) -> f32 {
    const P: f32 = 1e6 / 90.;
    (us + P / 2.).rem_euclid(P) - P / 2.
}

// Unwrap near the circular mean first so observations straddling the
// half-period boundary cannot falsely look like a tight cluster at zero.
fn phase(values: &mut [f32]) -> (f32, f32) {
    let rad = std::f32::consts::TAU * 90e-6;
    let (mut x, mut y) = (0., 0.);
    for &v in values.iter() {
        let (s, c) = (v * rad).sin_cos();
        x += c;
        y += s;
    }
    let center = y.atan2(x) / rad;
    for v in values.iter_mut() {
        *v = wrap_us(*v - center);
    }
    let offset = percentile(values, 50);
    for v in values.iter_mut() {
        *v = wrap_us(*v - offset).abs();
    }
    (wrap_us(center + offset), percentile(values, 90))
}

#[derive(Default)]
pub(super) struct Window {
    revision: u64,
    start: Option<Sample>,
    rows: Vec<Sample>,
    discard_through: u64,
}

pub(super) enum Feedback {
    Pending,
    Discontinuity,
    Complete(Telemetry),
}

impl Window {
    /// RDY1 and XTM1 share a socket but have different writers. A delayed
    /// report from the old decoder must never seed the new interval.
    pub(super) fn resized(&mut self, last_sent: u64) {
        self.discard_through = last_sent;
        self.start = None;
        self.rows.clear();
        self.revision += 1;
    }

    pub(super) fn push(&mut self, row: Sample) -> Feedback {
        if row.id <= self.discard_through {
            return Feedback::Pending;
        }
        let Some(first) = self.start else {
            self.start = Some(row);
            return Feedback::Pending;
        };
        let prev = self.rows.last().unwrap_or(&first);
        if row.sequence != prev.sequence.wrapping_add(1)
            || row.display <= prev.display
            || row.display - prev.display > 250_000_000
            || row.id < prev.id
            || self.rows.len() >= MAX_SAMPLES
        {
            self.start = Some(row);
            self.rows.clear();
            // A skipped revision also disarms controllers that missed the gap.
            self.revision += 1;
            return Feedback::Discontinuity;
        }
        self.rows.push(row);
        let elapsed = row.display - first.display;
        if elapsed < 995_000_000 {
            return Feedback::Pending;
        }
        self.revision += 1;
        let mut result = Telemetry {
            revision: self.revision,
            samples: self.rows.len() as u32,
            ..Telemetry::default()
        };
        let mut left = Vec::new();
        let mut right = Vec::new();
        let mut slow = Vec::new();
        let mut skew = Vec::new();
        let mut backlog = Vec::new();
        let mut gaps = Vec::new();
        let mut received = Vec::new();
        let mut pose = Vec::new();
        let mut picked = Vec::new();
        let mut phases = Vec::new();
        let mut jitters = 0;
        let mut steps = 0;
        let mut prev = first;
        let delta_ms = |a: u64, b: u64| (i128::from(a) - i128::from(b)) as f32 * 1e-6;
        for &r in &self.rows {
            let period = r.display - prev.display;
            if r.pose > 0 && prev.pose > 0 {
                steps += 1;
                if (i128::from(r.pose) - i128::from(prev.pose) - i128::from(period)).unsigned_abs()
                    > u128::from(PERIOD_NS / 2)
                {
                    jitters += 1;
                }
            }
            if r.flags & 1 != 0 {
                left.push(r.left_us as f32 / 1000.);
                right.push(r.right_us as f32 / 1000.);
                slow.push(r.left_us.max(r.right_us) as f32 / 1000.);
                skew.push(r.skew_us as f32 / 1000.);
                backlog.push(r.backlog as f32);
                if r.received > prev.received {
                    gaps.push(delta_ms(r.received, prev.received));
                }
                received.push(delta_ms(r.display, r.received));
                if r.pose > 0 {
                    pose.push(delta_ms(r.display, r.pose));
                }
                picked.push(delta_ms(r.display, r.picked));
                // Focused, fresh, no observed fence stall, ordinary 90 Hz tick.
                if r.flags & 7 == 3
                    && r.arrival > 0
                    && r.arrival.abs_diff(r.wake) < PERIOD_NS * 2
                    && period.abs_diff(PERIOD_NS) <= 500_000
                {
                    phases.push(wrap_us(delta_ms(r.arrival, r.wake) * 1000.));
                }
            }
            prev = r;
        }
        let seconds = elapsed as f32 * 1e-9;
        result.xr_fps = result.samples as f32 / seconds;
        result.fresh_fps = left.len() as f32 / seconds;
        result.reuse_pct =
            100. * (result.samples - left.len() as u32) as f32 / result.samples as f32;
        result.pose_jitter_pct = 100. * jitters as f32 / steps.max(1) as f32;
        result.decode_left_ms = percentile(&mut left, 50);
        result.decode_right_ms = percentile(&mut right, 50);
        result.decode_p95_ms = percentile(&mut slow, 95);
        result.pair_gap_p95_ms = percentile(&mut skew, 95);
        result.backlog = percentile(&mut backlog, 95);
        result.received_gap_p95_ms = percentile(&mut gaps, 95);
        result.receive_to_pred_p95_ms = percentile(&mut received, 95);
        result.pose_to_pred_p95_ms = percentile(&mut pose, 95);
        result.receive_to_pred_ms = percentile(&mut received, 50);
        result.pose_to_pred_ms = percentile(&mut pose, 50);
        result.pick_to_pred_ms = percentile(&mut picked, 50);
        let opaque = self.rows.iter().filter(|r| r.flags & 8 != 0).count();
        result.opaque_pct = opaque as f32 * 100. / result.samples as f32;
        result.phase_samples = phases.len() as u32;
        (result.phase_us, result.phase_spread_us) = phase(&mut phases);
        self.start = Some(row);
        self.rows.clear();
        Feedback::Complete(result)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{HeadsetPacket, Shared};
    use super::*;

    fn sample(i: u32) -> Sample {
        let wake = 1_000_000_000 + u64::from(i) * PERIOD_NS;
        Sample {
            flags: 3,
            id: u64::from(i) + 1,
            sequence: i,
            pose: wake - 55_000_000,
            display: wake + 22_000_000,
            wake,
            picked: wake + 1_500_000,
            arrival: wake - 500_000,
            received: wake - 11_000_000,
            left_us: 6_000,
            right_us: 8_000,
            skew_us: 3_500,
            backlog: 1,
        }
    }

    #[test]
    fn wire_is_big_endian_and_aligned() {
        let r = sample(10);
        let mut bytes = Vec::from(*b"XTM1");
        bytes.extend(r.flags.to_be_bytes());
        for n in [
            r.id, r.pose, r.display, r.wake, r.picked, r.arrival, r.received,
        ] {
            bytes.extend(n.to_be_bytes());
        }
        for n in [r.left_us, r.right_us, r.backlog, r.sequence, r.skew_us] {
            bytes.extend(n.to_be_bytes());
        }
        assert_eq!(bytes.len(), 84);
        assert!(HeadsetPacket::read(&mut &bytes[..83]).is_err());
        bytes.extend(b"RDY1\x00\x00\x10\x00");
        let mut input = &bytes[..];
        let HeadsetPacket::Timing(parsed) = HeadsetPacket::read(&mut input).unwrap() else {
            panic!()
        };
        assert_eq!(
            (
                parsed.sequence,
                parsed.flags,
                parsed.display,
                parsed.right_us,
                parsed.skew_us
            ),
            (10, 3, r.display, 8000, 3500)
        );
        assert!(matches!(
            HeadsetPacket::read(&mut input).unwrap(),
            HeadsetPacket::Ready(4096)
        ));
        bytes[75] = 65;
        assert!(HeadsetPacket::read(&mut &bytes[..]).is_err());
        bytes[75] = 0;
        bytes[7] = 16;
        assert!(HeadsetPacket::read(&mut &bytes[..]).is_err());
    }

    #[test]
    fn phase_wrap_is_not_a_cluster_at_zero() {
        let (middle, deviation) = phase(&mut [-5500., 5500., 5490., -5490., 5499.]);
        assert!(middle.abs() > 5400. && deviation < 150.);
        let (middle, deviation) = phase(&mut [-4500., -2500., 0., 2500., 4500.]);
        assert!(middle.is_finite() && deviation > 3000.);
    }

    #[test]
    fn every_submission_counts_but_only_fresh_pairs_affect_decode() {
        let mut w = Window::default();
        let mut t = Feedback::Pending;
        for i in 0..=90 {
            let mut r = sample(i);
            if i % 3 == 2 {
                r.flags = 2;
                r.id -= 1;
                r.pose -= PERIOD_NS;
                r.received -= PERIOD_NS;
                r.right_us = 99_999;
            }
            if i > 45 {
                r.flags |= 8;
            }
            if i == 1 {
                r.flags |= 4;
            }
            t = w.push(r);
        }
        let Feedback::Complete(t) = t else { panic!() };
        assert_eq!(t.opaque_pct, 50.);
        assert_eq!((t.revision, t.samples, t.phase_samples), (1, 90, 59));
        assert!((t.fresh_fps - 60.).abs() < 0.01 && (t.xr_fps - 90.).abs() < 0.01);
        assert!(
            (t.reuse_pct - 100. / 3.).abs() < 0.01 && (t.pose_jitter_pct - 200. / 3.).abs() < 0.01
        );
        assert_eq!(
            (t.decode_p95_ms, t.pair_gap_p95_ms, t.backlog),
            (8., 3.5, 1.)
        );
        assert_eq!(
            (t.receive_to_pred_ms, t.pick_to_pred_ms, t.pose_to_pred_ms),
            (33., 20.5, 77.)
        );
        assert!((t.phase_us + 500.).abs() < 0.1 && t.phase_spread_us < 0.1);
        assert!(matches!(w.push(sample(92)), Feedback::Discontinuity));
        for i in 93..182 {
            assert!(matches!(w.push(sample(i)), Feedback::Pending));
        }
        assert!(matches!(
            w.push(sample(182)),
            Feedback::Complete(Telemetry { revision: 3, .. })
        ));
    }

    #[test]
    fn decoder_change_excludes_old_reports_even_when_their_sequence_is_contiguous() {
        let mut w = Window::default();
        for i in 0..90 {
            assert!(matches!(w.push(sample(i)), Feedback::Pending));
        }
        w.resized(sample(94).id);
        for i in 90..185 {
            assert!(matches!(w.push(sample(i)), Feedback::Pending));
        }
        assert!(matches!(
            w.push(sample(185)),
            Feedback::Complete(Telemetry {
                revision: 2,
                samples: 90,
                ..
            })
        ));
    }

    #[test]
    fn tcp_counters_wrap_and_restart_after_an_unavailable_interval() {
        let mut stats = TcpStats::default();
        let mut report = Telemetry::default();
        let info = |bytes| {
            Some(TCP_INFO_v0 {
                BytesRetrans: bytes,
                RttUs: 1250,
                BytesInFlight: 4096,
                ..Default::default()
            })
        };
        stats.apply(info(u32::MAX - 1), &mut report);
        assert_eq!(report.tcp_retrans_bytes, None);
        assert_eq!(report.tcp_rtt_ms, Some(1.25));
        assert_eq!(report.tcp_in_flight, Some(4096));
        stats.apply(info(3), &mut report);
        assert_eq!(report.tcp_retrans_bytes, Some(5));
        stats.apply(None, &mut report);
        assert!(report.tcp_rtt_ms.is_none() && report.tcp_in_flight.is_none());
        assert_eq!(report.tcp_retrans_bytes, None);
        stats.apply(info(12), &mut report);
        assert_eq!(report.tcp_retrans_bytes, None);
        stats.apply(info(12), &mut report);
        assert_eq!(report.tcp_retrans_bytes, Some(0));
    }

    #[test]
    fn tcp_info_on_win10_loopback() -> io::Result<()> {
        use std::{
            io::Write,
            net::{Ipv4Addr, TcpListener},
        };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let mut peer = TcpStream::connect(listener.local_addr()?)?;
        let (mut sender, _) = listener.accept()?;
        let reader = sender.try_clone()?;
        let mut stats = TcpStats::default();
        let mut report = Telemetry::default();
        for i in 0..2 {
            sender.write_all(b"ping")?;
            peer.read_exact(&mut [0; 4])?;
            stats.sample(&reader, &mut report);
            assert!(report.tcp_rtt_ms.is_some_and(f32::is_finite));
            assert!(report.tcp_in_flight.is_some());
            assert_eq!(report.tcp_retrans_bytes.is_some(), i != 0);
        }
        Ok(())
    }

    #[test]
    fn host_reports_and_expiry_do_not_leak_between_sessions() {
        let mut host = Host::default();
        let start = Instant::now();
        for i in 0..90 {
            host.record(
                start,
                500_000,
                2500,
                Duration::from_millis(if i == 0 { 40 } else { 2 }),
            );
        }
        let mut t = Telemetry::default();
        host.finish(&mut t, start + Duration::from_secs(1));
        assert_eq!(
            (t.send_p95_ms, t.encode_p95_ms, t.actual_mbps),
            (2., 2.5, 360.)
        );
        let shared = Shared::default();
        shared.update(|s| {
            s.telemetry = Some(t);
            s.telemetry_at = Some(start);
        });
        assert!(shared.telemetry().is_none());
        shared.update(|s| s.phase = "streaming");
        assert!(shared.telemetry().is_some());
        shared.update(|s| s.telemetry_at = Some(start - Duration::from_secs(3)));
        assert!(shared.telemetry().is_none());
    }
}
