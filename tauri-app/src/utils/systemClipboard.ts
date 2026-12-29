import { invoke } from '@tauri-apps/api/core';
import type { Point2D } from '../types/project';
import { getDocumentGeneration } from '../stores/documentGeneration';
import { useProjectStore } from '../stores/projectStore';
import { useUiStore } from '../stores/uiStore';

const SUPPORTED_ARTWORK_MIME_TYPES = new Set([
  'application/pdf',
  'image/png',
  'image/jpeg',
  'image/jpg',
  'image/gif',
  'image/bmp',
  'image/webp',
  'image/tiff',
  'image/tif',
  'image/tga',
  'image/x-tga',
  'image/svg+xml',
]);

interface ClipboardArtworkBlob {
  blob: Blob;
  filename: string;
  mediaType: string;
}

interface ClipboardArtworkPayload {
  dataBase64: string;
  filename: string;
  mediaType: string;
}

export function isSupportedClipboardArtworkType(type: string | undefined | null): boolean {
  return Boolean(type && SUPPORTED_ARTWORK_MIME_TYPES.has(type.toLowerCase()));
}

function clipboardExtensionForType(type: string): string {
  switch (type.toLowerCase()) {
    case 'application/pdf':
      return 'pdf';
    case 'image/jpeg':
    case 'image/jpg':
      return 'jpg';
    case 'image/gif':
      return 'gif';
    case 'image/bmp':
      return 'bmp';
    case 'image/webp':
      return 'webp';
    case 'image/tiff':
    case 'image/tif':
      return 'tiff';
    case 'image/tga':
    case 'image/x-tga':
      return 'tga';
    case 'image/svg+xml':
      return 'svg';
    default:
      return 'png';
  }
}

function defaultClipboardFilename(mediaType: string, index: number): string {
  const suffix = index > 0 ? ` ${index + 1}` : '';
  return `Clipboard Artwork${suffix}.${clipboardExtensionForType(mediaType)}`;
}

function mediaTypeFromFilename(filename: string): string | null {
  if (!filename.includes('.')) return null;
  const ext = filename.split('.').pop()?.toLowerCase();
  switch (ext) {
    case 'pdf':
      return 'application/pdf';
    case 'png':
      return 'image/png';
    case 'jpg':
    case 'jpeg':
      return 'image/jpeg';
    case 'gif':
      return 'image/gif';
    case 'bmp':
      return 'image/bmp';
    case 'webp':
      return 'image/webp';
    case 'tif':
    case 'tiff':
      return 'image/tiff';
    case 'tga':
      return 'image/x-tga';
    case 'svg':
      return 'image/svg+xml';
    default:
      return null;
  }
}

function looksLikeSvg(text: string): boolean {
  const trimmed = text.trimStart();
  return trimmed.startsWith('<svg') || (trimmed.startsWith('<?xml') && trimmed.includes('<svg'));
}

function fileToArtworkBlob(file: File, index: number): ClipboardArtworkBlob | null {
  const mediaType = (!file.type || file.type === 'application/octet-stream')
    ? mediaTypeFromFilename(file.name) : file.type.toLowerCase();
  if (!mediaType || !isSupportedClipboardArtworkType(mediaType)) return null;
  return {
    blob: file,
    filename: file.name || defaultClipboardFilename(mediaType, index),
    mediaType,
  };
}

export function getClipboardArtworkBlobs(event: ClipboardEvent): ClipboardArtworkBlob[] {
  const data = event.clipboardData;
  if (!data) return [];

  const blobs: ClipboardArtworkBlob[] = [];
  const items = Array.from(data.items ?? []);
  for (const item of items) {
    if (item.kind !== 'file') continue;
    const file = item.getAsFile();
    if (!file) continue;
    const artwork = fileToArtworkBlob(file, blobs.length);
    if (artwork) blobs.push(artwork);
  }

  if (blobs.length === 0) {
    const files = Array.from(data.files ?? []);
    for (const file of files) {
      const artwork = fileToArtworkBlob(file, blobs.length);
      if (artwork) blobs.push(artwork);
    }
  }

  if (blobs.length === 0) {
    const svgText = data.getData('image/svg+xml') || data.getData('text/plain');
    if (svgText && looksLikeSvg(svgText)) {
      blobs.push({
        blob: new Blob([svgText], { type: 'image/svg+xml' }),
        filename: defaultClipboardFilename('image/svg+xml', 0),
        mediaType: 'image/svg+xml',
      });
    }
  }

  // A clipboard representation may get a synthetic image.png name.
  // Keep named files from an explicit mixed file selection.
  if (blobs.some((item) => item.mediaType === 'application/pdf')) {
    const files = Array.from(data.files ?? []);
    return blobs.filter(({ blob, mediaType }) => {
      if (mediaType === 'application/pdf' || !(blob instanceof File)) return true;
      if (!blob.name) return false;
      return blob.name !== 'image.png' || files.some((file) => file.name === blob.name);
    });
  }
  return blobs;
}

export async function getNavigatorClipboardArtworkBlobs(): Promise<ClipboardArtworkBlob[]> {
  if (!navigator.clipboard || typeof navigator.clipboard.read !== 'function') {
    return [];
  }

  const clipboardItems = await navigator.clipboard.read();
  const blobs: ClipboardArtworkBlob[] = [];
  for (const item of clipboardItems) {
    // One clipboard item can expose both editable artwork and a preview.
    const mediaType = item.types.find((type) => type.toLowerCase() === 'application/pdf')
      ?? item.types.find((type) => type.toLowerCase() === 'image/svg+xml')
      ?? item.types.find((type) => isSupportedClipboardArtworkType(type));
    if (!mediaType) continue;
    const blob = await item.getType(mediaType);
    blobs.push({
      blob,
      filename: defaultClipboardFilename(mediaType, blobs.length),
      mediaType,
    });
  }
  return blobs;
}

