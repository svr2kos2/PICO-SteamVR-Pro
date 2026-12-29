use super::*;

const MAX_METRES: f64 = 0.05;
const MAX_DEGREES: f64 = 3.;

#[derive(Default)]
pub(super) struct Selection {
    pub candidate: Option<(Key, Rigid)>,
    pub sources: Vec<String>,
    pub conflict: bool,
}

// Each anchor is an independent rigid fit. Compare the fits only after all
// their corresponding stations have been expressed in the same live frame.
pub(super) fn compare<'a>(
    find: impl Fn(Key) -> Option<&'a Profile>,
    report: &Report,
    space: &Space,
    s: &mut Status,
    active: Option<(Key, Rigid)>,
) -> Selection {
    let mut selection = Selection::default();
    let mut candidates = vec![];
    for &(key, pose) in &report.visible {
        let Some(p) = find(key) else { continue };
        let observed = comparison::compare(&p.stations, space, &s.stations);
        s.checks.push((key, Arc::new(observed.check)));
        if let Some(warning) = observed.layout_warning {
            s.warnings.push((key, warning));
        }
        if space.universe <= 1 {
            continue;
        }
        if let Some(fit) = fit::solve(pose, p.center_m, &p.stations, &space.reported) {
            if let Some(warning) = fit.warning {
                s.warnings.push((key, warning));
            }
            candidates.push((key, fit.delta, fit.count));
        }
    }
    let mut worst = vec![None; candidates.len()];
    for (i, &(_, a, _)) in candidates.iter().enumerate() {
        for (j, &(_, b, _)) in candidates[..i].iter().enumerate() {
            let (m, r) = a.distance(b);
            s.position_error_mm = Some(s.position_error_mm.unwrap_or_default().max(1000. * m));
            s.angle_error_deg = Some(s.angle_error_deg.unwrap_or_default().max(r));
            if m > MAX_METRES || r > MAX_DEGREES {
                let severity = (m / MAX_METRES).max(r / MAX_DEGREES);
                for (index, other) in [(i, j), (j, i)] {
                    if worst[index].is_none_or(|(score, _, _, _)| severity > score) {
                        worst[index] = Some((severity, candidates[other].0, 1000. * m, r));
                    }
                }
                selection.conflict = true;
            }
        }
    }
    for (&(key, _, _), conflict) in candidates.iter().zip(worst) {
        if let Some((_, other, mm, deg)) = conflict {
            let name = find(other)
                .map(|p| p.name.as_str())
                .filter(|n| !n.is_empty());
            let label = name.map_or_else(|| other.short(), |n| format!("「{n}」"));
            s.warnings.push((
                key,
                format!("与锚点{label}的对齐结果相差 {mm:.1} mm / {deg:.2}°，请核对校准。"),
            ));
        }
    }

    // Warnings never remove a usable fit. Keep the current anchor even
    // when another becomes visible. A temporarily missing measurement is
    // never mixed into the pairwise diagnostics or used for a cold start.
    if let Some((key, delta)) = active
        && report.get(key).is_some()
        && find(key).is_some()
        && space.universe > 1
    {
        selection.candidate = Some((
            key,
            candidates
                .iter()
                .find(|c| c.0 == key)
                .map_or(delta, |c| c.1),
        ));
    } else if let Some(&(key, delta, _)) = candidates
        .iter()
        .min_by_key(|(key, _, n)| (std::cmp::Reverse(*n), key.anchor))
    {
        selection.candidate = Some((key, delta));
    }
    if let Some((key, _)) = selection.candidate
        && let Some(p) = find(key)
    {
        selection.sources = p
            .stations
            .keys()
            .filter(|id| space.reported.contains_key(*id))
            .cloned()
            .collect();
    }
    selection
}
