/**
 * Settings parity: every tab, row, option, message and gate of Preferences,
 * the hotkey list and editor, About and Update must survive the stage 4
 * restyle with its name, test id, i18n key and handler, and each dialog must
 * keep what Escape, a backdrop click and its buttons do. Queries use role and
 * accessible name, label, text or test id, never classes, so the dialogs can
 * be restyled without weakening this file.
 *
 * Dismissal, as recorded before the restyle:
 *   Preferences   Escape closes without saving, backdrop closes, Cancel closes
 *                 (Close on Connected accounts with nothing edited), Save saves
 *                 and then closes, a failed save keeps it open
 *   Hotkey editor Escape closes, backdrop closes, Cancel closes (disabled while
 *                 saving). While a key is being recorded, every key press
 *                 (Escape too) goes to the recorder and the dialog stays open.
 *   About         Escape closes, backdrop closes, Close closes
 *   Update        Escape and backdrop close unless an install is in progress
 *                 (checking, downloading, installing, relaunching), when
 *                 nothing closes it; Not now / Skip this version are disabled
 *                 then too
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, screen, waitFor, within } from '@testing-library/react';
import i18n from '../../../i18n';
import { renderDialog } from '../../../test-utils/renderDialog';
import { chooseOptionByValueSync, optionLabels, optionValues, selectedOptionValue } from '../../../test-utils/selectHelpers';
import { makeAppSettings } from '../../../test-utils/projectFixtures';
import { useAppStore } from '../../../stores/appStore';
import { useMacroStore } from '../../../stores/macroStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import { useUpdateStore } from '../../../stores/updateStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useConnectedLibraryStore as cg, usePrintcutcarveLibraryStore as pcc } from '../../../stores/connectedLibraryStore';
import { appService } from '../../../services/appService';
import { getCommandMetadata } from '../../../commands/commandRegistry';
import { labelWithUnit, lengthUnitLabel } from '../../../utils/lengthUnits';
import type { AppSettings } from '../../../types/commands';
import { applyResolvedUiTheme } from '../../../theme';
import { APPEARANCE_RULES } from '../../../test-utils/appearanceRules';
import type { UpdateInfo } from '../../../services/updateService';
import { SettingsDialog } from '../SettingsDialog';
import { HotkeyEditorDialog } from '../HotkeyEditorDialog';
import { AboutDialog } from '../AboutDialog';
import { UpdateDialog } from '../UpdateDialog';

const mockInvoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => mockInvoke(...args) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const t = (key: string, options: Record<string, unknown> = {}): string => String(i18n.t(key, options));

const initial = {
  app: useAppStore.getState(),
  macro: useMacroStore.getState(),
  notifications: useNotificationStore.getState(),
  update: useUpdateStore.getState(),
  machine: useMachineStore.getState(),
  cg: cg.getState(),
  pcc: pcc.getState(),
};

beforeEach(() => {
  mockInvoke.mockReset();
  mockInvoke.mockResolvedValue(null);
  const disconnected = { account: null, remembered: false, walletUnavailable: false };
  cg.setState({ status: disconnected });
  pcc.setState({ status: disconnected });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useAppStore.setState(initial.app, true);
  useMacroStore.setState(initial.macro, true);
  useNotificationStore.setState(initial.notifications, true);
  useUpdateStore.setState(initial.update, true);
  useMachineStore.setState(initial.machine, true);
  cg.setState(initial.cg, true);
  pcc.setState(initial.pcc, true);
});

function settings(overrides: Partial<AppSettings> = {}): AppSettings {
  return makeAppSettings({
    display_unit: 'mm',
    speed_time_unit: 'minutes',
    autosave_enabled: true,
    autosave_interval_secs: 120,
    api_enabled: false,
    api_port: 5900,
    api_localhost_only: true,
    ui_theme: 'dark',
    dark_mode: false,
    antialiasing: true,
    artwork_display_mode: 'by_layer',
    reduce_motion: false,
    click_tolerance_px: 5,
    snap_threshold_px: 5,
    grid_spacing_mm: 10,
    nudge_step_mm: 5,
    nudge_step_fine_mm: 1,
    nudge_step_coarse_mm: 20,
    scroll_zoom: true,
    check_for_updates_on_startup: true,
    job_completion_sound: true,
    allow_importing_to_tool_layers: false,
    custom_hotkeys: {},
    ...overrides,
  });
}

function openSettings(overrides: Partial<AppSettings> = {}, onClose = vi.fn()) {
  useAppStore.setState({ settings: settings(overrides) });
  const save = vi.spyOn(useAppStore.getState(), 'updateSettings').mockResolvedValue(undefined);
  const view = renderDialog(<SettingsDialog onClose={onClose} />);
  return { ...view, onClose, save };
}

const tab = (id: string) => screen.getByTestId(`tab-${id}`);
const openTab = (id: string) => fireEvent.click(tab(id));
const switchNamed = (name: string) => screen.getByRole('switch', { name });

/** A number row, named by its label. */
const numberField = (label: string) => screen.getByRole('spinbutton', { name: label }) as HTMLInputElement;

/** A unit choice (mm, inches, min, sec) in the radio group named by its row. */
const unitChoice = (name: string) => screen.getByRole('radio', { name });

/** The three Preferences pickers: a themed Select, named by its label, with its test id on the trigger. */
const SELECT_NAMES: Record<string, string> = {
  'select-ui-theme': 'dialog.settings.app_appearance',
  'select-artwork-display': 'menus.window.view_style',
  'select-scroll-behavior': 'dialog.settings.scroll_wheel',
};
function selectName(testId: string): string {
  const name = t(SELECT_NAMES[testId]);
  expect(screen.getByRole('combobox', { name })).toBe(screen.getByTestId(testId));
  return name;
}
const selectValue = (testId: string) => selectedOptionValue(selectName(testId));
const selectOptions = (testId: string) => {
  const name = selectName(testId);
  const values = optionValues(name);
  const labels = optionLabels(name);
  return values.map((value, i) => [value, labels[i]]);
};
const pickOption = (testId: string, value: string) => chooseOptionByValueSync(selectName(testId), value);

