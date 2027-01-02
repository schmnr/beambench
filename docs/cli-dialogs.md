# Working with dialogs from the CLI

An agent can use the desktop, a [hidden workspace](cli-background.md) or a direct command.
For example, to import page 3, use `beambench-cli import pdf drawing.pdf --layer LAYER_ID --page 3`.
For several files, use `project import-files --layer LAYER_ID --pdf-pages 3,0,2 front.pdf logo.svg back.pdf`.
Page numbers start at 1. In a batch, 0 leaves the choice unset for that file.

## Work through the desktop

1. Run `beambench-cli actions run workspace_state --json`. Look for an enabled
   action. If a dialog is already open, inspect `dialog` first.
2. To open a window, send `workspace_action` its action name, current project ID
   and current selection. Read the state again after the window appears.
3. Use the returned `dialog.id`. The dialog lists its current commands, editable
   fields, available choices and related direct operations. The list changes
   as you work. Validate a command to check the owner's permissions.
4. Check the result before continuing. Re-read the state after a preview,
   file load or machine operation. An ID stops working when its dialog closes
   or another prompt takes focus.

Array and offset commands open the Properties panel. Check
`modifier_properties.kind`, `object_ids` and `workflow` in the state response.
The `dialog` field can stay null. For example, search `agent commands circular-array`
to find the batch plan and direct vector edit for a circular array.
When the state reports `busy_reason` as `refresh`, wait `retry_after_ms`
and check again before using object counts or selection. The CLI polls
read-only state for up to two seconds while a refresh is pending.

For example, with a document open and no selection, replace the example IDs
with the values from the running workspace.

```sh
printf '%s\n' '{"action":"tools.barcode","project_id":"PROJECT_ID","selected_ids":[]}' |
  beambench-cli actions run workspace_action --input - --json
beambench-cli actions run workspace_state --json
printf '%s\n' '{"id":"barcode-dialog-1","command":"change","field":"data","value":"Part 42"}' |
  beambench-cli actions run workspace_dialog --input - --json
printf '%s\n' '{"id":"barcode-dialog-1","command":"apply"}' |
  beambench-cli actions validate workspace_dialog --input - --json
```

Validation checks the request and permissions. Use `actions run` to apply it.
A successful command can still return a form error. Check `fields.errorText`, `fields.error` and warnings before using a result.
The desktop checks the current ID and available buttons when it runs. Use
`close` to cancel where offered. A close does not undo a change already applied
or saved automatically.

## What an agent can finish

| Window | What the agent can do |
| --- | --- |
| PDF and import review | Choose a page, select supported devices from a file, review material presets or imported galvo settings and accept the import. |
| Artwork and layers | Count and remove duplicates, show or fit out-of-bounds artwork, dock in four directions, switch or rename layers, change cut order and resize slots. Use project editing commands for the full layer and cut settings. |
| Images and preview | Apply automatic image adjustments, presets and raster modes, select a tracing rectangle in pixels, pan, zoom and change preview shading, travel, progress, overscan and source display. Use `workspace_preview` for playback. |
| Text and codes | Create serial, date or CSV text, preview values, create spaced copies and configure barcode types, error correction, contact cards and Wi-Fi QR codes. CSV `current` starts at 0. The Wi-Fi password input is write-only in dialog state. The resulting QR code contains the credential. |
| Placement | Set Print and Cut targets and machine positions, select scaling, capture or enter Pin Point coordinates, remove points and create a boundary. Read the dialog's unit before entering coordinates. |
| Tests and materials | Choose a saved material with `presetId`, set fill angles with `angleCount` and `angleIncrement`, generate previews, save, load and delete named material tests and create test artwork. Test drafts can update the active profile. Use `quality-test` for full requests, export, frame and start. Use `cell_preset` or `layer_preset` below to prepare a material for saving. |
| Job checks | With the local Laser panel visible, open `laser.optimization` or `laser.preflight`. Apply suggested overscan or speed corrections. Check the job again before starting it through the job commands. |
| Camera and calibration | Add, remove and edit point coordinates such as `0.camera_x`, solve and save calibration, place and line up a camera pattern, and solve galvo field measurements from a photo or ruler. Use direct operations for controller-assisted alignment, resets, framing and marking. |
| Device setup | Navigate the settings tabs, review profiles, upload a Ruida job and change the saved galvo mirror distance through `profile configure` with `mirror_distance_mm`. Use the listed device operations for connection, controller changes and guided hardware tests. |
| Settings and files | Use `app.hotkeys` to edit shortcuts by command ID with conflict checks. An empty string restores the default. Change preferences, rename library items and inspect recovery choices. Use the direct library and recovery commands for destructive changes. |
| Diagnostics and support | Use `feedback.machine_request` to request a model or `feedback.machine_test` to document operator observations for a saved active machine. Prepare a report, open its privacy review, save it or submit it with the corresponding permission. Fields containing private report text are write-only. Use the direct report commands for a path or a complete structured request. |

