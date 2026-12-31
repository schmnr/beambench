//! Place the laser's own camera picture on the bed by itself: frame one outline with
//! the positioning light, find it in the camera's pictures, and save where
//! the bed lies. Only the mirrors move. No laser output is switched.
use super::{Ordering, SessionState, WaitOwner, autofocus, sdk};
use crate::context::ServiceContext;
use crate::error::{ServiceError, ServiceResult};
use crate::ops::camera::bsl_auto_align::{
    CameraPose, OUTLINE_MM, alignment_points, keep_brightest, outline_pixels, place_outline,
};
use crate::ops::camera::bsl_lens::{self, FACTORY_CAMERA};
use crate::ops::machine::active_profile;
use crate::ops::planning::{bed_field_point, outline_preview};
use crate::runtime::MachineSessionHandle;
use beambench_common::CameraAlignment;
use beambench_common::geometry::Point2D;
use beambench_core::MachineProfile;
use beambench_core::galvo::GalvoProfileSettings;
use beambench_galvo::bsl::calibration::GridCorrection;
use beambench_galvo::bsl::mirror::MirrorList;
use image::RgbImage;
use std::sync::{Arc, atomic::AtomicBool, mpsc};
use std::time::{Duration, Instant};

const NO_CALIBRATION: &str = "Beam Bench has no camera calibration for this laser yet. Run Set up galvo laser again to import it.";
const STOPPED: &str = "The camera alignment was stopped.";
/// Pictures before the outline is framed, and while it is.
const PICTURES_WITHOUT: usize = 2;
const PICTURES_WITH: usize = 3;

/// The pictures without and with the outline, each the brightest of several.
struct Pictures {
    without: RgbImage,
    with: RgbImage,
}

/// Ends the framing when the run leaves early, also by a panic.
struct StopOnDrop<'a>(&'a AtomicBool);

impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// Frame `list` on the idle laser and photograph the bed before and during.
/// Stop, Emergency Stop and disconnect end it and park the mirrors.
fn frame_and_photograph(
    ctx: &ServiceContext,
    generation: u64,
    camera: &str,
    list: &MirrorList,
    grid: &GridCorrection,
) -> ServiceResult<Pictures> {
    let (cancel, requests) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let (confirmed, frame_idle) = mpsc::channel();
    let port = {
        let mut session = ctx
            .session
            .try_lock()
            .map_err(|_| ServiceError::busy("The laser is busy."))?;
        let Some(MachineSessionHandle::Bsl(board)) = session.as_mut() else {
            return Err(ServiceError::invalid_state(
                "Connect the laser before aligning its camera.",
            ));
        };
        board.require_framing()?;
        board.reap_wait();
        if board.wait.is_none() && board.state().0 != SessionState::Ready {
            // A run that just ended leaves the board state unread until the next poll.
            board.poll().map_err(ServiceError::machine)?;
        }
        if board.state().0 != SessionState::Ready || board.marking_started || board.wait.is_some() {
            return Err(ServiceError::invalid_state(
                "The laser must be idle to align its camera.",
            ));
        }
        board.wait = Some(WaitOwner {
            cancel,
            released,
            frame_idle: Some(frame_idle),
            busy: Arc::new(AtomicBool::new(true)),
            paused: Arc::default(),
            returning_lift: Arc::default(),
            leave_lift: Arc::default(),
        });
        board.cover_trial = None;
        board.previous_inputs = None;
        board.port_path.clone()
    };
    // Set by Stop, and whenever this run leaves early, so the framing ends.
    let stop = AtomicBool::new(false);
    let ended = || {
        ctx.shutting_down.load(Ordering::Acquire)
            || ctx.emergency_stop_generation.load(Ordering::Acquire) != generation
    };
    let window_camera = cfg!(target_os = "macos")
        && ctx
            .camera_agent_bridge_connected
            .load(std::sync::atomic::Ordering::Acquire);
    let brightest_of = |count: usize, cancelled: &dyn Fn() -> bool| -> Result<RgbImage, String> {
        let mut picture = autofocus::fresh_frame(ctx, camera, window_camera, cancelled)?;
        for _ in 1..count {
            let next = autofocus::fresh_frame(ctx, camera, window_camera, cancelled)?;
            keep_brightest(&mut picture, &next)?;
        }
        Ok(picture)
    };
    let result = std::thread::scope(|scope| -> Result<Pictures, String> {
        let without = brightest_of(PICTURES_WITHOUT, &|| {
            if !matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                stop.store(true, Ordering::Release);
            }
            stop.load(Ordering::Acquire) || ended()
        })?;
        let _end = StopOnDrop(&stop);
        let (stop, ended) = (&stop, &ended);
        // The framing thread hears Stop itself, between two laps, however
        // long a picture takes.
        let framing = scope.spawn(move || {
            sdk::preview_outline_at(&port, list, grid, &|| {
                if !matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                    stop.store(true, Ordering::Release);
                }
                stop.load(Ordering::Acquire) || ended()
            })
        });
        let over = || stop.load(Ordering::Acquire) || ended() || framing.is_finished();
        // Let the mirrors reach the outline before the first picture.
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(400) && !over() {
            std::thread::sleep(Duration::from_millis(25));
        }
        let with = brightest_of(PICTURES_WITH, &over);
        let stopped = stop.load(Ordering::Acquire) || ended();
        let ended_early = framing.is_finished();
        stop.store(true, Ordering::Release);
        let idle = framing
            .join()
            .map_err(|_| "Framing the outline failed.".to_owned())??;
        let _ = confirmed.send(idle);
        if stopped {
            return Err(STOPPED.into());
        }
        if ended_early {
            return Err("The laser stopped framing the outline.".into());
        }
        Ok(Pictures {
            without,
            with: with?,
        })
    });
    drop(release);
    result.map_err(|error| {
        ServiceError::machine(if error == autofocus::STOPPED {
            STOPPED.into()
        } else {
            error
        })
    })
}

