import * as tauri from '@tauri-apps/api/core';
import { useProjectStore } from '../../stores/projectStore';
import { describe, expect, it, vi } from 'vitest';

import {
  getClipboardArtworkBlobs,
  getNavigatorClipboardArtworkBlobs,
  pasteClipboardArtworkPayload,
  pasteClipboardArtworkFromEvent,
  isSupportedClipboardArtworkType,
} from '../systemClipboard';

vi.mock('@tauri-apps/api/core', async (importOriginal) => ({
  ...await importOriginal<typeof import('@tauri-apps/api/core')>(),
  invoke: vi.fn(),
}));

function makePasteEvent(clipboardData: Partial<DataTransfer>): ClipboardEvent {
  return { clipboardData } as ClipboardEvent;
}

describe('systemClipboard', () => {
  it('accepts raster and SVG artwork MIME types', () => {
    expect(isSupportedClipboardArtworkType('image/png')).toBe(true);
    expect(isSupportedClipboardArtworkType('image/jpeg')).toBe(true);
    expect(isSupportedClipboardArtworkType('image/svg+xml')).toBe(true);
    expect(isSupportedClipboardArtworkType('text/plain')).toBe(false);
  });

  it('extracts pasted image files from clipboard items', () => {
    const file = new File([new Uint8Array([1, 2, 3])], 'shot.png', { type: 'image/png' });
    const event = makePasteEvent({
      items: [
        {
          kind: 'file',
          type: 'image/png',
          getAsFile: () => file,
        } as DataTransferItem,
      ] as unknown as DataTransferItemList,
      files: [] as unknown as FileList,
      getData: () => '',
    });

    expect(getClipboardArtworkBlobs(event)).toEqual([
      {
        blob: file,
        filename: 'shot.png',
        mediaType: 'image/png',
      },
    ]);
  });

  it('infers artwork type from filename when the clipboard file has no MIME type', () => {
    const file = new File([new Uint8Array([1, 2, 3])], 'mark.svg', { type: '' });
    const event = makePasteEvent({
      items: [] as unknown as DataTransferItemList,
      files: [file] as unknown as FileList,
      getData: () => '',
    });

    expect(getClipboardArtworkBlobs(event)).toEqual([
      {
        blob: file,
        filename: 'mark.svg',
        mediaType: 'image/svg+xml',
      },
    ]);
  });

  it('falls back to SVG text when no file item is available', async () => {
    const event = makePasteEvent({
      items: [] as unknown as DataTransferItemList,
      files: [] as unknown as FileList,
      getData: (type: string) => (type === 'text/plain' ? '<svg viewBox="0 0 10 10" />' : ''),
    });

    const blobs = getClipboardArtworkBlobs(event);

    expect(blobs).toHaveLength(1);
    expect(blobs[0].filename).toBe('Clipboard Artwork.svg');
    expect(blobs[0].mediaType).toBe('image/svg+xml');
    expect(blobs[0].blob.size).toBeGreaterThan(0);
  });

  it('ignores non-artwork clipboard contents', () => {
    const event = makePasteEvent({
      items: [] as unknown as DataTransferItemList,
      files: [] as unknown as FileList,
      getData: () => 'plain text',
    });

    expect(getClipboardArtworkBlobs(event)).toEqual([]);
  });
});