describe('Preferences: frame and dismissal', () => {
  it('is a dialog named Preferences with its frame chrome', () => {
    openSettings();
    expect(screen.getByRole('dialog', { name: t('dialog.settings.title') })).toBe(screen.getByTestId('settings-dialog'));
    expect(screen.getByTestId('settings-dialog-drag-handle')).toBeInTheDocument();
    expect(screen.getByTestId('settings-dialog-resize-se')).toBeInTheDocument();
  });

  it('Escape closes without saving', () => {
    const { onClose, save, dialog } = openSettings();
    fireEvent.keyDown(dialog(), { key: 'Escape' });
    expect(onClose).toHaveBeenCalledOnce();
    expect(save).not.toHaveBeenCalled();
  });

  it('a backdrop click closes', () => {
    const { onClose } = openSettings();
    fireEvent.click(screen.getByTestId('settings-dialog-backdrop'));
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('Cancel closes without saving', () => {
    const { onClose, save } = openSettings();
    fireEvent.click(screen.getByRole('button', { name: t('common.cancel') }));
    expect(onClose).toHaveBeenCalledOnce();
    expect(save).not.toHaveBeenCalled();
  });

  it('keeps agent permission changes local until the owner saves them', async () => {
    const { onClose } = openSettings();
    mockInvoke.mockImplementation(async key => key === 'get_agent_permissions' ? {
      policy: { level: 'read_only', overrides: {} },
      permissions: [{ key: 'laser', level: 'full' }, { key: 'edit', level: 'design' }],
    } : null);
    openTab('agents');
    expect(await screen.findByTestId('access-read_only')).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByText(t('agentAccess.notice'))).toBeVisible();
    fireEvent.click(screen.getByTestId('access-full'));
    expect(screen.getByTestId('access-full')).toHaveAttribute('aria-pressed', 'true');
    expect(mockInvoke.mock.calls.some(([key]) => key === 'save_agent_permissions')).toBe(false);
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    expect(mockInvoke.mock.calls.find(([key]) => key === 'save_agent_permissions')?.[1]).toEqual({
      policy: { level: 'full', overrides: {} },
    });
  });

  it('Save saves every setting and then closes', async () => {
    const { onClose, save } = openSettings();
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    expect(save).toHaveBeenCalledWith({
      display_unit: 'mm',
      speed_time_unit: 'minutes',
      autosave_enabled: true,
      autosave_interval_secs: 120,
      api_enabled: false,
      api_port: 5900,
      api_localhost_only: true,
      ui_theme: 'dark',
      dark_mode: false,
      antialiasing: true,
      artwork_display_mode: 'by_layer',
      click_tolerance_px: 5,
      snap_threshold_px: 5,
      grid_spacing_mm: 10,
      nudge_step_mm: 5,
      nudge_step_fine_mm: 1,
      nudge_step_coarse_mm: 20,
      scroll_zoom: true,
      check_for_updates_on_startup: true,
      job_completion_sound: true,
      allow_importing_to_tool_layers: false,
      custom_hotkeys: {},
    });
  });

  it('a failed save stays open with the error', async () => {
    useAppStore.setState({ settings: settings() });
    vi.spyOn(useAppStore.getState(), 'updateSettings').mockRejectedValue(new Error('disk full'));
    const onClose = vi.fn();
    renderDialog(<SettingsDialog onClose={onClose} />);
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    expect(await screen.findByRole('alert')).toHaveTextContent('disk full');
    expect(onClose).not.toHaveBeenCalled();
  });

  it('waits for settings: loading text and a disabled Save', () => {
    useAppStore.setState({ settings: null });
    renderDialog(<SettingsDialog onClose={vi.fn()} />);
    expect(screen.getByText(t('dialog.settings.loading'))).toBeInTheDocument();
    expect(screen.getByRole('button', { name: t('common.save') })).toBeDisabled();
    expect(screen.queryByRole('tab')).toBeNull();
  });
});

describe('Preferences: tabs', () => {
  it('has the seven tabs in order, General first, each heading its page', () => {
    openSettings();
    const tabs = screen.getAllByRole('tab');
    expect(tabs.map((el) => el.getAttribute('data-testid'))).toEqual([
      'tab-general', 'tab-units_grid', 'tab-display', 'tab-file_import', 'tab-shortcuts', 'tab-agents', 'tab-accounts',
    ]);
    expect(tabs.map((el) => el.textContent)).toEqual([
      t('dialog.settings.tab.general'),
      t('dialog.settings.tab.units_grid'),
      t('dialog.settings.tab.display'),
      t('dialog.settings.tab.file_import'),
      t('dialog.hotkey_editor.title'),
      t('agentAccess.tab'),
      t('connected_accounts.title'),
    ]);
    expect(tab('general')).toHaveAttribute('aria-selected', 'true');
    for (const id of ['units_grid', 'display', 'file_import', 'shortcuts', 'accounts']) {
      openTab(id);
      expect(tab(id)).toHaveAttribute('aria-selected', 'true');
      // The page repeats the tab's name as its heading.
      expect(screen.getAllByText(tab(id).textContent ?? '')).toHaveLength(2);
    }
  });
});

describe('Preferences: General', () => {
  it('autosave interval shows only while autosave is on, and clamps to 30..3600', async () => {
    const { save } = openSettings();
    expect(switchNamed(t('dialog.settings.autosave'))).toHaveAttribute('aria-checked', 'true');
    const interval = numberField(t('dialog.settings.autosave_interval'));
    expect(interval.value).toBe('120');
    expect(interval).toHaveAttribute('min', '30');
    expect(interval).toHaveAttribute('max', '3600');
    fireEvent.change(interval, { target: { value: '10' } });
    expect(numberField(t('dialog.settings.autosave_interval')).value).toBe('30');
    fireEvent.change(numberField(t('dialog.settings.autosave_interval')), { target: { value: '9000' } });
    expect(numberField(t('dialog.settings.autosave_interval')).value).toBe('3600');

    fireEvent.click(switchNamed(t('dialog.settings.autosave')));
    expect(switchNamed(t('dialog.settings.autosave'))).toHaveAttribute('aria-checked', 'false');
    expect(screen.queryByText(t('dialog.settings.autosave_interval'))).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      autosave_enabled: false,
      autosave_interval_secs: 3600,
    })));
  });

  it('the local API port and network switch show only while the API is on', async () => {
    const { save } = openSettings({ api_enabled: false, api_localhost_only: true });
    expect(switchNamed(t('dialog.settings.local_api'))).toHaveAttribute('aria-checked', 'false');
    expect(screen.queryByText(t('dialog.settings.api_port'))).toBeNull();
    expect(screen.queryByTestId('toggle-network-api-access')).toBeNull();

    fireEvent.click(switchNamed(t('dialog.settings.local_api')));
    const port = numberField(t('dialog.settings.api_port'));
    expect(port.value).toBe('5900');
    expect(port).toHaveAttribute('min', '1');
    expect(port).toHaveAttribute('max', '65535');
    fireEvent.change(port, { target: { value: '70000' } });
    expect(numberField(t('dialog.settings.api_port')).value).toBe('65535');
    fireEvent.change(numberField(t('dialog.settings.api_port')), { target: { value: '6100.6' } });
    expect(numberField(t('dialog.settings.api_port')).value).toBe('6101');

    const network = screen.getByTestId('toggle-network-api-access');
    expect(network).toBe(switchNamed(t('dialog.settings.allow_network_devices')));
    expect(network).toHaveAttribute('aria-checked', 'false');
    expect(network).toHaveAccessibleDescription(t('dialog.settings.allow_network_devices_help'));
    fireEvent.click(network);
    expect(network).toHaveAttribute('aria-checked', 'true');

    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      api_enabled: true,
      api_port: 6101,
      api_localhost_only: false,
    })));
  });

  it('check for updates on startup is a switch with its test id', async () => {
    const { save } = openSettings();
    const updates = screen.getByTestId('toggle-startup-update-checks');
    expect(updates).toBe(switchNamed(t('dialog.settings.check_for_updates')));
    expect(updates).toHaveAttribute('aria-checked', 'true');
    // Clicking the label works like clicking the switch.
    fireEvent.click(screen.getByText(t('dialog.settings.check_for_updates')));
    expect(updates).toHaveAttribute('aria-checked', 'false');
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      check_for_updates_on_startup: false,
    })));
  });

  it('job completion sound defaults on, shows a Test sound button, and saves when toggled off', async () => {
    const { save } = openSettings();
    const sound = screen.getByTestId('toggle-job-completion-sound');
    expect(sound).toBe(switchNamed(t('dialog.settings.job_completion_sound')));
    expect(sound).toHaveAttribute('aria-checked', 'true');
    expect(screen.getByRole('button', { name: t('dialog.settings.test_sound') })).toBeInTheDocument();

    fireEvent.click(sound);
    expect(sound).toHaveAttribute('aria-checked', 'false');
    expect(screen.queryByRole('button', { name: t('dialog.settings.test_sound') })).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      job_completion_sound: false,
    })));
  });
});

