import { memo, useEffect, useId, useRef, useState } from 'react';
import { Eye, EyeOff, FolderOpen } from 'lucide-react';
import type { ParamSpec } from '../lib/types';
import { isSliderRange, parseNum, textLength, type FileItem } from '../lib/schema';
import { Segmented, Switch, cx } from '../components/ui';
import { FileField } from './FileField';
import { useApp } from '../lib/app';

export type Setter = (name: string, v: unknown | ((prev: unknown) => unknown)) => void;

export interface FieldProps {
  param: ParamSpec;
  value: unknown;
  error?: string;
  onChange: Setter;
  /** Use mono font for text editors (dev/data tools). */
  mono?: boolean;
  compact?: boolean;
  /** Option value -> why it can't be picked right now. */
  optionIssues?: Record<string, string>;
  /** Why the current value can't work here (shown before Run). */
  warning?: string | null;
}

function FieldShell({ param, id, error, children, inline, extra, descId, warning }: {
  param: ParamSpec; id: string; error?: string; children: React.ReactNode; inline?: boolean; extra?: React.ReactNode; descId: string; warning?: string | null;
}) {
  const asGroup = param.type === 'enum' || param.type === 'file';
  return (
    <div className={cx('field', inline && 'field-inline', error && 'has-error')} data-param={param.name}>
      <div className="field-head">
        {asGroup ? (
          <span className="field-label" id={`${id}-label`}>
            {param.label}
            {param.required && <span className="req" aria-hidden> *</span>}
          </span>
        ) : (
          <label className="field-label" htmlFor={id} id={`${id}-label`}>
            {param.label}
            {param.required && <span className="req" aria-hidden> *</span>}
          </label>
        )}
        {extra}
      </div>
      {inline ? (
        <>
          {children}
          {param.description && <p className="field-desc field-desc-inline" id={descId}>{param.description}</p>}
        </>
      ) : (
        <>
          {children}
          {param.description && <p className="field-desc" id={descId}>{param.description}</p>}
        </>
      )}
      {error ? <p className="field-error" id={`${id}-err`} role="alert">{error}</p> : warning && <p className="field-warn" role="status">{warning}</p>}
    </div>
  );
}

function toHex6(v: string): string {
  let s = v.trim().replace(/^#/, '');
  if (/^[0-9a-f]{3,4}$/i.test(s)) s = s.slice(0, 3).split('').map((c) => c + c).join('');
  if (/^[0-9a-f]{8}$/i.test(s)) s = s.slice(0, 6);
  return /^[0-9a-f]{6}$/i.test(s) ? `#${s.toLowerCase()}` : '#000000';
}

function decimals(n: number): number {
  const m = String(n).match(/\.(\d+)$/);
  return m ? m[1].length : 0;
}

/**
 * A text input for numbers. `type="number"` lets the engine sanitize partial
 * input such as `1.` or `-` to an empty value (WebKitGTK does, which loses the
 * keystroke), so the typed text is kept as-is and only complete numbers are
 * committed as numbers; anything else is committed as text for validation.
 */
function NumberInput({ common, integer, min, max, step, value, placeholder, onChange }: {
  common: Record<string, unknown>; integer: boolean; min?: number; max?: number; step: number;
  value: unknown; placeholder?: string; onChange: (v: unknown) => void;
}) {
  const shown = value === '' || value == null ? '' : String(value);
  const [draft, setDraft] = useState(shown);
  const committed = useRef<unknown>(value);
  useEffect(() => {
    if (!Object.is(value, committed.current)) {
      committed.current = value;
      setDraft(shown);
    }
  }, [value, shown]);

  const commit = (s: string) => {
    const t = s.trim();
    const n = parseNum(t);
    const v = t === '' ? '' : Number.isFinite(n) ? n : s;
    committed.current = v;
    onChange(v);
  };
  const type = (s: string) => { setDraft(s); commit(s); };
  const stepBy = (dir: 1 | -1) => {
    const cur = parseNum(draft);
    const anchor = min ?? 0;
    const places = Math.max(decimals(step), decimals(anchor));
    let next: number;
    if (!Number.isFinite(cur)) next = anchor;
    else {
      // Snap off-step values (e.g. 1.5 in a whole-number field) to the next step in this direction.
      const k = Math.round(((cur - anchor) / step) * 1e9) / 1e9;
      next = Number((anchor + (dir > 0 ? Math.floor(k) + 1 : Math.ceil(k) - 1) * step).toFixed(places));
    }
    if (min != null && next < min) next = min;
    if (max != null && next > max) next = max;
    type(String(next));
  };

  return (
    <input
      {...common}
      className="input input-num"
      type="text"
      role="spinbutton"
      inputMode={integer ? 'numeric' : 'decimal'}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={typeof value === 'number' ? value : undefined}
      autoComplete="off"
      spellCheck={false}
      value={draft}
      placeholder={placeholder}
      onChange={(e) => type(e.target.value)}
      onBlur={() => {
        const n = parseNum(draft);
        if (draft.trim() !== '' && Number.isFinite(n) && String(n) !== draft) setDraft(String(n));
      }}
      onKeyDown={(e) => {
        if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
          e.preventDefault();
          stepBy(e.key === 'ArrowUp' ? 1 : -1);
        }
      }}
    />
  );
}