describe('PDF clipboard', () => {
  it('recognizes a copied PDF file with no MIME type', () => {
    const file = new File(['%PDF-1.4'], 'drawing.PDF');
    const event = makePasteEvent({ files: [file] as unknown as FileList });
    expect(getClipboardArtworkBlobs(event)).toEqual([
      { blob: file, filename: file.name, mediaType: 'application/pdf' },
    ]);
  });

  it.each([true, false])('reads a native PDF hidden by the webview on a trusted paste (%s)', async (isTrusted) => {
    const invoke = vi.mocked(tauri.invoke).mockResolvedValue({
      dataBase64: 'JVBERi0=', filename: 'Artwork.pdf', mediaType: 'application/pdf',
    });
    const importFileData = vi.spyOn(useProjectStore.getState(), 'importFileData').mockResolvedValue();
    try {
      const event = { isTrusted, clipboardData: null } as ClipboardEvent;
      expect(await pasteClipboardArtworkFromEvent(event)).toBe(isTrusted);
      expect(invoke).toHaveBeenCalledTimes(isTrusted ? 1 : 0);
      expect(importFileData).toHaveBeenCalledTimes(isTrusted ? 1 : 0);
    } finally {
      importFileData.mockRestore();
      invoke.mockReset();
    }
  });

  it('ignores a synthesized image.png representation alongside a PDF item', () => {
    const pdf = new File(['%PDF-1.4'], 'design.pdf', { type: 'application/pdf' });
    const preview = new File(['preview'], 'image.png', { type: 'image/png' });
    const items = [pdf, preview].map((file) => ({
      kind: 'file', type: file.type, getAsFile: () => file,
    })) as unknown as DataTransferItemList;
    expect(getClipboardArtworkBlobs(makePasteEvent({ items })).map(({ filename }) => filename))
      .toEqual(['design.pdf']);
  });

  it('checks for a native PDF when both file lists include the same preview name', async () => {
    const files = [
      new File(['%PDF-1.4'], 'design.pdf', { type: 'application/pdf' }),
      new File(['preview'], 'image.png', { type: 'image/png' }),
    ];
    const items = files.map((file) => ({
      kind: 'file', type: file.type, getAsFile: () => new File([file], file.name, { type: file.type }),
    })) as unknown as DataTransferItemList;
    const event = {
      ...makePasteEvent({ items, files: files as unknown as FileList }),
      isTrusted: true, preventDefault: vi.fn(),
    } as ClipboardEvent;
    expect(getClipboardArtworkBlobs(event)).toHaveLength(2);
    const invoke = vi.mocked(tauri.invoke).mockResolvedValue({
      dataBase64: 'JVBERi0=', filename: 'Artwork.pdf', mediaType: 'application/pdf',
    });
    const importFileData = vi.spyOn(useProjectStore.getState(), 'importFileData').mockResolvedValue();
    try {
      expect(await pasteClipboardArtworkFromEvent(event)).toBe(true);
      expect(invoke).toHaveBeenCalledWith('read_clipboard_artwork', { pdfOnly: true });
      expect(importFileData).toHaveBeenCalledOnce();
    } finally {
      importFileData.mockRestore();
      invoke.mockReset();
    }
  });

  it('imports a hidden mixed file selection together, including a real image.png', async () => {
    const paths = ['/art/image.png', '/art/drawing.pdf'];
    const invoke = vi.mocked(tauri.invoke).mockResolvedValue({ paths });
    const importFilePaths = vi.spyOn(useProjectStore.getState(), 'importFilePaths').mockResolvedValue();
    try {
      const event = { isTrusted: true, clipboardData: null } as ClipboardEvent;
      expect(await pasteClipboardArtworkFromEvent(event)).toBe(true);
      expect(importFilePaths).toHaveBeenCalledWith(paths);
    } finally {
      importFilePaths.mockRestore();
      invoke.mockReset();
    }
  });

  it('drops unnamed previews while preserving distinct copied files', () => {
    const pdf = new File(['%PDF-1.4'], 'design.pdf', { type: 'application/pdf' });
    const preview = new File(['preview'], '', { type: 'image/png' });
    const image = new File(['image'], 'image.png', { type: 'image/png' });
    const event = makePasteEvent({ files: [preview, pdf, image] as unknown as FileList });
    expect(getClipboardArtworkBlobs(event).map(({ filename }) => filename)).toEqual(['design.pdf', 'image.png']);
  });

  it('prefers vector PDF to a preview of the same clipboard item', async () => {
    const getType = vi.fn(async (type: string) => new Blob(['%PDF-1.4'], { type }));
    vi.stubGlobal('navigator', { clipboard: { read: async () => [
      { types: ['image/png', 'application/pdf'], getType },
    ] } });
    try {
      const items = await getNavigatorClipboardArtworkBlobs();
      expect(items).toHaveLength(1);
      expect(items[0].filename).toBe('Clipboard Artwork.pdf');
      expect(getType).toHaveBeenCalledWith('application/pdf');
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('uses the normal page chooser and passes the requested paste position', async () => {
    const importFileData = vi.spyOn(useProjectStore.getState(), 'importFileData').mockResolvedValue();
    try {
      const point = { x: 9, y: 13 };
      await pasteClipboardArtworkPayload({
        dataBase64: 'JVBERi0=', filename: 'preview.png', mediaType: 'application/pdf',
      }, point);
      expect(importFileData).toHaveBeenCalledWith(
        [{ filename: 'Clipboard Artwork.pdf', dataBase64: 'JVBERi0=' }], undefined, point,
      );
    } finally {
      importFileData.mockRestore();
    }
  });
});
