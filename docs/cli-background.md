# Running Beam Bench in the background

Choose a host on the computer that owns the project and laser. A host has its own
in-memory project, selection and connection. Starting another one does not attach
to a document already open elsewhere. To work on that document, turn on the
existing desktop's Local API instead.

| Start in a terminal | What it provides | What it needs |
| --- | --- | --- |
| `beambench-cli host serve` | Project editing, file rendering, machine control, direct tools and calculations | The CLI executable for your operating system. No graphical login, browser, Node.js or desktop app needed. |
| `beambench-cli host serve --workspace` | The same commands as the desktop, with the main window hidden | A graphical login and the matching Beam Bench app. Keep the login active. |

Both use the owner's [Agent access](agent-permissions.md) choices, starting
at **Read Only** if none have been saved. Use `--permissions FILE` with an
owner export to run that session with different choices. Full Control can fire
the laser. **The operator is responsible for monitoring the laser at all times.**
Manual hold-to-fire stays with the operator.

Leave the host running. Save your work before stopping it with Ctrl+C. Stopping
the host ends its machine session. A client disconnect leaves the host running.
Use a single host per laser. If another desktop is already running, a hidden
workspace gets a separate window slot with its own copy of settings. It takes
agent permissions from the CLI's settings directory or your explicit file.
The launch arguments alone leave saved API preferences unchanged.
Use `host serve --instance 2` for a separate lightweight session on port
5901. The first use copies committed settings with the active machine and
recent files cleared. The slot shares the desktop's numbering and file lock.
Slot N defaults to port 5899 + N. Override it with `--port`, or use port 0
for a free port printed at startup.

With the owner's settings permission, `settings update` can change
`api_port` on a running lightweight host. Update the client's
`BEAMBENCH_API_URL` to match. A busy port leaves the session on its old
port. A host launched with `--network` can switch between accepting local
clients only and accepting authenticated network clients via
`api_localhost_only`. A local launch stays local. The desktop preference
`api_enabled` controls automatic desktop startup. A standalone server
runs until stopped.
Both default to this computer on port 5900. Set `BEAMBENCH_API_TOKEN` to
require authentication even locally. Without a token, any program on this
computer can use the granted permissions. Network listening requires
`--network` and a token. Extended network commands also require
`--network-automation` or the equivalent environment setting.
See [remote host setup](remote-host.md).

## Using a hidden workspace

The CLI looks beside itself for the desktop executable. On macOS it also
checks `/Applications/Beam Bench.app`. Otherwise add `--app PATH` pointing
to the app executable or macOS app bundle. Use matching versions. On Linux
start it within the graphical session. This mode runs the full application
and uses more memory than the plain host.

In another terminal on the same computer, use the same token if configured.
For a different port, set `BEAMBENCH_API_URL` to the host address.

```sh
beambench-cli actions schema --json
beambench-cli actions run workspace_state --json
printf '%s\n' '{"task":"list"}' | beambench-cli actions run workspace_assist --input - --json
```

The schema's `host_mode` is `headless`, `background_workspace` or `desktop`.
The `operations` list reflects the build and host. A workspace lists its
desktop handlers in `desktop_only`. Six picker names also have direct forms on a plain host. Use `actions validate` to check a particular
request against the current permissions. An operation can still need a
driver, camera, printer or other system service. Optional integrations have
their own requirements. For example, interactive sign-in opens a browser,
live network diagnostics use Wireshark's dumpcap, and some Windows driver
diagnostics use USBPcap or Beam Bench discovery helpers.

Use [dialog commands](cli-dialogs.md) for in-app fields, choices and buttons.
The hidden host skips automatic welcome, crash report, recovery and update
prompts. It leaves recovery data intact. Use recovery commands or the next
interactive startup to inspect it. Unsaved project prompts still apply.
Check `workspace_state` before sending an action. To let someone see the same
session, an agent with workspace access can show the main window and hide
it again.

```sh
printf '%s\n' '{"command":"show"}' | beambench-cli actions run workspace_window --input - --json
printf '%s\n' '{"command":"hide"}' | beambench-cli actions run workspace_window --input - --json
```

Hiding the main window does not hide separate windows, system prompts or the
browser. A person still completes sign-in, grants OS permissions, checks the
physical setup and supplies measurements. For unattended **software** steps,
provide paths and printer names directly where possible.

## What the lightweight host can do

Both hosts support `workspace_state` and `workspace_select`. The lightweight
host reports the project, selected objects and layer, object count and selection
bounds. It lists supported actions and tracks the current tool and view. Use `design describe`
for the full document. Both provide the following `workspace_assist` tasks.

