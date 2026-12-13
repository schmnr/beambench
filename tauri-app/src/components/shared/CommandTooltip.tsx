import type { ReactElement } from 'react';
import { useAppStore } from '../../stores/appStore';
import { getEffectiveHotkey, type CustomHotkeys } from '../../commands/commandRegistry';
import { formatHotkeyLabel } from '../../commands/hotkeyLabel';
import { isMacPlatform } from '../../utils/platform';
import { Tooltip } from './Tooltip';

const EMPTY_CUSTOM_HOTKEYS: CustomHotkeys = {};

/** Tooltip that looks up the command's current shortcut. Only mounted when a commandId is given, so plain buttons never subscribe to the store. */
export function CommandTooltip({ label, commandId, children }: { label: string; commandId: string; children: ReactElement }) {
  const customHotkeys = useAppStore((s) => s.settings?.custom_hotkeys ?? EMPTY_CUSTOM_HOTKEYS);
  const spec = getEffectiveHotkey(commandId, customHotkeys);
  return (
    <Tooltip label={label} shortcut={spec ? formatHotkeyLabel(spec, isMacPlatform()) : null}>
      {children}
    </Tooltip>
  );
}