/**
 * Type-ahead for a closed `<select>`: typed letters pick the first option whose label starts
 * with them, and repeating one letter cycles through its matches. Native support varies by engine
 * (WebKitGTK ignores it), so it is done here for every engine alike.
 */
export function typeAheadMatch(
  select: HTMLSelectElement, key: string, modified: boolean, prev: { text: string; at: number }, now = Date.now(),
): { value: string; buffer: { text: string; at: number } } | null {
  if (modified || key.length !== 1 || key === ' ' && (!prev.text || now - prev.at >= 800)) return null;
  const k = key.toLowerCase();
  const text = now - prev.at < 800 ? prev.text + k : k;
  const opts = Array.from(select.options).filter((o) => !o.disabled);
  const label = (o: HTMLOptionElement) => o.text.trim().toLowerCase();
  const cur = select.selectedIndex;
  const repeat = text.length > 1 && [...text].every((c) => c === k);
  let hit: HTMLOptionElement | undefined;
  if (repeat || text.length === 1) {
    const matches = opts.filter((o) => label(o).startsWith(k));
    hit = matches.find((o) => o.index > cur) ?? matches[0];
  } else {
    hit = opts.find((o) => label(o).startsWith(text));
  }
  return hit ? { value: hit.value, buffer: { text, at: now } } : { value: select.value, buffer: { text, at: now } };
}

