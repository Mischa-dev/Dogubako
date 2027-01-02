import { useCallback, useEffect, useRef, useState } from 'react';
import { Foot } from './Foot';
import {
  MM_PER_IN, SPECS, checks, frame, geom, guessMarks, headMm, renderPhoto, setJpegDpi, sheetLayout,
  type Marks, type PhotoSpec,
} from './passport';

type Img = HTMLImageElement | HTMLCanvasElement;
type Which = 'crown' | 'chin';
const SELF = [
  'Plain white or light grey background, no shadows behind you',
  'Looking straight at the camera, neutral face, both eyes open',
  'No glasses, hats or headphones (religious head coverings are fine)',
  'Even light on your face, no filters or beauty mode',
];
const HINT: Record<Which, string> = {
  crown: 'Put this on the top of your hair. If your hair is very tall, put it where your head would end.',
  chin: 'Put this on the bottom of your chin, not the jaw line.',
};
const SAVED = 'dgb-passport-doc';
const wh = (i: Img) => (i instanceof HTMLImageElement ? [i.naturalWidth, i.naturalHeight] : [i.width, i.height]);

/** A drawn sample person on a plain wall, 1200×1600, with the marks where they belong. */
function sample(): { img: HTMLCanvasElement; marks: Marks } {
  const c = document.createElement('canvas'); c.width = 1200; c.height = 1600;
  const x = c.getContext('2d');
  if (x) {
    const wall = x.createLinearGradient(0, 0, 0, 1600); wall.addColorStop(0, '#f4f3f0'); wall.addColorStop(1, '#e6e4df');
    x.fillStyle = wall; x.fillRect(0, 0, 1200, 1600);
    x.fillStyle = '#34495e'; x.beginPath(); x.moveTo(150, 1600); x.bezierCurveTo(170, 1180, 380, 1090, 600, 1080); x.bezierCurveTo(820, 1090, 1030, 1180, 1050, 1600); x.fill();
    x.fillStyle = '#f2efe9'; x.beginPath(); x.moveTo(500, 1090); x.lineTo(600, 1240); x.lineTo(700, 1090); x.fill();
    x.fillStyle = '#c99a78'; x.fillRect(520, 800, 160, 300);
    x.fillStyle = 'rgba(0,0,0,.08)'; x.fillRect(520, 820, 160, 60);
    x.fillStyle = '#d4a583';
    x.beginPath(); x.ellipse(392, 600, 34, 62, 0, 0, Math.PI * 2); x.fill();
    x.beginPath(); x.ellipse(808, 600, 34, 62, 0, 0, Math.PI * 2); x.fill();
    x.fillStyle = '#d9ab89'; x.beginPath(); x.ellipse(600, 580, 210, 262, 0, 0, Math.PI * 2); x.fill();
    x.fillStyle = '#3b2a20'; x.beginPath(); x.moveTo(388, 560); x.bezierCurveTo(360, 300, 500, 250, 610, 262); x.bezierCurveTo(760, 270, 850, 340, 812, 560);
    x.bezierCurveTo(790, 430, 700, 400, 600, 395); x.bezierCurveTo(500, 400, 410, 440, 388, 560); x.fill();
    x.strokeStyle = '#3b2a20'; x.lineWidth = 14; x.lineCap = 'round';
    x.beginPath(); x.moveTo(470, 505); x.quadraticCurveTo(515, 488, 555, 502); x.stroke();
    x.beginPath(); x.moveTo(645, 502); x.quadraticCurveTo(685, 488, 730, 505); x.stroke();
    for (const ex of [515, 685]) {
      x.fillStyle = '#fff'; x.beginPath(); x.ellipse(ex, 560, 34, 18, 0, 0, Math.PI * 2); x.fill();
      x.fillStyle = '#4a3426'; x.beginPath(); x.arc(ex, 560, 14, 0, Math.PI * 2); x.fill();
      x.fillStyle = '#111'; x.beginPath(); x.arc(ex, 560, 6, 0, Math.PI * 2); x.fill();
    }
    x.strokeStyle = 'rgba(120,70,45,.55)'; x.lineWidth = 8;
    x.beginPath(); x.moveTo(600, 580); x.quadraticCurveTo(590, 660, 575, 675); x.quadraticCurveTo(600, 690, 622, 676); x.stroke();
    x.strokeStyle = '#9a5443'; x.lineWidth = 10;
    x.beginPath(); x.moveTo(545, 745); x.quadraticCurveTo(600, 756, 655, 745); x.stroke();
  }
  return { img: c, marks: { crown: { x: 600, y: 266 }, chin: { x: 600, y: 842 } } };
}

