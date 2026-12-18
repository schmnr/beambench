import type { FC } from 'react';
import { useTranslation } from 'react-i18next';
import type { Notification, NotificationType } from '../../stores/notificationStore';
import { MACHINE_PROFILES_OPEN_EVENT, openFeedbackReport } from '../../feedbackEvents';
import { useMachineStore } from '../../stores/machineStore';
import { useUiStore } from '../../stores/uiStore';
import { CircleCheck, CircleX, Info, TriangleAlert, X } from '../../icons';
import { Button } from './Button';
import { IconButton } from './IconButton';
import type { IconProps, IconWeight } from '../../icons/makeIcon';

/** Status colour: the leading bar and the icon. */
const STATUS: Record<NotificationType, { bar: string; icon: string }> = {
  success: { bar: 'bg-bb-state-ready', icon: 'text-bb-state-ready' },
  error: { bar: 'bg-bb-error', icon: 'text-bb-error-fg' },
  warning: { bar: 'bg-bb-warning', icon: 'text-bb-warning' },
  info: { bar: 'bg-bb-info-border', icon: 'text-bb-info-fg' },
};

const ICONS: Record<NotificationType, FC<IconProps>> = {
  success: CircleCheck,
  error: CircleX,
  warning: TriangleAlert,
  info: Info,
};

const STATUS_ICON_WEIGHT: IconWeight = 'fill';

function isControllerHomingDisabled(
  controllerSettings: Record<string, string> | null | undefined,
): boolean {
  const raw = controllerSettings?.['$22'];
  if (raw === undefined) return false;
  const parsed = Number(raw);
  return Number.isFinite(parsed) && parsed === 0;
}

export function Toast({
  notification,
  onDismiss,
}: {
  notification: Notification;
  onDismiss: (id: string) => void;
}) {
  const { t } = useTranslation();
  const openDiagnostics = () => {
    useUiStore.getState().showPanel('connection_diagnostics');
    onDismiss(notification.id);
  };
  const isConnectionError =
    notification.type === 'error' &&
    /\b(connect|connection|serial|port|grbl|baud|usb)\b/i.test(notification.message);
  const needsHomeAction =
    !notification.actionLabel &&
    !notification.onAction &&
    (notification.type === 'error' || notification.type === 'warning') &&
    (notification.message === t('errors.absolute_move_requires_home') ||
      notification.message === t('errors.machine_zero_requires_home'));
  const homingAllowed = useMachineStore((s) => {
    if (!needsHomeAction) return false;
    const profiles = Array.isArray(s.profiles) ? s.profiles : [];
    const activeProfile =
      profiles.find((profile) => profile.id === s.activeProfileId) ?? profiles[0];
    const runState = s.machineStatus?.run_state;
    const jobState = s.jobProgress?.state;
    const jobActive =
      jobState === 'preparing' ||
      jobState === 'ready_to_run' ||
      jobState === 'running' ||
      jobState === 'paused';
    const controllerHomingDisabled = isControllerHomingDisabled(
      s.controllerSettings ?? s.firstUseRuntime?.controller_settings,
    );
    return (
      s.capabilities?.can_home === true &&
      !controllerHomingDisabled &&
      !jobActive &&
      activeProfile?.rotary_enabled !== true &&
      ((s.sessionState === 'ready' && runState === 'idle') ||
        (s.sessionState === 'alarm' && runState === 'alarm'))
    );
  });

  const StatusIcon = ICONS[notification.type];

  return (
    <div
      className="relative flex max-w-sm items-start gap-2.5 overflow-hidden rounded-[10px] bg-bb-surface-elevated py-2.5 pl-3.5 pr-3 text-label text-bb-text shadow-bb-popover"
      role="alert"
    >
      <span aria-hidden="true" className={`absolute inset-y-0 left-0 w-[3px] ${STATUS[notification.type].bar}`} />
      <StatusIcon size={16} weight={STATUS_ICON_WEIGHT} aria-hidden={true} className={`mt-px shrink-0 ${STATUS[notification.type].icon}`} />
      <span className="flex-1 break-words">{notification.message}</span>
      {notification.actionLabel && notification.onAction ? (
        <Button
          onClick={() => {
            notification.onAction?.();
            onDismiss(notification.id);
          }}
        >
          {notification.actionLabel}
        </Button>
      ) : notification.type === 'error' && notification.message === t('errors.no_active_machine_profile') ? (
        <Button
          onClick={() => {
            window.dispatchEvent(new Event(MACHINE_PROFILES_OPEN_EVENT));
            onDismiss(notification.id);
          }}
        >
          {t('dialog.machine_profile.title')}
        </Button>
      ) : needsHomeAction && homingAllowed ? (
        <Button
          onClick={() => {
            void useMachineStore.getState().home();
            onDismiss(notification.id);
          }}
        >
          {t('panels.machine.jog.home')}
        </Button>
      ) : null}
      {notification.type === 'error' && notification.reportable !== false ? (
        <Button
          onClick={() => {
            openFeedbackReport({
              kind: 'bug',
              title: t('notifications.error_report_title'),
              description: notification.message,
              sourceContext: {
                ...notification.feedbackContext,
                source: 'error_toast',
                error_message: notification.message,
                feature: notification.feedbackContext?.feature ?? 'toast',
                correlation_ts: new Date(notification.createdAt).toISOString(),
              },
            });
            onDismiss(notification.id);
          }}
        >
          {t('notifications.report')}
        </Button>
      ) : null}
      {isConnectionError ? (
        <Button onClick={openDiagnostics}>
          {t('notifications.open_diagnostics')}
        </Button>
      ) : null}
      <IconButton
        size="xs"
        icon={<X size={14} />}
        label={t('notifications.dismiss')}
        onClick={() => onDismiss(notification.id)}
      />
    </div>
  );
}
