import type { EnumOption, ParamSpec, ShowIf, ToolInfo } from './types';
import type { FileRef } from './backend/types';

/** A file in a form value: either uploading or ready (with ref). */
export interface FileItem {
  key: string;
  name: string;
  size: number;
  mime: string;
  ref?: string;
  status: 'uploading' | 'ready' | 'error';
  progress?: number;
  error?: string;
  /** Local object URL for instant previews (revoked on removal). */
  localUrl?: string;
}

export type FormValues = Record<string, unknown>;
export type FormErrors = Record<string, string>;

export function fileItemFromRef(r: FileRef): FileItem {
  return { key: `${r.ref}:${Math.random().toString(36).slice(2, 7)}`, name: r.name, size: r.size, mime: r.mime, ref: r.ref, status: 'ready' };
}

/** Initial value for one param. */
export function defaultFor(p: ParamSpec): unknown {
  switch (p.type) {
    case 'file':
      return [];
    case 'boolean':
      return p.default ?? false;
    case 'enum':
      if (p.multi) return Array.isArray(p.default) ? p.default : p.default != null ? [p.default] : [];
      return p.default ?? (p.required && p.options[0] ? p.options[0].value : '');
    case 'integer':
    case 'number':
      return p.default ?? '';
    case 'json':
      return p.default != null ? (typeof p.default === 'string' ? p.default : JSON.stringify(p.default, null, 2)) : '';
    case 'color':
      return p.default ?? '';
    default:
      return p.default ?? '';
  }
}

export function defaultValues(tool: Pick<ToolInfo, 'params'>): FormValues {
  const v: FormValues = {};
  for (const p of tool.params) v[p.name] = defaultFor(p);
  return v;
}

const looseEq = (a: unknown, b: unknown) => a === b || String(a) === String(b);

/** Whether a param should be shown given current values (show_if, recursively). */
export function isVisible(p: ParamSpec, values: FormValues, all?: ParamSpec[], depth = 0): boolean {
  if (!p.show_if) return true;
  return shownUnder(p.show_if, values, all, depth);
}

/** Whether a condition holds, with each parameter it reads visible itself. */
function shownUnder(cond: ShowIf, values: FormValues, all: ParamSpec[] | undefined, depth: number): boolean {
  const parent = all && depth < 5 ? all.find((x) => x.name === cond.param) : undefined;
  const base = matches(cond, values)
    && (!parent || isVisible(parent, values, all, depth + 1))
    && (cond.also ?? []).every((c) => shownUnder(c, values, all, depth));
  return base || (cond.or ?? []).some((c) => shownUnder(c, values, all, depth));
}

function matches(cond: ShowIf, values: FormValues): boolean {
  const cur = values[cond.param];
  const vals = cond.values ?? [];
  return Array.isArray(cur) ? cur.some((c) => vals.some((v) => looseEq(c, v))) : vals.some((v) => looseEq(cur, v));
}

/** Whether a condition holds for these values (its `also` and `or` parts included). */
export function holds(cond: ShowIf, values: FormValues): boolean {
  return (matches(cond, values) && (cond.also ?? []).every((c) => holds(c, values)))
    || (cond.or ?? []).some((c) => holds(c, values));
}

/** The param as the current values make it: required by `required_if`, one file by `single_if`. */
export function effectiveParam(p: ParamSpec, values: FormValues): ParamSpec {
  let q = p;
  if (p.required_if && !p.required && holds(p.required_if, values)) q = { ...q, required: true };
  if (q.type === 'file' && q.multiple && q.single_if && holds(q.single_if, values)) q = { ...q, multiple: false };
  return q;
}

/** A numeric param's maximum under the current values (its max_if caps applied). */
export function effectiveMax(p: ParamSpec, values: FormValues): number | undefined {
  if (p.type !== 'integer' && p.type !== 'number') return undefined;
  let max = p.max;
  for (const cap of p.max_if ?? []) {
    const lifted = cap.unless_set?.some((q) => values[q] != null && values[q] !== '');
    if (!lifted && matches(cap, values) && (max == null || cap.max < max)) max = cap.max;
  }
  return max;
}

