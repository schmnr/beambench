import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { connectedLibraryService as service } from '../../../services/connectedLibraryService';
import { useConnectedLibraryStore as store } from '../../../stores/connectedLibraryStore';
import { CraftgineerPanel } from '../CraftgineerPanel';

vi.mock('../../../services/connectedLibraryService', () => {
  const service = { status: vi.fn(), files: vi.fn(), thumbnail: vi.fn(), openWebsite: vi.fn() };
  return {
    connectedLibraryService: service,
    printcutcarveLibraryService: { status: vi.fn() },
    libraryService: () => service,
  };
});
vi.mock('../../../stores/projectStore', () => ({ useProjectStore: () => false }));

beforeEach(() => {
  vi.resetAllMocks();
  window.localStorage.clear();
  store.setState({ status: null, busy: false, error: null });
});

it('offers a refresh after offline restoration without asking for another browser login', async () => {
  window.localStorage.setItem('beam-bench.craftgineer.remember', '1');
  vi.mocked(service.status)
    .mockRejectedValueOnce('service_unavailable')
    .mockResolvedValueOnce({
      account: { account: { id: 'one', displayName: 'Maker' }, access: 'active' },
      remembered: true,
      walletUnavailable: false,
    });
  render(<CraftgineerPanel connections />);
  expect((await screen.findByRole('alert')).textContent).toBe(
    'Craftgineer could not be reached. Check your connection and try again.',
  );
  fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  await waitFor(() => expect(store.getState().status?.remembered).toBe(true));
  expect(service.status).toHaveBeenNthCalledWith(1, true);
  expect(service.status).toHaveBeenNthCalledWith(2, true);
  expect(screen.queryByRole('alert')).toBeNull();
  expect(screen.getByRole('button', { name: 'Disconnect' })).toBeTruthy();
});

it('does not claim a session-only connection when wallet denial restored no account', async () => {
  vi.mocked(service.status).mockResolvedValue({ account: null, remembered: false, walletUnavailable: true });
  render(<CraftgineerPanel connections />);
  await waitFor(() => expect(store.getState().status?.walletUnavailable).toBe(true));
  expect(screen.queryByText(/Connected for this session only/)).toBeNull();
  expect(screen.getByRole('button', { name: 'Connect Craftgineer' })).toBeTruthy();
});

