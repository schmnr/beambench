# Command-line interface

For current-session machine controls and the native editing, nesting, quality-test, variable-text, and library commands, see [Native CLI workflows](cli-workflows.md).

The CLI combines local file commands with a client for the running Beam Bench app. Use the CLI binary from the same release as the app. Run `beambench-cli --help` and `beambench-cli <command> --help` for the complete command and option lists.

## Agent quick start

**The starting level is Read Only.** In **Settings → Agent access**, choose
the work you want to permit. Review the [complete permission list](agent-permissions.md)
before granting access. Full Control can fire the laser and discard edits
without another prompt. The operator must monitor the laser at all times.
The same rules apply to existing API integrations and other Beam Bench clients.
Standalone tools use the local preferences. A background host loads its own
saved choices or an owner export with `host serve --permissions FILE`.

Use the CLI from the same release as the host. A host can be a running desktop
with Local API enabled, a lightweight host started with `beambench-cli host serve`
or a hidden workspace started with `beambench-cli host serve --workspace`.
See [background modes and differences](cli-background.md). Leave that process running. Each host owns a
separate in-memory project and machine session. By default the CLI uses the
port in local settings. To select a specific host, set `BEAMBENCH_API_URL`
to its HTTP or HTTPS origin, such as `http://127.0.0.1:5900`.

Start with discovery. The first four commands work offline. The remaining
commands report what the selected host supports and what is open there.

```sh
beambench-cli agent guide --markdown
beambench-cli agent commands "project edit" --json
beambench-cli agent workflows --json
beambench-cli agent types SessionJobOptions --json
beambench-cli agent permissions --json
beambench-cli agent capabilities --json
beambench-cli agent state --json
beambench-cli desktop schema pin_point --json
```

`desktop` and `actions` are aliases. Both work with a background host.
The live schema includes the platform, build version, operation names,
fields, result types, project effects and required confirmations. Use
`agent types NAME` to look up nested fields, Serde enum names and tags.
The reference covers public types derived from the source at build time.
A custom deserializer can impose additional rules. The live host checks
the actual JSON types on validation. It also checks the project, files,
machine and operating system when executing.

Run `beambench-cli agent tasks --live --json` for a short list of goals. The
result identifies missing operations on this host. A headless host has
its own project, accounts and machine session. Use the desktop or
`host serve --workspace` in a graphical login for dialogs.

Use a task name if you don't know the command. For example,
`beambench-cli agent commands pcc --live --json` returns a short guide,
matching actions and example inputs. Omit `--live` for the local command
index. Use `beambench-cli desktop schema pcc --json` for the live field
definitions. Check `task.unavailable_operations` for any missing steps.

| Search term | First steps |
| --- | --- |
| `pcc`, `PrintCutCarve` or `"Print Cut Carve"` | Check `connected_library_status`. If `account.capabilities.search` is true, use `connected_library_search` for a description across packs. To browse, get a pack ID from `connected_library_collections` and pass it as `collection` to `connected_library_files`. |
| `craftgineer` | Use `connected_library_files` without `collection`. An empty `q` lists files and a name fragment filters them. |
| `vectorizer` or `trace` | Preview line art with `trace_image_preview`. Inspect the paths and adjust the threshold before creating vectors. |
| `image-prep` or `"photo prep"` | Compare a photo with the suggestions from `auto_adjust_image` using `adjust_image_preview`. Inspect highlights, shadows and dither at the intended size. |
| `"center design"` or `"rotate object"` | Inspect geometry with `design describe`. Use `design plan` for a batch or inspect enabled commands with `desktop run workspace_state`. |
| `"layer settings"` or `"line and fill"` | Check IDs and units. Apply an entry patch with `project edit update-cut-entry`. The response lists `changed_fields`, empty for an unchanged entry. |
| `"QR code"` | Inspect `vector edit generate-barcode` or use the barcode dialog in a graphical workspace. |
| `"material test"`, `"focus test"` or `"preview engraving"` | Review a test pattern or play back the plan without starting a machine. |
| `burn` or `"job history"` | Review a job or inspect its recorded result by run ID. Check host support for individual options. |

