# Camera calibration

Beam Bench can align a fixed overhead camera to the laser workspace and correct
the perspective of an angled view. It can line the camera up from a pattern
the laser burns, or from points you click. The nine-point setup also
corrects the curved edges caused by wide-angle lenses.

## Line up from a lasered pattern

This is the easiest way to line up the camera. The laser burns a grid of
rings, and Beam Bench finds them in the camera picture. It works out the lens
and where the camera sits, and tells you how accurate the result is.

1. Open the **Camera** panel and select the camera.
2. Select **Align Camera**, then choose **Laser a pattern** at the top.
3. Put a flat piece of cardboard or wood on the bed. The width and height
   start at the whole work area (on a galvo, the field). Make them smaller if
   your board is smaller. The board must be at least that size. Focus the
   laser on the board's surface before placing the pattern. Keep that focus
   until you have photographed the rings. On a galvo laser, adjusting the focus
   also moves the camera.
4. Select **Place pattern**. The pattern appears on the canvas as the
   **Camera pattern** layer, and Beam Bench takes a picture of the clean board.
   If **Start From** is not **Absolute Coords** on a gantry laser, or rotary
   is on, the dialog says so. Change that before the burn.
5. Close the dialog. Turn off **Output** on your other layers, so only the
   pattern burns. Set the Camera pattern layer's power and speed for a light
   mark on your material. Aim for thin, closed outlines. Cutting through
   the sheet can remove the centers of the rings. Frame the pattern and
   start it from **Laser Control**. Leave the board where it is.
6. After the burn, reopen **Align Camera**. The placed pattern takes you
   straight to **Capture**. On a galvo laser, switch off the front laser-power button
   to clear the positioning dots and leave the work light on. Select **Line up**
   to take a new picture. This takes a few seconds.
7. In **Verify**, check that the dots sit inside the burned rings. The dots
   show where the proposed alignment places the design in the photo. Move
   the dialog aside to compare the pattern with the overlay on the canvas.
   The Camera panel shows **Unsaved changes** until you save or close.
   The result shows the number of rings used, typical and worst errors,
   and the lens correction applied. Fisheye measurement is experimental.
   Outside the measured area the picture is estimated.
8. Select **Save**, or **Line up again** to take a new picture and try once
   more. You do not need to place the pattern again: while the Camera pattern
   layer is on the canvas, **Line up** is offered, even after a restart.

When you save, Beam Bench removes the Camera pattern layer from the canvas, so
it does not burn with your next design. **Undo** brings it back. A dashed
outline shows the measured area on the canvas for about 15 seconds, or until
you click the canvas.

If something is wrong, for example too few rings are found, the dialog says
what to do instead of showing a result. The saved alignment stays as it was.

On a Gweike G3, a pattern near the middle of the picture may give a poor
estimate of lens distortion at the edges. In that case Beam Bench can keep
the factory lens correction and use the rings to measure the camera's
position and angle. **Factory lens correction applied** identifies this result.

#### If the three double rings are hard to see

If the center is obscured but the grid spans the full pattern, Beam Bench
can use the two other double rings to determine which way the grid faces.
It asks for help if more than one orientation fits.

Keep the sheet in place. Check that the entire grid is visible and evenly
lit. **Line up again** takes a fresh picture without another burn.

If Beam Bench finds enough of the grid, **Mark rings manually** opens a
close-up of the same picture. The three double rings form an L, which may be
turned or mirrored. Click the corner first, the double ring one space away
second, then the one two spaces from the corner. **Undo** backs up one click.
Select **Solve** to check the order and fit the camera using the detected
rings. Your clicks tell Beam Bench which way the grid faces. Check the preview
before saving.

#### Thick material

A pattern line-up is exact on the surface the pattern was burned on. For a box
or a thick board, type its thickness in **Material thickness** in the Camera
panel. Beam Bench redraws the picture for the top of the material, with no new
burn. Set it back to 0 when the material comes off.

This is an estimate: thick material can be about 1 mm off near the edges of
the picture. The box is switched off for an alignment made another way,
because only a pattern line-up measures where the camera sits. Saving a new
pattern line-up sets the thickness back to 0.

If the three clicks do not identify the reference rings, check the order
and try again. If the grid center is lost, choose **Line up again** to take
a new photo without burning another pattern. Recovery of broken double
rings has been tested offline with saved photos.

A Gweike G3 has no **Material thickness** box. Its camera moves with the
head when the laser focuses, so the top of the material stays where the
pattern was.

The point-by-point steps below still work, under **Click points**, and so
does automatic alignment on a Gweike G3.

## Before you start