describe('Preferences: Units & Grid', () => {
  it('display unit mm | inches converts every length row and saves', async () => {
    const { save } = openSettings();
    openTab('units_grid');
    expect(screen.getByText(t('dialog.settings.display_unit'))).toBeInTheDocument();
    expect(screen.getByRole('radiogroup', { name: t('dialog.settings.display_unit') })).toBeInTheDocument();
    expect(unitChoice('mm')).toHaveAttribute('aria-checked', 'true');
    expect(unitChoice('inches')).toHaveAttribute('aria-checked', 'false');
    const gridMm = labelWithUnit(t('dialog.settings.grid_spacing'), lengthUnitLabel('mm'));
    expect(screen.getByText(gridMm)).toBeInTheDocument();
    expect(screen.getByTestId('input-grid-spacing')).toHaveValue(10);

    fireEvent.click(unitChoice('inches'));
    expect(unitChoice('inches')).toHaveAttribute('aria-checked', 'true');
    const unit = lengthUnitLabel('inches');
    expect(screen.getByText(labelWithUnit(t('dialog.settings.grid_spacing'), unit))).toBeInTheDocument();
    // The inch size the canvas uses for a 10 mm grid.
    expect(screen.getByTestId('input-grid-spacing')).toHaveValue(0.5);
    expect(numberField(labelWithUnit(t('dialog.settings.nudge_step'), unit))).toHaveValue(0.1969);
    expect(numberField(labelWithUnit(t('dialog.settings.nudge_fine'), unit))).toHaveValue(0.0394);
    expect(numberField(labelWithUnit(t('dialog.settings.nudge_coarse'), unit))).toHaveValue(0.7874);

    fireEvent.change(numberField(labelWithUnit(t('dialog.settings.nudge_step'), unit)), { target: { value: '0.5' } });
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      display_unit: 'inches',
      nudge_step_mm: 12.7,
    })));
  });

  it('types a fraction of an inch as the grid spacing and keeps it', async () => {
    const { save } = openSettings();
    openTab('units_grid');
    fireEvent.click(unitChoice('inches'));
    const grid = () => screen.getByTestId('input-grid-spacing');
    // Leading zeros on the way to the number are not a size of their own.
    fireEvent.change(grid(), { target: { value: '0' } });
    expect(grid()).toHaveValue(0);
    fireEvent.change(grid(), { target: { value: '0.03125' } });
    fireEvent.blur(grid());
    expect(grid()).toHaveValue(0.03125);
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({ grid_spacing_mm: 0.79375 })));
  });

  it('speed time unit min | sec saves', async () => {
    const { save } = openSettings();
    openTab('units_grid');
    expect(screen.getByText(t('dialog.settings.speed_time_unit'))).toBeInTheDocument();
    expect(screen.getByRole('radiogroup', { name: t('dialog.settings.speed_time_unit') })).toBeInTheDocument();
    expect(unitChoice(t('dialog.settings.speed_minutes_short'))).toHaveAttribute('aria-checked', 'true');
    fireEvent.click(unitChoice(t('dialog.settings.speed_seconds_short')));
    expect(unitChoice(t('dialog.settings.speed_seconds_short'))).toHaveAttribute('aria-checked', 'true');
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({ speed_time_unit: 'seconds' })));
  });

  it('grid, snap, click tolerance and nudge rows keep their ranges, clamps and test ids', async () => {
    const { save } = openSettings();
    openTab('units_grid');
    const grid = screen.getByTestId('input-grid-spacing');
    expect(grid).toBe(numberField(labelWithUnit(t('dialog.settings.grid_spacing'), 'mm')));
    expect(grid).toHaveAttribute('min', '0.1');
    expect(grid).toHaveAttribute('step', '0.1');
    fireEvent.change(grid, { target: { value: '0.01' } });
    fireEvent.blur(grid);
    expect(screen.getByTestId('input-grid-spacing')).toHaveValue(0.1);

    const snap = screen.getByTestId('input-snap-threshold');
    expect(snap).toBe(numberField(t('dialog.settings.snap_distance')));
    expect(snap).toHaveAttribute('min', '1');
    expect(snap).toHaveAttribute('max', '20');
    fireEvent.change(snap, { target: { value: '40' } });
    expect(screen.getByTestId('input-snap-threshold')).toHaveValue(20);

    const click = screen.getByTestId('input-click-tolerance');
    expect(click).toBe(numberField(t('dialog.settings.click_tolerance')));
    fireEvent.change(click, { target: { value: '0' } });
    expect(screen.getByTestId('input-click-tolerance')).toHaveValue(1);

    for (const key of ['nudge_step', 'nudge_fine', 'nudge_coarse']) {
      const field = numberField(labelWithUnit(t(`dialog.settings.${key}`), 'mm'));
      expect(field).toHaveAttribute('min', '0');
      expect(field).toHaveAttribute('step', '0.1');
    }
    fireEvent.change(numberField(labelWithUnit(t('dialog.settings.nudge_coarse'), 'mm')), { target: { value: '-3' } });
    fireEvent.change(numberField(labelWithUnit(t('dialog.settings.nudge_fine'), 'mm')), { target: { value: '0.25' } });

    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      grid_spacing_mm: 0.1,
      snap_threshold_px: 20,
      click_tolerance_px: 1,
      nudge_step_coarse_mm: 0,
      nudge_step_fine_mm: 0.25,
    })));
  });
});

describe('Preferences: Display', () => {
  it('app appearance offers System, Light and Dark, described by its help, and saves', async () => {
    const { save } = openSettings({ ui_theme: 'dark' });
    openTab('display');
    expect(screen.getByText(t('dialog.settings.appearance'))).toBeInTheDocument();
    const theme = screen.getByLabelText(t('dialog.settings.app_appearance'));
    expect(theme).toBe(screen.getByTestId('select-ui-theme'));
    expect(theme).toHaveAccessibleDescription(t('dialog.settings.app_appearance_help'));
    expect(selectOptions('select-ui-theme')).toEqual([
      ['system', t('dialog.settings.theme_system')],
      ['light', t('dialog.settings.theme_light')],
      ['dark', t('dialog.settings.theme_dark')],
    ]);
    expect(selectValue('select-ui-theme')).toBe('dark');
    pickOption('select-ui-theme', 'system');
    expect(selectValue('select-ui-theme')).toBe('system');
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({ ui_theme: 'system' })));
  });

  it('workspace background and smooth edges are switches with their test ids', async () => {
    const { save } = openSettings({ dark_mode: false, antialiasing: true });
    openTab('display');
    const rows: Array<[string, string, string]> = [
      ['toggle-dark-mode', 'dialog.settings.dark_background', 'false'],
      ['toggle-antialiasing', 'dialog.settings.antialiasing', 'true'],
    ];
    for (const [testId, key, checked] of rows) {
      const control = screen.getByTestId(testId);
      expect(control).toBe(switchNamed(t(key)));
      expect(control).toHaveAttribute('aria-checked', checked);
      fireEvent.click(control);
    }
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      dark_mode: true,
      antialiasing: false,
    })));
  });

  it('artwork display offers its three styles and saves', async () => {
    const { save } = openSettings();
    openTab('display');
    expect(screen.getByText(t('menus.window.view_style'))).toBeInTheDocument();
    expect(selectOptions('select-artwork-display')).toEqual([
      ['by_layer', t('menus.window.view_style_wireframe_coarse')],
      ['wireframe', t('menus.window.view_style_wireframe_smooth')],
      ['filled', t('menus.window.view_style_filled_coarse')],
    ]);
    expect(selectValue('select-artwork-display')).toBe('by_layer');
    pickOption('select-artwork-display', 'wireframe');
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({ artwork_display_mode: 'wireframe' })));
  });

  it('scroll wheel offers Zoom and Pan and saves', async () => {
    const { save } = openSettings({ scroll_zoom: true });
    openTab('display');
    expect(screen.getByText(t('dialog.settings.scroll_wheel'))).toBeInTheDocument();
    expect(selectOptions('select-scroll-behavior')).toEqual([
      ['zoom', t('dialog.settings.scroll_zoom')],
      ['pan', t('dialog.settings.scroll_pan')],
    ]);
    expect(selectValue('select-scroll-behavior')).toBe('zoom');
    pickOption('select-scroll-behavior', 'pan');
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({ scroll_zoom: false })));
  });
});

