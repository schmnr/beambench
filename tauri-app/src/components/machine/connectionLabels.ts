/** The detailed connection label for each session state, shared by the local and remote Laser panels. */
export const CONNECTION_LABEL_KEYS: Record<string, string> = {
  disconnected: 'panels.machine.laser.connection.disconnected',
  connecting: 'panels.machine.laser.connection.connecting',
  transport_open: 'panels.machine.laser.connection.transport_open',
  waiting_for_banner: 'panels.machine.laser.connection.waiting_for_banner',
  validating: 'panels.machine.laser.connection.validating',
  ready: 'panels.machine.laser.connection.connected',
  running: 'panels.machine.laser.connection.running',
  paused: 'panels.machine.laser.connection.paused',
  alarm: 'panels.machine.laser.connection.alarm',
  error: 'panels.machine.laser.connection.error',
};
