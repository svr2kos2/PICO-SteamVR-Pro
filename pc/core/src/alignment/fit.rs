//! Lab's station fit in metres. Each base supplies one heading and one
//! estimate of the calibration centre in the current Lighthouse frame.
use super::Rigid;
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

fn yaw(angle: f64) -> Rigid {
    let (s, c) = angle.sin_cos();
    Rigid([c, 0., s, 0., 0., 1., 0., 0., -s, 0., c, 0.])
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
    let (mut sin, mut cos) = (0., 0.);
    let mut worst_tilt = ("", 0.);
    for (id, &saved) in anchor_from_station {
        let Some(&now) = live.get(id) else { continue };
        if !saved.valid() || !now.valid() {
            continue;
        }
        let pico_from_base = pico_from_anchor.compose(saved);
        let to_lighthouse = now.compose(pico_from_base.inverse());
        let m = to_lighthouse.0;
        let heading = (m[2] - m[8]).atan2(m[0] + m[10]);
        let tilt = to_lighthouse.distance(yaw(heading)).1;
        if tilt > worst_tilt.1 {
            worst_tilt = (id.as_str(), tilt);
        }

        // Use the full rotation for the centre projection. Discarding
        // pitch/roll at the distant base would also translate the user.
        let estimate = point(to_lighthouse, center);
        for (total, value) in sum.iter_mut().zip(estimate) {
            *total += value;
        }
        let (s, c) = heading.sin_cos();
        sin += s;
        cos += c;
        matches.push((id, heading, estimate));
    }
    let &(first, fallback, _) = matches.first()?;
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
    for (i, &(_, a, p)) in matches.iter().enumerate() {
        for &(_, b, q) in &matches[..i] {
            let dist = (p[0] - q[0]).hypot(p[1] - q[1]).hypot(p[2] - q[2]);
            let (s, c) = (a - b).sin_cos();
            spread = spread.max(dist * 1000.);
            turn = turn.max(s.atan2(c).abs().to_degrees());
        }
    }
    if spread > 35. || turn > 1. {
        warnings.push(format!(
            "各基站推算的校准中心最大相差 {spread:.1} mm，偏航角最大相差 {turn:.2}°。"
        ));
    }
    let heading = if sin.hypot(cos) <= 1e-8 * count as f64 {
        // An undefined circular mean must not amplify floating point
        // noise. BTreeMap keeps the fallback stable across reports.
        warnings.push(format!("基站偏航方向相互抵消，采用 {first} 的偏航角。"));
        fallback
    } else {
        sin.atan2(cos)
    };

    // Invert Lab's PICO-to-Lighthouse fit about the two matched centres.
    let mut delta = yaw(-heading);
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
        assert!(fit.delta.distance(yaw(-0.7)).1 < 1e-9);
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
}
