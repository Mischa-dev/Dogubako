import { createContext, useContext, useLayoutEffect } from 'react';
import type { FileItem } from '../lib/schema';

interface ModeState {
  readonly files: readonly FileItem[];
  readonly busy: boolean;
}

export const ModeHandoff = createContext<{
  input?: readonly FileItem[];
  report(state: ModeState): void;
} | null>(null);

/** Only the active variant reports. Keep the last committed state for the switch action. */
export function useReportModeState(files: readonly FileItem[], busy: boolean) {
  const handoff = useContext(ModeHandoff);
  useLayoutEffect(() => {
    handoff?.report({ files: files.filter((file) => file.status === 'ready' && !!file.ref),
      busy: busy || files.some((file) => file.status === 'uploading') });
  }, [handoff, files, busy]);
}
