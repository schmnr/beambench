# Running Beam Bench in the background

Choose a host on the computer that owns the project and laser. A host has its own
in-memory project, selection and connection. Starting another one does not attach
to a document already open elsewhere. To work on that document, turn on the
existing desktop's Local API instead.

| Start in a terminal | What it provides | What it needs |
| --- | --- | --- |
| `beambench-cli host serve` | Project editing, file rendering, machine control, direct tools and calculations | CLI only. Works without a graphical login. |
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
Neither mode changes saved API preferences.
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
extra commands in `desktop_only`. Use `actions validate` to check a particular
request against the current permissions. An operation can still need a
driver, camera, printer or other system service.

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
bounds. It has no open dialogs or enabled menu items. Use `design describe`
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

## What still uses a workspace

The following groups cover the extra commands in a standard workspace build.
The direct tools in the last column work without a workspace.

| Task | Requires a desktop or hidden workspace | Direct tools on the lightweight host |
| --- | --- | --- |
| Interactive editing | `workspace_action`, `workspace_dialog`, `workspace_discard`, `workspace_canvas`, `workspace_view`, `workspace_measure`, `workspace_preview` | Edit with `design` and `project edit`, measure with `measure_artwork`, render with `design render`, and review a job with preflight. |
| Layout and saved UI choices | `workspace_status`, `workspace_preferences`, `workspace_layout`, `workspace_light`, `workspace_remote_mode` | Supply job options directly, use `set_bsl_work_light` for the current light and `remote_*` for remote control. |
| Live camera | `workspace_live_camera`, the exact canvas screenshot, native Mac webcam and BSL camera measurements on Mac | Use `camera doctor`, supported native cameras, network cameras or saved frames. |
| Window management | `workspace_window`, `request_window_attention`, `request_window_close`, `get_laser_window_number`, `open_laser_window` | A plain host has no window. |
| Local files and printing | `pick_artwork_export_path`, `pick_and_import_files`, `print_current_webview`, `reveal_feedback_report`, `backup_bsl_board` | Use `import_files`, direct export paths, `print_to_printer`, `save_feedback_report` and `backup_bsl_board_to`. |
| Device setup with file pickers | `onboarding_passive_usb`, `onboarding_payload`, `onboarding_save_payload`, `onboarding_settings` | Use `record_usb`, `record_transfers`, `save_recording` and `inspect_onboarding_settings`. |
| Guided first run | `workspace_first_use`, `workspace_first_use_status`, `workspace_first_use_report`, `workspace_first_use_finish` | Use job diagnostics and `first_use_console` for direct monitoring. |
| Advanced diagnostics | The `recording`, `correlate`, `bundle` and `archive` calculation tasks for parsing captures, matching events to transfers, building a report and packing evidence | Direct recording, event CSV analysis and report preview are available. |
| Old backups | `workspace_backups` includes snapshots stored by the desktop editor | Use `controller_backups` and `restore_controller_backup` for shared controller history. |
| App updates | `workspace_update_status`, `workspace_update`, `get_update_environment_blocker` | Install a matching CLI when updating the host. |

Developer builds with the `test-center` feature also support simulator queries
and `save_virtual_machine_report_to` on either host. The save dialog requires
a workspace.
