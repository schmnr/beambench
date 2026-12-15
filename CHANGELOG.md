# Changelog

## Unreleased

- Galvo lasers have a Cylinder correction switch in the Laser panel, for
  marking flat artwork on a round object that stays still under the lens,
  such as a tumbler, a pipe or a ring, without a rotary. Enter the object
  diameter, choose the axis the surface curves along, and tick Inside of a
  ring for an inner surface. Beam Bench then bends lines, fills, images, 3D
  Sliced passes and wobble so that distances in the artwork match distances
  measured around the surface, and the framing light traces the same bent
  outline. Mirror distance is saved with the laser and starts as an estimate
  from the lens size: measure it for the best accuracy. The panel shows the
  usable width and how far out of focus the furthest edge sits. Artwork that
  reaches further round than the object can take is refused with a message.
  Place the object under the centre of the work area. Focus and brightness
  still fall off toward the sides: neither is compensated. The switch is
  saved in the project and is off by default, and with it off jobs are sent
  exactly as before. The preview shows the artwork as drawn. Not yet
  confirmed on a physical laser.
- The Frame section has a Selection only switch. When it is on, Frame goes
  around the selected objects instead of the whole job, on every laser. With
  nothing selected, Frame asks you to select something. The switch is off
  each time Beam Bench starts.
- A galvo frame now follows the artwork while it runs. Nudge, move, resize
  or rotate the design, or pick another frame shape, and the positioning
  light traces the new outline without stopping the frame. Arrow keys update
  as you tap, and a drag updates when you let go. If the new outline would
  leave the field, the frame keeps tracing the last one and says why under
  the button. Opening another project stops the frame. On JCZ controllers
  this needs Frame continuously switched on in the machine profile. A frame
  that is not touched is sent exactly as before. Not yet confirmed on a
  physical laser.
- Lasers with the same BSL galvo board as the Gweike G3, such as the ACMER PM
  fiber lasers, can now be set up and connected even when their board does
  not call itself SEA-LASER. **Set up Gweike G3** is now **Set up galvo
  laser** and asks no questions. It reads the laser's own settings as soon as
  it opens, from the laser over USB when this computer has no saved settings
  for it, and works out from them whether the laser is a G3. A laser with one
  laser source, without a door input or a switch between two sources, or
  whose board does not call itself SEA-LASER, is saved as Experimental, with
  the door check off when there is no door input. A galvo laser found on the
  Discovery tab offers **Set up this laser**, and **ACMER PM** in the machine
  presets of the Devices dialog opens the same setup with its name filled in.
  None of this has been run on a laser other than a G3. To tell us what
  happens on yours, use **Help > Report a Bug...**.
- On galvo lasers with a JCZ controller, the Timing group of a sub-layer has
  an End delay box, from 0 to 10000 µs. The laser waits that long with the
  beam off after the last mark of each line, before it jumps to the next
  one. The controller takes it in steps of 10 µs. Left at 0, jobs are sent
  exactly as before. Lasers on the BSL controller have no such delay, so the
  box is not shown there. Not yet confirmed on a physical laser.
- The time estimate for galvo jobs no longer counts a 300 µs wait after
  every line that was never sent, so it reads slightly shorter and closer to
  the real run time. Marking is unchanged.
- On the Gweike G3 Ultra, galvo layers have a Focus step per round setting
  beside Global passes. After each round the lift lowers the focus toward the
  material by that amount, up to 1 mm a round and 10 mm in a job, so deep
  engraving and cutting stay in focus as material is removed. The laser is
  off while the lift moves, and the lift returns to its starting height when
  the job finishes or is stopped. After a failed job or Emergency Stop the
  lift stays where it is and Beam Bench says how far below the start it
  stands. The step is saved in projects, material presets and copied layer
  settings, and the time estimate includes the lift moves. It needs a
  calibrated lift and cannot be combined with 3D Sliced. Other lasers ignore
  it. Not yet confirmed on a physical laser.
- Galvo sub-layers have Wait before and Wait after boxes in the Timing
  group, from 0 to 60 seconds. The laser is off and the mirrors hold still
  during a wait, which gives smoke time to clear or the material time to
  cool. A sub-layer waits once before its first mark and once after its
  last, not between its passes, and again in every round of Global passes.
  The time estimate includes the waits. Left at 0, jobs are sent exactly as
  before. Not yet confirmed on a physical laser.
- A galvo job on a JCZ controller no longer fails on Resume when it was
  paused for more than 25 seconds while the controller's buffer was full.
- Global passes now works on a layer with a 3D Sliced sub-layer. Each round
  runs the whole sliced sequence again, cleanup passes included, from Start
  at pass to the last pass. While such a job runs, the pass readout names the
  round as well, for example "Round 2 of 3, pass 40 of 300". A job that would
  be too large is refused with a message. Not yet confirmed on a physical
  laser.
- Image sub-layers have a Dot width correction box. It shortens each
  engraved line by the width of the beam so edges do not grow, and adds to
  the Dot Width in Device Settings. 3D Sliced images now use it as well: a
  3D Sliced sub-layer that already carried a dot width from a material
  preset will engrave slightly narrower lines than before. Left at 0,
  nothing changes.
- Image and Fill sub-layers show the line spacing a second way under Line
  Interval: DPI for images, Lines per inch for fills. Type either one and the
  other follows, in mm and inch display alike. The Lines per inch box of
  Offset Fill now shows one decimal and keeps to the range Line Interval
  allows.
- Galvo sub-layers have a folded Timing group with jump speed, jump delay,
  long jump delay and the distance it starts at, laser on delay, laser off
  delay and corner delay. A sub-layer you leave alone keeps the machine's
  timing and marks exactly as before. The values are saved in projects,
  material presets and copied layer settings, and the time estimate follows
  them. Not yet confirmed on a physical laser.
- On galvo lasers with a JCZ controller, a jump delay of zero is now sent to
  the laser. It used to be left out, so the laser kept the delay of the
  layer before.
- Galvo layers have a Global passes setting. It runs all the layer's
  sub-layers in order and then repeats the whole set, up to 500 times, which
  suits deep engraving and cutting metal. Each sub-layer's own Passes still
  runs inside every round. The preview, time estimate and progress use the
  real repeated job, and the number is saved in projects, material presets
  and copied layer settings. A job that would be too large is refused with a
  message. Not yet confirmed on a physical laser.
- The preview draws a fill or image that is repeated unchanged only once, so
  jobs with many passes preview faster. The time estimate still counts every
  pass.
- Galvo lasers have a third frame shape, Trace. The positioning light
  follows the real outside edges of the artwork, hopping between separate
  objects, and loops until you finish framing. Images trace as their
  rectangle. The marking laser stays off, and a trace that would leave the
  field is refused before anything is sent. Not yet confirmed on physical
  hardware.
- The Library opens at once with a large art library loaded. It used to
  wait several seconds while every full-size image was read in.
- Material library groups can be folded. Click a material's heading to hide
  or show its presets, or use Collapse all. Groups are listed in name order
  with a count, and the library remembers which ones you folded.
- Deleting a material preset now shows a notice with Undo, so a slip no longer
  loses it. A new preset opens straight in its editor with the name selected
  and is scrolled into view.
- Hold the right mouse button and drag to pan the canvas. A right-click
  without dragging still opens the menu.
- In the dark theme with a white bed, the area around the bed is now a mid
  grey, not near black, so artwork parked beside the bed stays visible.
- Opening, importing or saving a large file now shows a small notice with the
  file name above the status bar while Beam Bench works on it. Quick files do
  not show it.
- Galvo Line layers have a Wobble setting. It traces small overlapping
  circles along each path to widen the cut, which helps with thin metal.
  Set the circle Diameter and the Step between circles. The preview, time
  estimate and field check use the real path. Not yet confirmed on a
  physical laser.
- Laser setup reads longer controller settings replies and explains when
  a missing power limit prevents a draft or laser mode is off. An expired
  scan clears the old device selection and draft.
- Setup reports can include a verified firmware version to distinguish
  controllers that share a USB adapter. Raw replies stay on your computer.
- Remembered laser notices use the same setup window and check the
  controller before offering setup or simulation. You can restart a
  simulation after stopping, failing or finishing it.
- The laser setup window is now only as tall as the step it shows, so the
  first step no longer has a large empty area. Resize it and it keeps your size.
- Floating panels are easier to resize. Drag the right edge, the bottom edge
  or the corner, which is larger and now shows a small grip mark.
- Laser setup can save a separate draft profile after a recognized serial
  reply. It keeps the smaller work area on each axis when sizes disagree
  and leaves the active profile unchanged.
- Try five simulated checks for GRBL, Marlin and Smoothieware without a
  connected laser. The preview shows the path and controller replies.
  Physical laser checks are still pending.
- Beam Bench can show a startup notice when a release adds a step for a
  remembered laser. Choose Later to hide it for that version. This build
  includes no new steps for remembered lasers.
- More buttons and fields share the refreshed look: the notification buttons,
  the grid spacing menu, the zoom buttons in the status bar, the machine
  profile chip, the connection button in the top bar, the remote host fields,
  the console command field, the saved position name, the font picker and the
  G3 setup and focus cards. The status bar zoom buttons and a few small
  buttons (the selection path, notification buttons and the machine profile
  chip) are slightly larger. The Library drawer's Manage button is no longer
  full width. A notification's close button is now an icon. Screen readers
  now announce the status bar zoom buttons as Zoom out and Zoom in instead of
  minus and plus.
- Adjust Image and Trace Image have the refreshed look. Their settings sit in
  headed sections, the switches are plain checkboxes and the buttons match
  the rest of the app. Every slider, field, preset and preview control is
  where it was, both windows close the same way as before, and what they send
  to the laser is unchanged. Trace Image now follows a theme switch while it
  is open.
- Small fixes to the refreshed look. Disabled buttons keep their outline, so
  they no longer disappear into the panel. The machine status dot turns teal
  and names what the laser is doing while it jogs or homes. The Devices window
  no longer repeats the tab name under the tabs, and its Connect and
  Disconnect button sits beside the connection state instead of spanning the
  window. In Run
  mode, Move and Laser Control show a plain title instead of a single tab, and
  Laser Control starts taller so more of it fits without scrolling. A layout
  you saved keeps its own sizes.
- Every Discard button now has the same neutral colour. Devices showed it in
  red, Macros and the material library in amber, and some were faint. A
  dropdown value or option too long for its box ends in an ellipsis and shows its full text when you point at
  it. In Windows high contrast mode, cards, fields, switches and the selected
  tab have a visible edge. The laser setup step list shows only the steps your
  path takes, so a Wi-Fi or network laser no longer lists What was found. The
  bug report's saved and sent windows open with keyboard focus on Done. In
  Devices, the machine preset has its own section heading. Number fields keep
  their spoken name in step with a mm/in switch.
- Tab and Shift+Tab now move between buttons and fields when one of them
  has focus, and still step through artwork when the canvas has focus.
- The bug report window, the "My laser is not listed" setup and the screen
  shown after a display error have the refreshed look. The bug report and the
  laser setup can now be moved and resized, and the laser setup shows its
  steps in a header above the step you are on. What a report contains, what
  is saved or sent, the privacy wording and how each window closes are
  unchanged.
- Labels that still showed in English in the other 22 languages are now
  translated, including the Move panel, the controller choice when
  connecting, Select Similar and several error messages. In German, the
  material test's Operation field no longer reads "Betrieb". The Grid Array
  warning now only says that counts must be at least 1. Job origin and user
  origin no longer read as "where something comes from" in several
  languages, and the laser Score operation no longer reads as a points score.
- The Preview window has the refreshed look. Its bed and surround now use the
  same colours as the main canvas: the bed is white or dark by the Dark
  workspace background setting, and Invert shows the other one. The playback
  speed uses the app's own drop-down, and the speed list and the playback
  slider have names for screen readers. Playback, the time and distance
  figures and what the job draws are unchanged.
- Preferences, Edit Hotkeys, About and the update window have the refreshed
  look. Preferences now has its tabs across the top, as Devices does, and the
  units are picked with segmented buttons. The hotkey list shows each key as a
  key chip. Every setting, button and message is where it was, and each window
  closes the same way as before. The Reset Prefs to Defaults button is no
  longer red.
- Camera Alignment has the refreshed look and can be moved and resized.
  "Laser a pattern" shows its steps in a header above the step you are on.
  The automatic alignment's Stop button is now a red outline, like the Stop in
  Laser Control. When and how the laser is used, what is sent to the machine
  and how points and rings are marked on the photo are unchanged, and each
  window still closes the same way as before.
- Machine Profiles, the Preflight Check and the Connection Diagnostics panel
  have the refreshed look. The Preflight Check can now be moved and resized,
  shows a failed check in red, and still closes the same way as before. Its
  checks and when a job may start are unchanged. Every switch in Machine
  Profiles now reads its name to screen readers, and the Delete and Discard
  buttons are no longer red.
- The Material Test, Focus Test and Interval Test windows have the refreshed
  look. Their lists use the app's own drop-downs, the recipe name and the
  saved cell's name and material fields have labels, and notices use the
  standard warning style. The grids they generate are exactly the same as
  before for the same settings. In German, a long field name such as
  "Geschwindigkeit (mm/min)" now wraps inside its column instead of covering
  the next field.
- The material library has the refreshed look, in the library drawer and as a
  panel. Each preset's Apply, Duplicate, Edit and Delete are now icon buttons,
  the editor fields have labels with their unit, and an empty library or a
  search with no results now says so. Apply, Add, Edit and Delete work exactly
  as before. Delete is no longer red.
- Fourteen small windows have the refreshed look: Unsaved Changes, Delete
  Duplicates, Dock, Resize Slots, Close Selected Paths, Artwork Outside the
  Workspace, Nest, Copy Along Path, Print, Create Barcode, Personalize Text,
  Boolean Assistant, the PDF page picker and Recovery Files Found. Dock, Resize
  Slots, Close Selected Paths and Recovery Files Found can now be moved and
  resized like the others. Each window closes the same way as before, and the
  Delete and Don't Save buttons are no longer red.
- The sub-layer header no longer has a "Collapse" button. It never hid
  anything. The numbered tabs above it switch between sub-layers.
- Laser setup now waits for your device selection, asks which serial port to
  check when several appear, and keeps unrelated devices and raw replies out
  of reports. It distinguishes saved files from sent reports and remembers
  different laser models that use the same USB adapter. Tested with simulated
  devices. Physical laser checks are still pending.
- Keys pressed while a dropdown list, a right-click menu or a dialog is open no
  longer move or delete the selected artwork. Shortcuts with Ctrl, Cmd or Alt
  still work. The sub-layer output switch is now labelled "Sub-layer output",
  so it is no longer confused with the layer's own Output switch.

- The startup screen has the refreshed frame in both themes, and keeps keyboard
  focus inside while it is open and returns it when it closes. The two cards
  look the same as before.
- The canvas has the refreshed look. The work area sits on a soft shadow, the
  area around it and the rulers follow the app appearance (light, dark or
  System, including a live change of the system setting), and "Dark workspace
  background" still decides whether the work area itself is white or dark.
  Ruler numbers use the app typeface. Selection outlines, handles, rotate
  arrows and snap guides use the teal accent. A selection box dragged from
  left to right is teal; one dragged from right to left (which also picks
  objects it only touches) stays green. The laser position marker is a ring
  with a centre dot and four ticks, coloured by the machine state (green
  ready, teal running with a soft glow, amber paused, red alarm, grey
  disconnected), in shades chosen to stand out on a white or a dark work area.
  Sizes, click areas and what each part does are unchanged.

- Laser setup carries the detected controller, port and speed into Connection.
  It checks for device changes during identification, lets you retry a busy
  port and starts a fresh USB scan after you leave network setup.
- Onboarding keeps raw replies out of later diagnostics, removes excluded
  adapters from the laser fingerprint and preserves questionnaire answers
  in large reports. Tested with simulated devices and a virtual serial port.
  Physical laser checks are still pending.

- Added a way to tell us about a laser that is not listed. Beam Bench finds
  what was plugged in and sends its details. Not yet tried on lasers we do not
  own.

- The library drawer beside the tools has the refreshed look: a raised card
  with its four tabs, named buttons and search fields, and the new empty-state
  boxes. Keys typed in a library search field or in Project Notes no longer
  reach the canvas. The Art Library delete confirmation now closes with Escape.

- The tool settings in Properties (Node Edit, Measure, Tabs, Warp, Radius Tool)
  and the Offset, Grid array and Circular array settings have the refreshed
  look: each sits under a plain heading that still folds the section away, with
  the tool's rail icon beside it. Node modes are icon buttons with tooltips, the
  Measure and Warp modes are small switches, and Apply is the main button with
  Cancel beside it. The Grid array and Circular array drop-down lists and
  checkboxes now have names for screen readers. Every value, unit and limit
  works as before.

- Arrow keys on a small switch (for example text alignment or mm | in) change
  only that switch and no longer also nudge the selected objects on the canvas.

- The text settings in Properties have the refreshed look, for a selected text
  object and for the Text tool's settings for the next text alike (both now sit
  in the same card). Point or Box, alignment, direction and circle placement are
  small switches, and Bold and Italic are two toggles you can combine. The font
  list opens on a raised card with a named search field, each font shown in its
  own face, and an empty-state box when nothing matches; keys typed there no
  longer reach the canvas, and Escape only closes the list. Picking the shape
  that is already shown changes nothing. The text box resize handle on the
  canvas is now named "Box width" instead of showing an internal name.

- The Transform section in Properties has the refreshed look: a plain
  "Transform" heading with small icon buttons, the reference point as a compact
  grid of dots and mm | in as a small switch beside it, and the X, Y, W, H,
  scale and rotation fields as matching boxes with each lock between the fields
  it governs. Every value, unit, limit and lock works as before. The reference
  point now works with the arrow keys (without nudging the selection), and the
  rotation field is named Rotation for screen readers.

- The Properties panel has the refreshed look: each group (Arrange, Vector,
  Shape, Boolean Operations, Use as Image Mask) sits under a plain heading, and
  "Select an object to edit its properties" shows as the new empty-state box.
  The Layer choice is the app's own drop-down list with each layer's colour
  mark. Show is a switch, Visible and Dual Radius are the app's checkboxes
  (Visible still shows a dash when only some objects are visible), and Group
  and Ungroup are labelled buttons. The align and distribute buttons and Group
  and Ungroup now show their keyboard shortcuts in the tooltip.

- The cut settings in the Layers panel have the refreshed look: sub-layers are
  tabs, Mode and the other choices use the app's own drop-down lists, and each
  group of settings (Vector, Raster, 3D Sliced, galvo) sits under a plain
  heading. Every setting keeps its value, range and behavior. The Cut settings
  window can now be moved and resized, and the eye on each layer tab above the
  canvas is its own button that says which layer it shows or hides.

- The top of the Layers panel has the refreshed look: a plain "Layer" heading
  with small named icon buttons, arrow icons for moving a layer earlier or later
  in the run order, and Show, Output and Air Assist as switches you can also flip
  by clicking their labels. The colour picker opens on a raised card, names each
  colour in your language, moves focus to the current colour, works with the
  arrow keys, and closes with Escape or a click outside, returning to the colour
  swatch. "No project" and "Draw or import to create a layer" show as the new
  empty-state boxes.

- The Outliner has the refreshed look: compact rounded rows, the selected row
  in soft teal, a plain heading with the help line under it, and quiet eye and
  lock buttons that tell screen readers which object they hide or lock. The eye
  and lock buttons now also work with Enter and Space when focused. The group
  path shown while editing inside a group, the overlapping-object chooser, the
  "Drop files to import" label and the text box frame have the new look too.

- The drawing tools and modifiers at the left of Design mode have the refreshed
  look: new two-tone icons, the armed tool highlighted in soft teal, thin
  dividers, and tooltips that show each tool's keyboard shortcut. The shapes
  button now works from the keyboard: Enter or Space arms the last shape, and
  the Right arrow (or Alt+Down) opens the shape list, where the arrow keys move,
  Enter chooses and Escape closes. Shape list rows show their shortcuts.
  Right-click menus open with no item highlighted (the first arrow key picks
  one) and show shortcuts in the same form as the menu bar.

- Right-click menus have the refreshed look and work fully from the keyboard:
  arrow keys move, Enter or Space chooses, Escape closes, and typing a letter
  jumps to a matching item. While a menu is open, these keys act on the menu
  only. Select Similar is greyed out when nothing is selected.

- Panel docks have the refreshed look: each panel tab shows an icon, floating
  panels sit on a raised card with named Dock and Close buttons, the dock edges
  are thin lines that can also be moved with the arrow keys, and the machine
  profile chip above the right dock shows the connection state as a dot and
  tells screen readers which profile is active. The dock recovery buttons are
  now translated.

- Opening another project no longer carries an unfinished edit in the Layers
  panel's cut settings over into the newly opened project.

- The Devices dialog has the refreshed look: sections sit directly on the
  dialog, Connect is one full-width button, and every control keeps its place.

- In remote host mode, the Laser panel now shows the host machine's state,
  so an alarm on the host is visible without opening the host computer.

- The Move panel in Run mode has a new layout: a large position readout, a
  round jog dial, and a clear banner when no laser is connected or the machine
  is in an alarm. Speed and power overrides during a job now appear once, in
  the Laser panel. Hold to Fire is amber so that red means stop or alarm only.

- The Laser panel in Run mode has a new layout: a large progress readout with
  the elapsed and remaining time while a job runs, Start in the accent color,
  Resume in amber, and the feed and power overrides grouped with a Reset All
  Overrides button.

- The Camera, Macros and Console panels have the refreshed look, with clear
  empty states when no camera is found or no macros exist, and a note when the
  console is empty.

- The top bar, status bar, menus, layer tabs, dialogs and shared controls have
  the refreshed look. The connection indicator now uses one set of colors for
  machine state: green for ready, teal for running, amber for paused and red
  for an alarm.

- Dropdowns in settings and dialogs now match the app instead of showing the
  system menu, and toolbar buttons show a tooltip in the app's own style.

- The app has a refreshed look: a new typeface, a new icon set and calmer
  colors in both the dark and light themes. Layouts are unchanged.

- The Resume button on the Laser panel, job controls and quality tests no
  longer reads as a CV or résumé in German, Greek, Spanish, French, Korean,
  Brazilian Portuguese, Russian and Chinese. The Preview toolbar button now
  reads naturally in Spanish and Polish, and Frame is capitalized in Spanish.
- The remote host panel is now translated into all 22 languages. It was
  previously shown in English.
- Port, Home and Homing labels now use the machine meaning. Before, Port
  read as a harbour in 12 languages, the Laser panel Home button as a house
  or homepage in 16, and Homing as focusing, haunting or target seeking in
  several. Affected: connection and Device Settings ports, the Home button,
  homing settings, preflight checks and the homing notification.

## 0.2.52

- When Preview or Frame finds artwork outside the workspace, Show artwork
  zooms to it. Move inside keeps its size, while Scale to fit shrinks and
  centers oversized artwork. Both edits keep nested groups together and
  can be undone in one step.

- GRBL gantry lasers can now engrave height maps with 3D Sliced
  (Experimental). Set the pass count, starting pass, scan angles, overscan
  and optional cleanup in the image layer. Progress follows the pass
  acknowledged by the controller and keeps the last pass during travel and
  Air Assist delays between slices. This allows Stop to report the pass
  reached during those transitions. Tested offline.
- Generic GRBL connections use the saved controller when identification
  is unavailable. GRBL Settings, Air Assist and 3D Sliced also recognize
  profiles with the firmware names `grbl-hal` and `fluid-nc`.
- On galvos, the macOS Laser Tools menu disables Focus Test and the
  in-app menu starts with Material Test without a leading divider.
- Fill and Material Test now support Cross-Hatch and multiple fill angles.
  Review the angle sequence and total sweeps before marking. Evenly spaced
  angle increments are rounded to three decimal places. Fill interval
  limits now match the displayed inch values.
- Machine profiles can override the app's speed units. Galvo material grids
  print the selected speed units without changing the job speed. Restoring
  the app default clears the unsaved change if no other edits remain.
  API clients can clear the override with `"speed_time_unit": null` in a
  profile PATCH request.
- The Laser panel and Preview show planned sources, pulse settings, and
  warnings for hidden output layers. Distances use the selected units,
  gantry summaries omit galvo pulse settings and remaining pass counts
  match the planner's limits. Autofocus explains which saved position it
  recalls and keeps the marking source unchanged.
- Save a cell from a galvo Material or Interval Test preview to the Material
  Library. New galvo presets use the selected layer, and saved test recipes
  and presets retain the source, frequency and supported pulse width.
  Disabled Add buttons are dimmed and cell names skip missing sources.
  Rounded fiber test cells keep minimum power within the saved maximum.
- Reset keeps layer Output unchanged. On galvo layers it also keeps the
  source, pulse settings, speed and power.
- Material and Interval tests use the preset's laser source, frequency and
  pulse width. Incompatible source settings are reported before applying.
- G3 fiber jobs round fractional power from images, scaling and test grids
  to whole percentages within machine limits. Values below 0.5% are omitted.
  Job preflight reports rounding. Diode precision is unchanged.
- Pause and Resume appear only when the connected controller supports them.
- Galvo profiles hide unused gantry controls in layers, profiles and menus.
  Sub-layer tabs show the source. Existing incompatible perforation and
  grayscale settings stay visible for correction without changing the project
  when switching machines.
- 3D Sliced Preview shows the first cleanup pass for each image. Clean whole
  image warns that it includes white areas and previously transparent backgrounds.
- Depth settings show finer line intervals. Main and cleanup frequency limits
  now take the saved G3 fiber pulse duration into account, including
  rounding at the upper frequency limit.
- Preview checks the command limit for calibrated G3 depth jobs. Time estimates
  include settling delays within long strokes.
- G3 jobs reuse the USB packets prepared at Start. The progress bar advances
  as the controller reports depth passes, including when resuming a job.
  Packet reuse and depth progress were checked offline.
- Layers now hide Air Assist when the selected controller cannot apply it
  or the profile has no configured air commands. Switching machines keeps
  the project's saved air settings.
- G3 fiber jobs sent directly over USB now include the selected pulse
  frequency. Previously, changing frequency left the job data unchanged.
  Fiber marking was confirmed on one G3. The frequency values were
  checked in the generated commands.
- G3 jobs now finish the last segment of each stroke before applying the
  next layer's pulse, power and delay settings. Checked offline.

## 0.2.51

- Camera: new **Exposure** and **Shadows** sliders next to Opacity brighten
  the camera picture on the canvas, the latest capture and the live view.
  Shadows lifts dark material without washing out light material. They
  change the picture on screen only. Double-click a slider to put it back.
- Stop now cancels quality tests even while Beam Bench is preparing the
  pattern. Changing the connection or machine settings also cancels pending
  tests. Galvo tests require a matching flat-bed profile.
- Material Test keeps two different axes when you change the operation,
  recipe or laser source. It uses the selected source’s frequency limits
  and offers only distinct pulse widths the source supports.
- Finishing a G3 test frame ignores repeated clicks. Preview is disabled
  while framing, and test errors now show the translated message.
- After stopping a G3 engraving, use **Center mirrors** on the Focus card
  to return the scanner to the center without moving the lift or restarting
  the job. One G3 acknowledged the command over USB on macOS. The final
  mirror position was not independently verified.
- On a calibrated G3, **Autofocus** and **Save focus position** center the
  mirrors first. Saving requires the camera to confirm overlapping dots
  in three pictures. Existing positions stay separate for each source.
  Autofocus warns if it reaches the saved height but cannot confirm overlap.
  The new sequence and dot checks have only been tested offline.
- During a single-source G3 job, the Job card shows the planned source
  from the compiled job. Mixed-source jobs omit the label. The display
  was tested with simulated jobs.
- If marking three rings manually loses the pattern center, **Line up again**
  lets you take a new picture. Alignment modes stay locked during capture.
- The Prepare step in camera alignment now reminds you to focus the laser
  on the material before placing the pattern and keep that focus through
  the final photo.
- Camera pattern setup now tells gantry users when to switch to Absolute
  Coords and turn off rotary without asking for a second burn up front.
- Camera alignment now guides you through burning, photographing and checking
  the ring pattern. It can recognize broken double rings and lets you mark
  three of them on the same photo when it needs help. Check the detected
  ring centers and error measurements before saving. Ring recovery was
  tested offline with saved images.
- Camera alignment retries an unstable lens correction using more of the
  factory calibration when available.
- Material Test and Interval Test now run on galvo lasers (Gweike G3 and
  JCZ boards): Start and Frame work from the test window, with the same
  checks as a normal job. On a galvo laser each side of the Material Test
  grid can also vary Frequency or Pulse width, a Laser source list chooses
  which source the test uses, and the test is placed in the middle of the
  field. Not yet run on a physical galvo laser.
- Galvo layers: the laser source and pulse width lists now show the value
  the layer uses, instead of a separate "Profile default" entry.
- The Stop button in Laser Control and in the quality test now reads as a
  plain button label in Czech, Greek, Finnish, Hungarian, Italian, Polish,
  Brazilian Portuguese and Swedish. Before, it read like an order to a
  person rather than a button.
- Deleting or switching off the active machine profile while a GRBL laser
  is connected no longer leaves the app checking jobs against a 200 × 200 mm
  placeholder. A profile is rebuilt from the size the laser reports, so
  framing and jobs that fit the real machine are no longer refused.

## 0.2.50

- Linux: when the system refuses a laser's USB port (Gweike G3, JCZ and
  Lihuiyu boards), Beam Bench now says so and offers **Allow USB access**,
  which installs the needed rule after the desktop's password prompt.
- Linux: G3 autofocus and automatic camera alignment are now offered, as on
  Windows and macOS. Not yet run with a G3 on Linux.
- Linux: a camera the system lists as "Name: Name" is shown under its name
  once.
- Galvo layers: "Profile default" for the laser source and pulse width now
  says which source and pulse width that is.
- Camera: Material thickness messages are translated, a thickness typed
  after a hand nudge of the overlay replaces that nudge, and Save and Line
  up again wait while a pattern line-up is saving.
- Switching machine profile reads the new profile's camera before its
  calibration and alignment.
- An air-assist test through the local API runs for at most 30 seconds.
- The unused shell permission is removed from the desktop app.
- Safety: framing through the local API or command line now needs the
  laser-on confirmation when the machine profile frames with the laser on,
  and framing a quality test follows that profile setting too. Raw G-code
  with a line break in it is refused. In remote mode the G3 lift, autofocus,
  camera align, frame preview, work light and return-to-home commands no
  longer act on the laser connected to this computer.
- Camera: a Material thickness still being typed is kept when the panel
  closes and is not saved onto another camera or profile.
- Stopping a 3D Sliced job on a remote host now names the pass it reached.
- After a job stops partway (the laser reset or lost power, the cable came
  out, Stop was pressed, or the computer went off), a laser with home
  switches can continue where it stopped. Beam Bench homes the laser, checks
  it is back in exactly the same place, shows the rest of the job in the
  Preview so you can pick where to restart, and burns the rest from a little
  before the stop. Frame shows where the rest will burn. Custom start
  G-code is sent again first, so air or an exhaust it switches on is back
  on. A job that cannot be continued now says why. Not yet run on a
  physical laser.
- Camera: line up the camera from a pattern the laser burns on cardboard or
  wood. Beam Bench measures every ring it sees, works out the lens and camera
  position, and shows how accurate the result is and where. Choose
  **Laser a pattern** in Align Camera. Not yet run on a laser.
- Camera: after a pattern line-up, type a **Material thickness** in the Camera
  panel and the camera picture is redrawn for the top of the material. A box
  or a thick board then lines up without burning a new pattern. It is an
  estimate: thick material can be about 1 mm off near the edges of the
  picture. Not yet run on a laser.
- On a GRBL laser, cancelling a job while the laser is moving now means
  homing again before Beam Bench relies on the laser's position. So does an
  alarm that stops the laser mid-move, such as a limit switch, even after
  Unlock. Cancelling after Pause and the alarm for a job that would leave
  the bed keep the position. Before, an Absolute Coords job, the bed edge
  check or **Return to Homed XY** could use a position the laser had lost.
- Camera live view and the latest capture in the Camera panel now show the
  same picture as the camera overlay on the canvas: corrected, placed on the
  work area and cut to it. Live view also opens the camera in the mode the
  overlay's captures are taken in, so framing and brightness match them.
  Before, live view showed the whole camera picture in a smaller camera mode,
  which could look darker, and the latest capture was shown uncorrected.
  Not yet run on a physical camera.
- Importing a file into a drawing with no layers works after a palette color
  has been picked. Before, Import failed with "Invalid ID".
- When an Ortur's motion sensor stops a job, Beam Bench now says so and
  suggests a firm, steady surface. Before, it only said the controller had
  restarted.
- 3D Sliced on a Gweike G3, or another laser with the same board, now shows
  which pass the laser is on. If the job stops, Beam Bench says which pass to
  set in **Start at pass**. The laser counts a marker sent at the start of
  each pass. Seen counting passes on one G3.
- Pressing **Stop** during a 3D Sliced job on a galvo laser now says which
  pass to set in **Start at pass**. Before, the message showed only when a
  job stopped by itself.
- On a Gweike G3, the remaining time now counts down while a job runs.
  Before, it stayed at the first estimate.
- The Feed and Power override buttons now show during a job only on a laser
  that can change them. A Gweike G3 cannot, so they no longer show there.
- A Gweike G3, or another laser with the same board, can now run as fast as
  15000 mm/s. Before, **Set up Gweike G3** limited it to 12000 mm/min
  (200 mm/s), which also slowed every job. Machines saved with that limit
  are raised when Beam Bench starts.
- If the connection to a GRBL laser loses a few lines during a job, Beam Bench
  now sends them again and the job carries on, when the laser's position shows
  none of them ran. When the job finishes, a note says it happened. Before, the job
  stopped with "The command stream is desynchronized". A constant power job
  with the laser on still stops at once, so the laser does not sit on one spot
  while Beam Bench checks. Tested with a simulated connection; not yet seen on
  a laser that drops data.
- On a Gweike G3, or another laser with the same board, the time allowed for a
  job and the remaining time now count the galvo's settling delays. Before,
  a fast job with many short lines could be stopped partway for taking too
  long. Not yet run on a laser.

## 0.2.49