describe('Preferences: File & Import', () => {
  it('allow importing to tool layers is a switch with its test id', async () => {
    const { save } = openSettings();
    openTab('file_import');
    const toggle = screen.getByTestId('toggle-allow-import-tool-layers');
    expect(toggle).toBe(switchNamed(t('dialog.settings.allow_import_tool_layers')));
    expect(toggle).toHaveAttribute('aria-checked', 'false');
    fireEvent.click(toggle);
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({ allow_importing_to_tool_layers: true })));
  });

  it('opts in separately to portable backup and selected restore groups', async () => {
    openSettings();
    openTab('file_import');
    vi.spyOn(appService, 'pickPreferencesExportPath').mockResolvedValue('/out.json');
    const save = vi.spyOn(appService, 'exportPreferences').mockResolvedValue('/out.json');
    fireEvent.click(switchNamed(t('workshop.portable')));
    fireEvent.click(screen.getByRole('button', { name: t('menus.file.export_preferences') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith('/out.json', true));
    vi.spyOn(appService, 'pickPreferencesImportPath').mockResolvedValue('/in.json');
    const restore = vi.spyOn(appService, 'importPreferences').mockResolvedValue(settings({}));
    fireEvent.click(screen.getByText(t('workshop.restore')));
    fireEvent.click(switchNamed(t('workshop.profiles')));
    fireEvent.click(switchNamed(t('workshop.layout')));
    fireEvent.click(screen.getByRole('button', { name: t('menus.file.import_preferences') }));
    await waitFor(() => expect(restore).toHaveBeenCalledWith('/in.json',
      { general: true, profiles: true, hotkeys: true, presets: true, layout: false }));
  });

  it('import, export and open folder run their actions; all are disabled while one runs', async () => {
    openSettings();
    openTab('file_import');
    // The section heading, besides the dialog title.
    expect(screen.getAllByText(t('menus.file.preferences'))).toHaveLength(2);
    const imported = settings({ autosave_enabled: false });
    vi.spyOn(appService, 'pickPreferencesImportPath').mockResolvedValue('/in.json');
    const importSpy = vi.spyOn(appService, 'importPreferences').mockResolvedValue(imported);
    fireEvent.click(screen.getByRole('button', { name: t('menus.file.import_preferences') }));
    await waitFor(() => expect(importSpy).toHaveBeenCalledWith('/in.json'));
    await waitFor(() => expect(useNotificationStore.getState().notifications.map((n) => n.message))
      .toContain(t('notifications.preferences_imported')));
    expect(useAppStore.getState().settings?.autosave_enabled).toBe(false);

    vi.spyOn(appService, 'pickPreferencesExportPath').mockResolvedValue('/out.json');
    const exportSpy = vi.spyOn(appService, 'exportPreferences').mockResolvedValue('/out.json');
    fireEvent.click(screen.getByRole('button', { name: t('menus.file.export_preferences') }));
    await waitFor(() => expect(exportSpy).toHaveBeenCalledWith('/out.json'));
    await waitFor(() => expect(useNotificationStore.getState().notifications.map((n) => n.message))
      .toContain(t('notifications.preferences_exported')));

    let finish!: () => void;
    vi.spyOn(appService, 'openPreferencesFolder').mockImplementation(() => new Promise((resolve) => { finish = () => resolve(); }));
    fireEvent.click(screen.getByRole('button', { name: t('menus.file.open_preferences_folder') }));
    for (const key of ['import_preferences', 'export_preferences', 'open_preferences_folder', 'reset_preferences']) {
      expect(screen.getByRole('button', { name: t(`menus.file.${key}`) })).toBeDisabled();
    }
    await act(async () => finish());
    expect(screen.getByRole('button', { name: t('menus.file.open_preferences_folder') })).toBeEnabled();
  });

  it('a failed action shows its error', async () => {
    openSettings();
    openTab('file_import');
    vi.spyOn(appService, 'openPreferencesFolder').mockRejectedValue('folder missing');
    fireEvent.click(screen.getByRole('button', { name: t('menus.file.open_preferences_folder') }));
    expect(await screen.findByRole('alert')).toHaveTextContent('folder missing');
  });

  it('reset asks first: Cancel keeps everything, OK resets', async () => {
    openSettings();
    openTab('file_import');
    const reset = vi.spyOn(appService, 'resetPreferences').mockResolvedValue(settings({ snap_threshold_px: 9 }));
    fireEvent.click(screen.getByRole('button', { name: t('menus.file.reset_preferences') }));
    expect(screen.getByRole('alert')).toHaveTextContent(t('menus.file.reset_preferences_confirm'));
    fireEvent.click(within(screen.getByRole('alert')).getByRole('button', { name: t('common.cancel') }));
    expect(screen.queryByRole('alert')).toBeNull();
    expect(reset).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: t('menus.file.reset_preferences') }));
    fireEvent.click(within(screen.getByRole('alert')).getByRole('button', { name: t('common.ok') }));
    await waitFor(() => expect(reset).toHaveBeenCalledOnce());
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
    expect(useNotificationStore.getState().notifications.map((n) => n.message)).toContain(t('notifications.preferences_reset'));
  });

  it('restore kept settings shows only with a kept copy and asks first', async () => {
    vi.spyOn(appService, 'getKeptSettingsCopy').mockResolvedValue({ path: '/kept', kept_at: '2026-12-01T10:15:00Z' });
    const restore = vi.spyOn(appService, 'restoreKeptSettings').mockResolvedValue({ settings: settings(), notices: [] });
    openSettings();
    openTab('file_import');
    const button = await screen.findByRole('button', { name: t('menus.file.restore_kept_settings') });
    fireEvent.click(button);
    expect(screen.getByRole('alert')).toHaveTextContent(/Replace the current settings/);
    fireEvent.click(within(screen.getByRole('alert')).getByRole('button', { name: t('common.cancel') }));
    expect(restore).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: t('menus.file.restore_kept_settings') }));
    fireEvent.click(within(screen.getByRole('alert')).getByRole('button', { name: t('common.ok') }));
    await waitFor(() => expect(restore).toHaveBeenCalledOnce());
  });

  it('no restore button without a kept copy', async () => {
    const kept = vi.spyOn(appService, 'getKeptSettingsCopy').mockResolvedValue(null);
    openSettings();
    openTab('file_import');
    await waitFor(() => expect(kept).toHaveBeenCalled());
    expect(screen.queryByRole('button', { name: t('menus.file.restore_kept_settings') })).toBeNull();
  });
});

