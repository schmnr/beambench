# JCZ LMC reference transcripts

These files pin Beam Bench's JCZ LMC galvo backend against the MIT-licensed
MeerK40t galvo controller at commit
`76106c5bc54e4a33c9248e9916a0e3009b5bbf5d`
(<https://github.com/meerk40t/meerk40t>, Copyright (c) 2021 meerk40t).

Each `.txt` file is what that controller sends for one fixed job. A line is
either a write (`W`, 12 bytes for a single command or 3072 bytes for a list
packet, in hex) or the eight-byte reply that was returned (`R`).
`correction_table.txt` keeps the first and last lines and a SHA-256 digest of
the whole upload, because the full transcript is more than four thousand
lines.

## How they were made

`generate.py` imports the reference's `controller.py` unmodified, gives it a
settings object holding the reference's own defaults, and replaces its USB
connection with a recorder that answers every read with "ready, not busy".
No USB library and no hardware are involved.

```text
python3 -I generate.py <package dir> <output dir>
```

`<package dir>` must contain `meerk40t/balormk/controller.py`,
`mock_connection.py` and `usb_connection.py` from the commit above, with empty
`__init__.py` files beside them. The reference's firmware loader for
compatible boards is not needed, was not used and is not part of Beam Bench.

## What they prove, and what they do not

`crates/beambench-galvo/tests/jcz_golden.rs` runs the same jobs through the
Rust session against the same kind of recorder and compares the transcripts
line by line. A match means the byte encoding, the order of commands inside
a list and the order of exchanges with the board are the reference's.

They do not show how a physical board behaves. The backend has not been run
on a real machine.
