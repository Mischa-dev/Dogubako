import { describe, expect, it } from 'vitest';
import { SPECS, checks, covered, geom, headMm, setJpegDpi, sheetLayout, sourcePoint, topMm, type Marks } from './passport';

const spec = (id: string) => SPECS.find((s) => s.id === id)!;
const upright: Marks = { crown: { x: 600, y: 266 }, chin: { x: 600, y: 842 } };

describe('document sizes', () => {
  it('match the official pages', () => {
    const got = Object.fromEntries(SPECS.map((s) => [s.id, [s.w, s.h, s.min, s.max]]));
    expect(got).toEqual({ us: [50.8, 50.8, 25.4, 34.9], uk: [35, 45, 29, 34], ca: [50, 70, 31, 36], eu: [35, 45, 32, 36], au: [35, 45, 32, 36] });
    for (const s of SPECS) expect(s.url).toMatch(/^https:\/\//);
  });
  it('put the head inside the allowed range, fully inside the photo', () => {
    for (const s of SPECS) {
      expect(headMm(s)).toBeGreaterThanOrEqual(s.min); expect(headMm(s)).toBeLessThanOrEqual(s.max);
      expect(topMm(s)).toBeGreaterThanOrEqual(3);
      expect(topMm(s) + headMm(s)).toBeLessThan(s.h);
    }
  });
});

describe('placement', () => {
  it('maps the top of head and chin marks to their lines in the finished photo', () => {
    for (const s of SPECS) {
      const top = sourcePoint(s, upright, s.w / 2, topMm(s)), chin = sourcePoint(s, upright, s.w / 2, topMm(s) + headMm(s));
      expect(top.x).toBeCloseTo(600); expect(top.y).toBeCloseTo(266);
      expect(chin.x).toBeCloseTo(600); expect(chin.y).toBeCloseTo(842);
    }
  });
  it('straightens a tilted head', () => {
    const s = spec('us'), m: Marks = { crown: { x: 560, y: 266 }, chin: { x: 620, y: 842 } };
    const chin = sourcePoint(s, m, s.w / 2, topMm(s) + headMm(s));
    expect(chin.x).toBeCloseTo(620); expect(chin.y).toBeCloseTo(842);
    expect(geom(s, m).ang * 180 / Math.PI).toBeCloseTo(5.95, 1);
    expect(checks(s, m, 1200, 1600).map((c) => c.text)).toContain('Straightened by 5.9°');
  });
  it('warns when the photo is too small or too tight', () => {
    const s = spec('us');
    expect(covered(s, upright, 1200, 1600)).toBe(true);
    const tight: Marks = { crown: { x: 600, y: 40 }, chin: { x: 600, y: 300 } };
    const out = checks(s, tight, 1200, 1600);
    expect(out.find((c) => c.text.startsWith('Print may look soft'))?.level).toBe('warn');
    expect(out.find((c) => c.text.startsWith('The photo does not fill'))?.level).toBe('bad');
    expect(checks(s, { crown: { x: 1, y: 1 }, chin: { x: 2, y: 2 } }, 100, 100)[0].level).toBe('bad');
  });
});

describe('print sheet', () => {
  it('fits the usual counts', () => {
    const n = (id: string, u: 'in' | 'cm') => { const l = sheetLayout(spec(id), u); return l.cols * l.rows; };
    expect(n('us', 'in')).toBe(6);
    expect(n('uk', 'in')).toBe(8);
    expect(n('uk', 'cm')).toBe(8);
    expect(n('ca', 'in')).toBe(4);
  });
  it('never runs off the sheet', () => {
    for (const s of SPECS) for (const u of ['in', 'cm'] as const) {
      const l = sheetLayout(s, u);
      expect(l.x0).toBeGreaterThanOrEqual(0); expect(l.y0).toBeGreaterThanOrEqual(0);
      expect(l.x0 * 2 + l.cols * s.w + (l.cols - 1) * l.gap).toBeCloseTo(l.w);
    }
  });
});

it('writes the print size into a JFIF header and leaves other files alone', () => {
  const jfif = new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 0, 16, 0x4a, 0x46, 0x49, 0x46, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]);
  const b = setJpegDpi(jfif, 600);
  expect([b[13], (b[14] << 8) | b[15], (b[16] << 8) | b[17]]).toEqual([1, 600, 600]);
  const other = new Uint8Array([0xff, 0xd8, 0xff, 0xe1, 0, 16, 0x45, 0x78, 0x69, 0x66, 0, 0, 0, 0, 0, 0, 0, 0]);
  expect([...setJpegDpi(other.slice(), 300)]).toEqual([...other]);
});
