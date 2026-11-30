// @vitest-environment node
import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { X509Certificate } from 'node:crypto';
import { rootCertificates } from 'node:tls';
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import { textHandlers } from '../lib/browser/text';

const asset = resolve('src/lib/browser/assets/dogubako.wasm');
const ctx = { file(): never { throw new Error('Unexpected file access'); } };
const run = (id: string, params: Record<string, unknown>) => textHandlers['network.' + id](params, ctx);

describe.skipIf(!existsSync(asset))('offline URL, address and certificate tools', () => {
  beforeAll(() => {
    vi.stubGlobal('fetch', async (url: string) => {
      if (!url.includes('dogubako.wasm')) throw new Error('Unexpected network access: ' + url);
      return new Response(readFileSync(asset));
    });
  });
  afterAll(() => vi.unstubAllGlobals());

  it('preserves IDNs, duplicate parameters, reserved escapes and URL editing semantics', async () => {
    expect((await run('url_parse', { url: 'münich.example/t%2Bu?q=1&q=2' })).data)
      .toMatchObject({ host_unicode: 'münich.example', path_decoded: '/t+u', query_param_count: 2 });
    expect((await run('url_normalize', { urls: 'https://www.example.org/%7e?b=2&utm_source=x&a=1' })).text)
      .toBe('https://www.example.org/~?a=1&b=2');
    expect((await run('query_params', { url: 'example.org/?t=0&other=x', set: 't=2\nt=1', remove: 'other' })).text)
      .toBe('https://example.org/?t=2&t=1');
  });
  it('calculates IPv6 and correctly sizes point-to-point IPv4 subnets', async () => {
    const { data } = await run('cidr', { cidr: '::/0' });
    expect(data).toMatchObject({ total_addresses: (2n ** 128n).toString() });
    expect((await run('subnet_plan', { parent: '192.0.2.0/29', requirements: 'Link: 2' })).data)
      .toMatchObject({ allocated: [{ hosts: '2', subnet: '192.0.2.0/31' }] });
    expect((await run('ip_info', { ip: '3232235777' })).text).toContain('192.168.1.1');
  });
  it('decodes an X.509 certificate and its public key without contacting an issuer', async () => {
    const cert = new X509Certificate(rootCertificates[0]);
    const pem = cert.publicKey.export({ type: 'spki', format: 'pem' }).toString();
    expect(JSON.stringify((await run('cert_decode', { pem: cert.toString() })).data)).toContain(cert.fingerprint256);
    expect(JSON.stringify((await run('key_inspect', { key: pem })).data)).toContain('spki_sha256');
  });
});