`agent commands --live` lists the connected host's operations and the
client's native commands separately. `unavailable_commands` lists known
missing routes. `host_support` is `unknown` when there is no independent
host advertisement. Inspect `option_support` for individual switches.

Use one object from `example_inputs` as the input file. Replace example IDs
with actual values. A `type_template` shows the required fields and sample
types. Substitute real values, file paths and machine settings. Catalog
permission keys and flags describe potential effects. Use `desktop validate`
with the intended input to resolve conditional effects, then check both
`valid` and `allowed`. Supply any required `confirmation_flags` separately on
`desktop run` after reviewing the effects. This example checks a query without sending it to the
library or editing the project.

```sh
printf '%s\n' '{"provider":"printcutcarve","q":"sea turtle"}' |
  beambench-cli desktop validate connected_library_search --input - --json
```

Validation checks the provider rules and reports permissions. It cannot
verify account access or whether a pack exists. Running a search uses a
connected account. See [how design searches work](connected-libraries.md#search-printcutcarve-designs).
Review required confirmations before using `desktop run`. Standard checks
require `--confirm-external` for connected library requests.

For example, on a fresh background host, create an outline and save it.
Use a disposable session for this example because `project new` replaces
the current document.

```sh
beambench-cli project new "Registration example" --json
printf '%s\n' '{"mode":"rectangle","points":[[5,5],[80,80]],"lock_object":false}' > boundary.json
beambench-cli actions validate apply_pin_point_boundary --input boundary.json --json
beambench-cli actions run apply_pin_point_boundary --input boundary.json --json
beambench-cli design describe --json
beambench-cli project save-as registration.lzrproj --json
```

For native workflows, use `agent validate project set-material-height --input height.json`
before `project edit set-material-height --input height.json`, with
`{"value":3}` in the file. Use `--input -` to read one JSON object from stdin.
`actions run` also accepts `--output FILE` for byte arrays such as a dither
sample. For a sequence of edits that must succeed together, use
`design plan` and `design apply`. Use `design render --selection-only --tight`
for the current workspace selection. Use `--selected-ids` to specify it explicitly.

`project new` creates a blank document on the host. `project create` saves
a local file. `project replace --input FILE` takes a complete project JSON
object, such as the `project` value from `design describe --json`. Save
unsaved work first. Replacement clears the file path and undo history.

For matching materials, pass the active profile ID, project ID and a set of
preset IDs to `apply_matching_material`. Review the proposed changes and
skipped layers before supplying the revision as `reviewed` and zero-based
indices in `selected`. A stale revision requires another review.

### Working with a host

The [lightweight host](cli-background.md) supports direct drawing, arrangement,
measurement, job preview, offscreen canvas rendering and continuous video. Its action list contains the
operations it can perform without a window. Dialogs and interactive menu
tools use a visible desktop or a hidden workspace.

Read `desktop run workspace_state --json` for the live project ID, selection,
view, tool, clipboard availability and enabled actions. Pass `project_id` and
`object_ids` to `workspace_select`. For `workspace_action`, pass the current
`project_id`, `selected_ids` and an enabled `action` such as `edit.copy`,
`file.print_black` or `machine.setup`. If the document or selection changed,
read the state again before deciding whether to retry. Use `workspace_view`
to set zoom, offset, grid, snapping, panels or workspace mode. A desktop
refresh can arrive just after a command returns. Check the new document ID
and busy state before sending a selection.

Use `workspace_state` to inspect the current dialog. Use `workspace_dialog`
to change fields and run available actions. See [Working with dialogs](cli-dialogs.md)
for the supported tasks, direct alternatives and `workspace_assist` calculations.
The owner alone can change Agent access.

| Task | Operations to look up in `actions schema` |
| --- | --- |
| Measure or inspect a preview | `measure_artwork`, `workspace_measure`, `workspace_preview` |
| Adjust the workspace | `workspace_canvas`, `workspace_preferences`, `workspace_layout`, `workspace_window` |
| Monitor equipment | `workspace_light`, `workspace_live_camera`, `workspace_remote_mode` |
| Inspect or restore controller settings | `controller_backups`, `restore_controller_backup` |
| Run multiple parts | `production_status`, `production_auto_start`, `set_galvo_foot_pedal_armed` |
| Guide a first run | `workspace_first_use_status`, `workspace_first_use`, `workspace_first_use_report`, `workspace_first_use_finish` |
| Check and install updates | `workspace_update_status`, `workspace_update` |
| Print directly | `list_printers`, `print_to_printer` |

Set the part target before enabling a countdown. Start the first part separately.
Check `production_status` after an interruption. Disabling repeats cancels pending
starts. It leaves a running part alone.

For file operations without a dialog, use `import_files`, `render_print_document`,
`export_bitmap_document`, `export_ruida_rd` and `export_offline_machine_file`.
Interactive workspace actions and native dialogs require a visible or hidden
workspace. Both hosts can start a browser sign-in and access the clipboard
when available on the host computer. Some cameras need a live camera bridge.
For BSL height, use `actions validate bsl_height_action` with the intended
input for exact confirmations. Reading status needs none. With Standard
checks, restoring calibration requires destructive confirmation. Resetting a test also centers the mirrors
and requires motion confirmation. BSL camera measurements on macOS require
the desktop camera bridge. Validation reports this as `needs_desktop` when
the selected host lacks the window.
A listed operation can also depend on hardware, a supported OS, or a credential
store. Manual hold-to-fire stays with the operator. Stop remains available.

### Checking a design with an agent

Start with `agent state --compact` and `camera doctor --json`. Check the
client path, versions, open project, profile and host mode. If the shell
cannot find the CLI, use the standalone executable from the matching release.
Enable Local API on the desktop that owns the project. `agent commands trace`
searches shared operations offline. Add `--live` to search the connected host.
For a BSL USB device use `machine discover` and `machine connect-candidate`.
Match the device identity each time because candidate IDs belong to a scan.

Two development builds can have the same version. In `agent state --compact`,
`agent capabilities --json` and `camera doctor --json`, use `client.versions_match`
for the release number and `client.builds_match` for the Git revision. A
missing revision gives `null`. Review `client.warnings` and `client.features`
before choosing commands. The feature keys cover `job.review`,
`job.start_reviewed`, `job.result`, `machine.bsl_cover` and `camera.overlay_frame`.
Each value is `true` for advertised support, `false` for unavailable or
`null` for unknown. On older builds the CLI checks the live capability list.
Owner permissions and machine checks still apply to supported commands.

- Use `project import-image --layer LAYER_ID --width-mm WIDTH FILE` to
  preserve the aspect ratio at a known size. Pass-through DPI must be off.
  `desktop schema trace_image --json` lists defaults. Validate with
  `desktop validate trace_image --input FILE` before using `desktop run`.
  A JSON object with `object_id` is enough. Set `compound` to true for one
  vector with multiple contours. The source stays unless `delete_source`
  is true. Check that a retained source cannot also engrave.
- In a design transaction, set `operation` on `add_cut_entry` and put the
  requested changes in `settings`. Review `summary.resolved_entries`.
  Layer and entry output switches both matter. Speeds in transactions use
  mm/min. Material list intent is inferred from the preset name and operation.
  Verify the actual stock and settings independently.
- If `workspace_state` reports a refresh, wait for `retry_after_ms` and
  check `last_rendered_transaction_id` before selecting. Inspect artwork
  with `design render --selection-only --selected-ids ID --tight --png FILE`.
  Choose either PNG or SVG. The default selection margin is 1 mm per side.
- For placement, use `camera capture --compact`, then
  `camera overlay render --view current --frame-id ID --json` with the
  returned frame ID and a visible overlay. Check the timestamp and require
  both `camera_drawn` and `frame_verified` to be true for that capture.
  `camera_drawn` is `null` when an older host provides no evidence.
  `frame_verified` is false when no frame ID was requested. A missing or
  mismatched requested frame causes the command to fail. Rendering
  requires both camera and export permissions.
- `machine read-bsl-cover` samples the connected idle board with Connect
  permission. It does not record a new observation. Check the input,
  configured polarity, saved comparison and whether cover checks are disabled.
  An unknown input or missing comparison cannot confirm a closed cover.
  BSL reference targets and height-table status do not measure the surface.
  Check the pilot result separately from height convergence. Refresh camera
  placement after lift motion.

### Confirmations

These examples describe **Standard checks**. A confirmation comes from the
agent and does not prompt the operator. **Allow** skips that permission’s
confirmation. **Block** rejects the action even with a flag. A request can
need several permissions. Inspect `allowed`, `permissions` and `confirmation`
with `actions validate` before running an extended command.

Use the flag corresponding to each name in the host's `confirmation` array.
For example, `confirm_device_write` means `--confirm-device-write`. Confirm
each intended effect explicitly. A JSON input file cannot set these flags.

| Flag | What it approves |
| --- | --- |
| `--confirm-motion` | Moving, homing, framing, starting or resuming a job, or arming job starts. |
| `--confirm-laser-on` | Starting or resuming a job, arming automatic starts or using the cutting beam. |
| `--confirm-air-assist` | Switching air assist. |
| `--confirm-raw-gcode` | Sending raw instructions, custom air commands or macros. |
| `--confirm-advisories` | Accepting reviewable job warnings. |
| `--confirm-diff` | Applying a machine preset. |
| `--confirm-print` | Sending a paper print job. |
| `--confirm-device-write` | Writing laser settings or files to the controller. Setting or resetting an origin requires this on Marlin and Smoothieware. |
| `--confirm-destructive` | Discarding changes or recovery data, removing controller files, profiles or whole artwork libraries, replacing preferences or resetting saved camera settings. |
| `--confirm-external` | Using a connected library or configured remote host, including starting browser sign-in. Browser consent still applies. |
| `--confirm-clipboard` | Reading or replacing the system clipboard. The editor's internal artwork clipboard is separate. |
| `--confirm-recording` | Starting diagnostic recordings, including the standalone TCP, UDP and serial capture commands. |
| `--confirm-submit` | Submitting feedback or a discovery report, including `feedback submit`. |

With **Home on connect** enabled, Setup skips the move. Full Control follows
the saved setting. When automatic and manual homing are permitted with
Standard checks, include `--confirm-motion` to allow the move. For a
controller selection prompt, pass the flag on the command that completes
the connection. The saved preference and desktop behavior stay unchanged.
When the host returns `home_on_connect_skipped: true`, home separately when
ready with `beambench-cli machine home --confirm-motion`. For a saved remote
host, use `beambench-cli actions run remote_home --confirm-external --confirm-motion`.
Use matching client and host versions. Older hosts can still home automatically.

Under Standard checks, deleting a file from the laser requires both
`--confirm-device-write` and `--confirm-destructive`. Exit 4 lists missing
confirmations. Check the result and machine state before retrying a command
after a timeout or disconnect.

### Maintaining coverage

Use `crates/beambench-api/commands.txt` for portable operations and
`tauri-app/src-tauri/desktop-commands.txt` for native integrations and
dedicated CLI equivalents. The build checks registered commands against
these lists and generates direct typed calls. Native workflow groups have
a separate signature test. When adding a feature, classify its effects,
test it through the CLI and update the agent guide.

## App connection and state

For desktop control, enable Local API in Beam Bench's General settings and leave the app running. The CLI reads the shared settings file to discover the port, connects to `127.0.0.1`, and bypasses HTTP proxies and redirects. `BEAMBENCH_CONFIG_DIR` selects the same alternate settings directory used by the service. A saved disabled flag does not prevent a request to an already running API.

| Commands | State they use |
| --- | --- |
| `project create`, `project info`, `asset` | Local project files |
| `export gcode`, `job dry-run` | Local project and saved machine profile for G-code, or an exported profile for an offline galvo dry run |
| `preview generate`, `preview stats` | Local project and saved planning settings; no live machine position |
| `agent commands`, `agent types`, `agent workflows`, `agent validate`, `agent guide --markdown`, `version`, `ports`, `diagnostics export` | Local build information, generated guide, or port enumeration |
| `feedback save`, `feedback diagnostics` | Local diagnostic context and optional project file |
| `feedback submit --confirm-submit` | Sends a report to the configured feedback endpoint |
| Other `project` commands, `profile`, `import`, vector-format `export`, `machine`, `vector`, `design`, `job`, `console`, `material`, `macro`, other `agent` commands | Running app's local API and current project/session |
| `camera` | Host API. Canvas screenshots use the lightweight host's built-in renderer or the connected workspace. |

API project commands change the app's current project. `job preflight <file>` also opens that file in the app. Save your work before switching projects. Profile commands read and update the running app, so its in-memory profiles and saved settings stay in sync. Local feedback preparation does not update recent files or rewrite settings.

## Files and output

Relative file paths are interpreted from the CLI's working directory, including paths sent to the app. The destination directory must exist. Quote paths containing spaces.

```sh
beambench-cli project info "jobs/medal.lzrproj" --json
beambench-cli project open "jobs/medal.lzrproj"
beambench-cli export svg --path "exports/medal.svg"
beambench-cli export svg > "exports/medal.svg"
beambench-cli export pdf > "exports/medal.pdf"
```

Without `--path`, SVG, DXF, EPS, and AI exports write their text to stdout. PDF writes binary PDF bytes. With `--json`, these commands return the API's JSON response instead; PDF content remains base64 encoded in that response.

## Offline planning and G-code

```sh
beambench-cli job dry-run "jobs/medal.lzrproj" --json
beambench-cli export gcode "jobs/medal.lzrproj" "exports/medal.gcode"
```

These commands load the project directly, apply the desktop's legacy layer migrations, and use its checked G-code generator. They do not open or replace the app's current project.

The project-assigned machine profile takes precedence over the saved active profile. That profile must exist in this computer's settings. A project snapshot contains bed and speed metadata, but does not contain the complete power and Z configuration needed to reconstruct an output profile. A missing referenced profile is an error; the CLI does not silently choose another machine.

The saved profile supplies output settings such as maximum S value, constant-power mode, Z configuration, and custom headers/footers. Empty output, failed planning entries, invalid raster travel, and placement outside the configured workspace block G-code output before the destination is written. The CLI also rejects using the input project's resolved path as the G-code destination.

Offline output has no live machine position. Current Position and rotary output require export through the connected app. User Origin requires an origin saved in the project. Preview generation can work without a profile when none is assigned, but preview statistics are not permission to run a job. Preview rejects incomplete plans; dry-run additionally performs the G-code output checks.

## Offline galvo simulation

```sh
beambench-cli job dry-run "jobs/medal.lzrproj" --galvo-profile "profiles/marker.bbprofile" --json
```

When you check a flat job in Absolute Coordinates, an exported `.bbprofile` supplies the field dimensions and laser sources to the virtual galvo board, and the command counts simulated marking segments per source (a 0% entry contributes no marks). Running the check leaves your app settings alone and never opens a hardware connection.

### Older BSL controller diagnostics

```sh
beambench-cli machine simulate-bsl-stop --json
beambench-cli machine replay-bsl recording.jsonl --json
```

Both commands work offline and leave physical output disabled. The
simulation compares 15 cancellation outcomes each for GA60 and M4 patterns.
Another 12 GA60 scenarios model a pause request after the first of three
marks. They include a missed pause, a normal resume, a stop while paused
and retained marks replaying after release or reconnection.

Eight M4 scenarios interrupt a partially submitted list. The host sent
the first two marks and a travel move between them. The third mark and
the list ending stayed on the host. The `partial` object separates the
marks sent and unsent from the assumed number pending on the board.
The same receipts can accompany a discarded batch, continued motion or
a latched source. A missing or inconsistent receipt leaves cancellation
unconfirmed.

The `pause` object records the simulated intervals between requests and
how many marks remain at cancellation and at the end of a hold. A null
`pause_to_resume_us` means the host never requested a resume. Motion and
channel states are hypothetical. Identical replies can accompany very
different outcomes. Check `marks_still_held_at_end` and
`marks_with_unknown_source_after_cancel` even when `marks_after_cancel`
is zero. A reconnect gets a separate observation and cannot resolve a prior stop.

For replay, use one uninterrupted recording from one device. Supply one
USB payload per line in capture order. Each line uses the recording's
`us` timestamp in microseconds, decimal endpoint, direction and hex bytes.
For example, a status exchange looks like this.

```jsonl
{"us":0,"endpoint":6,"direction":"out","hex":"010100000000000000000000"}
{"us":150,"endpoint":136,"direction":"in","hex":"010166000002000003000000"}
```

Read the replay counts in `observations` independently.

- `ga60_version_status_match` and `m4_version_status_match` indicate consistent
  firmware and status patterns. They cannot identify a board revision or its wiring.
  `mixed_controller_signatures` flags conflicting variants in the version,
  header, receipt or status data. Replay withholds both timing summaries
  when those observations disagree.
- `ga60_pause_requests` and `ga60_resume_requests` count exact host requests.
  A reply cannot verify a hold or release. Malformed requests, ambiguous
  receipts and missing or conflicting GA60 status can leave requests under
  `unclassified_0125_requests`. A new list breaks the sequence. A gap over
  100 ms also requires fresh status evidence on the other side of the gap.
- `ga60_resume_after_pause_stop_request` counts a pause, stop and resume in
  that order. `ga60_busy_again_after_resume_without_new_list` flags a nonbusy
  sample followed by a busy sample after that resume. The cause is unknown.
- `list_transfers_submitted` counts outgoing lists of records.
  `list_receipts_paired` counts adjacent, matching USB receipts.
  The counter can lag. Replay compares each 16-bit change to the previous
  and current transfer sizes, in six-word records. `receipt_delta_either`
  means equal sizes left the comparison inconclusive. A reset, list reopen
  or gap over 100 ms ends the comparison chain.
- `busy_mark_samples` counts status polls during a marking list.
  `busy_mark_capacity_189` shows how often the usual low byte appears
  while busy. Phase samples such as `busy_43_after_0280_submission` can
  persist after the host has submitted the list tail. Neither receipts nor
  sampled phases count executed moves.
- `frame_reset_status_transition` counts a direct change from busy framing
  to a nonbusy status with the usual low byte after a reset echo.
  `busy_again_without_new_list` flags a later busy sample before another
  list is observed. Neither establishes physical motion or source state.

The `ga60_frame_timing` and `m4_frame_timing` summaries require an
uninterrupted framing stream with paired receipts and a busy travel sample
just before a stop. Replay sums submitted travel durations, excludes dwell
and subtracts the interval from the setup header to the stop request.
The minimum and maximum excess use estimated microseconds, with negative
results set to zero. These figures cannot establish actual motion, queue
depth or physical stopping time. A null summary means no usable sample.

For M4, `runs` shows up to 16 qualifying runs in recording order.
`details_omitted` counts further runs included in the summary.
Each `counter_pattern` compares receipt changes within that run to the
previous or current batch size. Equal sizes alone are inconclusive.
`m4_frame_counter_inconsistent` counts runs excluded for conflicting or
unexplained deltas. These are a subset of `frame_timing_unresolved`.
A capture-wide `receipt_counter_inconsistent` can also reflect differences
between runs or a separate marking list.

Compare the full run with `final_1500ms` to see whether submissions slowed
as the reported low status byte changed. Replay includes whole transfers
written from 1.5 seconds before the stop request through that request.
It reports travel and apparent dwell separately. The low and upper bytes
are raw observations with unknown units. Combining them into a count of
available slots can be misleading. The window is null for shorter runs.
If more than 32,768 transfers and status samples accumulate in a window,
`window_overflow` is true and replay omits that run's window.

Replay counts an exact stop echo only for an adjacent reply within 10 ms.
That window is a recording filter. It says nothing about physical stopping
time. After an ambiguous reply, subsequent echoes in the same recording
cannot be attributed reliably. **Stop Unconfirmed** means the recording
cannot establish that queued motion was cancelled and the source shut down.

## Jobs and confirmations

With Standard checks, commands that move the machine, enable the laser, send raw G-code, or enable air assist require the corresponding global confirmation flags. Inspect a command's help and the [agent work surface](./AI_AGENT_WORK_SURFACE.md) for its requirements.

With Standard checks, macro execution requires `--confirm-raw-gcode`. A macro containing a laser-enabling command also requires `--confirm-laser-on`. The API checks every command in the macro for these requirements before sending the first one. Each line is sent only after the controller has acknowledged the one before, so the command returns when the whole macro has run, or with the line the controller rejected or did not answer within two minutes. Emergency Stop interrupts a macro that is waiting.

`job run` is a serial connect/open/preflight/start/wait workflow. It requires a port. With Standard checks, include `--confirm-motion` and `--confirm-laser-on`. Any connection failure stops the workflow. If the app is already connected, disconnect deliberately before using this command; it will not reuse that connection on an “already connected” error.

`job preflight` returns the complete report and exits nonzero for a failed preflight. A warning report can be inspected with a zero exit status. Both `job start` and `job run` stop for failures. Use `--confirm-advisories` to accept reviewed warnings with Standard checks. Full Control accepts warnings automatically unless overridden.

The app owns the job after it starts. Interrupting the CLI with Ctrl+C, closing its terminal, or losing the API connection does not cancel the machine's job. Use `beambench-cli job cancel` or Stop in the app. `job progress` can inspect the current job from another CLI invocation. Completion, cancellation, streaming failure, and an unexpected return to Idle terminate the waiting command; failure reports retain the controller's error details when available.

### Reviewing and tracking one supervised run

1. For disabled artwork, use `job check --include-disabled LAYER_ID --json`.
   Comma-separated IDs enable those parent layers on a temporary copy.
   Other enabled layers stay in the plan and disabled entries stay off.
   The live document is unchanged. A copy returns `review_only: true`
   and cannot produce a start ID.
2. Check the intended live output with `job check --workspace-options --json`.
   Inspect the selected objects, layer switches, passes, units, bounds,
   advisories, cover checks, repeat settings and pedal state together.
   Planner segment counts differ from controller instruction counts.
   A connected, idle machine alone says nothing about job readiness.
3. Treat an explicit instruction such as “burn this job now” as authorization
   for one supervised start of the reviewed job. The operator is responsible
   for the physical setup, monitoring and intervention. Accept their current
   verification of the stock, settings, placement, focus, enclosure, exhaust
   and access to the emergency stop. Ask about missing or changed conditions
   together. Once those checks are covered and the live report passes, the
   agent can issue Start without asking again or requiring a manual button
   press. A conflicting reading, an unresolved warning or a failed check
   still needs attention.
4. For an authorized, supervised start, pass the live `review.review_id`
   to `job start --workspace-options --review-id ID` with the required
   confirmations. Check `review.missing_start_permissions` first. For an
   allowed reviewed start, `review.required_start_flags` lists the CLI
   acknowledgements together. Supply motion and laser flags for effects the
   operator already authorized. Review warnings before accepting advisories.
   The host consumes the ID once, reruns preflight and compares
   the document, paths, profile, connection, production state, options and
   advisories. A later live check replaces the ID. If the ID is missing or
   rejected, inspect the state and review again. Never fall back to an
   unguarded start automatically.
5. Record the returned `run_id`. Use `job progress` while running and
   `job result RUN_ID --json` for the terminal state. A host retains up to
   16 results in memory. Idle, a lost response or a missing receipt leaves
   the outcome uncertain. Check the controller and event history before
   considering another start. Never automatically resend a start request.

API clients can use `POST /api/v1/jobs/review` with `include_disabled`,
`POST /api/v1/jobs/preflight` for live checks, `POST /api/v1/jobs/start-reviewed`
with `review_id` and the same options, and `GET /api/v1/jobs/result/{run_id}`.
The existing Start endpoint remains available. The reviewed route applies
the same owner permissions and remote control restrictions.

## Scripting and troubleshooting

Runtime `--json` results are one JSON document on stdout. Human-readable errors go to stderr without that flag. Argument parsing errors come from the command parser and can be text even with `--json`.

| Exit status | Meaning |
| --- | --- |
| `0` | Command completed; inspect report fields for advisory or diagnostic status |
| `1` | Operation failed, including failed preflight or streaming |
| `2` | Local API connection/response failure, or command-line parsing error |
| `3` | Explicit argument validation failures that use the CLI validation status |
| `4` | Required confirmation is missing |

Service codes use snake_case, such as `busy` and `stale_revision`. Confirmation
errors use `CONFIRMATION_REQUIRED`. Design retry handles a transient `busy`
response, but does not retry a stale revision against a changed project.

Empty HTTP failures include `error_code`, `http_status`, `endpoint` and
`message` in JSON. For `UNSUPPORTED_ENDPOINT`, check the running host build.
`UNCLASSIFIED_OPERATION` means the host blocked a request it could not
classify. Older hosts can report this as a permission denial. The CLI keeps
the original response in `host_error` and can consult the host's registry
to diagnose the problem. A named `PERMISSION_DENIED` still identifies an
owner access rule. No compatibility check retries or substitutes a Start.

Coordinates accept negative numbers. Floating-point arguments must be finite; `NaN` and infinity are rejected before they can become null JSON fields. For a boolean that defaults to true, use an explicit value when disabling it, for example `--use-g0-for-overscan false` on profile creation.

`camera doctor --json` checks the saved settings, live API, canvas renderer, frontend bridge and reported devices. See [streaming and screenshots](cli-background.md#continuous-camera-video). Inspect its `ok` field and checks; the command itself can finish successfully while reporting a setup problem. Camera renders use unique filenames. `--keep` files survive automatic cleanup, and ordinary temporary renders are eligible for cleanup after 24 hours.

`camera inspect-bsl-height <hcalib.cfg> --json` reads a saved height calibration offline. Add `--row-px <y>` to interpolate the factory reference X coordinate and table height at a native camera pixel row. Interpolation is limited to the recorded range. A workpiece height measurement requires a matching reference spot and a physical height check.

## API access

The API defaults to disabled and binds to loopback when enabled. Requests in
loopback mode must use `localhost` or `127.0.0.1` as their Host, with the
API's own port. Browser Origin headers are rejected in both binding modes.

If `BEAMBENCH_API_TOKEN` is set, loopback requests need
`Authorization: Bearer <token>` as well, and may then name a different port,
as a client behind an SSH tunnel does. A token that is set but shorter than 32
characters stops the API from starting, so it is never silently ignored.

To allow network devices, set `BEAMBENCH_API_TOKEN` in the app's environment
before starting it, then enable network access in Settings. Use a randomly
generated token with at least 32 ASCII characters and no whitespace. Without a
valid token, the network listener refuses to start. All requests in network
mode, including loopback requests and WebSocket connections, require
`Authorization: Bearer <token>`. Set the same environment variable for the CLI;
it adds the header automatically. Rotate the token by changing the variable
and restarting the app. Keep it out of URLs, shell history and shared logs.

Network mode uses HTTP. Use it only on a trusted network or through an encrypted
tunnel. Token authentication does not encrypt project data or traffic.

The extended operations at `/api/v1/desktop/schema` and
`/api/v1/desktop/run` default to this computer even when the existing
network API is enabled. To let authenticated network clients run these
operations too, start the host with `BEAMBENCH_NETWORK_AUTOMATION=1` or
use `host serve --network --network-automation`. Network mode still
requires the token. A client with this access can read and write files on
the host, control the connected laser and interact with the signed-in
desktop if the host owner permits these operations. Grant it only to trusted clients. Pass absolute paths on the host
for remote operations. Input JSON files and byte-array downloads are local
to the CLI.

## Stationary remote host

`beambench host serve` runs the shared machine API without the desktop UI.
Use `--network` with `BEAMBENCH_API_TOKEN` for a trusted LAN, or tunnel its default
loopback listener. See [remote host setup and desktop workflow](remote-host.md).


To control the remote host saved in Beam Bench, inspect `desktop schema remote`.
Use `remote_host_configure` with credentials from stdin or a private file,
then `remote_claim`, `remote_host_prepare`, `remote_review` and
`remote_start` with the reviewed transfer ID. Use `remote_release` when
finished. With Standard checks these operations require `--confirm-external`. Preparing
a transfer uses the current project on the sending host. Starting it also
requires motion and laser confirmation. `machine ports` lists devices on
the selected API host, while `ports` lists devices beside the CLI.