export function getSystemPasteWorldPosition(): Point2D {
  const ui = useUiStore.getState();
  return ui.cursorWorldPos ?? ui.viewportOffset;
}

export async function blobToBase64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(reader.error ?? new Error('Failed to read clipboard artwork'));
    reader.onload = () => {
      const result = reader.result;
      if (typeof result !== 'string') {
        reject(new Error('Failed to read clipboard artwork'));
        return;
      }
      const comma = result.indexOf(',');
      resolve(comma >= 0 ? result.slice(comma + 1) : result);
    };
    reader.readAsDataURL(blob);
  });
}

export async function pasteClipboardArtworkBlobs(
  blobs: ClipboardArtworkBlob[],
  drop: Point2D | null = getSystemPasteWorldPosition(),
): Promise<boolean> {
  if (blobs.length === 0) return false;

  const generation = getDocumentGeneration();
  for (let index = 0; index < blobs.length; index += 1) {
    const item = blobs[index];
    if (item.mediaType.toLowerCase() === 'application/pdf' && item.blob.size > 64 * 1024 * 1024) {
      throw new Error('PDF exceeds the 64 MiB import limit.');
    }
    const dataBase64 = await blobToBase64(item.blob);
    if (generation !== getDocumentGeneration()) return true;
    const itemDrop = drop ? { x: drop.x + index * 5, y: drop.y + index * 5 } : null;
    await pasteClipboardArtworkPayload({
      dataBase64,
      filename: item.filename,
      mediaType: item.mediaType,
    }, itemDrop);
  }
  return true;
}

export async function pasteClipboardArtworkPayload(
  artwork: ClipboardArtworkPayload | null | undefined,
  drop: Point2D | null = getSystemPasteWorldPosition(),
): Promise<boolean> {
  if (!artwork) return false;
  if (artwork.mediaType.toLowerCase() === 'application/pdf') {
    const filename = /\.pdf$/iu.test(artwork.filename) ? artwork.filename : 'Clipboard Artwork.pdf';
    await useProjectStore.getState().importFileData([{ filename, dataBase64: artwork.dataBase64 }], undefined, drop);
  } else {
    await useProjectStore.getState().importClipboardArtwork(artwork, drop);
  }
  return true;
}

export async function pasteClipboardArtworkFromEvent(event: ClipboardEvent): Promise<boolean> {
  const blobs = getClipboardArtworkBlobs(event);
  // The webview can hide a native PDF entirely or expose only a bitmap.
  // Only a real paste gesture should trigger an additional system read.
  const possiblePreview = blobs.length === 2 &&
    blobs.some((item) => item.mediaType === 'application/pdf') &&
    blobs.some((item) => item.mediaType === 'image/png' && item.filename === 'image.png');
  const checkNative = event.isTrusted && (possiblePreview || blobs.length === 0 ||
    (blobs.length === 1 && !['application/pdf', 'image/svg+xml'].includes(blobs[0].mediaType)));
  if (!blobs.length && !checkNative) return false;
  if (blobs.length) event.preventDefault();
  const drop = getSystemPasteWorldPosition();
  if (checkNative) {
    const generation = getDocumentGeneration();
    const pdf = await readNativeArtwork(true);
    if (generation !== getDocumentGeneration()) return true;
    if (pdf) return pasteNativeArtwork(pdf, drop);
    if (possiblePreview) {
      return pasteClipboardArtworkBlobs(blobs.filter((item) => item.mediaType === 'application/pdf'), drop);
    }
  }
  return pasteClipboardArtworkBlobs(blobs, drop);
}

type NativeArtwork = ClipboardArtworkPayload | { paths: string[] };

async function pasteNativeArtwork(artwork: NativeArtwork | null, drop: Point2D): Promise<boolean> {
  if (artwork && 'paths' in artwork) {
    await useProjectStore.getState().importFilePaths(artwork.paths);
    return true;
  }
  return pasteClipboardArtworkPayload(artwork, drop);
}

async function readNativeArtwork(pdfOnly = false): Promise<NativeArtwork | null> {
  try {
    return await invoke<NativeArtwork | null>('read_clipboard_artwork', { pdfOnly });
  } catch (error) {
    if (String(error).includes('PDF exceeds the 64 MiB import limit.')) throw error;
    return null;
  }
}

export async function pasteClipboardArtworkFromNative(): Promise<boolean> {
  const drop = getSystemPasteWorldPosition();
  const generation = getDocumentGeneration();
  const artwork = await readNativeArtwork();
  if (generation !== getDocumentGeneration()) return true;
  return pasteNativeArtwork(artwork, drop);
}

export async function pasteClipboardArtworkFromNavigator(): Promise<boolean> {
  const generation = getDocumentGeneration();
  const drop = getSystemPasteWorldPosition();
  let blobs: ClipboardArtworkBlob[];
  try {
    blobs = await getNavigatorClipboardArtworkBlobs();
  } catch {
    return false;
  }
  if (generation !== getDocumentGeneration()) return true;
  return pasteClipboardArtworkBlobs(blobs, drop);
}

export async function pasteClipboardArtworkFromSystem(): Promise<boolean> {
  return (await pasteClipboardArtworkFromNative()) || (await pasteClipboardArtworkFromNavigator());
}