describe('CraftgineerPanel states (characterisation, Task 13)', () => {
  const initial = store.getState();
  const account = { account: { id: 'one', displayName: 'Maker' }, access: 'active' as const };
  const actions = () => ({
    connect: vi.fn().mockResolvedValue(undefined),
    disconnect: vi.fn().mockResolvedValue(undefined),
    cancel: vi.fn().mockResolvedValue(undefined),
    restore: vi.fn().mockResolvedValue(undefined),
    setRememberChoice: vi.fn(),
  });
  beforeEach(() => {
    vi.stubGlobal('IntersectionObserver', class { observe() {} disconnect() {} });
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    vi.useRealTimers();
    store.setState(initial, true);
  });

  it('signed out: disclosure, remember checkbox and Connect with the remembered choice', () => {
    const a = actions();
    store.setState({ ...a, status: { account: null, remembered: false, walletUnavailable: false }, rememberChoice: true });
    render(<CraftgineerPanel connections />);
    expect(screen.getByRole('region', { name: 'Craftgineer connection' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Craftgineer connection' })).toBeInTheDocument();
    const remember = screen.getByRole('checkbox', { name: 'Remember this account securely on this computer' });
    expect(remember).toBeChecked();
    fireEvent.click(remember);
    expect(a.setRememberChoice).toHaveBeenCalledWith(false);
    fireEvent.click(screen.getByRole('button', { name: 'Connect Craftgineer' }));
    expect(a.connect).toHaveBeenCalledWith(true);
    expect(screen.queryByRole('button', { name: 'Disconnect' })).toBeNull();
  });

  it('compact signed out shows the connect help instead of the disclosure', () => {
    store.setState({ ...actions(), status: { account: null, remembered: false, walletUnavailable: false } });
    render(<CraftgineerPanel connections compactConnection />);
    expect(screen.getByText('Connect your Craftgineer account to browse and insert your saved library files.')).toBeInTheDocument();
  });

  it('connecting: waiting status, Connect disabled and Cancel cancels', () => {
    const a = actions();
    store.setState({ ...a, status: { account: null, remembered: false, walletUnavailable: false }, busy: true, connecting: true });
    render(<CraftgineerPanel connections />);
    expect(screen.getByRole('status')).toHaveTextContent('Finish connecting in your browser. You can cancel here.');
    expect(screen.getByRole('button', { name: 'Connect Craftgineer' })).toBeDisabled();
    expect(screen.getByRole('checkbox')).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(a.cancel).toHaveBeenCalled();
  });

  it('signed in: account, remembered note, Disconnect and Browse library', () => {
    const a = actions();
    const onBrowseLibrary = vi.fn();
    store.setState({ ...a, status: { account, remembered: true, walletUnavailable: false } });
    render(<CraftgineerPanel connections onBrowseLibrary={onBrowseLibrary} />);
    expect(screen.getByText('Craftgineer · Maker')).toBeInTheDocument();
    expect(screen.getByText('Remembered on this computer.')).toBeInTheDocument();
    expect(screen.queryByRole('checkbox')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Browse library' }));
    expect(onBrowseLibrary).toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Disconnect' }));
    expect(a.disconnect).toHaveBeenCalled();
  });

  it('signed in without secure storage: the session-only status', () => {
    store.setState({ ...actions(), status: { account, remembered: false, walletUnavailable: true } });
    render(<CraftgineerPanel connections />);
    expect(screen.getByRole('status')).toHaveTextContent(/Connected for this session only. Secure credential storage is unavailable/);
  });

  it('an error shows the mapped alert text, a paid-status account shows its notice and no browser', () => {
    store.setState({ ...actions(), status: { account: { ...account, access: 'subscription_required' }, remembered: true, walletUnavailable: false }, error: 'rate_limited' });
    render(<CraftgineerPanel />);
    expect(screen.getByRole('alert')).toHaveTextContent('Too many requests. Wait a minute, then refresh.');
    expect(screen.getByText('This library is unavailable. Refresh or reconnect your account.')).toBeInTheDocument();
    expect(screen.queryByRole('textbox')).toBeNull();
  });

  it('browse: loading, search, results, empty and Load more', async () => {
    const a = actions();
    store.setState({ ...a, status: { account, remembered: true, walletUnavailable: false } });
    let finish!: (value: unknown) => void;
    vi.mocked(service.files as never as () => Promise<unknown>).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    render(<CraftgineerPanel />);
    expect(screen.getByRole('status')).toHaveTextContent('Loading...');
    await waitFor(() => expect(service.files).toHaveBeenCalledWith('', null, null));
    await act(async () => finish({
      accountId: 'one',
      files: [{ id: 'f1', name: 'Coaster.svg', mimeType: 'image/svg+xml', sizeBytes: 1, revision: 'r', sourceTool: null, createdAt: '' }],
      nextCursor: 'next',
    }));
    expect(screen.getByText('Coaster.svg')).toBeInTheDocument();
    expect(screen.getByText('Open a project to insert artwork.')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Insert' })).toBeDisabled();
    vi.mocked(service.files as never as () => Promise<unknown>).mockResolvedValue({ accountId: 'one', files: [], nextCursor: null });
    fireEvent.click(screen.getByRole('button', { name: 'Load more' }));
    await waitFor(() => expect(service.files).toHaveBeenLastCalledWith('', 'next', null));
    const search = screen.getByRole('textbox', { name: 'Search saved files' });
    expect(search).toHaveAttribute('maxLength', '120');
    fireEvent.change(search, { target: { value: 'nothing' } });
    await waitFor(() => expect(service.files).toHaveBeenLastCalledWith('nothing', null, null));
    expect(await screen.findByText('No saved files found. Save a file to your Craftgineer library, then refresh.')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
    expect(a.restore).toHaveBeenCalled();
  });
});

describe('CraftgineerPanel new look (Task 13)', () => {
  const initial = store.getState();
  afterEach(() => {
    cleanup();
    store.setState(initial, true);
  });

  it('keys typed in the search field never reach window shortcuts', () => {
    vi.mocked(service.files as never as () => Promise<unknown>).mockReturnValue(new Promise(() => {}));
    store.setState({ status: { account: { account: { id: 'one', displayName: 'Maker' }, access: 'active' }, remembered: true, walletUnavailable: false } });
    render(<CraftgineerPanel />);
    const onWindowKey = vi.fn();
    window.addEventListener('keydown', onWindowKey);
    fireEvent.keyDown(screen.getByRole('textbox'), { key: 'r' });
    window.removeEventListener('keydown', onWindowKey);
    expect(onWindowKey).not.toHaveBeenCalled();
  });

  it('Connect is the primary action and the remember choice stays a checkbox', () => {
    store.setState({ status: { account: null, remembered: false, walletUnavailable: false } });
    render(<CraftgineerPanel connections />);
    expect(screen.getByRole('button', { name: 'Connect Craftgineer' }).className).toContain('bg-bb-accent');
    expect(screen.getByRole('checkbox').closest('label')?.className).toContain('text-label');
  });
});