describe('Preferences: Edit hotkeys and Connected accounts', () => {
  it('the shortcuts tab holds the hotkey list, disabled while saving', async () => {
    useAppStore.setState({ settings: settings({ custom_hotkeys: { 'tools.rectangle': 'Ctrl+Shift+r' } }) });
    let finish!: () => void;
    vi.spyOn(useAppStore.getState(), 'updateSettings').mockImplementation(() => new Promise((resolve) => { finish = () => resolve(); }));
    renderDialog(<SettingsDialog onClose={vi.fn()} />);
    openTab('shortcuts');
    expect(screen.getByTestId('hotkey-settings-panel')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: t('dialog.hotkey_editor.reset_all') })).toBeEnabled();
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    expect(screen.getByRole('button', { name: t('dialog.hotkey_editor.reset_all') })).toBeDisabled();
    expect(screen.getByRole('button', { name: t('common.save') })).toBeDisabled();
    await act(async () => finish());
  });

  it('Connected accounts shows its help and both account regions, with Close and no Save', () => {
    openSettings();
    openTab('accounts');
    expect(screen.getByText(t('connected_accounts.help'))).toBeInTheDocument();
    const craftgineer = screen.getByRole('region', { name: 'Craftgineer connection' });
    const printcutcarve = screen.getByRole('region', { name: 'PrintCutCarve connection' });
    expect(within(craftgineer).getByRole('button', { name: 'Connect Craftgineer' })).toBeInTheDocument();
    expect(within(printcutcarve).getByRole('button', { name: 'Connect PrintCutCarve' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: t('common.save') })).toBeNull();
    expect(screen.queryByRole('button', { name: t('common.cancel') })).toBeNull();
    expect(screen.getByRole('button', { name: t('common.close') })).toBeInTheDocument();
  });

  it('an edit elsewhere brings Save back on Connected accounts', () => {
    openSettings();
    fireEvent.click(switchNamed(t('dialog.settings.autosave')));
    openTab('accounts');
    expect(screen.getByRole('button', { name: t('common.save') })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: t('common.cancel') })).toBeInTheDocument();
  });
});

describe('Preferences: changes made elsewhere', () => {
  it('a conflicting outside change warns and blocks Save until resolved (Keep Mine)', async () => {
    const { save } = openSettings({ autosave_enabled: true });
    fireEvent.click(switchNamed(t('dialog.settings.autosave')));
    act(() => useAppStore.setState({ settings: settings({ autosave_enabled: true, autosave_interval_secs: 999 }) }));
    expect(screen.queryByTestId('settings-sync-warning')).toBeNull();
    act(() => useAppStore.setState({ settings: settings({ autosave_enabled: false, autosave_interval_secs: 60 }) }));
    act(() => useAppStore.setState({ settings: settings({ autosave_enabled: true, autosave_interval_secs: 60 }) }));
    const warning = await screen.findByTestId('settings-sync-warning');
    expect(warning).toHaveAttribute('role', 'alert');
    expect(warning).toHaveTextContent(t('dialog.settings.conflict_warning'));
    expect(screen.getByRole('button', { name: t('common.save') })).toBeDisabled();
    fireEvent.click(within(warning).getByRole('button', { name: t('dialog.settings.keep_mine') }));
    expect(screen.queryByTestId('settings-sync-warning')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({ autosave_enabled: false })));
  });

  it('Use Latest takes the outside value', async () => {
    openSettings({ autosave_enabled: true });
    fireEvent.click(switchNamed(t('dialog.settings.autosave')));
    act(() => useAppStore.setState({ settings: settings({ autosave_enabled: false }) }));
    act(() => useAppStore.setState({ settings: settings({ autosave_enabled: true }) }));
    const warning = await screen.findByTestId('settings-sync-warning');
    fireEvent.click(within(warning).getByRole('button', { name: t('dialog.settings.use_latest') }));
    expect(screen.queryByTestId('settings-sync-warning')).toBeNull();
    expect(switchNamed(t('dialog.settings.autosave'))).toHaveAttribute('aria-checked', 'true');
  });
});

describe('Preferences: live theme and language', () => {
  const rawColour = APPEARANCE_RULES.find((rule) => rule.name === 'raw colour class')!.pattern;

  it('a theme change restyles the open dialog at once: same dialog, same edits, only theme colours', () => {
    const { dialog } = openSettings();
    fireEvent.click(switchNamed(t('dialog.settings.autosave')));
    openTab('display');
    const before = dialog();
    act(() => applyResolvedUiTheme(document.documentElement, 'light'));
    expect(document.documentElement.dataset.theme).toBe('light');
    expect(dialog()).toBe(before);
    expect(tab('display')).toHaveAttribute('aria-selected', 'true');
    // Every colour in the dialog is a theme token, so the new theme applies without a re-render.
    const classes = Array.from(before.querySelectorAll('[class]')).map((el) => el.getAttribute('class') ?? '');
    expect(classes.filter((value) => rawColour.test(value))).toEqual([]);
    openTab('general');
    expect(switchNamed(t('dialog.settings.autosave'))).toHaveAttribute('aria-checked', 'false');
    act(() => applyResolvedUiTheme(document.documentElement, 'dark'));
    expect(dialog()).toBe(before);
  });

  it('a language change relabels the open dialog at once and keeps the edits and the open tab', async () => {
    const { dialog } = openSettings({ scroll_zoom: true });
    fireEvent.click(switchNamed(t('dialog.settings.autosave')));
    openTab('display');
    await act(async () => { await i18n.changeLanguage('de'); });
    expect(dialog()).toHaveAccessibleName('Einstellungen');
    expect(tab('display')).toHaveTextContent('Anzeige');
    expect(tab('display')).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByRole('combobox', { name: 'Mausrad' })).toBe(screen.getByTestId('select-scroll-behavior'));
    openTab('general');
    expect(switchNamed('Automatisches Speichern')).toHaveAttribute('aria-checked', 'false');

    await act(async () => { await i18n.changeLanguage('ja'); });
    expect(dialog()).toHaveAccessibleName('環境設定');
    expect(switchNamed('自動保存')).toHaveAttribute('aria-checked', 'false');
    expect(screen.getByRole('button', { name: t('common.save') })).toBeEnabled();
  });
});

// ---------------------------------------------------------------------------

function openHotkeyEditor(customHotkeys: Record<string, string> = {}, onClose = vi.fn()) {
  useAppStore.setState({ settings: settings({ custom_hotkeys: customHotkeys }) });
  const save = vi.spyOn(useAppStore.getState(), 'updateSettings').mockResolvedValue(undefined);
  const push = vi.fn();
  useNotificationStore.setState({ push });
  const view = renderDialog(<HotkeyEditorDialog onClose={onClose} />);
  return { ...view, onClose, save, push };
}

function search(): HTMLElement {
  const field = screen.getByRole('textbox', { name: t('dialog.hotkey_editor.search') });
  expect(field).toHaveAttribute('placeholder', t('dialog.hotkey_editor.search'));
  return field;
}

/** Filter the list to the rectangle tool and start recording on it. */
function recordRectangle(): HTMLElement {
  fireEvent.change(search(), { target: { value: 'Rectangle' } });
  const assign = screen.getByRole('button', { name: t('dialog.hotkey_editor.assign') });
  fireEvent.click(assign);
  return assign;
}

