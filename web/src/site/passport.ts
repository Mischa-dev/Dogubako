/* Passport photo maths: document sizes, where the head goes, the print sheet and the JPEG's print size.
   No DOM here beyond a canvas context passed in, so the numbers can be tested on their own. */

export const MM_PER_IN = 25.4;

export type PhotoSpec = {
  id: string;
  name: string;
  /** what the document list shows, e.g. "2×2 in" */
  size: string;
  /** photo width and height, mm */
  w: number;
  h: number;
  /** allowed head height, chin to top of head, mm */
  min: number;
  max: number;
  rule: string;
  head: string;
  know: string;
  /** a warning shown when this document is picked */
  note: string;
  src: string;
  url: string;
};

/* Checked against each government's own page on 2 January 2027. Keep the source links when a rule changes. */
export const SPECS: PhotoSpec[] = [
  {
    id: 'us', name: 'US passport', size: '2×2 in', w: 50.8, h: 50.8, min: 25.4, max: 34.9,
    rule: '2×2 in (51×51 mm)', head: '1 to 1⅜ in (25–35 mm)',
    know: 'No glasses. Taken in the last 6 months. Online renewal crops the photo itself, so upload the single photo.',
    note: '', src: 'travel.state.gov', url: 'https://travel.state.gov/content/travel/en/passports/how-apply/photos.html',
  },
  {
    id: 'uk', name: 'UK passport, printed', size: '35×45 mm', w: 35, h: 45, min: 29, max: 34,
    rule: '35×45 mm', head: '29–34 mm',
    know: 'Taken in the last month. Two identical copies for a paper form.',
    note: 'Applying online? GOV.UK wants an uncropped photo at least 600×750 pixels and crops it for you. Use this page for printed photos.',
    src: 'gov.uk', url: 'https://www.gov.uk/photos-for-passports/photo-requirements',
  },
  {
    id: 'ca', name: 'Canada passport', size: '50×70 mm', w: 50, h: 70, min: 31, max: 36,
    rule: '50×70 mm', head: '31–36 mm',
    know: 'Plain white background. Two identical photos.',
    note: 'Canada asks for the photographer’s name and address on the back of one photo, so a home print may not be enough.',
    src: 'canada.ca', url: 'https://www.canada.ca/en/immigration-refugees-citizenship/services/canadian-passports/photos.html',
  },
  {
    id: 'eu', name: 'Schengen visa', size: '35×45 mm', w: 35, h: 45, min: 32, max: 36,
    rule: '35×45 mm', head: '32–36 mm',
    know: 'Used by most EU consulates. Each consulate can add rules.',
    note: 'Not for German passports or ID cards: since May 2025 Germany only takes digital photos from a certified photographer or the citizens’ office.',
    src: 'German Foreign Office', url: 'https://ramallah.diplo.de/resource/blob/1605176/2d5c72d618dbe6a2d8f787adede0a274/faq-passbildanforderungen-data.pdf',
  },
  {
    id: 'au', name: 'Australia passport', size: '35×45 mm', w: 35, h: 45, min: 32, max: 36,
    rule: '35×45 mm', head: '32–36 mm',
    know: 'Neutral face, mouth closed. The head size comes from an embassy page, so check passports.gov.au too.',
    note: '', src: 'passports.gov.au', url: 'https://www.passports.gov.au/passport-photos',
  },
];

export type Pt = { x: number; y: number };
export type Marks = { crown: Pt; chin: Pt };

/** The head is sized to the middle of the allowed range. */
export const headMm = (s: PhotoSpec) => (s.min + s.max) / 2;
/** Space above the head, mm: a little above centre, never under 3 mm. */
export const topMm = (s: PhotoSpec) => Math.max(3, (s.h - headMm(s)) / 2 - s.h * 0.045);

/** Head length in source pixels, the tilt that makes it upright (radians, canvas rotate) and source pixels per mm. */
export function geom(s: PhotoSpec, m: Marks) {
  const dx = m.chin.x - m.crown.x, dy = m.chin.y - m.crown.y;
  const len = Math.hypot(dx, dy);
  return { len, ang: Math.atan2(dx, dy), pxPerMm: len / headMm(s) };
}

/** Where a point of the finished photo (mm, from its top left) lands in the source photo. */
export function sourcePoint(s: PhotoSpec, m: Marks, u: number, v: number): Pt {
  const g = geom(s, m), c = Math.cos(g.ang), sn = Math.sin(g.ang);
  const x = u - s.w / 2, y = v - topMm(s);
  return { x: m.crown.x + (x * c + y * sn) * g.pxPerMm, y: m.crown.y + (-x * sn + y * c) * g.pxPerMm };
}

/** The four corners of the finished photo, in source pixels. */
export const frame = (s: PhotoSpec, m: Marks) => [sourcePoint(s, m, 0, 0), sourcePoint(s, m, s.w, 0), sourcePoint(s, m, s.w, s.h), sourcePoint(s, m, 0, s.h)];