## Check the result before acting

- For a material test, select a machine, open `laser.material_test` and use
  `change` with the fields listed in `editable`. The dialog lists saved
  materials in `fields.preset.presets` when available. Use `generate_preview`
  to read statistics, warnings and available cells without covering the form.
  Use `show_preview` to open playback. A change to the request invalidates
  the old preview. Generating a preview never starts a job.
- For a machine test report, use the saved active profile. Record only actual
  observations. For example, set `hardware_stop.status` to `not_run` for a
  check nobody performed. Use `review` to show the privacy preview on the
  desktop and `hide_review` to collapse it. The dialog reports whether the
  preview succeeded. Use `preview_feedback_report` with your own report input
  to read the full preview through the CLI. Sending a report is a separate
  operation and needs `--confirm-submit` under Standard checks.
- For file inputs such as `csvPath` and `photoPath`, supply an existing file.
  A remote host uses paths on that computer. To choose a different file,
  send another `change` with the new path.

## Use calculations directly

`workspace_assist` calculates without changing the machine or saving the
result. It works even when the corresponding dialog is closed. Both hosts include
the [offline diagnostic calculations](cli-background.md#offline-diagnostic-calculations),
including `recording`, `correlate`, `bundle` and `archive`.
Pass `task` and an `input` object. For example, a 10 mm move measured as 9 mm
with a current setting of 100 steps per millimetre gives 111.111 steps per millimetre.

```sh
printf '%s\n' '{"task":"list"}' | beambench-cli actions run workspace_assist --input - --json
printf '%s\n' '{"task":"grbl_calibrate","input":{"current":100,"requested":10,"measured":9}}' |
  beambench-cli actions run workspace_assist --input - --json
```

- `grbl_import` and `ruida_import` compare file text against the settings from
  `get_grbl_settings` or `read_ruida_settings`. Review the differences and
  skipped entries. Use `grbl_export` or `ruida_export` to prepare a settings document.
  `grbl_profile` prepares speed and power settings for a profile.
- `grbl_calibrate` takes steps per millimetre. `ruida_calibrate` takes micrometres
  per step. Check the result against the machine before writing it.
  `write_grbl_settings` accepts ordered `values` pairs of register number and
  numeric value. It backs up once before writing. A controller can accept part
  of a batch before failing. Read the settings again before retrying.
- `artwork_fit` returns a proposed move or scale. `bsl_alignment` checks a
  nine-point grid. `bsl_merge` combines a configuration report and setup draft.
  `layer_preset` and `cell_preset` prepare inputs for `save_material_preset`.
  Supply the material test dialog's `fields.cells` as `preview` with a zero-based
  `index` to choose a test cell.
- `recording`, `events`, `correlate`, `bundle` and `archive` work on supplied
  diagnostic data. Binary files are supplied as base64. The results can contain
  private project and device data. These calculations do not send a report.

## Where a person is still involved

The lightweight host has no windows. Use its `actions schema` and
[native workflows](cli-workflows.md) for available direct operations.
Some wizards use a series of direct operations instead of exposing every
screen. A desktop file picker, print sheet, sign-in page, keychain or OS
permission prompt can still need a person. Use a file path or printer name
where supported. An operator must make physical measurements, position
materials and operate physical buttons or switches.

Only the owner can change [Agent access](agent-permissions.md). Manual
hold-to-fire stays on the operator's screen. **You are responsible for
monitoring the laser at all times.** Full Control can fire during jobs and
tests without prompting you.
