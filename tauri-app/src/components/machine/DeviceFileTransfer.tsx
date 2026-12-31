import { useState } from 'react';
import { ask } from '@tauri-apps/plugin-dialog';
import { invoke } from '@tauri-apps/api/core';
import { useTranslation } from 'react-i18next';
import type { SessionJobOptions } from '../../types/jobOptions';
import type { MachineProfile } from '../../types/machine';
import { useRemoteHostStore } from '../../stores/remoteHostStore';
import { TextInput } from '../shared/TextInput';
import { restoreLumos, useLumos, type LumosView } from './LumosMonitor';
import { Button } from '../shared/Button';

interface Props {
  profile: MachineProfile;
  projectId: string;
  options: SessionJobOptions;
}

export function DeviceFileTransfer({ profile, projectId, options }: Props) {
  const { t } = useTranslation();
  const remote = useRemoteHostStore((s) => s.enabled);
  const [address, setAddress] = useState('');
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState('');
  const preset = profile.preset_id ?? '';
  const monitoring = useLumos((s) => s.view !== null);
  const fiber = preset === 'wecreat_lumos_fiber_50w';
  const wifi = ['wecreat_lumos_fiber_50w', 'wecreat_lumos_diode_10w'].includes(preset);
  if (remote || monitoring || (!wifi && !['monport_reno45_pro', 'monport_reno65_pro'].includes(preset))) return null;
  const warning = wifi
    ? t('transfer.lumos_warning', 'Use a trusted local network. Transfer is unencrypted. Verify the installed head yourself. The controller does not confirm it. Check focus and job. The new file replaces the pending file. Start only with the machine button.')
    : t('transfer.topwisdom_warning', 'Verify the controller is idle at its panel. USB sends to controller memory only. Job state and acceptance cannot be verified. No Start command will be sent.');
  async function panelControl(zero: boolean) {
    if (busy || wifi) return;
    setBusy(true);
    setResult('');
    try {
      if (zero && !await ask([profile.name, t('transfer.zero_check')].join('\n'), {kind: 'warning'})) return;
      if (useRemoteHostStore.getState().enabled || useLumos.getState().view) return;
      await invoke('topwisdom_panel_control', {profileId: profile.id, action: zero ? 'confirmed_zero' : 'stop'});
      setResult(t(zero ? 'transfer.zero_sent' : 'transfer.stop_sent'));
    } catch (error) {
      setResult([t('transfer.control_failed'), String(error)].join(' '));
    } finally {
      setBusy(false);
    }
  }

  async function readBoard() {
    if (busy || wifi) return;
    setBusy(true);
    setResult('');
    try {
      const board = await invoke<{width_mm: number; height_mm: number; x_mm: number; y_mm: number}>('read_topwisdom_usb');
      const { width_mm: width, height_mm: height, x_mm: x, y_mm: y } = board;
      const valid = Math.abs(width - profile.bed_width_mm) < 0.0005 && Math.abs(height - profile.bed_height_mm) < 0.0005 &&
        x >= 0 && x <= width && y >= 0 && y <= height;
      setResult([
        width + ' × ' + height + ' mm', 'X ' + x + ' mm', 'Y ' + y + ' mm',
        valid ? t('transfer.snapshot', 'Bed matches the profile. Confirm idle at the panel.')
          : t('transfer.mismatch', 'Check the selected profile, travel, and head position before sending.'),
      ].join(' · '));
    } catch (error) {
      setResult(String(error));
    } finally {
      setBusy(false);
    }
  }

  async function send(frame = false) {
    if (busy) return;
    setBusy(true);
    setResult('');
    try {
      const request = {
        profile_id: profile.id, preset, project_id: projectId, options,
        address: wifi ? address.trim() : null, frame,
      };
      function transfer(reviewed: string | null) {
        return invoke<{ bytes: number; revision: string; bounds_mm: number[]; monitor?: LumosView }>('send_device_file', { request: { ...request, reviewed } });
      }
      const preview = await transfer(null);
      const head = fiber ? t('transfer.fiber', '50 W fiber') : t('transfer.diode', '10 W diode');
      const bounds = preview.bounds_mm;
      if (!Array.isArray(bounds) || bounds.length !== 4 || !bounds.every(Number.isFinite) ||
        bounds[0] < 0 || bounds[1] < 0 || bounds[0] > bounds[2] || bounds[1] > bounds[3] ||
        bounds[2] > profile.bed_width_mm || bounds[3] > profile.bed_height_mm) {
        setResult(t('transfer.invalid_bounds', 'No valid placement for this bed. Review the job before sending.'));
        return;
      }
      const [x, y, right, bottom] = bounds.map(n => n.toFixed(3));
      const placement = [t('transfer.bounds', 'Machine coordinates in mm'), 'X ' + x + ' – ' + right, 'Y ' + y + ' – ' + bottom].join(' · ');
      const bed = profile.bed_width_mm + ' × ' + profile.bed_height_mm + ' mm';
      const dimensions = wifi ? '' : [
        t('transfer.panel_size', 'Job size including travel'),
        (bounds[2] - bounds[0]).toFixed(3) + ' × ' + (bounds[3] - bounds[1]).toFixed(3) + ' mm',
      ].join(' ');
      const prompt = [
        profile.name, wifi ? head : t('transfer.usb_origin_check', 'Job “beambench” measures X leftward and Y forward from the rear right. Check for an older file with the same name.'),
        bed, request.address,
        t('transfer.size', 'Job file size in bytes {{bytes}}', { bytes: preview.bytes }),
        placement, dimensions,
        frame ? t('transfer.frame_check', 'Framing starts immediately over unencrypted Wi-Fi. Check the 50 W head, 116 × 116 mm field, clear bed, enclosure and eye protection. Stay at the physical stop. Start experimental pointer framing?')
          : [warning, wifi
            ? t('transfer.confirm_head', 'Have you checked that the {{head}} head is installed and the laser is idle?', { head })
            : t('transfer.confirm', 'Is the laser idle and ready to receive this job?')].join('\n'),
      ].filter(Boolean).join('\n');
      if (!await ask(prompt, { kind: 'warning' })) return;
      if (useLumos.getState().view) return;
      const { bytes, monitor } = await transfer(preview.revision);
      if (monitor) {
        useLumos.setState({ view: monitor });
        return;
      }
      setResult(wifi ? [t('transfer.sent', '{{bytes}} bytes sent. Check the machine panel.', { bytes }), head, placement].join(' · ')
        : [
          t('transfer.usb_check_panel', 'USB write completed. File acceptance is unconfirmed. Check that “beambench” is the new file and verify its placement at the panel before starting.'),
          bed,
          placement, dimensions,
        ].filter(Boolean).join(' · '));
    } catch (error) {
      if (wifi) await restoreLumos();
      const active = useLumos.getState().view;
      if (active) {
        useLumos.setState({ notice: { token: active.token, message: String(error) } });
      } else {
        setResult(String(error));
      }
    } finally {
      setBusy(false);
    }
  }
  return (
    <details className="col-span-full space-y-2 text-label">
      <summary className="cursor-pointer">{fiber ? t('transfer.fiber_wifi', 'Lumos Wi-Fi · Job transfer (Beta)') : wifi ? t('transfer.wifi', 'Lumos Wi-Fi (Experimental)') : t('transfer.usb_staging', 'TopWisdom USB file transfer (Beta)')}</summary>
      <p>{warning}</p>
      {wifi && (
        <TextInput
          stacked
          label={t('transfer.ip', 'Laser IPv4 address')}
          value={address}
          disabled={busy}
          maxLength={15}
          onChange={(value) => {
            setAddress(value);
            setResult('');
          }}
        />
      )}
      {!wifi && <>
        <p className="text-hint text-bb-warning-fg">{t('transfer.stop_warning')}</p>
        <Button disabled={busy} onClick={() => void panelControl(false)}>{t('transfer.stop')}</Button>
        {preset === 'monport_reno45_pro' && <Button disabled={busy || profile.rotary_enabled}
          onClick={() => void panelControl(true)}>{t('transfer.zero')}</Button>}
      </>}
      {!wifi && <Button disabled={busy} onClick={() => void readBoard()}>
        {t('transfer.snapshot_button', 'Read bed and head position')}
      </Button>}
      <Button disabled={busy || (wifi && !address.trim())} onClick={() => void send()}>
        {busy ? wifi ? t('transfer.busy', 'Sending…') : t('transfer.checking') : t('transfer.send', 'Send job file')}
      </Button>
      {fiber && <Button disabled={busy || !address.trim()} onClick={() => void send(true)}>
        {t('transfer.frame', 'Frame bounds (Experimental)')}
      </Button>}
      {result && <p role="status">{result}</p>}
    </details>
  );
}