/** True when the crop stays inside the source photo, so no white edge shows. */
export const covered = (s: PhotoSpec, m: Marks, iw: number, ih: number) =>
  frame(s, m).every((p) => p.x >= -1 && p.y >= -1 && p.x <= iw + 1 && p.y <= ih + 1);

export type Check = { level: 'ok' | 'warn' | 'bad'; text: string };
export function checks(s: PhotoSpec, m: Marks, iw: number, ih: number): Check[] {
  const g = geom(s, m), out: Check[] = [];
  if (g.len < 20) return [{ level: 'bad', text: 'The markers are on top of each other. Drag them to your head and chin.' }];
  out.push({ level: 'ok', text: `Head ${headMm(s).toFixed(1)} mm, inside the allowed ${s.min}–${s.max} mm` });
  const dpi = Math.round(g.pxPerMm * MM_PER_IN);
  if (dpi >= 300) out.push({ level: 'ok', text: `Sharp enough to print (${dpi} dpi from your photo)` });
  else if (dpi >= 180) out.push({ level: 'warn', text: `Print may look soft (${dpi} dpi). Move the camera closer or use a bigger photo.` });
  else out.push({ level: 'bad', text: `Too few pixels (${dpi} dpi). Take the photo closer or at full size.` });
  out.push(covered(s, m, iw, ih)
    ? { level: 'ok', text: 'The photo fills the whole frame' }
    : { level: 'bad', text: 'The photo does not fill the frame. Step back from the camera, or leave more space around your head.' });
  const deg = Math.abs(g.ang * 180 / Math.PI);
  if (deg > 8) out.push({ level: 'warn', text: `Tilted by ${deg.toFixed(0)}°. Check the markers, or retake with your head straight.` });
  else if (deg > 0.5) out.push({ level: 'ok', text: `Straightened by ${deg.toFixed(1)}°` });
  return out;
}

/** Draw the finished photo at outPxPerMm into ctx, with its top left at (ox, oy). */
export function renderPhoto(ctx: CanvasRenderingContext2D, img: CanvasImageSource, s: PhotoSpec, m: Marks, outPxPerMm: number, ox = 0, oy = 0) {
  const g = geom(s, m), W = s.w * outPxPerMm, H = s.h * outPxPerMm;
  ctx.save();
  ctx.beginPath(); ctx.rect(ox, oy, W, H); ctx.clip();
  ctx.fillStyle = '#fff'; ctx.fillRect(ox, oy, W, H);
  ctx.translate(ox + W / 2, oy + topMm(s) * outPxPerMm);
  ctx.rotate(g.ang);
  const k = outPxPerMm / g.pxPerMm;
  ctx.scale(k, k);
  ctx.translate(-m.crown.x, -m.crown.y);
  ctx.imageSmoothingQuality = 'high';
  ctx.drawImage(img, 0, 0);
  ctx.restore();
}

export type Sheet = { w: number; h: number; gap: number; cols: number; rows: number; x0: number; y0: number };
/** Lay out as many photos as fit on a 4×6 in or 10×15 cm sheet (mm). A roomy layout with cut gaps wins a tie;
    edge to edge is used only when it fits more, as 2×2 in does (six on 4×6). */
export function sheetLayout(s: PhotoSpec, unit: 'in' | 'cm'): Sheet {
  const long = unit === 'in' ? 6 * MM_PER_IN : 150, short = unit === 'in' ? 4 * MM_PER_IN : 100;
  let best: Sheet | null = null;
  for (const [gap, pad] of [[2, 2], [0, 0]]) for (const [w, h] of [[long, short], [short, long]]) {
    const cols = Math.floor((w - 2 * pad + gap + 0.01) / (s.w + gap)), rows = Math.floor((h - 2 * pad + gap + 0.01) / (s.h + gap));
    if (!best || cols * rows > best.cols * best.rows) {
      best = { w, h, gap, cols, rows, x0: (w - (cols * s.w + (cols - 1) * gap)) / 2, y0: (h - (rows * s.h + (rows - 1) * gap)) / 2 };
    }
  }
  return best!;
}

/** Write the print size into a JPEG's JFIF header, so a print shop prints it at the right size. */
export function setJpegDpi<T extends Uint8Array>(b: T, dpi: number): T {
  const jfif = b[0] === 0xff && b[1] === 0xd8 && b[2] === 0xff && b[3] === 0xe0 && b[6] === 0x4a && b[7] === 0x46 && b[8] === 0x49 && b[9] === 0x46 && b[10] === 0;
  if (jfif) { b[13] = 1; b[14] = dpi >> 8; b[15] = dpi & 255; b[16] = dpi >> 8; b[17] = dpi & 255; }
  return b;
}

/** Starting marks for a new photo: a guess the person then drags into place. */
export const guessMarks = (iw: number, ih: number): Marks => ({ crown: { x: iw / 2, y: ih * 0.18 }, chin: { x: iw / 2, y: ih * 0.58 } });