describe('Hotkey editor: frame and dismissal', () => {
  it('is a dialog named Edit Hotkeys with its frame chrome', () => {
    openHotkeyEditor();
    expect(screen.getByRole('dialog', { name: t('dialog.hotkey_editor.title') })).toBe(screen.getByTestId('hotkey-editor-dialog'));
    expect(screen.getByTestId('hotkey-editor-dialog-drag-handle')).toBeInTheDocument();
  });

  it('Escape, the backdrop and Cancel close without saving', () => {
    const first = openHotkeyEditor();
    fireEvent.keyDown(first.dialog(), { key: 'Escape' });
    expect(first.onClose).toHaveBeenCalledOnce();
    cleanup();
    const second = openHotkeyEditor();
    fireEvent.click(screen.getByTestId('hotkey-editor-dialog-backdrop'));
    expect(second.onClose).toHaveBeenCalledOnce();
    cleanup();
    const third = openHotkeyEditor();
    fireEvent.click(screen.getByRole('button', { name: t('common.cancel') }));
    expect(third.onClose).toHaveBeenCalledOnce();
    expect(third.save).not.toHaveBeenCalled();
  });

  it('Save saves, tells the user and closes; while saving, Cancel and the list are disabled', async () => {
    useAppStore.setState({ settings: settings({ custom_hotkeys: { 'tools.rectangle': 'Ctrl+Shift+r' } }) });
    let finish!: () => void;
    const save = vi.spyOn(useAppStore.getState(), 'updateSettings').mockImplementation(() => new Promise((resolve) => { finish = () => resolve(); }));
    const push = vi.fn();
    useNotificationStore.setState({ push });
    const onClose = vi.fn();
    renderDialog(<HotkeyEditorDialog onClose={onClose} />);
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    expect(save).toHaveBeenCalledWith({ custom_hotkeys: { 'tools.rectangle': 'Ctrl+Shift+r' } });
    expect(screen.getByRole('button', { name: t('dialog.hotkey_editor.saving') })).toBeDisabled();
    expect(screen.getByRole('button', { name: t('common.cancel') })).toBeDisabled();
    expect(screen.getByRole('button', { name: t('dialog.hotkey_editor.reset_all') })).toBeDisabled();
    await act(async () => finish());
    expect(push).toHaveBeenCalledWith(t('dialog.hotkey_editor.saved'), 'success');
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('a failed save reports the error and stays open', async () => {
    useAppStore.setState({ settings: settings() });
    vi.spyOn(useAppStore.getState(), 'updateSettings').mockRejectedValue('nope');
    const push = vi.fn();
    useNotificationStore.setState({ push });
    const onClose = vi.fn();
    renderDialog(<HotkeyEditorDialog onClose={onClose} />);
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(push).toHaveBeenCalledWith(expect.stringContaining('nope'), 'error'));
    expect(onClose).not.toHaveBeenCalled();
  });
});

describe('Hotkey list', () => {
  it('has the four columns and a row per editable or default-bound command', () => {
    openHotkeyEditor();
    for (const key of ['function', 'current', 'default', 'actions']) {
      expect(screen.getByText(t(`dialog.hotkey_editor.${key}`))).toBeInTheDocument();
    }
    const expected = getCommandMetadata().filter((c) => c.editable || c.defaultHotkey).length;
    expect(screen.getAllByRole('button', { name: t('dialog.hotkey_editor.assign') })).toHaveLength(expected);
    expect(screen.getAllByRole('button', { name: t('dialog.hotkey_editor.reset') })).toHaveLength(expected);
  });

  it('search filters by label, group, id and hotkey', () => {
    openHotkeyEditor();
    fireEvent.change(search(), { target: { value: 'Move to Page Center' } });
    expect(screen.getAllByRole('button', { name: t('dialog.hotkey_editor.assign') })).toHaveLength(1);
    expect(screen.getByText('Move to Page Center')).toBeInTheDocument();
    fireEvent.change(search(), { target: { value: 'tools.rectangle' } });
    expect(screen.getAllByRole('button', { name: t('dialog.hotkey_editor.assign') })).toHaveLength(1);
    fireEvent.change(search(), { target: { value: 'zzzz-no-such-command' } });
    expect(screen.queryAllByRole('button', { name: t('dialog.hotkey_editor.assign') })).toHaveLength(0);
    fireEvent.change(search(), { target: { value: '' } });
    expect(screen.getAllByRole('button', { name: t('dialog.hotkey_editor.assign') }).length).toBeGreaterThan(10);
  });

  it('shows current and default bindings, None, and (custom) on an override', () => {
    openHotkeyEditor({ 'tools.rectangle': 'Ctrl+Shift+r' });
    fireEvent.change(search(), { target: { value: 'Rectangle' } });
    expect(screen.getByText('Ctrl+Shift+r')).toBeInTheDocument();
    expect(screen.getByText(t('dialog.hotkey_editor.custom'))).toBeInTheDocument();
    fireEvent.change(search(), { target: { value: 'Move to Page Center' } });
    expect(screen.getAllByText('p')).toHaveLength(2);
    expect(screen.queryByText(t('dialog.hotkey_editor.custom'))).toBeNull();
    expect(screen.getAllByRole('button', { name: t('dialog.hotkey_editor.assign') })).toHaveLength(1);
  });

  it('Reset is enabled only on an override and removes it', async () => {
    const { save } = openHotkeyEditor({ 'tools.rectangle': 'Ctrl+Shift+r' });
    fireEvent.change(search(), { target: { value: 'Move to Page Center' } });
    expect(screen.getByRole('button', { name: t('dialog.hotkey_editor.reset') })).toBeDisabled();
    fireEvent.change(search(), { target: { value: 'Rectangle' } });
    const reset = screen.getByRole('button', { name: t('dialog.hotkey_editor.reset') });
    expect(reset).toBeEnabled();
    fireEvent.click(reset);
    expect(screen.queryByText(t('dialog.hotkey_editor.custom'))).toBeNull();
    expect(screen.getByRole('button', { name: t('dialog.hotkey_editor.reset') })).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith({ custom_hotkeys: {} }));
  });

  it('Assign is disabled exactly on commands that cannot be edited', () => {
    openHotkeyEditor();
    const listed = getCommandMetadata().filter((c) => c.editable || c.defaultHotkey);
    const assign = screen.getAllByRole('button', { name: t('dialog.hotkey_editor.assign') });
    expect(assign.map((button) => (button as HTMLButtonElement).disabled)).toEqual(listed.map((c) => !c.editable));
  });

  it('Reset All is disabled with no overrides, and clears every override and the recording', async () => {
    const empty = openHotkeyEditor();
    expect(screen.getByRole('button', { name: t('dialog.hotkey_editor.reset_all') })).toBeDisabled();
    expect(empty.save).not.toHaveBeenCalled();
    cleanup();
    const { save } = openHotkeyEditor({ 'tools.rectangle': 'Ctrl+Shift+r', 'view.toggle_grid': 'Alt+g' });
    recordRectangle();
    expect(screen.getByRole('button', { name: t('dialog.hotkey_editor.press_keys') })).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: t('dialog.hotkey_editor.reset_all') }));
    expect(screen.queryByRole('button', { name: t('dialog.hotkey_editor.press_keys') })).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.getByRole('button', { name: t('dialog.hotkey_editor.reset_all') })).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith({ custom_hotkeys: {} }));
  });
});