/// Where the bed lies in the pictures, as a camera alignment.
fn solve(
    profile: &MachineProfile,
    settings: &GalvoProfileSettings,
    pose: &CameraPose,
    pictures: &Pictures,
) -> Result<CameraAlignment, String> {
    let surface: Vec<[f64; 3]> = outline_pixels(&pictures.without, &pictures.with)?
        .into_iter()
        .filter_map(|[x, y, weight]| pose.surface_point((x, y)).map(|(x, y)| [x, y, weight]))
        .collect();
    let placement = place_outline(&surface, &OUTLINE_MM)?;
    let bed = (profile.bed_width_mm, profile.bed_height_mm);
    let image = pictures.with.dimensions();
    let points = alignment_points(pose, &placement, bed, image, |(x, y)| {
        let field = bed_field_point(profile, settings, Point2D::new(x, y));
        (field.x, field.y)
    })?;
    let mut alignment = beambench_camera::solve_warped_alignment_with_lens(
        &points,
        image.0,
        image.1,
        bed.0,
        bed.1,
        Some(beambench_common::camera::LensModel::Pinhole(pose.lens)),
    )?;
    alignment.image_width_px = Some(image.0);
    alignment.image_height_px = Some(image.1);
    alignment.centered_bed_mm = Some([bed.0, bed.1]);
    Ok(alignment)
}

