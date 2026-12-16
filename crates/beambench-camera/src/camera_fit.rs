//! Fits a camera model, the lens and where the camera sits over the bed, to
//! many ring centres seen in a camera picture.

use beambench_common::camera::{
    CameraPose, FisheyeLens, LensModel, PinholeLens, bed_point_from_pixel, project_bed_point,
};

/// Shown when the ring centres cannot be explained by one camera.
pub const FIT_FAILED: &str = "Beam Bench could not line up the camera from this pattern. Burn the pattern again on a flat board and keep it still.";

/// Largest typical error, in mm, a usable fit may have.
const MAX_TYPICAL_ERROR_MM: f64 = 1.0;
/// Fewest rings a camera is fitted from. Each lens kind has up to 14 free
/// parameters; fewer rings let the fit bend to them and hide its error.
const MIN_POINTS: usize = 30;
/// Below this many rings only a standard lens with k1 and k2 is fitted.
const FULL_MODEL_POINTS: usize = 80;
/// A ring is left out when its bed error exceeds this many times the median
/// error, and also exceeds `OUTLIER_FLOOR_MM`.
const OUTLIER_MEDIANS: f64 = 5.0;
const OUTLIER_FLOOR_MM: f64 = 0.5;
/// Largest share of the rings that may be left out.
const MAX_DROPPED_SHARE: f64 = 0.1;
/// A fisheye fit is kept only when its typical error is lower by more than this fraction.
const FISHEYE_MARGIN: f64 = 0.05;
/// k3 is fitted only when rings reach beyond this fraction of the half-diagonal.
const K3_REACH: f64 = 0.7;
/// Starting focal lengths, in half-diagonals of the picture (about 130 to 30
/// degrees across the diagonal for a standard lens).
const FOCAL_LADDER: [f64; 5] = [0.45, 0.75, 1.25, 2.1, 3.5];
/// Numeric derivative step, in the solver's scaled units.
const STEP: f64 = 1e-6;
/// Starts fitted in full after their positions are settled.
const KEPT_STARTS: usize = 2;
/// A start still this far off, in mm, once its lens shape is fitted is dropped.
const HOPELESS_ERROR_MM: f64 = 10.0 * MAX_TYPICAL_ERROR_MM;
/// Pull towards the expected lens centre, in residual pixels per pixel: a
/// centre 330 px away weighs as much as 1 px of error on one ring. On
/// rendered tests this keeps the camera height within about 2% for lens
/// centres up to 60 px off; a stronger pull biases off-centre lenses, a
/// weaker one lets detection noise move the height.
const CENTER_PRIOR_WEIGHT: f64 = 0.003;