- On Windows, a Gweike G3 now works directly over USB: status, Stop, reading
  the laser's settings, framing, the lift, autofocus, the work light and jobs.
  It uses the USB driver that came with the laser or WinUSB. Run on one G3
  from Windows with the laser's own USB driver and with WinUSB, where it
  marked and autofocused.
- Beam Bench no longer uses the separate G3 controller library on Windows,
  and **Set up Gweike G3** no longer asks for its folder. A G3 set up with
  that library in an earlier version shows status and Stop only until
  **Set up Gweike G3** is run again. Stage frame and Stage group are gone
  from the G3 service tools, and so are the command-line commands
  `machine stage-bsl-frame`, `machine stage-bsl-artwork`,
  `machine run-bsl-frame-once`, `machine load-bsl-grid` and
  `machine test-bsl-job-queue --sequence`.
- A Gweike G3 set up while it is connected can run jobs straight away.
  Before, Start appeared only after connecting again.
- After a Gweike G3 finishes a job, saving a focus position, autofocus,
  framing, the lift and the work light work straight away. Before, they said
  the G3 must be idle until Stop was pressed or the laser was connected again.
- **Set up Gweike G3** can read the laser's settings directly from the laser
  over USB, without the laser's own software, on macOS and Linux. Setup now
  works out the lens correction itself, so a G3 set up this way can run jobs
  on macOS and Linux. On one G3 the result matched the laser's own software
  exactly. Jobs have not been run from Linux.
- Setting up a Gweike G3 now resizes the open drawing to the laser's marking
  area, the same as switching machines does.
- The canvas no longer shows an origin cross for galvo lasers, which have no
  home corner.
- Camera live view now shows the corrected picture, the same as the camera
  overlay, when the camera has a saved lens or alignment correction. Before,
  it showed the uncorrected video.
- Gweike G3: the Frame control has a Box / Outline button. Outline traces the
  positioning light tight around the shapes of the design, like a rubber
  band, where Box goes around its bounds. Not yet run on a physical G3.
- Laser Control for galvo lasers is split into titled sections: Machine, Job,
  Focus, Frame, Light and door, and Options. Controls a galvo does not use are
  hidden: Job Origin, Show Last Position and Save G-code. Start From shows
  only when the project needs it changed.
- With a galvo laser active, the Move, Console and Macros panels, the Laser
  Position tool and the toolbar macro buttons are hidden, since a galvo has no
  head to move and takes no G-code. They come back, where you had them, when
  a gantry laser is chosen again.
- Galvo lasers count positions from the middle of the lens field, as galvo
  software usually does. The rulers, grid, grid snapping, the cursor and
  selection readout, and X and Y in Properties all read 0, 0 at the center,
  matching the job center shown under Frame.
- With Rotary Mode on, jobs, frames and previews now always start where the
  laser head is. Laser Control shows Start From as Current Position, locked,
  with a note saying why. Before, a project set to User Origin or Absolute
  Coords could not be framed or run until Start From was changed by hand,
  and the error explaining this was in English only. The project keeps its
  own Start From setting, which comes back when Rotary Mode is switched off.

## 0.2.48

- Add Experimental presets for the **xTool F1** and **F1 Ultra**, one per
  laser, for machines on older firmware. They connect with the USB cable as a
  network device, and Device Settings fills in the address and port. Newer
  machine firmware refuses this connection. None has been run on a physical
  machine by the project.
- When a network laser answers but not the way Beam Bench expects, a bug
  report now includes what it answered.
- Add presets for more machines with two lasers in one unit. Experimental,
  one preset per laser, each job selecting its laser first: **Creality Falcon
  T1C** (450 nm blue and 1030 nm infrared) and **WeCreat Lumos** (455 nm blue
  and 1064 nm infrared). The Lumos is sent one line at a time, and Beam Bench
  may show its jobs as finished early. Documentation-based, with the laser
  chosen on the machine itself: **AtomStack Kraft Dual Laser** and **ACMER P3
  IR & Diode**. None has been run on a physical machine by the project. The
  infrared beams are invisible: wear eye protection rated for both lasers.
- The Gweike G3 is no longer labelled Experimental. It has been run on one G3,
  where it framed, focused, marked with both laser sources and aligned its
  camera. On Windows, jobs still need the controller library, which Beam Bench
  does not include. Linux has status and Stop only.
- Other lasers with the same BSL galvo board as the G3 can now be tried, as
  Experimental. In **Set up Gweike G3**, tick **This is a different laser with
  the same board**. Connecting, status and Stop may work. Framing and jobs
  need the laser's own settings, which setup reads from what the software that
  came with the laser saved on this computer. A laser with one source, fiber
  or diode, is read too: setup ticks the box itself, and jobs run without
  switching a source output. Where the settings name no door input, the door
  is not watched. A laser whose settings cannot be read can still be added
  with standard values, to connect for status and Stop. None of this has been
  run on a laser other than a G3.
- Bug reports from a laser with this board now say what went wrong without
  anyone having to look it up: what setup found in the laser's settings (names
  and counts, not the files), how the machine is set up, what the board sent
  back when it did not answer as expected, and which check stopped a frame or
  a job. Use **Help > Report a Bug...** and name the laser's make and model.
- G3: the camera can now be aligned without clicking marks.
  **Align automatically**, in the camera alignment dialog, draws a small
  outline with the positioning light, finds it in pictures from the G3's own
  camera and saves where the bed lies in the picture. Only the mirrors move.
  Put something flat and plain under the lens, focus on it, and switch on the
  laser-power button on the front of the G3 first. If the camera does not see
  the whole outline, Beam Bench says so and changes nothing. This uses the
  G3's factory camera calibration, which **Set up Gweike G3** now copies from
  the laser's saved settings. For a G3 added before this version, Beam Bench
  looks for that file the first time you align, and takes it only when it is
  of the same machine. Run from a Mac on one G3 with a flat card under the
  lens, with the camera work light off and on: squares framed afterwards
  showed within 0.25 mm of their real place in the camera view, the runs
  agreed with each other within 0.25 mm across the bed, and **Stop** ended a
  run at once and left the saved alignment as it was. Not run on Windows. Not
  offered on Linux.
- Add Experimental presets for the Longer Nano Duo portable laser, one for
  each of its lasers: **Longer Nano Duo - 450 nm** (blue) and **Longer Nano
  Duo - 1064 nm** (infrared). Both are 160 × 140 mm over USB at 921600 baud
  and have not been tested on a machine. Each job first switches the laser
  into engraving mode and then selects its laser. Which command fires the
  infrared laser is worked out from the manufacturer's published firmware,
  not confirmed on a machine, so wear eye protection rated for both 450 nm
  and 1064 nm. The infrared beam is invisible. Nano Duo owners can help by
  using **Share machine test results**.
- Camera panel (macOS): the live view now shows its frame rate. It used to
  stay on "Waiting for video frames…" while the video was playing.
- G3 (macOS and Linux): the camera work light can now be
  switched there, directly over USB. **Camera work light** shows on the Laser
  panel once the G3 is connected, with **On** and **Off**, and can be used
  while the G3 is idle. `machine g3-work-light` on the command line does the
  same while Beam Bench is not connected to the G3. Run from a Mac on one G3:
  the light went on and off through the panel and from the command line,
  checked each time with a picture from the G3's own camera. Not run on
  Linux. A job after switching the light has not been run from a Mac.
- G3: the Focus card can now save the focus position that
  autofocus returns to. Focus one source on your material first, with the
  software that came with your laser or by hand. Then open **Focus position**
  on the Focus card and use **Save focus position** for that source. Beam
  Bench takes three pictures of the focus spot and saves where it is. The lift
  does not move. Autofocus is offered for a source once it has a saved
  position. **Set up Gweike G3** now also copies the height table autofocus
  needs from the laser's saved settings. A G3 that was added before this
  version has no height table yet: run setup again to add it anew. Run from a
  Mac on one G3 with a dark card under the lens: positions saved for both
  sources agreed within 0.12 mm with positions measured on that machine
  before, and autofocus returned the lift to within 0.1 mm of each saved
  position. Not run on Windows. Whether a position saved on one material
  holds on another has not been checked.
- G3 (macOS): autofocus now runs on a Mac. The Beam Bench
  window takes each focus picture with the G3's own camera, and every lift
  step is checked by a new picture. Autofocus needs a saved focus position,
  see the entry above. Run from a Mac on one G3: it focused both sources, and
  after the lift was moved 1.5 mm away it returned to the same position. The
  lift position on the Focus card is also read again without a warning right
  after a run.
- G3 (macOS): **Frame** and the lift buttons on the Focus card
  now work on a Mac, directly over USB, for a G3 that setup imported the
  factory values for. **Read axis counters**, under Service tools, works for
  any connected G3 there. Run from a Mac on one G3: it framed a 20 mm square
  and moved its lift by 0.1 mm and by 0.5 mm, up and down. On that G3 the
  outline is drawn by the machine's blue positioning light, which was on
  before and after framing as well. Beam Bench does not switch that light, and
  whether it can mark material has not been checked.
- PDF import now also converts text set in Type 1 and Type 3 fonts, the two
  kinds of embedded font it still refused. Type 1 is the older font format
  found in PDFs from typesetting and publishing tools. Type 3 fonts store
  each letter as a small drawing, which is how charts from plotting tools
  and some web pages printed to PDF carry their text. Position, size,
  spacing and colour are kept as for other fonts. A PDF is still refused,
  with the same message, when a Type 3 letter is a picture instead of a
  drawing, when a Type 1 font blends several designs, or when a character
  cannot be matched to a shape in the font.
- Add Experimental presets for the Longer Nano 6W and Nano Pro 12W portable
  lasers (100 × 100 mm, USB at 921600 baud). They are built from the
  manufacturer's published settings and have not been tested on a machine.
  Each job first switches the laser into engraving mode. Use a line interval
  of 0.06 or 0.09 mm. The Nano Duo is not included yet: the commands that
  choose its blue or infrared laser are not published. Nano Duo owners can
  help through **Request a machine preset**.
- PDF import now accepts files that use colour profiles. Before, a PDF whose
  colours or pictures were tagged with a colour profile was refused, which
  included every PDF saved through the Mac print dialog. Profiled and
  calibrated gray, RGB and CMYK colours are read as the plain colour with the
  same numbers. Lab, palette, spot and pattern colours are still refused.
- PDF import now accepts cropped pages. Before, any PDF page with a crop
  box was refused, even when the crop showed the whole page. Beam Bench now
  imports the part of the page a PDF viewer shows and cuts artwork off at
  the crop edge. Rotated pages are still refused.
- PDF import no longer refuses a file over settings that do not change its
  shapes: curve smoothness and colour conversion hints, overprint, and a
  form box written with its corners in reverse order.
- PDF import now converts text to outlines by itself when the PDF contains
  its fonts. Before, any PDF with live text was refused with a message asking
  you to convert the text to paths first. This works for TrueType and CFF
  (OpenType) fonts, including the two-byte kind that web browsers and office
  programs write, and keeps position, size, spacing, rotation and colour.
  Each block of text arrives as one shape per colour. Hidden text is skipped,
  and the structure tags those programs put around text no longer block the
  import. A PDF is still refused with the same message when a font is not
  included in the file or a character cannot be matched to a shape in the
  font, so letters are never dropped or drawn wrong. The other limits of PDF
  import are unchanged.
- G3 (macOS): **Set up Gweike G3** can now import a G3's own
  factory values on a Mac, and a G3 set up this way can run jobs from the Mac,
  directly over USB with no controller library. Setup reads the settings
  through the software that came with your laser, which has to be installed
  on the same Mac. In that software, connect to the G3 and use Read Parameters
  first. That software is built for Intel processors, so a Mac with Apple
  silicon also needs Rosetta. Only one version of that software is recognised
  so far. Other versions are refused with a message and nothing is read.
  Run from a Mac on one G3 with prepared test jobs, where both sources
  marked. A machine set up on the Mac itself has not marked yet.
- Fix GRBL lasers that could not be reconnected after an alarm with the laser
  on, for example a limit switch hit while framing. Beam Bench took the power
  value an alarmed controller keeps repeating for a live beam and refused to
  connect until the laser was switched off and on. It now connects, shows the
  alarm, and lets you stop and unlock from the app. A laser that reports its
  beam on or a job running outside an alarm is still refused, and that message
  is now translated and says what to do.
- G3 (64-bit Windows): **Set up Gweike G3** can now import a
  G3's own factory values. It reads the settings the software that came with
  your laser saved on the same PC: field size, both lens correction tables,
  power curves, pulse settings, the door input, the source switch and the lift
  steps. It shows what it found and where each value came from before saving a
  new machine. In that software, connect to the G3 and use Read Parameters
  first. Only one version of that software is recognised so far. Other
  versions are refused with a message and nothing is read. Run on one G3,
  where the imported machine framed, moved the lift and marked with both
  sources. Jobs still need the controller library, which setup cannot supply.
- G3 (Windows): fix a crash when the lift was stepped twice, or a second
  operation followed Frame or Stop, in one connection. Beam Bench now keeps
  one hold on the controller for the whole connection.
- G3: an imported fiber source offers the pulse widths the G3 manual lists,
  including 100 ns, as well as the width saved on the laser.
- G3: add **Set up Gweike G3** to Device Settings, on the G3's
  row under Discovery and on the Profiles tab. It adds the G3 as a named
  machine with a standard 110 mm field and its fiber and diode sources, so a
  connected G3 shows up by name with its panel. On Windows it is also where
  you choose the controller library folder, which is then saved with the
  machine. A G3's lens settings and library folder are now read from its
  machine profile.
- G3: **Stop** now works on macOS and Linux. It sends the
  controller's stop command directly over USB, which also switches laser
  output off, and waits for the controller to report idle. **Test Stop with a
  12-second wait** works there too. It runs a list that only waits, so nothing
  moves and nothing fires. Run from a Mac on one G3, idle and during such a
  wait. Stopping a job that marks has not been run from a Mac, because jobs
  cannot be started there yet.
- G3: connect to the G3 on macOS and Linux for status only.
  Beam Bench finds the controller, connects directly over USB with no
  controller library, and shows whether it is idle, running or paused.
  **Read G3 board status** and **Read G3 inputs** work there, as do
  `machine read-bsl-board-status` and `machine read-bsl-ports`. Framing, focus
  and jobs still need Windows, and the Laser panel says so. Run on one G3
  from a Mac, not yet on Linux.
- G3: rearrange the Laser panel for the G3. Job controls stay
  at the top. Below them are the work light and door check, a **Lens field**
  map that shows where the job sits in the field with its size and center,
  **Frame** and **Check job**, and a **Focus** card with the lift position,
  lift buttons and autofocus. The setup readouts and practice runs are now in
  a **Service tools** section that opens on demand and lists its answers in
  one **Results** list.
  The lift position is a relative counter, not a height, and is labelled
  that way. **Finish Framing** now reports "Framing stopped" in place of
  "Emergency stop sent".
- G3: add a **Door check** switch to the Laser panel. Turn it
  off to engrave items that do not fit under the cover. It is saved with the
  machine profile, and the panel shows a warning for as long as it is off.
- JCZ galvo (Experimental): replace the three first-use steps with one
  notice. Before the first connection to a board, Beam Bench says that we do
  not own every machine, that this driver has not been run on a real one, and
  that it is used at your own risk. Start is no longer locked until a pointer
  dry run, and the first mark is no longer limited to 30% power. The **Reset
  first-use checks** button and the matching command-line and Local API
  commands are removed. A board whose notice was already accepted is not
  asked again.
- Add Windows USB support for the Gweike G3: board status, job
  start and stop, framing, lift and autofocus controls, camera positioning and
  the work light. On one G3 it has cut paper with the diode source and marked
  black aluminum with the fiber source. On Windows, jobs need a separate
  controller library that Beam Bench does not include. The door input check
  has not been shown to detect an open cover, so do not rely on it.
- Camera panel: add a live view of the selected local camera.

- Galvo machines: new Experimental "3D Sliced" image mode. It engraves a
  grayscale height picture in up to 1000 passes, with optional cleanup
  passes, a pass counter and "Start at pass" to continue a stopped job.
- Keep 16-bit gray when a picture with more than 8 bits per channel is
  imported. It was reduced to 8 bits before, which cost a height picture its
  fine levels.
- Choose a laser source for each cut entry on a galvo machine with more than
  one source, and color the job preview by source. Both controls appear only
  when the active machine is a galvo or the project already has galvo
  settings.
- Add `beambench-cli job dry-run --galvo-profile FILE` to simulate a flat
  galvo job on the virtual board and count marking segments for each laser
  source. It needs no machine and installs no profile.
- Let a galvo machine profile's maximum speed go above 50,000 mm/min in the
  profile editors. The step buttons lowered a faster galvo speed to that
  limit before.
- Clear a cut entry's saved galvo source, frequency and pulse width when the
  local API sends `"galvo": null`. The old values came back after saving and
  reopening the project before.
- Include the USB specification and device release numbers of an attached
  galvo controller board in bug reports, so boards that share a USB ID can be
  told apart.
- List USB devices that carry the BSL controller family's USB ID in Device
  Settings under Discovery, for identification only. **Inspect BSL USB** and
  `beambench-cli machine inspect-bsl-usb` read the device's USB interfaces
  and endpoints without sending controller commands. Beam Bench cannot
  connect to or control a BSL board.
- Set the frequency and, on a source that offers it, the pulse width of each
  cut entry on a galvo machine. An empty field uses the laser source's
  default.
- Add **Laser source limits** to the Machine tab of Device Settings for a
  galvo machine profile: maximum power, frequency range and default, and
  whether a fiber source is a MOPA with an adjustable pulse width. The limits
  can be changed while disconnected and apply from the next connection.
- Note in bug reports when the computer slept while Beam Bench was open, with
  the time and length of the sleep. A USB connection that fails after sleep
  can then be told apart from a cable or driver fault.
- Fix mistranslated tab and focus labels. In most languages the **Tabs** tool,
  its menu item and hint, and **Tab Pulse Width** used the word for a window
  tab. They now use the word for the small uncut bridges that hold a part in
  the sheet. **Adjust Tab Height** in Resize Slots now names the joint's tab in
  French, Polish and Slovenian. **Focus Test** no longer reads as a test of
  concentration in Japanese, Korean, Polish and Turkish, and its menu item and
  dialog title now match in every language.

## 0.2.47

- Apply changes made to a group to the artwork inside it. Resizing or scaling
  a group from the Transformation panel, hiding it, changing its layer, power
  scale or cut priority, and locking it from the menu now reach every member.
  A hidden group is left out of the job, and the Layer list shows the layer of
  the group's artwork. A group's selection box stays fitted to its artwork
  after edits made inside the group.
- Explain a Windows USB serial adapter failure (Windows error 31) in plain
  language when connecting: replug the cable, try another USB port or cable,
  then reinstall the laser's USB serial driver. The message no longer falls
  back to raw technical text. Diagnostic reports now show whether the CH340
  opening recovery ran and which of its steps Windows rejected.
- Add USB presets for the Creality Falcon Pro 10W (400 × 415 mm), Falcon A1C
  5W and 10W (150 × 150 mm) and Falcon A1 Pro 20W (358 × 268 mm). Physical
  testing is pending.
- List the USB identity of an attached galvo marking controller board in bug
  reports. The listing is read only: Beam Bench does not open the board or
  send it anything.
- Add **JCZ galvo (Experimental)** for galvo marking machines with a JCZ LMC
  controller board (`9588:9899`) and a fiber or CO2 source, under the Direct
  USB connection. **This driver has never been run on a physical machine by
  the project.** It was built from an open-source reference and tested against
  a virtual board only, so physical testing is pending and owner reports are
  welcome. It supports vector marking, binary fills, pointer framing, pause,
  resume and stop. Three first-use checks apply to each board: a warning
  before the first connection, a pointer dry run (one frame and one Stop
  while framing) before Start unlocks, and a 30% power limit on the first
  mark. They are remembered per board across app updates, and **Reset
  first-use checks** in the connection form clears them. Boards that need
  firmware loaded into them are refused. Other galvo boards are not supported.
- Rename the **Direct USB (Lihuiyu)** connection to **Direct USB**, because it
  now lists two kinds of board.
- Stop the machine when Beam Bench is quit from the macOS menu or with Cmd+Q
  while a job is running. Quit with nothing unsaved used to leave at once, so
  the controller kept running whatever it had buffered. Quit now goes through
  the same path as closing the window, which stops the machine first.
- Keep **Stop** reachable while a remote host is running a job. **Laser
  connection** can no longer be switched back to **This computer** during a
  host job, and the toolbar **Stop** button stays visible when a status check
  from the host is missed.
- Keep Emergency Stop, Cancel, Disconnect, the test-fire safety timeout and
  window close working after an internal error. One crash while a job was
  running could leave every stop control failing until the app was force
  quit. A crash inside a running job now stops the machine, disconnects and
  reports the job as failed.
- Stop the laser when a remote host's terminal or SSH session closes, and when
  its Windows console window is closed. The host used to end without sending
  a stop. To keep a host running after logging out, run it as a service.
- Limit the local API's recovery cleanup to recovery files in the Beam Bench
  recovery folder. It used to delete any file path it was given. Asset import
  through the local API now checks that a file really is the image or drawing
  its name claims, and refuses files over 256 MB.
- Show a warning when settings cannot be saved to disk, for example when the
  disk is full or the settings folder cannot be written. Changes used to look
  saved and then be gone at the next launch. A settings change that the app
  rejects from the grid spacing, corner radius and language controls is now
  shown as well.
- Update four dependencies with published security advisories: `cookie` in
  the desktop app, and `minimatch`, `cross-spawn` and `ws` in the development
  tooling. None of the tooling packages ships in the app.
- Keep machine profiles when one saved value cannot be read. A single
  unreadable value, for example one written by a newer version, used to reset
  the whole profile list. Now only that value falls back to its default, the
  rest of the profile and every other profile stay, and Beam Bench names the
  profiles to check before running a job.
- Add **Restore Kept Settings** to the Preferences section of Settings. It
  appears when Beam Bench has kept a copy of a settings file it could not
  read, and brings back the settings and machine profiles from that copy. The
  settings it replaces are kept as a file in the settings folder.
- Refuse a damaged project file with a clear message instead of crashing. A
  project with a layer that has no cut settings, or with unusual characters
  in a layer color, could close the app on open.
- Stop a preference change from undoing a machine profile, recent file,
  saved position or image preset that was saved at the same moment.
- Start Beam Bench when its settings folder is read-only, full or on a drive
  that does not allow file locks. It used to exit without a window. It now
  starts as a single window and says that settings may not be saved.
- Keep the window responsive while a large job is being prepared. Status
  checks used to wait for the job to finish planning, which froze the window
  and held Emergency Stop behind them. They now answer at once from the last
  known progress. Exporting G-code for a large job no longer freezes the
  window either.
- JCZ galvo (Experimental): a connection that has asked to be reconnected,
  for example after a lost reply, now keeps asking after a confirmed stop
  instead of returning to ready. Jobs are fed to the board at the fast rate
  used for other streaming controllers. The waits for the board to accept
  more data and to confirm a stop are now lengths of time (25 seconds and 2
  seconds) instead of numbers of status checks. This driver has still never
  been run on a physical machine by the project.
- Remote host and local API: a token set in `BEAMBENCH_API_TOKEN` is now
  required on the local-only listener too, not only in network mode. Before,
  a host run behind an SSH tunnel ignored its token, so any program on the
  host computer could use the laser. With the token, the host also accepts a
  request that names a forwarded port, so the SSH tunnel setup in the remote
  host guide now works as written. A token that is set but too short stops
  the API from starting instead of being ignored. The host says at startup
  whether it requires a token. The network path is still plain HTTP.
- Use the artwork as it is drawn when moving the laser to a selection, moving
  a selection to a page corner or to the laser, and zooming to a selection.
  A rotated or scaled object was measured before its rotation and scale, so
  the laser head or the artwork could end up away from the visible corner.
- Send macros to the controller one line at a time, waiting for each line to
  be acknowledged before sending the next. A long macro could overfill the
  controller's input buffer and lose lines without any sign. A macro now
  stops at the first line the controller rejects or does not answer and says
  which line that was. Emergency Stop and Disconnect end a running macro.
  Console commands, a second macro, Home, test fire, Start and Frame are
  refused with a clear message until the macro finishes. The command-line
  `macros run` waits for the whole macro and reports the same failures.
- Refuse to save over a project file that another window or program changed
  after this window opened or last saved it. Two laser windows with the same
  project open could silently overwrite each other's work. Save As with a new
  name keeps both versions.
- Check whether an update can be installed from this window before
  downloading it. A second laser window used to download the whole update and
  only then say that updates are installed from the first window.
- Explain once, in each additional laser window, that it started with a copy
  of the settings and machine profiles and does not share later changes,
  custom materials, macros or art libraries with the other windows.
