# AI Agent Work Surface

Schema version: `1`. App version field is emitted by the running binary.

Breaking contract changes bump `schema_version`; additive fields do not.

## Bootstrap

Run `beambench-cli --help` to discover namespaces, run `beambench-cli <namespace> --help` for command flags, run `beambench-cli agent capabilities --json` once per app binary/version, then run `beambench-cli agent state --json` before each significant action. Poll agent state around every 1000ms when monitoring broad app state, and poll job progress around every 500ms during active jobs.

```bash
beambench-cli agent commands --json
beambench-cli agent workflows --json
beambench-cli agent permissions --json
beambench-cli desktop schema --json
beambench-cli agent types SessionJobOptions --json
beambench-cli agent capabilities --json
beambench-cli agent state --json
beambench-cli design schema --json
beambench-cli design describe --json
beambench-cli design plan plan.json --json
```

Use `agent validate GROUP OPERATION --input FILE` offline or `desktop validate OPERATION --input FILE` against a running desktop or background host. Validation checks input types without executing the operation. Use `desktop run` to execute it. Read the [CLI guide](cli.md) for network setup and examples.

## Find a task

Use the search commands below with a connected host. Omit `--live` to search offline. For a live search, use only the returned actions and check `task.unavailable_operations` for gaps. Inspect `desktop schema OPERATION --json` for fields and examples. Save one object from `example_inputs` as JSON and replace sample IDs with current values. Run `desktop validate OPERATION --input FILE --json` to check inputs, permissions and confirmations before execution.

### Find PrintCutCarve (PCC) designs

`beambench-cli agent commands pcc --live --json`

- Set provider to printcutcarve. Check connected_library_status with restore set to false. If account.capabilities.search is true, use connected_library_search with a design description in q. PrintCutCarve sends search words to Google for image matching.
- Omit collection to search all accessible packs. Keep the website order. Results with matched set to false are suggestions.
- To browse or when design search is unavailable, use connected_library_collections. Pass a returned pack id as collection to connected_library_files. Use an empty q to browse or enter part of a name to filter.
- Pass nextCursor as cursor with the same query and pack. Check unavailableFiles. Preview a file with connected_library_thumbnail before inserting it into the project.

### Find Craftgineer files

`beambench-cli agent commands craftgineer --live --json`

- Set provider to craftgineer. Check connected_library_status with restore set to false. Use connected_library_files with an empty q to browse, or set q to part of a filename. Omit collection.
- Pass nextCursor as cursor with the same query to continue. Use connected_library_thumbnail with the returned file for a WebP preview. Insertion edits the project.

### Vectorize a logo or line drawing

`beambench-cli agent commands vectorizer --live --json`

- Use design describe and take the id of a raster_image object as object_id. To import a new image use project import-image with a layer and physical width. Existing vectors usually need no tracing.
- Use trace_image_preview to compare thresholds and inspect paths in source pixels. Check small gaps and openings in letters. Adjust turdsize to remove specks without losing detail.
- Use trace_image with delete_source set to false for editable paths, or trace_image_colors for color regions. Inspect the result with design render. Check that a retained source cannot also engrave.

### Prepare a photograph for raster engraving

`beambench-cli agent commands image-prep --live --json`

- Use design describe and take the id of a raster_image object as object_id. Run auto_adjust_image for suggested brightness, contrast, gamma and sharpen values. Copy those four values into the adjust_image_preview example.
- Preview the original and suggested values at the intended size and DPI. Decode png_base64 and inspect highlights and shadows. Compare dither modes from agent types RasterMode. Set pixel_sample to true to inspect fine detail.
- Previews leave the project unchanged. To apply a choice, inspect agent types RasterAdjustments and agent types RasterSettings. Preserve the other layer settings and use project edit apply-adjust-image-dialog.

## Safety

Start with `agent permissions --json`. Read Only is the default. The owner controls permissions in Settings. A flag cannot unlock a blocked action. Allow skips the corresponding flag. Emergency stop remains available after authentication. Manual hold-to-fire stays on the operator’s screen. The operator must monitor the laser at all times. See [Agent permissions](agent-permissions.md).

With Standard checks, confirm each effect of the command. Raw instructions and macros may need several flags. Use `--confirm-advisories` only after reviewing warnings and `--confirm-print` to send a paper print. Failed preflight checks always block starting.