/// One ring: where the camera saw it and where it was burned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointPair {
    pub pixel: (f64, f64),
    pub bed_mm: (f64, f64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct CameraFit {
    pub lens: LensModel,
    pub pose: CameraPose,
    /// Root mean square bed distance, in mm, between where each ring's pixel
    /// lands on the bed through the fit and where the ring was burned.
    pub typical_error_mm: f64,
    pub worst_error_mm: f64,
    /// Pairs left out because they did not fit the camera the rest agree on.
    /// The errors are measured over the points that were kept.
    pub dropped_points: usize,
}

/// Fit a lens and camera position to rings seen at `pixel` and burned at
/// `bed_mm`. Tries a standard and a fisheye lens and keeps the better one;
/// the standard lens wins unless the fisheye is clearly better. Below
/// `FULL_MODEL_POINTS` rings only a standard lens with k1 and k2 is fitted.
/// With `start_lens` (a calibrated pinhole), skip fisheye selection. The fit
/// keeps its focal aspect. If changing the lens makes the correction unstable
/// at the edges, also try just fitting the pose with the factory lens held
/// fixed. Up to a tenth of the rings that do not fit the
/// camera the rest agree on are left out (`dropped_points`).
pub fn fit_camera(
    points: &[PointPair],
    image_size: (u32, u32),
    start_lens: Option<PinholeLens>,
) -> Result<CameraFit, String> {
    let failed = || FIT_FAILED.to_string();
    let (w, h) = (f64::from(image_size.0), f64::from(image_size.1));
    let finite_pair = |p: &PointPair| {
        [p.pixel.0, p.pixel.1, p.bed_mm.0, p.bed_mm.1]
            .iter()
            .all(|v| v.is_finite())
    };
    if points.len() < MIN_POINTS || w < 2.0 || h < 2.0 || !points.iter().all(finite_pair) {
        return Err(failed());
    }
    if let Some(lens) = start_lens {
        let [fx, fy] = lens.focal_px;
        let usable = fx.is_finite()
            && fx > 0.0
            && fy.is_finite()
            && fy > 0.0
            && lens.center_px.iter().all(|v| v.is_finite())
            && lens.distortion.iter().all(|v| v.is_finite());
        if !usable {
            return Err(failed());
        }
    }
    let middle = [(w - 1.0) / 2.0, (h - 1.0) / 2.0];
    let half_diagonal = w.hypot(h) / 2.0;
    let reach = points
        .iter()
        .map(|p| (p.pixel.0 - middle[0]).hypot(p.pixel.1 - middle[1]))
        .fold(0.0, f64::max)
        / half_diagonal;

    let starts: Vec<Start> = match start_lens {
        Some(lens) => vec![Start {
            focal: lens.focal_px[0],
            aspect: lens.focal_px[1] / lens.focal_px[0],
            center: lens.center_px,
            distortion: lens.distortion,
        }],
        None => {
            let guess = orthogonality_focal(points, middle)
                .filter(|f| (0.2 * half_diagonal..10.0 * half_diagonal).contains(f));
            guess
                .into_iter()
                .chain(FOCAL_LADDER.iter().map(|k| k * half_diagonal))
                .map(|focal| Start {
                    focal,
                    aspect: 1.0,
                    center: middle,
                    distortion: [0.0; 5],
                })
                .collect()
        }
    };
    let full = points.len() >= FULL_MODEL_POINTS;
    let pinhole_distortion: &[usize] = match (full, reach > K3_REACH) {
        (false, _) => &[9, 10],
        (true, false) => &[9, 10, 11, 12],
        (true, true) => &[9, 10, 11, 12, 13],
    };
    let mut pinhole = fit_kind(Kind::Pinhole, points, &starts, pinhole_distortion);
    // A grid near the middle can fit well while its extrapolated distortion
    // folds at the edges of the picture. Keep the factory tangential and k3
    // coefficients in that case and solve again with just k1 and k2 free.
    let stable = |fit: &CameraFit| stable_over_frame(&fit.lens, image_size);
    if full
        && start_lens.is_some()
        && !pinhole.as_ref().is_some_and(stable)
        && let Some(reduced) = fit_kind(Kind::Pinhole, points, &starts, &[9, 10]).filter(stable)
    {
        pinhole = Some(reduced);
    }
    // A pattern covers only part of the sensor. If the extrapolated lens
    // folds, keep the calibrated intrinsics and estimate just the pose.
    if let Some(factory) = start_lens
        && !pinhole.as_ref().is_some_and(stable)
        && stable_over_frame(&LensModel::Pinhole(factory), image_size)
        && let Some(mut fixed) = fit_factory_pose(points, &starts[0])
    {
        // Preserve the original numbers exactly across parameter scaling.
        fixed.lens = LensModel::Pinhole(factory);
        pinhole = Some(fixed);
    }
    // A flexible fisheye can win on the central patch by fitting noise
    // even though the camera is already known to use a pinhole model.
    let fisheye = if full && start_lens.is_none() {
        let fisheye_starts: Vec<Start> = starts
            .iter()
            .map(|start| Start {
                distortion: [0.0; 5],
                ..*start
            })
            .collect();
        fit_kind(Kind::Fisheye, points, &fisheye_starts, &[9, 10, 11, 12])
    } else {
        None
    };
    let best = match (pinhole, fisheye) {
        (Some(p), Some(f)) if stable(&p) != stable(&f) => {
            if stable(&p) {
                p
            } else {
                f
            }
        }
        (Some(p), Some(f)) => {
            if f.typical_error_mm < p.typical_error_mm * (1.0 - FISHEYE_MARGIN) {
                f
            } else {
                p
            }
        }
        (Some(fit), None) | (None, Some(fit)) => fit,
        (None, None) => return Err(failed()),
    };
    // Fits carry only finite errors (see `bed_errors`), measured over the
    // rings that were kept.
    if best.typical_error_mm > MAX_TYPICAL_ERROR_MM {
        return Err(failed());
    }
    Ok(best)
}

/// Use the same sampling grid as the final alignment validator. The
/// validator still checks the complete warp, including the homography.
fn stable_over_frame(lens: &LensModel, size: (u32, u32)) -> bool {
    (0..=4).all(|x| {
        (0..=4).all(|y| {
            lens.undistort_pixel((
                f64::from(size.0) * x as f64 / 4.,
                f64::from(size.1) * y as f64 / 4.,
            ))
            .is_some()
        })
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Pinhole,
    Fisheye,
}

/// Where one solve starts.
#[derive(Debug, Clone, Copy)]
struct Start {
    focal: f64,
    /// fy / fx, kept through the solve.
    aspect: f64,
    center: [f64; 2],
    distortion: [f64; 5],
}

/// Parameter slots: rotation (3), translation (3), focal, centre (2) and
/// distortion (5; a fisheye uses the first 4).
const PARAMS: usize = 14;
type Params = [f64; PARAMS];
const FOCAL: usize = 6;
const CENTER: [usize; 2] = [7, 8];
const DISTORTION: usize = 9;

/// Fixed choices of one solve. Parameters are held in units that keep them
/// all near 1: translation in `distance_unit` mm, focal and centre in
/// `focal_unit` pixels.
#[derive(Debug, Clone, Copy)]
struct Setup {
    kind: Kind,
    aspect: f64,
    focal_unit: f64,
    distance_unit: f64,
    /// Where the lens centre is expected, in pixels.
    center_prior: [f64; 2],
}

impl Setup {
    fn lens(&self, p: &Params) -> LensModel {
        let f = p[FOCAL] * self.focal_unit;
        let focal_px = [f, f * self.aspect];
        let center_px = CENTER.map(|slot| p[slot] * self.focal_unit);
        let d = &p[DISTORTION..];
        match self.kind {
            Kind::Pinhole => LensModel::Pinhole(PinholeLens {
                focal_px,
                center_px,
                distortion: [d[0], d[1], d[2], d[3], d[4]],
            }),
            Kind::Fisheye => LensModel::Fisheye(FisheyeLens {
                focal_px,
                center_px,
                distortion: [d[0], d[1], d[2], d[3]],
            }),
        }
    }

    fn pose(&self, p: &Params) -> CameraPose {
        CameraPose {
            rotation: [p[0], p[1], p[2]],
            translation_mm: [p[3], p[4], p[5]].map(|v| v * self.distance_unit),
        }
    }
}

/// Best fit of one lens kind. Every start has its position settled; the
/// most promising few are then fitted in full and the best kept. Rings that
/// do not fit the camera the rest agree on are then left out and the camera
/// is fitted once more from there.
fn fit_kind(
    kind: Kind,
    points: &[PointPair],
    starts: &[Start],
    distortion_slots: &[usize],
) -> Option<CameraFit> {
    let pose_slots = [0, 1, 2, 3, 4, 5];
    let shape: Vec<usize> = pose_slots
        .iter()
        .chain(&[FOCAL])
        .chain(distortion_slots)
        .copied()
        .collect();
    let all: Vec<usize> = shape.iter().chain(&CENTER).copied().collect();

    let mut placed: Vec<(Setup, Solved)> = starts
        .iter()
        .filter_map(|start| {
            let (setup, params) = starting_point(kind, start, points)?;
            Some((setup, refine(&setup, points, params, &pose_slots, 100)?))
        })
        .collect();
    placed.sort_by(|a, b| a.1.cost.total_cmp(&b.1.cost));
    placed.truncate(KEPT_STARTS);

    let mut best: Option<(Setup, Params, f64)> = None;
    for (setup, placed) in placed {
        // The lens shape with the centre held, then everything.
        let Some(shaped) = refine(&setup, points, placed.params, &shape, 200) else {
            continue;
        };
        let errors = point_errors(
            &setup.lens(&shaped.params),
            &setup.pose(&shaped.params),
            points,
        );
        // Errors are finite or infinite, never NaN.
        if kept_rms(&errors) > HOPELESS_ERROR_MM {
            continue;
        }
        let Some(solved) = refine(&setup, points, shaped.params, &all, 300) else {
            continue;
        };
        let (lens, pose) = (setup.lens(&solved.params), setup.pose(&solved.params));
        if !solved.converged || !model_is_finite(&lens, &pose) {
            continue;
        }
        let score = kept_rms(&point_errors(&lens, &pose, points));
        if score.is_finite() && best.as_ref().is_none_or(|b| score < b.2) {
            best = Some((setup, solved.params, score));
        }
    }
    let (setup, params, _) = best?;
    finish_fit(points, setup, params, &all)
}

fn fit_factory_pose(points: &[PointPair], start: &Start) -> Option<CameraFit> {
    let (setup, params) = starting_point(Kind::Pinhole, start, points)?;
    let pose = [0, 1, 2, 3, 4, 5];
    let solved = refine(&setup, points, params, &pose, 100)?;
    if !solved.converged {
        return None;
    }
    finish_fit(points, setup, solved.params, &pose)
}

fn finish_fit(
    points: &[PointPair],
    setup: Setup,
    mut params: Params,
    active: &[usize],
) -> Option<CameraFit> {
    let errors = point_errors(&setup.lens(&params), &setup.pose(&params), points);
    let kept: Vec<PointPair> = points
        .iter()
        .zip(keep_mask(&errors))
        .filter_map(|(point, keep)| keep.then_some(*point))
        .collect();
    let dropped_points = points.len() - kept.len();
    if dropped_points > 0 {
        let refit = refine(&setup, &kept, params, active, 300)?;
        if !refit.converged {
            return None;
        }
        params = refit.params;
    }
    let (lens, pose) = (setup.lens(&params), setup.pose(&params));
    if !model_is_finite(&lens, &pose) {
        return None;
    }
    let (rms, worst) = bed_errors(&lens, &pose, &kept)?;
    // The fit was made to these same rings, so their error understates the
    // error elsewhere: correct it for the parameters fitted.
    let residuals = 2 * kept.len();
    let typical = rms * (residuals as f64 / (residuals - active.len()) as f64).sqrt();
    Some(CameraFit {
        lens,
        pose,
        typical_error_mm: typical,
        worst_error_mm: worst,
        dropped_points,
    })
}

/// Which rings to keep: all but those whose error is far above the median,
/// worst first and at most `MAX_DROPPED_SHARE` of them.
fn keep_mask(errors: &[f64]) -> Vec<bool> {
    let mut keep = vec![true; errors.len()];
    if errors.is_empty() {
        return keep;
    }
    let mut order: Vec<usize> = (0..errors.len()).collect();
    order.sort_by(|&a, &b| errors[b].total_cmp(&errors[a]));
    let median = errors[order[errors.len() / 2]];
    let limit = (OUTLIER_MEDIANS * median).max(OUTLIER_FLOOR_MM);
    let allowed = (errors.len() as f64 * MAX_DROPPED_SHARE).floor() as usize;
    for &i in order.iter().take(allowed) {
        if errors[i] > limit {
            keep[i] = false;
        }
    }
    keep
}

/// Root mean square of the errors `keep_mask` keeps.
fn kept_rms(errors: &[f64]) -> f64 {
    let kept: Vec<f64> = errors
        .iter()
        .zip(keep_mask(errors))
        .filter_map(|(e, keep)| keep.then_some(*e))
        .collect();
    (kept.iter().map(|e| e * e).sum::<f64>() / kept.len().max(1) as f64).sqrt()
}

/// Solver setup and parameters for one start, with the camera placed from
/// the homography of the lens-corrected points.
fn starting_point(kind: Kind, start: &Start, points: &[PointPair]) -> Option<(Setup, Params)> {
    let mut setup = Setup {
        kind,
        aspect: start.aspect,
        focal_unit: start.focal,
        distance_unit: 1.0,
        center_prior: start.center,
    };
    let mut p: Params = [0.0; PARAMS];
    p[FOCAL] = 1.0;
    p[CENTER[0]] = start.center[0] / start.focal;
    p[CENTER[1]] = start.center[1] / start.focal;
    if kind == Kind::Pinhole {
        p[DISTORTION..].copy_from_slice(&start.distortion);
    }
    let pose = initial_pose(&setup.lens(&p), points)?;
    let t = pose.translation_mm;
    setup.distance_unit = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt().max(1.0);
    p[..3].copy_from_slice(&pose.rotation);
    for axis in 0..3 {
        p[3 + axis] = t[axis] / setup.distance_unit;
    }
    Some((setup, p))
}

fn model_is_finite(lens: &LensModel, pose: &CameraPose) -> bool {
    let lens_values: Vec<f64> = match lens {
        LensModel::Pinhole(l) => [l.focal_px, l.center_px]
            .concat()
            .into_iter()
            .chain(l.distortion)
            .collect(),
        LensModel::Fisheye(l) => [l.focal_px, l.center_px]
            .concat()
            .into_iter()
            .chain(l.distortion)
            .collect(),
    };
    lens_values
        .iter()
        .chain(&pose.rotation)
        .chain(&pose.translation_mm)
        .all(|v| v.is_finite())
}

/// Bed distance between where each ring's pixel lands through the model and
/// its burned position; infinite when the pixel misses the bed.
fn point_errors(lens: &LensModel, pose: &CameraPose, points: &[PointPair]) -> Vec<f64> {
    points
        .iter()
        .map(|point| {
            bed_point_from_pixel(lens, pose, point.pixel).map_or(f64::INFINITY, |back| {
                let d = (back.0 - point.bed_mm.0).hypot(back.1 - point.bed_mm.1);
                if d.is_finite() { d } else { f64::INFINITY }
            })
        })
        .collect()
}

/// Root mean square and worst bed error. `None` when a pixel misses the bed.
fn bed_errors(lens: &LensModel, pose: &CameraPose, points: &[PointPair]) -> Option<(f64, f64)> {
    let errors = point_errors(lens, pose, points);
    let worst = errors.iter().copied().fold(0.0, f64::max);
    let typical = (errors.iter().map(|e| e * e).sum::<f64>() / errors.len() as f64).sqrt();
    (typical.is_finite() && worst.is_finite()).then_some((typical, worst))
}

/// Pixel residuals of every point, then the two centre prior terms; `false`
/// when a point cannot be projected.
fn residuals(setup: &Setup, points: &[PointPair], p: &Params, out: &mut [f64]) -> bool {
    let (lens, pose) = (setup.lens(p), setup.pose(p));
    for (k, point) in points.iter().enumerate() {
        let Some(pixel) = project_bed_point(&lens, &pose, point.bed_mm) else {
            return false;
        };
        out[2 * k] = pixel.0 - point.pixel.0;
        out[2 * k + 1] = pixel.1 - point.pixel.1;
    }
    // A weak pull towards the expected lens centre. One flat pattern pins the
    // centre down only through the lens bending; without bending the centre,
    // tilt and focal length can trade off against each other.
    let prior = &mut out[2 * points.len()..];
    for axis in 0..2 {
        prior[axis] =
            CENTER_PRIOR_WEIGHT * (p[CENTER[axis]] * setup.focal_unit - setup.center_prior[axis]);
    }
    true
}

struct Solved {
    params: Params,
    /// Sum of squared residuals, in square pixels.
    cost: f64,
    converged: bool,
}

/// Levenberg-Marquardt over the `active` parameter slots, with a central
/// difference Jacobian and Marquardt's diagonal damping.
fn refine(
    setup: &Setup,
    points: &[PointPair],
    start: Params,
    active: &[usize],
    max_iterations: usize,
) -> Option<Solved> {
    let (n, m) = (2 * points.len() + 2, active.len());
    let mut p = start;
    let mut r = vec![0.0; n];
    if !residuals(setup, points, &p, &mut r) {
        return None;
    }
    let mut cost: f64 = r.iter().map(|v| v * v).sum();
    let mut lambda = 1e-3;
    let (mut plus, mut minus, mut trial) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
    let mut jacobian = vec![0.0; n * m];
    let finish = |params, cost, converged| {
        Some(Solved {
            params,
            cost,
            converged,
        })
    };
    for _ in 0..max_iterations {
        for (col, &slot) in active.iter().enumerate() {
            let mut q = p;
            q[slot] = p[slot] + STEP;
            let forward = residuals(setup, points, &q, &mut plus);
            q[slot] = p[slot] - STEP;
            if !forward || !residuals(setup, points, &q, &mut minus) {
                return finish(p, cost, false);
            }
            for k in 0..n {
                jacobian[k * m + col] = (plus[k] - minus[k]) / (2.0 * STEP);
            }
        }
        let mut normal = vec![0.0; m * m];
        let mut gradient = vec![0.0; m];
        for (row, &residual) in jacobian.chunks_exact(m).zip(&r) {
            for i in 0..m {
                gradient[i] += row[i] * residual;
                for j in 0..=i {
                    normal[i * m + j] += row[i] * row[j];
                }
            }
        }
        for i in 0..m {
            for j in 0..i {
                normal[j * m + i] = normal[i * m + j];
            }
        }
        let largest = (0..m).map(|i| normal[i * m + i]).fold(0.0, f64::max);
        if !(largest.is_finite() && largest > 0.0) {
            return finish(p, cost, false);
        }
        let floor = largest * 1e-12;
        loop {
            let mut damped = normal.clone();
            for i in 0..m {
                damped[i * m + i] += lambda * normal[i * m + i].max(floor);
            }
            let mut rhs: Vec<f64> = gradient.iter().map(|g| -g).collect();
            if let Some(step) = solve(&mut damped, &mut rhs, m) {
                let mut q = p;
                for (&slot, delta) in active.iter().zip(&step) {
                    q[slot] += delta;
                }
                if residuals(setup, points, &q, &mut trial) {
                    let trial_cost: f64 = trial.iter().map(|v| v * v).sum();
                    if trial_cost.is_finite() && trial_cost < cost {
                        let settled = cost - trial_cost <= 1e-10 * cost
                            || step.iter().all(|delta| delta.abs() < 1e-12);
                        p = q;
                        std::mem::swap(&mut r, &mut trial);
                        cost = trial_cost;
                        lambda = (lambda * 0.3).max(1e-12);
                        if settled {
                            return finish(p, cost, true);
                        }
                        break;
                    }
                }
            }
            lambda *= 10.0;
            if lambda > 1e16 {
                // No step lowers the cost any more: this is the minimum.
                return finish(p, cost, true);
            }
        }
    }
    finish(p, cost, false)
}

/// Solve the `m` x `m` row-major system `a x = b` by Gaussian elimination
/// with partial pivoting. Overwrites both.
fn solve(a: &mut [f64], b: &mut [f64], m: usize) -> Option<Vec<f64>> {
    for col in 0..m {
        let pivot =
            (col..m).max_by(|&x, &y| a[x * m + col].abs().total_cmp(&a[y * m + col].abs()))?;
        let value = a[pivot * m + col];
        if !value.is_finite() || value.abs() < 1e-300 {
            return None;
        }
        if pivot != col {
            for k in 0..m {
                a.swap(pivot * m + k, col * m + k);
            }
            b.swap(pivot, col);
        }
        for row in col + 1..m {
            let factor = a[row * m + col] / a[col * m + col];
            if factor != 0.0 {
                for k in col..m {
                    a[row * m + k] -= factor * a[col * m + k];
                }
                b[row] -= factor * b[col];
            }
        }
    }
    let mut x = vec![0.0; m];
    for row in (0..m).rev() {
        let tail: f64 = (row + 1..m).map(|k| a[row * m + k] * x[k]).sum();
        x[row] = (b[row] - tail) / a[row * m + row];
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

type Matrix3 = [[f64; 3]; 3];
/// A point and where it maps to.
type Correspondence = ((f64, f64), (f64, f64));

fn multiply(a: &Matrix3, b: &Matrix3) -> Matrix3 {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, value) in row.iter_mut().enumerate() {
            *value = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

/// Centroid and scale that move points to the origin at a mean distance of sqrt 2.
fn normalization(points: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    let n = points.len() as f64;
    let mx = points.iter().map(|p| p.0).sum::<f64>() / n;
    let my = points.iter().map(|p| p.1).sum::<f64>() / n;
    let spread = points
        .iter()
        .map(|p| (p.0 - mx).hypot(p.1 - my))
        .sum::<f64>()
        / n;
    (spread.is_finite() && spread > 0.0).then(|| (mx, my, std::f64::consts::SQRT_2 / spread))
}

/// Homography taking each pair's first point to its second, from normalised
/// direct linear equations with the last entry fixed at 1.
fn homography(pairs: &[Correspondence]) -> Option<Matrix3> {
    if pairs.len() < 4 {
        return None;
    }
    let from: Vec<_> = pairs.iter().map(|p| p.0).collect();
    let to: Vec<_> = pairs.iter().map(|p| p.1).collect();
    let (fx, fy, fs) = normalization(&from)?;
    let (tx, ty, ts) = normalization(&to)?;
    let mut a = [0.0; 64];
    let mut b = [0.0; 8];
    for (&(x, y), &(u, v)) in from.iter().zip(&to) {
        let (x, y) = ((x - fx) * fs, (y - fy) * fs);
        let (u, v) = ((u - tx) * ts, (v - ty) * ts);
        let rows = [
            ([x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y], u),
            ([0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y], v),
        ];
        for (row, rhs) in rows {
            for i in 0..8 {
                b[i] += row[i] * rhs;
                for j in 0..8 {
                    a[i * 8 + j] += row[i] * row[j];
                }
            }
        }
    }
    let h = solve(&mut a, &mut b, 8)?;
    let normalized = [[h[0], h[1], h[2]], [h[3], h[4], h[5]], [h[6], h[7], 1.0]];
    let from_t = [[fs, 0.0, -fs * fx], [0.0, fs, -fs * fy], [0.0, 0.0, 1.0]];
    let to_inverse = [[1.0 / ts, 0.0, tx], [0.0, 1.0 / ts, ty], [0.0, 0.0, 1.0]];
    Some(multiply(&to_inverse, &multiply(&normalized, &from_t)))
}

/// Focal length from the homography of bed to picture with the lens centre at
/// `center`, using that a rotation's first two columns are orthogonal and of
/// equal length. `None` for a camera square to the bed, where it is unknown.
fn orthogonality_focal(points: &[PointPair], center: [f64; 2]) -> Option<f64> {
    let pairs: Vec<_> = points
        .iter()
        .map(|p| (p.bed_mm, (p.pixel.0 - center[0], p.pixel.1 - center[1])))
        .collect();
    let g = homography(&pairs)?;
    let a1 = g[0][0] * g[0][1] + g[1][0] * g[1][1];
    let b1 = g[2][0] * g[2][1];
    let a2 = g[0][0] * g[0][0] + g[1][0] * g[1][0] - g[0][1] * g[0][1] - g[1][1] * g[1][1];
    let b2 = g[2][0] * g[2][0] - g[2][1] * g[2][1];
    let inverse_square = -(a1 * b1 + a2 * b2) / (a1 * a1 + a2 * a2);
    (inverse_square.is_finite() && inverse_square > 0.0).then(|| inverse_square.sqrt().recip())
}

/// Camera position from the homography between the bed and the lens-corrected
/// picture, in normalised camera coordinates.
fn initial_pose(lens: &LensModel, points: &[PointPair]) -> Option<CameraPose> {
    let (focal, center) = match lens {
        LensModel::Pinhole(l) => (l.focal_px, l.center_px),
        LensModel::Fisheye(l) => (l.focal_px, l.center_px),
    };
    let pairs: Vec<_> = points
        .iter()
        .filter_map(|p| {
            let (u, v) = lens.undistort_pixel(p.pixel)?;
            Some((
                p.bed_mm,
                ((u - center[0]) / focal[0], (v - center[1]) / focal[1]),
            ))
        })
        .collect();
    let h = homography(&pairs)?;
    let column = |c: usize| [h[0][c], h[1][c], h[2][c]];
    let norm = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let (h1, h2, h3) = (column(0), column(1), column(2));
    let (n1, n2) = (norm(h1), norm(h2));
    if !(n1 > 0.0 && n2 > 0.0) {
        return None;
    }
    // The bed points must lie in front of the camera.
    let n = pairs.len() as f64;
    let mean = (
        pairs.iter().map(|p| p.0.0).sum::<f64>() / n,
        pairs.iter().map(|p| p.0.1).sum::<f64>() / n,
    );
    let mut scale = 2.0 / (n1 + n2);
    if (h[2][0] * mean.0 + h[2][1] * mean.1 + h[2][2]) * scale < 0.0 {
        scale = -scale;
    }
    let a = h1.map(|v| v * scale / n1);
    let b = h2.map(|v| v * scale / n2);
    // Nearest orthonormal pair, split evenly between the two columns.
    let sum = [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
    let diff = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let (ns, nd) = (norm(sum), norm(diff));
    if !(ns > 0.0 && nd > 0.0) {
        return None;
    }
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let r1: [f64; 3] = std::array::from_fn(|i| (sum[i] / ns + diff[i] / nd) * half);
    let r2: [f64; 3] = std::array::from_fn(|i| (sum[i] / ns - diff[i] / nd) * half);
    let r3 = [
        r1[1] * r2[2] - r1[2] * r2[1],
        r1[2] * r2[0] - r1[0] * r2[2],
        r1[0] * r2[1] - r1[1] * r2[0],
    ];
    let rotation: Matrix3 = std::array::from_fn(|i| [r1[i], r2[i], r3[i]]);
    let pose = CameraPose {
        rotation: rotation_vector(rotation),
        translation_mm: h3.map(|v| v * scale),
    };
    model_is_finite(lens, &pose).then_some(pose)
}

/// Axis-angle vector of a rotation matrix, including half turns.
fn rotation_vector(r: [[f64; 3]; 3]) -> [f64; 3] {
    let cos = ((r[0][0] + r[1][1] + r[2][2] - 1.0) / 2.0).clamp(-1.0, 1.0);
    let angle = cos.acos();
    if angle < 1e-12 {
        return [0.0; 3];
    }
    let sin = angle.sin();
    if sin > 1e-3 {
        let k = angle / (2.0 * sin);
        return [
            (r[2][1] - r[1][2]) * k,
            (r[0][2] - r[2][0]) * k,
            (r[1][0] - r[0][1]) * k,
        ];
    }
    // Near a half turn R = 2 n n^T - I, so (R + I) / 2 = n n^T.
    let k = (0..3)
        .max_by(|&a, &b| r[a][a].total_cmp(&r[b][b]))
        .unwrap_or(0);
    let nk = ((r[k][k] + 1.0) / 2.0).sqrt();
    let mut axis = [0.0; 3];
    for (i, value) in axis.iter_mut().enumerate() {
        let delta = if i == k { 1.0 } else { 0.0 };
        *value = (r[i][k] + delta) / 2.0 / nk;
    }
    // Keep the sign consistent with the antisymmetric part when it is usable.
    let anti = [r[2][1] - r[1][2], r[0][2] - r[2][0], r[1][0] - r[0][1]];
    if axis[0] * anti[0] + axis[1] * anti[1] + axis[2] * anti[2] < 0.0 {
        axis = axis.map(|v| -v);
    }
    axis.map(|v| v * angle)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::pattern::PatternLayout;
    use crate::pattern_detect::detect_pattern;
    use crate::test_render::{RenderOptions, render_pattern};

    struct Scene {
        layout: PatternLayout,
        lens: LensModel,
        pose: CameraPose,
        origin_mm: (f64, f64),
        area_mm: (f64, f64),
        size_px: (u32, u32),
    }

    /// A camera over the board, `distance_mm` from `target` (bed mm), tilted
    /// `tilt_deg` off square to the bed and turned `turn_deg` about its view
    /// axis. The bed's y runs towards the front, so "over the board" is the
    /// negative z side and the picture is not mirrored.
    fn look_at(target: (f64, f64), distance_mm: f64, tilt_deg: f64, turn_deg: f64) -> CameraPose {
        let (tilt, turn, azimuth) = (
            tilt_deg.to_radians(),
            turn_deg.to_radians(),
            40f64.to_radians(),
        );
        let c = [
            target.0 + distance_mm * tilt.sin() * azimuth.cos(),
            target.1 + distance_mm * tilt.sin() * azimuth.sin(),
            -distance_mm * tilt.cos(),
        ];
        let normalize = |v: [f64; 3]| {
            let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            v.map(|x| x / n)
        };
        let z = normalize([target.0 - c[0], target.1 - c[1], -c[2]]);
        let a = [turn.cos(), turn.sin(), 0.0];
        let dot = a[0] * z[0] + a[1] * z[1] + a[2] * z[2];
        let x = normalize([a[0] - dot * z[0], a[1] - dot * z[1], a[2] - dot * z[2]]);
        let y = [
            z[1] * x[2] - z[2] * x[1],
            z[2] * x[0] - z[0] * x[2],
            z[0] * x[1] - z[1] * x[0],
        ];
        let r = [x, y, z];
        let mut pose = CameraPose {
            rotation: rotation_vector(r),
            translation_mm: [0.0; 3],
        };
        let back = pose.rotation_matrix();
        for row in 0..3 {
            for col in 0..3 {
                assert!(
                    (back[row][col] - r[row][col]).abs() < 1e-9,
                    "rotation round trip"
                );
            }
            pose.translation_mm[row] = -(r[row][0] * c[0] + r[row][1] * c[1] + r[row][2] * c[2]);
        }
        pose
    }

    fn scene(
        area_mm: (f64, f64),
        origin_mm: (f64, f64),
        lens: LensModel,
        pose: CameraPose,
        size_px: (u32, u32),
    ) -> Scene {
        Scene {
            layout: PatternLayout::for_area(area_mm.0, area_mm.1).unwrap(),
            lens,
            pose,
            origin_mm,
            area_mm,
            size_px,
        }
    }

    /// Ring pairs from a rendered and detected picture: the detected centre
    /// against the ring's true bed position.
    fn detected_pairs(scene: &Scene, opts: &RenderOptions) -> Vec<PointPair> {
        let started = Instant::now();
        let (after, before) = render_pattern(
            &scene.layout,
            &scene.lens,
            &scene.pose,
            scene.origin_mm,
            scene.size_px,
            opts,
        );
        eprintln!("render took {:?}", started.elapsed());
        let started = Instant::now();
        let found = detect_pattern(&after, Some(&before), &scene.layout).unwrap();
        eprintln!("detect took {:?}, {} rings", started.elapsed(), found.len());
        let rings = scene.layout.rings();
        found
            .iter()
            .map(|ring| {
                let laid = rings.iter().find(|r| r.index == ring.index).unwrap();
                PointPair {
                    pixel: ring.center_px,
                    bed_mm: (
                        scene.origin_mm.0 + laid.center_mm.0,
                        scene.origin_mm.1 + laid.center_mm.1,
                    ),
                }
            })
            .collect()
    }

    fn fit(scene: &Scene, pairs: &[PointPair], start: Option<PinholeLens>) -> CameraFit {
        let started = Instant::now();
        let fit = fit_camera(pairs, scene.size_px, start).unwrap();
        eprintln!("fit took {:?}", started.elapsed());
        assert_all_finite(&fit);
        fit
    }

    fn assert_all_finite(fit: &CameraFit) {
        let (focal, centre, distortion): ([f64; 2], [f64; 2], Vec<f64>) = match fit.lens {
            LensModel::Pinhole(lens) => (lens.focal_px, lens.center_px, lens.distortion.to_vec()),
            LensModel::Fisheye(lens) => (lens.focal_px, lens.center_px, lens.distortion.to_vec()),
        };
        let values = focal
            .iter()
            .chain(&centre)
            .chain(&distortion)
            .chain(&fit.pose.rotation)
            .chain(&fit.pose.translation_mm)
            .chain([&fit.typical_error_mm, &fit.worst_error_mm]);
        for value in values {
            assert!(value.is_finite(), "{fit:?}");
        }
    }

    fn focal(lens: &LensModel) -> [f64; 2] {
        match lens {
            LensModel::Pinhole(lens) => lens.focal_px,
            LensModel::Fisheye(lens) => lens.focal_px,
        }
    }

    /// Camera height over the bed (mm, signed: the camera centre's bed z,
    /// negative over the board) and tilt off square to the bed (degrees).
    fn height_and_tilt(pose: &CameraPose) -> (f64, f64) {
        let r = pose.rotation_matrix();
        let t = pose.translation_mm;
        let centre_z = -(r[0][2] * t[0] + r[1][2] * t[1] + r[2][2] * t[2]);
        (centre_z, r[2][2].abs().clamp(0.0, 1.0).acos().to_degrees())
    }

    /// Bed distance between the true camera and the fit over the pattern
    /// area, for points the true camera sees: root mean square and worst.
    fn error_against_truth(scene: &Scene, fit: &CameraFit) -> (f64, f64) {
        let (w, h) = (scene.size_px.0 as f64 - 1.0, scene.size_px.1 as f64 - 1.0);
        let (mut sum, mut worst, mut count) = (0.0, 0.0f64, 0usize);
        for i in 0..=24 {
            for j in 0..=24 {
                let bed = (
                    scene.origin_mm.0 + scene.area_mm.0 * i as f64 / 24.0,
                    scene.origin_mm.1 + scene.area_mm.1 * j as f64 / 24.0,
                );
                let Some(pixel) = project_bed_point(&scene.lens, &scene.pose, bed) else {
                    continue;
                };
                if !(0.0..=w).contains(&pixel.0) || !(0.0..=h).contains(&pixel.1) {
                    continue;
                }
                let back = bed_point_from_pixel(&fit.lens, &fit.pose, pixel)
                    .unwrap_or_else(|| panic!("fit cannot place pixel {pixel:?}"));
                let d = (back.0 - bed.0).hypot(back.1 - bed.1);
                sum += d * d;
                worst = worst.max(d);
                count += 1;
            }
        }
        assert!(count > 100, "only {count} truth points in view");
        ((sum / count as f64).sqrt(), worst)
    }

    /// Print the numbers the report quotes and return the truth errors.
    fn describe(name: &str, scene: &Scene, fit: &CameraFit, pairs: &[PointPair]) -> (f64, f64) {
        let truth = error_against_truth(scene, fit);
        let (height, tilt) = height_and_tilt(&fit.pose);
        let (true_height, true_tilt) = height_and_tilt(&scene.pose);
        let kind = match fit.lens {
            LensModel::Pinhole(_) => "pinhole",
            LensModel::Fisheye(_) => "fisheye",
        };
        eprintln!(
            "{name}: {} rings, {kind}, typical {:.4} mm, worst {:.4} mm, \
             against truth rms {:.4} worst {:.4} mm, focal {:?} (true {:?}), \
             height {height:.2} (true {true_height:.2}) mm, \
             tilt {tilt:.3} (true {true_tilt:.3}) deg",
            pairs.len(),
            fit.typical_error_mm,
            fit.worst_error_mm,
            truth.0,
            truth.1,
            focal(&fit.lens),
            focal(&scene.lens),
        );
        truth
    }

    fn assert_pose_close(scene: &Scene, fit: &CameraFit) {
        let (height, tilt) = height_and_tilt(&fit.pose);
        let (true_height, true_tilt) = height_and_tilt(&scene.pose);
        assert_eq!(
            height.signum(),
            true_height.signum(),
            "camera on the wrong side of the bed: {height} vs {true_height}"
        );
        assert!(
            (height - true_height).abs() < 0.02 * true_height.abs(),
            "height {height} vs {true_height}"
        );
        assert!((tilt - true_tilt).abs() < 0.5, "tilt {tilt} vs {true_tilt}");
    }

    /// Camera on a stand over a 400 mm bed, slightly off square, mild barrel bending.
    fn overhead_scene() -> Scene {
        scene(
            (400.0, 400.0),
            (0.0, 0.0),
            LensModel::Pinhole(PinholeLens {
                focal_px: [1560.0, 1560.0],
                center_px: [966.0, 712.0],
                distortion: [-0.08, 0.02, 0.0004, -0.0003, 0.0],
            }),
            look_at((200.0, 200.0), 560.0, 10.0, 3.0),
            (1920, 1440),
        )
    }

    #[test]
    fn recovers_an_overhead_camera_with_mild_bending() {
        let scene = overhead_scene();
        let pairs = detected_pairs(&scene, &RenderOptions::default());
        let fit = fit(&scene, &pairs, None);
        let truth = describe("overhead", &scene, &fit, &pairs);
        assert!(fit.typical_error_mm < 0.2, "{fit:?}");
        assert!(fit.worst_error_mm < 0.6, "{fit:?}");
        assert!(truth.0 < 0.2, "against truth {truth:?}");
        assert_pose_close(&scene, &fit);
    }

    #[test]
    fn recovers_an_angled_lid_camera() {
        let scene = scene(
            (400.0, 400.0),
            (0.0, 0.0),
            LensModel::Pinhole(PinholeLens {
                focal_px: [1100.0, 1100.0],
                center_px: [790.0, 612.0],
                distortion: [-0.16, 0.035, 0.0006, 0.0004, -0.003],
            }),
            look_at((200.0, 200.0), 380.0, 35.0, 0.0),
            (1600, 1200),
        );
        let opts = RenderOptions {
            seed: 2,
            ..RenderOptions::default()
        };
        let pairs = detected_pairs(&scene, &opts);
        let fit = fit(&scene, &pairs, None);
        let truth = describe("lid", &scene, &fit, &pairs);
        assert!(fit.typical_error_mm < 0.2, "{fit:?}");
        assert!(truth.0 < 0.2, "against truth {truth:?}");
        assert_pose_close(&scene, &fit);
    }

    #[test]
    fn chooses_fisheye_for_a_150_degree_camera() {
        // 150 degrees across the diagonal; the board fills the picture's height.
        let scene = scene(
            (400.0, 400.0),
            (0.0, 0.0),
            LensModel::Fisheye(FisheyeLens {
                focal_px: [740.0, 740.0],
                center_px: [800.0, 600.0],
                distortion: [0.02, -0.005, 0.0, 0.0],
            }),
            look_at((200.0, 200.0), 210.0, 6.0, 100.0),
            (1600, 1200),
        );
        let opts = RenderOptions {
            seed: 3,
            ..RenderOptions::default()
        };
        let pairs = detected_pairs(&scene, &opts);
        let fit = fit(&scene, &pairs, None);
        let truth = describe("fisheye", &scene, &fit, &pairs);
        assert!(matches!(fit.lens, LensModel::Fisheye(_)), "{fit:?}");
        assert!(fit.typical_error_mm < 0.25, "{fit:?}");
        assert!(truth.0 < 0.25, "against truth {truth:?}");
    }

    #[test]
    fn chooses_pinhole_for_an_ordinary_lens() {
        let scene = scene(
            (300.0, 300.0),
            (20.0, 30.0),
            LensModel::Pinhole(PinholeLens {
                focal_px: [1800.0, 1800.0],
                center_px: [805.0, 596.0],
                distortion: [-0.03, 0.0, 0.0, 0.0, 0.0],
            }),
            look_at((170.0, 180.0), 520.0, 15.0, -20.0),
            (1600, 1200),
        );
        let opts = RenderOptions {
            seed: 4,
            ..RenderOptions::default()
        };
        let pairs = detected_pairs(&scene, &opts);
        let fit = fit(&scene, &pairs, None);
        let truth = describe("ordinary", &scene, &fit, &pairs);
        assert!(matches!(fit.lens, LensModel::Pinhole(_)), "{fit:?}");
        assert!(fit.typical_error_mm < 0.2, "{fit:?}");
        assert!(truth.0 < 0.2, "against truth {truth:?}");
    }

    #[test]
    fn stays_accurate_from_part_of_the_bed() {
        // An overhead camera seeing the whole 400 mm bed, pattern on the
        // middle 200 mm. The finer pattern needs a sharper picture.
        let scene = scene(
            (200.0, 200.0),
            (100.0, 100.0),
            LensModel::Pinhole(PinholeLens {
                focal_px: [2800.0, 2800.0],
                center_px: [1645.0, 1212.0],
                distortion: [-0.08, 0.02, 0.0004, -0.0003, 0.0],
            }),
            look_at((200.0, 200.0), 560.0, 10.0, 3.0),
            (3264, 2448),
        );
        let opts = RenderOptions {
            seed: 5,
            ..RenderOptions::default()
        };
        let pairs = detected_pairs(&scene, &opts);
        let fit = fit(&scene, &pairs, None);
        let truth = describe("part of the bed", &scene, &fit, &pairs);
        assert!(fit.typical_error_mm < 0.2, "{fit:?}");
        assert!(truth.0 < 0.2, "against truth {truth:?}");
    }

    #[test]
    fn a_central_grid_cannot_justify_unstable_corner_distortion() {
        // A small systematic shift across the marks can look like large
        // tangential distortion when extrapolated to the entire picture.
        let factory = PinholeLens {
            focal_px: [2100., 2100.],
            center_px: [1600., 1200.],
            distortion: [0.; 5],
        };
        let apparent = LensModel::Pinhole(PinholeLens {
            distortion: [0., 0., 0.13, 0., 0.],
            ..factory
        });
        let size = (3200, 2400);
        assert!(!stable_over_frame(&apparent, size));
        let pose = look_at((85., 85.), 1020., 25., 0.);
        let points: Vec<_> = PatternLayout::for_area(170., 170.)
            .unwrap()
            .rings()
            .iter()
            .map(|r| PointPair {
                pixel: project_bed_point(&apparent, &pose, r.center_mm).unwrap(),
                bed_mm: r.center_mm,
            })
            .collect();
        let fit = fit_camera(&points, size, Some(factory)).unwrap();
        assert!(stable_over_frame(&fit.lens, size), "{fit:?}");
        assert!(fit.typical_error_mm < 1.);
    }

    #[test]
    fn falls_back_to_the_factory_lens_when_radial_refits_fold() {
        // Over a small central grid a slight radial displacement can imply
        // an impossible correction at the edge of the sensor.
        let factory = PinholeLens {
            focal_px: [1800., 1800.],
            center_px: [1600., 1200.],
            distortion: [0.; 5],
        };
        let apparent = LensModel::Pinhole(PinholeLens {
            distortion: [0., -0.5, 0., 0., 0.],
            ..factory
        });
        let size = (3200, 2400);
        let pose = look_at((85., 85.), 560., 20., 0.);
        let points: Vec<_> = PatternLayout::from_grid(8., 19, 19)
            .unwrap()
            .rings()
            .iter()
            .map(|ring| {
                let bed_mm = (
                    85. + 8. * ring.index.0 as f64,
                    85. + 8. * ring.index.1 as f64,
                );
                PointPair {
                    pixel: project_bed_point(&apparent, &pose, bed_mm).unwrap(),
                    bed_mm,
                }
            })
            .collect();
        assert!(!stable_over_frame(&apparent, size));
        let fit = fit_camera(&points, size, Some(factory)).unwrap();
        assert_eq!(fit.lens, LensModel::Pinhole(factory));
        assert!(fit.worst_error_mm < 0.2, "{fit:?}");
    }

    #[test]
    fn starts_from_the_bsl_factory_lens() {
        let factory = PinholeLens {
            focal_px: [1700.0, 1620.0],
            center_px: [1684.0, 1222.0],
            distortion: [-0.12, 0.04, 0.0008, -0.0005, -0.005],
        };
        // This camera differs a little from its factory numbers.
        let truth = PinholeLens {
            focal_px: [1717.0, 1717.0 * 1620.0 / 1700.0],
            center_px: [1690.0, 1215.0],
            distortion: [-0.115, 0.038, 0.0008, -0.0005, -0.005],
        };
        let scene = scene(
            (220.0, 220.0),
            (0.0, 0.0),
            LensModel::Pinhole(truth),
            look_at((110.0, 110.0), 300.0, 20.0, 0.0),
            (3264, 2448),
        );
        let opts = RenderOptions {
            seed: 6,
            ..RenderOptions::default()
        };
        let pairs = detected_pairs(&scene, &opts);
        let fit = fit(&scene, &pairs, Some(factory));
        let truth_error = describe("bsl", &scene, &fit, &pairs);
        let LensModel::Pinhole(lens) = fit.lens else {
            panic!("expected a pinhole fit: {fit:?}");
        };
        for axis in 0..2 {
            let ratio = lens.focal_px[axis] / truth.focal_px[axis];
            assert!((ratio - 1.0).abs() < 0.02, "focal {:?}", lens.focal_px);
        }
        assert!(fit.typical_error_mm < 0.2, "{fit:?}");
        assert!(truth_error.0 < 0.2, "against truth {truth_error:?}");
    }

    #[test]
    fn refuses_points_that_do_not_fit_one_camera() {
        let scene = overhead_scene();
        let mut pairs: Vec<PointPair> = scene
            .layout
            .rings()
            .iter()
            .filter_map(|ring| {
                let bed = (ring.center_mm.0, ring.center_mm.1);
                project_bed_point(&scene.lens, &scene.pose, bed)
                    .map(|pixel| PointPair { pixel, bed_mm: bed })
            })
            .collect();
        let n = pairs.len();
        assert!(n > 400);
        let beds: Vec<_> = pairs.iter().map(|pair| pair.bed_mm).collect();
        for (k, pair) in pairs.iter_mut().enumerate() {
            pair.bed_mm = beds[(k * 7 + 3) % n];
        }
        let started = Instant::now();
        let result = fit_camera(&pairs, scene.size_px, None);
        eprintln!("fit took {:?}", started.elapsed());
        assert_eq!(result, Err(FIT_FAILED.to_string()));
        // Too few points, or points that are not numbers, are refused the same way.
        assert_eq!(
            fit_camera(&pairs[..5], scene.size_px, None),
            Err(FIT_FAILED.to_string())
        );
        let mut broken = beds
            .iter()
            .map(|&bed| PointPair {
                pixel: project_bed_point(&scene.lens, &scene.pose, bed).unwrap(),
                bed_mm: bed,
            })
            .collect::<Vec<_>>();
        broken[10].pixel.0 = f64::NAN;
        assert_eq!(
            fit_camera(&broken, scene.size_px, None),
            Err(FIT_FAILED.to_string())
        );
    }

    /// `count` detected pairs picked at random (seeded) from the whole
    /// picture, each pixel moved by extra noise of about 0.15 px (a rougher
    /// board or camera than the renderer's).
    fn pick(pairs: &[PointPair], count: usize, seed: u64) -> Vec<PointPair> {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut pool = pairs.to_vec();
        for i in (1..pool.len()).rev() {
            pool.swap(i, (next() % (i as u64 + 1)) as usize);
        }
        pool.truncate(count);
        // Uniform in +-0.26 px has a 0.15 px standard deviation.
        let mut noise = || ((next() >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * 0.52;
        for pair in &mut pool {
            pair.pixel.0 += noise();
            pair.pixel.1 += noise();
        }
        pool
    }

    /// Bed distance between the true camera and the fit at every ring the
    /// true camera sees: root mean square.
    fn ring_error_against_truth(scene: &Scene, fit: &CameraFit) -> f64 {
        let (w, h) = (scene.size_px.0 as f64 - 1.0, scene.size_px.1 as f64 - 1.0);
        let (mut sum, mut count) = (0.0, 0usize);
        for ring in scene.layout.rings() {
            let bed = (
                scene.origin_mm.0 + ring.center_mm.0,
                scene.origin_mm.1 + ring.center_mm.1,
            );
            let Some(pixel) = project_bed_point(&scene.lens, &scene.pose, bed) else {
                continue;
            };
            if !(0.0..=w).contains(&pixel.0) || !(0.0..=h).contains(&pixel.1) {
                continue;
            }
            let back = bed_point_from_pixel(&fit.lens, &fit.pose, pixel)
                .unwrap_or_else(|| panic!("fit cannot place pixel {pixel:?}"));
            sum += (back.0 - bed.0).powi(2) + (back.1 - bed.1).powi(2);
            count += 1;
        }
        (sum / count as f64).sqrt()
    }

    #[test]
    fn few_points_do_not_hide_their_error() {
        let scene = overhead_scene();
        let pairs = detected_pairs(&scene, &RenderOptions::default());
        for count in [30, 60] {
            for seed in 1..=5 {
                let few = pick(&pairs, count, seed);
                let fit = fit(&scene, &few, None);
                let true_typical = ring_error_against_truth(&scene, &fit);
                let (_, true_worst) = error_against_truth(&scene, &fit);
                eprintln!(
                    "{count} points, seed {seed}: {:?} reported typical {:.4} worst {:.4}, \
                     true typical {true_typical:.4} worst {true_worst:.4} mm",
                    match fit.lens {
                        LensModel::Pinhole(_) => "pinhole",
                        LensModel::Fisheye(_) => "fisheye",
                    },
                    fit.typical_error_mm,
                    fit.worst_error_mm,
                );
                assert!(
                    fit.typical_error_mm >= 0.5 * true_typical,
                    "{count} points: reported {} but truly {true_typical}",
                    fit.typical_error_mm
                );
                assert!(true_worst < 0.5, "{count} points: true worst {true_worst}");
            }
        }
        // Fewer than 30 points are refused.
        assert_eq!(
            fit_camera(&pick(&pairs, 29, 1), scene.size_px, None),
            Err(FIT_FAILED.to_string())
        );
    }

    #[test]
    fn leaves_out_a_few_wrong_pairs() {
        let scene = overhead_scene();
        let mut pairs = detected_pairs(&scene, &RenderOptions::default());
        let pitch = scene.layout.pitch_mm;
        // Two rings credited to their neighbour's place, one pixel far off.
        pairs[100].bed_mm.0 += pitch;
        pairs[300].bed_mm.1 += pitch;
        let middle = (
            (scene.size_px.0 as f64 - 1.0) / 2.0,
            (scene.size_px.1 as f64 - 1.0) / 2.0,
        );
        let central = (0..pairs.len())
            .min_by(|&a, &b| {
                let d = |k: usize| (pairs[k].pixel.0 - middle.0).hypot(pairs[k].pixel.1 - middle.1);
                d(a).total_cmp(&d(b))
            })
            .unwrap();
        pairs[central].pixel.0 += 360.0;
        let fit = fit(&scene, &pairs, None);
        let truth = describe("three wrong pairs", &scene, &fit, &pairs);
        assert_eq!(fit.dropped_points, 3, "{fit:?}");
        assert!(fit.typical_error_mm < 0.2, "{fit:?}");
        assert!(truth.0 < 0.2, "against truth {truth:?}");
        assert_pose_close(&scene, &fit);
    }
}