- Report an xTool D1 stop honestly when disconnecting. Disconnecting a D1
  during a job showed the notice meant for the xTool M1 ("keeps running its
  job") although the D1 is stopped on disconnect, and that notice hid a stop
  that had failed. A D1 that stops gets no notice now. One that could not be
  confirmed stopped gets the same "may still be running, use the physical
  stop" warning as an unconfirmed Emergency Stop.
- Warn when the connection to any controller is lost while the machine is
  moving or firing without a job (work started at the machine, a jog, a test
  fire or a console command) and the automatic stop could not be confirmed.
  Before, only "connection lost" was shown. A cable pulled from an idle
  machine still raises no stop warning.
- Include the artwork inside a selected group when exporting or printing a
  selection. Export Selection to SVG, DXF, PDF, EPS or AI and Print Selection
  left grouped artwork out, so a selected group produced an empty file.
- Offer a newer version when Beam Bench opens but its window fails to load.
  The update check used to live only in the window, so a version that could
  not show its window could never receive the fix. The "Beam Bench Could Not
  Start" dialog now looks for a newer version and offers to install it.
  Nothing is installed unless you choose Install Update. If the update cannot
  be installed from that window, the dialog names the version and the
  download page. No check is made when "check for updates at startup" is
  turned off.
- Remove the undocumented `POST /api/v1/machine/frame` route of the local
  API. It duplicated `POST /api/v1/jobs/frame` but did not start the job's
  background streaming, so a frame started through it could stall on a host
  without the desktop window. Use `POST /api/v1/jobs/frame`, which the
  command line and the documented agent surface already use.
- Translate the messages people report most, and stop offering Report on
  plain instructions. Seventeen messages are now recognized by a stable code
  instead of their English wording and shown in your language, among them
  "the machine is still moving", "this tool works on shapes, lines and text",
  "that click was too far from the outline", the camera permission message and
  three PDF import limits. Messages that only tell you what to do next, such
  as artwork outside the workspace or a shape on an image layer, no longer
  show the Report button. Anything that may be a real fault still does. The
  password-protected PDF message no longer asks you to contact the developers
  of a library.
- Local API and command-line error text for those messages now starts with
  the code in square brackets, for example `[machine_not_idle]`. The sentence
  after it is unchanged.
- Add a Manual connection option for USB serial lasers whose normal connection
  fails during detection. Open it under Connect, choose the controller type
  and confirm the maximum power value. Beam Bench then opens the chosen port
  at the chosen speed only: it does not try other speeds, reset the
  controller or read its settings. It still asks the controller for its
  status once and refuses a machine that is moving or firing. Power comes from
  the machine profile, which you confirm, because the controller is not
  asked. Stop, Emergency Stop and the other safety checks work as with a
  normal connection. Only GRBL-compatible controllers are offered. The normal
  Connect is unchanged. The "laser did not answer" and "controller not
  recognized" messages now point to this option.

## 0.2.46

- Show an unavailable cursor and explain why when an Outliner drop would move
  artwork to an incompatible layer.
- Clarify the difference between USB Serial for GRBL and direct USB for
  Lihuiyu controllers in the connection picker.
- Keep longer translated Settings tab labels readable and translate the
  machine selector’s empty state in Simplified Chinese.
- Add a USB preset for the stock AlgoLaser Alpha MK2 20W with a 400 × 410 mm
  workspace, front-left origin and M8/M9 air assist. Physical testing is pending.

- Add a CNC 3018 Pro laser preset for the Awoopecker V3.1 controller with limit
  switches, a 300 × 180 mm workspace and rear-left homing.
- Update i18next to 27.2.7 to address GHSA-6jcc-5g8w-32mx.
- Expand Ortur and Aufero USB presets with separate Laser Master 2 S2
  workspaces for the 10 W diode and 1.3 W infrared heads, additional Laser
  Master 3/3 LE and Aufero Laser 2 modules, and six factory extension profiles.
  Physical testing is pending.

- Give slow USB serial ports up to one second per write to accept the first
  GRBL status query. Retry failed writes on the same port for a two-second
  window and require a fresh status reply before connecting. Connection
  diagnostics include the port and driver error if the writes keep failing.

- Add ten Two Trees USB presets for legacy TT and TTS engravers, the TS1 Mini,
  TS2 40W, TS2 20W/40W Max and TS3 10W flatbed. Identify the TTS-55 Pro by
  its 5.5W module and explain how to position jobs on machines without
  homing switches. Physical testing is pending.

- Run USB lasers independently from one computer. Choose File > Open Another
  Laser Window and connect each window to a different serial port. Each copy
  keeps its own settings and crash recovery. Its title shows the connected port.
  Use the first window for network controllers and software updates.

- Add Monport K40 GRBL 2.0 and K40 Pro 40W USB presets with a 300 x 200 mm
  workspace and rear-left origin. Include setup guidance and framing,
  vector/raster output and saved-settings tests. Physical testing is pending.

## 0.2.45

- Add 18 Artilume USB presets for documented T1, T1-P, U1 and A4 modules,
  including 1064 nm IR options. Preserve each model's X/Y travel and homing
  setup. Physical testing is pending.

## 0.2.44

- Add 33 AtomStack USB presets, including Swift 7W/12W and documented original,
  Pro, Max, P1, Kraft Lite, Hurricane and Glacier configurations. Retain separate
  baud rates, workspaces, power modes and air commands by model. Physical
  testing is pending.
- Update remembered USB baud when applying a machine preset so reopening Device
  Settings uses the selected model's connection speed.
- Keep resized rounded and concave rectangle outlines consistent with tab
  placement, previews and cutting paths, including older projects and clones.
  Recheck tab hits at click time and remove highlighted markers at their
  actual positions, avoiding stale-selection and zoom-related failures.
- Import SVG colors onto matching layers automatically, as with PDF and AI.
  Preserve existing cut settings and create ordinary Line layers for new colors.
  Retain label colors, multicolor text and reused text copies. Exclude image
  and tool operations from color matching and avoid unused fallback layers.
  Keep layer colors when exporting SVGs so importing them again retains the
  separation. Honor explicit permission to import onto a selected tool layer.
- Use Finish Framing to end continuous framing after the current lap and its
  return move. Red Stop still interrupts immediately.
- Move grouped artwork with its selection box when editing X or Y in the
  Transformation panel.
- Add USB machine presets for the original Creality CR-Laser Falcon 5W, 7.5W
  and 10W with a 400 x 415 mm workspace. Physical testing is pending.

## 0.2.43

- Choose which page to import from a multipage PDF through File > Import or
  drag and drop. Single-page PDFs import directly. PDFs with no readable pages
  show a separate message. The picker and error are available in all 23 languages.
- Separate routine USB status checks from job replies on the Creality Falcon2
  Pro 40W to reduce interruptions during long engraving jobs. The reproduced
  freeze passed a simulated retest. Confirmation on the physical laser is pending.

## 0.2.42

- Fix a timing issue where a routine GRBL status check could take a reply
  intended for a job that had just started, causing the job to stop later.
  This update is ready for a retest on the reported Falcon2 Pro 40W.

## 0.2.41

- Add Help > Tutorials & Practice Files, linking to the Beam Bench lessons,
  videos and practice downloads from both desktop menus in all 23 languages.
- Remove consecutive duplicate rapid moves from generated GRBL G-code.
- Use the selected framing speed for the laser-off approach and return moves,
  including continuous frames, instead of rapid travel.
- Start frames at the nearest point on their perimeter so edge and corner job
  origins close each lap without retracing a side. Stop and Cancel remain immediate.
- Apply image and object transforms to job-origin bounds so scaled artwork
  frames and engraves at the intended Current Position or User Origin.

## 0.2.40

- Add desktop controls for serial numbers, date/time text and CSV personalization
  under Tools > Personalize Text and Text Properties. Preview each result, choose
  rows or copy counts, and set horizontal and vertical spacing before generating
  editable text copies. Undo or redo the complete batch in one step.
- Keep CSV data with the project, validate headers and row ranges, and preserve
  quoted, multiline and Unicode values. Generated serial numbers and dates stay
  fixed while the original text retains its reusable personalization settings.
- Fix Copy Along Path opening without its options from the native desktop menu.
  Use the existing controls to choose copies and rotation along a guide.
- Fix Art Library saves reporting a thumbnail error after artwork was already
  saved. Refresh saved artwork correctly and restore missing vector thumbnails.

## 0.2.39

- Retain confirmed framing requests, rejection reasons and command history in
  diagnostic reports, including after Stop, Disconnect or routine status polling.
  Keep the existing framing controls and confirmation behavior. These diagnostics
  help investigate framing failures; the reported RAY5 unexpected movement is
  not yet explained.
- Replace Go Machine Zero with Return to Homed XY. Return X/Y to the position
  measured after successful homing, with the laser off and the selected feed,
  and leave Z unchanged. Refuse the return when its homing reference is lost or
  position-report units are unknown.
- Read UTF-16 SVG files and SVGs with declared legacy encodings. Preserve the
  same decoding when importing compressed SVGZ files and editable text.
- Reject manual GRBL homing when the controller reports `$22=0`, matching the
  existing automatic-homing guard. Keep Current Position framing available on
  machines without homing switches.

## 0.2.38

- Update the lint tooling's minimatch dependency to fix a newly reported
  pattern-processing denial of service.

- Fix Linux AppImages failing to start for ordinary users because the packaged
  launcher lacked execute permission. Audit stored permissions before signing.
- Use native Linux camera capture instead of the WebKit camera portal. Keep
  capture off the UI thread, with bounded reads and frame-format validation.
- Show the selected local or remote connection destination in Device Settings.
  Hide local connection controls in remote mode and provide an explicit switch.
- Preserve custom tool-layer names and entry IDs when opening projects or
  restoring recovery files.
- Restore Material Test fill visibility and keep overscan motion separate from
  burn geometry. Place speed labels outside the grid using resolved glyph bounds.
  Corrected labels can shift the grid within a job centered by its full bounds;
  sample sizes, spacing, speed and power remain unchanged.
- Add a documentation-based Creality Falcon A1 10W USB preset with a 381 x 305 mm
  workspace. Physical machine testing is pending.

## 0.2.37

- Update ZIP dependencies and reject project archives with conflicting local
  and central file headers. Keep compatibility with projects saved by 0.2.36.
- Remove the updater's unused legacy ZIP dependency while retaining the
  shipped Windows, macOS and Linux update formats.

- Discover live Windows serial device interfaces even when the port is missing
  from the legacy setup-class and registry lists. Keep USB device information.
- Recover a missing Windows COM alias by opening its exact live serial device
  interface. Preserve baud and control settings, and stop on access errors or
  conflicting device registrations.

## 0.2.36

- Continue GRBL baud detection when Windows rejects serial settings, keeping
  later baud rates and the classic GRBL reset fallback reachable. Preserve
  missing-port, access-denied and I/O failures.
- Disable serial Connect when the selected port is absent from discovery. Keep
  saved port preferences so the same port can be selected when it returns.
- Include Windows registry-only COM ports even when SetupAPI finds the same
  number of ports or more. Preserve USB information for ports found by both.

## 0.2.35

- Run desktop jobs on a stationary Beam Bench host with a USB-connected laser.
  Transfer the project, preview and preflight against the host's machine profile,
  then start explicitly. Jobs continue when the laptop disconnects, and reconnecting
  does not replay Start. Host setup is documented for Linux and Windows.
- Recover Windows CH340 serial initialization failures while preserving the
  requested baud rate and complete port settings. Connection diagnostics retain
  the original native Windows error when recovery is unavailable.
- Fix fresh Windows installations failing with a missing `MSVCP140.dll`.
  Desktop and CLI release executables now include their C and C++ runtime.
  Windows CI verifies actual startup with those runtime DLLs blocked.
- Handle Windows host Ctrl+Break through the clean controller shutdown path.
- Update Rustls to 0.23.46 and backport the GLib string-iterator safety fix to
  the compatible GTK3 dependency. Test the GLib fix with optimizations enabled.
- Refresh the repository overview, platform downloads, Windows build instructions,
  remote-host documentation and release information.

- Keep Craftgineer and PrintCutCarve artwork previews on a white background
  so black and transparent designs remain visible in dark mode.

## 0.2.34

- Connect Craftgineer and PrintCutCarve accounts from the Library or the new
  Connected accounts page in Preferences. Both Library tabs stay visible
  before connecting. Free and paid accounts can use their own available files.
- Browse, search, preview and insert saved Craftgineer files and PrintCutCarve
  designs. PrintCutCarve free samples saved to My Downloads appear in its
  connected library. Inserted artwork remains in the local project offline.
- Use browser sign-in and optional secure account storage. A verified paid
  subscription to either connected service hides the startup ad. Remembered
  paid access works offline until its verified end date; free files and pack
  purchases keep the ad.
- Add documentation-based USB presets for ACMER P1 S Pro 6W/10W,
  P2 10W/20W/33W and S2 Pro 36W/48W, with model-specific workspaces and
  translated setup guidance. Physical testing is pending.
- Import vector PDFs that retain unused text spacing or scaling commands.
  Actual PDF text still requires conversion to paths before importing.

## 0.2.34-rc.3

- Keep Craftgineer and PrintCutCarve Library tabs visible before connecting,
  with account prompts and a compact two-column tab layout.
- Add Connected accounts in Preferences. Connection progress and the remember
  choice stay in sync with the Library, and account changes apply immediately.
- Prepare fresh signed packages for integration and platform testing.

## 0.2.34-rc.2

- Add PrintCutCarve pack browsing and original SVG imports alongside Craftgineer.
  Free and paid accounts can connect to their own available library files.
- Hide the startup ad for a paid subscription verified through either connected
  service. Remember its verified end date in the OS password store for bounded
  offline use. Free files and individual pack purchases keep the startup ad.
- Prepare signed packages for account and platform validation. This candidate
  does not publish a release or advance the stable update manifest.

## 0.2.34-rc.1

- Add the optional Craftgineer library connection for active paid subscribers.
  Browse, search, preview and insert saved SVG, PNG, JPEG and WebP files in the
  Library drawer. Inserted artwork is saved locally with the project.
- Use browser sign-in and the operating system's password store, with a
  session-only option when secure storage is unavailable. Recheck access and
  the destination project before inserting a downloaded file.
- Prepare signed candidate packages for account and platform validation. This
  candidate does not advance the stable update manifest.

## 0.2.33

- Fix Linux AppImages failing before startup on newer distributions when the
  bundled systemd library overrides the host library required by the launcher.
  Remove that library from the package while retaining the Ubuntu 22.04 build
  baseline and existing camera, font and update-relaunch compatibility.
- Linux releases must now start the final signed, unmodified AppImage and reach
  the actual frontend on Ubuntu 22.04, 24.04 and 26.04 before upload. Record
  both Kubuntu packaging incidents and the required regression checks.

## 0.2.32

- Add Experimental native USB support for stock xTool D1 5W/10W and D1 Pro
  5W/10W/20W/40W blue-diode modules at 230400 baud. Include four USB presets,
  physical-button start/resume, acknowledged streaming, required laser-off
  framing and confirmed stop. Public vendor protocol evidence and emulator
  tests are recorded; physical validation is pending.

- Add Experimental native Wi-Fi support for stock xTool D1 5W/10W and D1 Pro
  5W/10W/20W/40W blue-diode modules. Verify file readback, use physical-button
  start and ordered status confirmation, and require a laser-off frame before
  Current Position jobs. Include stock-module presets and protocol evidence.
  Physical validation is pending; accessory modes remain deferred.

- Add 24 documentation-based GRBL USB presets across Ortur/Aufero, AtomStack
  Pro V2, standard Creality Falcon2, Sculpfun S10/S30/Ultra and Two Trees
  TTS/TS2 configurations. Use model-specific workspaces, power modes and
  documented S30 air control. Guidance is translated in all 23 languages;
  physical testing is pending.
- Add documentation-based USB presets for Longer RAY5 5W, 20W and 40W,
  and Laser B1 20W, 30W and 40W. Use model-specific workspaces, M3 for
  RAY5 40W, and M8/M9 air control for B1. Physical testing is pending.
- Add a Longer RAY5 10W preset for GRBL 1.1 USB controllers, with documented
  workspace, origin, baud and power scale. Physical testing is pending.
- Linux AppImages recover from the environment inherited during an automatic
  update restart. Camera plugins and the bundled font policy use the new mount
  without requiring a manual quit and reopen. Custom host paths remain intact.

- Update Vite to 6.4.5 to include development-server file-access fixes.

## 0.2.31

- Fix Linux AppImage camera capture failing with "Camera not found" when the
  launcher hid installed GStreamer plugins. Restore normal host plugin discovery
  while preserving explicit user settings. Add a final-package media regression
  check so releases verify the generated launcher and a synthetic capture.

## 0.2.30

- Import CLB material library files (`.clb`) and save complete, ordered material
  recipes, including all sub-layers and their advanced settings.
- Apply kerf compensation to closed Line cuts in preview and machine output,
  including opposite offsets for nested holes. Preserve tab source information.
- Restore saved panel layouts before mounting the workspace so startup effects
  cannot overwrite panel sizes with defaults.
- Add documentation-based USB presets for Creality Falcon2 Pro 22W and 60W,
  with their respective 400 x 415 mm and 400 x 400 mm workspaces. Physical
  testing is pending. Exact model suggestions avoid ambiguous Falcon variants.

- Update vulnerable frontend test and build tooling. Document the remaining
  build-tool Braces and native Linux GLib dependency advisories.

## 0.2.29

- Panel layouts and other preferences can be saved even when the local API
  could not start because its token is invalid or its port is unavailable.
  Actual API changes still require valid configuration before they are saved.

## 0.2.28

- Put the layer color beside its name and group Show, Output, and Air Assist
  for layers with one cut setting. Compact icon buttons have a clearer enabled
  highlight; Air Assist remains independent for each setting in a cut stack.
  Use the full Output label in each supported language.
- Translate the macOS application-menu Settings command with the selected
  language, as the Settings dialog already does.
- Linux AppImage: avoid the renderer crash caused by newer system color fonts.
  The app uses monochrome font fallbacks; normal system fonts remain available.
  Respect an explicit display backend and use native Wayland when X11 is absent.
- Keep the preceding Linux startup log and include bounded, scrubbed startup
  output in feedback, so restarting after a crash no longer loses the evidence.
- Error reports retain the failed operation's name. A missing-machine-profile
  error now opens Machine Profiles directly from the notification on every
  platform, including macOS with its native menu.
- Add documentation-based USB presets for Creality Falcon2 Pro 40W and
  Two Trees TT-5.5S. The TT-5.5S uses its documented M3 constant-power mode.
  Preset guidance is available in all supported languages.
- Applying a GRBL preset after connecting keeps the controller's detected power
  scale, including in the preset preview, instead of replacing it with a default.

- Accept CR, LF, and CRLF line endings from TCP controllers, including split
  CRLF replies. Failed network handshakes now distinguish no response bytes
  from received data without a recognizable GRBL status reply.

- Offset Fill preserves holes and nested islands when “Fill shapes individually”
  is selected, even when their outlines are separate objects.

- Quitting an untouched new project no longer asks to save. Its starter C00
  layer is initialized without marking the document as changed.

## 0.2.26

- Keep asking a GRBL network controller for its status for up to 3 seconds,
  so Wi-Fi bridges that are slow to answer the first query can connect. Only
  read-only status and identity queries are sent while connecting.
- Include network controller traffic in feedback reports, as serial
  connections already do, so failed Wi-Fi connections show what the controller
  sent back.
- Opening a project that was moved or deleted now explains what happened and
  removes it from Recent Projects, instead of showing a raw file system error.
- Disconnecting during a GRBL job or jog now stops the machine first instead of
  only closing the connection, and warns if the stop cannot be confirmed.
- Emergency Stop sends the reset even when reading from the controller fails,
  before trying to reconnect.
- Emergency Stop and app shutdown no longer accept a controller that still
  reports laser output as stopped.
- Press-and-hold jogging works on machines whose coordinates are negative, and
  one press never travels more than the bed size when the position is offset.
- Pausing a GRBL job in spindle mode (`$32=0`) now turns the output off once
  the machine is holding, so a paused job never burns one spot. Resume turns it
  back on.
- A GRBL job now stops with a clear message if the controller stops answering
  for 15 seconds, instead of showing Running indefinitely. Homing commands in
  custom job G-code are allowed to take longer.
- If Pause cannot be sent, the job now stops and the machine is released,
  instead of stalling while still showing Running.
- Air-assist commands combined with other words (for example `M7 S0`) now wait
  for the controller's acknowledgement before any following motion is sent.
- Marlin, Snapmaker and Smoothieware: a job that fails partway now sends the
  controller's emergency halt (M112) instead of leaving queued moves running,
  Emergency Stop can resend it afterwards, and disconnecting during a job halts
  the machine first.
- xTool M1: Emergency Stop now confirms from the machine's own status that it
  stopped, reports an unconfirmed stop instead of assuming success, and is no
  longer held up by a slow Wi-Fi status check for more than a few seconds.
  Disconnecting during a job explains that the job keeps running on the
  machine.
- If a job fails and the automatic stop that follows also fails, Beam Bench now
  says so and asks you to use the machine's physical stop.
- Ruida and Lihuiyu recovery errors now include physical-stop guidance.
- After a USB laser is unplugged or reset, Beam Bench no longer reconnects to a
  different device that happens to use the same USB chip (common with CH340
  boards). A renamed port is followed only when it is clearly the same device.
- Replies already received from the controller are no longer lost when a later
  read fails, and USB input without line endings is now bounded.
- Press-and-hold jogging keeps moving while the button is held. It previously
  stopped itself as soon as the machine reported it was jogging.
- Test fire: if starting fails after the command may have reached the machine,
  the laser is turned back off; moving, jogging and homing are refused while
  test fire is held; and a failed laser-off during disconnect now falls back to
  a controller reset instead of being ignored.
- Emergency Stop no longer waits behind slow actions such as Check Job on a
  large image or connecting, and those actions no longer freeze the window.
- USB reconnect requires a matching device serial number before following a
  renamed port, and rejects a reused port with a different known identity.
- Failed test-fire starts retain laser-off retries when the first stop fails;
  motion stays blocked until the stop succeeds. Manual motion and fire start
  are synchronized so fire cannot begin between a safety check and a move.
- Marlin and Smoothieware now report a failed automatic emergency halt alongside
  the original job error, including physical-stop guidance.
- Reduce travel moves no longer changes layer order, mixes passes, or cuts an
  outline before the holes inside it; it now only reorders shapes within each
  layer pass.
- Fill and Offset Fill honor each object's power scale; an object set to 0%
  power no longer burns. Inner-first cutting also works when objects use
  different power scales. Mixed-power fills preserve holes and overlap
  cancellation, and burn each surviving region once.
- 180 and 270 degree scan angles engrave the image in place instead of
  rotating it, so crosshatch passes line up.
- Angled scans no longer distort images with non-square pixels. Rotated
  bitmap limits are checked before allocating memory.
- Transparent areas of images in older projects no longer engrave black.
- Remove overlapping no longer deletes shapes that only resemble another. It
  also preserves group order when objects use different power scales.
- Images and fills are placed half a line more accurately, and filled shapes
  no longer engrave slightly wider than their outline.
- Very large fills at a tiny line interval are rejected up front instead of
  exhausting memory.
- The preview shows full detail for large fills, and closed shapes count their
  final edge in distance and time estimates.
- A plan warning now explains when an image is on a layer that cannot engrave
  it. Multi-pass Offset Fill and jobs with many tabs plan faster.
- A settings, material or macro file that cannot be read is no longer replaced
  with defaults on the next save. Beam Bench keeps a copy of the original,
  restores every setting it can still read (such as machine profiles), and
  says so at startup.
- Opening an older project that mixed images and vector shapes on one layer no
  longer turns disabled or hidden artwork back on. Beam Bench now says when it
  reorganized layers.
- Restoring a crash-recovery copy keeps that copy until you save, so a second
  crash loses nothing, and Save goes back to the original project file.
- Projects from a newer Beam Bench file format are refused with a clear
  message instead of opening with settings silently dropped. Projects last
  saved by a newer version open with a warning.
- Project saves keep the file's permissions and follow symbolic links, and
  settings and projects are flushed to disk before they replace the old file.
- Importing preferences backs up the current settings before replacing them.
- PDF, EPS and AI exports are no longer upside down and now include images.
  Design exports leave out hidden layers (such as PDF clipping masks) and
  replace the destination only once the export is complete.
- DXF, EPS and AI imports are no longer upside down. Their bottom-left corner
  lines up with the bed's bottom-left, matching exports, so files round-trip.
- SVG import: text follows the document's scaling and group transforms,
  rotated or skewed text imports as outlines
  instead of disappearing, clip paths are applied, hidden shapes are skipped,
  and image links to files on this computer are no longer read.
- Very large vector files and files with more than 250,000 shapes are refused
  with an explanation instead of exhausting memory.
- Editing a node on a shape that was moved or resized no longer makes the
  shape jump back to where it was first drawn, and trimming a rotated shape no
  longer rotates it a second time.
- A failed edit now changes nothing. Previously some failures left a half
  finished change behind, such as a linked clone becoming unlinked, and
  cleared Redo. Undo after editing a clone's nodes now restores the link.
- If an edit hits an internal error it is undone, and saving keeps working
  instead of failing until the app restarts.
- Beam Bench no longer saves a project it could not open again. A change that
  would push an object beyond the range it can store is refused, and a save
  names the object with an invalid size or position instead of writing it.
- Delete inside a group (after double-clicking into it) removes only the
  selected objects, not the whole group. Deleting objects also removes them
  from their groups, and groups left empty are removed.
- Copy Along Path on a closed shape places the number of copies you asked for.
- Slow actions (import, export, offset, boolean operations, optimize, arrays,
  convert to bitmap, Nest Selected and autosave) no longer freeze the window,
  so Emergency Stop stays responsive while they run.
- Beam Bench warns when automatic recovery copies keep failing, and undo
  history is limited by memory as well as step count on very large designs.
- Grid and circular arrays and Copy Along Path are limited to 100 copies per
  axis for every caller, matching the dialogs.
- Pressing a jog button and then switching windows, closing the Move panel or
  losing the connection no longer starts a jog. Only releasing the button
  completes a tap.
- The toolbar New and Open buttons now ask about unsaved changes, like the
  menus and shortcuts.
- If a job stops with an error, the reason stays on screen until you dismiss
  it, so it is still there if you were away from the machine.
- Property fields (power, speed, line interval and others) save when you leave
  the field or press Enter, within their allowed range, instead of on every
  keystroke. Typing a value is one undo step.
- Opening a project while an earlier refresh is still loading no longer brings
  the earlier project back, refreshing no longer drops a vector's rotation,
  a nudge is never applied twice, and the machine panel no longer shows Ready
  after you disconnect.
- Switching tools or losing the pointer mid-drag puts objects back where they
  were, a two-point scale and rotate is one undo step, and a slow text or warp
  result no longer interferes with what you are doing now.
- Machine, camera, update and variable text messages are translated, and a
  save error that happens to contain the word "cancelled" is no longer hidden.
- Opening Beam Bench a second time brings the open window to the front, and
  another program using its port no longer stops it from starting. The app
  window now runs with a content security policy.
- The local API refuses requests addressed to any host other than this
  computer, which blocks DNS-rebinding web pages from reading project data.
  Allowing network devices now requires an access token
  (`BEAMBENCH_API_TOKEN`, see docs/cli.md); without one the network API does
  not start. Files served by the API cannot run scripts.
- Updated the TLS library used for updates and feedback to fix a published
  vulnerability.
- Emergency Stop is no longer held up while a large job is being prepared,
  and on the xTool M1 it is sent on its own connection so a status check or
  upload in progress cannot delay it.
- Cancelling a GRBL job now confirms the machine stopped, like Emergency Stop,
  and warns if it cannot. Cancelling while disconnected clears the job.
- Disconnecting during a job no longer reports a spurious "job failed".
- Test Fire still held when a job starts now blocks the start instead of
  running into the job.
- Custom header, footer and air-assist G-code that switches to relative or
  inch mode no longer changes how the job's own moves are read.
- Very slow speeds are written with decimals (for example F0.4) instead of
  F0, which GRBL rejects.
- Older GRBL 0.9 boards: their text error and alarm messages now stop the job
  with the controller's own message.
- xTool M1: a slow Wi-Fi reply no longer marks a running job as failed. Beam
  Bench only gives up after 20 seconds without an answer.
- Opening another project while an edit, ruler guide or material preset is
  still finishing no longer changes the newly opened project. Switching
  cameras no longer lets the previous camera's calibration overwrite the new
  one.
- Choosing an API port that is already taken keeps the API running on its
  current port. Resetting or importing preferences that cannot be applied no
  longer saves them anyway.
- The job check before starting now shows every common check in your
  language, and bed sizes, bounds, overscan and speed suggestions in your
  chosen unit (millimetres or inches).
- Connection failures now explain what to try (power, cable, USB driver,
  baud rate, other software holding the port) in your language instead of
  showing an internal code. Unconfirmed stops and lost connections show the
  safety instruction in your language too.
- Camera overlay controls require a selected machine profile and explain how
  to set one up. Failed visibility and opacity changes keep the confirmed state.
- Replies from edits and node tools are checked when they are applied, so a
  reply that arrives while another project opens cannot alter that project.
- Camera calibration and alignment saves and resets discard replies after
  switching cameras or machine profiles.
- Importing or resetting preferences and changing API settings run in the
  background, keeping the window responsive during network retries.
- Outlined SVG text uses the bundled font when system generic fonts are
  unavailable, so rotated text does not disappear on those systems.

## 0.2.25

- Translate the network connection label and job preparation/sleep warnings in
  every supported language.
- Allow GRBL and generic GRBL-compatible controllers over TCP, preserving status
  validation and firmware-choice checks. Label network connections as Wi-Fi /
  Ethernet, and stop replying to Telnet option refusal acknowledgements.
- Keep the computer awake during active or paused jobs and framing. Release the
  sleep protection when the job ends, and warn if the OS cannot provide it.
- Make Frame Continuously repeat the prepared frame until stopped, without
  changing its placement between passes. Add a framing-speed control beside
  Frame, sharing the Move panel's speed and display units.
- Clear interrupted canvas drags and panning when pointer capture is lost or
  the window loses focus. Prevent delayed node loading from reviving a released
  drag.
- Correct vertically inverted bitmaps imported from LBRN project files and
  preserve per-image power scales used by MGL calibration grids. Re-import the
  original `.lbrn` or `.lbrn2` to repair earlier imports. Saved Beam Bench projects
  are not automatically flipped, since they may contain manual corrections.
- Release failed GRBL connections when the initial engraving or framing commands
  cannot be sent, retaining diagnostic progress so a fresh connection can retry.
- Import compressed-object PDFs, nested vector forms, and embedded grayscale/RGB
  images with bounded decoding. Preserve form transforms, resource scopes, and
  clipping; apply image clipping through grouped, non-output vector masks.
- Correct PDF and PDF-compatible Illustrator orientation on the canvas while
  keeping vectors and images aligned at their original physical size. Accept
  solid-stroke dash resets. Unsupported transparency and effects still fail
  explicitly, without committing partial artwork.
- Translate port-unavailable troubleshooting guidance into Brazilian Portuguese.
- Plan large and multi-pass images with much less memory. Dense dithered
  images share one bitmap across angle passes, and GRBL jobs stream from a
  disk-backed spool in the user cache folder instead of holding the whole job
  in memory. Set `BEAMBENCH_RASTER_CACHE_MB` to change the raster cache size.
- A zero image power scale now keeps the laser off in grayscale mode instead of
  burning at the layer minimum.
- Exported G-code keeps an existing file's permissions (new files are readable
  by other accounts) and writes through symlinked destinations. Exports are not
  limited by GRBL's streaming line length.
- On Linux, suggest a BRLTTY conflict only when the port actually fails or is
  busy while BRLTTY is running, and include BRLTTY status in feedback reports.
- Very detailed images on controllers other than GRBL now fail preflight with
  guidance to reduce DPI or size, instead of running out of memory.
- Emergency Stop is sent immediately even while a job or frame is still being
  prepared, and that job no longer starts afterwards. Recheck cancellation after
  command generation and before sending the first commands. E-stop also cancels
  a pending Start during UI preview, preflight, or variable-text preparation.

## 0.2.24

- Import vector PDFs and PDF-compatible Illustrator files that use ordinary
  opaque graphics state settings. Resolve page resources and report unsupported
  transparency or effects specifically instead of rejecting every `gs` command.
- Layer speed controls follow the active machine profile's maximum speed,
  including after profile edits or switches. Slider endpoints reach the exact
  maximum in every display unit, and new speed edits respect that limit.
  Existing project speeds are preserved when changing machines, with an inline
  notice when a saved speed exceeds the selected machine's limit.

## 0.2.23

- Fix disabled Home and Home on connect for GRBL compatibility sessions,
  including the BlazeX M3 connected with a grblHAL compatibility selection.
- Report Home on connect failures as homing failures instead of network
  connection failures.

## 0.2.22

- Add a BlazeX M3 10W preset with a 200 x 150 mm workspace and GRBL defaults
  based on manufacturer documentation and an owner configuration.
- Add optional Home on connect for GRBL machines. It uses the normal homing
  command once per connection, skips rotary mode and disabled controller homing,
  and keeps machine coordinates unreferenced until homing completes.
- Explain unreferenced positions after power-on and distinguish the profile's
  Homing flag from controller settings. Bug reports now include controller
  homing enable and direction settings when available.

- Fix a canvas crash on system webviews that do not support rounded rectangle
  drawing. Selection labels, marquee counts, text-box dimensions, rounded
  rectangles, and their drawing previews now use a compatible fallback that
  preserves rounded corners.

## 0.2.21

- Numeric fields can be cleared completely while typing a replacement value.
  Leaving a field blank restores its last valid value. This also fixes feed
  rate and network port editing.
- Home is available when a homing-capable GRBL controller starts in Alarm.
  Delayed Idle replies no longer end the homing state prematurely. Active
  jobs, rotary mode, and unsupported controllers still prevent homing.
- LBRN project imports preserve curve handles on smooth nodes in `.lbrn2` files,
  preventing distorted outlines and fills when a coordinate ends with the
  smooth-node marker.

## 0.2.20

- Request missing machine presets and share owner test results from the preset
  picker without an account. Reports offer a privacy preview, optional reply
  email and save-to-file fallback, and exclude project data and logs.
- Add a documentation-based Sculpfun S9 preset with a conservative 410 x 415 mm
  workspace and stock homing/air-assist defaults. Physical testing is pending.
  Add a machine preset contribution form, evidence records, and a community
  validation process so catalog growth does not require maintainer ownership
  of every machine.
- GRBL jobs stop on controller restarts and alarm status reports, preserve
  replies received before a transport failure, and clean up failed paused
  sessions. Stall detection now respects acknowledgement progress and G4
  delays, including air-assist startup time. Confirmed stalls reset and
  disconnect the controller instead of leaving a desynchronized session Ready.
- GRBL streaming waits for acknowledgement of M7, M8 and M9 before sending
  following motion. Rejected commands identify the G-code line and retain
  the first failure, with configuration guidance for unsupported air assist.
- Connection diagnostics retain the successful controller handshake and
  transport after disconnect. A missing firmware banner no longer implies
  that a controller never replied, and network errors avoid serial baud and
  USB-driver advice. Later connection attempts retain their own diagnostics.

## 0.2.19

- LBRN project imports preserve shared curved paths and closed outlines. The
  selected object reference point now stays consistent during the editing
  session, including after another import.
- Framing, previews, and output preserve transformed groups, clones, masked
  images, and workspace placement. DXF imports respect declared units and
  report unsupported or invalid content more clearly.
- Project switching, undo, raster planning, job pause/resume/stop, and update
  handling include additional safeguards against stale state, lost edits,
  incomplete plans, and invalid placement.
- Object and layer names remain responsive while typing, and Measure
  coordinates agree with the bottom-left coordinates shown in Properties.
- The CLI gains shared desktop editing and workflow commands for project and
  vector operations, nesting, quality tests, variable text, art libraries,
  material settings, macros, machine profiles, previews, and job controls.
  Command discovery and JSON schemas support automation and AI agents.
- CLI fixes cover saved machine profiles during offline G-code export,
  negative coordinates, redirected output, paths, connection conflicts,
  confirmations, feedback, and camera rendering.
- macOS serial initialization handles inherited nonstandard baud settings
  that could cause an `Invalid argument` failure. Connection errors preserve
  the original port or transport failure instead of misreporting an
  unsupported controller protocol.
- The website documentation has been audited and refreshed for Beam Bench
  0.2, including CLI guides, screenshots, and translations.

## 0.2.18

- Machine profiles now remember the last successful serial or network
  connection, including the selected controller, and restore those choices
  after restarting or switching profiles without connecting automatically.
- Pasted network endpoints such as `10.0.1.155:8080` now populate the host and
  port correctly, including bracketed IPv6 addresses. Discovery-created
  profiles also retain the endpoint that found the machine.
- Portable machine-profile exports continue to omit local connection addresses
  and ports.

## 0.2.17

- Machine profiles with Z movement enabled now show finite `Z-` and `Z+`
  controls in the Move panel. Z jogging uses the same distance selected for XY
  movement and the profile's dedicated Z feed rate.
- Manual Z controls stay hidden for profiles without Z support and while rotary
  mode is enabled. Ruida lift-table jogging continues to use the same guarded,
  serialized motion path.

## 0.2.16

- The original xTool M1 5W and 10W can now connect through its native HTTP
  controller over Wi-Fi or the USB network interface. This Experimental adapter
  is for the original M1, not M1 Ultra.
- Vector, raster, and quality-test jobs use the M1's native ZIP upload format,
  baseplate material-thickness focusing, physical-button start, status polling,
  pause, resume, cancel, and emergency stop.
- M1 connection and job handling fail closed on inconclusive identity, unknown
  status, unsafe focus values, and ambiguous uploads. The adapter recognizes
  observed status aliases and firmware response variations without binding
  support to one firmware patch version.
- The desktop app and CLI include an xTool M1 network choice, a 385 x 300 mm
  machine preset, platform-specific USB network defaults, compatibility notes,
  and a hardware test record for community validation.

## 0.2.15

- Linux AppImages no longer bundle the older Wayland, GLib, and GStreamer
  runtime libraries that can conflict with newer Mesa drivers and abort the
  embedded WebKit interface with `EGL_BAD_PARAMETER` on Kubuntu and other
  current distributions.
- The Linux release workflow now rebuilds and signs the corrected AppImage,
  then audits its contents so a release fails if any incompatible host-level
  runtime library is reintroduced.

## 0.2.14

- Serial controller detection now preserves every probe attempt, begins with a
  non-resetting status query, and sweeps the common GRBL-family, Marlin, and
  Smoothieware baud rates. FluidNC, grblHAL, and Auto-detect are no longer
  subjected to an arbitrary DTR reset.
- Connectivity reports now distinguish a port that could not be opened from a
  port that opened but stayed silent or returned an unrecognized protocol,
  retain a larger bounded event/TX/RX history, and require the
  machine/controller model plus a short description.
- Automatically generated machine profile names no longer retain stale serial
  port suffixes after the device moves to a different port.
- Linux now saves early GTK, WebKit, EGL, and Rust startup output to a native
  diagnostics log. If the embedded interface cannot load, the native error
  dialog shows the log location and can open its folder without relying on the
  failed webview.

## 0.2.13

- Ruida (Experimental) no longer rejects every controller except one
  hard-coded RDC6442S card ID. A controller that answers the Ruida identity
  and machine-status queries can use the shared Ethernet job, framing,
  completion, cleanup, home, and finite-jog paths. RDC6445G version replies are
  identified by name, while other responding variants remain clearly marked
  as unverified.
- Experimental Ruida targets retain the controller's card ID and continue to
  require acknowledged uploads, verified controller-file cleanup, observed
  start and completion transitions, and confirmed stop behavior.

## 0.2.12

- Ruida connections now identify known controller targets through an explicit
  compatibility registry. Unrecognized variants are limited to a bounded,
  read-only fingerprint that records card, firmware, status, and network
  evidence in bug reports while refusing file upload and motion commands.
- Unknown Ruida variants now show localized connection guidance and retain the
  fingerprint in diagnostic reports so support can identify the exact target
  without asking the controller to upload a file or move the machine.

## 0.2.11

- Quality-test framing and execution now use the same physical placement for
  Absolute Coordinates, Current Position, and User Origin, including machines
  with a bottom-left workspace origin. Current Position is refreshed from the
  connected controller, and missing live or user origins now stop safely with
  clear guidance instead of falling back to an unintended location.
- Canvas rendering now keeps a stable backing surface at fractional Windows
  display scales and presents interaction overlays atomically. This prevents
  canvas clears, resizes, and redraws from briefly restoring stale artwork or
  flashing an incomplete frame.
- Release builds now run the critical planner, controller, service, and
  frontend regression suites on every platform before packaging.

## 0.2.10

- Workspace-bound and raster-overrun messages now match the selected start
  mode. Current Position tells the user to move the laser, User Origin tells
  them to move or reset the saved origin, and Absolute Coordinates continues
  to identify artwork placement. Preflight bounds, overscan, and segment-count
  messages are now localized in every supported language.
- Bug reports now retain structured GRBL alarm fields, including the alarm
  number and description, and include a larger recent serial-traffic snapshot
  so controller failures can be diagnosed from the report itself.

## 0.2.9

- Current Position and User Origin framing no longer rejects safe homed jobs
  because of a synthetic travel point outside the workspace. Frames and jobs
  now use the same object bounds for placement, including raster margins, and
  work-coordinate offsets are applied before checking physical machine edges.
  Homed GRBL output also converts Absolute Coordinates from physical bed
  coordinates into the controller's active work-coordinate frame. Preview,
  exported G-code, canvas laser positioning, framing, and burning now share the
  same workspace and job-origin conversion.
- Adjust Image now warns when legacy image and layer inversion settings cancel
  each other. Selecting either inversion control turns the other one off.
- Large error-diffusion rasters now use a rolling memory window, and raster
  preview detail sent to the canvas is bounded. Images that would create more
  than one million individual burn runs now stop with localized guidance to
  reduce DPI, physical size, or fragmentation instead of exhausting memory
  and closing the application.

## 0.2.8

- GRBL emergency-stop recovery now retries transient USB serial reconnections
  on every desktop platform and follows an unambiguous port rename by USB
  VID/PID before resending and confirming the stop. Unconfirmed stops still
  disconnect the session and require the machine's physical stop.
- Failed serial opens now preserve the previous TX/RX evidence, and connection
  diagnostics record each emergency-stop recovery attempt and its result.

## 0.2.7

- Raster images now keep their rotation, mirroring, shear, scale, and position
  through planning and laser output, so Preview matches the Design canvas.
- Adjust Image now shows object transforms and offers a bounded 1:1 sample at
  the job's planned resolution without processing the full job-sized bitmap.
- Go To coordinates now remain editable while controller position polling
  continues. Finite jog controls also re-enable sooner after two fresh Idle
  reports without issuing overlapping jog commands.
- New raster imports lock their aspect ratio by default. Saved filenames,
  project metadata, toolbar labels, and window titles now stay in sync.

## 0.2.6

- GRBL homing now remains connected while controllers are legitimately silent,
  and absolute coordinates become trusted only after a fresh post-home Idle
  report confirms completion.
- Current Position and Set Origin now capture a fresh controller position after
  jogging, while intermittent GRBL `MPos`, `WPos`, and `WCO` reports are merged
  without replacing omitted coordinates with zero.

## 0.2.5

- Framing now preserves structured workspace-bound errors, selects the affected
  object when possible, and offers the same Absolute Coordinates recovery used
  by Preview.