describe('Hotkey recording', () => {
  it('Assign starts recording: the button reads Press Keys and the prompt shows', () => {
    openHotkeyEditor();
    recordRectangle();
    expect(screen.getByRole('button', { name: t('dialog.hotkey_editor.press_keys') })).toBeInTheDocument();
    expect(screen.getByRole('alert')).toHaveTextContent(t('dialog.hotkey_editor.prompt', { command: 'Rectangle' }));
  });

  it('records a plain letter pressed inside the dialog', async () => {
    const { save } = openHotkeyEditor();
    const assign = recordRectangle();
    fireEvent.keyDown(assign, { key: 'j' });
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.getByText('j')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: t('dialog.hotkey_editor.assign') })).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith({ custom_hotkeys: { 'tools.rectangle': 'j' } }));
  });

  it('records a chord with Cmd (saved as Ctrl) pressed inside the dialog', async () => {
    const { save } = openHotkeyEditor();
    const assign = recordRectangle();
    fireEvent.keyDown(assign, { key: 'R', metaKey: true, shiftKey: true });
    fireEvent.click(screen.getByRole('button', { name: t('common.save') }));
    await waitFor(() => expect(save).toHaveBeenCalledWith({ custom_hotkeys: { 'tools.rectangle': 'Ctrl+Shift+r' } }));
  });

  it('Escape while recording goes to the recorder, not the dialog', () => {
    const { onClose } = openHotkeyEditor({ 'view.toggle_grid': 'Alt+g' });
    const assign = recordRectangle();
    fireEvent.keyDown(assign, { key: 'Escape' });
    // Escape is the Select tool's key, so the recorder refuses it and keeps recording.
    expect(screen.getByRole('alert')).toHaveTextContent(
      t('dialog.hotkey_editor.error_command_conflict', { hotkey: 'Escape', command: 'Select' }),
    );
    expect(screen.getByRole('button', { name: t('dialog.hotkey_editor.press_keys') })).toBeInTheDocument();
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole('dialog')).toBeInTheDocument();
    // Reset All ends the recording; then Escape closes again.
    fireEvent.click(screen.getByRole('button', { name: t('dialog.hotkey_editor.reset_all') }));
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('a modifier alone asks for a complete combination and keeps recording', () => {
    openHotkeyEditor();
    const assign = recordRectangle();
    fireEvent.keyDown(assign, { key: 'Shift', shiftKey: true });
    expect(screen.getByRole('alert')).toHaveTextContent(t('dialog.hotkey_editor.error_incomplete'));
    expect(screen.getByRole('button', { name: t('dialog.hotkey_editor.press_keys') })).toBeInTheDocument();
  });

  it('a reserved hotkey is refused', () => {
    openHotkeyEditor();
    const assign = recordRectangle();
    fireEvent.keyDown(assign, { key: 'q', metaKey: true });
    expect(screen.getByRole('alert')).toHaveTextContent(t('dialog.hotkey_editor.error_reserved', { hotkey: 'Ctrl+q' }));
  });

  it('a hotkey owned by another command is a conflict', () => {
    openHotkeyEditor();
    const assign = recordRectangle();
    fireEvent.keyDown(assign, { key: 'p' });
    expect(screen.getByRole('alert')).toHaveTextContent(
      t('dialog.hotkey_editor.error_command_conflict', { hotkey: 'p', command: 'Move to Page Center' }),
    );
    expect(screen.getByRole('button', { name: t('dialog.hotkey_editor.press_keys') })).toBeInTheDocument();
  });

  it('a hotkey owned by a macro is a conflict', () => {
    useMacroStore.setState({ macros: [{ id: 'm1', name: 'Frame it', description: '', commands: [], hotkey: 'Alt+9' }] });
    openHotkeyEditor();
    const assign = recordRectangle();
    fireEvent.keyDown(assign, { key: '9', altKey: true });
    expect(screen.getByRole('alert')).toHaveTextContent(
      t('dialog.hotkey_editor.error_macro_conflict', { hotkey: 'Alt+9', macro: 'Frame it' }),
    );
  });
});

// ---------------------------------------------------------------------------

describe('About', () => {
  const build = {
    version: '0.3.0',
    git_sha: 'abcdef1234567',
    build_timestamp: '2026-12-01T10:00:00Z',
    target_triple: 'aarch64-apple-darwin',
    rustc_version: '1.90.0',
    channel: 'stable',
  };

  function openAbout(onClose = vi.fn()) {
    useAppStore.setState({ status: { version: '0.3.0', state: 'ready' } });
    mockInvoke.mockImplementation(async (command: string) => (command === 'get_build_info' ? build : null));
    const push = vi.fn();
    useNotificationStore.setState({ push });
    const view = renderDialog(<AboutDialog onClose={onClose} />);
    return { ...view, onClose, push };
  }

  it('is a dialog named Beam Bench; Escape, the backdrop and Close close it', () => {
    const first = openAbout();
    expect(screen.getByRole('dialog', { name: 'Beam Bench' })).toBe(screen.getByTestId('about-dialog'));
    fireEvent.keyDown(first.dialog(), { key: 'Escape' });
    expect(first.onClose).toHaveBeenCalledOnce();
    cleanup();
    const second = openAbout();
    fireEvent.click(screen.getByTestId('about-dialog-backdrop'));
    expect(second.onClose).toHaveBeenCalledOnce();
    cleanup();
    const third = openAbout();
    fireEvent.click(screen.getByRole('button', { name: t('common.close') }));
    expect(third.onClose).toHaveBeenCalledOnce();
  });

  it('shows identity, version, build and target lines and the three section headings', async () => {
    openAbout();
    expect(screen.getByText(t('dialog.about.beta_badge'))).toBeInTheDocument();
    expect(screen.getByText(t('dialog.about.tagline'))).toBeInTheDocument();
    expect(screen.getByText('0.3.0')).toBeInTheDocument();
    expect(await screen.findByText(/build abcdef1 · /)).toBeInTheDocument();
    expect(screen.getByText('aarch64-apple-darwin · rustc 1.90.0')).toBeInTheDocument();
    expect(screen.getByText(t('dialog.about.beta_warning'))).toBeInTheDocument();
    for (const key of ['version_section', 'get_involved_section', 'free_software_section']) {
      expect(screen.getByText(t(`dialog.about.${key}`))).toBeInTheDocument();
    }
    expect(screen.getByText(t('dialog.about.gpl_summary'))).toBeInTheDocument();
    expect(screen.getByText(t('dialog.about.potrace_notice'))).toBeInTheDocument();
  });

  it('Copy version info copies the version and build, and reports success or failure', async () => {
    const { push } = openAbout();
    await screen.findByText(/build abcdef1 · /);
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true });
    fireEvent.click(screen.getByRole('button', { name: t('dialog.about.copy_version') }));
    await waitFor(() => expect(push).toHaveBeenCalledWith(t('dialog.about.copied_toast'), 'success'));
    expect(writeText.mock.calls[0][0]).toMatch(/^Beam Bench 0\.3\.0 \(beta\)\nbuild abcdef1 · .+\naarch64-apple-darwin · rustc 1\.90\.0$/);

    writeText.mockRejectedValue(new Error('denied'));
    fireEvent.click(screen.getByRole('button', { name: t('dialog.about.copy_version') }));
    await waitFor(() => expect(push).toHaveBeenCalledWith(t('dialog.about.copy_failed_toast'), 'error'));
  });

  it('each link opens its page', async () => {
    openAbout();
    const links: Array<[RegExp, string]> = [
      [new RegExp(t('dialog.about.facebook_title')), 'https://www.facebook.com/groups/beambench'],
      [/Craftgineer: AI design tools for makers/, 'https://craftgineer.com'],
      [new RegExp(t('dialog.about.source_code')), 'https://github.com/schmnr/beambench'],
      [new RegExp(t('dialog.about.gpl_license')), 'https://www.gnu.org/licenses/gpl-3.0.html'],
      [/^Potrace/, 'https://potrace.sourceforge.net/'],
    ];
    for (const [name, url] of links) {
      fireEvent.click(screen.getByRole('button', { name }));
      await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith('open_external_url', { url }));
    }
    expect(screen.getByRole('button', { name: /Join the community on Facebook/ })).toHaveTextContent(t('dialog.about.facebook_subtitle'));
    expect(screen.getByRole('button', { name: /Craftgineer: AI design tools/ })).toHaveTextContent(t('dialog.about.craftgineer_subtitle'));
  });

  it('a link that cannot open reports it', async () => {
    const { push } = openAbout();
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === 'open_external_url') throw new Error('no browser');
      return command === 'get_build_info' ? build : null;
    });
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    fireEvent.click(screen.getByRole('button', { name: new RegExp(t('dialog.about.source_code')) }));
    await waitFor(() => expect(push).toHaveBeenCalledWith(t('dialog.about.open_link_failed_toast'), 'error'));
  });
});

