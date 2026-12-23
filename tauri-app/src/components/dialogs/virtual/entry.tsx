import { lazy, Suspense } from 'react';
import { create } from 'zustand';

// Deliberately absent from the command registry and from production bundles.
// Both menu paths share the lock even while the developer dialog is loading.
function createTestCenter() {
  const Dialog = lazy(() => import('../VirtualMachineDialog').then(({ VirtualMachineDialog }) => ({
    default: VirtualMachineDialog,
  })));
  const useVisible = create<boolean>(() => false);
  function Host() {
    const visible = useVisible();
    return visible ? (
      <Suspense fallback={null}>
        <Dialog onClose={() => useVisible.setState(false)} />
      </Suspense>
    ) : null;
  }
  return {
    title: 'Virtual Machine Test Center',
    commandId: 'help.virtual_machine',
    open: () => useVisible.setState(true),
    isOpen: useVisible.getState,
    Host,
  };
}

export const testCenter = import.meta.env.DEV && import.meta.env.VITE_BEAMBENCH_TEST_CENTER === '1'
  ? createTestCenter()
  : null;