- Finite jog controls now serialize rapid clicks and automatically recheck the
  controller until it reports idle, preventing overlapping jog commands caused
  by stale status.
- Current Position and User Origin now work safely on unhomed GRBL machines
  without treating arbitrary work coordinates as physical bed coordinates.
  Relative jobs validate their size, require a completed frame, and frames
  return to the placement anchor before Start.
- User Origin now shows whether it is set, exposes a Set Here action, and
  blocks framing and job planning with clear guidance when it is missing.
- Raster acceleration findings are now quality advisories with actions to
  apply recommended overscan, reduce speed, recheck automatically, or continue
  deliberately. Geometry omissions and positioning failures remain blocking.
- Bottom-left workspaces now execute horizontal raster rows from the physical
  bottom upward without rotating or mirroring the artwork.
- File drag-and-drop overlays now clear reliably after an import or when the
  pointer leaves the nested canvas surface.
- DXF imports now preserve spline geometry, polyline bulge arcs, wrapped arcs,
  and legacy polylines with adaptive curve accuracy. Partial or empty imports
  now report unsupported entities accurately with localized guidance instead
  of silently losing geometry.
- Completed translations across all supported languages for the new preflight,
  origin, and machine-preset controls, plus expanded French documentation for
  Move, Laser Control, positioning, and overscan recovery.
- Bug reports now include privacy-safe placement, bounds, machine travel, live
  position, failed-action, and structured-error context. Stale completed-job
  consoles are omitted, scrubbed coordinates remain internally consistent,
  and filenames and artwork contents remain excluded.

## 0.2.4

- Added a direct Layer control for the current selection and a Move Selection
  action on layer tabs. Moving one selected object now leaves every unselected
  object on its existing layer, while layer settings remain shared by the
  objects that belong to that layer.
- Added automatic controller health rechecks before declaring an idle
  connection lost. GRBL emergency stops can reopen a failed transport once to
  resend and confirm the reset, and an unconfirmed stop now disconnects stale
  state and gives explicit physical-stop guidance.
- Bounds recovery can switch an affected project to Absolute Coordinates and
  automatically recheck the preview instead of leaving the user at a dead end.
- Added an ACMER S2 machine preset and made Generic GRBL replace its placeholder
  workspace with controller-reported `$130/$131` travel on connection.
- Framing now checks full planned motion against the active machine profile, so
  a larger or unbound project canvas cannot send an out-of-range frame to a
  smaller connected laser. Completed frames and controller failures are also
  reported clearly in the UI.

## 0.2.3

- Prevented brief black canvas flashes while moving objects, including during
  selection animation and isolated-object editing on Windows.
- Replaced the startup promotion's H.264 playback with bundled animated WebP
  previews and static fallbacks so Linux WebKitGTK/GStreamer failures cannot
  block startup. The promotion continues to appear on every launch.

## 0.2.2

- SVG imports now preserve embedded PNG, JPEG, GIF, and WebP artwork alongside
  vector paths, including its position, scale, rotation, transparency, and
  automatic routing to an Image layer.
- Camera capture now reuses warm sessions, retries transient failures, preserves
  the last good overlay on errors, and provides a guided, validated alignment
  workflow with clearer capture controls and progress feedback.
- The startup promotion now presents Craftgineer's professional design tools
  with working video previews and PrintCutCarve's machine-tested design library
  with its current Platinum Club offer.
- Completed translations for the new camera workflow and startup promotion in
  every supported language.

## 0.2.1

- Added a searchable Shortcuts tab to Settings with current and default
  bindings, conflict detection, per-command reset, and Reset All. Beam Bench
  now exposes 150 customizable commands, including commands without a default
  shortcut.
- Added shortcut-ready commands for selecting similar objects, toggling the
  grid and snapping, refreshing Preview, and focusing Layers, Properties, or
  Outliner. Updated several default bindings to avoid reserved combinations.
- Improved overlapping-object selection, group isolation, selection
  breadcrumbs, panel hosting, menus, and workspace layout behavior.

- Intentional shutdowns, including choosing Don't Save, now remove the current
  project's autosave so the next launch does not incorrectly offer crash
  recovery. Recovery files remain available after an actual crash.
- On Windows, Lihuiyu USB setup now detects incompatible CH341 drivers before
  connecting, explains the WinUSB requirement and vendor-software tradeoff, and
  records USB-specific driver, VID/PID, transport, and failure diagnostics in
  feedback reports.
- LBRN project imports now convert bottom-left coordinates and root transforms
  correctly, so artwork is no longer mirrored or moved to the top-left.
- LBRN project imports now preserve inherited layer assignments, including tool
  layers such as T2, instead of collapsing the project onto one listed layer.
- SVG imports now discard non-drawable paint artifacts and legacy empty vector
  containers before planning, preventing repeated "Failed to normalize object"
  preflight errors. Repeated multi-pass planner warnings are also deduplicated.

## 0.2.0

- Refreshed the complete Design and Run experience around customizable panel
  docks, consistent inspector styling, clearer modes, and contextual controls
  that stay close to the selected object or active tool.
- Added the Outliner for navigating project structure, renaming objects and
  groups, reordering layers, and moving artwork between layers.
- Expanded professional text editing with point and box text, on-canvas editing,
  font browsing, right-to-left layout, welding, text on a path, and Bend, Arch,
  Rise, Wave, Flag, Angle, and Circle shapes with direction and placement
  controls.
- Expanded node editing, trimming, path cleanup, tabs, live offsets, and adaptive
  four- and sixteen-point warp previews. Contextual tool controls now open in
  Properties instead of separate popovers.
- Rebuilt Preview, Trace Image, and Adjust Image workflows with consistent
  controls, corrected playback and travel visualization, protected canvas wheel
  input, and clearer image-processing behavior.
- Added a practical Measure workflow for distance, angle, bounds, spacing, and
  persistent measurements, with results and controls in Properties.
- Updated Design rendering so line operations appear as wireframes while fill,
  offset-fill, and image operations display as filled artwork using layer color
  and preview opacity.

- Double-clicking editable text now opens the inline editor regardless of the
  active canvas tool.
- The main window remembers its position, size, and maximized state, and its
  title now shows the current project filename with an unsaved-work marker.
- Low-power laser framing now has a visible one-shot control in the Laser
  panel. The existing confirmation and 1% power safety behavior remain in
  place.
- The Select tool hint now explains Shift-click multiple selection in every
  supported language.
- Post-job compatibility requests now target Beta and Experimental
  non-GRBL-family controllers. The old blocking prompt is replaced by a
  one-time notification, while GRBL, FluidNC, and grblHAL jobs are no longer
  prompted.
- Design and Run now remember separate customizable panel arrangements. Tabs
  can move between the left and right columns, and draggable top and bottom
  seams let either column grow to as many as three stacked panel docks. Design
  starts with Layers, Properties, and Outliner together on the right.
- Locked artwork is treated consistently as edit protection and remains part
  of both full-project and selected-only laser jobs. Use object visibility or
  layer Output when artwork should not run.
- Removed the retired New Window command and the obsolete option for including
  non-output tool layers in job bounds. Existing settings files remain
  compatible and safely ignore the retired preference.
- Fixed layer-tab forward reordering, no-op layer renames, legacy mixed-layer
  name collisions, modifier panels opened from inline text editing, and
  dependent path text after extracting an entire guide path.
- Delete Duplicates now preserves emptied layers, and single-entry layers keep
  their per-entry Output and Reset controls.
- Completed translations for the refreshed Text, Measure, Outliner, Print,
  Warp, Layers, and Properties interfaces in every supported language.
- Tabs across panel docks, the Library drawer, device settings, and application
  settings now share the raised/recessed visual language introduced by the
  layer tabs, with consistent active, inactive, hover, and keyboard-focus states.
- Speed and passes now use the same direct slider controls as power, with up to
  50 passes.

## 0.1.12

- Expanded compatible-controller handling so positively identified machines
  can use the appropriate shared controller path, while preserving the
  existing safety and capability checks.
- SVG export now preserves embedded raster images instead of silently omitting
  them.
- Added an optional, consent-based prompt after successful jobs so users can
  share basic controller compatibility results without project artwork. The
  complete flow is localized in every supported language.

- Reworked GRBL raster output so laser power changes travel inline with motion,
  the laser mode is selected once per raster segment, and scanlines no longer
  stop the controller with repeated `M4`/`M5` commands. Dense grayscale
  benchmarks now use roughly half as many G-code lines, and the active-job tick
  loop refills GRBL's serial buffer quickly enough for normal 115200-baud use.
- Raster preflight now requires GRBL laser mode (`$32=1`). Planning uses the
  connected machine's XY speed and acceleration limits for more realistic
  duration estimates, warns about speeds above the machine limit and inadequate
  overscan, and accounts for profiles that use engraving-speed overscan moves.
- Live remaining time now counts down from the planned motion duration instead
  of treating every G-code line as equal, and paused time is excluded. Preview
  totals and playback positions use `h:mm:ss` for jobs longer than one hour.
- Corrected additional raster edge cases involving right-to-left dot-width
  correction, blank-row bidirectional alternation, binary flood fill, vertical
  and rotated raster endpoints, preview travel geometry, and empty corrected
  scanlines.

## 0.1.11

- Added optional, consent-based compatibility feedback after a completed job.
  Nothing is sent when the prompt appears. Successful-job reports are reduced
  to non-identifying build, system, controller, machine-setting, and job-total
  data, while problem reports open the normal previewable bug reporter. The
  prompt and report flow are localized in every supported language.
- Added corrected overhead-camera alignment. Four-point calibration now fixes
  perspective, while the recommended nine-point workflow also compensates for
  wide-angle lens distortion. Corrected overlays remain adjustable, saved
  profiles from earlier versions remain compatible, and a new camera
  calibration guide explains the full setup.

- Added Experimental rotary attachment support for GRBL-family G-code
  controllers. Machine profiles can configure roller or chuck geometry, X, Y,
  or dedicated Z-axis mapping, travel per rotation, direction reversal, and the
  workpiece diameter. Beam Bench keeps artwork and previews in surface
  millimetres, maps motion and feed rates only when G-code is emitted, and uses
  the workpiece circumference as the rotary workspace dimension. Rotary jobs
  require Start From Current Position; homing and absolute moves are blocked
  while active, and a Z-mapped rotary cannot be combined with job Z offsets.
  Existing non-rotary G-code remains unchanged. LaserPecker accessory modes,
  DSP controllers, and galvo cylinder marking are not included in this generic
  workflow.
- Workspace-bounds errors now identify and select the offending object, name
  the affected edge, and report the largest overrun in the user's selected
  units. Rotary framing is also blocked on unsupported controllers, and unsafe
  compensated feed rates are rejected before motion or export.
- PDF and PDF-compatible AI imports now preserve curved paths and nested
  transforms more accurately. Dragging files into Beam Bench on Windows no
  longer risks reading binary artwork as text and producing an unreadable
  import.
- Serial connection failures now provide clearer recovery guidance, including
  localized Windows port-access errors. Bug reports record the port that was
  actually attempted instead of substituting a different detected port.
- Updated Tauri and other runtime dependencies to include available security
  fixes. The remaining upstream Linux GTK advisory does not affect APIs called
  directly by Beam Bench and has no compatible update in Tauri's GTK3 stack.
- Added public contribution, support, security-reporting, and automated CI
  workflows for the open-source repository.

## 0.1.10

- Added finite manual lift-table jogging for the Experimental Ruida RDC6442S
  adapter. Ruida machine profiles can select the controller's Z or U channel,
  since cabinet machines use both conventions, and the Move panel exposes
  output-disabled positive and negative table steps at the configured feed.
  The choice defaults to disabled instead of guessing a machine's wiring.
  Exact Z/U command bytes, bounded runtime behavior, and simulated table
  positions are covered by the Ruida protocol and virtual-controller tests.
- Added direct import for LBRN project files (modern `.lbrn2` and legacy `.lbrn`).
  Beam Bench recreates their color layers and their cut/image
  settings, preserves paths, rectangles, ellipses, editable text, groups,
  embedded bitmaps, project notes, material height, placement, rotation, scale,
  and shear, and supports older projects that reuse shared path or bitmap data.
  LBRN projects work through the normal file picker, batch importer,
  drag-and-drop flow, Local API, and CLI import paths.
- Added a dedicated Experimental LaserPecker controller choice over serial and
  network connections. Built-in official-profile presets cover LX1, LX1 Max,
  LX2, LP2 Plus, LP4 / LP4 Safeguard, and LP5, including 460800-baud serial
  operation, LX2 TCP port 8888, top-left workspaces, per-model S-value scales, `START_PRINT`,
  regular-mode commands, and separate LP4/LP5 450 nm and 1064 nm selections.
  The LaserPecker path avoids DTR resets and controller-settings queries, enters
  Ready only after a fresh idle/output-off GRBL status response, and is covered
  by official-profile fixtures plus a loopback network replay. The LP1 family,
  LP2 / LP2 Safeguard, and LP3 are not claimed because LaserPecker does not
  publish a compatible desktop GRBL control path for them.

## 0.1.9

- Added explicit serial and network controller connections to the Local API and
  CLI. Headless clients can select or auto-detect GRBL-family, Marlin,
  Snapmaker 2.0, Smoothieware, and Ruida adapters, receive the same
  backend-owned controller-choice challenge as the desktop, and continue that
  attempt without silently falling back to GRBL. Transport-specific CLI choices
  prevent selecting a serial-only adapter for a Network connection.
- Added a public controller compatibility guide covering the Supported GRBL
  baseline; the Experimental FluidNC, grblHAL, Generic GRBL-compatible,
  Marlin, Snapmaker 2.0, Smoothieware, Ruida, and Lihuiyu choices; connection
  steps; exact first-row limitations; and the normal in-app bug-report path.
  Trocen, TopWisdom, and galvo controllers are explicitly listed as deferred.
- Hardened Experimental K40/Lihuiyu and Ruida transfers so Stop, cancel, and
  status remain responsive while a job is being prepared. K40 transfers now
  advance packet by packet, while Ruida aborts close the upload stream, remove
  the partial controller file, and verify cleanup before returning to Ready.
  Any shutdown or cleanup that cannot be confirmed now requires recovery
  instead of claiming the laser is safely idle.
- Corrected controller safety checks and output generation: K40 raster travel
  keeps laser power off across blank space, K40 packet termination is
  deterministic, and Ruida jobs fail closed when any motion—including rotated
  raster overscan—would leave the configured bed. Marlin and Snapmaker no
  longer report an unsupported preflight as a passing safety check.
- Improved Experimental Marlin, Snapmaker, and Smoothieware throughput by
  streaming commands as acknowledgements arrive. Machine controls are now
  shown from reported controller capabilities, and staged uploads use a
  distinct Preparing/Uploading state so Stop remains available without
  offering actions such as Pause that cannot work yet.
- Quality-test dialogs now require a connected, Ready, idle machine and active
  profile before enabling Frame or Start, while Preview and G-code export stay
  available offline. Machine-state text follows the selected appearance,
  connection failures preserve stop/recovery warnings, and large buffered TCP
  replies no longer tear down an otherwise healthy FluidNC or grblHAL session.
- Added the stock K40/Lihuiyu controller path with an exact M2/M3 Nano
  M2-compatible protocol foundation for CH341 USB `1a86:5512`. Manufacturer
  packet framing, CRC-8, controller status, compact motion distances, and M2
  vector/raster speed codes are frozen in pinned offline corpora. The native
  compiler now covers vector, perforation, raster, and zero-output frame work,
  preserves arbitrary line geometry on the one-mil motion grid, bounds motion
  expansion, packetizes complete jobs, and converts grayscale input to explicit
  binary spans. A transport-neutral CH341 runtime now requires positive
  read-only status identity before mutation, retries only explicit checksum
  rejection, preserves uncertainty after ambiguous I/O, and exercises job
  transfer, terminal completion, pause/resume, cancel, output-off, home, unlock,
  and finite XY jog against a virtual M2 controller. A native-platform USB
  backend now enumerates exact CH341 devices by physical port, validates bulk
  endpoints `0x02`/`0x82`, claims the interface, and performs the pinned EPP
  1.9 initialization through IOKit on macOS, usbfs on Linux, or WinUSB on
  Windows without bundling a proprietary driver or libusb. This first row leaves
  optical power on the machine's physical panel and does not send M3-only PWM
  or hardware-parameter commands. The controller is now registered through the
  shared service as an explicit Experimental USB choice with its exact identity,
  capabilities, and diagnostics. The same product dispatch used by native USB
  routes home, unlock, finite XY jog, zero-output frame, job start, pause/resume,
  cancel, and emergency output-off through virtual integration tests without an
  additional experimental confirmation prompt. Desktop connection screens now
  discover and select matching USB devices, API clients can list and connect to
  them through dedicated routes, and the CLI provides equivalent discovery and
  connection commands. Blocking USB job and frame work runs off the UI and API
  async executors.
- Added an explicit **Ruida (Experimental)** Network controller choice for the
  exact RDC6442S Ethernet/UDP target. After a read-only card-identity match, the
  product now compiles and uploads native vector/raster jobs, confirms native
  running and terminal states, cleans up its uniquely scoped controller file,
  and routes zero-output framing, XY home, finite output-disabled XY step jog,
  pause, resume, cancel, and verified emergency-stop behavior through the live
  service. Unsupported absolute positioning, Start From Current Position
  placement, continuous jog, work-origin, manual-fire, override, Z/U-axis,
  rotary, USB, and controller-parameter actions remain unavailable. UDP
  virtual-controller tests exercise the same public
  paths; hardware evidence is still pending, so the adapter remains
  Experimental / Emulated.
- Added Ruida XY homing and bounded-speed step jogging for the exact RDC6442S target. The observed native commands use the controller's explicit no-output rapid option, accept only finite non-zero distances and speeds representable on the wire, distinguish manual motion from laser-job execution, and require recovery after ambiguous or partially delivered multi-axis movement. Exact command bytes, output-inactive behavior, home/jog state transitions, and partial X/Y delivery run against the virtual controller. Work-origin mutation remains deferred because its controller contract is not yet sufficiently identified.
- Added the Ruida execution lifecycle for the exact RDC6442S Ethernet target. Observed native commands now select, start, pause, resume, and stop a verified uploaded file, while bounded machine-status polling distinguishes unowned activity, queued work, running, paused, requested stop, natural part-end, and confirmed completion. The runtime never equates a command acknowledgement with motion or completion, never retries an ambiguously delivered control command, and enters explicit recovery on unknown status bits, status loss, unexpected activity, unexpected idle, or confirmation timeout. The complete lifecycle and stop-versus-completion races run against the virtual controller.
- Completed the Ruida upload and scoped-storage layer for the exact RDC6442S Ethernet target. The bounded UDP client verifies card identity, packet checksums, ACK/NAK behavior, 1470-byte chunking, upload progress, randomized Beam Bench controller filenames, controller file listing, receipt inspection, and uniquely scoped deletion. A deterministic one-millimetre sentinel encodes zero power on both laser channels; multi-packet, explicit-NAK retry, duplicate-name, storage-reset, invalid-job, and ambiguous-timeout recovery cases run against the virtual controller. ACK timeouts are never blindly resent because the observed protocol has no sequence number, and any ambiguous partial upload requires an external controller reset before more I/O.
- Completed the Ruida native-job compiler for vector, perforated vector, frame, and binary or grayscale raster geometry. Native output preserves scan direction, horizontal or vertical work modes, arbitrary-angle coordinate rotation, overscan motion, grayscale power transitions, threshold ramps, perforation phase across vertices, layer order, and motion-inclusive bounds; independent golden files from the pinned reference implementation cover both vector and raster `.rd` streams. Unresolved offset-fill sentinels still fail closed because valid planner output resolves them to vector rings before compilation.
- Began the Experimental Ruida backend with a dedicated transport-neutral packet/value codec, deterministic RDC6442S Ethernet/UDP fixtures, read-only card identity and machine-status commands, checksum rejection, and a virtual controller. The implementation route and third-party license notice are recorded; the later bullets describe the mutation and execution layers built on this foundation.
- Added Experimental FluidNC and grblHAL network connections over bounded TCP/Telnet streams. Both connection surfaces accept a host and TCP port, default to port 23, and offer Auto-detect or an explicit named controller. Bannerless connections require a fresh read-only GRBL status response before exact `$I`/`$I+` identity probing; runtime state and diagnostics preserve the actual TCP endpoint, and loopback tests exercise both families through Ready state.
- Added Smoothieware as an Experimental serial controller choice. Exact `M115` identity plus the effective enabled laser configuration activate a dedicated runtime; Auto-detect tries it after GRBL and Marlin. Vector, raster, perforation, framing, and quality-test jobs use Smoothieware's native motion-block `S` semantics, the controller-reported maximum power scale, explicit speed-proportional or constant-power selection, and `S0` on every non-burning feed move. Jobs stream one command per acknowledgement and complete on terminal `M400`; cancellation sends `M112` and requires reconnect.
- Added Snapmaker 2.0 as an Experimental serial controller choice. Exact `SM2-*`/`SnapmakerMarlin` identities activate a dedicated runtime that emits the vendor-documented constant `M3` or dynamic `M4` commands with PWM `S0-255`, preserves custom G-code, runs jobs, frames, and quality tests through acknowledged progress, and completes on terminal `M400`. Cancellation sends best-effort `M112` and requires reconnect because Snapmaker reports its emergency parser disabled. Artisan is not claimed by this adapter.
- Added standard Marlin as an Experimental serial controller choice. Exact `M115` identities now activate a dedicated runtime, generate Marlin jobs and frames from the active profile power range, report acknowledged progress through the normal job ticker, and require reconnect after `M112` cancellation or emergency shutdown. Auto-detect tries Marlin after GRBL identity cannot be established.
- Added 921600-baud profile and connection options for VMS LX2b controllers, plus a bounded automatic retry from the standard 115200-baud GRBL connection path when the controller is silent.
- Added a live standard-Marlin serial-session core with exact `M115` activation, one-command-per-ack execution, a terminal `M400` completion acknowledgement, and `M112` cancellation that requires reconnect instead of claiming a confirmed physical stop. Live activation requires Marlin's reported emergency parser capability, and recognized Snapmaker firmware remains reserved for its dedicated adapter.
- Corrected generated Marlin jobs so the completion `M400` is the actual final command after any configured finish-position travel.
- Snapmaker 2.0 firmware signatures are recognized as a distinct Marlin-derived controller identity instead of being routed through generic Marlin assumptions; the dedicated adapter now consumes that exact identity.
- Added complete offline Marlin job generation from Beam Bench execution plans, including vector, raster, framing, air assist, Z offsets, custom Start/End G-code, finish positioning, configured Marlin power scales, and standard or inline laser modes backed by golden job fixtures.
- Added an offline Marlin laser-command contract with standard, continuous-inline, and dynamic-inline modes; PWM, percent, RPM, servo, and custom power scales; explicit laser-off commands; and an `M400` completion barrier backed by a versioned command corpus.
- Added offline Marlin `M115` identity and capability parsing with exact firmware matching, conflict detection, bounded input, and replay transcripts.
- Added a transport-neutral, one-command-per-ack G-code protocol foundation for the upcoming Marlin and Smoothieware adapters, with fail-closed timeout, error, and resend handling backed by offline response transcripts.
- Exact controller matches and explicit controller selections now connect without duplicate Experimental confirmations or technical probe notices. Exact FluidNC and grblHAL adapters also expose the normal shared GRBL-family actions, including homing when enabled by the machine profile.
- Beam Bench can now connect to exactly identified FluidNC and grblHAL serial controllers through clearly labeled Experimental options while preserving their controller identity in diagnostics and runtime state.
- Machine profiles now provide clearly labeled, multiline **Start G-code** and **End G-code** editors for commands that must run automatically around every generated job.
- The G-code console now shows raw controller replies live, avoids duplicate sent commands, and clears its retained history when **Clear** is used. Its busy-job message no longer incorrectly suggests that pausing permits manual commands.
- Toolbar macros now carry always-visible numbered badges, making multiple saved macros distinguishable without relying on hover or color alone.
- Machine profile controls now keep a safe click area beside macOS overlay scrollbars, and Dot Width Correction uses a full-row checkbox target in both profile editors.
- Individual machine profiles can now be exported and imported as portable `.bbprofile` files. Imported profiles receive a new identity, remain inactive for review, and exclude computer-specific camera calibration data.
- Art Libraries can now insert PDF, EPS, and both PDF-compatible and PostScript AI artwork from shared `.bbart` files, matching the formats accepted by the multi-file importer.
- PDF and PDF-compatible AI imports now preserve standard RGB, grayscale, and CMYK paint colors, reuse existing matching color layers, and create safe Line layers for new colors. Beam Bench PDF exports now include their source layer colors as well.
- Platform release workflows now produce versioned, architecture-checked standalone CLI archives with SHA-256 checksums. macOS and Windows CLI artifacts follow their existing production signing requirements.
- Platform release workflows now validate and build the exact requested tag and
  serialize same-tag platform runs, preventing concurrent upload races from
  creating duplicate draft releases.

## 0.1.8

- Beam Bench now offers System, Light, and Dark app appearances in Settings. The app chrome and native window follow this preference while the drawing workspace background remains independently configurable.

## 0.1.7

- Camera capture and overlay setup are more reliable across macOS, Windows, and Linux. Release builds list real cameras only, duplicate device names resolve consistently, permissions and busy-device failures are clearer, and the signed macOS app now carries the required camera entitlement.
- Camera mappings and alignments now require at least three non-collinear point pairs, reject invalid frames and transforms, stay in preview until explicitly saved, and are invalidated when the camera or capture resolution changes. Manual overlay adjustment also returns to the correct saved mapping when cancelled.
- Creating a machine profile and immediately making it active no longer fails with "Profile not found". Unsaved profiles are saved before activation and cannot be deleted before they exist.
- Exact raster burn geometry, including overscan, is no longer clipped to simplified fill outlines in the preview.
- Serial-port access failures now give platform-specific guidance instead of Windows-only COM-port wording on macOS or Linux.
- Trace Image point markers remain visible on light images, and Space-drag panning works even after a numeric field has focus.
- Adjust Image has an **Auto** action that suggests conservative brightness, contrast, gamma, and sharpen settings from the selected image.

## 0.1.6

- Open lines can now be offset. The offset dialog labels open-line choices as Side A, Side B, and Both sides, defaults open lines to Both sides, and shows a live canvas preview before applying the offset. Thanks to the user who reported this.
- Selected horizontal and vertical lines are much easier to grab and move. Resize and rotate handles no longer steal the drag target from the line's move handle.
- After a crash, the next successful launch now opens the feedback dialog with captured, scrubbed crash diagnostics ready for review and submission.
- The Linux app has additional startup hardening for Wayland/WebView graphics failures.
- Scan-angle bounds checks now report the actual lower-bound problem instead of describing negative coordinates as exceeding the far edge of the bed.

## 0.1.5

- Raster engraving now sweeps each scanline continuously instead of reversing between separated engraved areas on the same row. This prevents the forward-and-back motion that could distort images and add unnecessary mechanical movement. Thanks to Chris Munguia for reporting this.

## 0.1.4

- Quitting from the Beam Bench menu now works reliably on macOS while still prompting before discarding unsaved work. Thanks to the users who reported this.
- Fatal serial and controller failures now cleanly end the job and disconnect stale sessions instead of leaving Beam Bench stuck in a running state. The last failure details and command traffic are retained in diagnostic reports to make controller-specific problems actionable.
- Machine Zero now clearly requires homing during the current connection before it can be used, preventing an unsafe machine-coordinate move with an untrusted origin.
- Text can now fall back character by character to installed system fonts, so mixed-language text including Chinese renders into the same vector geometry used by the canvas, preview, export, and laser output. Missing characters are identified when no installed font supports them.

## 0.1.3

- Jobs that reach Idle while Beam Bench is still waiting for missing serial acknowledgements now fail with a clear error instead of hanging indefinitely. The job progress panel shows the failure reason so the controller/connection problem is visible.
- Serial writes now send complete command payloads before reporting success, preventing partial writes from silently corrupting streamed commands.
- Rapid Trace Image preview updates no longer fail because overlapping performance timing marks reuse the same name. Performance instrumentation is now best-effort and cannot break the traced operation.
- Moving or resizing floating dialogs no longer crashes if the pointer is released while React is still applying the frame update. Thanks to the user who reported this.
- Right-side docked panels show visible scrollbars again when their content is taller than the panel.
- The Linux app now runs on older distributions again, including Debian 12 and Ubuntu 22.04. Recent builds were produced on a very new system and refused to start unless the computer had a 2024-era system library. Thanks to the user who reported this.
- Start From Current Position and User Origin now run the job exactly where the laser head is parked. The job anchor never accounted for where the design sits on the canvas, so jobs ran off to an unexpected spot on the bed instead of starting at the head. Framing and the material, focus, and interval tests are anchored the same corrected way, and vertical or angled photo engravings now shift correctly too. Thanks to the user who reported this.
- On Mac, updating from the installer disk image, a quarantined download, or a different disk used to fail with a cryptic "Cross-device link" error. The app now explains the situation before downloading and tells you to move Beam Bench into the Applications folder. Thanks to the user who reported this.
- SVG files with parts in different colors now import as separate objects, one per color, so each part can get its own cut and engrave settings. Same-color artwork still imports as a single piece. Thanks to the user who reported this.
- Choosing the custom finish position in the laser panel no longer fails with an error message. Thanks to the user who reported this.

## 0.1.2

- The Mac app now declares that it needs macOS 10.15 or later. On older systems such as macOS 10.14, the app used to open a dark, unresponsive window; macOS now shows a clear message instead of letting it launch. Thanks to the user who reported this.
- If the interface ever fails to load, a native message now explains the likely cause and where to get help, instead of leaving a silent dark window, and Quit works in that state instead of requiring a force quit.
- Fixed the app failing to start on some Linux systems, especially with NVIDIA graphics or recent graphics drivers. Thanks to the user who reported this.
- Fixed jobs stalling after the first lines on some controllers: the app filled the controller's memory by one byte too many, which silently corrupted a command and froze the stream. Thanks to the user who reported this.
- Machine position, speed, and status now update live while a job is running instead of freezing at their pre-job values.
- Job completion now waits for a fresh report from the machine, so short jobs can no longer show Completed while the laser is still moving.

## 0.1.1

- Added production update notification support.
- Job progress now shows Completed only after the machine finishes all motion, not when the last command is sent.
- Framing now follows your machine profile settings, including power mode and maximum power scale.
- Console commands and macros are blocked while a job is running to protect the job stream.
- The remote control API is now off by default and limited to your own computer when enabled.
- Crash recovery files are saved where the recovery check can find them.
- Closing the app, starting a new project, or opening a project now asks before discarding unsaved changes.
- Holding tabs are cut correctly when they cross a corner of the shape.
- Image engraving preview now reflects your actual power settings instead of always showing full darkness.
- Layer flash highlighting on the canvas now works.
- Fixed imports: PDF files from common design apps, compact SVG number notation, SVG text sizes in points, closed DXF polylines, and photo rotation from phone cameras.
- Cut Shapes no longer leaves extra objects behind when a selected object is locked.
- Vertical engraving jobs are checked against the correct bed dimensions.
- Art Library sizes, framing messages, and several dialogs now follow your language and unit settings.
- Jobs are checked before starting so overscan and scanning offset can never push the laser head past the edge of the bed.
- Overscan lead-in distance stays correct when scanning offset is active, preventing edge banding on fast engravings.
- Perforation gaps now match the configured timing exactly, and the laser reliably turns off in every gap.
- Custom start and finish points, the close-paths tolerance, and machine speed limits now follow your inch or millimeter setting.
- Warning messages in several dialogs were invisible due to a missing style and now display properly.
- Typing in the position and size toolbar applies when you finish editing instead of jumping after every keystroke, and the scale fields work again.
- The progress bar now says it is finishing while the machine completes buffered moves, and cancelled jobs show a Cancelled state.
- A visible Stop button appears while the machine is jogging.
- Holding tabs, snapping guides, resizing past zero, and several other canvas interactions behave correctly.
- Keyboard focus stays inside dialogs, repeated error messages no longer stack up, and the console no longer forces you to the bottom while reading.
- Dropping files onto the window to import them now works. Thanks to the user who reported this.
- Controllers running rebranded firmware (boards that announce themselves with a custom name instead of GRBL) now connect correctly. Thanks to the user who reported this.
- Imported files always keep their original measurements. Designs larger than the workspace are no longer scaled down silently: they import at true size with a warning. Thanks to the user who reported this.
- Imported photos and images are sized using the resolution information saved in the file, so a scan or export made at a specific physical size arrives at that size.
- Machines that intentionally run in spindle mode with a constant power profile, such as needle cutters and servo-driven tools, can now start jobs without a laser mode warning blocking them.
- Choosing Don't Save when closing now closes the window the first time instead of needing a second click.
- Pasting an image from the system clipboard (such as a screenshot) now works. The Paste menu item stayed disabled unless something was copied inside the app first, which blocked the shortcut entirely. Thanks to the user who reported this.
- Pasting a copied image file now imports the actual image instead of the file's icon, and the right-click Paste on the canvas also reaches the system clipboard.
- Outline framing now follows the actual shape of your design instead of tracing the same rectangle as regular framing. Thanks to the user who reported this.
- After framing, the laser no longer makes a surprise trip to the corner of the bed.
- Shapes being drawn now stay the correct size while you zoom or pan mid-draw. Thanks to the user who reported this.
- Connecting to a controller that uses a different communication speed now works automatically: when the controller answers with unreadable data, the app retries the common alternative speeds and remembers the one that works. Failed connections now explain the likely cause instead of a generic timeout.

## 0.1.0

- Initial macOS direct-download release.
- Serial numbers can now step by themselves. Tools > Personalize Text has an
  "Advance after each completed job" tick box for Serial number and CSV
  text. The canvas and preview always show the value the next Start
  engraves, and the Laser panel shows it as "Next". The number steps only
  when a job runs to the end, and only for a text that was part of that job:
  a stopped or failed job, an Emergency Stop, a frame, or a selected-only job
  that left the text out keep the number. A stopped job that is finished
  with Continue steps it once. To set the number or go back after a spoiled
  part, type it into Next number in the same dialog. Undo never brings back
  a number that was already used. When a number grows by a digit the text
  keeps its alignment: left-aligned text grows to the right, centred text
  stays centred and right-aligned text keeps its right edge. Turning the
  tick box on for the first time also switches Count parts on.
