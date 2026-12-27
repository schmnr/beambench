import { evidenceTool } from '../../../tauri-app/src/services/laserEvidenceTools';

// USB decoding and analysis are identical in both hosts. The embedded engine
// only needs text decoding, input bytes and the archive compressor from Rust.
globalThis.TextDecoder = class {
  constructor(private encoding = 'utf-8', private options = {}) {}
  decode(bytes) { return decodeTextBytes(bytes, this.encoding, !!this.options.fatal); }
};
globalThis.calculate = async (task, input) => {
  const result = await evidenceTool(task, JSON.parse(input), {
    file(name, encoded) {
      const bytes = decodeBase64(encoded);
      return {
        name, size: bytes.length,
        async arrayBuffer() { return bytes.buffer; },
        async text() { return new TextDecoder().decode(bytes); },
      };
    },
    async pack(buffer) { return packBytes(new Uint8Array(buffer)); },
  });
  return JSON.stringify(result);
};
