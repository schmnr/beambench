// Cross-check the native timeline against the real desktop implementation in Rust tests.
import { buildTimeline } from '../../../tauri-app/src/canvas/previewTimeline';
globalThis.previewSegments = input => JSON.stringify(buildTimeline(JSON.parse(input), []).segments);