- A serial number set to advance through the local API used to step when a
  job started. It now steps when the job completes, so the first part gets
  the start value.
- Editing a serial, date or CSV text on the canvas or in Text Properties
  keeps its setup as long as the field, for example {Serial}, is still in
  the text. It used to turn into plain text.
- In Personalize Text, Apply stays available for a CSV text after its row
  has moved on. The row range is now checked for Create copies only.
- The Laser panel has a Count parts switch for production work. Switched
  on, it shows how many parts are done, a Parts wanted box and a Reset
  button, and the Start button names the next part, for example "Start part
  4 of 20". A part counts only when its job runs to the end: a stopped or
  failed job, an Emergency Stop, a frame and a generated test do not count,
  and a stopped job that is finished with Continue counts once. Reaching the
  number wanted shows a notice and blocks nothing. The count is saved in the
  project and is not changed by undo. It works on every laser. Left off,
  projects and jobs are exactly as before.
- Galvo laser setup is more likely to work on a laser other than the
  Gweike G3. Saved settings are read by Beam Bench itself when the software
  that came with the laser is another version than the one it knows, and on
  Linux a settings folder can now be chosen. Opened from the **ACMER PM**
  preset or for a board that is not a G3's, setup reads the plugged-in laser
  rather than saved settings that may be another laser's. A fiber laser whose
  lowest frequency is above 30 kHz, or whose pulse width cannot be changed,
  now sets up and runs jobs, and a laser that names its lens file
  differently can be read over USB. None of this has been run on such a
  laser.
- The Frame section has a Selection only switch. When it is on, Frame goes
  around the selected objects instead of the whole job, on every laser. With
  nothing selected, Frame asks you to select something. The switch is off
  each time Beam Bench starts.
- A galvo frame now follows the artwork while it runs. Nudge, move, resize
  or rotate the design, or pick another frame shape, and the positioning
  light traces the new outline without stopping the frame. Arrow keys update
  as you tap, and a drag updates when you let go. If the new outline would
  leave the field, the frame keeps tracing the last one and says why under
  the button. Opening another project stops the frame. On JCZ controllers
  this needs Frame continuously switched on in the machine profile. A frame
  that is not touched is sent exactly as before. Not yet confirmed on a
  physical laser.
- Lasers with the same BSL galvo board as the Gweike G3, such as the ACMER PM
  fiber lasers, can now be set up and connected even when their board does
  not call itself SEA-LASER. **Set up Gweike G3** is now **Set up galvo
  laser** and asks no questions. It reads the laser's own settings as soon as
  it opens, from the laser over USB when this computer has no saved settings
  for it, and works out from them whether the laser is a G3. A laser with one
  laser source, without a door input or a switch between two sources, or
  whose board does not call itself SEA-LASER, is saved as Experimental, with
  the door check off when there is no door input. A galvo laser found on the
  Discovery tab offers **Set up this laser**, and **ACMER PM** in the machine
  presets of the Devices dialog opens the same setup with its name filled in.
  None of this has been run on a laser other than a G3. To tell us what
  happens on yours, use **Help > Report a Bug...**.
- On galvo lasers with a JCZ controller, the Timing group of a sub-layer has
  an End delay box, from 0 to 10000 µs. The laser waits that long with the
  beam off after the last mark of each line, before it jumps to the next
  one. The controller takes it in steps of 10 µs. Left at 0, jobs are sent
  exactly as before. Lasers on the BSL controller have no such delay, so the
  box is not shown there. Not yet confirmed on a physical laser.
- The time estimate for galvo jobs no longer counts a 300 µs wait after
  every line that was never sent, so it reads slightly shorter and closer to
  the real run time. Marking is unchanged.
- On the Gweike G3 Ultra, galvo layers have a Focus step per round setting
  beside Global passes. After each round the lift lowers the focus toward the
  material by that amount, up to 1 mm a round and 10 mm in a job, so deep
  engraving and cutting stay in focus as material is removed. The laser is
  off while the lift moves, and the lift returns to its starting height when
  the job finishes or is stopped. After a failed job or Emergency Stop the
  lift stays where it is and Beam Bench says how far below the start it
  stands. The step is saved in projects, material presets and copied layer
  settings, and the time estimate includes the lift moves. It needs a
  calibrated lift and cannot be combined with 3D Sliced. Other lasers ignore
  it. Not yet confirmed on a physical laser.
- Galvo sub-layers have Wait before and Wait after boxes in the Timing
  group, from 0 to 60 seconds. The laser is off and the mirrors hold still
  during a wait, which gives smoke time to clear or the material time to
  cool. A sub-layer waits once before its first mark and once after its
  last, not between its passes, and again in every round of Global passes.
  The time estimate includes the waits. Left at 0, jobs are sent exactly as
  before. Not yet confirmed on a physical laser.
- A galvo job on a JCZ controller no longer fails on Resume when it was
  paused for more than 25 seconds while the controller's buffer was full.
- Global passes now works on a layer with a 3D Sliced sub-layer. Each round
  runs the whole sliced sequence again, cleanup passes included, from Start
  at pass to the last pass. While such a job runs, the pass readout names the
  round as well, for example "Round 2 of 3, pass 40 of 300". A job that would
  be too large is refused with a message. Not yet confirmed on a physical
  laser.
- Image sub-layers have a Dot width correction box. It shortens each
  engraved line by the width of the beam so edges do not grow, and adds to
  the Dot Width in Device Settings. 3D Sliced images now use it as well: a
  3D Sliced sub-layer that already carried a dot width from a material
  preset will engrave slightly narrower lines than before. Left at 0,
  nothing changes.
- Image and Fill sub-layers show the line spacing a second way under Line
  Interval: DPI for images, Lines per inch for fills. Type either one and the
  other follows, in mm and inch display alike. The Lines per inch box of
  Offset Fill now shows one decimal and keeps to the range Line Interval
  allows.
- Galvo sub-layers have a folded Timing group with jump speed, jump delay,
  long jump delay and the distance it starts at, laser on delay, laser off
  delay and corner delay. A sub-layer you leave alone keeps the machine's
  timing and marks exactly as before. The values are saved in projects,
  material presets and copied layer settings, and the time estimate follows
  them. Not yet confirmed on a physical laser.
- On galvo lasers with a JCZ controller, a jump delay of zero is now sent to
  the laser. It used to be left out, so the laser kept the delay of the
  layer before.
- Galvo layers have a Global passes setting. It runs all the layer's
  sub-layers in order and then repeats the whole set, up to 500 times, which
  suits deep engraving and cutting metal. Each sub-layer's own Passes still
  runs inside every round. The preview, time estimate and progress use the
  real repeated job, and the number is saved in projects, material presets
  and copied layer settings. A job that would be too large is refused with a
  message. Not yet confirmed on a physical laser.
- The preview draws a fill or image that is repeated unchanged only once, so
  jobs with many passes preview faster. The time estimate still counts every
  pass.
- Galvo lasers have a third frame shape, Trace. The positioning light
  follows the real outside edges of the artwork, hopping between separate
  objects, and loops until you finish framing. Images trace as their
  rectangle. The marking laser stays off, and a trace that would leave the
  field is refused before anything is sent. Not yet confirmed on physical
  hardware.
- The Library opens at once with a large art library loaded. It used to
  wait several seconds while every full-size image was read in.
- Material library groups can be folded. Click a material's heading to hide
  or show its presets, or use Collapse all. Groups are listed in name order
  with a count, and the library remembers which ones you folded.
- Deleting a material preset now shows a notice with Undo, so a slip no longer
  loses it. A new preset opens straight in its editor with the name selected
  and is scrolled into view.
- Hold the right mouse button and drag to pan the canvas. A right-click
  without dragging still opens the menu.
- In the dark theme with a white bed, the area around the bed is now a mid
  grey, not near black, so artwork parked beside the bed stays visible.
- Opening, importing or saving a large file now shows a small notice with the
  file name above the status bar while Beam Bench works on it. Quick files do
  not show it.
- Galvo Line layers have a Wobble setting. It traces small overlapping
  circles along each path to widen the cut, which helps with thin metal.
  Set the circle Diameter and the Step between circles. The preview, time
  estimate and field check use the real path. Not yet confirmed on a
  physical laser.
- Laser setup reads longer controller settings replies and explains when
  a missing power limit prevents a draft or laser mode is off. An expired
  scan clears the old device selection and draft.
- Setup reports can include a verified firmware version to distinguish
  controllers that share a USB adapter. Raw replies stay on your computer.
- Remembered laser notices use the same setup window and check the
  controller before offering setup or simulation. You can restart a
  simulation after stopping, failing or finishing it.
- The laser setup window is now only as tall as the step it shows, so the
  first step no longer has a large empty area. Resize it and it keeps your size.
- Floating panels are easier to resize. Drag the right edge, the bottom edge
  or the corner, which is larger and now shows a small grip mark.
- Laser setup can save a separate draft profile after a recognized serial
  reply. It keeps the smaller work area on each axis when sizes disagree
  and leaves the active profile unchanged.
- Try five simulated checks for GRBL, Marlin and Smoothieware without a
  connected laser. The preview shows the path and controller replies.
  Physical laser checks are still pending.
- Beam Bench can show a startup notice when a release adds a step for a
  remembered laser. Choose Later to hide it for that version. This build
  includes no new steps for remembered lasers.
- More buttons and fields share the refreshed look: the notification buttons,
  the grid spacing menu, the zoom buttons in the status bar, the machine
  profile chip, the connection button in the top bar, the remote host fields,
  the console command field, the saved position name, the font picker and the
  G3 setup and focus cards. The status bar zoom buttons and a few small
  buttons (the selection path, notification buttons and the machine profile
  chip) are slightly larger. The Library drawer's Manage button is no longer
  full width. A notification's close button is now an icon. Screen readers
  now announce the status bar zoom buttons as Zoom out and Zoom in instead of
  minus and plus.
- Adjust Image and Trace Image have the refreshed look. Their settings sit in
  headed sections, the switches are plain checkboxes and the buttons match
  the rest of the app. Every slider, field, preset and preview control is
  where it was, both windows close the same way as before, and what they send
  to the laser is unchanged. Trace Image now follows a theme switch while it
  is open.
- Small fixes to the refreshed look. Disabled buttons keep their outline, so
  they no longer disappear into the panel. The machine status dot turns teal
  and names what the laser is doing while it jogs or homes. The Devices window
  no longer repeats the tab name under the tabs, and its Connect and
  Disconnect button sits beside the connection state instead of spanning the
  window. In Run
  mode, Move and Laser Control show a plain title instead of a single tab, and
  Laser Control starts taller so more of it fits without scrolling. A layout
  you saved keeps its own sizes.
- Every Discard button now has the same neutral colour. Devices showed it in
  red, Macros and the material library in amber, and some were faint. A
  dropdown value or option too long for its box ends in an ellipsis and shows its full text when you point at
  it. In Windows high contrast mode, cards, fields, switches and the selected
  tab have a visible edge. The laser setup step list shows only the steps your
  path takes, so a Wi-Fi or network laser no longer lists What was found. The
  bug report's saved and sent windows open with keyboard focus on Done. In
  Devices, the machine preset has its own section heading. Number fields keep
  their spoken name in step with a mm/in switch.
- Tab and Shift+Tab now move between buttons and fields when one of them
  has focus, and still step through artwork when the canvas has focus.
- The bug report window, the "My laser is not listed" setup and the screen
  shown after a display error have the refreshed look. The bug report and the
  laser setup can now be moved and resized, and the laser setup shows its
  steps in a header above the step you are on. What a report contains, what
  is saved or sent, the privacy wording and how each window closes are
  unchanged.
- Labels that still showed in English in the other 22 languages are now
  translated, including the Move panel, the controller choice when
  connecting, Select Similar and several error messages. In German, the
  material test's Operation field no longer reads "Betrieb". The Grid Array
  warning now only says that counts must be at least 1. Job origin and user
  origin no longer read as "where something comes from" in several
  languages, and the laser Score operation no longer reads as a points score.
- The Preview window has the refreshed look. Its bed and surround now use the
  same colours as the main canvas: the bed is white or dark by the Dark
  workspace background setting, and Invert shows the other one. The playback
  speed uses the app's own drop-down, and the speed list and the playback
  slider have names for screen readers. Playback, the time and distance
  figures and what the job draws are unchanged.
- Preferences, Edit Hotkeys, About and the update window have the refreshed
  look. Preferences now has its tabs across the top, as Devices does, and the
  units are picked with segmented buttons. The hotkey list shows each key as a
  key chip. Every setting, button and message is where it was, and each window
  closes the same way as before. The Reset Prefs to Defaults button is no
  longer red.
- Camera Alignment has the refreshed look and can be moved and resized.
  "Laser a pattern" shows its steps in a header above the step you are on.
  The automatic alignment's Stop button is now a red outline, like the Stop in
  Laser Control. When and how the laser is used, what is sent to the machine
  and how points and rings are marked on the photo are unchanged, and each
  window still closes the same way as before.
- Machine Profiles, the Preflight Check and the Connection Diagnostics panel
  have the refreshed look. The Preflight Check can now be moved and resized,
  shows a failed check in red, and still closes the same way as before. Its
  checks and when a job may start are unchanged. Every switch in Machine
  Profiles now reads its name to screen readers, and the Delete and Discard
  buttons are no longer red.
- The Material Test, Focus Test and Interval Test windows have the refreshed
  look. Their lists use the app's own drop-downs, the recipe name and the
  saved cell's name and material fields have labels, and notices use the
  standard warning style. The grids they generate are exactly the same as
  before for the same settings. In German, a long field name such as
  "Geschwindigkeit (mm/min)" now wraps inside its column instead of covering
  the next field.
- The material library has the refreshed look, in the library drawer and as a
  panel. Each preset's Apply, Duplicate, Edit and Delete are now icon buttons,
  the editor fields have labels with their unit, and an empty library or a
  search with no results now says so. Apply, Add, Edit and Delete work exactly
  as before. Delete is no longer red.
- Fourteen small windows have the refreshed look: Unsaved Changes, Delete
  Duplicates, Dock, Resize Slots, Close Selected Paths, Artwork Outside the
  Workspace, Nest, Copy Along Path, Print, Create Barcode, Personalize Text,
  Boolean Assistant, the PDF page picker and Recovery Files Found. Dock, Resize
  Slots, Close Selected Paths and Recovery Files Found can now be moved and
  resized like the others. Each window closes the same way as before, and the
  Delete and Don't Save buttons are no longer red.
- The sub-layer header no longer has a "Collapse" button. It never hid
  anything. The numbered tabs above it switch between sub-layers.
- Laser setup now waits for your device selection, asks which serial port to
  check when several appear, and keeps unrelated devices and raw replies out
  of reports. It distinguishes saved files from sent reports and remembers
  different laser models that use the same USB adapter. Tested with simulated
  devices. Physical laser checks are still pending.
- Keys pressed while a dropdown list, a right-click menu or a dialog is open no
  longer move or delete the selected artwork. Shortcuts with Ctrl, Cmd or Alt
  still work. The sub-layer output switch is now labelled "Sub-layer output",
  so it is no longer confused with the layer's own Output switch.

- The startup screen has the refreshed frame in both themes, and keeps keyboard
  focus inside while it is open and returns it when it closes. The two cards
  look the same as before.
- The canvas has the refreshed look. The work area sits on a soft shadow, the
  area around it and the rulers follow the app appearance (light, dark or
  System, including a live change of the system setting), and "Dark workspace
  background" still decides whether the work area itself is white or dark.
  Ruler numbers use the app typeface. Selection outlines, handles, rotate
  arrows and snap guides use the teal accent. A selection box dragged from
  left to right is teal; one dragged from right to left (which also picks
  objects it only touches) stays green. The laser position marker is a ring
  with a centre dot and four ticks, coloured by the machine state (green
  ready, teal running with a soft glow, amber paused, red alarm, grey
  disconnected), in shades chosen to stand out on a white or a dark work area.
  Sizes, click areas and what each part does are unchanged.

- Laser setup carries the detected controller, port and speed into Connection.
  It checks for device changes during identification, lets you retry a busy
  port and starts a fresh USB scan after you leave network setup.
- Onboarding keeps raw replies out of later diagnostics, removes excluded
  adapters from the laser fingerprint and preserves questionnaire answers
  in large reports. Tested with simulated devices and a virtual serial port.
  Physical laser checks are still pending.

- Added a way to tell us about a laser that is not listed. Beam Bench finds
  what was plugged in and sends its details. Not yet tried on lasers we do not
  own.

- The library drawer beside the tools has the refreshed look: a raised card
  with its four tabs, named buttons and search fields, and the new empty-state
  boxes. Keys typed in a library search field or in Project Notes no longer
  reach the canvas. The Art Library delete confirmation now closes with Escape.

- The tool settings in Properties (Node Edit, Measure, Tabs, Warp, Radius Tool)
  and the Offset, Grid array and Circular array settings have the refreshed
  look: each sits under a plain heading that still folds the section away, with
  the tool's rail icon beside it. Node modes are icon buttons with tooltips, the
  Measure and Warp modes are small switches, and Apply is the main button with
  Cancel beside it. The Grid array and Circular array drop-down lists and
  checkboxes now have names for screen readers. Every value, unit and limit
  works as before.

- Arrow keys on a small switch (for example text alignment or mm | in) change
  only that switch and no longer also nudge the selected objects on the canvas.

- The text settings in Properties have the refreshed look, for a selected text
  object and for the Text tool's settings for the next text alike (both now sit
  in the same card). Point or Box, alignment, direction and circle placement are
  small switches, and Bold and Italic are two toggles you can combine. The font
  list opens on a raised card with a named search field, each font shown in its
  own face, and an empty-state box when nothing matches; keys typed there no
  longer reach the canvas, and Escape only closes the list. Picking the shape
  that is already shown changes nothing. The text box resize handle on the
  canvas is now named "Box width" instead of showing an internal name.

- The Transform section in Properties has the refreshed look: a plain
  "Transform" heading with small icon buttons, the reference point as a compact
  grid of dots and mm | in as a small switch beside it, and the X, Y, W, H,
  scale and rotation fields as matching boxes with each lock between the fields
  it governs. Every value, unit, limit and lock works as before. The reference
  point now works with the arrow keys (without nudging the selection), and the
  rotation field is named Rotation for screen readers.

- The Properties panel has the refreshed look: each group (Arrange, Vector,
  Shape, Boolean Operations, Use as Image Mask) sits under a plain heading, and
  "Select an object to edit its properties" shows as the new empty-state box.
  The Layer choice is the app's own drop-down list with each layer's colour
  mark. Show is a switch, Visible and Dual Radius are the app's checkboxes
  (Visible still shows a dash when only some objects are visible), and Group
  and Ungroup are labelled buttons. The align and distribute buttons and Group
  and Ungroup now show their keyboard shortcuts in the tooltip.

- The cut settings in the Layers panel have the refreshed look: sub-layers are
  tabs, Mode and the other choices use the app's own drop-down lists, and each
  group of settings (Vector, Raster, 3D Sliced, galvo) sits under a plain
  heading. Every setting keeps its value, range and behavior. The Cut settings
  window can now be moved and resized, and the eye on each layer tab above the
  canvas is its own button that says which layer it shows or hides.

- The top of the Layers panel has the refreshed look: a plain "Layer" heading
  with small named icon buttons, arrow icons for moving a layer earlier or later
  in the run order, and Show, Output and Air Assist as switches you can also flip
  by clicking their labels. The colour picker opens on a raised card, names each
  colour in your language, moves focus to the current colour, works with the
  arrow keys, and closes with Escape or a click outside, returning to the colour
  swatch. "No project" and "Draw or import to create a layer" show as the new
  empty-state boxes.

- The Outliner has the refreshed look: compact rounded rows, the selected row
  in soft teal, a plain heading with the help line under it, and quiet eye and
  lock buttons that tell screen readers which object they hide or lock. The eye
  and lock buttons now also work with Enter and Space when focused. The group
  path shown while editing inside a group, the overlapping-object chooser, the
  "Drop files to import" label and the text box frame have the new look too.

- The drawing tools and modifiers at the left of Design mode have the refreshed
  look: new two-tone icons, the armed tool highlighted in soft teal, thin
  dividers, and tooltips that show each tool's keyboard shortcut. The shapes
  button now works from the keyboard: Enter or Space arms the last shape, and
  the Right arrow (or Alt+Down) opens the shape list, where the arrow keys move,
  Enter chooses and Escape closes. Shape list rows show their shortcuts.
  Right-click menus open with no item highlighted (the first arrow key picks
  one) and show shortcuts in the same form as the menu bar.

- Right-click menus have the refreshed look and work fully from the keyboard:
  arrow keys move, Enter or Space chooses, Escape closes, and typing a letter
  jumps to a matching item. While a menu is open, these keys act on the menu
  only. Select Similar is greyed out when nothing is selected.

- Panel docks have the refreshed look: each panel tab shows an icon, floating
  panels sit on a raised card with named Dock and Close buttons, the dock edges
  are thin lines that can also be moved with the arrow keys, and the machine
  profile chip above the right dock shows the connection state as a dot and
  tells screen readers which profile is active. The dock recovery buttons are
  now translated.

- Opening another project no longer carries an unfinished edit in the Layers
  panel's cut settings over into the newly opened project.

- The Devices dialog has the refreshed look: sections sit directly on the
  dialog, Connect is one full-width button, and every control keeps its place.

- In remote host mode, the Laser panel now shows the host machine's state,
  so an alarm on the host is visible without opening the host computer.

- The Move panel in Run mode has a new layout: a large position readout, a
  round jog dial, and a clear banner when no laser is connected or the machine
  is in an alarm. Speed and power overrides during a job now appear once, in
  the Laser panel. Hold to Fire is amber so that red means stop or alarm only.

- The Laser panel in Run mode has a new layout: a large progress readout with
  the elapsed and remaining time while a job runs, Start in the accent color,
  Resume in amber, and the feed and power overrides grouped with a Reset All
  Overrides button.

- The Camera, Macros and Console panels have the refreshed look, with clear
  empty states when no camera is found or no macros exist, and a note when the
  console is empty.

- The top bar, status bar, menus, layer tabs, dialogs and shared controls have
  the refreshed look. The connection indicator now uses one set of colors for
  machine state: green for ready, teal for running, amber for paused and red
  for an alarm.

- Dropdowns in settings and dialogs now match the app instead of showing the
  system menu, and toolbar buttons show a tooltip in the app's own style.

- The app has a refreshed look: a new typeface, a new icon set and calmer
  colors in both the dark and light themes. Layouts are unchanged.

- The Resume button on the Laser panel, job controls and quality tests no
  longer reads as a CV or résumé in German, Greek, Spanish, French, Korean,
  Brazilian Portuguese, Russian and Chinese. The Preview toolbar button now
  reads naturally in Spanish and Polish, and Frame is capitalized in Spanish.
- The remote host panel is now translated into all 22 languages. It was
  previously shown in English.
- Port, Home and Homing labels now use the machine meaning. Before, Port
  read as a harbour in 12 languages, the Laser panel Home button as a house
  or homepage in 16, and Homing as focusing, haunting or target seeking in
  several. Affected: connection and Device Settings ports, the Home button,
  homing settings, preflight checks and the homing notification.

## 0.2.52

- When Preview or Frame finds artwork outside the workspace, Show artwork
  zooms to it. Move inside keeps its size, while Scale to fit shrinks and
  centers oversized artwork. Both edits keep nested groups together and
  can be undone in one step.

- GRBL gantry lasers can now engrave height maps with 3D Sliced
  (Experimental). Set the pass count, starting pass, scan angles, overscan
  and optional cleanup in the image layer. Progress follows the pass
  acknowledged by the controller and keeps the last pass during travel and
  Air Assist delays between slices. This allows Stop to report the pass
  reached during those transitions. Tested offline.
- Generic GRBL connections use the saved controller when identification
  is unavailable. GRBL Settings, Air Assist and 3D Sliced also recognize
  profiles with the firmware names `grbl-hal` and `fluid-nc`.
- On galvos, the macOS Laser Tools menu disables Focus Test and the
  in-app menu starts with Material Test without a leading divider.
- Fill and Material Test now support Cross-Hatch and multiple fill angles.
  Review the angle sequence and total sweeps before marking. Evenly spaced
  angle increments are rounded to three decimal places. Fill interval
  limits now match the displayed inch values.
- Machine profiles can override the app's speed units. Galvo material grids
  print the selected speed units without changing the job speed. Restoring
  the app default clears the unsaved change if no other edits remain.
  API clients can clear the override with `"speed_time_unit": null` in a
  profile PATCH request.
- The Laser panel and Preview show planned sources, pulse settings, and
  warnings for hidden output layers. Distances use the selected units,
  gantry summaries omit galvo pulse settings and remaining pass counts
  match the planner's limits. Autofocus explains which saved position it
  recalls and keeps the marking source unchanged.
- Save a cell from a galvo Material or Interval Test preview to the Material
  Library. New galvo presets use the selected layer, and saved test recipes
  and presets retain the source, frequency and supported pulse width.
  Disabled Add buttons are dimmed and cell names skip missing sources.
  Rounded fiber test cells keep minimum power within the saved maximum.
- Reset keeps layer Output unchanged. On galvo layers it also keeps the
  source, pulse settings, speed and power.
- Material and Interval tests use the preset's laser source, frequency and
  pulse width. Incompatible source settings are reported before applying.
- G3 fiber jobs round fractional power from images, scaling and test grids
  to whole percentages within machine limits. Values below 0.5% are omitted.
  Job preflight reports rounding. Diode precision is unchanged.
- Pause and Resume appear only when the connected controller supports them.
- Galvo profiles hide unused gantry controls in layers, profiles and menus.
  Sub-layer tabs show the source. Existing incompatible perforation and
  grayscale settings stay visible for correction without changing the project
  when switching machines.
- 3D Sliced Preview shows the first cleanup pass for each image. Clean whole
  image warns that it includes white areas and previously transparent backgrounds.
- Depth settings show finer line intervals. Main and cleanup frequency limits
  now take the saved G3 fiber pulse duration into account, including
  rounding at the upper frequency limit.
- Preview checks the command limit for calibrated G3 depth jobs. Time estimates
  include settling delays within long strokes.
- G3 jobs reuse the USB packets prepared at Start. The progress bar advances
  as the controller reports depth passes, including when resuming a job.
  Packet reuse and depth progress were checked offline.
- Layers now hide Air Assist when the selected controller cannot apply it
  or the profile has no configured air commands. Switching machines keeps
  the project's saved air settings.
- G3 fiber jobs sent directly over USB now include the selected pulse
  frequency. Previously, changing frequency left the job data unchanged.
  Fiber marking was confirmed on one G3. The frequency values were
  checked in the generated commands.
- G3 jobs now finish the last segment of each stroke before applying the
  next layer's pulse, power and delay settings. Checked offline.

## 0.2.51

- Camera: new **Exposure** and **Shadows** sliders next to Opacity brighten
  the camera picture on the canvas, the latest capture and the live view.
  Shadows lifts dark material without washing out light material. They
  change the picture on screen only. Double-click a slider to put it back.
- Stop now cancels quality tests even while Beam Bench is preparing the
  pattern. Changing the connection or machine settings also cancels pending
  tests. Galvo tests require a matching flat-bed profile.
- Material Test keeps two different axes when you change the operation,
  recipe or laser source. It uses the selected source’s frequency limits
  and offers only distinct pulse widths the source supports.
- Finishing a G3 test frame ignores repeated clicks. Preview is disabled
  while framing, and test errors now show the translated message.
- After stopping a G3 engraving, use **Center mirrors** on the Focus card
  to return the scanner to the center without moving the lift or restarting
  the job. One G3 acknowledged the command over USB on macOS. The final
  mirror position was not independently verified.
- On a calibrated G3, **Autofocus** and **Save focus position** center the
  mirrors first. Saving requires the camera to confirm overlapping dots
  in three pictures. Existing positions stay separate for each source.
  Autofocus warns if it reaches the saved height but cannot confirm overlap.
  The new sequence and dot checks have only been tested offline.
- During a single-source G3 job, the Job card shows the planned source
  from the compiled job. Mixed-source jobs omit the label. The display
  was tested with simulated jobs.
- If marking three rings manually loses the pattern center, **Line up again**
  lets you take a new picture. Alignment modes stay locked during capture.
- The Prepare step in camera alignment now reminds you to focus the laser
  on the material before placing the pattern and keep that focus through
  the final photo.
- Camera pattern setup now tells gantry users when to switch to Absolute
  Coords and turn off rotary without asking for a second burn up front.
- Camera alignment now guides you through burning, photographing and checking
  the ring pattern. It can recognize broken double rings and lets you mark
  three of them on the same photo when it needs help. Check the detected
  ring centers and error measurements before saving. Ring recovery was
  tested offline with saved images.
- Camera alignment retries an unstable lens correction using more of the
  factory calibration when available.
- Material Test and Interval Test now run on galvo lasers (Gweike G3 and
  JCZ boards): Start and Frame work from the test window, with the same
  checks as a normal job. On a galvo laser each side of the Material Test
  grid can also vary Frequency or Pulse width, a Laser source list chooses
  which source the test uses, and the test is placed in the middle of the
  field. Not yet run on a physical galvo laser.
- Galvo layers: the laser source and pulse width lists now show the value
  the layer uses, instead of a separate "Profile default" entry.
- The Stop button in Laser Control and in the quality test now reads as a
  plain button label in Czech, Greek, Finnish, Hungarian, Italian, Polish,
  Brazilian Portuguese and Swedish. Before, it read like an order to a
  person rather than a button.
- Deleting or switching off the active machine profile while a GRBL laser
  is connected no longer leaves the app checking jobs against a 200 × 200 mm
  placeholder. A profile is rebuilt from the size the laser reports, so
  framing and jobs that fit the real machine are no longer refused.

## 0.2.50

- Linux: when the system refuses a laser's USB port (Gweike G3, JCZ and
  Lihuiyu boards), Beam Bench now says so and offers **Allow USB access**,
  which installs the needed rule after the desktop's password prompt.
- Linux: G3 autofocus and automatic camera alignment are now offered, as on
  Windows and macOS. Not yet run with a G3 on Linux.
- Linux: a camera the system lists as "Name: Name" is shown under its name
  once.
- Galvo layers: "Profile default" for the laser source and pulse width now
  says which source and pulse width that is.
- Camera: Material thickness messages are translated, a thickness typed
  after a hand nudge of the overlay replaces that nudge, and Save and Line
  up again wait while a pattern line-up is saving.
- Switching machine profile reads the new profile's camera before its
  calibration and alignment.
- An air-assist test through the local API runs for at most 30 seconds.
- The unused shell permission is removed from the desktop app.
- Safety: framing through the local API or command line now needs the
  laser-on confirmation when the machine profile frames with the laser on,
  and framing a quality test follows that profile setting too. Raw G-code
  with a line break in it is refused. In remote mode the G3 lift, autofocus,
  camera align, frame preview, work light and return-to-home commands no
  longer act on the laser connected to this computer.
- Camera: a Material thickness still being typed is kept when the panel
  closes and is not saved onto another camera or profile.
- Stopping a 3D Sliced job on a remote host now names the pass it reached.
- After a job stops partway (the laser reset or lost power, the cable came
  out, Stop was pressed, or the computer went off), a laser with home
  switches can continue where it stopped. Beam Bench homes the laser, checks
  it is back in exactly the same place, shows the rest of the job in the
  Preview so you can pick where to restart, and burns the rest from a little
  before the stop. Frame shows where the rest will burn. Custom start
  G-code is sent again first, so air or an exhaust it switches on is back
  on. A job that cannot be continued now says why. Not yet run on a
  physical laser.
- Camera: line up the camera from a pattern the laser burns on cardboard or
  wood. Beam Bench measures every ring it sees, works out the lens and camera
  position, and shows how accurate the result is and where. Choose
  **Laser a pattern** in Align Camera. Not yet run on a laser.
- Camera: after a pattern line-up, type a **Material thickness** in the Camera
  panel and the camera picture is redrawn for the top of the material. A box
  or a thick board then lines up without burning a new pattern. It is an
  estimate: thick material can be about 1 mm off near the edges of the
  picture. Not yet run on a laser.
- On a GRBL laser, cancelling a job while the laser is moving now means
  homing again before Beam Bench relies on the laser's position. So does an
  alarm that stops the laser mid-move, such as a limit switch, even after
  Unlock. Cancelling after Pause and the alarm for a job that would leave
  the bed keep the position. Before, an Absolute Coords job, the bed edge
  check or **Return to Homed XY** could use a position the laser had lost.
- Camera live view and the latest capture in the Camera panel now show the
  same picture as the camera overlay on the canvas: corrected, placed on the
  work area and cut to it. Live view also opens the camera in the mode the
  overlay's captures are taken in, so framing and brightness match them.
  Before, live view showed the whole camera picture in a smaller camera mode,
  which could look darker, and the latest capture was shown uncorrected.
  Not yet run on a physical camera.
- Importing a file into a drawing with no layers works after a palette color
  has been picked. Before, Import failed with "Invalid ID".
- When an Ortur's motion sensor stops a job, Beam Bench now says so and
  suggests a firm, steady surface. Before, it only said the controller had
  restarted.
- 3D Sliced on a Gweike G3, or another laser with the same board, now shows
  which pass the laser is on. If the job stops, Beam Bench says which pass to
  set in **Start at pass**. The laser counts a marker sent at the start of
  each pass. Seen counting passes on one G3.
- Pressing **Stop** during a 3D Sliced job on a galvo laser now says which
  pass to set in **Start at pass**. Before, the message showed only when a
  job stopped by itself.
- On a Gweike G3, the remaining time now counts down while a job runs.
  Before, it stayed at the first estimate.
- The Feed and Power override buttons now show during a job only on a laser
  that can change them. A Gweike G3 cannot, so they no longer show there.
- A Gweike G3, or another laser with the same board, can now run as fast as
  15000 mm/s. Before, **Set up Gweike G3** limited it to 12000 mm/min
  (200 mm/s), which also slowed every job. Machines saved with that limit
  are raised when Beam Bench starts.
