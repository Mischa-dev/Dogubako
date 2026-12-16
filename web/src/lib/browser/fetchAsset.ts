/**
 * Fetch a bundled engine file. Static hosts cap the size of one file (Cloudflare
 * Pages: 25 MiB), so the build splits larger files into `name.0`, `name.1`, …
 * and marks the URL with `#parts=N`. A fragment is never sent to the server.
 */
export async function fetchAsset(url: string, what: string): Promise<ArrayBuffer> {
  const [base, fragment = ''] = url.split('#');
  const parts = Number(/(?:^|&)parts=(\d+)/.exec(fragment)?.[1] ?? 0);
  const get = async (path: string) => {
    const response = await fetch(path);
    if (!response.ok) throw new Error(`Could not load the bundled ${what} (HTTP ${response.status}).`);
    return response.arrayBuffer();
  };
  if (!parts) return get(base);
  const pieces = await Promise.all(Array.from({ length: parts }, (_, i) => get(`${base}.${i}`)));
  const whole = new Uint8Array(pieces.reduce((sum, piece) => sum + piece.byteLength, 0));
  let offset = 0;
  for (const piece of pieces) {
    whole.set(new Uint8Array(piece), offset);
    offset += piece.byteLength;
  }
  return whole.buffer;
}
