/** Hidden webviews can suspend animation frames even when JS is active.
 * Race a timer against the frame so a window hidden mid-request also works. */
export function workspaceFrame(callback: FrameRequestCallback): () => void {
  let active = true;
  let frame: number | undefined;
  const cancel = () => {
    active = false;
    clearTimeout(timer);
    if (frame !== undefined) cancelAnimationFrame(frame);
  };
  const finish = (time: number) => {
    if (!active) return;
    cancel();
    callback(time);
  };
  const timer = setTimeout(() => finish(performance.now()), 100);
  if (typeof requestAnimationFrame === 'function') frame = requestAnimationFrame(finish);
  return cancel;
}

export function waitForWorkspacePaint(): Promise<void> {
  return new Promise((resolve) => {
    workspaceFrame(() => workspaceFrame(() => resolve()));
  });
}
