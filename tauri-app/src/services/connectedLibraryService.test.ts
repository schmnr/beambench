import { beforeEach, expect, it, vi } from 'vitest';
const mock = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock('./invoke', () => mock);
import {
  connectedLibraryService as service,
  inOrder,
  printcutcarveLibraryService,
  type LibraryFile,
} from './connectedLibraryService';
import { beginNewDocument } from '../stores/documentGeneration';
const file: LibraryFile = {
  id: 'saved-file',
  name: 'Artwork',
  mimeType: 'image/svg+xml',
  sizeBytes: 10,
  revision: `sha256:${'a'.repeat(64)}`,
  sourceTool: null,
  createdAt: '2026-10-24T12:00:00Z',
  collection: null,
};
beforeEach(() => {
  vi.resetAllMocks();
});
it('does not begin a download after the frontend document changed while obtaining its lease', async () => {
  let finish!: (epoch: number) => void;
  mock.invoke.mockReturnValue(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  const pending = service.insert(file, 'project', 'layer');
  beginNewDocument();
  finish(7);
  await expect(pending).rejects.toThrow('stale_document');
  expect(mock.invoke).toHaveBeenCalledTimes(1);
});
it('carries the native document lease through insertion', async () => {
  mock.invoke.mockResolvedValueOnce(7).mockResolvedValueOnce([]);
  await service.insert(file, 'project', 'layer');
  expect(mock.invoke).toHaveBeenLastCalledWith('connected_library_insert', {
    provider: 'craftgineer',
    file,
    projectId: 'project',
    layerId: 'layer',
    expectedEpoch: 7,
    requestId: expect.any(String),
    createLayer: null,
  });
});

it('keeps the user action identifier across an explicit retry and binds it to the provider', async () => {
  const requestId = crypto.randomUUID();
  mock.invoke.mockResolvedValue(7);
  await printcutcarveLibraryService.insert(file, 'project', 'layer', undefined, requestId);
  await printcutcarveLibraryService.insert(file, 'project', 'layer', undefined, requestId);
  const calls = mock.invoke.mock.calls.filter(
    ([command]) => command === 'connected_library_insert',
  );
  expect(calls).toHaveLength(2);
  expect(calls[0][1]).toMatchObject({ provider: 'printcutcarve', requestId });
  expect(calls[1][1]).toMatchObject({ provider: 'printcutcarve', requestId });
});

it('asks for a design search with the text, page and open pack', async () => {
  await printcutcarveLibraryService.search('otter');
  expect(mock.invoke).toHaveBeenLastCalledWith('connected_library_search', {
    provider: 'printcutcarve', q: 'otter', cursor: null, collection: null,
  });
  await printcutcarveLibraryService.search('otter', 'next', 'pack-one');
  expect(mock.invoke).toHaveBeenLastCalledWith('connected_library_search', {
    provider: 'printcutcarve', q: 'otter', cursor: 'next', collection: 'pack-one',
  });
});

it('puts files that cannot be inserted back where the website placed them', () => {
  const found = (id: string, matched: boolean) => ({ ...file, id, matched });
  const missing = (id: string, matched: boolean, position: number) => ({ id, name: id, reason: 'not_found', matched, position });
  const page = {
    accountId: 'buyer', matchCount: 3, nextCursor: null,
    files: [found('b', true), found('d', false)],
    unavailableFiles: [missing('c', true, 2), missing('a', true, 0), missing('e', false, 4)],
  };
  expect(inOrder(page).map((item) => [item.id, item.matched, 'reason' in item])).toEqual([
    ['a', true, true], ['b', true, false], ['c', true, true], ['d', false, false], ['e', false, true],
  ]);
  expect(inOrder({ ...page, files: [], unavailableFiles: [] })).toEqual([]);
});