/** The param as the form should show it now: numeric maximums lowered by max_if. */
export function withLimits(p: ParamSpec, values: FormValues): ParamSpec {
  if ((p.type !== 'integer' && p.type !== 'number') || !p.max_if?.length) return p;
  const max = effectiveMax(p, values);
  return max === p.max ? p : { ...p, max };
}

/** Why an enum option can't be used right now (install capability or another param's value), or null. */
export function optionIssue(o: EnumOption, values: FormValues, all?: ParamSpec[]): string | null {
  if (o.unavailable) return o.unavailable;
  if (o.only_if && !matches(o.only_if, values)) {
    const dep = all?.find((x) => x.name === o.only_if!.param);
    const cur = values[o.only_if.param];
    const curLabel = dep?.type === 'enum' ? dep.options.find((x) => looseEq(x.value, cur))?.label : undefined;
    return curLabel ? `Not available with ${curLabel}` : `Not available with this ${dep?.label ?? o.only_if.param}`;
  }
  return null;
}

/** Why the param's current value can't work here, or null. */
export function valueIssue(p: ParamSpec, values: FormValues, all?: ParamSpec[]): string | null {
  const v = values[p.name];
  if (p.unavailable && !isEmpty(v) && v !== false) return p.unavailable;
  if (p.type !== 'enum') return null;
  const chosen = Array.isArray(v) ? v : isEmpty(v) ? [] : [v];
  for (const c of chosen) {
    const o = p.options.find((x) => looseEq(x.value, c));
    const issue = o && optionIssue(o, values, all);
    if (issue) return `${o.label}: ${issue}`;
  }
  return null;
}

const DECIMAL = /^[-+]?(\d+\.?\d*|\.\d+)(e[-+]?\d+)?$/i;

/** Parse a number param value; text that is not a plain decimal (`0x3`, `1.2.3`, `Infinity`) is NaN. */
export function parseNum(v: unknown): number {
  if (typeof v === 'number') return v;
  const t = String(v).trim();
  return DECIMAL.test(t) ? Number(t) : NaN;
}

export function isEmpty(v: unknown): boolean {
  return v == null || v === '' || (Array.isArray(v) && v.length === 0);
}

/** Validate visible params. Returns map param -> message. */
const utf8 = new TextEncoder();

/** Text length as the engine counts it (UTF-8 bytes), so the form's limit matches the server's. */
export function textLength(s: string): number {
  // eslint-disable-next-line no-control-regex
  return /^[\x00-\x7f]*$/.test(s) ? s.length : utf8.encode(s).length;
}

export function textLengthError(s: string, max: number): string | undefined {
  const n = textLength(s);
  if (n <= max) return undefined;
  const over = (n - max).toLocaleString();
  const unit = n === s.length ? 'characters' : 'bytes';
  return `Too long: ${n.toLocaleString()} of ${max.toLocaleString()} ${unit} allowed. Remove ${over} to run.`;
}

export function validate(tool: Pick<ToolInfo, 'params'>, values: FormValues): FormErrors {
  const errs: FormErrors = {};
  for (const raw of tool.params) {
    if (!isVisible(raw, values, tool.params)) continue;
    const p = effectiveParam(raw, values);
    const v = values[p.name];
    if (p.type === 'file') {
      const items = (v as FileItem[] | undefined) ?? [];
      if (items.some((i) => i.status === 'uploading')) { errs[p.name] = 'Waiting for upload to finish'; continue; }
      if (items.some((i) => i.status === 'error')) { errs[p.name] = 'Remove files that failed to upload'; continue; }
      if (p.required && !items.some((i) => i.status === 'ready')) errs[p.name] = p.multiple ? 'Add at least one file' : 'Choose a file';
      continue;
    }
    if (isEmpty(v)) {
      if (p.required && p.type !== 'boolean') errs[p.name] = 'Required';
      continue;
    }
    const issue = valueIssue(p, values, tool.params);
    if (issue) { errs[p.name] = issue; continue; }
    if (p.type === 'integer' || p.type === 'number') {
      const n = parseNum(v);
      if (!Number.isFinite(n)) { errs[p.name] = 'Enter a number'; continue; }
      if (p.type === 'integer' && !Number.isInteger(n)) { errs[p.name] = 'Enter a whole number'; continue; }
      if (p.min != null && n < p.min) { errs[p.name] = `Must be at least ${p.min}`; continue; }
      const max = effectiveMax(p, values);
      if (max != null && n > max) { errs[p.name] = `Must be at most ${max}`; continue; }
    }
    if (p.type === 'json') {
      try { JSON.parse(String(v)); } catch (e) { errs[p.name] = `Invalid JSON: ${(e as Error).message}`; }
    }
    if (p.type === 'color' && !/^#?([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/i.test(String(v).trim())) {
      errs[p.name] = 'Use a hex color like #3366ff';
    }
    if (p.type === 'text' && p.max_len) {
      const err = textLengthError(String(v), p.max_len);
      if (err) errs[p.name] = err;
    }
  }
  return errs;
}

