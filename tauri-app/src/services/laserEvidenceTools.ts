// Shared by the desktop and the embedded lightweight evidence worker.
// All files come from the caller. Never read paths or submit a report here.
type Input = Record<string, unknown>;
function object(input: unknown): Input {
  if (!input || typeof input !== 'object' || Array.isArray(input)) throw new Error('Expected an input object.');
  return input as Input;
}
function requiredString(value: unknown) {
  if (typeof value !== 'string') throw new Error('Expected text.');
  return value;
}
interface EvidencePlatform {
  file(name: string, encoded: string): import('./laserEvidenceArchive').EvidenceFile;
  pack: typeof import('./laserEvidenceArchive').packBytes;
}

function file(data: Input, platform?: EvidencePlatform) {
  const name = requiredString(data.filename);
  const encoded = requiredString(data.base64);
  if (encoded.replace(/\s/g, '').length > Math.ceil(16 * 1024 * 1024 / 3) * 4) throw new Error('size');
  if (platform) return platform.file(name, encoded);
  const bytes = Uint8Array.from(atob(encoded), c => c.charCodeAt(0));
  return new File([bytes], name);
}

export async function evidenceTool(task: string, data: Input, platform?: EvidencePlatform) {
  switch (task) {
    case 'recording': return (await import('./laserEvidenceFrames')).readRecording(file(data, platform));
    case 'correlate': {
      const { correlate } = await import('./laserEvidenceCorrelation');
      return correlate(object(data.trace), (data.background ?? undefined) as Parameters<typeof correlate>[1]);
    }
    case 'bundle': {
      const { driverBundle } = await import('./laserEvidenceFrames');
      type Args = Parameters<typeof driverBundle>;
      const include = data.include ?? [];
      if (!Array.isArray(include) || include.some(key => !['idle', 'connect'].includes(key))) throw new Error('Invalid recording selection.');
      return driverBundle(object(data.evidence) as Args[0], object(data.dossier) as unknown as Args[1], (data.triage ?? null) as Args[2], data.network === true, include);
    }
    case 'archive': {
      const { addFiles } = await import('./laserEvidenceArchive');
      let packed: Parameters<typeof addFiles>[0] = [];
      if (!Array.isArray(data.files)) throw new Error('Supply files.');
      for (const item of data.files) {
        const info = object(item);
        const kind = info.kind;
        if (kind !== 'pcap' && kind !== 'settings' && kind !== 'project') throw new Error('Invalid archive type.');
        packed = await addFiles(packed, [file(info, platform)], kind, undefined, platform?.pack);
      }
      return packed;
    }
    default: throw new Error('Unknown evidence calculation.');
  }
}