- Compare, export and calibrate GRBL and Ruida settings and derive GRBL profile values.
- Fit nine-point BSL measurements and merge a configuration into a setup draft.
- Propose a placement for out-of-bounds artwork and create material recipes
  from a layer or test cell.
- Summarize an event CSV with `events`.

Calculations do not apply their results. Review proposed settings against
the actual machine before writing them.

Both hosts can use the host user's clipboard, open websites or folders,
and start a library login if the operating system provides those services.
Clipboard operations affect the host computer. Browser approval must reach
the host's local callback. For a temporary connection without saving
credentials in a keyring, supply `remember: false` to
`remote_host_configure` or `connected_library_connect`. A temporary remote
connection leaves any previously stored account in place for the next launch.

## Working without a graphical login

Of the 35 commands that originally needed a workspace, 24 now have a form
that runs on the lightweight host. They use the same owner permissions.
Use `beambench-cli actions schema --json` on the target host for the actual
inputs. For example, a command that opens a file picker on the desktop needs
a path on the computer running the lightweight host.

### Editing and preview

- `workspace_action` runs enabled actions from `workspace_state`. These include
  selection, the internal artwork clipboard, undo, redo, grouping, alignment,
  distribution, docking and nesting. Pass the current project ID and selection.
- `workspace_canvas` takes drawing coordinates in millimetres. Send a complete
  drag for a rectangle (`rect`), ellipse, star, polygon, line or polyline.
  Use `select` for shape-aware clicks and hover. Drag left to select touched
  shapes or right to select enclosed shapes. `isolate` sets the group path.
  Pass `options.sides` for a polygon and `options.points`, `ratio` or `ratio2`
  for a star. The lightweight host can display a drag using `preview` and
  clear it with `cancel`. Render the canvas to inspect the result.
- `workspace_measure` measures points or objects. Omit the mode to get the last
  result in this session. The direct `measure_artwork` command also works.
- `workspace_view` tracks the mode, zoom, pan, grid and snapping choices.
  Drawing gestures use the current snapping options. Turn both off for exact
  coordinates. Set `show_last_position`, `measured_area` or `flash_layer` for
  machine and camera indicators. Use `camera overlay render` for a canvas
  screenshot or `design render` for the artwork alone.
- `workspace_preview` with `id` set to `new` generates a plan. Use the returned
  ID to play, pause, seek or step through paths, raster regions and travel.
  New previews open at the end, as on the desktop. Use `transport: "start"`
  to rewind. Frame, travel, repeated paths, dot dwell, wobble and raster scans
  use the desktop playback timing. Hiding travel changes visibility only.
  The planned duration is an estimate of the physical job. Regenerate after
  editing. Previewing never starts a job. The response includes warnings
  and marking details. Use `camera overlay render` to capture the current
  playback image. In the optional `display` object use `progress`, `overscan`,
  `power`, `invert`, `color_by_source` or `source`. Set `visible` to false to
  return to the artwork.

The following lightweight `workspace_canvas` tools use the project ID and
current selection. For one object, you can also set `options.object_id`.
All points are pairs of millimetres. A preview never writes to the project.

| Tool | Command and input |
| --- | --- |
| `node` | `click` shows editable nodes. `drag` from a node to its destination. Set `options.handle` to `in` or `out` to move a control point. |
| `text` | `click` reads the selected text. `edit` replaces it with `options.text`. An optional `options.range` is a zero-based character interval with an exclusive end. |
| `trim`, `tabs` | `click` at the cut or tab location. Trim accepts `options.heal` and `options.tolerance_mm`. |
| `radius` | `click` with `options.radius_mm` or `drag` the radius. Supply `options.vertex` and `options.subpath` for one corner. |
| `anchor` | `apply` with `options.anchor` such as `top_left`, `center`, or `bottom_right`. |
| `move`, `two_point` | `drag` between two points for a move. For scale and rotation supply the pivot, previous endpoint and desired endpoint. |
| `warp` | `drag` with a row-major grid of destination points. `options.grid_size` defaults to 2. Use `options.perspective` for a four-point perspective warp. |
| `snap` | `preview` a point to display guides. |

Use `workspace_assist` with `qr_wifi` or `qr_contact` to prepare a QR
payload from the fields shown by the `list` task. Keep passwords out of
command histories. `workspace_shortcuts` returns the default and current
bindings. Pass a proposed `bindings` map to check it without saving.
`workspace_layout` accepts `hide`, `show_toolbar` and `hide_toolbar`
with the panel or toolbar ID in `panel`.

