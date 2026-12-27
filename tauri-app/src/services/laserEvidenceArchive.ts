/** Lossless local archive for recordings which exceed the interactive trace budget.
 * Never part of Evidence, the report, telemetry, or a network submission.
 */
export const archiveBytes = 32 * 1024 * 1024;
export const archiveCount = 24;
export const packedLimit = 15 * 1024 * 1024;
const maxRecording = 16 * 1024 * 1024;

export function inspectCapture(buffer: ArrayBuffer) {
  const view = new DataView(buffer);
  const u32 = (p: number) => view.getUint32(p, true);
  const u16 = (p: number) => view.getUint16(p, true);
  if (buffer.byteLength > maxRecording || buffer.byteLength < 24) throw Error('pcap');
  const magic = u32(0);
  if (magic === 0x0a0d0d0a) throw Error('pcapng');
  if (magic !== 0xa1b2c3d4 || u16(4) !== 2 || u16(6) !== 4) throw Error('pcap');
  const link = u32(20);
  if (![249, 189, 220].includes(link)) throw Error('USB only');
  let device: number | undefined, first: number | undefined;
  let packets = 0, inbound = 0, outbound = 0, last = 0;
  const commands = new Map<string, number>();
  const levels = new Set<number>();
  const liftCounts = new Set<number>();
  const outputs = new Set<number>();
  for (let p = 24; p < buffer.byteLength;) {
    if (p + 16 > buffer.byteLength) throw Error('packet');
    const n = u32(p + 8), h = p + 16, time = u32(p) * 1000000 + u32(p + 4);
    if (++packets > 350000 || n !== u32(p + 12) || h + n > buffer.byteLength ||
        u32(p + 4) >= 1000000) throw Error('packet');
    first = first === undefined ? time : Math.min(first, time);
    last = Math.max(last, time);
    p = h + n;
    const windows = link === 249;
    const header = windows ? u16(h) : link === 189 ? 48 : 64;
    if (header < 27 || header > n || n - header !== u32(h + (windows ? 23 : 36))) throw Error('transfer');
    const id = windows ? u32(h + 17) : u16(h + 12) * 256 + view.getUint8(h + 11);
    device ??= id;
    if (device !== id) throw Error('multiple devices');
    const endpoint = view.getUint8(h + (windows ? 21 : 10));
    const kind = view.getUint8(h + (windows ? 22 : 9));
    const length = n - header;
    // Allow zero-length Windows status packets (e.g. cancelled or timed-out URBs) and control packets.
    if (!length || (kind !== 3 && kind !== 1)) continue;
    if (windows && u32(h + 10) !== 0) throw Error('transfer');
    if (!windows && (view.getUint8(h + 15) || length !== u32(h + 32) ||
        view.getUint8(h + 8) !== (endpoint & 128 ? 67 : 83))) throw Error('incomplete');
    if (endpoint & 128) inbound++; else outbound++;
    // Observations only. Neither identify a machine nor authorize a command.
    const b = h + header;
    if (kind !== 3 || length < 20 || view.getUint16(b) !== 0xfeff ||
        view.getUint16(b + 2) !== length) continue;
    const op = view.getUint16(b + 6);
    if (endpoint === 136 && op === 0xaa05 && length >= 32 && outputs.size < 64)
      outputs.add(view.getUint32(b + 26));
    if (endpoint === 6 && (op & 0xff00) === 0xaa00) {
      const key = op.toString(16);
      commands.set(key, (commands.get(key) ?? 0) + 1);
      if (op === 0xaac8 && length === 20 && levels.size < 100) levels.add(view.getUint32(b + 10));
    }
    if (endpoint === 2 && op === 0x03a0 && length >= 36 && view.getUint8(b + 8) === 28 && liftCounts.size < 100)
      liftCounts.add(view.getUint32(b + 16));
  }
  if (!inbound && !outbound) throw Error('empty');
  return { packets, inbound, outbound, durationUs: last - first!, link,
    observed: { commands: Object.fromEntries(commands), lightCounts: [...levels],
      liftCounts: [...liftCounts], outputWords: [...outputs] } };
}

const calibrationFiles = ['calib.calib', 'ccd.cfg', 'hcalib.cfg', 'lcsparam.cor', 'lcsparam_red.cor',
  'lcsparam.cfg', 'lcsparam_red.cfg', 'uiparam.cfg'];
function isAllowedSettingsRole(role: string) {
  return calibrationFiles.includes(role) || (/^[^/\\]{1,128}\.cor$/.test(role) && !role.startsWith('.'));
}
export type FileKind = 'pcap' | 'project' | 'settings';
export type ArchiveItem = Awaited<ReturnType<typeof packFile>>;
export type EvidenceFile = Pick<File, 'name' | 'size' | 'arrayBuffer' | 'text'>;

export async function packBytes(buffer: ArrayBuffer) {
  const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', buffer));
  const sha256 = Array.from(hash, x => x.toString(16).padStart(2, '0')).join('');
  const stream = new Blob([buffer]).stream().pipeThrough(new CompressionStream('gzip'));
  const bytes = new Uint8Array(await new Response(stream).arrayBuffer());
  let encoded = '';
  // Chunks are a multiple of three so padding occurs only on the last one.
  for (let i = 0; i < bytes.length; i += 12288)
    encoded += btoa(String.fromCharCode(...bytes.subarray(i, i + 12288)));
  return { sha256, packedBytes: bytes.length, gzipBase64: encoded };
}

export async function packFile(file: EvidenceFile, kind: FileKind, pack = packBytes) {
  if (!file.size || file.size > (kind !== 'pcap' ? 2 * 1024 * 1024 : maxRecording)) throw Error('size');
  const buffer = await file.arrayBuffer();
  if (buffer.byteLength !== file.size) throw Error('changed');
  const role = kind === 'settings' ? file.name.toLowerCase() : undefined;
  if (kind === 'settings' && (!role || !isAllowedSettingsRole(role))) throw Error('settings');
  // Never bypass single-device checks by picking a capture as a project.
  if (kind !== 'pcap' && (/\.(pcap|cap|pcapng)$/i.test(file.name) ||
      (buffer.byteLength >= 4 && [0xa1b2c3d4, 0x0a0d0d0a].includes(new DataView(buffer).getUint32(0, true)))))
    throw Error('capture');
  const stats = kind === 'pcap' ? inspectCapture(buffer) : undefined;
  const { sha256, packedBytes, gzipBase64 } = await pack(buffer);
  return { sha256, stats, bytes: file.size, packedBytes, gzipBase64,
    kind, role, event: kind === 'pcap' ? 'unspecified' : kind, notes: '', projectHash: '' };
}

export async function addFiles(existing: ArchiveItem[], files: EvidenceFile[], kind: FileKind, localName?: (hash: string, name: string) => void, pack = packBytes) {
  const size = existing.reduce((n, x) => n + x.bytes, 0) + files.reduce((n, x) => n + x.size, 0);
  if (existing.length + files.length > archiveCount || size > archiveBytes) throw Error('size');
  const next = [...existing];
  let packed = existing.reduce((n, x) => n + x.packedBytes, 0);
  for (const file of files) {
    const item = await packFile(file, kind, pack);
    if (next.some(x => x.sha256 === item.sha256 && x.role === item.role)) continue;
    if (item.role && next.some(x => x.role === item.role)) throw Error('conflicting settings');
    packed += item.packedBytes;
    if (packed > packedLimit) throw Error('size');
    localName?.(item.sha256, file.name);
    next.push(item);
  }
  return next;
}