function photoCanvas(img: Img, s: PhotoSpec, m: Marks, dpi: number) {
  const k = dpi / MM_PER_IN, c = document.createElement('canvas');
  c.width = Math.round(s.w * k); c.height = Math.round(s.h * k);
  const x = c.getContext('2d'); if (x) renderPhoto(x, img, s, m, k);
  return c;
}
function sheetCanvas(img: Img, s: PhotoSpec, m: Marks, unit: 'in' | 'cm', dpi: number) {
  const k = dpi / MM_PER_IN, L = sheetLayout(s, unit), c = document.createElement('canvas');
  c.width = Math.round(L.w * k); c.height = Math.round(L.h * k);
  const x = c.getContext('2d');
  if (x) {
    x.fillStyle = '#fff'; x.fillRect(0, 0, c.width, c.height);
    const one = photoCanvas(img, s, m, dpi), edge = L.gap ? k * 0.5 : 0;
    x.strokeStyle = '#b9b5ad'; x.lineWidth = Math.max(1, k * 0.1);
    for (let r = 0; r < L.rows; r++) for (let q = 0; q < L.cols; q++) {
      const px = Math.round((L.x0 + q * (s.w + L.gap)) * k), py = Math.round((L.y0 + r * (s.h + L.gap)) * k);
      x.drawImage(one, px, py);
      x.strokeRect(px - edge, py - edge, one.width + 2 * edge, one.height + 2 * edge);
    }
  }
  return { c, n: L.cols * L.rows };
}
const toJpeg = (c: HTMLCanvasElement, dpi: number) => new Promise<Blob | null>((res) => c.toBlob((b) => {
  if (!b) { res(null); return; }
  void b.arrayBuffer().then((buf) => res(new Blob([setJpegDpi(new Uint8Array(buf), dpi)], { type: 'image/jpeg' })), () => res(null));
}, 'image/jpeg', 0.95));
function save(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob), a = document.createElement('a');
  a.href = url; a.download = name; document.body.appendChild(a); a.click(); a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 4000);
}