```sh
printf '%s\n' '{"mode":"linear","points":[[0,0],[3,4]]}' | beambench-cli actions run workspace_measure --input - --json
printf '%s\n' '{"id":"new","transport":"start"}' | beambench-cli actions run workspace_preview --input - --json
```

### Canvas screenshots without a graphical login

```sh
beambench-cli camera doctor --json
beambench-cli camera overlay render --view fit --width 1280 --height 900 --output bed.png
beambench-cli camera overlay render --view current --output selection.png
```

The lightweight host paints its own project using the desktop's canvas renderer.
It includes the bed, grid, rulers, artwork, selection and any visible captured
camera overlay. It does not open the camera. Use `fit` for the whole bed or
`current` for the zoom and centre set by `workspace_view`. The default image
is 1280 × 900 pixels. Set both dimensions to match a particular viewport.
The maximum is 32,767 pixels per side and 40 million pixels total.
Use the host's camera and export permissions.

The CLI draws the image in memory. It includes the drawing code, image
decoder and a fallback font. `camera doctor --json` reports `embedded` for
the built-in renderer. The old `BEAMBENCH_CHROMIUM` setting is ignored.
To match custom lettering across computers, keep the same fonts available
or convert the text to paths.

A visible or hidden workspace captures its own actual canvas at its current
size. A standalone host shows its own gesture previews. It cannot see
a pointer or an unfinished drag in a different window. Fonts,
display scaling and edge smoothing can change individual pixels.
For an exact copy of a particular window's canvas, connect to that window's
Local API and use `--view current`.
For just the artwork, use `design render`.

### Continuous camera video

```sh
beambench-cli camera list --json
beambench-cli camera select --camera-id CAMERA_ID
beambench-cli camera stream --fps 10 --frames 20 --json
```

The stream uses the selected camera and current tone settings. Omit
`--frames` to continue until you stop the command or disconnect. Viewers
share one capture session. Stop all viewers with Ctrl+C to release the device
before another operation needs it, such as autofocus.
The frame rate is a target. The source, network and processing speed can
reduce it. Slower viewers skip to the latest frame. Streaming leaves the
last captured still and saved alignment unchanged.

By default the CLI writes consecutive JPEGs to standard output for a video
consumer. With `--json`, each line contains `sequence` and `jpeg_base64`.
The API accepts `POST /api/v1/camera/stream` with an object containing optional
`fps`, `frames` and `format`. The default is multipart MJPEG. Choose `jpeg`
for concatenated images or `ndjson` for JSON lines. The owner must grant
camera access. Network clients also need the network automation opt-in.
Streaming does not replace supervision at the laser.

### Preferences, equipment and maintenance

| Commands | What the lightweight host does |
| --- | --- |
| `workspace_status`, `workspace_preferences` | Read and change tool defaults, jog values, library choices, job, nesting and docking options. |
| `workspace_layout` | Save docked panels, floating rectangles, tabs and column sizes for the next desktop session. Run and Design have independent layouts. |
| `workspace_light` | Remember camera illumination by machine profile. Supported G3 connections restore it when idle. Use `set_bsl_work_light` for an immediate change. |
| `workspace_live_camera` | Set `watch` to true, then poll for fresh frames with a tone-adjusted JPEG. Set it to false to stop. No frames are collected between calls. |
| `workspace_backups` | List shared GRBL and Ruida settings snapshots, including older editor history after a desktop sync. |
| `workspace_first_use`, `workspace_first_use_status`, `workspace_first_use_report`, `workspace_first_use_finish` | Prepare a guided check, monitor it, prepare a report and finish the review. Use the returned `diagnostic_ms` with a separately authorized `job start --diagnostic-ms`. Include traffic samples only with `raw` set to true. Preparing a report does not submit it. |
| `workspace_update_status`, `workspace_update`, `get_update_environment_blocker` | Check the stable feed, skip, snooze or install an offer. The standalone installer updates the CLI. The desktop installer updates the app. |

Session options affect the lightweight preview. To use the host's job options
and current selection with `preview current`, `job check`, `job start` or
`export gcode-current`, add `--workspace-options`. Without that flag these
commands continue to use explicit options. Check the selected IDs before
starting a job.

Open the updated desktop once with the same settings folder to make previous
editor backups, pending driver checks, light, tone, text and library choices
available. Use the same folder for later sessions. This handoff happens on
startup and when choices are saved. It does not merge two live projects.
On macOS, allow Camera access for the host before relying on unattended
capture. Native focus measurements require the correct factory camera and
sensor mode. Check `camera doctor` for availability.

