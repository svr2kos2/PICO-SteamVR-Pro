//! Measure a static, unit-scale external offset at the selected device.
use super::{Rigid, point_fit, rooms::ID};

const WINDOW: usize = 4;

#[derive(Default, Clone)]
pub(super) struct Measurement {
    poses: Vec<(Rigid, Rigid)>,
}

fn exceeds(a: Rigid, b: Rigid, metres: f64, degrees: f64) -> bool {
    let (m, deg) = a.distance(b);
    m > metres || deg > degrees
}

impl Measurement {
    pub(super) fn observe(&mut self, corrected: Rigid, display: Rigid) -> Option<Rigid> {
        if !corrected.valid() || !display.valid() {
            self.poses.clear();
            return None;
        }
        if self.poses.len() == WINDOW {
            self.poses.remove(0);
        }
        // Compare predictions at the device. Minute angular noise can cause
        // a large change in translation at a distant tracking origin.
        let external = display.compose(corrected.inverse());
        if self.poses.iter().any(|&(a, b)| {
            exceeds(corrected, a, 0.004, 0.4)
                || exceeds(display, b, 0.004, 0.4)
                || exceeds(external.compose(a), b, 0.002, 0.15)
        }) {
            self.poses.clear();
        }
        self.poses.push((corrected, display));
        if self.poses.len() < WINDOW {
            return None;
        }

        // Pair the axes of each pose, then align the two mean positions.
        let mut cov = [[0.; 3]; 3];
        let (mut source, mut target) = (ID, ID);
        for &(a, b) in &self.poses {
            let inverse = a.compose(b.inverse());
            for (i, row) in cov.iter_mut().enumerate() {
                for (j, entry) in row.iter_mut().enumerate() {
                    *entry += inverse.0[4 * i + j];
                }
                let t = 4 * i + 3;
                source.0[t] += a.0[t] / WINDOW as f64;
                target.0[t] += b.0[t] / WINDOW as f64;
            }
        }
        let (rotation, _) = point_fit::rotation(cov)?;
        let aligned = target.compose(rotation);
        if !exceeds(aligned, source, 0.001, 0.05) {
            return Some(ID);
        }
        let offset = aligned.compose(source.inverse());
        offset.valid().then_some(offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(x: f64, degrees: f64) -> Rigid {
        let (s, c) = (degrees.to_radians() * 0.5).sin_cos();
        Rigid::pose([x, 0., 0., 0., s, 0., c]).unwrap()
    }

    #[test]
    fn recovers_external_rotation_and_large_translation_with_prediction_noise() {
        let expected = Rigid::pose([-5., 2., 4., 0.2, -0.4, 0.8, 0.4]).unwrap();
        let device = pose(8., 31.);
        let mut m = Measurement::default();
        for (i, sign) in [-1., 1., -1., 1.].into_iter().enumerate() {
            let display = expected
                .compose(device)
                .compose(pose(sign * 0.0005, sign * 0.06));
            let result = m.observe(device, display);
            if i < 3 {
                assert!(result.is_none());
            } else {
                assert!(!exceeds(result.unwrap(), expected, 1e-9, 1e-9));
            }
        }
    }

    #[test]
    fn snaps_only_negligible_offsets_at_the_device() {
        let device = pose(8., 31.);
        for (dx, deg, identity) in [(0.0007, 0.04, true), (0.0015, 0., false), (0., 0.08, false)] {
            let mut m = Measurement::default();
            let mut result = None;
            for sign in [-1., 1., -1., 1.] {
                let display = device.compose(pose(dx + sign * 0.0002, deg + sign * 0.02));
                result = m.observe(device, display);
            }
            assert_eq!(result.unwrap() == ID, identity);
        }
    }

    #[test]
    fn movement_and_inconsistent_prediction_restart_the_window() {
        for (a, b) in [
            (pose(0.005, 0.), pose(0.005, 0.)),
            (pose(0., 0.5), pose(0., 0.5)),
            (ID, pose(0.003, 0.)),
            (ID, pose(0., 0.2)),
            (ID, Rigid([0.; 12])),
        ] {
            let mut m = Measurement::default();
            for _ in 0..3 {
                assert!(m.observe(ID, ID).is_none());
            }
            assert!(m.observe(a, b).is_none());
            for _ in 0..3 {
                assert!(m.observe(ID, ID).is_none());
            }
            assert_eq!(m.observe(ID, ID), Some(ID));
        }
    }
}
