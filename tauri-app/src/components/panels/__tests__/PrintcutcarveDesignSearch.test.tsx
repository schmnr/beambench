import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import {
  printcutcarveLibraryService as service,
  type LibraryFile,
  type LibrarySearch,
} from '../../../services/connectedLibraryService';
import { usePrintcutcarveLibraryStore as store } from '../../../stores/connectedLibraryStore';
import { CraftgineerPanel } from '../CraftgineerPanel';

const project = vi.hoisted(() => ({ importConnectedLibraryFile: vi.fn() }));
vi.mock('../../../services/connectedLibraryService', async (original) => {
  const service = {
    status: vi.fn(), collections: vi.fn(), files: vi.fn(), search: vi.fn(),
    thumbnail: vi.fn(), openWebsite: vi.fn(), disconnect: vi.fn(),
  };
  return {
    ...(await original<typeof import('../../../services/connectedLibraryService')>()),
    connectedLibraryService: { status: vi.fn() },
    printcutcarveLibraryService: service,
    libraryService: () => service,
  };
});
vi.mock('../../../stores/projectStore', () => ({
  useProjectStore: Object.assign(() => true, { getState: () => project }),
}));

const signedIn = (search?: boolean, id = 'buyer') => ({
  account: { account: { id, displayName: 'Pack buyer' }, access: 'active' as const, capabilities: { search } },
  remembered: true,
  walletUnavailable: false,
});
const design = (name: string, pack = 'Woodland pack'): LibraryFile => ({
  id: name, name, mimeType: 'image/svg+xml', sizeBytes: 100, revision: `sha256:${'a'.repeat(64)}`,
  sourceTool: null, createdAt: '2026-12-24T12:00:00Z', collection: { id: pack, name: pack },
});
const found = (name: string, matched = true, pack?: string) => ({ ...design(name, pack), matched });
const pack = (name: string) => ({ id: name, name, slug: 'a-pack', fileCount: 2, preview: null });
const results = (files: LibrarySearch['files'], more: Partial<LibrarySearch> = {}): LibrarySearch => ({
  accountId: 'buyer', files, unavailableFiles: [], matchCount: files.filter((file) => file.matched).length, nextCursor: null, ...more,
});
const packs = (...names: string[]) => ({ accountId: 'buyer', collections: names.map(pack), nextCursor: null });

const wait = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const box = () => screen.getByRole('textbox');
const type = (value: string) => fireEvent.change(box(), { target: { value } });
/** Everything named on a card, in the order it is shown. */
const names = () => screen.getAllByTestId('library-item-name').map((node) => node.textContent);
async function open(status = signedIn(true)) {
  store.setState({ status, busy: false, error: null, nativeGeneration: -1 });
  render(<CraftgineerPanel provider="printcutcarve" />);
  await wait(300);
}
async function searchFor(text: string) {
  type(text);
  await wait(800);
  await wait(0);
}