- Mount the camera securely where it can see the full usable workspace.
- Set the camera focus and keep the same capture resolution you intend to use.
- Place clearly visible marks at known workspace coordinates. For the
  nine-point setup, distribute the marks across the bed in a 3 by 3 grid. Keep
  them away from the exact edge so they are easy to see and select.
- Do not move the camera, bed, or mount after calibration.

## Calibrate the camera

1. Open the **Camera** panel and select the camera.
2. Select **Capture New Image** to capture a current image. Beam Bench reports
   whether it is opening, warming up, capturing, or saving the camera image.
3. Select **Align Camera**, then **Click points**.
4. Choose **Wide-angle setup (9 points, recommended)**. Use the four-point
   quick setup only when the lens has very little visible distortion.
5. Select each numbered point. Enter the known workspace X and Y coordinates
   of its physical mark, then click that same mark in the camera image. The
   active point advances automatically. The camera markers and bed-reference
   markers use the same numbers and colors. With an intact camera pattern
   parallel to the workspace axes, Beam Bench fills in the coordinates of
   the corner rings. Nine-point setup also uses the middle ring on each
   edge and the center ring. Check the coordinates if using other marks.
6. Select **Solve**. A lower RMSE value means the selected points agree more
   closely. With the overlay on, you can move the dialog aside to check
   the result on the canvas. Closing without saving restores the old overlay.
7. Select **Save Alignment**.
8. Check the result against a few known positions across the bed before relying
   on the overlay for a job. Small final placement changes can be made with the
   overlay adjustment controls.

Beam Bench keeps unfinished alignment points for the current captured image if
the dialog is closed accidentally. Pressing Enter advances between numeric
fields; it does not close the alignment dialog.

## Gweike G3: automatic alignment

A Gweike G3 can place its camera picture by itself, with no marks to click.

Each Gweike G3 has its own factory camera calibration. It describes the lens and
where the camera sits over the work surface. **Set up galvo laser** copies it
from the settings the software that came with your laser saved on the same
computer. For a galvo laser that was added earlier, Beam Bench looks for it the first
time you align, and takes it only when it finds exactly one and it belongs to
the same machine. Otherwise it asks you to run setup again.

1. Put something flat and plain under the middle of the lens, at least the
   size of a postcard, and focus on it.
2. Close the lid and switch on the laser-power button on the front of the laser.
   The positioning light draws nothing while that button is off.
3. Connect to the laser. Open the **Camera** panel and select the laser's own
   camera.
4. Select **Capture New Image**.
5. Select **Align Camera**, choose **Align automatically** at the top, then
   select the **Align automatically** button.

Beam Bench takes a few pictures, draws an outline about 40 mm across with the
positioning light for a few seconds, and takes a few more. Only the mirrors
move. It finds the outline in the pictures, saves the alignment and captures a
new image. The dialog stays open while this runs, and **Stop** in it ends the
run. On Linux it has not been run with a galvo laser yet.

If the camera does not see the whole outline, Beam Bench says so and changes
nothing. The usual causes are the laser-power button being off, and a
workpiece that is too small, uneven or patterned.

The alignment is measured on the surface that was in focus. Check it against
a framed job before relying on it, and align again after focusing on material
of a different height. The point-by-point steps above still work for a galvo laser and
replace the automatic result.

### Using a calibration file by hand

The **Read Parameters** operation of the software that came with your laser
retrieves the connected Gweike G3's `ccd/calib1/calib.calib`. Beam Bench can use this
file with the `LP-OCM-G160U2C-J` camera and a BSL machine profile.

In the Beam Bench configuration directory, copy the file to
`camera-calibrations/<machine-profile-id>/g3-<camera-index>.calib`.
The profile ID and selected camera ID appear in `settings.json`. For example,
the camera ID `camera-native:0` uses `g3-0.calib`. Capture at the resolution
recorded in the file and follow the alignment steps above. **Solve** shows
**Factory lens correction applied** when the dimensions match and the solver
uses the file. Saving the alignment keeps the lens parameters with the profile.

The file describes the lens. The measured marks locate the work surface in
the camera image. Use additional marks at the same height to check placement.

## If the overlay is still inaccurate

- Repeat the setup with points spread across more of the visible bed.
- Make sure every image point was paired with the correct workspace
  coordinate.
- Improve lighting and use smaller, sharper reference marks.
- Recalibrate after changing the camera position, focus, mount, or capture
  resolution.
- If the center is accurate but the edges curve away, use the nine-point setup.
- If a new capture times out, try **Capture New Image** again. Beam Bench retries
  recoverable camera startup failures once and keeps the last good image and
  alignment active if the replacement still fails.

Calibration affects the camera overlay only. It does not change machine steps,
homing, job coordinates, or laser motion.
