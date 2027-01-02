import { memo, useEffect, useState } from 'react';
import { ChevronRight } from 'lucide-react';
import type { ParamSpec } from '../lib/types';
import { effectiveParam, isVisible, optionIssue, valueIssue, withLimits, type FormErrors, type FormValues } from '../lib/schema';
import { Field, type Setter } from './Field';

export const ParamForm = memo(function ParamForm({ params, values, errors, onChange, mono, exclude, idPrefix = 'form', resetKey }: {
  params: ParamSpec[];
  values: FormValues;
  errors: FormErrors;
  onChange: Setter;
  mono?: boolean;
  exclude?: string[];
  idPrefix?: string;
  /** Changing it collapses Advanced again (the form was reset). */
  resetKey?: number;
}) {
  const visible = params.filter((p) => !exclude?.includes(p.name) && isVisible(p, values, params));
  const main = visible.filter((p) => !p.advanced);
  const adv = visible.filter((p) => p.advanced);
  const advHasError = adv.some((p) => errors[p.name]);
  const changed = adv.filter((p) => p.type !== 'file' && JSON.stringify(values[p.name] ?? '') !== JSON.stringify(p.default ?? (p.type === 'boolean' ? false : ''))).length;
  const [open, setOpen] = useState(false);
  const isOpen = open || advHasError;
  useEffect(() => setOpen(false), [resetKey]);

  // Options this install (or the current values) can't do: disabled with the reason, and a warning when one is picked.
  const extra = (p: ParamSpec) => {
    const warning = valueIssue(p, values, params);
    if (p.type !== 'enum') return warning ? { warning } : {};
    const issues: Record<string, string> = {};
    for (const o of p.options) {
      const i = optionIssue(o, values, params);
      if (i) issues[o.value] = i;
    }
    return Object.keys(issues).length || warning ? { optionIssues: issues, warning } : {};
  };

  if (!params.length) return null;
  return (
    <div className="param-form">
      {main.map((p) => (
        <Field key={p.name} param={withLimits(effectiveParam(p, values), values)} value={values[p.name]} error={errors[p.name]} onChange={onChange} mono={mono} {...extra(p)} />
      ))}
      {adv.length > 0 && (
        <div className="advanced">
          <button
            type="button"
            className="advanced-toggle"
            aria-expanded={isOpen}
            aria-controls={`${idPrefix}-adv`}
            onClick={() => setOpen((o) => !o)}
          >
            <ChevronRight size={14} aria-hidden className="chev" />
            Advanced options
            <span className="advanced-count">{adv.length}{changed ? ` · ${changed} changed` : ''}</span>
          </button>
          {isOpen && (
            <div className="advanced-body" id={`${idPrefix}-adv`}>
              {adv.map((p) => (
                <Field key={p.name} param={withLimits(effectiveParam(p, values), values)} value={values[p.name]} error={errors[p.name]} onChange={onChange} mono={mono} {...extra(p)} />
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
});