beforeEach(() => {
  vi.resetAllMocks();
  vi.useFakeTimers();
  vi.stubGlobal('IntersectionObserver', class { observe() {} disconnect() {} });
  vi.mocked(service.status).mockResolvedValue(signedIn(true));
  vi.mocked(service.openWebsite).mockResolvedValue();
  vi.mocked(service.collections).mockImplementation(async (q) => (q ? packs() : packs('Woodland pack', 'Ocean pack')));
  vi.mocked(service.files).mockResolvedValue({ accountId: 'buyer', files: [design('Maple')], unavailableFiles: [], nextCursor: null });
  vi.mocked(service.search).mockResolvedValue(results([found('Otter')]));
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it('keeps searching pack names when the website does not offer design search', async () => {
  for (const search of [undefined, false]) {
    await open(signedIn(search));
    expect(box()).toHaveAccessibleName('Search your packs');
    type('wood');
    await wait(300);
    await wait(0);
    expect(service.collections).toHaveBeenLastCalledWith('wood');
    expect(service.search).not.toHaveBeenCalled();
    cleanup();
  }
});

it('browses packs while the box is empty', async () => {
  await open();
  expect(box()).toHaveAccessibleName('Search your designs');
  expect(names()).toEqual(['Woodland pack', 'Ocean pack']);
  expect(service.search).not.toHaveBeenCalled();
});

it('searches once typing stops, not on every letter', async () => {
  await open();
  for (const text of ['ott', 'otte', 'otter']) {
    type(text);
    await wait(700);
  }
  expect(service.search).not.toHaveBeenCalled();
  expect(names()).toEqual(['Woodland pack', 'Ocean pack']);
  await wait(100);
  await wait(0);
  expect(service.search).toHaveBeenCalledExactlyOnceWith('otter', null, null);
  type('otter ');
  await wait(2000);
  expect(service.search).toHaveBeenCalledOnce();
});

it('waits for Enter with one or two letters, and ignores an Enter that only picks a character', async () => {
  await open();
  type('ox');
  await wait(3000);
  expect(service.search).not.toHaveBeenCalled();
  fireEvent.keyDown(box(), { key: 'Enter', isComposing: true });
  // Safari's engine, which the Mac app uses, only marks it with this key code.
  fireEvent.keyDown(box(), { key: 'Enter', keyCode: 229 });
  await wait(0);
  expect(service.search).not.toHaveBeenCalled();
  fireEvent.keyDown(box(), { key: 'Enter' });
  await wait(0);
  expect(service.search).toHaveBeenCalledExactlyOnceWith('ox', null, null);
});

it('shows designs from every pack in the order the website sent them', async () => {
  vi.mocked(service.search).mockResolvedValue(results(
    [found('Zebra', true, 'Safari pack'), found('Ant', true, 'Bug pack'), found('Moose', false)],
    { unavailableFiles: [{ id: 'big', name: 'Big otter', reason: 'file_too_large', matched: true, position: 1 }] },
  ));
  await open();
  await searchFor('otter');
  expect(names()).toEqual(['Zebra', 'Big otter', 'Ant', 'Moose']);
  expect(screen.getAllByRole('heading').map((node) => node.textContent)).toEqual(['Best results for "otter"', 'More results']);
  expect(screen.getByText('Safari pack')).toBeInTheDocument();
  expect(screen.getByText('This file or its preview is too large to import. Open the pack on PrintCutCarve.')).toBeInTheDocument();
  fireEvent.click(screen.getAllByRole('button', { name: 'Insert' })[1]);
  await wait(0);
  expect(project.importConnectedLibraryFile).toHaveBeenCalledWith('printcutcarve', expect.objectContaining(design('Ant', 'Bug pack')));
});

it('says so when nothing matched', async () => {
  vi.mocked(service.search).mockResolvedValueOnce(results([found('Goat', false)]));
  await open();
  await searchFor('unicorn');
  expect(screen.getByRole('heading')).toHaveTextContent('Closest designs for "unicorn"');
  vi.mocked(service.search).mockResolvedValueOnce(results([]));
  await searchFor('unicorns');
  expect(screen.getByText('Nothing found for "unicorns".')).toBeInTheDocument();
  expect(screen.queryByText('Goat')).toBeNull();
});

it('lists up to four packs with that name above the designs, and comes back to the search', async () => {
  vi.mocked(service.collections).mockResolvedValue(packs('Otter 1', 'Otter 2', 'Otter 3', 'Otter 4', 'Otter 5'));
  await open();
  await searchFor('otter');
  expect(service.collections).toHaveBeenLastCalledWith('otter');
  expect(names()).toEqual(['Otter 1', 'Otter 2', 'Otter 3', 'Otter 4', 'Otter']);
  fireEvent.click(screen.getAllByRole('button', { name: 'Open' })[1]);
  await wait(0);
  expect(service.files).toHaveBeenLastCalledWith('', null, 'Otter 2');
  expect(box()).toHaveValue('');
  expect(names()).toEqual(['Maple']);
  fireEvent.click(screen.getByRole('button', { name: 'Back to packs' }));
  await wait(0);
  expect(box()).toHaveValue('otter');
  expect(names()).toEqual(['Otter 1', 'Otter 2', 'Otter 3', 'Otter 4', 'Otter']);
});

it('still shows the designs when the pack names cannot be looked up', async () => {
  await open();
  vi.mocked(service.collections).mockRejectedValue('service_unavailable');
  await searchFor('otter');
  expect(names()).toEqual(['Otter']);
  expect(screen.queryByRole('alert')).toBeNull();
});

it('searches only the open pack', async () => {
  await open();
  fireEvent.click(screen.getAllByRole('button', { name: 'Open' })[0]);
  await wait(0);
  vi.mocked(service.collections).mockClear();
  await searchFor('otter');
  expect(service.search).toHaveBeenCalledExactlyOnceWith('otter', null, 'Woodland pack');
  expect(service.collections).not.toHaveBeenCalled();
  expect(screen.getAllByText('Woodland pack')).toHaveLength(1);
});

it('adds more results to the group they belong to', async () => {
  vi.mocked(service.search)
    .mockResolvedValueOnce(results([found('First')], { nextCursor: 'page-2' }))
    .mockResolvedValueOnce(results([found('First'), found('Second'), found('Close', false)]));
  await open();
  await searchFor('otter');
  fireEvent.click(screen.getByRole('button', { name: 'Load more' }));
  await wait(0);
  expect(service.search).toHaveBeenLastCalledWith('otter', 'page-2', null);
  expect(names()).toEqual(['First', 'Second', 'Close']);
  expect(screen.getAllByRole('heading').map((node) => node.textContent)).toEqual(['Best results for "otter"', 'More results']);
  expect(screen.queryByRole('button', { name: 'Load more' })).toBeNull();
});

it('goes back to pack search when the website has turned design search off', async () => {
  await open();
  vi.mocked(service.search).mockRejectedValue('not_found');
  vi.mocked(service.collections).mockResolvedValue(packs('Otter pack'));
  await searchFor('otter');
  await wait(300);
  expect(names()).toEqual(['Otter pack']);
  expect(box()).toHaveAccessibleName('Search your packs');
  expect(box()).toHaveValue('otter');
  expect(screen.queryByRole('alert')).toBeNull();
  expect(service.search).toHaveBeenCalledOnce();
  vi.mocked(service.search).mockResolvedValue(results([found('Otter')]));
  act(() => store.setState({ status: signedIn(true) }));
  await wait(300);
  expect(screen.getByRole('heading')).toHaveTextContent('Best results for "otter"');
});

it('returns to the packs as soon as the box is cleared', async () => {
  await open();
  await searchFor('otter');
  type('');
  await wait(0);
  await wait(0);
  expect(names()).toEqual(['Woodland pack', 'Ocean pack']);
});

it('drops a slow answer to an earlier search or another account', async () => {
  let finish!: (page: LibrarySearch) => void;
  vi.mocked(service.search).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
  await open();
  await searchFor('slow');
  await searchFor('otter');
  await act(async () => finish(results([found('Private old design')])));
  expect(names()).toEqual(['Otter']);
  vi.mocked(service.collections).mockResolvedValue({ ...packs('Other pack'), accountId: 'other' });
  act(() => store.setState({ status: signedIn(true, 'other') }));
  expect(screen.queryByText('Otter')).toBeNull();
  await wait(300);
  expect(box()).toHaveValue('');
  expect(within(screen.getByRole('region')).getByText('Other pack')).toBeInTheDocument();
});

it('explains the limit when there have been too many searches', async () => {
  vi.mocked(service.search).mockRejectedValue('rate_limited');
  await open();
  await searchFor('otter');
  expect(screen.getByRole('alert')).toHaveTextContent('Too many requests. Wait a minute, then refresh.');
});
