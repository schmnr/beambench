# Offline lab

From this folder run `node build.cjs` after installing the UI dependencies.
The HTML file opens locally. The Node modules need no additional runtime packages.
Use `node dist/regression.cjs training.json [comparison.json] [--strict]`.
Strict mode returns a failure if any nonduplicate recording has unmatched frames,
an unexpected response, no pairs, or there is no independent test.
Use only locally authorized recordings. Do not publish owner data.

The simulator module exports read(bundle) and compare(training, comparison).
The returned model.predict(frame) takes an outbound frame and returns the
most frequent observed reply, or undefined. Never replay these frames to hardware.
A successful simulation provides no proof of physical behavior or safety.

## Sequence comparison

Pass --context with --strict to require exact contextual predictions and zero
unpaired transfers. Default strict mode still checks the most frequent reply.
model.predict(request, previousRequest) uses the immediately preceding paired
request only when all training observations for that sequence agree. Otherwise
it falls back to the most frequent reply. Check contextCount for sample support.
A single training example can overfit. The context score always excludes
unpaired transfers. Differences list up to 64 request/offset combinations,
including their bit masks. Shape and route mismatches remain failures.

For an in-memory development session use createSession(bundle).exchange(frame).
Keep the same session for successive requests. The input has direction 'out',
hex and the recorded endpoint or channel. An unknown request returns known false
and clears context. reset() starts a new independent sequence. No I/O occurs.

## Controller changes and job records

The study groups identical paired requests by route and reply size and shows
low-cardinality field changes in time order. Numeric candidates require carry
or borrow behavior. These are hypotheses. A candidate record needs a stable
two-byte prefix, a one-byte size at offset two and at least three copies in
a frame. Short packets are considered only after learning a compatible layout.
The optional plot shows two changing big-endian fields in raw units. Lines
connect successive samples and do not identify laser output or physical size.

## Driver specification

Choose Save driver specification after loading a transfer bundle, or run
`node regression.cjs bundle.json --spec > driver.md`. The report uses
one-based references into the private bundle. It lists response counts,
varying fields, timed events, candidate conversions and missing evidence.
It omits raw payloads. Keep both files private for review.

Identity checks compare up to 128 inbound frames per recording with model
names and selected USB identifiers. They do not select a driver. Layout
hints inspect the first 128 frames and list up to 16 hits per recording.
The specification tries up to eight single-frame gzip or zlib streams,
limited to 128 KiB compressed and 256 KiB expanded per stream. ZIP, XZ,
LZ4 and Zstandard signatures are hints only. No recursive extraction.