// ---------------------------------------------------------------------------

describe('Update', () => {
  const update: UpdateInfo = {
    currentVersion: '0.2.52',
    version: '0.3.0',
    date: '2026-12-10T00:00:00Z',
    body: 'Faster previews.\nNew dialogs.',
    rawJson: {},
  };

  function openUpdate(state: Partial<ReturnType<typeof useUpdateStore.getState>> = {}) {
    const actions = {
      closeDialog: vi.fn(),
      installAvailableUpdate: vi.fn().mockResolvedValue(undefined),
      snoozeAvailableUpdate: vi.fn().mockResolvedValue(undefined),
      skipAvailableUpdate: vi.fn().mockResolvedValue(undefined),
    };
    useUpdateStore.setState({ availableUpdate: update, status: 'available', progress: null, error: null, dialogOpen: true, ...actions, ...state });
    const view = renderDialog(<UpdateDialog />);
    return { ...view, ...actions };
  }

  const title = t('dialog.update.title_template', { version: '0.3.0' });
  const button = (key: string) => screen.getByRole('button', { name: t(key) });

  it('up to date: nothing is shown without an update', () => {
    useUpdateStore.setState({ availableUpdate: null, status: 'up_to_date' });
    renderDialog(<UpdateDialog />);
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('available: title, installed version, date, notes and three enabled actions', () => {
    const view = openUpdate();
    expect(screen.getByRole('dialog', { name: title })).toBe(screen.getByTestId('update-dialog'));
    expect(screen.getByText(t('dialog.update.installed', { version: '0.2.52' }))).toBeInTheDocument();
    expect(screen.getByText(t('dialog.update.published', { date: new Date(update.date!).toLocaleDateString('en') }))).toBeInTheDocument();
    expect(screen.getByText(/Faster previews\./)).toHaveTextContent('Faster previews. New dialogs.');
    fireEvent.click(button('dialog.update.not_now'));
    expect(view.snoozeAvailableUpdate).toHaveBeenCalledOnce();
    fireEvent.click(button('dialog.update.skip_version'));
    expect(view.skipAvailableUpdate).toHaveBeenCalledOnce();
    fireEvent.click(button('dialog.update.install_button'));
    expect(view.installAvailableUpdate).toHaveBeenCalledOnce();
  });

  it('available: Escape and the backdrop close', () => {
    const first = openUpdate();
    fireEvent.keyDown(first.dialog(), { key: 'Escape' });
    expect(first.closeDialog).toHaveBeenCalledOnce();
    cleanup();
    const second = openUpdate();
    fireEvent.click(screen.getByTestId('update-dialog-backdrop'));
    expect(second.closeDialog).toHaveBeenCalledOnce();
  });

  it('no notes: says so', () => {
    openUpdate({ availableUpdate: { ...update, body: undefined, date: undefined } });
    expect(screen.getByText(t('dialog.update.no_notes'))).toBeInTheDocument();
    expect(screen.queryByText(/Published/)).toBeNull();
  });

  it('downloading: progress with total, every action disabled, nothing closes it', () => {
    const view = openUpdate({
      status: 'downloading',
      progress: { phase: 'progress', downloadedBytes: 1024 * 1024, totalBytes: 4 * 1024 * 1024, percent: 25 },
    });
    expect(screen.getByText(t('dialog.update.progress_with_total', { downloaded: '1.0 MB', total: '4.0 MB' }))).toBeInTheDocument();
    expect(screen.getByTestId('update-dialog').querySelector('[style*="width: 25%"]')).not.toBeNull();
    expect(button('dialog.update.downloading')).toBeDisabled();
    expect(button('dialog.update.not_now')).toBeDisabled();
    expect(button('dialog.update.skip_version')).toBeDisabled();
    fireEvent.keyDown(view.dialog(), { key: 'Escape' });
    fireEvent.click(screen.getByTestId('update-dialog-backdrop'));
    expect(view.closeDialog).not.toHaveBeenCalled();
  });

  it('downloading without a known size shows the bytes so far', () => {
    openUpdate({ status: 'downloading', progress: { phase: 'progress', downloadedBytes: 2048, totalBytes: null, percent: null } });
    expect(screen.getByText('2.0 KB')).toBeInTheDocument();
  });

  it('ready to restart: download complete, Installing..., nothing closes it', () => {
    const view = openUpdate({
      status: 'installing',
      progress: { phase: 'finished', downloadedBytes: 4096, totalBytes: 4096, percent: 100 },
    });
    expect(screen.getByText(t('dialog.update.download_complete'))).toBeInTheDocument();
    expect(button('dialog.update.installing')).toBeDisabled();
    fireEvent.keyDown(view.dialog(), { key: 'Escape' });
    expect(view.closeDialog).not.toHaveBeenCalled();
  });

  it('relaunching: Install and Restart stays disabled and nothing closes it', () => {
    const view = openUpdate({ status: 'relaunching', progress: { phase: 'finished', downloadedBytes: 1, totalBytes: 1, percent: 100 } });
    expect(button('dialog.update.install_button')).toBeDisabled();
    fireEvent.click(screen.getByTestId('update-dialog-backdrop'));
    expect(view.closeDialog).not.toHaveBeenCalled();
  });

  it('failed: the error shows as an alert, Install is offered again and Escape closes', () => {
    const view = openUpdate({ status: 'error', error: 'Signature check failed' });
    expect(screen.getByRole('alert')).toHaveTextContent('Signature check failed');
    expect(button('dialog.update.install_button')).toBeEnabled();
    fireEvent.keyDown(view.dialog(), { key: 'Escape' });
    expect(view.closeDialog).toHaveBeenCalledOnce();
  });

  it('blocked by the machine: the reason shows and Install is disabled', () => {
    useMachineStore.setState({ sessionState: 'connecting' });
    openUpdate();
    expect(screen.getByText(t('dialog.update.blocked_machine_busy'))).toBeInTheDocument();
    expect(button('dialog.update.install_button')).toBeDisabled();
    expect(button('dialog.update.not_now')).toBeEnabled();
  });
});
