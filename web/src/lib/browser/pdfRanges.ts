import { invalid } from './types';

/** Dogubako's 1-based page syntax (crates/tools-docs/src/ranges.rs). */
export function pdfPages(spec: string, count: number, param: string): number[] {
  const atom = (source: string) => {
    const text = source.trim().toLowerCase();
    if (text === 'z') return count;
    const match = /^(r?)(\d+)$/.exec(text);
    if (!match) invalid(param, `'${source}' is not a page number`);
    const n = Number(match[2]);
    if (n < 1 || n > count) invalid(param, `'${source}' is outside the document (1-${count})`);
    return match[1] ? count - n + 1 : n;
  };
  if (!count) invalid(param, 'The document has no pages');
  const pages: number[] = [];
  for (const item of spec.split(',')) {
    const [range, parity, ...extra] = item.toLowerCase().split(':').map(s => s.trim());
    if (extra.length || (parity !== undefined && parity !== 'even' && parity !== 'odd')) {
      invalid(param, 'Page modifiers must be :odd or :even');
    }
    const [first, last, ...rest] = range.split('-');
    if (rest.length) invalid(param, `Invalid page range '${range}'`);
    const start = atom(first);
    const end = last === undefined ? start : atom(last);
    const step = start <= end ? 1 : -1;
    for (let i = 0; i <= Math.abs(end - start); i++) {
      if (!parity || (i % 2 === 0) === (parity === 'odd')) pages.push(start + i * step);
      if (pages.length > 1_000_000) invalid(param, 'Page range is too long');
    }
  }
  if (!pages.length) invalid(param, 'Page range selects no pages');
  return pages;
}

export function qpdfRange(pages: number[]): string {
  const ranges: string[] = [];
  let i = 0;
  while (i < pages.length) {
    const start = i++;
    const step = pages[i] - pages[start];
    if (Math.abs(step) === 1) {
      while (i < pages.length && pages[i] - pages[i - 1] === step) i++;
    }
    ranges.push(i - start === 1 ? String(pages[start]) : `${pages[start]}-${pages[i - 1]}`);
  }
  return ranges.join(',');
}