- Motion commands require `--confirm-motion` or `confirm_motion: true`.
- Laser-emitting commands require `--confirm-laser-on` or `confirm_laser_on: true`.
- Raw G-code commands require `--confirm-raw-gcode` or `confirm_raw_gcode: true`.
- Air-assist diagnostics require `--confirm-air-assist` or `confirm_air_assist: true`.
- Profile preset application requires `--confirm-diff` or `confirm_diff: true`.
- Use `desktop schema` on the selected host for per-operation confirmations. Pass CLI flags separately from `--input` JSON.
- Use `--confirm-device-write` for controller settings and files, and `--confirm-destructive` for discarded data and resets.
- Signed-in libraries and saved remote hosts require `--confirm-external`. System clipboard access requires `--confirm-clipboard`.
- Recording diagnostics requires `--confirm-recording`. Sending a report requires `--confirm-submit`. Manual hold-to-fire stays on the operator's screen.
- `SELECTION_STALE` is advisory and does not block commands.

## Supervised jobs

1. Use agent state --compact and desktop validate to check the host and physical effects. Access rules and operator verification are separate.
2. Use job check --include-disabled LAYER_ID to preview a copy. For live output use job check --json with the intended options. Review the paths, settings, advisories, placement and repeat controls.
3. An explicit instruction to burn this reviewed job authorizes one supervised start. Accept the operator’s current setup confirmations. The operator is responsible for the physical setup, supervision and intervention. Do not ask for another approval or a manual Start for the same unchanged job.
4. Check material, surface focus, enclosure, ventilation, supervision and emergency stop access. Ask once about any missing or changed conditions. Stop for failed checks or conflicting evidence.
5. When the instruction covers motion and laser output, supply the required CLI flags together. Review advisories separately. Permission flags cannot override a denied action.
6. For an authorized supervised start, use job start --review-id ID with the same options and required confirmations. A missing or rejected ID means check the state and review again.
7. Keep the returned run_id. Check job result RUN_ID after the controller returns to idle. Never automatically repeat Start when completion is uncertain.

## Capabilities

`debug_refs` in the JSON registry are human traceability metadata only. Agents should use the CLI and API fields, not Tauri or menu command names, as invokable interfaces.