- If the connection to a GRBL laser loses a few lines during a job, Beam Bench
  now sends them again and the job carries on, when the laser's position shows
  none of them ran. When the job finishes, a note says it happened. Before, the job
  stopped with "The command stream is desynchronized". A constant power job
  with the laser on still stops at once, so the laser does not sit on one spot
  while Beam Bench checks. Tested with a simulated connection; not yet seen on
  a laser that drops data.
- On a Gweike G3, or another laser with the same board, the time allowed for a
  job and the remaining time now count the galvo's settling delays. Before,
  a fast job with many short lines could be stopped partway for taking too
  long. Not yet run on a laser.

## 0.2.49

- On Windows, a Gweike G3 now works directly over USB: status, Stop, reading
  the laser's settings, framing, the lift, autofocus, the work light and jobs.
  It uses the USB driver that came with the laser or WinUSB. Run on one G3
  from Windows with the laser's own USB driver and with WinUSB, where it
  marked and autofocused.
- Beam Bench no longer uses the separate G3 controller library on Windows,
  and **Set up Gweike G3** no longer asks for its folder. A G3 set up with
  that library in an earlier version shows status and Stop only until
  **Set up Gweike G3** is run again. Stage frame and Stage group are gone
  from the G3 service tools, and so are the command-line commands
  `machine stage-bsl-frame`, `machine stage-bsl-artwork`,
  `machine run-bsl-frame-once`, `machine load-bsl-grid` and
  `machine test-bsl-job-queue --sequence`.
- A Gweike G3 set up while it is connected can run jobs straight away.
  Before, Start appeared only after connecting again.
- After a Gweike G3 finishes a job, saving a focus position, autofocus,
  framing, the lift and the work light work straight away. Before, they said
  the G3 must be idle until Stop was pressed or the laser was connected again.
- **Set up Gweike G3** can read the laser's settings directly from the laser
  over USB, without the laser's own software, on macOS and Linux. Setup now
  works out the lens correction itself, so a G3 set up this way can run jobs
  on macOS and Linux. On one G3 the result matched the laser's own software
  exactly. Jobs have not been run from Linux.
- Setting up a Gweike G3 now resizes the open drawing to the laser's marking
  area, the same as switching machines does.
- The canvas no longer shows an origin cross for galvo lasers, which have no
  home corner.
- Camera live view now shows the corrected picture, the same as the camera
  overlay, when the camera has a saved lens or alignment correction. Before,
  it showed the uncorrected video.
- Gweike G3: the Frame control has a Box / Outline button. Outline traces the
  positioning light tight around the shapes of the design, like a rubber
  band, where Box goes around its bounds. Not yet run on a physical G3.
- Laser Control for galvo lasers is split into titled sections: Machine, Job,
  Focus, Frame, Light and door, and Options. Controls a galvo does not use are
  hidden: Job Origin, Show Last Position and Save G-code. Start From shows
  only when the project needs it changed.
- With a galvo laser active, the Move, Console and Macros panels, the Laser
  Position tool and the toolbar macro buttons are hidden, since a galvo has no
  head to move and takes no G-code. They come back, where you had them, when
  a gantry laser is chosen again.
- Galvo lasers count positions from the middle of the lens field, as galvo
  software usually does. The rulers, grid, grid snapping, the cursor and
  selection readout, and X and Y in Properties all read 0, 0 at the center,
  matching the job center shown under Frame.
- With Rotary Mode on, jobs, frames and previews now always start where the
  laser head is. Laser Control shows Start From as Current Position, locked,
  with a note saying why. Before, a project set to User Origin or Absolute
  Coords could not be framed or run until Start From was changed by hand,
  and the error explaining this was in English only. The project keeps its
  own Start From setting, which comes back when Rotary Mode is switched off.

## 0.2.48

- Add Experimental presets for the **xTool F1** and **F1 Ultra**, one per
  laser, for machines on older firmware. They connect with the USB cable as a
  network device, and Device Settings fills in the address and port. Newer
  machine firmware refuses this connection. None has been run on a physical
  machine by the project.
- When a network laser answers but not the way Beam Bench expects, a bug
  report now includes what it answered.
- Add presets for more machines with two lasers in one unit. Experimental,
  one preset per laser, each job selecting its laser first: **Creality Falcon
  T1C** (450 nm blue and 1030 nm infrared) and **WeCreat Lumos** (455 nm blue
  and 1064 nm infrared). The Lumos is sent one line at a time, and Beam Bench
  may show its jobs as finished early. Documentation-based, with the laser
  chosen on the machine itself: **AtomStack Kraft Dual Laser** and **ACMER P3
  IR & Diode**. None has been run on a physical machine by the project. The
  infrared beams are invisible: wear eye protection rated for both lasers.
- The Gweike G3 is no longer labelled Experimental. It has been run on one G3,
  where it framed, focused, marked with both laser sources and aligned its
  camera. On Windows, jobs still need the controller library, which Beam Bench
  does not include. Linux has status and Stop only.
- Other lasers with the same BSL galvo board as the G3 can now be tried, as
  Experimental. In **Set up Gweike G3**, tick **This is a different laser with
  the same board**. Connecting, status and Stop may work. Framing and jobs
  need the laser's own settings, which setup reads from what the software that
  came with the laser saved on this computer. A laser with one source, fiber
  or diode, is read too: setup ticks the box itself, and jobs run without
  switching a source output. Where the settings name no door input, the door
  is not watched. A laser whose settings cannot be read can still be added
  with standard values, to connect for status and Stop. None of this has been
  run on a laser other than a G3.
- Bug reports from a laser with this board now say what went wrong without
  anyone having to look it up: what setup found in the laser's settings (names
  and counts, not the files), how the machine is set up, what the board sent
  back when it did not answer as expected, and which check stopped a frame or
  a job. Use **Help > Report a Bug...** and name the laser's make and model.
- G3: the camera can now be aligned without clicking marks.
  **Align automatically**, in the camera alignment dialog, draws a small
  outline with the positioning light, finds it in pictures from the G3's own
  camera and saves where the bed lies in the picture. Only the mirrors move.
  Put something flat and plain under the lens, focus on it, and switch on the
  laser-power button on the front of the G3 first. If the camera does not see
  the whole outline, Beam Bench says so and changes nothing. This uses the
  G3's factory camera calibration, which **Set up Gweike G3** now copies from
  the laser's saved settings. For a G3 added before this version, Beam Bench
  looks for that file the first time you align, and takes it only when it is
  of the same machine. Run from a Mac on one G3 with a flat card under the
  lens, with the camera work light off and on: squares framed afterwards
  showed within 0.25 mm of their real place in the camera view, the runs
  agreed with each other within 0.25 mm across the bed, and **Stop** ended a
  run at once and left the saved alignment as it was. Not run on Windows. Not
  offered on Linux.
- Add Experimental presets for the Longer Nano Duo portable laser, one for
  each of its lasers: **Longer Nano Duo - 450 nm** (blue) and **Longer Nano
  Duo - 1064 nm** (infrared). Both are 160 × 140 mm over USB at 921600 baud
  and have not been tested on a machine. Each job first switches the laser
  into engraving mode and then selects its laser. Which command fires the
  infrared laser is worked out from the manufacturer's published firmware,
  not confirmed on a machine, so wear eye protection rated for both 450 nm
  and 1064 nm. The infrared beam is invisible. Nano Duo owners can help by
  using **Share machine test results**.
- Camera panel (macOS): the live view now shows its frame rate. It used to
  stay on "Waiting for video frames…" while the video was playing.
- G3 (macOS and Linux): the camera work light can now be
  switched there, directly over USB. **Camera work light** shows on the Laser
  panel once the G3 is connected, with **On** and **Off**, and can be used
  while the G3 is idle. `machine g3-work-light` on the command line does the
  same while Beam Bench is not connected to the G3. Run from a Mac on one G3:
  the light went on and off through the panel and from the command line,
  checked each time with a picture from the G3's own camera. Not run on
  Linux. A job after switching the light has not been run from a Mac.
- G3: the Focus card can now save the focus position that
  autofocus returns to. Focus one source on your material first, with the
  software that came with your laser or by hand. Then open **Focus position**
  on the Focus card and use **Save focus position** for that source. Beam
  Bench takes three pictures of the focus spot and saves where it is. The lift
  does not move. Autofocus is offered for a source once it has a saved
  position. **Set up Gweike G3** now also copies the height table autofocus
  needs from the laser's saved settings. A G3 that was added before this
  version has no height table yet: run setup again to add it anew. Run from a
  Mac on one G3 with a dark card under the lens: positions saved for both
  sources agreed within 0.12 mm with positions measured on that machine
  before, and autofocus returned the lift to within 0.1 mm of each saved
  position. Not run on Windows. Whether a position saved on one material
  holds on another has not been checked.
- G3 (macOS): autofocus now runs on a Mac. The Beam Bench
  window takes each focus picture with the G3's own camera, and every lift
  step is checked by a new picture. Autofocus needs a saved focus position,
  see the entry above. Run from a Mac on one G3: it focused both sources, and
  after the lift was moved 1.5 mm away it returned to the same position. The
  lift position on the Focus card is also read again without a warning right
  after a run.
- G3 (macOS): **Frame** and the lift buttons on the Focus card
  now work on a Mac, directly over USB, for a G3 that setup imported the
  factory values for. **Read axis counters**, under Service tools, works for
  any connected G3 there. Run from a Mac on one G3: it framed a 20 mm square
  and moved its lift by 0.1 mm and by 0.5 mm, up and down. On that G3 the
  outline is drawn by the machine's blue positioning light, which was on
  before and after framing as well. Beam Bench does not switch that light, and
  whether it can mark material has not been checked.
- PDF import now also converts text set in Type 1 and Type 3 fonts, the two
  kinds of embedded font it still refused. Type 1 is the older font format
  found in PDFs from typesetting and publishing tools. Type 3 fonts store
  each letter as a small drawing, which is how charts from plotting tools
  and some web pages printed to PDF carry their text. Position, size,
  spacing and colour are kept as for other fonts. A PDF is still refused,
  with the same message, when a Type 3 letter is a picture instead of a
  drawing, when a Type 1 font blends several designs, or when a character
  cannot be matched to a shape in the font.
- Add Experimental presets for the Longer Nano 6W and Nano Pro 12W portable
  lasers (100 × 100 mm, USB at 921600 baud). They are built from the
  manufacturer's published settings and have not been tested on a machine.
  Each job first switches the laser into engraving mode. Use a line interval
  of 0.06 or 0.09 mm. The Nano Duo is not included yet: the commands that
  choose its blue or infrared laser are not published. Nano Duo owners can
  help through **Request a machine preset**.
- PDF import now accepts files that use colour profiles. Before, a PDF whose
  colours or pictures were tagged with a colour profile was refused, which
  included every PDF saved through the Mac print dialog. Profiled and
  calibrated gray, RGB and CMYK colours are read as the plain colour with the
  same numbers. Lab, palette, spot and pattern colours are still refused.
- PDF import now accepts cropped pages. Before, any PDF page with a crop
  box was refused, even when the crop showed the whole page. Beam Bench now
  imports the part of the page a PDF viewer shows and cuts artwork off at
  the crop edge. Rotated pages are still refused.
- PDF import no longer refuses a file over settings that do not change its
  shapes: curve smoothness and colour conversion hints, overprint, and a
  form box written with its corners in reverse order.
- PDF import now converts text to outlines by itself when the PDF contains
  its fonts. Before, any PDF with live text was refused with a message asking
  you to convert the text to paths first. This works for TrueType and CFF
  (OpenType) fonts, including the two-byte kind that web browsers and office
  programs write, and keeps position, size, spacing, rotation and colour.
  Each block of text arrives as one shape per colour. Hidden text is skipped,
  and the structure tags those programs put around text no longer block the
  import. A PDF is still refused with the same message when a font is not
  included in the file or a character cannot be matched to a shape in the
  font, so letters are never dropped or drawn wrong. The other limits of PDF
  import are unchanged.
- G3 (macOS): **Set up Gweike G3** can now import a G3's own
  factory values on a Mac, and a G3 set up this way can run jobs from the Mac,
  directly over USB with no controller library. Setup reads the settings
  through the software that came with your laser, which has to be installed
  on the same Mac. In that software, connect to the G3 and use Read Parameters
  first. That software is built for Intel processors, so a Mac with Apple
  silicon also needs Rosetta. Only one version of that software is recognised
  so far. Other versions are refused with a message and nothing is read.
  Run from a Mac on one G3 with prepared test jobs, where both sources
  marked. A machine set up on the Mac itself has not marked yet.
- Fix GRBL lasers that could not be reconnected after an alarm with the laser
  on, for example a limit switch hit while framing. Beam Bench took the power
  value an alarmed controller keeps repeating for a live beam and refused to
  connect until the laser was switched off and on. It now connects, shows the
  alarm, and lets you stop and unlock from the app. A laser that reports its
  beam on or a job running outside an alarm is still refused, and that message
  is now translated and says what to do.
- G3 (64-bit Windows): **Set up Gweike G3** can now import a
  G3's own factory values. It reads the settings the software that came with
  your laser saved on the same PC: field size, both lens correction tables,
  power curves, pulse settings, the door input, the source switch and the lift
  steps. It shows what it found and where each value came from before saving a
  new machine. In that software, connect to the G3 and use Read Parameters
  first. Only one version of that software is recognised so far. Other
  versions are refused with a message and nothing is read. Run on one G3,
  where the imported machine framed, moved the lift and marked with both
  sources. Jobs still need the controller library, which setup cannot supply.
- G3 (Windows): fix a crash when the lift was stepped twice, or a second
  operation followed Frame or Stop, in one connection. Beam Bench now keeps
  one hold on the controller for the whole connection.
- G3: an imported fiber source offers the pulse widths the G3 manual lists,
  including 100 ns, as well as the width saved on the laser.
- G3: add **Set up Gweike G3** to Device Settings, on the G3's
  row under Discovery and on the Profiles tab. It adds the G3 as a named
  machine with a standard 110 mm field and its fiber and diode sources, so a
  connected G3 shows up by name with its panel. On Windows it is also where
  you choose the controller library folder, which is then saved with the
  machine. A G3's lens settings and library folder are now read from its
  machine profile.
- G3: **Stop** now works on macOS and Linux. It sends the
  controller's stop command directly over USB, which also switches laser
  output off, and waits for the controller to report idle. **Test Stop with a
  12-second wait** works there too. It runs a list that only waits, so nothing
  moves and nothing fires. Run from a Mac on one G3, idle and during such a
  wait. Stopping a job that marks has not been run from a Mac, because jobs
  cannot be started there yet.
- G3: connect to the G3 on macOS and Linux for status only.
  Beam Bench finds the controller, connects directly over USB with no
  controller library, and shows whether it is idle, running or paused.
  **Read G3 board status** and **Read G3 inputs** work there, as do
  `machine read-bsl-board-status` and `machine read-bsl-ports`. Framing, focus
  and jobs still need Windows, and the Laser panel says so. Run on one G3
  from a Mac, not yet on Linux.
- G3: rearrange the Laser panel for the G3. Job controls stay
  at the top. Below them are the work light and door check, a **Lens field**
  map that shows where the job sits in the field with its size and center,
  **Frame** and **Check job**, and a **Focus** card with the lift position,
  lift buttons and autofocus. The setup readouts and practice runs are now in
  a **Service tools** section that opens on demand and lists its answers in
  one **Results** list.
  The lift position is a relative counter, not a height, and is labelled
  that way. **Finish Framing** now reports "Framing stopped" in place of
  "Emergency stop sent".
- G3: add a **Door check** switch to the Laser panel. Turn it
  off to engrave items that do not fit under the cover. It is saved with the
  machine profile, and the panel shows a warning for as long as it is off.
- JCZ galvo (Experimental): replace the three first-use steps with one
  notice. Before the first connection to a board, Beam Bench says that we do
  not own every machine, that this driver has not been run on a real one, and
  that it is used at your own risk. Start is no longer locked until a pointer
  dry run, and the first mark is no longer limited to 30% power. The **Reset
  first-use checks** button and the matching command-line and Local API
  commands are removed. A board whose notice was already accepted is not
  asked again.
- Add Windows USB support for the Gweike G3: board status, job
  start and stop, framing, lift and autofocus controls, camera positioning and
  the work light. On one G3 it has cut paper with the diode source and marked
  black aluminum with the fiber source. On Windows, jobs need a separate
  controller library that Beam Bench does not include. The door input check
  has not been shown to detect an open cover, so do not rely on it.
- Camera panel: add a live view of the selected local camera.

- Galvo machines: new Experimental "3D Sliced" image mode. It engraves a
  grayscale height picture in up to 1000 passes, with optional cleanup
  passes, a pass counter and "Start at pass" to continue a stopped job.
- Keep 16-bit gray when a picture with more than 8 bits per channel is
  imported. It was reduced to 8 bits before, which cost a height picture its
  fine levels.
- Choose a laser source for each cut entry on a galvo machine with more than
  one source, and color the job preview by source. Both controls appear only
  when the active machine is a galvo or the project already has galvo
  settings.
- Add `beambench-cli job dry-run --galvo-profile FILE` to simulate a flat
  galvo job on the virtual board and count marking segments for each laser
  source. It needs no machine and installs no profile.
- Let a galvo machine profile's maximum speed go above 50,000 mm/min in the
  profile editors. The step buttons lowered a faster galvo speed to that
  limit before.
- Clear a cut entry's saved galvo source, frequency and pulse width when the
  local API sends `"galvo": null`. The old values came back after saving and
  reopening the project before.
- Include the USB specification and device release numbers of an attached
  galvo controller board in bug reports, so boards that share a USB ID can be
  told apart.
- List USB devices that carry the BSL controller family's USB ID in Device
  Settings under Discovery, for identification only. **Inspect BSL USB** and
  `beambench-cli machine inspect-bsl-usb` read the device's USB interfaces
  and endpoints without sending controller commands. Beam Bench cannot
  connect to or control a BSL board.
- Set the frequency and, on a source that offers it, the pulse width of each
  cut entry on a galvo machine. An empty field uses the laser source's
  default.
- Add **Laser source limits** to the Machine tab of Device Settings for a
  galvo machine profile: maximum power, frequency range and default, and
  whether a fiber source is a MOPA with an adjustable pulse width. The limits
  can be changed while disconnected and apply from the next connection.
- Note in bug reports when the computer slept while Beam Bench was open, with
  the time and length of the sleep. A USB connection that fails after sleep
  can then be told apart from a cable or driver fault.
- Fix mistranslated tab and focus labels. In most languages the **Tabs** tool,
  its menu item and hint, and **Tab Pulse Width** used the word for a window
  tab. They now use the word for the small uncut bridges that hold a part in
  the sheet. **Adjust Tab Height** in Resize Slots now names the joint's tab in
  French, Polish and Slovenian. **Focus Test** no longer reads as a test of
  concentration in Japanese, Korean, Polish and Turkish, and its menu item and
  dialog title now match in every language.

## 0.2.47

- Apply changes made to a group to the artwork inside it. Resizing or scaling
  a group from the Transformation panel, hiding it, changing its layer, power
  scale or cut priority, and locking it from the menu now reach every member.
  A hidden group is left out of the job, and the Layer list shows the layer of
  the group's artwork. A group's selection box stays fitted to its artwork
  after edits made inside the group.
- Explain a Windows USB serial adapter failure (Windows error 31) in plain
  language when connecting: replug the cable, try another USB port or cable,
  then reinstall the laser's USB serial driver. The message no longer falls
  back to raw technical text. Diagnostic reports now show whether the CH340
  opening recovery ran and which of its steps Windows rejected.
- Add USB presets for the Creality Falcon Pro 10W (400 × 415 mm), Falcon A1C
  5W and 10W (150 × 150 mm) and Falcon A1 Pro 20W (358 × 268 mm). Physical
  testing is pending.
- List the USB identity of an attached galvo marking controller board in bug
  reports. The listing is read only: Beam Bench does not open the board or
  send it anything.
- Add **JCZ galvo (Experimental)** for galvo marking machines with a JCZ LMC
  controller board (`9588:9899`) and a fiber or CO2 source, under the Direct
  USB connection. **This driver has never been run on a physical machine by
  the project.** It was built from an open-source reference and tested against
  a virtual board only, so physical testing is pending and owner reports are
  welcome. It supports vector marking, binary fills, pointer framing, pause,
  resume and stop. Three first-use checks apply to each board: a warning
  before the first connection, a pointer dry run (one frame and one Stop
  while framing) before Start unlocks, and a 30% power limit on the first
  mark. They are remembered per board across app updates, and **Reset
  first-use checks** in the connection form clears them. Boards that need
  firmware loaded into them are refused. Other galvo boards are not supported.
- Rename the **Direct USB (Lihuiyu)** connection to **Direct USB**, because it
  now lists two kinds of board.
- Stop the machine when Beam Bench is quit from the macOS menu or with Cmd+Q
  while a job is running. Quit with nothing unsaved used to leave at once, so
  the controller kept running whatever it had buffered. Quit now goes through
  the same path as closing the window, which stops the machine first.
- Keep **Stop** reachable while a remote host is running a job. **Laser
  connection** can no longer be switched back to **This computer** during a
  host job, and the toolbar **Stop** button stays visible when a status check
  from the host is missed.
- Keep Emergency Stop, Cancel, Disconnect, the test-fire safety timeout and
  window close working after an internal error. One crash while a job was
  running could leave every stop control failing until the app was force
  quit. A crash inside a running job now stops the machine, disconnects and
  reports the job as failed.
- Stop the laser when a remote host's terminal or SSH session closes, and when
  its Windows console window is closed. The host used to end without sending
  a stop. To keep a host running after logging out, run it as a service.
- Limit the local API's recovery cleanup to recovery files in the Beam Bench
  recovery folder. It used to delete any file path it was given. Asset import
  through the local API now checks that a file really is the image or drawing
  its name claims, and refuses files over 256 MB.
- Show a warning when settings cannot be saved to disk, for example when the
  disk is full or the settings folder cannot be written. Changes used to look
  saved and then be gone at the next launch. A settings change that the app
  rejects from the grid spacing, corner radius and language controls is now
  shown as well.
- Update four dependencies with published security advisories: `cookie` in
  the desktop app, and `minimatch`, `cross-spawn` and `ws` in the development
  tooling. None of the tooling packages ships in the app.
- Keep machine profiles when one saved value cannot be read. A single
  unreadable value, for example one written by a newer version, used to reset
  the whole profile list. Now only that value falls back to its default, the
  rest of the profile and every other profile stay, and Beam Bench names the
  profiles to check before running a job.
- Add **Restore Kept Settings** to the Preferences section of Settings. It
  appears when Beam Bench has kept a copy of a settings file it could not
  read, and brings back the settings and machine profiles from that copy. The
  settings it replaces are kept as a file in the settings folder.
- Refuse a damaged project file with a clear message instead of crashing. A
  project with a layer that has no cut settings, or with unusual characters
  in a layer color, could close the app on open.
- Stop a preference change from undoing a machine profile, recent file,
  saved position or image preset that was saved at the same moment.
- Start Beam Bench when its settings folder is read-only, full or on a drive
  that does not allow file locks. It used to exit without a window. It now
  starts as a single window and says that settings may not be saved.
- Keep the window responsive while a large job is being prepared. Status
  checks used to wait for the job to finish planning, which froze the window
  and held Emergency Stop behind them. They now answer at once from the last
  known progress. Exporting G-code for a large job no longer freezes the
  window either.
- JCZ galvo (Experimental): a connection that has asked to be reconnected,
  for example after a lost reply, now keeps asking after a confirmed stop
  instead of returning to ready. Jobs are fed to the board at the fast rate
  used for other streaming controllers. The waits for the board to accept
  more data and to confirm a stop are now lengths of time (25 seconds and 2
  seconds) instead of numbers of status checks. This driver has still never
  been run on a physical machine by the project.
- Remote host and local API: a token set in `BEAMBENCH_API_TOKEN` is now
  required on the local-only listener too, not only in network mode. Before,
  a host run behind an SSH tunnel ignored its token, so any program on the
  host computer could use the laser. With the token, the host also accepts a
  request that names a forwarded port, so the SSH tunnel setup in the remote
  host guide now works as written. A token that is set but too short stops
  the API from starting instead of being ignored. The host says at startup
  whether it requires a token. The network path is still plain HTTP.
- Use the artwork as it is drawn when moving the laser to a selection, moving
  a selection to a page corner or to the laser, and zooming to a selection.
  A rotated or scaled object was measured before its rotation and scale, so
  the laser head or the artwork could end up away from the visible corner.
- Send macros to the controller one line at a time, waiting for each line to
  be acknowledged before sending the next. A long macro could overfill the
  controller's input buffer and lose lines without any sign. A macro now
  stops at the first line the controller rejects or does not answer and says
  which line that was. Emergency Stop and Disconnect end a running macro.
  Console commands, a second macro, Home, test fire, Start and Frame are
  refused with a clear message until the macro finishes. The command-line
  `macros run` waits for the whole macro and reports the same failures.
- Refuse to save over a project file that another window or program changed
  after this window opened or last saved it. Two laser windows with the same
  project open could silently overwrite each other's work. Save As with a new
  name keeps both versions.
- Check whether an update can be installed from this window before
  downloading it. A second laser window used to download the whole update and
  only then say that updates are installed from the first window.
- Explain once, in each additional laser window, that it started with a copy
  of the settings and machine profiles and does not share later changes,
  custom materials, macros or art libraries with the other windows.
