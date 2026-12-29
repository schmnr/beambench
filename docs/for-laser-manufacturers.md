# Machine Profiles for Laser Manufacturers

Beam Bench welcomes machine profiles directly from laser manufacturers and
hardware partners. If your machine uses a controller family that Beam Bench
already drives, you can ship a complete machine profile as a **declarative JSON
entry** — with **zero Rust code changes** and **without waiting for a desktop
release**.

Reviewed declarative profiles are published through Beam Bench's
**Minisign-signed laser catalog** (`schema: 1`). Existing desktop installations
verify the catalog signature before loading it and automatically merge signed
declarative profiles into the machine preset picker.

> If your machine uses a proprietary or undocumented controller protocol that
> Beam Bench does not yet drive, a declarative profile alone cannot add a new
> protocol driver. Reach out via [Beam Bench Support](https://beambench.com/support)
> or open a discussion on GitHub to coordinate protocol documentation and
> adapter work.

## Why declarative profiles?

- **No Rust edits or desktop build required.** Provide a single validated JSON
  object describing your machine's workspace, controller family, speed/power
  limits, and safe optional G-code templates.
- **Delivered between releases.** Once reviewed and signed with the project's
  dedicated Minisign catalog key, Beam Bench downloads and verifies the updated
  catalog and exposes your machine profile right alongside built-in presets.
- **Fail-closed safety guarantees.** The signed catalog carries **data only**:
  it cannot execute arbitrary code, alter controller EEPROM settings, inject
  laser firing power, or mark a machine or controller as **Supported**.
- **Backward-compatible.** Entries are validated individually; a newer or
  malformed entry is skipped safely without affecting the rest of the catalog.

## JSON schema reference

Every field is strictly typed (`deny_unknown_fields`). Unknown keys cause an
entry to be rejected.

| Field | Type | Required | Rules & notes |
| --- | --- | --- | --- |
| `id` | `string` | Yes | Stable unique identifier: 1–64 ASCII characters matching `[a-z0-9_-]+` (for example, `"acme_diode_20w"`). Built-in preset IDs take precedence on collision. |
| `version` | `integer` | Yes | Profile revision (`>= 1`). Increment when changing defaults so existing owners can preview a diff before reapplying. |
| `name` | `string` | Yes | Display name shown in the preset picker (non-empty). |
| `manufacturer` | `string` | Yes | Manufacturer or brand name (non-empty). |
| `model` | `string` | Yes | Exact stock machine model (non-empty). Separate distinct frames, extension kits, or dual-source heads into distinct profiles. |
| `description` | `object` (`lang -> string`) | Yes | Localized short summary. English (`"en"`) is required and non-empty. |
| `advisory` | `object` (`lang -> string`) | No | Optional localized setup guidance (workspace, origin, verification steps, safety reminders). If present and non-empty, `"en"` is required. |
| `controller_family` | `string` | Yes | Must match a Beam Bench firmware type: `"grbl"`, `"marlin"`, `"smoothieware"`, `"ruida"`, `"jcz"`, `"bsl"`, `"xtool_d1"`, `"xtool_v2"`, `"xtool_m1"`, `"laser_pecker"`, `"lihuiyu"`, or `"aliencell_wifi"`. |
| `requires_module_check` | `boolean` | No | Set `true` for Aliencell Wi-Fi presets that require a live module check. The preset ID, rear-left origin and work area must match a supported configuration. Older apps skip this entry and keep reading the other profiles. |
| `default_baud_rate` | `integer` | Yes | Serial baud rate (`<= 10000000`). Must be `> 0` for serial controllers (`grbl`, `marlin`, `smoothieware`, `xtool_d1`, `xtool_m1`, `laser_pecker`). May be `0` for network or direct-USB controllers (`ruida`, `jcz`, `bsl`, `xtool_v2`, `lihuiyu`, `aliencell_wifi`). |
| `bed_width_mm` | `number` | Yes | Effective X work area in mm (finite, `> 0.0`, `<= 10000.0`). |
| `bed_height_mm` | `number` | Yes | Effective Y work area in mm (finite, `> 0.0`, `<= 10000.0`). |
| `max_speed_mm_min` | `number` | Yes | Upper travel/marking speed limit in mm/min (finite, `> 0.0`, `<= 1000000.0`). |
| `max_power_percent` | `number` | Yes | Maximum allowed power percentage (finite, `> 0.0`, `<= 100.0`). Values above `100.0` are always rejected. |
| `s_value_max` | `integer` | Yes | Controller power scale maximum (`<= 1000000`). Must be `>= 1` for G-code controllers; may be `0` for network/direct-USB controllers (`ruida`, `jcz`, `bsl`, `xtool_v2`, `lihuiyu`, `aliencell_wifi`). |
| `homing_enabled` | `boolean` | No | Default `false`. Set `true` only when limit switches and homing are factory-fitted on the stock model. |
| `origin` | `string` | Yes | Workspace coordinate origin matching Beam Bench's `WorkspaceOrigin`: `"bottom_left"` (front-left), `"top_left"` (rear-left), or `"top_right"` (rear-right). The aliases `"front_left"`, `"rear_left"`, and `"rear_right"` are also accepted. |
| `preferred_default_origin` | `string \| null` | No | Optional default origin recommended for the machine; same valid values as `origin`. |
| `use_constant_power` | `boolean` | No | Default `false`. Set `true` if the controller requires constant power (`M3`) instead of dynamic power (`M4`). |
| `emit_s_every_g1` | `boolean` | No | Default `false`. Set `true` for controllers (such as Smoothieware) that expect an `S` word on every cutting move. |
| `use_g0_for_overscan` | `boolean` | No | Default `false`. Set `true` to use `G0` for raster overscan moves when supported cleanly by the firmware. |
| `transfer_mode` | `string \| null` | No | Optional G-code streaming mode: `"buffered"` (default) or `"synchronous"` (one line per acknowledgement). |
| `gcode` | `object` | No | Safe optional G-code templates: `air_assist_on`, `air_assist_off`, `air_assist_on_delay_ms` (`0..=60000`), `job_header`, `job_footer`. Both air-assist commands must be set together or left empty; delay must be `0` when air-assist commands are empty. |
| `source_capabilities` | `object \| null` | No | Optional laser-source metadata: `source_kind` (`"diode"`, `"co2"`, `"fiber"`, `"mopa"`, `"uv"`, or `"ir"`), plus optional positive `frequency_min_khz` and `frequency_max_khz` (`min <= max`). |
| `evidence` | `object` | Yes | Provenance record: `level` (`"documentation_based"` or `"community_tested"` — never `"supported"`), optional `tested_operations` (`string[]`), optional `sources` (`string[]`), and optional `firmware_scope` (`string`). |

## Copy-paste examples

### Minimal GRBL diode laser

```json
{
  "id": "example_grbl_diode_20w",
  "version": 1,
  "name": "Example Diode 20W",
  "manufacturer": "Example Laser Co.",
  "model": "Diode 20W",
  "description": {
    "en": "Documentation-based GRBL 1.1 USB profile. Physical testing pending."
  },
  "advisory": {
    "en": "400 x 400 mm, front-left origin, S1000, USB 115200 baud. Verify $30 and laser mode $32=1 before running a job."
  },
  "controller_family": "grbl",
  "default_baud_rate": 115200,
  "bed_width_mm": 400.0,
  "bed_height_mm": 400.0,
  "max_speed_mm_min": 12000.0,
  "max_power_percent": 100.0,
  "s_value_max": 1000,
  "homing_enabled": false,
  "origin": "bottom_left",
  "preferred_default_origin": "bottom_left",
  "use_constant_power": false,
  "emit_s_every_g1": false,
  "use_g0_for_overscan": true,
  "transfer_mode": "buffered",
  "gcode": {
    "air_assist_on": "M8",
    "air_assist_off": "M9",
    "air_assist_on_delay_ms": 250,
    "job_header": "G21\nG90",
    "job_footer": "M5\nG0 X0 Y0 F3000"
  },
  "source_capabilities": {
    "source_kind": "diode"
  },
  "evidence": {
    "level": "documentation_based",
    "sources": [
      "https://example.invalid/manuals/diode-20w"
    ],
    "firmware_scope": "GRBL 1.1h stock USB firmware"
  }
}
```

### Minimal galvo laser (BSL / JCZ)

```json
{
  "id": "example_galvo_mopa_60w",
  "version": 1,
  "name": "Example Galvo MOPA 60W (150 x 150 mm)",
  "manufacturer": "Example Laser Co.",
  "model": "Galvo MOPA 60W",
  "description": {
    "en": "Documentation-based BSL galvo profile (150 x 150 mm lens). Physical testing pending."
  },
  "advisory": {
    "en": "150 x 150 mm field, rear-left origin. Import the factory lens correction file from the bundled controller software before marking."
  },
  "controller_family": "bsl",
  "default_baud_rate": 0,
  "bed_width_mm": 150.0,
  "bed_height_mm": 150.0,
  "max_speed_mm_min": 600000.0,
  "max_power_percent": 100.0,
  "s_value_max": 0,
  "homing_enabled": false,
  "origin": "top_left",
  "preferred_default_origin": "top_left",
  "source_capabilities": {
    "source_kind": "mopa",
    "frequency_min_khz": 1.0,
    "frequency_max_khz": 4000.0
  },
  "evidence": {
    "level": "documentation_based",
    "sources": [
      "https://example.invalid/manuals/galvo-mopa-60w"
    ],
    "firmware_scope": "BSL USB galvo board with 150 mm F-theta lens"
  }
}
```

## G-code safety allowlist

Declarative catalog profiles are **data only**: they must never rewrite
controller EEPROM settings, reset firmware, inject realtime control bytes, or
fire the laser. Every G-code field (`air_assist_on`, `air_assist_off`,
`job_header`, `job_footer`) is checked line by line before a profile can load:

- **Comments & blanks:** `;` end-of-line comments and blank lines are ignored.
- **Explicitly rejected:**
  - Any GRBL `$` command (`$0=`..`$999=`, `$$`, `$RST`, `$N`, `$H`, `$I`, etc.)
    because `$` commands mutate controller EEPROM or run unconfirmed machine
    actions.
  - EEPROM / controller reset M-codes (`M500`, `M501`, `M502`, `M997`, `M999`).
  - Any firing power: `M3`/`M4` without an explicit `S0`, `M3`/`M4` with
    `S != 0`, `G0`/`G1` with `S != 0`, or bare `S` words.
  - Non-printable or control bytes (for example, `0x18` soft-reset or `0x00`),
    non-ASCII command characters, and realtime single-character commands (`?`,
    `!`, `~`).
  - Any command outside the explicit allowlist below.
- **Allowlisted commands:**
  - Air assist & digital outputs: `M7`, `M8`, `M9`, `M62`–`M65` (with integer
    `P >= 0`), `M106` (optional integer `P >= 0` and `S` in `0..=255`, alone on
    its line), `M107` (optional integer `P >= 0`).
  - Dwell, units & positioning: `G4 P<0..=60000>`, `G20`, `G21`, `G90`, `G91`
    (mode-only `G20`/`G21`/`G90`/`G91` may appear together on one line).
  - Non-firing motion: `G0` and `G1` with `X`, `Y`, `Z`, `F > 0`, and optional
    `S0` only.
  - Safe laser/stepper mode commands: `M5` (optional `S0`), `M3 S0`, `M4 S0`,
    and benign controller/stepper mode codes `M16`, `M17`, `M18` (never with
    non-zero `S`).

If a stock machine genuinely requires a vendor-specific startup sequence outside
this allowlist (such as a proprietary dual-source switch command), it needs a
normal reviewed code entry rather than a catalog-only declarative profile.

## Validate locally with the CLI

Before submitting a profile, validate your standalone JSON file locally with the
Beam Bench CLI:

```sh
beambench laser-catalog validate-profile my-machine.json
```

For machine-readable output in CI or release tooling, pass `--json`:

```sh
beambench laser-catalog validate-profile my-machine.json --json
```

When testing a full catalog file locally, you can also check that every entry
parses cleanly and has no duplicate `declarative_profiles` IDs:

```sh
beambench laser-catalog check catalog.json
```

Both commands exit non-zero and report the exact field and line number if any
schema, range, evidence, or G-code safety rule fails.

## Evidence levels and honest status

Beam Bench keeps machine-profile evidence honest and separate from controller
driver maturity:

- **`documentation_based`**: Settings are derived from manufacturer manuals,
  published specifications, or factory configuration references, and pass
  software validation. Physical Beam Bench testing is still pending.
- **`community_tested`**: A reviewed owner or manufacturer test report confirms
  the listed `tested_operations` on real hardware with Beam Bench (connection,
  laser-off jog and frame, small vector/raster job, pause/resume, cancel).
- **`supported` is never accepted in catalog profiles.** Signed catalog data
  cannot mark a machine or controller as Supported, and a `community_tested`
  profile does not automatically change a controller adapter's status in
  [controller compatibility](controller-compatibility.md).

## Submitting a profile (GPL-3.0-compatible workflow)

Beam Bench is licensed under **GPL-3.0-or-later**. Factual machine settings
(bed dimensions, baud rate, coordinate origin, power scale, and safe air-assist
commands) and your documentation links can be submitted in either of two ways:

1. **Pull request (recommended for teams on GitHub):** Open a pull request
   against the repository with your validated profile JSON, a short evidence
   record under `docs/machines/` (citing public specifications or test results),
   and confirmation that the submission may be distributed under
   GPL-3.0-or-later.
2. **Email via support (no GitHub account needed):** Send your validated profile
   JSON, specification links, and any test results through
   [Beam Bench Support](https://beambench.com/support).

Please **do not** attach proprietary firmware binaries, closed-source drivers,
or third-party calibration blobs — only factual parameters, public manual links,
and your own test observations.

See [Expanding the machine preset catalog](machine-presets.md) for the full
owner validation checklist and evidence-record format.
