//! Least-squares PICO-from-Lighthouse transform from manually paired positions in metres.
use super::{fit::point, transform::Rigid};

const INVALID: &str = "采样坐标无效，请重新采样。";
const MIN_SPREAD_M: f64 = 0.02;

pub(super) fn solve(points: &[([f64; 3], [f64; 3])]) -> Result<Rigid, &'static str> {
    if points.len() < 3 {
        return Err("请至少采集 3 个不在同一直线上的位置。");
    }
    let n = points.len() as f64;
    let (mut source, mut target) = ([0.; 3], [0.; 3]);
    for (a, b) in points {
        if !a.iter().chain(b).all(|v| v.abs() <= 1000.) {
            return Err(INVALID);
        }
        for i in 0..3 {
            source[i] += a[i];
            target[i] += b[i];
        }
    }
    source = source.map(|v| v / n);
    target = target.map(|v| v / n);
    let mut cov = [[0.; 3]; 3];
    for (a, b) in points {
        for i in 0..3 {
            for j in 0..3 {
                cov[i][j] += (a[i] - source[i]) * (b[j] - target[j]);
            }
        }
    }

    let (mut result, gap) = rotation(cov).ok_or(INVALID)?;
    // For rigid data the top eigenvalue gap is twice the sum of squared
    // distances to the best fitting line. Planar triangles are sufficient.
    if gap < 2. * n * MIN_SPREAD_M.powi(2) {
        return Err("采样点过于集中、接近共线或对应不一致，请换个方向拉开距离再采样。");
    }
    let rotated = point(result, source);
    for i in 0..3 {
        result.0[4 * i + 3] = target[i] - rotated[i];
    }
    result.valid().then_some(result).ok_or(INVALID)
}

// Horn's unit quaternion maximises the dot products of rotated sources
// with targets, given Σ source × targetᵀ. The rotation always has det +1.
pub(super) fn rotation(cov: [[f64; 3]; 3]) -> Option<(Rigid, f64)> {
    let [[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]] = cov;
    let ([w, x, y, z], gap) = dominant([
        [xx + yy + zz, yz - zy, zx - xz, xy - yx],
        [yz - zy, xx - yy - zz, xy + yx, zx + xz],
        [zx - xz, xy + yx, yy - xx - zz, yz + zy],
        [xy - yx, zx + xz, yz + zy, zz - xx - yy],
    ]);
    Some((Rigid::pose([0., 0., 0., x, y, z, w])?, gap))
}

// Jacobi diagonalisation of a symmetric 4x4 matrix. Select the largest
// algebraic eigenvalue, even when a negative one has the same magnitude.
fn dominant(mut m: [[f64; 4]; 4]) -> ([f64; 4], f64) {
    let mut vectors = [[0.; 4]; 4];
    for (i, row) in vectors.iter_mut().enumerate() {
        row[i] = 1.;
    }
    let pivots = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)];
    for _ in 0..64 {
        let (i, j) = pivots
            .into_iter()
            .max_by(|&(a, b), &(c, d)| m[a][b].abs().total_cmp(&m[c][d].abs()))
            .unwrap();
        if m[i][j].abs() < 1e-14 {
            break;
        }
        let (s, c) = (0.5 * (2. * m[i][j]).atan2(m[j][j] - m[i][i])).sin_cos();
        let rotate = |a, b| (c * a - s * b, s * a + c * b);
        // m <- Jᵀ m J, vectors <- vectors J
        for row in m.iter_mut().chain(&mut vectors) {
            (row[i], row[j]) = rotate(row[i], row[j]);
        }
        for (k, value) in m[i].into_iter().enumerate() {
            (m[i][k], m[j][k]) = rotate(value, m[j][k]);
        }
        m[i][j] = 0.;
        m[j][i] = 0.;
    }
    let mut order = [0, 1, 2, 3];
    order.sort_unstable_by(|&i, &j| m[j][j].total_cmp(&m[i][i]));
    let [i, j, ..] = order;
    (vectors.map(|row| row[i]), m[i][i] - m[j][j])
}

#[cfg(test)]
mod tests {
    use super::*;

    const SITES: [[f64; 3]; 5] = [
        [1., 0.8, -2.],
        [2., 0.8, -1.],
        [0., 0.8, -1.],
        [1., 1.7, -1.2],
        [2., 1.2, -1.6],
    ];

    #[test]
    fn recovers_full_rotation_and_translation_from_planar_and_3d_points() {
        for pose in [
            [0.2, 0.4, -1., 0.2, -0.4, 0.8, 0.4],
            [1., -2., 0.5, 0., 1., 0., 0.],
            [1., 2., 3., 0., 0., 0., 1.],
        ] {
            let expected = Rigid::pose(pose).unwrap();
            let points = SITES.map(|p| (p, point(expected, p)));
            for samples in [&points[..3], &points[..]] {
                let (m, deg) = solve(samples).unwrap().distance(expected);
                assert!(m < 1e-9 && deg < 1e-9, "{m} m, {deg}°");
            }
        }
    }

    #[test]
    fn uses_all_points_with_visual_noise() {
        let expected = Rigid::pose([1., 0., 0., 0.2, -0.4, 0.8, 0.4]).unwrap();
        let mut points = SITES.map(|p| (p, point(expected, p)));
        points[0].1[1] += 0.005;
        points[4].1[2] -= 0.003;
        let result = solve(&points).unwrap();
        let (m, deg) = result.distance(expected);
        assert!(m < 0.01 && deg < 0.3, "{m} m, {deg}°");
        // At the optimum the residuals sum to zero on each axis.
        for i in 0..3 {
            let sum: f64 = points
                .iter()
                .map(|&(a, b)| point(result, a)[i] - b[i])
                .sum();
            assert!(sum.abs() < 1e-10);
        }
    }

    #[test]
    fn cannot_absorb_scale_into_the_transform() {
        let points = SITES.map(|p| (p, p.map(|v| v * 1.2)));
        let result = solve(&points).unwrap();
        assert!(result.valid());
        let mean = [1.2, 1.06, -1.36];
        for (a, b) in point(result, mean).into_iter().zip(mean) {
            assert!((a - 1.2 * b).abs() < 1e-10);
        }
    }

    #[test]
    fn rejects_insufficient_or_unreliable_geometry_on_either_side() {
        let valid = SITES.map(|p| (p, p));
        assert!(solve(&valid[..2]).is_err());
        for bad in [
            [[1.; 3]; 5],
            std::array::from_fn(|i| [i as f64, i as f64, -(i as f64)]),
            SITES.map(|[x, y, z]| [x, 0.001 * y, 0.001 * z]),
            SITES.map(|p| p.map(|v| v * 0.01)),
            [[f64::NAN; 3]; 5],
            [[f64::INFINITY; 3]; 5],
        ] {
            assert!(solve(&bad.map(|p| (p, p))).is_err());
        }
        let line = [[0.; 3], [1.; 3], [2.; 3]];
        let mixed = [0, 1, 2].map(|i| (SITES[i], line[i]));
        assert!(solve(&mixed).is_err());
        assert!(solve(&mixed.map(|(a, b)| (b, a))).is_err());
    }
}
