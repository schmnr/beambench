import { useState } from 'react';
import { ask } from '@tauri-apps/plugin-dialog';
import { invoke } from '@tauri-apps/api/core';
import { useTranslation } from 'react-i18next';
import type { SessionJobOptions } from '../../types/jobOptions';
import type { MachineProfile } from '../../types/machine';
import { useRemoteHostStore } from '../../stores/remoteHostStore';
import { TextInput } from '../shared/TextInput';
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
  const wifi = ['wecreat_lumos_fiber_50w', 'wecreat_lumos_diode_10w'].includes(preset);
  if (remote || (!wifi && !['monport_reno45_pro', 'monport_reno65_pro'].includes(preset))) return null;
  const warning = wifi
    ? t('transfer.lumos_warning', 'Use a trusted local network. Transfer is unencrypted. Verify the installed head yourself. The controller does not confirm it. Check focus and job. The new file replaces the pending file. Start only with the machine button.')
    : t('transfer.topwisdom_warning', 'Verify the controller is idle at its panel. USB sends to controller memory only. Job state and acceptance cannot be verified. No Start command will be sent.');
  async function send() {
    if (busy) return;
    setBusy(true);
    setResult('');
    try {
      const request = {
        profile_id: profile.id, preset, project_id: projectId, options,
        address: wifi ? address.trim() : null,
      };
      function transfer(reviewed: string | null) {
        return invoke<{ bytes: number; revision: string }>('send_device_file', { request: { ...request, reviewed } });
      }
      const preview = await transfer(null);
      const head = preset === 'wecreat_lumos_fiber_50w' ? t('transfer.fiber', '50 W fiber') : t('transfer.diode', '10 W diode');
      const prompt = [
        profile.name, wifi ? head : '', address,
        t('transfer.size', 'Job file size in bytes {{bytes}}', { bytes: preview.bytes }),
        warning, t('transfer.confirm', 'Is the laser idle and ready to receive this job?'),
      ].filter(Boolean).join('\n');
      if (!await ask(prompt, { kind: 'warning' })) return;
      const { bytes } = await transfer(preview.revision);
      setResult(t('transfer.sent', '{{bytes}} bytes sent. Check the machine panel.', { bytes }));
    } catch (error) {
      setResult(String(error));
    } finally {
      setBusy(false);
    }
  }
  return (
    <details className="col-span-full space-y-2 text-label">
      <summary className="cursor-pointer">{wifi ? t('transfer.wifi', 'Lumos Wi-Fi (Experimental)') : t('transfer.usb', 'TopWisdom USB (Experimental)')}</summary>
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
      <Button disabled={busy || (wifi && !address.trim())} onClick={() => void send()}>
        {busy ? t('transfer.busy', 'Sending…') : t('transfer.send', 'Send job file')}
      </Button>
      {result && <p role="status">{result}</p>}
    </details>
  );
}
