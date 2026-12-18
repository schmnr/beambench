// @vitest-environment node
import { expect, it } from 'vitest';
import { addFiles, inspectCapture, packFile } from './laserEvidenceArchive';

function capture(devices: number[]) {
  const buffer = new ArrayBuffer(24 + devices.length * 63);
  const v = new DataView(buffer);
  v.setUint32(0, 0xa1b2c3d4, true);
  v.setUint16(4, 2, true);
  v.setUint16(6, 4, true);
  v.setUint32(20, 249, true);
  devices.forEach((id, i) => {
    const p = 24 + i * 63;
    v.setUint32(p, i, true);
    v.setUint32(p + 8, 47, true);
    v.setUint32(p + 12, 47, true);
    v.setUint16(p + 16, 27, true);
    v.setUint32(p + 33, id, true);
    v.setUint8(p + 37, 6);
    v.setUint8(p + 38, 3);
    v.setUint32(p + 39, 20, true);
    v.setUint16(p + 43, 0xfeff);
    v.setUint16(p + 45, 20);
    v.setUint16(p + 49, 0xaac8);
    v.setUint32(p + 53, 60555);
  });
  return buffer;
}

it('retains long single-device recordings without the source filename', async () => {
  const data = capture(Array(9000).fill(7));
  const item = await packFile(new File([data], 'private-name.pcap'), 'pcap');
  expect(item.stats?.packets).toBe(9000);
  expect(item.stats?.observed.lightCounts).toEqual([60555]);
  expect(item.stats?.observed.commands).toEqual({ aac8: 9000 });
  expect(JSON.stringify(item)).not.toContain('private-name');
  const bytes = Uint8Array.from(atob(item.gzipBase64), x => x.charCodeAt(0));
  const raw = await new Response(new Blob([bytes]).stream().pipeThrough(new DecompressionStream('gzip'))).arrayBuffer();
  expect(raw.byteLength).toBe(data.byteLength);
  expect(new Uint8Array(raw).every((x, i) => x === new DataView(data).getUint8(i))).toBe(true);
});

it('rejects mixed devices, incomplete transfers and PCAP in the project picker', async () => {
  expect(() => inspectCapture(capture([1, 2]))).toThrow();
  expect(() => inspectCapture(capture([1]).slice(0, -1))).toThrow();
  const bad = capture([1]);
  new DataView(bad).setUint32(50, 1, true);
  expect(() => inspectCapture(bad)).toThrow();
  await expect(packFile(new File([capture([1, 2])], 'job'), 'project')).rejects.toThrow();
});

it('retains both calibration roles even when the lens files are identical', async () => {
  const files = ['lcsparam.cor', 'lcsparam_red.cor'].map(name => new File(['example'], name));
  const items = await addFiles([], files, 'settings');
  expect(items).toHaveLength(2);
  await expect(addFiles(items, [new File(['other'], 'lcsparam.cor')], 'settings')).rejects.toThrow();
  await expect(addFiles([], [new File(['unknown'], 'secret.cfg')], 'settings')).rejects.toThrow();
  await expect(addFiles([], Array(25).fill(files[0]), 'project')).rejects.toThrow();
});