- Report an xTool D1 stop honestly when disconnecting. Disconnecting a D1
  during a job showed the notice meant for the xTool M1 ("keeps running its
  job") although the D1 is stopped on disconnect, and that notice hid a stop
  that had failed. A D1 that stops gets no notice now. One that could not be
  confirmed stopped gets the same "may still be running, use the physical
  stop" warning as an unconfirmed Emergency Stop.
- Warn when the connection to any controller is lost while the machine is
  moving or firing without a job (work started at the machine, a jog, a test
  fire or a console command) and the automatic stop could not be confirmed.
  Before, only "connection lost" was shown. A cable pulled from an idle
  machine still raises no stop warning.
- Include the artwork inside a selected group when exporting or printing a
  selection. Export Selection to SVG, DXF, PDF, EPS or AI and Print Selection
  left grouped artwork out, so a selected group produced an empty file.
- Offer a newer version when Beam Bench opens but its window fails to load.
  The update check used to live only in the window, so a version that could
  not show its window could never receive the fix. The "Beam Bench Could Not
  Start" dialog now looks for a newer version and offers to install it.
  Nothing is installed unless you choose Install Update. If the update cannot
  be installed from that window, the dialog names the version and the
  download page. No check is made when "check for updates at startup" is
  turned off.
- Remove the undocumented `POST /api/v1/machine/frame` route of the local
  API. It duplicated `POST /api/v1/jobs/frame` but did not start the job's
  background streaming, so a frame started through it could stall on a host
  without the desktop window. Use `POST /api/v1/jobs/frame`, which the
  command line and the documented agent surface already use.
- Translate the messages people report most, and stop offering Report on
  plain instructions. Seventeen messages are now recognized by a stable code
  instead of their English wording and shown in your language, among them
  "the machine is still moving", "this tool works on shapes, lines and text",
  "that click was too far from the outline", the camera permission message and
  three PDF import limits. Messages that only tell you what to do next, such
  as artwork outside the workspace or a shape on an image layer, no longer
  show the Report button. Anything that may be a real fault still does. The
  password-protected PDF message no longer asks you to contact the developers
  of a library.
- Local API and command-line error text for those messages now starts with
  the code in square brackets, for example `[machine_not_idle]`. The sentence
  after it is unchanged.
- Add a Manual connection option for USB serial lasers whose normal connection
  fails during detection. Open it under Connect, choose the controller type
  and confirm the maximum power value. Beam Bench then opens the chosen port
  at the chosen speed only: it does not try other speeds, reset the
  controller or read its settings. It still asks the controller for its
  status once and refuses a machine that is moving or firing. Power comes from
  the machine profile, which you confirm, because the controller is not
  asked. Stop, Emergency Stop and the other safety checks work as with a
  normal connection. Only GRBL-compatible controllers are offered. The normal
  Connect is unchanged. The "laser did not answer" and "controller not
  recognized" messages now point to this option.

## 0.2.46

- Show an unavailable cursor and explain why when an Outliner drop would move
  artwork to an incompatible layer.
- Clarify the difference between USB Serial for GRBL and direct USB for
  Lihuiyu controllers in the connection picker.
- Keep longer translated Settings tab labels readable and translate the
  machine selector’s empty state in Simplified Chinese.
- Add a USB preset for the stock AlgoLaser Alpha MK2 20W with a 400 × 410 mm
  workspace, front-left origin and M8/M9 air assist. Physical testing is pending.

- Add a CNC 3018 Pro laser preset for the Awoopecker V3.1 controller with limit
  switches, a 300 × 180 mm workspace and rear-left homing.
- Update i18next to 27.2.7 to address GHSA-6jcc-5g8w-32mx.
- Expand Ortur and Aufero USB presets with separate Laser Master 2 S2
  workspaces for the 10 W diode and 1.3 W infrared heads, additional Laser
  Master 3/3 LE and Aufero Laser 2 modules, and six factory extension profiles.
  Physical testing is pending.

- Give slow USB serial ports up to one second per write to accept the first
  GRBL status query. Retry failed writes on the same port for a two-second
  window and require a fresh status reply before connecting. Connection
  diagnostics include the port and driver error if the writes keep failing.

- Add ten Two Trees USB presets for legacy TT and TTS engravers, the TS1 Mini,
  TS2 40W, TS2 20W/40W Max and TS3 10W flatbed. Identify the TTS-55 Pro by
  its 5.5W module and explain how to position jobs on machines without
  homing switches. Physical testing is pending.

- Run USB lasers independently from one computer. Choose File > Open Another
  Laser Window and connect each window to a different serial port. Each copy
  keeps its own settings and crash recovery. Its title shows the connected port.
  Use the first window for network controllers and software updates.

- Add Monport K40 GRBL 2.0 and K40 Pro 40W USB presets with a 300 x 200 mm
  workspace and rear-left origin. Include setup guidance and framing,
  vector/raster output and saved-settings tests. Physical testing is pending.

## 0.2.45

- Add 18 Artilume USB presets for documented T1, T1-P, U1 and A4 modules,
  including 1064 nm IR options. Preserve each model's X/Y travel and homing
  setup. Physical testing is pending.

## 0.2.44

- Add 33 AtomStack USB presets, including Swift 7W/12W and documented original,
  Pro, Max, P1, Kraft Lite, Hurricane and Glacier configurations. Retain separate
  baud rates, workspaces, power modes and air commands by model. Physical
  testing is pending.
- Update remembered USB baud when applying a machine preset so reopening Device
  Settings uses the selected model's connection speed.
- Keep resized rounded and concave rectangle outlines consistent with tab
  placement, previews and cutting paths, including older projects and clones.
  Recheck tab hits at click time and remove highlighted markers at their
  actual positions, avoiding stale-selection and zoom-related failures.
- Import SVG colors onto matching layers automatically, as with PDF and AI.
  Preserve existing cut settings and create ordinary Line layers for new colors.
  Retain label colors, multicolor text and reused text copies. Exclude image
  and tool operations from color matching and avoid unused fallback layers.
  Keep layer colors when exporting SVGs so importing them again retains the
  separation. Honor explicit permission to import onto a selected tool layer.
- Use Finish Framing to end continuous framing after the current lap and its
  return move. Red Stop still interrupts immediately.
- Move grouped artwork with its selection box when editing X or Y in the
  Transformation panel.
- Add USB machine presets for the original Creality CR-Laser Falcon 5W, 7.5W
  and 10W with a 400 x 415 mm workspace. Physical testing is pending.

## 0.2.43

- Choose which page to import from a multipage PDF through File > Import or
  drag and drop. Single-page PDFs import directly. PDFs with no readable pages
  show a separate message. The picker and error are available in all 23 languages.
- Separate routine USB status checks from job replies on the Creality Falcon2
  Pro 40W to reduce interruptions during long engraving jobs. The reproduced
  freeze passed a simulated retest. Confirmation on the physical laser is pending.

## 0.2.42

- Fix a timing issue where a routine GRBL status check could take a reply
  intended for a job that had just started, causing the job to stop later.
  This update is ready for a retest on the reported Falcon2 Pro 40W.

## 0.2.41

- Add Help > Tutorials & Practice Files, linking to the Beam Bench lessons,
  videos and practice downloads from both desktop menus in all 23 languages.
- Remove consecutive duplicate rapid moves from generated GRBL G-code.
- Use the selected framing speed for the laser-off approach and return moves,
  including continuous frames, instead of rapid travel.
- Start frames at the nearest point on their perimeter so edge and corner job
  origins close each lap without retracing a side. Stop and Cancel remain immediate.
- Apply image and object transforms to job-origin bounds so scaled artwork
  frames and engraves at the intended Current Position or User Origin.

## 0.2.40

- Add desktop controls for serial numbers, date/time text and CSV personalization
  under Tools > Personalize Text and Text Properties. Preview each result, choose
  rows or copy counts, and set horizontal and vertical spacing before generating
  editable text copies. Undo or redo the complete batch in one step.
- Keep CSV data with the project, validate headers and row ranges, and preserve
  quoted, multiline and Unicode values. Generated serial numbers and dates stay
  fixed while the original text retains its reusable personalization settings.
- Fix Copy Along Path opening without its options from the native desktop menu.
  Use the existing controls to choose copies and rotation along a guide.
- Fix Art Library saves reporting a thumbnail error after artwork was already
  saved. Refresh saved artwork correctly and restore missing vector thumbnails.

## 0.2.39

- Retain confirmed framing requests, rejection reasons and command history in
  diagnostic reports, including after Stop, Disconnect or routine status polling.
  Keep the existing framing controls and confirmation behavior. These diagnostics
  help investigate framing failures; the reported RAY5 unexpected movement is
  not yet explained.
- Replace Go Machine Zero with Return to Homed XY. Return X/Y to the position
  measured after successful homing, with the laser off and the selected feed,
  and leave Z unchanged. Refuse the return when its homing reference is lost or
  position-report units are unknown.
- Read UTF-16 SVG files and SVGs with declared legacy encodings. Preserve the
  same decoding when importing compressed SVGZ files and editable text.
- Reject manual GRBL homing when the controller reports `$22=0`, matching the
  existing automatic-homing guard. Keep Current Position framing available on
  machines without homing switches.

## 0.2.38

- Update the lint tooling's minimatch dependency to fix a newly reported
  pattern-processing denial of service.

- Fix Linux AppImages failing to start for ordinary users because the packaged
  launcher lacked execute permission. Audit stored permissions before signing.
- Use native Linux camera capture instead of the WebKit camera portal. Keep
  capture off the UI thread, with bounded reads and frame-format validation.
- Show the selected local or remote connection destination in Device Settings.
  Hide local connection controls in remote mode and provide an explicit switch.
- Preserve custom tool-layer names and entry IDs when opening projects or
  restoring recovery files.
- Restore Material Test fill visibility and keep overscan motion separate from
  burn geometry. Place speed labels outside the grid using resolved glyph bounds.
  Corrected labels can shift the grid within a job centered by its full bounds;
  sample sizes, spacing, speed and power remain unchanged.
- Add a documentation-based Creality Falcon A1 10W USB preset with a 381 x 305 mm
  workspace. Physical machine testing is pending.

## 0.2.37

- Update ZIP dependencies and reject project archives with conflicting local
  and central file headers. Keep compatibility with projects saved by 0.2.36.
- Remove the updater's unused legacy ZIP dependency while retaining the
  shipped Windows, macOS and Linux update formats.

- Discover live Windows serial device interfaces even when the port is missing
  from the legacy setup-class and registry lists. Keep USB device information.
- Recover a missing Windows COM alias by opening its exact live serial device
  interface. Preserve baud and control settings, and stop on access errors or
  conflicting device registrations.

## 0.2.36

- Continue GRBL baud detection when Windows rejects serial settings, keeping
  later baud rates and the classic GRBL reset fallback reachable. Preserve
  missing-port, access-denied and I/O failures.
- Disable serial Connect when the selected port is absent from discovery. Keep
  saved port preferences so the same port can be selected when it returns.
- Include Windows registry-only COM ports even when SetupAPI finds the same
  number of ports or more. Preserve USB information for ports found by both.

## 0.2.35

- Run desktop jobs on a stationary Beam Bench host with a USB-connected laser.
  Transfer the project, preview and preflight against the host's machine profile,
  then start explicitly. Jobs continue when the laptop disconnects, and reconnecting
  does not replay Start. Host setup is documented for Linux and Windows.
- Recover Windows CH340 serial initialization failures while preserving the
  requested baud rate and complete port settings. Connection diagnostics retain
  the original native Windows error when recovery is unavailable.
- Fix fresh Windows installations failing with a missing `MSVCP140.dll`.
  Desktop and CLI release executables now include their C and C++ runtime.
  Windows CI verifies actual startup with those runtime DLLs blocked.
- Handle Windows host Ctrl+Break through the clean controller shutdown path.
- Update Rustls to 0.23.46 and backport the GLib string-iterator safety fix to
  the compatible GTK3 dependency. Test the GLib fix with optimizations enabled.
- Refresh the repository overview, platform downloads, Windows build instructions,
  remote-host documentation and release information.

- Keep Craftgineer and PrintCutCarve artwork previews on a white background
  so black and transparent designs remain visible in dark mode.

## 0.2.34

- Connect Craftgineer and PrintCutCarve accounts from the Library or the new
  Connected accounts page in Preferences. Both Library tabs stay visible
  before connecting. Free and paid accounts can use their own available files.
- Browse, search, preview and insert saved Craftgineer files and PrintCutCarve
  designs. PrintCutCarve free samples saved to My Downloads appear in its
  connected library. Inserted artwork remains in the local project offline.
- Use browser sign-in and optional secure account storage. A verified paid
  subscription to either connected service hides the startup ad. Remembered
  paid access works offline until its verified end date; free files and pack
  purchases keep the ad.
- Add documentation-based USB presets for ACMER P1 S Pro 6W/10W,
  P2 10W/20W/33W and S2 Pro 36W/48W, with model-specific workspaces and
  translated setup guidance. Physical testing is pending.
- Import vector PDFs that retain unused text spacing or scaling commands.
  Actual PDF text still requires conversion to paths before importing.

## 0.2.34-rc.3

- Keep Craftgineer and PrintCutCarve Library tabs visible before connecting,
  with account prompts and a compact two-column tab layout.
- Add Connected accounts in Preferences. Connection progress and the remember
  choice stay in sync with the Library, and account changes apply immediately.
- Prepare fresh signed packages for integration and platform testing.

## 0.2.34-rc.2

- Add PrintCutCarve pack browsing and original SVG imports alongside Craftgineer.
  Free and paid accounts can connect to their own available library files.
- Hide the startup ad for a paid subscription verified through either connected
  service. Remember its verified end date in the OS password store for bounded
  offline use. Free files and individual pack purchases keep the startup ad.
- Prepare signed packages for account and platform validation. This candidate
  does not publish a release or advance the stable update manifest.

## 0.2.34-rc.1

- Add the optional Craftgineer library connection for active paid subscribers.
  Browse, search, preview and insert saved SVG, PNG, JPEG and WebP files in the
  Library drawer. Inserted artwork is saved locally with the project.
- Use browser sign-in and the operating system's password store, with a
  session-only option when secure storage is unavailable. Recheck access and
  the destination project before inserting a downloaded file.
- Prepare signed candidate packages for account and platform validation. This
  candidate does not advance the stable update manifest.

## 0.2.33

- Fix Linux AppImages failing before startup on newer distributions when the
  bundled systemd library overrides the host library required by the launcher.
  Remove that library from the package while retaining the Ubuntu 22.04 build
  baseline and existing camera, font and update-relaunch compatibility.
- Linux releases must now start the final signed, unmodified AppImage and reach
  the actual frontend on Ubuntu 22.04, 24.04 and 26.04 before upload. Record
  both Kubuntu packaging incidents and the required regression checks.

## 0.2.32

- Add Experimental native USB support for stock xTool D1 5W/10W and D1 Pro
  5W/10W/20W/40W blue-diode modules at 230400 baud. Include four USB presets,
  physical-button start/resume, acknowledged streaming, required laser-off
  framing and confirmed stop. Public vendor protocol evidence and emulator
  tests are recorded; physical validation is pending.

- Add Experimental native Wi-Fi support for stock xTool D1 5W/10W and D1 Pro
  5W/10W/20W/40W blue-diode modules. Verify file readback, use physical-button
  start and ordered status confirmation, and require a laser-off frame before
  Current Position jobs. Include stock-module presets and protocol evidence.
  Physical validation is pending; accessory modes remain deferred.

- Add 24 documentation-based GRBL USB presets across Ortur/Aufero, AtomStack
  Pro V2, standard Creality Falcon2, Sculpfun S10/S30/Ultra and Two Trees
  TTS/TS2 configurations. Use model-specific workspaces, power modes and
  documented S30 air control. Guidance is translated in all 23 languages;
  physical testing is pending.
- Add documentation-based USB presets for Longer RAY5 5W, 20W and 40W,
  and Laser B1 20W, 30W and 40W. Use model-specific workspaces, M3 for
  RAY5 40W, and M8/M9 air control for B1. Physical testing is pending.
- Add a Longer RAY5 10W preset for GRBL 1.1 USB controllers, with documented
  workspace, origin, baud and power scale. Physical testing is pending.
- Linux AppImages recover from the environment inherited during an automatic
  update restart. Camera plugins and the bundled font policy use the new mount
  without requiring a manual quit and reopen. Custom host paths remain intact.

- Update Vite to 6.4.5 to include development-server file-access fixes.

## 0.2.31

- Fix Linux AppImage camera capture failing with "Camera not found" when the
  launcher hid installed GStreamer plugins. Restore normal host plugin discovery
  while preserving explicit user settings. Add a final-package media regression
  check so releases verify the generated launcher and a synthetic capture.

## 0.2.30

- Import CLB material library files (`.clb`) and save complete, ordered material
  recipes, including all sub-layers and their advanced settings.
- Apply kerf compensation to closed Line cuts in preview and machine output,
  including opposite offsets for nested holes. Preserve tab source information.
- Restore saved panel layouts before mounting the workspace so startup effects
  cannot overwrite panel sizes with defaults.
- Add documentation-based USB presets for Creality Falcon2 Pro 22W and 60W,
  with their respective 400 x 415 mm and 400 x 400 mm workspaces. Physical
  testing is pending. Exact model suggestions avoid ambiguous Falcon variants.

- Update vulnerable frontend test and build tooling. Document the remaining
  build-tool Braces and native Linux GLib dependency advisories.

## 0.2.29

- Panel layouts and other preferences can be saved even when the local API
  could not start because its token is invalid or its port is unavailable.
  Actual API changes still require valid configuration before they are saved.

## 0.2.28

- Put the layer color beside its name and group Show, Output, and Air Assist
  for layers with one cut setting. Compact icon buttons have a clearer enabled
  highlight; Air Assist remains independent for each setting in a cut stack.
  Use the full Output label in each supported language.
- Translate the macOS application-menu Settings command with the selected
  language, as the Settings dialog already does.
- Linux AppImage: avoid the renderer crash caused by newer system color fonts.
  The app uses monochrome font fallbacks; normal system fonts remain available.
  Respect an explicit display backend and use native Wayland when X11 is absent.
- Keep the preceding Linux startup log and include bounded, scrubbed startup
  output in feedback, so restarting after a crash no longer loses the evidence.
- Error reports retain the failed operation's name. A missing-machine-profile
  error now opens Machine Profiles directly from the notification on every
  platform, including macOS with its native menu.
- Add documentation-based USB presets for Creality Falcon2 Pro 40W and
  Two Trees TT-5.5S. The TT-5.5S uses its documented M3 constant-power mode.
  Preset guidance is available in all supported languages.
- Applying a GRBL preset after connecting keeps the controller's detected power
  scale, including in the preset preview, instead of replacing it with a default.

- Accept CR, LF, and CRLF line endings from TCP controllers, including split
  CRLF replies. Failed network handshakes now distinguish no response bytes
  from received data without a recognizable GRBL status reply.

- Offset Fill preserves holes and nested islands when “Fill shapes individually”
  is selected, even when their outlines are separate objects.

- Quitting an untouched new project no longer asks to save. Its starter C00
  layer is initialized without marking the document as changed.

## 0.2.26

- Keep asking a GRBL network controller for its status for up to 3 seconds,
  so Wi-Fi bridges that are slow to answer the first query can connect. Only
  read-only status and identity queries are sent while connecting.
- Include network controller traffic in feedback reports, as serial
  connections already do, so failed Wi-Fi connections show what the controller
  sent back.
- Opening a project that was moved or deleted now explains what happened and
  removes it from Recent Projects, instead of showing a raw file system error.
- Disconnecting during a GRBL job or jog now stops the machine first instead of
  only closing the connection, and warns if the stop cannot be confirmed.
- Emergency Stop sends the reset even when reading from the controller fails,
  before trying to reconnect.
- Emergency Stop and app shutdown no longer accept a controller that still
  reports laser output as stopped.
- Press-and-hold jogging works on machines whose coordinates are negative, and
  one press never travels more than the bed size when the position is offset.
- Pausing a GRBL job in spindle mode (`$32=0`) now turns the output off once
  the machine is holding, so a paused job never burns one spot. Resume turns it
  back on.
- A GRBL job now stops with a clear message if the controller stops answering
  for 15 seconds, instead of showing Running indefinitely. Homing commands in
  custom job G-code are allowed to take longer.
- If Pause cannot be sent, the job now stops and the machine is released,
  instead of stalling while still showing Running.
- Air-assist commands combined with other words (for example `M7 S0`) now wait
  for the controller's acknowledgement before any following motion is sent.
- Marlin, Snapmaker and Smoothieware: a job that fails partway now sends the
  controller's emergency halt (M112) instead of leaving queued moves running,
  Emergency Stop can resend it afterwards, and disconnecting during a job halts
  the machine first.
- xTool M1: Emergency Stop now confirms from the machine's own status that it
  stopped, reports an unconfirmed stop instead of assuming success, and is no
  longer held up by a slow Wi-Fi status check for more than a few seconds.
  Disconnecting during a job explains that the job keeps running on the
  machine.
- If a job fails and the automatic stop that follows also fails, Beam Bench now
  says so and asks you to use the machine's physical stop.
- Ruida and Lihuiyu recovery errors now include physical-stop guidance.
- After a USB laser is unplugged or reset, Beam Bench no longer reconnects to a
  different device that happens to use the same USB chip (common with CH340
  boards). A renamed port is followed only when it is clearly the same device.
- Replies already received from the controller are no longer lost when a later
  read fails, and USB input without line endings is now bounded.
- Press-and-hold jogging keeps moving while the button is held. It previously
  stopped itself as soon as the machine reported it was jogging.
- Test fire: if starting fails after the command may have reached the machine,
  the laser is turned back off; moving, jogging and homing are refused while
  test fire is held; and a failed laser-off during disconnect now falls back to
  a controller reset instead of being ignored.
- Emergency Stop no longer waits behind slow actions such as Check Job on a
  large image or connecting, and those actions no longer freeze the window.
- USB reconnect requires a matching device serial number before following a
  renamed port, and rejects a reused port with a different known identity.
- Failed test-fire starts retain laser-off retries when the first stop fails;
  motion stays blocked until the stop succeeds. Manual motion and fire start
  are synchronized so fire cannot begin between a safety check and a move.
- Marlin and Smoothieware now report a failed automatic emergency halt alongside
  the original job error, including physical-stop guidance.
- Reduce travel moves no longer changes layer order, mixes passes, or cuts an
  outline before the holes inside it; it now only reorders shapes within each
  layer pass.
- Fill and Offset Fill honor each object's power scale; an object set to 0%
  power no longer burns. Inner-first cutting also works when objects use
  different power scales. Mixed-power fills preserve holes and overlap
  cancellation, and burn each surviving region once.
- 180 and 270 degree scan angles engrave the image in place instead of
  rotating it, so crosshatch passes line up.
- Angled scans no longer distort images with non-square pixels. Rotated
  bitmap limits are checked before allocating memory.
- Transparent areas of images in older projects no longer engrave black.
- Remove overlapping no longer deletes shapes that only resemble another. It
  also preserves group order when objects use different power scales.
- Images and fills are placed half a line more accurately, and filled shapes
  no longer engrave slightly wider than their outline.
- Very large fills at a tiny line interval are rejected up front instead of
  exhausting memory.
- The preview shows full detail for large fills, and closed shapes count their
  final edge in distance and time estimates.
- A plan warning now explains when an image is on a layer that cannot engrave
  it. Multi-pass Offset Fill and jobs with many tabs plan faster.
- A settings, material or macro file that cannot be read is no longer replaced
  with defaults on the next save. Beam Bench keeps a copy of the original,
  restores every setting it can still read (such as machine profiles), and
  says so at startup.
- Opening an older project that mixed images and vector shapes on one layer no
  longer turns disabled or hidden artwork back on. Beam Bench now says when it
  reorganized layers.
- Restoring a crash-recovery copy keeps that copy until you save, so a second
  crash loses nothing, and Save goes back to the original project file.
- Projects from a newer Beam Bench file format are refused with a clear
  message instead of opening with settings silently dropped. Projects last
  saved by a newer version open with a warning.
- Project saves keep the file's permissions and follow symbolic links, and
  settings and projects are flushed to disk before they replace the old file.
- Importing preferences backs up the current settings before replacing them.
- PDF, EPS and AI exports are no longer upside down and now include images.
  Design exports leave out hidden layers (such as PDF clipping masks) and
  replace the destination only once the export is complete.
- DXF, EPS and AI imports are no longer upside down. Their bottom-left corner
  lines up with the bed's bottom-left, matching exports, so files round-trip.
- SVG import: text follows the document's scaling and group transforms,
  rotated or skewed text imports as outlines
  instead of disappearing, clip paths are applied, hidden shapes are skipped,
  and image links to files on this computer are no longer read.
- Very large vector files and files with more than 250,000 shapes are refused
  with an explanation instead of exhausting memory.
- Editing a node on a shape that was moved or resized no longer makes the
  shape jump back to where it was first drawn, and trimming a rotated shape no
  longer rotates it a second time.
- A failed edit now changes nothing. Previously some failures left a half
  finished change behind, such as a linked clone becoming unlinked, and
  cleared Redo. Undo after editing a clone's nodes now restores the link.
- If an edit hits an internal error it is undone, and saving keeps working
  instead of failing until the app restarts.
- Beam Bench no longer saves a project it could not open again. A change that
  would push an object beyond the range it can store is refused, and a save
  names the object with an invalid size or position instead of writing it.
- Delete inside a group (after double-clicking into it) removes only the
  selected objects, not the whole group. Deleting objects also removes them
  from their groups, and groups left empty are removed.
- Copy Along Path on a closed shape places the number of copies you asked for.
- Slow actions (import, export, offset, boolean operations, optimize, arrays,
  convert to bitmap, Nest Selected and autosave) no longer freeze the window,
  so Emergency Stop stays responsive while they run.
- Beam Bench warns when automatic recovery copies keep failing, and undo
  history is limited by memory as well as step count on very large designs.
- Grid and circular arrays and Copy Along Path are limited to 100 copies per
  axis for every caller, matching the dialogs.
- Pressing a jog button and then switching windows, closing the Move panel or
  losing the connection no longer starts a jog. Only releasing the button
  completes a tap.
- The toolbar New and Open buttons now ask about unsaved changes, like the
  menus and shortcuts.
- If a job stops with an error, the reason stays on screen until you dismiss
  it, so it is still there if you were away from the machine.
- Property fields (power, speed, line interval and others) save when you leave
  the field or press Enter, within their allowed range, instead of on every
  keystroke. Typing a value is one undo step.
- Opening a project while an earlier refresh is still loading no longer brings
  the earlier project back, refreshing no longer drops a vector's rotation,
  a nudge is never applied twice, and the machine panel no longer shows Ready
  after you disconnect.
- Switching tools or losing the pointer mid-drag puts objects back where they
  were, a two-point scale and rotate is one undo step, and a slow text or warp
  result no longer interferes with what you are doing now.
- Machine, camera, update and variable text messages are translated, and a
  save error that happens to contain the word "cancelled" is no longer hidden.
- Opening Beam Bench a second time brings the open window to the front, and
  another program using its port no longer stops it from starting. The app
  window now runs with a content security policy.
- The local API refuses requests addressed to any host other than this
  computer, which blocks DNS-rebinding web pages from reading project data.
  Allowing network devices now requires an access token
  (`BEAMBENCH_API_TOKEN`, see docs/cli.md); without one the network API does
  not start. Files served by the API cannot run scripts.
- Updated the TLS library used for updates and feedback to fix a published
  vulnerability.
- Emergency Stop is no longer held up while a large job is being prepared,
  and on the xTool M1 it is sent on its own connection so a status check or
  upload in progress cannot delay it.
- Cancelling a GRBL job now confirms the machine stopped, like Emergency Stop,
  and warns if it cannot. Cancelling while disconnected clears the job.
- Disconnecting during a job no longer reports a spurious "job failed".
- Test Fire still held when a job starts now blocks the start instead of
  running into the job.
- Custom header, footer and air-assist G-code that switches to relative or
  inch mode no longer changes how the job's own moves are read.
- Very slow speeds are written with decimals (for example F0.4) instead of
  F0, which GRBL rejects.
- Older GRBL 0.9 boards: their text error and alarm messages now stop the job
  with the controller's own message.
- xTool M1: a slow Wi-Fi reply no longer marks a running job as failed. Beam
  Bench only gives up after 20 seconds without an answer.
- Opening another project while an edit, ruler guide or material preset is
  still finishing no longer changes the newly opened project. Switching
  cameras no longer lets the previous camera's calibration overwrite the new
  one.
- Choosing an API port that is already taken keeps the API running on its
  current port. Resetting or importing preferences that cannot be applied no
  longer saves them anyway.
- The job check before starting now shows every common check in your
  language, and bed sizes, bounds, overscan and speed suggestions in your
  chosen unit (millimetres or inches).
- Connection failures now explain what to try (power, cable, USB driver,
  baud rate, other software holding the port) in your language instead of
  showing an internal code. Unconfirmed stops and lost connections show the
  safety instruction in your language too.
- Camera overlay controls require a selected machine profile and explain how
  to set one up. Failed visibility and opacity changes keep the confirmed state.
- Replies from edits and node tools are checked when they are applied, so a
  reply that arrives while another project opens cannot alter that project.
- Camera calibration and alignment saves and resets discard replies after
  switching cameras or machine profiles.
- Importing or resetting preferences and changing API settings run in the
  background, keeping the window responsive during network retries.
- Outlined SVG text uses the bundled font when system generic fonts are
  unavailable, so rotated text does not disappear on those systems.

## 0.2.25

- Translate the network connection label and job preparation/sleep warnings in
  every supported language.
- Allow GRBL and generic GRBL-compatible controllers over TCP, preserving status
  validation and firmware-choice checks. Label network connections as Wi-Fi /
  Ethernet, and stop replying to Telnet option refusal acknowledgements.
- Keep the computer awake during active or paused jobs and framing. Release the
  sleep protection when the job ends, and warn if the OS cannot provide it.
- Make Frame Continuously repeat the prepared frame until stopped, without
  changing its placement between passes. Add a framing-speed control beside
  Frame, sharing the Move panel's speed and display units.
- Clear interrupted canvas drags and panning when pointer capture is lost or
  the window loses focus. Prevent delayed node loading from reviving a released
  drag.
- Correct vertically inverted bitmaps imported from LBRN project files and
  preserve per-image power scales used by MGL calibration grids. Re-import the
  original `.lbrn` or `.lbrn2` to repair earlier imports. Saved Beam Bench projects
  are not automatically flipped, since they may contain manual corrections.
- Release failed GRBL connections when the initial engraving or framing commands
  cannot be sent, retaining diagnostic progress so a fresh connection can retry.
- Import compressed-object PDFs, nested vector forms, and embedded grayscale/RGB
  images with bounded decoding. Preserve form transforms, resource scopes, and
  clipping; apply image clipping through grouped, non-output vector masks.
- Correct PDF and PDF-compatible Illustrator orientation on the canvas while
  keeping vectors and images aligned at their original physical size. Accept
  solid-stroke dash resets. Unsupported transparency and effects still fail
  explicitly, without committing partial artwork.
- Translate port-unavailable troubleshooting guidance into Brazilian Portuguese.
- Plan large and multi-pass images with much less memory. Dense dithered
  images share one bitmap across angle passes, and GRBL jobs stream from a
  disk-backed spool in the user cache folder instead of holding the whole job
  in memory. Set `BEAMBENCH_RASTER_CACHE_MB` to change the raster cache size.
- A zero image power scale now keeps the laser off in grayscale mode instead of
  burning at the layer minimum.
- Exported G-code keeps an existing file's permissions (new files are readable
  by other accounts) and writes through symlinked destinations. Exports are not
  limited by GRBL's streaming line length.
- On Linux, suggest a BRLTTY conflict only when the port actually fails or is
  busy while BRLTTY is running, and include BRLTTY status in feedback reports.
- Very detailed images on controllers other than GRBL now fail preflight with
  guidance to reduce DPI or size, instead of running out of memory.
- Emergency Stop is sent immediately even while a job or frame is still being
  prepared, and that job no longer starts afterwards. Recheck cancellation after
  command generation and before sending the first commands. E-stop also cancels
  a pending Start during UI preview, preflight, or variable-text preparation.

## 0.2.24

- Import vector PDFs and PDF-compatible Illustrator files that use ordinary
  opaque graphics state settings. Resolve page resources and report unsupported
  transparency or effects specifically instead of rejecting every `gs` command.
- Layer speed controls follow the active machine profile's maximum speed,
  including after profile edits or switches. Slider endpoints reach the exact
  maximum in every display unit, and new speed edits respect that limit.
  Existing project speeds are preserved when changing machines, with an inline
  notice when a saved speed exceeds the selected machine's limit.

## 0.2.23

- Fix disabled Home and Home on connect for GRBL compatibility sessions,
  including the BlazeX M3 connected with a grblHAL compatibility selection.
- Report Home on connect failures as homing failures instead of network
  connection failures.

## 0.2.22

- Add a BlazeX M3 10W preset with a 200 x 150 mm workspace and GRBL defaults
  based on manufacturer documentation and an owner configuration.
- Add optional Home on connect for GRBL machines. It uses the normal homing
  command once per connection, skips rotary mode and disabled controller homing,
  and keeps machine coordinates unreferenced until homing completes.
- Explain unreferenced positions after power-on and distinguish the profile's
  Homing flag from controller settings. Bug reports now include controller
  homing enable and direction settings when available.

- Fix a canvas crash on system webviews that do not support rounded rectangle
  drawing. Selection labels, marquee counts, text-box dimensions, rounded
  rectangles, and their drawing previews now use a compatible fallback that
  preserves rounded corners.

## 0.2.21

- Numeric fields can be cleared completely while typing a replacement value.
  Leaving a field blank restores its last valid value. This also fixes feed
  rate and network port editing.
- Home is available when a homing-capable GRBL controller starts in Alarm.
  Delayed Idle replies no longer end the homing state prematurely. Active
  jobs, rotary mode, and unsupported controllers still prevent homing.
- LBRN project imports preserve curve handles on smooth nodes in `.lbrn2` files,
  preventing distorted outlines and fills when a coordinate ends with the
  smooth-node marker.

## 0.2.20

- Request missing machine presets and share owner test results from the preset
  picker without an account. Reports offer a privacy preview, optional reply
  email and save-to-file fallback, and exclude project data and logs.
- Add a documentation-based Sculpfun S9 preset with a conservative 410 x 415 mm
  workspace and stock homing/air-assist defaults. Physical testing is pending.
  Add a machine preset contribution form, evidence records, and a community
  validation process so catalog growth does not require maintainer ownership
  of every machine.
- GRBL jobs stop on controller restarts and alarm status reports, preserve
  replies received before a transport failure, and clean up failed paused
  sessions. Stall detection now respects acknowledgement progress and G4
  delays, including air-assist startup time. Confirmed stalls reset and
  disconnect the controller instead of leaving a desynchronized session Ready.
- GRBL streaming waits for acknowledgement of M7, M8 and M9 before sending
  following motion. Rejected commands identify the G-code line and retain
  the first failure, with configuration guidance for unsupported air assist.
- Connection diagnostics retain the successful controller handshake and
  transport after disconnect. A missing firmware banner no longer implies
  that a controller never replied, and network errors avoid serial baud and
  USB-driver advice. Later connection attempts retain their own diagnostics.

## 0.2.19

- LBRN project imports preserve shared curved paths and closed outlines. The
  selected object reference point now stays consistent during the editing
  session, including after another import.
- Framing, previews, and output preserve transformed groups, clones, masked
  images, and workspace placement. DXF imports respect declared units and
  report unsupported or invalid content more clearly.
- Project switching, undo, raster planning, job pause/resume/stop, and update
  handling include additional safeguards against stale state, lost edits,
  incomplete plans, and invalid placement.
- Object and layer names remain responsive while typing, and Measure
  coordinates agree with the bottom-left coordinates shown in Properties.
- The CLI gains shared desktop editing and workflow commands for project and
  vector operations, nesting, quality tests, variable text, art libraries,
  material settings, macros, machine profiles, previews, and job controls.
  Command discovery and JSON schemas support automation and AI agents.
- CLI fixes cover saved machine profiles during offline G-code export,
  negative coordinates, redirected output, paths, connection conflicts,
  confirmations, feedback, and camera rendering.
- macOS serial initialization handles inherited nonstandard baud settings
  that could cause an `Invalid argument` failure. Connection errors preserve
  the original port or transport failure instead of misreporting an
  unsupported controller protocol.
- The website documentation has been audited and refreshed for Beam Bench
  0.2, including CLI guides, screenshots, and translations.

## 0.2.18

- Machine profiles now remember the last successful serial or network
  connection, including the selected controller, and restore those choices
  after restarting or switching profiles without connecting automatically.
- Pasted network endpoints such as `10.0.1.155:8080` now populate the host and
  port correctly, including bracketed IPv6 addresses. Discovery-created
  profiles also retain the endpoint that found the machine.
- Portable machine-profile exports continue to omit local connection addresses
  and ports.

## 0.2.17

- Machine profiles with Z movement enabled now show finite `Z-` and `Z+`
  controls in the Move panel. Z jogging uses the same distance selected for XY
  movement and the profile's dedicated Z feed rate.
- Manual Z controls stay hidden for profiles without Z support and while rotary
  mode is enabled. Ruida lift-table jogging continues to use the same guarded,
  serialized motion path.

## 0.2.16

- The original xTool M1 5W and 10W can now connect through its native HTTP
  controller over Wi-Fi or the USB network interface. This Experimental adapter
  is for the original M1, not M1 Ultra.
- Vector, raster, and quality-test jobs use the M1's native ZIP upload format,
  baseplate material-thickness focusing, physical-button start, status polling,
  pause, resume, cancel, and emergency stop.
- M1 connection and job handling fail closed on inconclusive identity, unknown
  status, unsafe focus values, and ambiguous uploads. The adapter recognizes
  observed status aliases and firmware response variations without binding
  support to one firmware patch version.
- The desktop app and CLI include an xTool M1 network choice, a 385 x 300 mm
  machine preset, platform-specific USB network defaults, compatibility notes,
  and a hardware test record for community validation.

## 0.2.15

- Linux AppImages no longer bundle the older Wayland, GLib, and GStreamer
  runtime libraries that can conflict with newer Mesa drivers and abort the
  embedded WebKit interface with `EGL_BAD_PARAMETER` on Kubuntu and other
  current distributions.
- The Linux release workflow now rebuilds and signs the corrected AppImage,
  then audits its contents so a release fails if any incompatible host-level
  runtime library is reintroduced.

## 0.2.14

- Serial controller detection now preserves every probe attempt, begins with a
  non-resetting status query, and sweeps the common GRBL-family, Marlin, and
  Smoothieware baud rates. FluidNC, grblHAL, and Auto-detect are no longer
  subjected to an arbitrary DTR reset.
- Connectivity reports now distinguish a port that could not be opened from a
  port that opened but stayed silent or returned an unrecognized protocol,
  retain a larger bounded event/TX/RX history, and require the
  machine/controller model plus a short description.
- Automatically generated machine profile names no longer retain stale serial
  port suffixes after the device moves to a different port.
- Linux now saves early GTK, WebKit, EGL, and Rust startup output to a native
  diagnostics log. If the embedded interface cannot load, the native error
  dialog shows the log location and can open its folder without relying on the
  failed webview.

## 0.2.13

- Ruida (Experimental) no longer rejects every controller except one
  hard-coded RDC6442S card ID. A controller that answers the Ruida identity
  and machine-status queries can use the shared Ethernet job, framing,
  completion, cleanup, home, and finite-jog paths. RDC6445G version replies are
  identified by name, while other responding variants remain clearly marked
  as unverified.
- Experimental Ruida targets retain the controller's card ID and continue to
  require acknowledged uploads, verified controller-file cleanup, observed
  start and completion transitions, and confirmed stop behavior.

## 0.2.12

- Ruida connections now identify known controller targets through an explicit
  compatibility registry. Unrecognized variants are limited to a bounded,
  read-only fingerprint that records card, firmware, status, and network
  evidence in bug reports while refusing file upload and motion commands.
- Unknown Ruida variants now show localized connection guidance and retain the
  fingerprint in diagnostic reports so support can identify the exact target
  without asking the controller to upload a file or move the machine.

## 0.2.11

- Quality-test framing and execution now use the same physical placement for
  Absolute Coordinates, Current Position, and User Origin, including machines
  with a bottom-left workspace origin. Current Position is refreshed from the
  connected controller, and missing live or user origins now stop safely with
  clear guidance instead of falling back to an unintended location.
- Canvas rendering now keeps a stable backing surface at fractional Windows
  display scales and presents interaction overlays atomically. This prevents
  canvas clears, resizes, and redraws from briefly restoring stale artwork or
  flashing an incomplete frame.
- Release builds now run the critical planner, controller, service, and
  frontend regression suites on every platform before packaging.

## 0.2.10

- Workspace-bound and raster-overrun messages now match the selected start
  mode. Current Position tells the user to move the laser, User Origin tells
  them to move or reset the saved origin, and Absolute Coordinates continues
  to identify artwork placement. Preflight bounds, overscan, and segment-count
  messages are now localized in every supported language.
- Bug reports now retain structured GRBL alarm fields, including the alarm
  number and description, and include a larger recent serial-traffic snapshot
  so controller failures can be diagnosed from the report itself.

## 0.2.9

- Current Position and User Origin framing no longer rejects safe homed jobs
  because of a synthetic travel point outside the workspace. Frames and jobs
  now use the same object bounds for placement, including raster margins, and
  work-coordinate offsets are applied before checking physical machine edges.
  Homed GRBL output also converts Absolute Coordinates from physical bed
  coordinates into the controller's active work-coordinate frame. Preview,
  exported G-code, canvas laser positioning, framing, and burning now share the
  same workspace and job-origin conversion.
- Adjust Image now warns when legacy image and layer inversion settings cancel
  each other. Selecting either inversion control turns the other one off.
- Large error-diffusion rasters now use a rolling memory window, and raster
  preview detail sent to the canvas is bounded. Images that would create more
  than one million individual burn runs now stop with localized guidance to
  reduce DPI, physical size, or fragmentation instead of exhausting memory
  and closing the application.

## 0.2.8

- GRBL emergency-stop recovery now retries transient USB serial reconnections
  on every desktop platform and follows an unambiguous port rename by USB
  VID/PID before resending and confirming the stop. Unconfirmed stops still
  disconnect the session and require the machine's physical stop.
- Failed serial opens now preserve the previous TX/RX evidence, and connection
  diagnostics record each emergency-stop recovery attempt and its result.

## 0.2.7

- Raster images now keep their rotation, mirroring, shear, scale, and position
  through planning and laser output, so Preview matches the Design canvas.
- Adjust Image now shows object transforms and offers a bounded 1:1 sample at
  the job's planned resolution without processing the full job-sized bitmap.
- Go To coordinates now remain editable while controller position polling
  continues. Finite jog controls also re-enable sooner after two fresh Idle
  reports without issuing overlapping jog commands.