| ID | Status | Kind | CLI | API | Confirmations |
| --- | --- | --- | --- | --- | --- |
| `agent.commands` | `supported` | `observe` | `beambench-cli agent commands --json` |  |  |
| `desktop.schema` | `supported` | `observe` | `beambench-cli desktop schema --json; beambench-cli desktop validate move_laser_to --input <plan.json> --json` | `GET /api/v1/desktop/schema` |  |
| `agent.workflows` | `supported` | `observe` | `beambench-cli agent workflows --json` | `GET /api/v1/workflows/schema` |  |
| `project.native_edit` | `supported` | `mutate_project` | `beambench-cli project edit schema --json` | `POST /api/v1/workflows/project` |  |
| `vector.native_edit` | `supported` | `mutate_project` | `beambench-cli vector edit schema --json` | `POST /api/v1/workflows/vector` |  |
| `design.nest` | `supported` | `mutate_project` | `beambench-cli design nest <plan.json> --json` | `POST /api/v1/workflows/nest` |  |
| `variable_text.batch` | `supported` | `mutate_project` | `beambench-cli variable-text schema --json` | `POST /api/v1/workflows/variable_text` |  |
| `quality_test.prepare` | `supported` | `job_prepare` | `beambench-cli quality-test schema --json` | `POST /api/v1/workflows/quality_test` |  |
| `quality_test.start` | `supported` | `hardware_laser` | `beambench-cli quality-test start --input <plan.json> --confirm-motion --confirm-laser-on --json` | `POST /api/v1/workflows/quality_test` | confirm_motion, confirm_laser_on |
| `profile.configure` | `supported` | `machine_config` | `beambench-cli profile configure <profile> <plan.json> --json` | `PATCH /api/v1/profiles/{id}` |  |
| `settings.configure` | `supported` | `machine_config` | `beambench-cli settings show; beambench-cli settings update <plan.json> --json` | `POST /api/v1/app/settings` |  |
| `preview.live` | `supported` | `observe` | `beambench-cli preview current; beambench-cli preview current-stats --json` | `POST /api/v1/preview/generate` |  |
| `export.live_gcode` | `supported` | `job_prepare` | `beambench-cli export gcode-current <path> --json` | `POST /api/v1/preview/export/gcode` |  |
| `machine.overrides` | `supported` | `machine_config` | `beambench-cli machine feed-override increase10; beambench-cli machine power-override decrease1; beambench-cli machine reset-overrides --json` | `POST /api/v1/machine/overrides/feed` |  |
| `materials.library` | `supported` | `mutate_project` | `beambench-cli material apply <id> <layer-id>; beambench-cli material import <plan.json>; beambench-cli material export <path> --json` | `POST /api/v1/materials/import` |  |
| `macros.library` | `supported` | `machine_config` | `beambench-cli macro import <plan.json>; beambench-cli macro export <path> --json` | `POST /api/v1/macros/import` |  |
| `agent.capabilities` | `supported` | `observe` | `beambench-cli agent capabilities --json` | `GET /api/v1/agent/capabilities` |  |
| `agent.state` | `supported` | `observe` | `beambench-cli agent state --json` | `GET /api/v1/agent/state` |  |
| `agent.guide` | `supported` | `observe` | `beambench-cli agent guide --json` | `GET /api/v1/agent/guide` |  |
| `design.describe` | `supported` | `observe` | `beambench-cli design describe --json` | `GET /api/v1/design/describe` |  |
| `design.schema` | `supported` | `observe` | `beambench-cli design schema --json` | `GET /api/v1/design/schema` |  |
| `design.transaction` | `supported` | `design_transaction` | `beambench-cli design plan <plan.json> --json; beambench-cli design apply <plan.json> --json` | `POST /api/v1/design/transaction/apply` |  |
| `design.render` | `supported` | `observe` | `beambench-cli design render --svg <path> --json` | `POST /api/v1/design/render` |  |
| `project.file` | `partial` | `file_io` | `beambench-cli project new <name> --json; beambench-cli project open <project.lzrproj> --json; beambench-cli project save --json; beambench-cli project save-as <project.lzrproj> --json; beambench-cli project close --json; beambench-cli project import-svg --layer <layer-id> <file> --json; beambench-cli project import-image --layer <layer-id> <file> --json` | `POST /api/v1/projects/save` |  |
| `app.settings` | `partial` | `machine_config` | `beambench-cli settings show --json; beambench-cli settings update <plan.json> --json` | `GET /api/v1/app/settings` |  |
| `project.undo_redo` | `supported` | `mutate_project` | `beambench-cli project undo --json; beambench-cli project redo --json` | `POST /api/v1/projects/undo` |  |
| `edit.selection_and_clipboard` | `supported` | `mutate_project` | `beambench-cli desktop run workspace_state --json; beambench-cli desktop run workspace_select --input <plan.json> --json` | `POST /api/v1/desktop/run` |  |
| `design.arrange` | `partial` | `design_transaction` | `beambench-cli design plan <plan.json> --json; beambench-cli design apply <plan.json> --json` | `POST /api/v1/design/transaction/apply` |  |
| `machine.manual_fire` | `ui_only` | `ui_only` |  |  |  |
| `machine.status` | `supported` | `observe` | `beambench-cli machine status --json` | `GET /api/v1/machine/status` |  |
| `machine.bsl_cover` | `supported` | `observe` | `beambench-cli machine read-bsl-cover --json` | `GET /api/v1/machine/bsl/cover` |  |
| `machine.discovery` | `supported` | `machine_config` | `beambench-cli machine discover --json; beambench-cli machine connect --port <port> --baud <baud> --json` | `POST /api/v1/machine/connect` |  |
| `machine.controller_connection` | `supported` | `machine_config` | `beambench-cli machine connect-serial --port <port> --controller <controller> --json; beambench-cli machine connect-network --host <host> --controller <controller> --json; beambench-cli machine list-lihuiyu-usb --json; beambench-cli machine connect-lihuiyu --bus-id <bus> --device-address <address> --port-numbers <chain> --json` | `POST /api/v1/machine/connect/controller/serial` |  |
| `machine.home` | `supported` | `hardware_motion` | `beambench-cli machine home --confirm-motion --json` | `POST /api/v1/machine/home` | confirm_motion |
| `machine.jog` | `supported` | `hardware_motion` | `beambench-cli machine jog <x_mm> <y_mm> --z-mm 1 --feed <rate> --confirm-motion --json` | `POST /api/v1/machine/jog` | confirm_motion |
| `machine.frame` | `supported` | `hardware_motion` | `beambench-cli job frame --confirm-motion --json` | `POST /api/v1/jobs/frame` | confirm_motion |
| `machine.emergency_stop` | `supported` | `hardware_motion` | `beambench-cli machine emergency-stop --json` | `POST /api/v1/machine/emergency-stop` |  |
| `machine.raw_gcode` | `supported` | `raw_gcode` | `beambench-cli console send <line> --confirm-raw-gcode --json` | `POST /api/v1/console` | confirm_raw_gcode |
| `machine.test_air` | `supported` | `machine_config` | `beambench-cli machine test-air --duration-ms 1000 --confirm-air-assist --json` | `POST /api/v1/machine/test-air` | confirm_air_assist |
| `job.preflight` | `supported` | `job_prepare` | `beambench-cli job check --json; beambench-cli job preflight <project.lzrproj> --json` | `POST /api/v1/jobs/preflight` |  |
| `job.review` | `supported` | `job_prepare` | `beambench-cli job check --include-disabled <layer-id> --json` | `POST /api/v1/jobs/review` |  |
| `job.start_reviewed` | `supported` | `hardware_laser` | `beambench-cli job start --review-id <id> --confirm-motion --confirm-laser-on --json` | `POST /api/v1/jobs/start-reviewed` | confirm_motion, confirm_laser_on |
| `job.result` | `supported` | `job_prepare` | `beambench-cli job result <id> --json` | `GET /api/v1/jobs/result/{run_id}` |  |
| `job.start` | `supported` | `hardware_laser` | `beambench-cli job start --confirm-motion --confirm-laser-on --json; beambench-cli job run <project.lzrproj> --port <port> --confirm-motion --confirm-laser-on --json` | `POST /api/v1/jobs/start` | confirm_motion, confirm_laser_on |
| `job.pause_cancel` | `supported` | `job_prepare` | `beambench-cli job pause --json; beambench-cli job cancel --json` | `POST /api/v1/jobs/cancel` |  |
| `job.resume` | `supported` | `hardware_laser` | `beambench-cli job resume --confirm-motion --confirm-laser-on --json` | `POST /api/v1/jobs/resume` | confirm_motion, confirm_laser_on |
| `profiles.manage` | `supported` | `machine_config` | `beambench-cli profile list --json; beambench-cli profile show <profile> --json; beambench-cli profile create --name <name> --json; beambench-cli profile update <profile> --name <name> --json; beambench-cli profile delete <profile> --json; beambench-cli profile activate <profile> --json` | `GET /api/v1/profiles` |  |
| `profiles.presets` | `supported` | `machine_config` | `beambench-cli profile presets --json; beambench-cli profile suggest --json; beambench-cli profile apply-preset <preset-id> --confirm-diff --json` | `GET /api/v1/profiles/presets` | confirm_diff |
| `camera.overlay_frame` | `supported` | `observe` | `beambench-cli camera overlay render --frame-id <id> --json` | `POST /api/v1/camera/overlay/render` |  |
| `camera.overlay` | `supported` | `observe` | `beambench-cli camera doctor --json; beambench-cli camera list --json; beambench-cli camera state --json; beambench-cli camera capture --camera <camera-id> --json; beambench-cli camera stream --frames 10 --json; beambench-cli camera overlay render --view fit --json; beambench-cli camera overlay show --json; beambench-cli camera overlay hide --json; beambench-cli camera overlay opacity 0.45 --json; beambench-cli camera overlay fit-to-bed --json; beambench-cli camera overlay discard --json; beambench-cli camera overlay save-alignment --json; beambench-cli camera overlay set-transform --x 0 --y 0 --scale 1 --rotation-deg 0 --json; beambench-cli camera overlay nudge --dx 1 --dy 0 --json; beambench-cli camera overlay scale --factor 1.1 --json; beambench-cli camera overlay rotate --deg 90 --json` | `GET /api/v1/camera/state` |  |
| `materials.manage` | `supported` | `machine_config` | `beambench-cli material list --json; beambench-cli material add --name <name> --material <material> --speed <rate> --power <percent> --passes <passes> --json; beambench-cli material remove <id> --json` | `GET /api/v1/materials` |  |
| `macros.manage` | `supported` | `machine_config` | `beambench-cli macro list --json; beambench-cli macro add --name <name> --description <description> --commands <commands> --json; beambench-cli macro remove <id> --json` | `GET /api/v1/macros` |  |
| `macros.run` | `supported` | `raw_gcode` | `beambench-cli macro run <id> --confirm-raw-gcode --json` | `POST /api/v1/macros/{id}/run` | confirm_raw_gcode |
| `art_library.manage` | `supported` | `mutate_project` | `beambench-cli art-library schema --json` | `POST /api/v1/workflows/art_library` |  |
| `window.view_controls` | `supported` | `observe` | `beambench-cli desktop run workspace_state --json; beambench-cli desktop run workspace_action --input <plan.json> --json` | `POST /api/v1/desktop/run` |  |
| `view.canvas_controls` | `supported` | `observe` | `beambench-cli desktop run workspace_state --json; beambench-cli desktop run workspace_view --input <plan.json> --json` | `POST /api/v1/desktop/run` |  |
| `help.menu` | `supported` | `observe` | `beambench-cli desktop run workspace_state --json` | `POST /api/v1/desktop/run` |  |

## Regeneration

Regenerate this checked-in guide with:

```bash
cargo run -p beambench-cli -- agent guide --markdown > docs/AI_AGENT_WORK_SURFACE.md
```
