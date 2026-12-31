import { afterEach, expect, it, vi } from 'vitest';
import { Resource } from '@tauri-apps/api/core';
import { invoke } from '../invoke';
import { previewService } from '../previewService';

vi.mock('../invoke', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/core', async (original) => original<typeof import('@tauri-apps/api/core')>());

afterEach(() => {
  vi.restoreAllMocks();
  vi.mocked(invoke).mockReset();
});

it('uses only one call for an inline preview', async () => {
  const preview = { plan_id: 'compact' };
  vi.mocked(invoke).mockResolvedValueOnce(preview);
  expect(await previewService.generatePreview()).toBe(preview);
  expect(invoke).toHaveBeenCalledTimes(1);
});

it('reads a long preview by byte offset and preserves split UTF-8 and the final path', async () => {
  const close = vi.spyOn(Resource.prototype, 'close').mockResolvedValue();
  const preview = { plan_id: 'long', warnings: ['加工'], layers: [
    { vector_paths: [{ points: Array.from({ length: 80000 }, (_, x) => ({ x, y: 2 })) }] },
  ] };
  const bytes = new TextEncoder().encode(JSON.stringify(preview));
  const split = bytes.indexOf(0xe5) + 1;
  expect(bytes.length).toBeGreaterThan(1024 * 1024);
  vi.mocked(invoke)
    .mockResolvedValueOnce({ preview_resource: 7, size: bytes.length })
    .mockResolvedValueOnce(bytes.slice(0, split).buffer)
    .mockResolvedValueOnce(bytes.slice(split, 1024 * 1024).buffer)
    .mockResolvedValueOnce(bytes.slice(1024 * 1024).buffer);
  const result = await previewService.generatePreview();
  expect(result.warnings).toEqual(['加工']);
  const points = result.layers[0].vector_paths[0].points;
  expect(points[points.length - 1]).toEqual({ x: 79999, y: 2 });
  expect(invoke).toHaveBeenNthCalledWith(3, 'read_preview_chunk', { rid: 7, offset: split });
  expect(invoke).toHaveBeenNthCalledWith(4, 'read_preview_chunk', { rid: 7, offset: 1024 * 1024 });
  expect(close).toHaveBeenCalledOnce();
});

it.each([0, 7])('rejects an invalid chunk of %i bytes and releases the snapshot', async (length) => {
  const close = vi.spyOn(Resource.prototype, 'close').mockResolvedValue();
  vi.mocked(invoke).mockResolvedValueOnce({ preview_resource: 3, size: 5 })
    .mockResolvedValueOnce(new ArrayBuffer(length));
  await expect(previewService.generatePreview()).rejects.toThrow('Incomplete preview transfer');
  expect(close).toHaveBeenCalledOnce();
});

it('keeps the original transfer failure if the window already released the resource', async () => {
  const close = vi.spyOn(Resource.prototype, 'close').mockRejectedValue(new Error('missing resource'));
  vi.mocked(invoke).mockResolvedValueOnce({ preview_resource: 8, size: 42 })
    .mockRejectedValueOnce(new Error('preview unavailable'));
  await expect(previewService.generatePreview()).rejects.toThrow('preview unavailable');
  expect(close).toHaveBeenCalledOnce();
});

it('keeps a complete preview if cleanup races with window shutdown', async () => {
  vi.spyOn(Resource.prototype, 'close').mockRejectedValue(new Error('missing resource'));
  const bytes = new TextEncoder().encode(JSON.stringify({ plan_id: 'done' }));
  vi.mocked(invoke).mockResolvedValueOnce({ preview_resource: 4, size: bytes.length })
    .mockResolvedValueOnce(bytes.buffer);
  expect(await previewService.generatePreview()).toEqual({ plan_id: 'done' });
});
