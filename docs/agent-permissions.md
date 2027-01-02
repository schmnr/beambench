# Agent access

Open **Settings → Agent access**. Choose a level, check any individual changes and save.
Start with **Design** if you want help making artwork. Use **Setup** when you are beside
the machine and want help positioning it. The initial setting is **Read Only**.

**You are responsible for safe operation. Monitor the laser at all times.**
Full Control lets an agent move the machine and fire the laser without asking you.
It can also replace unsaved work, change the controller, access accounts and send
data. A command confirmation is a word the agent supplies itself. It does not
ask a person for approval.

| Level | What becomes available at this level |
| --- | --- |
| Read Only | Inspect the open project, selection, measurements, available commands, previews, reports and machine status. Check a proposed action without running it. |
| Design | Edit artwork and layers, open, save and close projects, export files, work with individual library items and control the workspace. Unsaved edits still prevent replacing a project. |
| Setup | Also manage materials, connect, disconnect, home manually, move, frame with the cutting beam off, test air assist, use cameras, unlock and set a work origin that does not write to the controller. |
| Full Control | All configurable actions. This includes firing during jobs or tests, starting the next part automatically, following the profile’s Home on connect setting, accepting reviewable warnings, and skipping command confirmations. Failed machine checks still stop the job. |

## Customize access

Each setting can **Use preset**, **Block**, use **Standard checks**, or **Allow**.
Standard checks apply any usual confirmation words. For actions without a confirmation
word they permit the action. Allow skips that setting’s words. Block wins even if the
agent supplies every word. Changing presets clears your individual changes. Use
**Show overrides only** to review them before saving.

An action can need several permissions. For example, allowing jobs alone cannot move
the machine or fire the laser. To allow a task with more care, enable each effect
with Standard checks. To prevent an effect, block it. Review related access to raw
instructions and custom machine profiles too.

| Area | What you control separately |
| --- | --- |
| Project | Edit artwork, open or save projects, export files, control the workspace, change artwork libraries, delete a whole library, discard unsaved changes |
| Saved data | Change app settings, reset preferences, manage recovery files, configure machines, delete profiles, manage materials, manage macros |
| Machine setup | Connect, home manually, home automatically, move, frame, test air assist, set the origin, use cameras, reset camera calibration, unlock |
| Jobs | Enable the cutting beam, start and control jobs, accept warnings, run tests, repeat parts, arm the pedal, adjust speed or power |
| Controller | Send raw instructions or run macros, change controller settings, upload files, erase data |
| Other computers and accounts | Use a saved host, transfer a project, use a connected library, start sign-in |
| Computer and privacy | Read the clipboard, replace the clipboard, record diagnostics, submit reports, open links, print on paper, install updates, request system access |

## What still needs attention

- **Stopping.** Emergency stop stays available at every level. A network client still
  needs the host token. Disarming the pedal and switching off repeat starts need no
  confirmation. Stopping repeats does not cancel a part already running.
- **Firing.** Only the operator can hold the manual fire button. A job, test or raw
  controller instruction can still fire if given permission. A positioning light can
  be used for framing. A frame that uses the cutting beam also needs laser access.
- **Custom commands.** Beam Bench checks common movement, beam, air, unlock, write
  and erase instructions before sending a macro. It cannot predict every vendor
  command or machine-specific script. Only trust raw instructions and machine
  configuration to agents you would let operate the laser.
- **Home on connect.** Setup skips the automatic move and reports how to home
  separately. Both homing permissions are needed for automatic homing. If either
  uses Standard checks, include `--confirm-motion` when connecting.
- **Unsaved work.** Opening another project, even to check a job, can replace the
  current one. Save first. With Standard checks, discarding edits, deleting a machine
  profile or an entire artwork library, clearing recovery data and resetting saved
  settings need `--confirm-destructive`. Removing an individual library item,
  material or macro uses its normal editing permission.
- **Backups.** The controller history covers supported GRBL settings and Ruida
  settings and rotary calibration. Restore on the matching profile. It is not a
  copy of the controller’s entire memory or a way to undo arbitrary instructions.
  Host history retains the ten latest snapshots per machine profile and backup type.
- **Human actions.** The agent can request sign-in, system access or a dialog.
  A person completes browser consent, operating system prompts and any dialog
  fields without direct controls. Physical observations, loading stock and
  checking the actual setup stay with the operator.
- **Where commands work.** A background host has its own open document and
  connection. A [hidden workspace](cli-background.md) supports the same
  commands as a visible desktop, including dialogs, live views and camera
  overlays. The lightweight host can use the host login’s clipboard and
  browser if available. Printing needs a configured printer.
  Each machine still needs the relevant hardware, drivers and supported commands.

## Where these settings apply

The running host checks every API client, including another Beam Bench desktop.
Standalone CLI tools use the preferences on the computer running the command.
The desktop API starts disabled. Enabling it is separate from enabling network
access. Extended network automation needs its own opt-in and authentication.
See [CLI and network setup](cli.md) and [remote host setup](remote-host.md).

A background host uses the saved settings for its operating system account.
For a different computer, use **Export permissions** and copy the file there.
The owner can provide that file with `host serve --permissions FILE` or
`host import-profile MACHINE.bbprofile --permissions FILE`. The file applies
to that invocation. Restart a background host to reload changes. Missing or
invalid saved preferences default to Read Only. An invalid explicit file
stops startup.

An agent can inspect the host with `beambench-cli agent permissions --json`.
Use `beambench-cli actions validate NAME --input FILE` to check a particular
request. Validation can check permission and input shape. Hardware readiness,
current selection and live checks still matter when the action runs.

The API cannot change its own access level. These preferences govern Beam Bench
operations. They do not isolate an agent that also has general access to your
computer. Protect the host’s settings, exported files, startup arguments and
token with operating system permissions.

## Local controller operations

The connected host uses its accepted socket to restrict Artisan and E3 status
probes, device transfers, the Lumos monitor and TopWisdom panel commands to
local clients. These operations remain local when network automation is enabled.
E3 timing preview and lens inspection use supplied data without a connection.

For `send_device_file`, omit `request.reviewed` to inspect the proposed transfer.
The returned revision binds the current job and destination. Reviewed Reno
USB transfers require upload access. A reviewed Lumos Wi-Fi transfer may
start output and also requires job, movement and laser access. Framing
requires frame access. Check `desktop validate` with the exact reviewed input.
Keep the returned monitor token and check the device before releasing a
monitor. A lost response is never a reason to repeat a transfer automatically.

Lumos resume requires job, movement and laser access. TopWisdom
`confirmed_zero` requires movement and controller access. The separate
GRBL `request_output_off` requests output shutdown and does not establish
that motion has stopped. Manual hold-to-fire stays in the operator interface.
