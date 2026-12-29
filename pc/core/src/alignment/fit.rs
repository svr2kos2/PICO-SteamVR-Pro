//! Each base predicts a calibration centre (metres) and a rotation in the
//! live Lighthouse frame. All axes contribute to the joint rotation.
use super::{Rigid, point_fit};
use std::collections::BTreeMap;

pub(super) struct Fit {
    pub delta: Rigid, // PICO from current Lighthouse
    pub warning: Option<String>,
    pub count: usize,
}

pub(super) fn point(m: Rigid, [x, y, z]: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| {
        let r = i * 4;
        m.0[r] * x + m.0[r + 1] * y + m.0[r + 2] * z + m.0[r + 3]
    })
}

pub(super) fn solve(
    pico_from_anchor: Rigid,
    center_m: [f64; 3],
    anchor_from_station: &BTreeMap<String, Rigid>,
    live: &BTreeMap<String, Rigid>,
) -> Option<Fit> {
    if !pico_from_anchor.valid() || !center_m.into_iter().all(f64::is_finite) {
        return None;
    }
    let center = point(pico_from_anchor, center_m);
    let mut matches = Vec::new();
    let mut sum = [0.; 3];
    let mut worst_tilt = ("", 0.);
    for (id, &saved) in anchor_from_station {
        let Some(&now) = live.get(id) else { continue };
        if !saved.valid() || !now.valid() {
            continue;
        }
        let pico_from_base = pico_from_anchor.compose(saved);
        let to_lighthouse = now.compose(pico_from_base.inverse());
        let m = to_lighthouse.0;
        // Compare transformed +Y with +Y for diagnostics only.
        let tilt = m[1].hypot(m[9]).atan2(m[5]).to_degrees();
        if tilt > worst_tilt.1 {
            worst_tilt = (id.as_str(), tilt);
        }

        // Use the full rotation for the centre projection. Discarding
        // pitch/roll at the distant base would also translate the user.
        let estimate = point(to_lighthouse, center);
        for (total, value) in sum.iter_mut().zip(estimate) {
            *total += value;
        }
        matches.push((id, estimate, to_lighthouse));
    }
    let &(first, _, reference) = matches.first()?;
    let count = matches.len();
    let mean = sum.map(|v| v / count as f64);
    let mut warnings = vec![];
    if worst_tilt.1 > 2. {
        warnings.push(format!(
            "{} 的重力方向偏差为 {:.2}°。",
            worst_tilt.0, worst_tilt.1
        ));
    }
    let mut spread = 0_f64;
    let mut turn = 0_f64;
    for (i, &(_, p, ra)) in matches.iter().enumerate() {
        for &(_, q, rb) in &matches[..i] {
            let dist = (p[0] - q[0]).hypot(p[1] - q[1]).hypot(p[2] - q[2]);
            spread = spread.max(dist * 1000.);
            turn = turn.max(ra.distance(rb).1);
        }
    }
    if spread > 35. || turn > 1. {
        warnings.push(format!(
            "各基站推算的校准中心最大相差 {spread:.1} mm，旋转角最大相差 {turn:.2}°。"
        ));
    }
    // Each Lighthouse-from-PICO matrix contributes its three columns
    // as sources paired with the PICO unit axes. Horn thus projects
    // the mean inverse rotation onto SO(3), with equal station weights.
    let cov = std::array::from_fn(|i| {
        std::array::from_fn(|j| matches.iter().map(|(_, _, r)| r.0[4 * i + j]).sum())
    });
    let (mut delta, gap) = point_fit::rotation(cov)?;
    // Perfectly agreeing rotations have a gap of 4 per station.
    // BTreeMap keeps the fallback stable when the mean is ambiguous.
    if gap <= 4e-8 * count as f64 {
        warnings.push(format!("基站旋转无法唯一确定，采用 {first} 的旋转。"));
        delta = reference.inverse();
        for i in [3, 7, 11] {
            delta.0[i] = 0.;
        }
    }

    let rotated = point(delta, mean);
    for i in 0..3 {
        delta.0[4 * i + 3] = center[i] - rotated[i];
    }
    delta.valid().then(|| Fit {
        delta,
        warning: (!warnings.is_empty()).then(|| warnings.concat()),
        count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yaw(angle: f64) -> Rigid {
        let (s, c) = angle.sin_cos();
        Rigid([c, 0., s, 0., 0., 1., 0., 0., -s, 0., c, 0.])
    }

    fn at(mut m: Rigid, [x, y, z]: [f64; 3]) -> Rigid {
        m.0[3] = x;
        m.0[7] = y;
        m.0[11] = z;
        m
    }

    fn pitch(degrees: f64) -> Rigid {
        let (s, c) = (degrees.to_radians() / 2.).sin_cos();
        Rigid::pose([0., 0., 0., s, 0., 0., c]).unwrap()
    }

    fn near(a: Rigid, b: Rigid) {
        let (distance, angle) = a.distance(b);
        assert!(distance < 1e-9 && angle < 1e-9, "{a:?} vs {b:?}");
    }

    #[test]
    fn restores_a_tilted_anchor_even_with_one_remaining_station() {
        let anchor = at(yaw(-0.7).compose(pitch(30.)), [2., 1., 4.]);
        let saved = BTreeMap::from([
            ("A".into(), at(pitch(-20.), [1., 2., -4.])),
            ("B".into(), at(yaw(1.3).compose(pitch(15.)), [-1., 3., 2.])),
        ]);
        let center = [-0.2, 0.4, 0.3];
        let to_lh = at(yaw(1.4), [1.5, -0.6, 2.2]);
        let mut live = BTreeMap::from([("unrelated".into(), yaw(1.))]);
        assert!(solve(anchor, center, &saved, &live).is_none());
        for (id, &m) in &saved {
            live.insert(id.clone(), to_lh.compose(anchor).compose(m));
            let fit = solve(anchor, center, &saved, &live).unwrap();
            assert_eq!(fit.count, live.len() - 1);
            assert!(fit.warning.is_none());
            near(fit.delta, to_lh.inverse());
        }
    }

    #[test]
    fn preserves_the_center_under_tilt_and_warns_without_rejecting() {
        let center = [0.5, 1.4, -0.3];
        let base = at(yaw(-0.3), [-1., 2., -4.]);
        let tilted = at(yaw(0.7).compose(pitch(5.)), [0.8, -0.3, 2.]);
        let saved = BTreeMap::from([("A".into(), base)]);
        let live = BTreeMap::from([("A".into(), tilted.compose(base))]);
        let fit = solve(yaw(0.), center, &saved, &live).unwrap();
        assert!(fit.warning.unwrap().contains("5.00°"));
        near(fit.delta, tilted.inverse());
        let recovered = point(fit.delta, point(tilted, center));
        for (a, b) in recovered.into_iter().zip(center) {
            assert!((a - b).abs() < 1e-9);
        }
    }

    #[test]
    fn averages_all_center_predictions_and_wraps_heading_across_pi() {
        let saved = BTreeMap::from([("A".into(), yaw(0.)), ("B".into(), yaw(0.))]);
        let h = 179.7_f64.to_radians();
        let mut live = BTreeMap::from([
            ("A".into(), at(yaw(h), [1., 2., 3.])),
            ("B".into(), at(yaw(-h), [1.03, 2., 3.])),
        ]);
        let fit = solve(yaw(0.), [0.; 3], &saved, &live).unwrap();
        assert!(fit.warning.is_none());
        near(fit.delta, at(yaw(std::f64::consts::PI), [1.015, -2., 3.]));
        live.get_mut("B").unwrap().0[3] = 1.09;
        let fit = solve(yaw(0.), [0.; 3], &saved, &live).unwrap();
        assert!(fit.warning.unwrap().contains("90.0 mm"));
        near(fit.delta, at(yaw(std::f64::consts::PI), [1.045, -2., 3.]));
    }

    #[test]
    fn opposing_headings_keep_a_deterministic_reference_and_mean_center() {
        let saved = BTreeMap::from([("A".into(), yaw(0.)), ("B".into(), yaw(0.))]);
        let live = BTreeMap::from([
            (
                "B".into(),
                at(yaw(0.4 + std::f64::consts::PI), [0., 0.02, 0.]),
            ),
            ("A".into(), yaw(0.4)),
        ]);
        let fit = solve(yaw(0.), [0.; 3], &saved, &live).unwrap();
        let warning = fit.warning.unwrap();
        assert!(warning.contains("180.00°") && warning.contains("采用 A"));
        near(fit.delta, at(yaw(-0.4), [0., -0.01, 0.]));
    }

    #[test]
    fn restores_all_axes_with_one_or_multiple_stations() {
        let anchor = at(yaw(0.2).compose(pitch(15.)), [1., 0.5, -2.]);
        let saved = BTreeMap::from([
            ("A".into(), at(pitch(-20.), [1., 2., -4.])),
            ("B".into(), at(yaw(1.3).compose(pitch(15.)), [-1., 3., 2.])),
        ]);
        let center = [0.2, 1.5, -1.3];
        let actual = Rigid::pose([1., -0.5, 2., 0.2, -0.4, 0.8, 0.4]).unwrap();
        let mut live = BTreeMap::new();
        assert!(solve(anchor, center, &saved, &live).is_none());
        for (id, &base) in &saved {
            live.insert(id.clone(), actual.inverse().compose(anchor).compose(base));
            let fit = solve(anchor, center, &saved, &live).unwrap();
            assert_eq!(fit.count, live.len());
            assert!(fit.warning.unwrap().contains("重力方向偏差"));
            near(fit.delta, actual);
        }
    }

    #[test]
    fn averages_rotations_and_projected_centres_and_warns_on_pitch() {
        let saved = BTreeMap::from([("A".into(), yaw(0.)), ("B".into(), yaw(0.))]);
        let center = [1., 2., 3.];
        let mean = yaw(0.7).compose(pitch(15.));
        let station = |tilt, dx| {
            let r = mean.compose(pitch(tilt));
            let p = point(r, center);
            at(r, [dx - p[0], 1. - p[1], 2. - p[2]])
        };
        let live = BTreeMap::from([
            ("A".into(), station(-3., -0.03)),
            ("B".into(), station(3., 0.03)),
        ]);
        let fit = solve(yaw(0.), center, &saved, &live).unwrap();
        let warning = fit.warning.unwrap();
        assert!(warning.contains("60.0 mm") && warning.contains("6.00°"));
        near(fit.delta, station(0., 0.).inverse());
    }

    #[test]
    fn pure_roll_disagreement_warns_even_below_gravity_threshold() {
        let saved = BTreeMap::from([("A".into(), yaw(0.)), ("B".into(), yaw(0.))]);
        let (s, c) = (0.75_f64.to_radians() / 2.).sin_cos();
        let roll = Rigid::pose([0., 0., 0., 0., 0., s, c]).unwrap();
        let live = BTreeMap::from([("A".into(), roll), ("B".into(), roll.inverse())]);
        let fit = solve(yaw(0.), [0.; 3], &saved, &live).unwrap();
        let warning = fit.warning.unwrap();
        assert!(warning.contains("1.50°") && !warning.contains("重力方向偏差"));
        near(fit.delta, yaw(0.));
    }

    #[test]
    fn opposing_rotations_fall_back_to_first_serial_around_mean_centre() {
        let saved = BTreeMap::from([("A".into(), yaw(0.)), ("B".into(), yaw(0.))]);
        let reference = yaw(0.2).compose(pitch(30.));
        let live = BTreeMap::from([
            ("B".into(), at(reference.compose(pitch(180.)), [1., 3., 1.])),
            ("A".into(), at(reference, [1., 1., 1.])),
        ]);
        let fit = solve(yaw(0.), [0.; 3], &saved, &live).unwrap();
        let warning = fit.warning.unwrap();
        assert!(warning.contains("180.00°") && warning.contains("采用 A"));
        near(fit.delta, at(reference, [1., 2., 1.]).inverse());
    }
}