### Jobs, recovery and troubleshooting

The pedal reads current job options and selected artwork on each press.
Missing or stale selection stops a selection-only start. Set a parts target
before enabling automatic repeats. Arming during a counted job uses that
job's options. Pressing the pedal during a countdown consumes that timer.
The same machine checks and owner permissions apply. Stay at the laser.
Supported galvo outlines follow edits while their original frame is active.

With export permission, the host creates recovery copies of unsaved changes
at the configured autosave interval. Read `notices` in `agent state` and
project-open results before saving a file from a newer version. Successful
G-code, offline controller and Ruida exports from the open project advance
automatic serial fields when the owner allows edits. Save the project to
retain the next number. `diagnostics export --live` includes the active
host state and connection diagnostics. Review it before sharing.

The print commands use the system print service. For `print_to_printer`,
the optional `paper` object accepts `size`, `tray`, `landscape`, `scale`
(`fit` or `actual`) and `vector` (PDF). On Windows a direct PDF job requires
a printer that accepts PDF and uses that queue's own paper and scale
settings. Leave `vector` off to use the Windows printer driver.

### Update the standalone host

Use `workspace_update` with `command` set to `check`. Save your work and
disconnect the machine before sending `install`. The host verifies the
signed checksum for its platform and version, replaces its executable and
restarts on the active port. Other running copies continue on their original
version until restarted. The installation directory must be writable.
Older releases without a signed CLI checksum cannot be installed this way.

### Six file pickers with direct equivalents

The first column also works on the lightweight host. It uses the inputs and
checks of the second column. Use the second column on either host to avoid
opening a picker.

| Desktop picker name | Direct command |
| --- | --- |
| `pick_and_import_files` | `import_files` |
| `backup_bsl_board` | `backup_bsl_board_to` |
| `onboarding_passive_usb` | `record_usb` |
| `onboarding_payload` | `record_transfers` |
| `onboarding_save_payload` | `save_recording` |
| `onboarding_settings` | `inspect_onboarding_settings` |

## Eleven commands that still need the graphical workspace

| What needs a graphical session | Commands | What to do on the lightweight host |
| --- | --- | --- |
| Show, hide, identify, open, close or draw attention to windows | `workspace_window`, `get_laser_window_number`, `open_laser_window`, `request_window_close`, `request_window_attention` | Run another host on its own port for another independent session. |
| Operate a dialog or answer an unsaved-changes prompt | `workspace_dialog`, `workspace_discard` | Use [direct operations](cli-dialogs.md) and the applicable discard permission. |
| Switch the desktop's local or remote controls | `workspace_remote_mode` | Address the remote host directly with `remote_*`. |
| Show a save picker, print the current web page or show a report in the file manager | `pick_artwork_export_path`, `print_current_webview`, `reveal_feedback_report` | Supply export paths directly, print artwork with `print_to_printer` or use `save_feedback_report` with a path. |

The full workspace can capture its own painted window canvas, including
transient interactions, and provides the live video panel, interactive menu
tools and the desktop update installer.

### Offline diagnostic calculations

Four more tasks inside `workspace_assist` use the desktop's diagnostic code
without opening a window. These tasks are separate from the 35 command names.

| Task | What it does |
| --- | --- |
| `recording` | Read an existing USB capture or text log supplied as data. |
| `correlate` | Match recorded actions to messages in the log. |
| `bundle` | Prepare a local summary for driver support. |
| `archive` | Check and compress selected files for a report. |

Both hosts include the diagnostic code. No Node.js installation, separate
packages or source checkout are required. The tasks accept the data inline,
never start a recording and never send the report. The results can include
raw machine traffic and project data. Review them before sharing.

Developer builds with the `test-center` feature also support simulator queries
and `save_virtual_machine_report_to` on either host. The save dialog requires
a workspace.

## Calculations without a dialog

Use `workspace_assist` with `{"task":"list"}` to discover calculations.
Put the parameters in the `input` object. For example, this calculation uses
synthetic measurements and leaves the controller unchanged.

```sh
printf '%s\n' '{"task":"grbl_calibrate","input":{"current":100,"requested":10,"measured":9}}' |
  beambench-cli desktop run workspace_assist --input - --json
```

`artwork_fit` applies to objects with an artwork recovery plan. Use
`design describe` to inspect the bounds of ordinary objects.
