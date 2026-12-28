import { describe, expect, it } from 'vitest';
import { compareReport, attachment, importEvents, supportReport, type Attachment } from './laserEvidence';

const sample: Attachment = {
  source: 'usbpcap', share: [],
  trace: { count: 1, bytes: 44, inbound: 0, elapsed: 0,
    samples: [{ endpoint: 4, ms: 0, length: 44, preview: 'aabb' }] },
};

describe('laser evidence', () => {
  it('accepts only relative times, directions and lengths', () => {
    const trace = importEvents('ms,direction,length\r\n0,out,20\r\n12,in,40\r\n');
    expect(trace).toMatchObject({ bytes: 60, elapsed: 12, count: 2, inbound: 1 });
    expect(attachment({ source: 'csv', trace, share: [] })?.samples[1].direction).toBe('in');
  });
  it.each(['ms,direction,length,secret\n0,in,12,abc', 'ms,direction,length\n-1,out,1',
    'ms,direction,length\n12,out,1\n10,in,10', 'ms,direction,length\n1,host,2',
    'ms,direction,length\n120001,out,1', 'ms,direction,length\n0,in,0'])('rejects invalid input %s', (value) => {
    expect(() => importEvents(value)).toThrow();
  });
  it('never serializes local previews without selection', () => {
    const unselected = JSON.stringify(supportReport({ idle: sample }, null, false));
    expect(unselected).not.toContain('aabb');
    expect(unselected).not.toContain('preview');
    expect(attachment({ ...sample, share: [0] })?.samples[0].prefixHex).toBe('aabb');
    expect(attachment({ ...sample, source: 'csv', share: [0] })?.samples[0].prefixHex).toBeUndefined();
  });
  it('counts actual responses separately from attempts, even when a failure has a diagnostic message', () => {
    const outcomes = ['open_failed', 'silent', 'unreadable_bytes', 'unrecognized_reply', 'recognized'] as const;
    const steps = outcomes.map(outcome => ({ outcome, baud: 115200, sent: '?', reply_hex: '', reply_printable: 'private' }));
    const triage = {
      tier: 'unknown_protocol' as const, summary_code: 'test', probe_transcript: steps,
      diff: { usb_devices: [], serial_ports: [], cameras: [], network_interfaces: [], unchanged_count: 0 },
    };
    const report = supportReport({}, triage, false);
    expect(report).toMatchObject({ serialChecks: 5, serialResponses: 3 });
    expect(JSON.stringify(report)).not.toContain('private');
    expect(supportReport({}, { ...triage, probe_transcript: steps.slice(0, 2) }, false))
      .toMatchObject({ serialChecks: 2, serialResponses: 0, serialOpenFailures: 1, serialSilent: 1 });
  });

  it('does not promote self-reports to verified support', () => {
    const r = supportReport({ validation: 'statusMatches', previous: 'R-1' }, null, true);
    expect(r).toMatchObject({ transport: 'network', priorReport: 'R-1', verifiedSupport: false });
    expect(r.missing).toContain('controller');
  });
});

it('checks a previous fingerprint without importing earlier notes or treating a generic bridge as unique', () => {
  const fingerprint = { transport: 'raw_usb' as const, key: 'usb:1234:0040', vendor_id: 4660, product_id: 64, generic_bridge: false };
  const report = JSON.stringify({ source_context: { feature: 'machine_onboarding' }, bundle: { recent_logs: [
    { target: 'machine_onboarding', message: JSON.stringify({ kind: 'triage', fingerprint }) },
  ] } });
  const current = {
    fingerprint, tier: 'unknown_protocol' as const, summary_code: 'unknown', probe_transcript: [],
    diff: { usb_devices: [], network_interfaces: [], serial_ports: [], cameras: [], unchanged_count: 0 },
  };
  expect(compareReport(report, current)).toBe('same');
  expect(compareReport(report, null)).toBe('insufficient');
  expect(compareReport(report, { ...current, fingerprint: { ...fingerprint, generic_bridge: true } })).toBe('insufficient');
  expect(compareReport(report, { ...current, fingerprint: { ...fingerprint, vendor_id: 9 } })).toBe('different');
  expect(() => compareReport('{}', current)).toThrow();
});

it.each(['file', 'bluetooth', 'serial', 'network'] as const)('labels %s observations and strips previews', (source) => {
  const item = JSON.parse(JSON.stringify(attachment({ ...sample, source, share: [0] })));
  expect(item.samples[0]).not.toHaveProperty('prefixHex');
  if (source === 'file' || source === 'bluetooth') {
    expect(item).not.toHaveProperty('totalBytes');
    expect(item.samples[0]).not.toHaveProperty('direction');
    expect(item.samples[0]).toHaveProperty(source === 'file' ? 'fileBytes' : 'connected');
  } else {
    expect(item.samples[0].direction).toBe('out');
    expect(item.measure).toBe(source === 'serial' ? 'requested bytes' : 'network event bytes');
  }
});