export const Field = memo(function Field({ param: p, value, error, onChange, mono, optionIssues, warning }: FieldProps) {
  const id = `f-${useId().replace(/:/g, '')}-${p.name}`;
  const descId = `${id}-desc`;
  const describedBy = [p.description ? descId : '', error ? `${id}-err` : ''].filter(Boolean).join(' ') || undefined;
  const set = (v: unknown) => onChange(p.name, v);
  const common = { id, 'aria-describedby': describedBy, 'aria-invalid': error ? true : undefined, 'aria-required': p.required || undefined };
  const [reveal, setReveal] = useState(false);
  const [pickerError, setPickerError] = useState('');
  const typed = useRef({ text: '', at: 0 });
  const { backend } = useApp();

  switch (p.type) {
    case 'boolean':
      return (
        <div className={cx('field field-switch', error && 'has-error')} data-param={p.name}>
          <div className="switch-row">
            <label className="field-label" htmlFor={id}>{p.label}</label>
            <Switch id={id} checked={!!value} onChange={set} describedBy={describedBy} disabled={!!p.unavailable && !value} />
          </div>
          {p.description && <p className="field-desc" id={descId}>{p.description}</p>}
          {error ? <p className="field-error" id={`${id}-err`}>{error}</p> : p.unavailable && <p className="field-warn" role="status">{warning ?? p.unavailable}</p>}
        </div>
      );

    case 'enum': {
      if (p.multi) {
        const arr = Array.isArray(value) ? (value as string[]) : [];
        return (
          <FieldShell param={p} id={id} error={error} descId={descId} warning={warning}>
            <div className="chips" role="group" aria-labelledby={`${id}-label`} aria-describedby={describedBy}>
              {p.options.map((o) => {
                const on = arr.includes(o.value);
                const issue = optionIssues?.[o.value];
                return (
                  <label key={o.value} className={cx('chip', on && 'is-on', issue && 'is-disabled')} title={issue}>
                    <input type="checkbox" checked={on} disabled={!!issue && !on} onChange={() => set(on ? arr.filter((x) => x !== o.value) : [...arr, o.value])} />
                    <span>{o.label}</span>
                  </label>
                );
              })}
            </div>
          </FieldShell>
        );
      }
      const typeAhead = (e: React.KeyboardEvent<HTMLSelectElement>) => {
        const next = typeAheadMatch(e.currentTarget, e.key, e.ctrlKey || e.metaKey || e.altKey, typed.current);
        if (!next) return;
        e.preventDefault();
        typed.current = next.buffer;
        if (next.value !== String(value ?? '')) set(next.value);
      };
      const short = p.options.length <= 4 && p.options.every((o) => o.label.length <= 22);
      const allowEmpty = !p.required && p.default == null;
      return (
        <FieldShell param={p} id={id} error={error} descId={descId} warning={warning}>
          {short && !allowEmpty ? (
            <Segmented wrap label={p.label} id={id} value={String(value ?? '')} onChange={set} options={p.options.map((o) => ({ value: o.value, label: o.label, title: optionIssues?.[o.value], disabled: !!optionIssues?.[o.value] }))} />
          ) : (
            <div className="select-wrap">
              <select className="select" {...common} aria-labelledby={`${id}-label`} value={String(value ?? '')} onChange={(e) => set(e.target.value)} onKeyDown={typeAhead}>
                {allowEmpty && <option value="">—</option>}
                {p.options.map((o) => {
                  const issue = optionIssues?.[o.value];
                  return <option key={o.value} value={o.value} disabled={!!issue && o.value !== String(value ?? '')} title={issue}>{issue ? `${o.label} (unavailable)` : o.label}</option>;
                })}
              </select>
            </div>
          )}
        </FieldShell>
      );
    }

    case 'integer':
    case 'number': {
      const slider = isSliderRange(p);
      const span = (p.max ?? 100) - (p.min ?? 0);
      const step = p.type === 'integer' ? 1 : p.type === 'number' && p.step ? p.step : span <= 2 ? 0.01 : span <= 20 ? 0.1 : 1;
      const num = value === '' || value == null ? '' : String(value);
      const placeholder = p.min != null && p.max != null ? `${p.min}–${p.max}` : p.min != null ? `≥ ${p.min}` : p.max != null ? `≤ ${p.max}` : undefined;
      return (
        <FieldShell param={p} id={id} error={error} descId={descId}>
          <div className={cx('num-row', slider && 'has-slider')}>
            {slider && (
              <input
                type="range"
                className="range"
                min={p.min}
                max={p.max}
                step={step}
                value={num === '' || isNaN(Number(num)) ? (p.default as number) ?? p.min : Number(num)}
                onChange={(e) => set(Number(e.target.value))}
                aria-label={`${p.label} slider`}
                tabIndex={-1}
                style={{ ['--pct' as any]: `${(((Number(num || p.min) - p.min!) / span) * 100).toFixed(1)}%` }}
              />
            )}
            <NumberInput
              common={common}
              integer={p.type === 'integer'}
              min={p.min}
              max={p.max}
              step={step}
              value={value}
              placeholder={placeholder}
              onChange={set}
            />
          </div>
        </FieldShell>
      );
    }

    case 'color': {
      const s = String(value ?? '');
      return (
        <FieldShell param={p} id={id} error={error} descId={descId}>
          <div className="color-row">
            <input type="color" className="color-swatch" value={toHex6(s || '#000000')} onChange={(e) => set(e.target.value)} aria-label={`${p.label} picker`} />
            <input {...common} className="input mono" value={s} onChange={(e) => set(e.target.value)} placeholder="#rrggbb" spellCheck={false} maxLength={9} />
          </div>
        </FieldShell>
      );
    }

    case 'secret':
      return (
        <FieldShell param={p} id={id} error={error} descId={descId}>
          <div className="input-group">
            <input {...common} className="input mono" type={reveal ? 'text' : 'password'} value={String(value ?? '')} onChange={(e) => set(e.target.value)} autoComplete="off" spellCheck={false} />
            <button type="button" className="input-addon" onClick={() => setReveal((r) => !r)} aria-label={reveal ? 'Hide value' : 'Show value'} aria-pressed={reveal}>
              {reveal ? <EyeOff size={15} aria-hidden /> : <Eye size={15} aria-hidden />}
            </button>
          </div>
        </FieldShell>
      );

    case 'json': {
      const s = String(value ?? '');
      let ok: boolean | null = null;
      if (s.trim()) { try { JSON.parse(s); ok = true; } catch { ok = false; } }
      return (
        <FieldShell
          param={p}
          id={id}
          error={error}
          descId={descId}
          extra={<span className={cx('syntax-tag', ok === false && 'is-bad', ok && 'is-ok')}>{ok === false ? 'invalid JSON' : 'JSON'}</span>}
        >
          <textarea {...common} className="textarea mono code" rows={5} value={s} onChange={(e) => set(e.target.value)} spellCheck={false} placeholder="[ ]" />
        </FieldShell>
      );
    }

    case 'path': {
      const s = String(value ?? '');
      const pick = backend.pickPath;
      const localFolder = backend.mode === 'browser';
      return (
        <FieldShell param={p} id={id} error={error} descId={descId}>
          <div className={cx('input-group', localFolder && 'browser-folder-field')}
            onDragOver={localFolder ? e => e.preventDefault() : undefined}
            onDrop={localFolder ? async e => {
              e.preventDefault();
              setPickerError('');
              try {
                if (e.dataTransfer.items.length !== 1) throw new Error('Drop one folder at a time.');
                const item = e.dataTransfer.items[0] as DataTransferItem & {
                  getAsFileSystemHandle?: () => Promise<FileSystemHandle | null>;
                };
                const handle = await item?.getAsFileSystemHandle?.();
                if (handle?.kind !== 'directory' || !backend.acceptFolder) throw new Error('Drop one folder here, or use Browse.');
                set(backend.acceptFolder(handle as FileSystemDirectoryHandle));
              } catch (err) { setPickerError(err instanceof Error ? err.message : String(err)); }
            } : undefined}>
            <input {...common} className="input mono" value={localFolder ? backend.pathLabel?.(s) ?? '' : s} readOnly={localFolder} onChange={(e) => set(e.target.value)} placeholder={localFolder ? 'Choose or drop a folder' : p.kind === 'dir' ? '/path/to/folder' : '/path/to/file'} spellCheck={false} />
            {pick && (
              <button type="button" className="input-addon input-addon-text" onClick={async () => {
                setPickerError('');
                try { const r = await pick.call(backend, p.kind); if (r) set(r); }
                catch (err) { setPickerError(err instanceof Error ? err.message : String(err)); }
              }}>
                <FolderOpen size={14} aria-hidden /> Browse
              </button>
            )}
          </div>
          {pickerError && <p role="alert" className="field-desc">{pickerError}</p>}
          {localFolder && <p className="field-desc">The tool reads a private copy of this folder. Up to 128 MiB and 4,096 entries per run.</p>}
          {backend.mode === 'server' && <p className="field-desc">A path on the server. Only folders the administrator allowed can be used.</p>}
        </FieldShell>
      );
    }

    case 'file':
      return (
        <FieldShell param={p} id={id} error={error} descId={descId}>
          <FileField param={p} items={(value as FileItem[]) ?? []} onChange={onChange} labelledBy={`${id}-label`} describedBy={describedBy} invalid={!!error} />
        </FieldShell>
      );

    case 'text':
    default: {
      const t = p.type === 'text' ? p : null;
      const s = String(value ?? '');
      const isMono = mono || !!t?.syntax;
      const max = t?.max_len;
      const len = max ? textLength(s) : s.length;
      const over = !!max && len > max;
      const counter = (show: boolean) => show && (
        <span className={cx('char-count', over && 'is-over')} aria-live={over ? 'polite' : undefined}>
          {len.toLocaleString()}{max ? ` / ${max.toLocaleString()}` : ''}
        </span>
      );
      if (t?.multiline) {
        const onDrop = async (e: React.DragEvent<HTMLTextAreaElement>) => {
          const f = e.dataTransfer.files?.[0];
          if (f && f.size < 5_000_000) {
            e.preventDefault();
            set(await f.text());
          }
        };
        return (
          <FieldShell
            param={p}
            id={id}
            error={error}
            descId={descId}
            extra={
              <span className="field-meta">
                {t.syntax && <span className="syntax-tag">{t.syntax}</span>}
                {counter(s.length > 0)}
              </span>
            }
          >
            <textarea
              {...common}
              className={cx('textarea', isMono && 'mono code')}
              rows={s.split('\n').length > 8 ? 14 : 8}
              value={s}
              placeholder={t.placeholder ?? (isMono ? undefined : 'Type or paste text, or drop a text file')}
              onChange={(e) => set(e.target.value)}
              onDrop={onDrop}
              spellCheck={!isMono}
            />
          </FieldShell>
        );
      }
      return (
        <FieldShell param={p} id={id} error={error} descId={descId} extra={counter(!!max && len >= max * 0.8)}>
          <input {...common} className={cx('input', isMono && 'mono')} value={s} placeholder={t?.placeholder} onChange={(e) => set(e.target.value)} spellCheck={!isMono} />
        </FieldShell>
      );
    }
  }
});