/** Convert form values into API params: drop hidden/empty, coerce numbers, parse JSON, map files to refs. */
export function toRunParams(tool: Pick<ToolInfo, 'params'>, values: FormValues): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const raw of tool.params) {
    if (!isVisible(raw, values, tool.params)) continue;
    const p = effectiveParam(raw, values);
    const v = values[p.name];
    switch (p.type) {
      case 'file': {
        const refs = ((v as FileItem[]) ?? []).filter((i) => i.status === 'ready' && i.ref).map((i) => i.ref!);
        if (!refs.length) break;
        out[p.name] = p.multiple ? refs : refs[0];
        break;
      }
      case 'integer':
      case 'number':
        if (!isEmpty(v) && Number.isFinite(parseNum(v))) out[p.name] = parseNum(v);
        break;
      case 'boolean':
        out[p.name] = !!v;
        break;
      case 'json':
        if (!isEmpty(v)) { try { out[p.name] = JSON.parse(String(v)); } catch { out[p.name] = v; } }
        break;
      case 'enum':
        // An explicitly empty selection is sent as [] so the engine does not
        // substitute the default (e.g. no allowed actions for pdf.protect).
        if (p.multi) { if (Array.isArray(v)) out[p.name] = v; }
        else if (!isEmpty(v)) out[p.name] = v;
        break;
      case 'text':
        // An explicitly cleared field with a non-empty default is sent as ''
        // so the engine does not restore the default (e.g. an empty separator).
        if (typeof v === 'string' && (v !== '' || p.required || (p.default != null && p.default !== ''))) out[p.name] = v;
        break;
      case 'secret':
        if (typeof v === 'string' && (v !== '' || p.required)) out[p.name] = v;
        break;
      default:
        if (!isEmpty(v)) out[p.name] = typeof v === 'string' ? v.trim() : v;
    }
  }
  return out;
}

/** Reverse of toRunParams for re-opening a job: file refs stay as pending refs to be described. */
export function fromRunParams(tool: Pick<ToolInfo, 'params'>, params: Record<string, unknown>): { values: FormValues; fileRefs: Record<string, string[]> } {
  const values = defaultValues(tool);
  const fileRefs: Record<string, string[]> = {};
  for (const p of tool.params) {
    // Secrets are never stored in history (they come back masked): leave
    // the field empty so a re-run cannot submit the mask as the value.
    if (!(p.name in params) || p.type === 'secret') continue;
    const v = params[p.name];
    if (p.type === 'file') {
      fileRefs[p.name] = (Array.isArray(v) ? v : [v]).filter((x): x is string => typeof x === 'string');
    } else if (p.type === 'json') {
      values[p.name] = typeof v === 'string' ? v : JSON.stringify(v, null, 2);
    } else {
      values[p.name] = v;
    }
  }
  return { values, fileRefs };
}

/** Values without file params (for persisting "remembered" params). */
export function persistableValues(tool: Pick<ToolInfo, 'params'>, values: FormValues, local = false): FormValues {
  const out: FormValues = {};
  for (const p of tool.params) if (p.type !== 'file' && p.type !== 'secret' && !(local && p.type === 'path')) out[p.name] = values[p.name];
  return out;
}

/** Whether a numeric param is a bounded range suitable for a slider. */
export function isSliderRange(p: ParamSpec): boolean {
  if (p.type !== 'integer' && p.type !== 'number') return false;
  if (p.min == null || p.max == null) return false;
  const span = p.max - p.min;
  return span > 0 && span <= 1000 && (p.type === 'number' || span >= 4);
}