/// Align the active laser's camera by itself and save the result.
pub fn align_bsl_camera(ctx: &ServiceContext, generation: u64) -> ServiceResult<CameraAlignment> {
    // A calibration file does not grant permission to move the mirrors.
    // Reject unsupported profiles before even opening the camera.
    let initial = active_profile(ctx)?;
    if super::e3_layout_only(&initial) {
        return Err(ServiceError::invalid_state(super::E3_LAYOUT_ONLY));
    }
    if initial.firmware_type == "bsl" && !super::marking_profile_supported(&initial) {
        return Err(ServiceError::invalid_state(super::NEEDS_OWN_SETTINGS));
    }
    crate::ops::galvo_io::require_frame_profile(&initial)?;
    let _ = crate::ops::camera::reconcile_active_profile_camera(ctx);
    let profile = active_profile(ctx)?;
    if initial.id != profile.id
        || initial.preset_id != profile.preset_id
        || initial.firmware_type != profile.firmware_type
        || initial.galvo != profile.galvo
    {
        return Err(ServiceError::invalid_state(
            "The galvo profile changed during the camera alignment.",
        ));
    }
    let settings = profile
        .galvo
        .as_ref()
        .filter(|_| profile.firmware_type == "bsl" && !profile.rotary_enabled)
        .ok_or_else(|| {
            ServiceError::invalid_state("Select a flat galvo profile to align its camera.")
        })?;
    let camera = profile
        .selected_camera_id
        .clone()
        .ok_or_else(|| ServiceError::invalid_state("Select the laser's own camera first."))?;
    if crate::ops::camera::ensure_device(ctx, &camera)?.display_name != FACTORY_CAMERA {
        return Err(ServiceError::invalid_state(
            "Select the laser's own camera to align it automatically.",
        ));
    }
    let factory = bsl_lens::factory_camera(&profile, &camera, true)?
        .ok_or_else(|| ServiceError::invalid_state(NO_CALIBRATION))?;
    let pose = factory
        .surface
        .and_then(|(turn, shift)| CameraPose::new(factory.lens, turn, shift))
        .ok_or_else(|| ServiceError::invalid_state(NO_CALIBRATION))?;
    let corners = OUTLINE_MM.map(|(x, y)| Point2D::new(x, y));
    let (list, grids) = outline_preview(&profile, settings, corners)?;
    let pictures = frame_and_photograph(ctx, generation, &camera, &list, grids.framing()?)?;
    if pictures.with.dimensions() != factory.size {
        return Err(ServiceError::invalid_state(
            "The camera did not provide the picture size its calibration was made for.",
        ));
    }
    let alignment = solve(&profile, settings, &pose, &pictures).map_err(ServiceError::machine)?;
    let current = active_profile(ctx)?;
    if current.id != profile.id
        || current.firmware_type != profile.firmware_type
        || current.preset_id != profile.preset_id
        || current.selected_camera_id != profile.selected_camera_id
        || current.galvo != profile.galvo
        || current.rotary_enabled
    {
        return Err(ServiceError::invalid_state(
            "The galvo profile changed during the camera alignment.",
        ));
    }
    crate::ops::camera::save_measured_alignment(ctx, camera, alignment)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::camera::bsl_lens::{made_up_calibration, parse_factory};
    use image::Rgb;

    fn made_up() -> (MachineProfile, GalvoProfileSettings, CameraPose) {
        let settings = GalvoProfileSettings {
            field_width_mm: 170.,
            field_height_mm: 170.,
            ..Default::default()
        };
        let profile = MachineProfile {
            bed_width_mm: 170.,
            bed_height_mm: 170.,
            firmware_type: "bsl".into(),
            galvo: Some(settings.clone()),
            ..MachineProfile::default()
        };
        let camera = parse_factory(&made_up_calibration(true)).unwrap();
        let (turn, shift) = camera.surface.unwrap();
        let pose = CameraPose::new(camera.lens, turn, shift).unwrap();
        (profile, settings, pose)
    }

    #[test]
    fn status_only_bsl_alignment_is_rejected_before_camera_or_mirror_access() {
        use crate::bsl_runtime::{E3_LAYOUT_ONLY, NEEDS_OWN_SETTINGS};
        use beambench_core::galvo::GalvoSource;
        for (sources, preset_id, reason) in [
            (vec![], None, NEEDS_OWN_SETTINGS),
            (
                vec![GalvoSource::default()],
                Some("commarker_cox"),
                NEEDS_OWN_SETTINGS,
            ),
            (
                vec![GalvoSource::default()],
                Some("xlaserlab_e3_7w_150mm"),
                E3_LAYOUT_ONLY,
            ),
        ] {
            let (mut profile, _, _) = made_up();
            profile.galvo.as_mut().unwrap().sources = sources;
            profile.preset_id = preset_id.map(str::to_owned);
            let ctx = ServiceContext::with_settings(beambench_core::AppSettings {
                active_profile_id: Some(profile.id),
                machine_profiles: vec![profile],
                ..Default::default()
            });
            let error = align_bsl_camera(&ctx, 0).unwrap_err();
            assert_eq!(error.message, reason);
        }
    }

    /// Where a bed position shows in the made-up camera: the field lies
    /// turned a little and off to one side of the surface the camera knows.
    fn pixel_of(pose: &CameraPose, field: Point2D) -> (f64, f64) {
        let (sin, cos) = 0.2f64.sin_cos();
        pose.pixel((
            70. + cos * field.x + sin * field.y,
            58. + sin * field.x - cos * field.y,
        ))
        .unwrap()
    }

    #[test]
    fn one_framed_outline_gives_an_alignment_for_the_whole_bed() {
        let (profile, settings, pose) = made_up();
        let without = RgbImage::from_pixel(1280, 960, Rgb([12, 14, 16]));
        let mut with = without.clone();
        for side in 0..4 {
            let (a, b) = (OUTLINE_MM[side], OUTLINE_MM[(side + 1) % 4]);
            for step in 0..400 {
                let t = f64::from(step) / 400.;
                let field = Point2D::new(a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
                let (x, y) = pixel_of(&pose, field);
                for (dx, dy) in [(0, 0), (1, 0), (0, 1)] {
                    with.put_pixel(x as u32 + dx, y as u32 + dy, Rgb([60, 90, 230]));
                }
            }
        }
        let alignment = solve(&profile, &settings, &pose, &Pictures { without, with }).unwrap();
        assert_eq!(alignment.centered_bed_mm, Some([170., 170.]));
        assert_eq!(
            (alignment.image_width_px, alignment.image_height_px),
            (Some(1280), Some(960))
        );
        let warp = alignment.image_warp.as_ref().unwrap();
        assert_eq!(warp.pinhole_lens, Some(pose.lens));
        assert!(alignment.rmse_mm < 0.05, "{}", alignment.rmse_mm);

        // A bed position far from the outline shows where the alignment says.
        let bed = Point2D::new(150., 30.);
        let (x, y) = pixel_of(&pose, bed_field_point(&profile, &settings, bed));
        let (x, y) = pose.lens.undistort_pixel((x, y)).unwrap();
        let (nx, ny) = (x / 1280. * 2. - 1., y / 960. * 2. - 1.);
        let h = warp.homography;
        let w = h[6] * nx + h[7] * ny + h[8];
        let out = (
            ((h[0] * nx + h[1] * ny + h[2]) / w + 1.) * f64::from(warp.output_width_px) / 2.,
            ((h[3] * nx + h[4] * ny + h[5]) / w + 1.) * f64::from(warp.output_height_px) / 2.,
        );
        let t = &alignment.transform;
        let seen = (
            t.scale * out.0 + t.translation_x,
            t.scale * out.1 + t.translation_y,
        );
        assert!(
            (seen.0 - bed.x).abs() < 0.4 && (seen.1 - bed.y).abs() < 0.4,
            "{seen:?}"
        );
    }

    #[test]
    fn without_the_outline_nothing_is_solved() {
        let (profile, settings, pose) = made_up();
        let dark = RgbImage::from_pixel(1280, 960, Rgb([12, 14, 16]));
        let pictures = Pictures {
            without: dark.clone(),
            with: dark,
        };
        assert_eq!(
            solve(&profile, &settings, &pose, &pictures).unwrap_err(),
            crate::ops::camera::bsl_auto_align::NO_OUTLINE
        );
    }
}