- New raster imports lock their aspect ratio by default. Saved filenames,
  project metadata, toolbar labels, and window titles now stay in sync.

## 0.2.6

- GRBL homing now remains connected while controllers are legitimately silent,
  and absolute coordinates become trusted only after a fresh post-home Idle
  report confirms completion.
- Current Position and Set Origin now capture a fresh controller position after
  jogging, while intermittent GRBL `MPos`, `WPos`, and `WCO` reports are merged
  without replacing omitted coordinates with zero.

## 0.2.5

- Framing now preserves structured workspace-bound errors, selects the affected
  object when possible, and offers the same Absolute Coordinates recovery used
  by Preview.
- Finite jog controls now serialize rapid clicks and automatically recheck the
  controller until it reports idle, preventing overlapping jog commands caused
  by stale status.
- Current Position and User Origin now work safely on unhomed GRBL machines
  without treating arbitrary work coordinates as physical bed coordinates.
  Relative jobs validate their size, require a completed frame, and frames
  return to the placement anchor before Start.
- User Origin now shows whether it is set, exposes a Set Here action, and
  blocks framing and job planning with clear guidance when it is missing.
- Raster acceleration findings are now quality advisories with actions to
  apply recommended overscan, reduce speed, recheck automatically, or continue
  deliberately. Geometry omissions and positioning failures remain blocking.
- Bottom-left workspaces now execute horizontal raster rows from the physical
  bottom upward without rotating or mirroring the artwork.
- File drag-and-drop overlays now clear reliably after an import or when the
  pointer leaves the nested canvas surface.
- DXF imports now preserve spline geometry, polyline bulge arcs, wrapped arcs,
  and legacy polylines with adaptive curve accuracy. Partial or empty imports
  now report unsupported entities accurately with localized guidance instead
  of silently losing geometry.
- Completed translations across all supported languages for the new preflight,
  origin, and machine-preset controls, plus expanded French documentation for
  Move, Laser Control, positioning, and overscan recovery.
- Bug reports now include privacy-safe placement, bounds, machine travel, live
  position, failed-action, and structured-error context. Stale completed-job
  consoles are omitted, scrubbed coordinates remain internally consistent,
  and filenames and artwork contents remain excluded.

## 0.2.4

- Added a direct Layer control for the current selection and a Move Selection
  action on layer tabs. Moving one selected object now leaves every unselected
  object on its existing layer, while layer settings remain shared by the
  objects that belong to that layer.
- Added automatic controller health rechecks before declaring an idle
  connection lost. GRBL emergency stops can reopen a failed transport once to
  resend and confirm the reset, and an unconfirmed stop now disconnects stale
  state and gives explicit physical-stop guidance.
- Bounds recovery can switch an affected project to Absolute Coordinates and
  automatically recheck the preview instead of leaving the user at a dead end.
- Added an ACMER S2 machine preset and made Generic GRBL replace its placeholder
  workspace with controller-reported `$130/$131` travel on connection.
- Framing now checks full planned motion against the active machine profile, so
  a larger or unbound project canvas cannot send an out-of-range frame to a
  smaller connected laser. Completed frames and controller failures are also
  reported clearly in the UI.

## 0.2.3

- Prevented brief black canvas flashes while moving objects, including during
  selection animation and isolated-object editing on Windows.
- Replaced the startup promotion's H.264 playback with bundled animated WebP
  previews and static fallbacks so Linux WebKitGTK/GStreamer failures cannot
  block startup. The promotion continues to appear on every launch.

## 0.2.2

- SVG imports now preserve embedded PNG, JPEG, GIF, and WebP artwork alongside
  vector paths, including its position, scale, rotation, transparency, and
  automatic routing to an Image layer.
- Camera capture now reuses warm sessions, retries transient failures, preserves
  the last good overlay on errors, and provides a guided, validated alignment
  workflow with clearer capture controls and progress feedback.
- The startup promotion now presents Craftgineer's professional design tools
  with working video previews and PrintCutCarve's machine-tested design library
  with its current Platinum Club offer.
- Completed translations for the new camera workflow and startup promotion in
  every supported language.

## 0.2.1

- Added a searchable Shortcuts tab to Settings with current and default
  bindings, conflict detection, per-command reset, and Reset All. Beam Bench
  now exposes 150 customizable commands, including commands without a default
  shortcut.
- Added shortcut-ready commands for selecting similar objects, toggling the
  grid and snapping, refreshing Preview, and focusing Layers, Properties, or
  Outliner. Updated several default bindings to avoid reserved combinations.
- Improved overlapping-object selection, group isolation, selection
  breadcrumbs, panel hosting, menus, and workspace layout behavior.

- Intentional shutdowns, including choosing Don't Save, now remove the current
  project's autosave so the next launch does not incorrectly offer crash
  recovery. Recovery files remain available after an actual crash.
- On Windows, Lihuiyu USB setup now detects incompatible CH341 drivers before
  connecting, explains the WinUSB requirement and vendor-software tradeoff, and
  records USB-specific driver, VID/PID, transport, and failure diagnostics in
  feedback reports.
- LBRN project imports now convert bottom-left coordinates and root transforms
  correctly, so artwork is no longer mirrored or moved to the top-left.
- LBRN project imports now preserve inherited layer assignments, including tool
  layers such as T2, instead of collapsing the project onto one listed layer.
- SVG imports now discard non-drawable paint artifacts and legacy empty vector
  containers before planning, preventing repeated "Failed to normalize object"
  preflight errors. Repeated multi-pass planner warnings are also deduplicated.

## 0.2.0

- Refreshed the complete Design and Run experience around customizable panel
  docks, consistent inspector styling, clearer modes, and contextual controls
  that stay close to the selected object or active tool.
- Added the Outliner for navigating project structure, renaming objects and
  groups, reordering layers, and moving artwork between layers.
- Expanded professional text editing with point and box text, on-canvas editing,
  font browsing, right-to-left layout, welding, text on a path, and Bend, Arch,
  Rise, Wave, Flag, Angle, and Circle shapes with direction and placement
  controls.
- Expanded node editing, trimming, path cleanup, tabs, live offsets, and adaptive
  four- and sixteen-point warp previews. Contextual tool controls now open in
  Properties instead of separate popovers.
- Rebuilt Preview, Trace Image, and Adjust Image workflows with consistent
  controls, corrected playback and travel visualization, protected canvas wheel
  input, and clearer image-processing behavior.
- Added a practical Measure workflow for distance, angle, bounds, spacing, and
  persistent measurements, with results and controls in Properties.
- Updated Design rendering so line operations appear as wireframes while fill,
  offset-fill, and image operations display as filled artwork using layer color
  and preview opacity.

- Double-clicking editable text now opens the inline editor regardless of the
  active canvas tool.
- The main window remembers its position, size, and maximized state, and its
  title now shows the current project filename with an unsaved-work marker.
- Low-power laser framing now has a visible one-shot control in the Laser
  panel. The existing confirmation and 1% power safety behavior remain in
  place.
- The Select tool hint now explains Shift-click multiple selection in every
  supported language.
- Post-job compatibility requests now target Beta and Experimental
  non-GRBL-family controllers. The old blocking prompt is replaced by a
  one-time notification, while GRBL, FluidNC, and grblHAL jobs are no longer
  prompted.
- Design and Run now remember separate customizable panel arrangements. Tabs
  can move between the left and right columns, and draggable top and bottom
  seams let either column grow to as many as three stacked panel docks. Design
  starts with Layers, Properties, and Outliner together on the right.
- Locked artwork is treated consistently as edit protection and remains part
  of both full-project and selected-only laser jobs. Use object visibility or
  layer Output when artwork should not run.
- Removed the retired New Window command and the obsolete option for including
  non-output tool layers in job bounds. Existing settings files remain
  compatible and safely ignore the retired preference.
- Fixed layer-tab forward reordering, no-op layer renames, legacy mixed-layer
  name collisions, modifier panels opened from inline text editing, and
  dependent path text after extracting an entire guide path.
- Delete Duplicates now preserves emptied layers, and single-entry layers keep
  their per-entry Output and Reset controls.
- Completed translations for the refreshed Text, Measure, Outliner, Print,
  Warp, Layers, and Properties interfaces in every supported language.
- Tabs across panel docks, the Library drawer, device settings, and application
  settings now share the raised/recessed visual language introduced by the
  layer tabs, with consistent active, inactive, hover, and keyboard-focus states.
- Speed and passes now use the same direct slider controls as power, with up to
  50 passes.

## 0.1.12

- Expanded compatible-controller handling so positively identified machines
  can use the appropriate shared controller path, while preserving the
  existing safety and capability checks.
- SVG export now preserves embedded raster images instead of silently omitting
  them.
- Added an optional, consent-based prompt after successful jobs so users can
  share basic controller compatibility results without project artwork. The
  complete flow is localized in every supported language.

- Reworked GRBL raster output so laser power changes travel inline with motion,
  the laser mode is selected once per raster segment, and scanlines no longer
  stop the controller with repeated `M4`/`M5` commands. Dense grayscale
  benchmarks now use roughly half as many G-code lines, and the active-job tick
  loop refills GRBL's serial buffer quickly enough for normal 115200-baud use.
- Raster preflight now requires GRBL laser mode (`$32=1`). Planning uses the
  connected machine's XY speed and acceleration limits for more realistic
  duration estimates, warns about speeds above the machine limit and inadequate
  overscan, and accounts for profiles that use engraving-speed overscan moves.
- Live remaining time now counts down from the planned motion duration instead
  of treating every G-code line as equal, and paused time is excluded. Preview
  totals and playback positions use `h:mm:ss` for jobs longer than one hour.
- Corrected additional raster edge cases involving right-to-left dot-width
  correction, blank-row bidirectional alternation, binary flood fill, vertical
  and rotated raster endpoints, preview travel geometry, and empty corrected
  scanlines.

## 0.1.11

- Added optional, consent-based compatibility feedback after a completed job.
  Nothing is sent when the prompt appears. Successful-job reports are reduced
  to non-identifying build, system, controller, machine-setting, and job-total
  data, while problem reports open the normal previewable bug reporter. The
  prompt and report flow are localized in every supported language.
- Added corrected overhead-camera alignment. Four-point calibration now fixes
  perspective, while the recommended nine-point workflow also compensates for
  wide-angle lens distortion. Corrected overlays remain adjustable, saved
  profiles from earlier versions remain compatible, and a new camera
  calibration guide explains the full setup.

- Added Experimental rotary attachment support for GRBL-family G-code
  controllers. Machine profiles can configure roller or chuck geometry, X, Y,
  or dedicated Z-axis mapping, travel per rotation, direction reversal, and the
  workpiece diameter. Beam Bench keeps artwork and previews in surface
  millimetres, maps motion and feed rates only when G-code is emitted, and uses
  the workpiece circumference as the rotary workspace dimension. Rotary jobs
  require Start From Current Position; homing and absolute moves are blocked
  while active, and a Z-mapped rotary cannot be combined with job Z offsets.
  Existing non-rotary G-code remains unchanged. LaserPecker accessory modes,
  DSP controllers, and galvo cylinder marking are not included in this generic
  workflow.
- Workspace-bounds errors now identify and select the offending object, name
  the affected edge, and report the largest overrun in the user's selected
  units. Rotary framing is also blocked on unsupported controllers, and unsafe
  compensated feed rates are rejected before motion or export.
- PDF and PDF-compatible AI imports now preserve curved paths and nested
  transforms more accurately. Dragging files into Beam Bench on Windows no
  longer risks reading binary artwork as text and producing an unreadable
  import.
- Serial connection failures now provide clearer recovery guidance, including
  localized Windows port-access errors. Bug reports record the port that was
  actually attempted instead of substituting a different detected port.
- Updated Tauri and other runtime dependencies to include available security
  fixes. The remaining upstream Linux GTK advisory does not affect APIs called
  directly by Beam Bench and has no compatible update in Tauri's GTK3 stack.
- Added public contribution, support, security-reporting, and automated CI
  workflows for the open-source repository.

## 0.1.10

- Added finite manual lift-table jogging for the Experimental Ruida RDC6442S
  adapter. Ruida machine profiles can select the controller's Z or U channel,
  since cabinet machines use both conventions, and the Move panel exposes
  output-disabled positive and negative table steps at the configured feed.
  The choice defaults to disabled instead of guessing a machine's wiring.
  Exact Z/U command bytes, bounded runtime behavior, and simulated table
  positions are covered by the Ruida protocol and virtual-controller tests.
- Added direct import for LBRN project files (modern `.lbrn2` and legacy `.lbrn`).
  Beam Bench recreates their color layers and their cut/image
  settings, preserves paths, rectangles, ellipses, editable text, groups,
  embedded bitmaps, project notes, material height, placement, rotation, scale,
  and shear, and supports older projects that reuse shared path or bitmap data.
  LBRN projects work through the normal file picker, batch importer,
  drag-and-drop flow, Local API, and CLI import paths.
- Added a dedicated Experimental LaserPecker controller choice over serial and
  network connections. Built-in official-profile presets cover LX1, LX1 Max,
  LX2, LP2 Plus, LP4 / LP4 Safeguard, and LP5, including 460800-baud serial
  operation, LX2 TCP port 8888, top-left workspaces, per-model S-value scales, `START_PRINT`,
  regular-mode commands, and separate LP4/LP5 450 nm and 1064 nm selections.
  The LaserPecker path avoids DTR resets and controller-settings queries, enters
  Ready only after a fresh idle/output-off GRBL status response, and is covered
  by official-profile fixtures plus a loopback network replay. The LP1 family,
  LP2 / LP2 Safeguard, and LP3 are not claimed because LaserPecker does not
  publish a compatible desktop GRBL control path for them.

## 0.1.9

- Added explicit serial and network controller connections to the Local API and
  CLI. Headless clients can select or auto-detect GRBL-family, Marlin,
  Snapmaker 2.0, Smoothieware, and Ruida adapters, receive the same
  backend-owned controller-choice challenge as the desktop, and continue that
  attempt without silently falling back to GRBL. Transport-specific CLI choices
  prevent selecting a serial-only adapter for a Network connection.
- Added a public controller compatibility guide covering the Supported GRBL
  baseline; the Experimental FluidNC, grblHAL, Generic GRBL-compatible,
  Marlin, Snapmaker 2.0, Smoothieware, Ruida, and Lihuiyu choices; connection
  steps; exact first-row limitations; and the normal in-app bug-report path.
  Trocen, TopWisdom, and galvo controllers are explicitly listed as deferred.
- Hardened Experimental K40/Lihuiyu and Ruida transfers so Stop, cancel, and
  status remain responsive while a job is being prepared. K40 transfers now
  advance packet by packet, while Ruida aborts close the upload stream, remove
  the partial controller file, and verify cleanup before returning to Ready.
  Any shutdown or cleanup that cannot be confirmed now requires recovery
  instead of claiming the laser is safely idle.
- Corrected controller safety checks and output generation: K40 raster travel
  keeps laser power off across blank space, K40 packet termination is
  deterministic, and Ruida jobs fail closed when any motion—including rotated
  raster overscan—would leave the configured bed. Marlin and Snapmaker no
  longer report an unsupported preflight as a passing safety check.
- Improved Experimental Marlin, Snapmaker, and Smoothieware throughput by
  streaming commands as acknowledgements arrive. Machine controls are now
  shown from reported controller capabilities, and staged uploads use a
  distinct Preparing/Uploading state so Stop remains available without
  offering actions such as Pause that cannot work yet.
- Quality-test dialogs now require a connected, Ready, idle machine and active
  profile before enabling Frame or Start, while Preview and G-code export stay
  available offline. Machine-state text follows the selected appearance,
  connection failures preserve stop/recovery warnings, and large buffered TCP
  replies no longer tear down an otherwise healthy FluidNC or grblHAL session.
- Added the stock K40/Lihuiyu controller path with an exact M2/M3 Nano
  M2-compatible protocol foundation for CH341 USB `1a86:5512`. Manufacturer
  packet framing, CRC-8, controller status, compact motion distances, and M2
  vector/raster speed codes are frozen in pinned offline corpora. The native
  compiler now covers vector, perforation, raster, and zero-output frame work,
  preserves arbitrary line geometry on the one-mil motion grid, bounds motion
  expansion, packetizes complete jobs, and converts grayscale input to explicit
  binary spans. A transport-neutral CH341 runtime now requires positive
  read-only status identity before mutation, retries only explicit checksum
  rejection, preserves uncertainty after ambiguous I/O, and exercises job
  transfer, terminal completion, pause/resume, cancel, output-off, home, unlock,
  and finite XY jog against a virtual M2 controller. A native-platform USB
  backend now enumerates exact CH341 devices by physical port, validates bulk
  endpoints `0x02`/`0x82`, claims the interface, and performs the pinned EPP
  1.9 initialization through IOKit on macOS, usbfs on Linux, or WinUSB on
  Windows without bundling a proprietary driver or libusb. This first row leaves
  optical power on the machine's physical panel and does not send M3-only PWM
  or hardware-parameter commands. The controller is now registered through the
  shared service as an explicit Experimental USB choice with its exact identity,
  capabilities, and diagnostics. The same product dispatch used by native USB
  routes home, unlock, finite XY jog, zero-output frame, job start, pause/resume,
  cancel, and emergency output-off through virtual integration tests without an
  additional experimental confirmation prompt. Desktop connection screens now
  discover and select matching USB devices, API clients can list and connect to
  them through dedicated routes, and the CLI provides equivalent discovery and
  connection commands. Blocking USB job and frame work runs off the UI and API
  async executors.
- Added an explicit **Ruida (Experimental)** Network controller choice for the
  exact RDC6442S Ethernet/UDP target. After a read-only card-identity match, the
  product now compiles and uploads native vector/raster jobs, confirms native
  running and terminal states, cleans up its uniquely scoped controller file,
  and routes zero-output framing, XY home, finite output-disabled XY step jog,
  pause, resume, cancel, and verified emergency-stop behavior through the live
  service. Unsupported absolute positioning, Start From Current Position
  placement, continuous jog, work-origin, manual-fire, override, Z/U-axis,
  rotary, USB, and controller-parameter actions remain unavailable. UDP
  virtual-controller tests exercise the same public
  paths; hardware evidence is still pending, so the adapter remains
  Experimental / Emulated.
- Added Ruida XY homing and bounded-speed step jogging for the exact RDC6442S target. The observed native commands use the controller's explicit no-output rapid option, accept only finite non-zero distances and speeds representable on the wire, distinguish manual motion from laser-job execution, and require recovery after ambiguous or partially delivered multi-axis movement. Exact command bytes, output-inactive behavior, home/jog state transitions, and partial X/Y delivery run against the virtual controller. Work-origin mutation remains deferred because its controller contract is not yet sufficiently identified.
- Added the Ruida execution lifecycle for the exact RDC6442S Ethernet target. Observed native commands now select, start, pause, resume, and stop a verified uploaded file, while bounded machine-status polling distinguishes unowned activity, queued work, running, paused, requested stop, natural part-end, and confirmed completion. The runtime never equates a command acknowledgement with motion or completion, never retries an ambiguously delivered control command, and enters explicit recovery on unknown status bits, status loss, unexpected activity, unexpected idle, or confirmation timeout. The complete lifecycle and stop-versus-completion races run against the virtual controller.
- Completed the Ruida upload and scoped-storage layer for the exact RDC6442S Ethernet target. The bounded UDP client verifies card identity, packet checksums, ACK/NAK behavior, 1470-byte chunking, upload progress, randomized Beam Bench controller filenames, controller file listing, receipt inspection, and uniquely scoped deletion. A deterministic one-millimetre sentinel encodes zero power on both laser channels; multi-packet, explicit-NAK retry, duplicate-name, storage-reset, invalid-job, and ambiguous-timeout recovery cases run against the virtual controller. ACK timeouts are never blindly resent because the observed protocol has no sequence number, and any ambiguous partial upload requires an external controller reset before more I/O.
- Completed the Ruida native-job compiler for vector, perforated vector, frame, and binary or grayscale raster geometry. Native output preserves scan direction, horizontal or vertical work modes, arbitrary-angle coordinate rotation, overscan motion, grayscale power transitions, threshold ramps, perforation phase across vertices, layer order, and motion-inclusive bounds; independent golden files from the pinned reference implementation cover both vector and raster `.rd` streams. Unresolved offset-fill sentinels still fail closed because valid planner output resolves them to vector rings before compilation.
- Began the Experimental Ruida backend with a dedicated transport-neutral packet/value codec, deterministic RDC6442S Ethernet/UDP fixtures, read-only card identity and machine-status commands, checksum rejection, and a virtual controller. The implementation route and third-party license notice are recorded; the later bullets describe the mutation and execution layers built on this foundation.
- Added Experimental FluidNC and grblHAL network connections over bounded TCP/Telnet streams. Both connection surfaces accept a host and TCP port, default to port 23, and offer Auto-detect or an explicit named controller. Bannerless connections require a fresh read-only GRBL status response before exact `$I`/`$I+` identity probing; runtime state and diagnostics preserve the actual TCP endpoint, and loopback tests exercise both families through Ready state.
- Added Smoothieware as an Experimental serial controller choice. Exact `M115` identity plus the effective enabled laser configuration activate a dedicated runtime; Auto-detect tries it after GRBL and Marlin. Vector, raster, perforation, framing, and quality-test jobs use Smoothieware's native motion-block `S` semantics, the controller-reported maximum power scale, explicit speed-proportional or constant-power selection, and `S0` on every non-burning feed move. Jobs stream one command per acknowledgement and complete on terminal `M400`; cancellation sends `M112` and requires reconnect.
- Added Snapmaker 2.0 as an Experimental serial controller choice. Exact `SM2-*`/`SnapmakerMarlin` identities activate a dedicated runtime that emits the vendor-documented constant `M3` or dynamic `M4` commands with PWM `S0-255`, preserves custom G-code, runs jobs, frames, and quality tests through acknowledged progress, and completes on terminal `M400`. Cancellation sends best-effort `M112` and requires reconnect because Snapmaker reports its emergency parser disabled. Artisan is not claimed by this adapter.
- Added standard Marlin as an Experimental serial controller choice. Exact `M115` identities now activate a dedicated runtime, generate Marlin jobs and frames from the active profile power range, report acknowledged progress through the normal job ticker, and require reconnect after `M112` cancellation or emergency shutdown. Auto-detect tries Marlin after GRBL identity cannot be established.
- Added 921600-baud profile and connection options for VMS LX2b controllers, plus a bounded automatic retry from the standard 115200-baud GRBL connection path when the controller is silent.
- Added a live standard-Marlin serial-session core with exact `M115` activation, one-command-per-ack execution, a terminal `M400` completion acknowledgement, and `M112` cancellation that requires reconnect instead of claiming a confirmed physical stop. Live activation requires Marlin's reported emergency parser capability, and recognized Snapmaker firmware remains reserved for its dedicated adapter.
- Corrected generated Marlin jobs so the completion `M400` is the actual final command after any configured finish-position travel.
- Snapmaker 2.0 firmware signatures are recognized as a distinct Marlin-derived controller identity instead of being routed through generic Marlin assumptions; the dedicated adapter now consumes that exact identity.
- Added complete offline Marlin job generation from Beam Bench execution plans, including vector, raster, framing, air assist, Z offsets, custom Start/End G-code, finish positioning, configured Marlin power scales, and standard or inline laser modes backed by golden job fixtures.
- Added an offline Marlin laser-command contract with standard, continuous-inline, and dynamic-inline modes; PWM, percent, RPM, servo, and custom power scales; explicit laser-off commands; and an `M400` completion barrier backed by a versioned command corpus.
- Added offline Marlin `M115` identity and capability parsing with exact firmware matching, conflict detection, bounded input, and replay transcripts.
- Added a transport-neutral, one-command-per-ack G-code protocol foundation for the upcoming Marlin and Smoothieware adapters, with fail-closed timeout, error, and resend handling backed by offline response transcripts.
- Exact controller matches and explicit controller selections now connect without duplicate Experimental confirmations or technical probe notices. Exact FluidNC and grblHAL adapters also expose the normal shared GRBL-family actions, including homing when enabled by the machine profile.
- Beam Bench can now connect to exactly identified FluidNC and grblHAL serial controllers through clearly labeled Experimental options while preserving their controller identity in diagnostics and runtime state.
- Machine profiles now provide clearly labeled, multiline **Start G-code** and **End G-code** editors for commands that must run automatically around every generated job.
- The G-code console now shows raw controller replies live, avoids duplicate sent commands, and clears its retained history when **Clear** is used. Its busy-job message no longer incorrectly suggests that pausing permits manual commands.
- Toolbar macros now carry always-visible numbered badges, making multiple saved macros distinguishable without relying on hover or color alone.
- Machine profile controls now keep a safe click area beside macOS overlay scrollbars, and Dot Width Correction uses a full-row checkbox target in both profile editors.
- Individual machine profiles can now be exported and imported as portable `.bbprofile` files. Imported profiles receive a new identity, remain inactive for review, and exclude computer-specific camera calibration data.
- Art Libraries can now insert PDF, EPS, and both PDF-compatible and PostScript AI artwork from shared `.bbart` files, matching the formats accepted by the multi-file importer.
- PDF and PDF-compatible AI imports now preserve standard RGB, grayscale, and CMYK paint colors, reuse existing matching color layers, and create safe Line layers for new colors. Beam Bench PDF exports now include their source layer colors as well.
- Platform release workflows now produce versioned, architecture-checked standalone CLI archives with SHA-256 checksums. macOS and Windows CLI artifacts follow their existing production signing requirements.
- Platform release workflows now validate and build the exact requested tag and
  serialize same-tag platform runs, preventing concurrent upload races from
  creating duplicate draft releases.

## 0.1.8

- Beam Bench now offers System, Light, and Dark app appearances in Settings. The app chrome and native window follow this preference while the drawing workspace background remains independently configurable.

## 0.1.7

- Camera capture and overlay setup are more reliable across macOS, Windows, and Linux. Release builds list real cameras only, duplicate device names resolve consistently, permissions and busy-device failures are clearer, and the signed macOS app now carries the required camera entitlement.
- Camera mappings and alignments now require at least three non-collinear point pairs, reject invalid frames and transforms, stay in preview until explicitly saved, and are invalidated when the camera or capture resolution changes. Manual overlay adjustment also returns to the correct saved mapping when cancelled.
- Creating a machine profile and immediately making it active no longer fails with "Profile not found". Unsaved profiles are saved before activation and cannot be deleted before they exist.
- Exact raster burn geometry, including overscan, is no longer clipped to simplified fill outlines in the preview.
- Serial-port access failures now give platform-specific guidance instead of Windows-only COM-port wording on macOS or Linux.
- Trace Image point markers remain visible on light images, and Space-drag panning works even after a numeric field has focus.
- Adjust Image has an **Auto** action that suggests conservative brightness, contrast, gamma, and sharpen settings from the selected image.

## 0.1.6

- Open lines can now be offset. The offset dialog labels open-line choices as Side A, Side B, and Both sides, defaults open lines to Both sides, and shows a live canvas preview before applying the offset. Thanks to the user who reported this.
- Selected horizontal and vertical lines are much easier to grab and move. Resize and rotate handles no longer steal the drag target from the line's move handle.
- After a crash, the next successful launch now opens the feedback dialog with captured, scrubbed crash diagnostics ready for review and submission.
- The Linux app has additional startup hardening for Wayland/WebView graphics failures.
- Scan-angle bounds checks now report the actual lower-bound problem instead of describing negative coordinates as exceeding the far edge of the bed.

## 0.1.5

- Raster engraving now sweeps each scanline continuously instead of reversing between separated engraved areas on the same row. This prevents the forward-and-back motion that could distort images and add unnecessary mechanical movement. Thanks to Chris Munguia for reporting this.

## 0.1.4

- Quitting from the Beam Bench menu now works reliably on macOS while still prompting before discarding unsaved work. Thanks to the users who reported this.
- Fatal serial and controller failures now cleanly end the job and disconnect stale sessions instead of leaving Beam Bench stuck in a running state. The last failure details and command traffic are retained in diagnostic reports to make controller-specific problems actionable.
- Machine Zero now clearly requires homing during the current connection before it can be used, preventing an unsafe machine-coordinate move with an untrusted origin.
- Text can now fall back character by character to installed system fonts, so mixed-language text including Chinese renders into the same vector geometry used by the canvas, preview, export, and laser output. Missing characters are identified when no installed font supports them.

## 0.1.3

- Jobs that reach Idle while Beam Bench is still waiting for missing serial acknowledgements now fail with a clear error instead of hanging indefinitely. The job progress panel shows the failure reason so the controller/connection problem is visible.
- Serial writes now send complete command payloads before reporting success, preventing partial writes from silently corrupting streamed commands.
- Rapid Trace Image preview updates no longer fail because overlapping performance timing marks reuse the same name. Performance instrumentation is now best-effort and cannot break the traced operation.
- Moving or resizing floating dialogs no longer crashes if the pointer is released while React is still applying the frame update. Thanks to the user who reported this.
- Right-side docked panels show visible scrollbars again when their content is taller than the panel.
- The Linux app now runs on older distributions again, including Debian 12 and Ubuntu 22.04. Recent builds were produced on a very new system and refused to start unless the computer had a 2024-era system library. Thanks to the user who reported this.
- Start From Current Position and User Origin now run the job exactly where the laser head is parked. The job anchor never accounted for where the design sits on the canvas, so jobs ran off to an unexpected spot on the bed instead of starting at the head. Framing and the material, focus, and interval tests are anchored the same corrected way, and vertical or angled photo engravings now shift correctly too. Thanks to the user who reported this.
- On Mac, updating from the installer disk image, a quarantined download, or a different disk used to fail with a cryptic "Cross-device link" error. The app now explains the situation before downloading and tells you to move Beam Bench into the Applications folder. Thanks to the user who reported this.
- SVG files with parts in different colors now import as separate objects, one per color, so each part can get its own cut and engrave settings. Same-color artwork still imports as a single piece. Thanks to the user who reported this.
- Choosing the custom finish position in the laser panel no longer fails with an error message. Thanks to the user who reported this.

## 0.1.2

- The Mac app now declares that it needs macOS 10.15 or later. On older systems such as macOS 10.14, the app used to open a dark, unresponsive window; macOS now shows a clear message instead of letting it launch. Thanks to the user who reported this.
- If the interface ever fails to load, a native message now explains the likely cause and where to get help, instead of leaving a silent dark window, and Quit works in that state instead of requiring a force quit.
- Fixed the app failing to start on some Linux systems, especially with NVIDIA graphics or recent graphics drivers. Thanks to the user who reported this.
- Fixed jobs stalling after the first lines on some controllers: the app filled the controller's memory by one byte too many, which silently corrupted a command and froze the stream. Thanks to the user who reported this.
- Machine position, speed, and status now update live while a job is running instead of freezing at their pre-job values.
- Job completion now waits for a fresh report from the machine, so short jobs can no longer show Completed while the laser is still moving.

## 0.1.1

- Added production update notification support.
- Job progress now shows Completed only after the machine finishes all motion, not when the last command is sent.
- Framing now follows your machine profile settings, including power mode and maximum power scale.
- Console commands and macros are blocked while a job is running to protect the job stream.
- The remote control API is now off by default and limited to your own computer when enabled.
- Crash recovery files are saved where the recovery check can find them.
- Closing the app, starting a new project, or opening a project now asks before discarding unsaved changes.
- Holding tabs are cut correctly when they cross a corner of the shape.
- Image engraving preview now reflects your actual power settings instead of always showing full darkness.
- Layer flash highlighting on the canvas now works.
- Fixed imports: PDF files from common design apps, compact SVG number notation, SVG text sizes in points, closed DXF polylines, and photo rotation from phone cameras.
- Cut Shapes no longer leaves extra objects behind when a selected object is locked.
- Vertical engraving jobs are checked against the correct bed dimensions.
- Art Library sizes, framing messages, and several dialogs now follow your language and unit settings.
- Jobs are checked before starting so overscan and scanning offset can never push the laser head past the edge of the bed.
- Overscan lead-in distance stays correct when scanning offset is active, preventing edge banding on fast engravings.
- Perforation gaps now match the configured timing exactly, and the laser reliably turns off in every gap.
- Custom start and finish points, the close-paths tolerance, and machine speed limits now follow your inch or millimeter setting.
- Warning messages in several dialogs were invisible due to a missing style and now display properly.
- Typing in the position and size toolbar applies when you finish editing instead of jumping after every keystroke, and the scale fields work again.
- The progress bar now says it is finishing while the machine completes buffered moves, and cancelled jobs show a Cancelled state.
- A visible Stop button appears while the machine is jogging.
- Holding tabs, snapping guides, resizing past zero, and several other canvas interactions behave correctly.
- Keyboard focus stays inside dialogs, repeated error messages no longer stack up, and the console no longer forces you to the bottom while reading.
- Dropping files onto the window to import them now works. Thanks to the user who reported this.
- Controllers running rebranded firmware (boards that announce themselves with a custom name instead of GRBL) now connect correctly. Thanks to the user who reported this.
- Imported files always keep their original measurements. Designs larger than the workspace are no longer scaled down silently: they import at true size with a warning. Thanks to the user who reported this.
- Imported photos and images are sized using the resolution information saved in the file, so a scan or export made at a specific physical size arrives at that size.
- Machines that intentionally run in spindle mode with a constant power profile, such as needle cutters and servo-driven tools, can now start jobs without a laser mode warning blocking them.
- Choosing Don't Save when closing now closes the window the first time instead of needing a second click.
- Pasting an image from the system clipboard (such as a screenshot) now works. The Paste menu item stayed disabled unless something was copied inside the app first, which blocked the shortcut entirely. Thanks to the user who reported this.
- Pasting a copied image file now imports the actual image instead of the file's icon, and the right-click Paste on the canvas also reaches the system clipboard.
- Outline framing now follows the actual shape of your design instead of tracing the same rectangle as regular framing. Thanks to the user who reported this.
- After framing, the laser no longer makes a surprise trip to the corner of the bed.
- Shapes being drawn now stay the correct size while you zoom or pan mid-draw. Thanks to the user who reported this.
- Connecting to a controller that uses a different communication speed now works automatically: when the controller answers with unreadable data, the app retries the common alternative speeds and remembers the one that works. Failed connections now explain the likely cause instead of a generic timeout.

## 0.1.0

- Initial macOS direct-download release.
