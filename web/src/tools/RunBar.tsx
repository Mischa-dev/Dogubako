import { useEffect, useState } from 'react';
import { Play, Square, RotateCcw, History } from 'lucide-react';
import type { ToolForm } from './useToolForm';
import { formatDuration } from '../lib/format';
import { Button, Kbd, ProgressBar, cx, modKey } from '../components/ui';
import { useApp } from '../lib/app';
import { prefs, useStore } from '../lib/store';

function useElapsed(startedAt: number | null, running: boolean) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    if (!running) return;
    const t = window.setInterval(() => setNow(Date.now()), 250);
    return () => window.clearInterval(t);
  }, [running]);
  return startedAt ? Math.max(0, (running ? now : Date.now()) - startedAt) : 0;
}

/** Clears the form, its result and any errors. Shown whenever there is something to clear. */
export function ResetButton({ form }: { form: ToolForm }) {
  if (form.job.running || !form.dirty) return null;
  return <Button variant="ghost" size="sm" icon={RotateCcw} onClick={form.reset} className="run-reset">Reset</Button>;
}

/** Live tools re-run on their own without saving to History; say so, and how to save a run. */
export function LiveNote({ action = 'Run now' }: { action?: string }) {
  const { backend } = useApp();
  const { history } = useStore(prefs);
  const off = backend.mode !== 'server' && history === false;
  return (
    <p className="live-note">
      <History size={12} aria-hidden />
      {off
        ? <span>Live results update automatically. History is off (Settings → Keep run history), so no run is saved.</span>
        : <span>Live results update automatically and aren't saved to History. <strong>{action}</strong> ({modKey}+Enter) saves a run.</span>}
    </p>
  );
}

/** Labels of the fields whose errors are on screen and block a run. */
export function invalidFieldLabels(form: Pick<ToolForm, 'tool' | 'errors' | 'shownErrors'>): string[] {
  return form.tool.params.filter((p) => form.shownErrors[p.name] && form.errors[p.name]).map((p) => p.label || p.name);
}

export function RunBar({ form, label = 'Run', disabled, disabledReason, secondary, onRun, live }: {
  form: ToolForm;
  label?: string;
  /** A live tool: its auto-runs are not recorded, so explain that Run saves one. */
  live?: boolean;
  disabled?: boolean;
  disabledReason?: string;
  secondary?: React.ReactNode;
  onRun?: () => void;
}) {
  const { job } = form;
  const elapsed = useElapsed(job.startedAt, job.running);
  // A live re-run in flight does not block Run, which replaces it with a recorded run.
  const busy = job.running && !job.live;
  const j = job.job;
  const status = job.running
    ? j?.status === 'queued' ? 'Queued…' : j?.message || (j?.progress != null ? `Working… ${Math.round(j.progress * 100)}%` : 'Working…')
    : '';
  const invalid = invalidFieldLabels(form);
  const invalidReason = invalid.length === 1 ? `Fix ${invalid[0]} to run` : invalid.length ? `Fix ${invalid.length} fields to run` : undefined;
  const blocked = disabled || invalid.length > 0;
  const reason = (disabled ? disabledReason : undefined) ?? invalidReason;
  return (
    <div className="run-bar">
      <div className="run-bar-main">
        {busy ? (
          <Button variant="secondary" icon={Square} onClick={() => void job.cancel()}>Cancel</Button>
        ) : (
          <Button
            variant="primary"
            icon={Play}
            onClick={() => (onRun ? onRun() : void form.run())}
            disabled={blocked}
            title={reason ?? `${label} (${modKey}+Enter)`}
            aria-keyshortcuts="Control+Enter Meta+Enter"
          >
            {label}
          </Button>
        )}
        {!busy && <span className="run-hint" aria-hidden><Kbd>{modKey}</Kbd><Kbd>↵</Kbd></span>}
        {secondary}
        <ResetButton form={form} />
      </div>
      <div className="run-bar-status" aria-live="polite" role="status">
        {job.running && (
          <>
            <div className="run-progress">
              <ProgressBar value={j?.progress ?? undefined} label="Job progress" />
            </div>
            <span className="run-msg">{status}</span>
            <span className="run-time mono">{formatDuration(elapsed)}</span>
          </>
        )}
        {!job.running && blocked && reason && <span className={cx('run-msg', invalid.length && !disabled ? 'run-msg-error' : 'muted')}>{reason}</span>}
      </div>
      {live && <LiveNote action={label} />}
    </div>
  );
}