/** The free passport photo page: runs entirely in the browser, nothing is uploaded. */
export function PassportPhoto() {
  const [spec, setSpec] = useState<PhotoSpec>(() => { let id = ''; try { id = localStorage.getItem(SAVED) ?? ''; } catch { /* private mode */ } return SPECS.find((s) => s.id === id) ?? SPECS[0]; });
  const [img, setImg] = useState<Img | null>(null);
  const [marks, setMarks] = useState<Marks | null>(null);
  const [active, setActive] = useState<Which>('crown');
  const [unit, setUnit] = useState<'in' | 'cm'>('in');
  const [say, setSay] = useState('');
  const [over, setOver] = useState(false);
  const ed = useRef<HTMLCanvasElement>(null), pv = useRef<HTMLCanvasElement>(null), box = useRef<HTMLDivElement>(null), file = useRef<HTMLInputElement>(null);
  const view = useRef({ s: 1, ox: 0, oy: 0 });
  const drag = useRef<{ m: Which; dx: number; dy: number } | null>(null);
  const [width, setWidth] = useState(0);

  const pick = (s: PhotoSpec) => { setSpec(s); try { localStorage.setItem(SAVED, s.id); } catch { /* private mode */ } };
  const open = useCallback((f: File) => {
    const url = URL.createObjectURL(f), im = new Image();
    im.onload = () => { setImg(im); setMarks(guessMarks(im.naturalWidth, im.naturalHeight)); setActive('crown'); setSay('Now drag the markers to the top of your head and your chin'); };
    im.onerror = () => { URL.revokeObjectURL(url); setSay('This browser can’t open that file. Try a JPEG or PNG.'); };
    im.src = url;
  }, []);

  useEffect(() => {
    const el = box.current; if (!el || typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth)); ro.observe(el);
    return () => ro.disconnect();
  }, [img]);

  /* editor: the whole photo, the crop frame and the two markers */
  useEffect(() => {
    const c = ed.current, x = c?.getContext('2d');
    if (!c || !x || !img || !marks || !width) return;
    const [iw, ih] = wh(img), dpr = window.devicePixelRatio || 1;
    const h = Math.min(width * ih / iw, Math.min(window.innerHeight * 0.72, 760));
    c.style.height = `${h}px`; c.width = Math.round(width * dpr); c.height = Math.round(h * dpr);
    const s = Math.min(c.width / iw, c.height / ih), v = { s, ox: (c.width - iw * s) / 2, oy: (c.height - ih * s) / 2 };
    view.current = v;
    const P = (p: { x: number; y: number }) => ({ x: v.ox + p.x * v.s, y: v.oy + p.y * v.s });
    x.clearRect(0, 0, c.width, c.height);
    x.drawImage(img, v.ox, v.oy, iw * s, ih * s);
    const g = geom(spec, marks), corners = frame(spec, marks).map(P);
    x.save();
    x.fillStyle = 'rgba(17,17,17,.5)'; x.beginPath(); x.rect(0, 0, c.width, c.height);
    x.moveTo(corners[0].x, corners[0].y); for (const p of corners.slice(1).reverse()) x.lineTo(p.x, p.y); x.closePath(); x.fill('evenodd');
    x.strokeStyle = '#fff'; x.lineWidth = 1.5 * dpr; x.setLineDash([6 * dpr, 5 * dpr]);
    x.beginPath(); corners.forEach((p, i) => (i ? x.lineTo(p.x, p.y) : x.moveTo(p.x, p.y))); x.closePath(); x.stroke();
    x.restore();
    const half = spec.w * 0.32 * g.pxPerMm * v.s;
    for (const [m, label] of [['crown', 'Top of head'], ['chin', 'Chin']] as const) {
      const p = P(marks[m]), on = m === active, col = on ? '#e0533d' : '#ffffff';
      x.save(); x.translate(p.x, p.y); x.rotate(-g.ang);
      x.shadowColor = 'rgba(0,0,0,.45)'; x.shadowBlur = 4 * dpr;
      x.strokeStyle = col; x.lineWidth = 2.5 * dpr; x.beginPath(); x.moveTo(-half, 0); x.lineTo(half, 0); x.stroke();
      x.fillStyle = col; x.beginPath(); x.arc(0, 0, 9 * dpr, 0, Math.PI * 2); x.fill();
      x.shadowBlur = 0;
      x.font = `600 ${13 * dpr}px ${getComputedStyle(c).fontFamily}`;
      const tw = x.measureText(label).width, ly = m === 'crown' ? -30 * dpr : 12 * dpr;
      const lw = tw + 16 * dpr, lx = p.x + half + 8 * dpr + lw > c.width ? -half - 8 * dpr - lw : half + 8 * dpr; // flip left near the edge
      x.fillStyle = on ? '#e0533d' : 'rgba(17,17,17,.78)'; x.fillRect(lx, ly, lw, 22 * dpr);
      x.fillStyle = '#fff'; x.fillText(label, lx + 8 * dpr, ly + 15.5 * dpr);
      x.restore();
    }
  }, [img, marks, spec, active, width]);

  /* the finished photo */
  useEffect(() => {
    const c = pv.current, x = c?.getContext('2d');
    if (!c || !x) return;
    const dpr = window.devicePixelRatio || 1, r = spec.w / spec.h, cw = r >= 1 ? 240 : 240 * r, ch = r >= 1 ? 240 / r : 240;
    c.style.width = `${cw}px`; c.style.height = `${ch}px`; c.width = Math.round(cw * dpr); c.height = Math.round(ch * dpr);
    x.fillStyle = '#f5f5f5'; x.fillRect(0, 0, c.width, c.height);
    if (img && marks) renderPhoto(x, img, spec, marks, c.width / spec.w);
  }, [img, marks, spec]);

  const at = (e: React.PointerEvent) => { const c = ed.current!, r = c.getBoundingClientRect(), k = c.width / r.width; return { x: (e.clientX - r.left) * k, y: (e.clientY - r.top) * k }; };
  const toImg = (x: number, y: number) => { const v = view.current; return { x: (x - v.ox) / v.s, y: (y - v.oy) / v.s }; };
  const clamp = (p: { x: number; y: number }) => { const [iw, ih] = img ? wh(img) : [0, 0]; return { x: Math.max(0, Math.min(iw, p.x)), y: Math.max(0, Math.min(ih, p.y)) }; };
  const down = (e: React.PointerEvent) => {
    if (!marks) return;
    const p = at(e), v = view.current;
    const d = (m: Which) => Math.hypot(v.ox + marks[m].x * v.s - p.x, v.oy + marks[m].y * v.s - p.y);
    const m: Which = d('crown') < d('chin') ? 'crown' : 'chin';
    setActive(m);
    if (d(m) > 40 * (window.devicePixelRatio || 1)) { setMarks({ ...marks, [m]: clamp(toImg(p.x, p.y)) }); drag.current = { m, dx: 0, dy: 0 }; }
    else drag.current = { m, dx: v.ox + marks[m].x * v.s - p.x, dy: v.oy + marks[m].y * v.s - p.y };
    e.currentTarget.setPointerCapture?.(e.pointerId);
  };
  const move = (e: React.PointerEvent) => {
    const dr = drag.current; if (!dr || !marks) return;
    const p = at(e);
    setMarks({ ...marks, [dr.m]: clamp(toImg(p.x + dr.dx, p.y + dr.dy)) });
  };
  const key = (e: React.KeyboardEvent) => {
    if (!marks) return;
    const mv = ({ ArrowUp: [0, -1], ArrowDown: [0, 1], ArrowLeft: [-1, 0], ArrowRight: [1, 0] } as Record<string, number[]>)[e.key];
    if (mv) {
      e.preventDefault();
      const step = (e.shiftKey ? 10 : 1) * (window.devicePixelRatio || 1) / view.current.s;
      setMarks({ ...marks, [active]: clamp({ x: marks[active].x + mv[0] * step, y: marks[active].y + mv[1] * step }) });
    } else if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); setActive(active === 'crown' ? 'chin' : 'crown'); }
  };

  const [iw, ih] = img ? wh(img) : [0, 0];
  const list = img && marks ? checks(spec, marks, iw, ih) : [];
  const ready = !!img && !!marks && geom(spec, marks).len >= 20;
  const one = async () => {
    if (!img || !marks) return;
    const b = await toJpeg(photoCanvas(img, spec, marks, 600), 600);
    if (b) { save(b, `passport-photo-${spec.id}.jpg`); setSay('Photo saved at 600 dpi'); }
  };
  const sheet = async () => {
    if (!img || !marks) return;
    const { c, n } = sheetCanvas(img, spec, marks, unit, 300), b = await toJpeg(c, 300);
    if (b) { save(b, `passport-photos-${spec.id}-${unit === 'in' ? '4x6in' : '10x15cm'}.jpg`); setSay(`Sheet saved with ${n} photos`); }
  };

  return (
    <div className="pg pp">
      <header className="pg-head">
        <h1 tabIndex={-1} data-route-focus>Passport photos, sized right, for free</h1>
        <p>Pick your document, mark the top of your head and your chin, and download the photo plus a print sheet. No watermark, no account. The photo is processed in this tab and never uploaded.</p>
      </header>

      <div className="pp-work">
        <div className="pp-left">
          <section className="pp-box" aria-labelledby="pp-doc">
            <h2 id="pp-doc">1. Document</h2>
            <div className="pp-docs">
              {SPECS.map((s) => <button key={s.id} type="button" aria-pressed={s.id === spec.id} onClick={() => pick(s)}><b>{s.name}</b><span>{s.size}</span></button>)}
            </div>
            {spec.note && <p className="pp-note">{spec.note}</p>}
          </section>
          <section className="pp-box" aria-labelledby="pp-photo">
            <h2 id="pp-photo">2. Photo</h2>
            <div className={over ? 'pp-drop is-over' : 'pp-drop'}
              onDragOver={(e) => { e.preventDefault(); setOver(true); }} onDragLeave={() => setOver(false)}
              onDrop={(e) => { e.preventDefault(); e.stopPropagation(); setOver(false); const f = [...e.dataTransfer.files].find((x) => x.type.startsWith('image/') || /\.(heic|heif)$/i.test(x.name)); if (f) open(f); }}>
              <button type="button" className="pl-btn is-main" onClick={() => file.current?.click()}>Choose a photo</button>
              <span>or drop one here</span>
              <input ref={file} type="file" accept="image/*" hidden onChange={(e) => { const f = e.target.files?.[0]; if (f) open(f); e.target.value = ''; }} />
            </div>
            <button type="button" className="pp-link" onClick={() => { const s = sample(); setImg(s.img); setMarks(s.marks); setActive('crown'); }}>Try it with a sample photo</button>
            <p className="pp-small">Stand in front of a plain white or light wall, face the camera and hold the phone at eye height, about 1.5 m away.</p>
          </section>
        </div>

        <section className="pp-stage" aria-label="Line up">
          {img ? (
            <>
              <div ref={box}>
                <canvas ref={ed} className="pp-ed" tabIndex={0} onPointerDown={down} onPointerMove={move} onPointerUp={() => { drag.current = null; }} onPointerCancel={() => { drag.current = null; }} onKeyDown={key}
                  aria-label="Photo editor. Drag the top of head and chin markers, or use the arrow keys. Enter switches marker." />
              </div>
              <div className="pp-bar">
                <span>3. Line up</span>
                <span className="pp-seg" role="group" aria-label="Marker to move">
                  {(['crown', 'chin'] as const).map((m) => <button key={m} type="button" aria-pressed={active === m} onClick={() => { setActive(m); ed.current?.focus(); }}>{m === 'crown' ? 'Top of head' : 'Chin'}</button>)}
                </span>
                <span className="pp-hint">{HINT[active]}</span>
              </div>
            </>
          ) : (
            <div className="pp-empty"><p>Your photo appears here. Then drag the two markers onto the top of your head and your chin.</p></div>
          )}
        </section>

        <aside className="pp-right">
          <section className="pp-box" aria-labelledby="pp-out">
            <h2 id="pp-out">4. Result</h2>
            <div className="pp-preview"><canvas ref={pv} aria-label="Preview of the finished photo" /></div>
            <p className="pp-dims">{spec.w} × {spec.h} mm, head {headMm(spec).toFixed(1)} mm</p>
            {list.length > 0 && <ul className="pp-checks">{list.map((c) => <li key={c.text} className={`is-${c.level}`}><i aria-hidden>{c.level === 'ok' ? '✓' : '!'}</i><span>{c.text}</span></li>)}</ul>}
            <div className="pp-dl">
              <button type="button" className="pl-btn is-main" disabled={!ready} onClick={() => { void sheet(); }}>Download print sheet</button>
              <span className="pp-seg" role="group" aria-label="Sheet size">
                {(['in', 'cm'] as const).map((u) => <button key={u} type="button" aria-pressed={unit === u} onClick={() => setUnit(u)}>{u === 'in' ? '4×6 in' : '10×15 cm'}</button>)}
              </span>
              <button type="button" className="pl-btn" disabled={!ready} onClick={() => { void one(); }}>Download single photo</button>
            </div>
            <p className="pp-small">Print the sheet at a photo counter at actual size, with no cropping or fit to page, then cut on the grey lines.</p>
          </section>
          <section className="pp-box" aria-labelledby="pp-self">
            <h2 id="pp-self">Check yourself</h2>
            <div className="pp-self">{SELF.map((t) => <label key={t}><input type="checkbox" /> <span>{t}</span></label>)}</div>
          </section>
        </aside>
      </div>
      <p className="pp-say" role="status" aria-live="polite">{say}</p>

      <h2 className="pg-h2">The rules this page uses</h2>
      <p className="pg-p">Sizes come from each government’s own photo page, checked on 2 January 2027. Rules change, so open the source before you send an application. The page sizes your head to the middle of the allowed range.</p>
      <div className="pp-rules">
        <table>
          <thead><tr><th>Document</th><th>Photo size</th><th>Head, chin to top</th><th>Good to know</th><th>Source</th></tr></thead>
          <tbody>{SPECS.map((s) => <tr key={s.id}><td>{s.name}</td><td>{s.rule}</td><td>{s.head}</td><td>{s.know}</td><td><a href={s.url} target="_blank" rel="noopener">{s.src}</a></td></tr>)}</tbody>
        </table>
      </div>
      <dl className="pg-qa">
        <div><dt>Why it’s free</dt><dd>The work happens on your own device, so there is no server to pay for. Tools that run on your device stay free.</dd></div>
        <div><dt>What it doesn’t do</dt><dd>It doesn’t change your face, skin or background. Passport offices reject edited photos, so take the picture against a plain light wall.</dd></div>
        <div><dt>More tools like this</dt><dd>Dogubako has free tools for photos, PDFs, video, audio and more. <a href="#/">See them all</a></dd></div>
      </dl>
      <Foot />
    </div>
  );
}
