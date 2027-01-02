// @vitest-environment node
import toolAliases from '../lib/tool-aliases.json';
import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { createRequire } from 'node:module';
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import { File as WasiFile, PreopenDirectory } from '@bjorn3/browser_wasi_shim';
import type { MediaCore } from '@ffmpeg/core';
import { boundedLog, mediaCommand } from '../lib/browser/ffmpeg';
import { textHandlers } from '../lib/browser/text';
import catalog from '../../../site/public/tools.json';

const require = createRequire(import.meta.url);
const encode = (s: string) => new TextEncoder().encode(s);
const bytes = (m: PreopenDirectory, name: string) => (m.dir.contents.get(name) as WasiFile).data;
let av: MediaCore;
const input = new PreopenDirectory('/input', new Map());
const output = new PreopenDirectory('/output', new Map());
const tmp = new PreopenDirectory('/tmp', new Map());
const job = new PreopenDirectory('/job', new Map());
let run: () => number;
function command(program: 'ffmpeg' | 'ffprobe', args: string[]) {
  job.dir.contents.set('media.json', new WasiFile(encode(JSON.stringify({ program, args, cwd: '/tmp', timeout_ms: 8000 }))));
  return run();
}
const probe = (path: string) => command('ffprobe', ['-v', 'error', '-of', 'json', '-show_streams', '-show_format', '-i', path]);

beforeAll(async () => {
  vi.stubGlobal('self', { location: { href: 'file:///ffmpeg-core.js' } });
  av = await require('@ffmpeg/core')({ wasmBinary: readFileSync(require.resolve('@ffmpeg/core/wasm')) });
  expect(av.exec('-v', 'error', '-f', 'lavfi', '-i', 'sine=f=440:d=0.1', '-ar', '8000', '/tone.wav')).toBe(0);
  av.reset();
  expect(av.exec('-v', 'error', '-f', 'lavfi', '-i', 'color=c=red:s=32x24:d=0.12', '-c:v', 'libx264', '/clip.mp4')).toBe(0);
  input.dir.contents.set('0.wav', new WasiFile(av.FS.readFile('/tone.wav')));
  input.dir.contents.set('1.mp4', new WasiFile(av.FS.readFile('/clip.mp4')));
  input.dir.contents.set('2.ffconcat', new WasiFile(encode("ffconcat version 1.0\nfile 'http://example.invalid/remote.ts'\n")));
  run = mediaCommand(av, { input, output, tmp, job });
});
afterAll(() => vi.unstubAllGlobals());

describe('bundled media worker', () => {
  it('probes, encodes, and reads real audio files entirely in its job filesystem', () => {
    expect(probe('/input/0.wav')).toBe(0);
    const info = JSON.parse(new TextDecoder().decode(bytes(job, 'media.stdout')));
    expect(info.streams[0]).toMatchObject({ codec_name: 'pcm_s16le', sample_rate: '8000' });
    expect(command('ffmpeg', ['-v', 'error', '-i', '/input/0.wav', '-af', 'volume=0.5', '/output/quiet.flac'])).toBe(0);
    expect(new TextDecoder().decode(bytes(output, 'quiet.flac').subarray(0, 4))).toBe('fLaC');
    expect(command('ffmpeg', ['-v', 'error', '-i', '/output/quiet.flac', '-f', 's16le', 'pipe:1'])).toBe(0);
    expect(bytes(job, 'media.stdout')).toHaveLength(1600);
  });
  it('extracts a real PNG frame from an H.264 video', () => {
    expect(command('ffmpeg', ['-v', 'error', '-i', '/input/1.mp4', '-frames:v', '1', '/output/frame.png'])).toBe(0);
    expect([...bytes(output, 'frame.png').slice(0, 8)]).toEqual([137, 80, 78, 71, 13, 10, 26, 10]);
  });
  it('blocks remote URLs inside a supplied playlist at the protocol boundary', () => {
    const socket = vi.fn(() => { throw new Error('unexpected outbound connection'); });
    vi.stubGlobal('WebSocket', socket);
    expect(command('ffprobe', ['-v', 'error', '-f', 'concat', '-safe', '0', '-show_format', '-of', 'json', '-i', '/input/2.ffconcat'])).toBe(1);
    expect(new TextDecoder().decode(bytes(job, 'media.stderr'))).toContain('not on whitelist');
    expect(socket).not.toHaveBeenCalled();
  });
  it('keeps the start and the end of a long log, in whole lines', () => {
    const log = boundedLog(1000);
    log.add('config in time_base: 1/30');
    for (let i = 0; i < 5000; i++) log.add(`frame ${i}`);
    const lines = log.text().split('\n');
    expect(lines[0]).toBe('config in time_base: 1/30');
    expect(lines.at(-2)).toBe('frame 4999');
    expect(lines.slice(1, -1).every(l => /^frame \d+$/.test(l))).toBe(true);
    expect(log.text().length).toBeLessThanOrEqual(3000);

    const short = boundedLog(1000);
    short.add('one');
    short.add('two');
    expect(short.text()).toBe('one\ntwo\n');
  });
  it('returns an error for a missing input after a successful probe', () => {
    expect(probe('/input/1.mp4')).toBe(0);
    expect(probe('/input/missing')).toBe(1);
  });
});

// Exercise the Rust command builders as well as the media bridge. Only the
// standalone CI job builds the Rust module; native frontend tests still
// exercise the FFmpeg binary and protocol guard above.
const rustAsset = resolve('src/lib/browser/assets/dogubako.wasm');

beforeAll(() => {
  if (!existsSync(rustAsset)) return;
  const coreAsset = readFileSync(require.resolve('@ffmpeg/core/wasm'));
  const rust = readFileSync(rustAsset);
  vi.stubGlobal('fetch', async (url: string) => {
    if (url.includes('ffmpeg-core.wasm')) return new Response(coreAsset);
    if (url.includes('dogubako.wasm')) return new Response(rust);
    throw new Error('Unexpected network access: ' + url);
  });
});

function encodeFile(args: string[], name: string) {
  av.reset();
  expect(av.exec('-v', 'error', ...args, '/' + name)).toBe(0);
  return new File([new Uint8Array(av.FS.readFile('/' + name))], name);
}

it.skipIf(!existsSync(rustAsset))('decodes the final WebP thumbnail after a seek past the last frame', async () => {
  const video = encodeFile([
    '-f', 'lavfi', '-i', "color=red:s=32x24:r=30:d=10,drawbox=c=blue:t=fill:enable='gte(n,150)'," +
      "drawbox=c=lime:t=fill:enable='eq(n,299)'",
    '-c:v', 'libx264', '-preset', 'ultrafast',
  ], 'ending.mp4');
  const result = await textHandlers['video.thumbnail'](
    { input: ['video'], mode: 'time', time: '99.99%', format: 'webp' }, { file: () => video },
  );
  // Bundled FFmpeg can write an eight-byte WebP trailer even with no frame.
  const image = await result.artifacts![0].blob.arrayBuffer();
  output.dir.contents.set('thumbnail.webp', new WasiFile(new Uint8Array(image)));
  expect(command('ffmpeg', ['-v', 'error', '-i', '/output/thumbnail.webp', '-vf', 'scale=1:1,format=rgb24',
    '-f', 'rawvideo', 'pipe:1'])).toBe(0);
  const [r, g, b] = bytes(job, 'media.stdout');
  expect(r < 60 && g > 200 && b < 60).toBe(true);
  expect(result.data).toMatchObject({ files: [{ time: expect.closeTo(299 / 30, 5) }] });
  expect(result.warnings?.join(' ')).toContain('00:00:09.967');
}, 30_000);

it.skipIf(!existsSync(rustAsset)).each([
  { duration: 5, seconds: 2, width: 0, tail: false },
  { duration: 5, seconds: 2, width: 121, tail: false },
  { duration: 2, seconds: 1, width: 0, tail: true },
])('previews both halves in order (video $duration s, width $width, audio tail $tail)', async ({ duration, seconds, width, tail }) => {
  const video = encodeFile([
    '-f', 'lavfi', '-i', `color=c=red:s=160x96:r=30:d=${duration},drawbox=c=blue:t=fill:enable='gte(n,${duration * 15})'`,
    ...(tail ? ['-f', 'lavfi', '-i', 'anullsrc=r=48000:cl=stereo:d=10', '-c:a', 'aac'] : []),
    '-c:v', 'libx264', '-preset', 'ultrafast',
  ], 'halves.mp4');
  const result = await textHandlers['video.preview'](
    { input: ['video'], segments: 2, segment_seconds: seconds, width }, { file: () => video },
  );
  const preview = await result.artifacts![0].blob.arrayBuffer();
  output.dir.contents.set('preview.mp4', new WasiFile(new Uint8Array(preview)));
  const path = '/output/preview.mp4';
  expect(probe(path)).toBe(0);
  const info = JSON.parse(new TextDecoder().decode(bytes(job, 'media.stdout')));
  expect(info.streams[0]).toMatchObject({ codec_type: 'video', width: width === 121 ? 122 : 160 });
  if (tail) expect(info.streams[1]).toMatchObject({ codec_type: 'audio' });
  if (width === 121) expect(result.warnings?.join(' ')).toContain('122');
  if (tail) expect(result.warnings?.join(' ')).toMatch(/audio/i);

  // Decode one RGB pixel per frame. Overlapping segments jump back from blue to red.
  expect(command('ffmpeg', ['-v', 'error', '-i', path, '-vf', 'scale=1:1,format=rgb24',
    '-fps_mode', 'passthrough', '-f', 'rawvideo', 'pipe:1'])).toBe(0);
  const rgb = bytes(job, 'media.stdout');
  let colors = '';
  for (let i = 0; i < rgb.length; i += 3) {
    const [r, g, b] = rgb.subarray(i, i + 3);
    colors += r > 200 && g < 60 && b < 60 ? 'R' : b > 200 && g < 60 && r < 60 ? 'B' : '?';
  }
  expect(colors).toBe('R'.repeat(seconds * 30) + 'B'.repeat(seconds * 30));
}, 30_000);

it.skipIf(!existsSync(rustAsset))('runs every registered audio, video and speech job on generated fixtures', async () => {
  const audio = encodeFile(['-f', 'lavfi', '-i', 'sine=f=700:d=1.2', '-ar', '16000'], 'audio.wav');
  const video = encodeFile(['-f', 'lavfi', '-i', 'color=c=red:s=160x120:r=12:d=1.2', '-i', '/audio.wav', '-c:v', 'libx264', '-c:a', 'aac', '-shortest'], 'video.mp4');
  const gif = encodeFile(['-i', '/video.mp4', '-vf', 'scale=64:-1'], 'video.gif');
  const subtitle = new File(['1\n00:00:00,100 --> 00:00:00,600\nHello\n'], 'cues.srt');
  const files = new Map(Object.entries({ audio, video, gif, subtitle,
    otherVideo: new File([video], 'two.mp4'), otherAudio: new File([audio], 'two.wav'),
  }));
  const ctx = { file(ref: unknown) {
    const f = files.get(String(ref));
    if (!f) throw new Error('Unexpected file reference: ' + ref);
    return f;
  } };
  const speech = { aggressiveness: 0, min_speech_ms: 30 };
  const overrides: Record<string, Record<string, unknown>> = {
    'video.trim': { end: '0.7' }, 'video.cut': { start: '0.2', end: '0.7' },
    'video.merge': { input: ['video', 'otherVideo'] }, 'video.replace_audio': { audio: 'audio' },
    'video.from_gif': { input: ['gif'] }, 'video.watermark': { text: 'TEST' },
    'video.subtitles_add': { subtitles: ['subtitle'] }, 'video.subtitles_burn': { subtitles: 'subtitle' },
    'video.subtitles_extract': { input: ['subbed'] }, 'video.subtitles_remove': { input: ['subbed'] },
    'video.contact_sheet': { columns: 2, rows: 2, tile_width: 160 },
    'video.to_gif': { width: 96 }, 'video.preview': { segments: 2, segment_seconds: 0.5, width: 160 },
    'audio.trim': { end: '0.7' }, 'audio.split': { chunk_seconds: 1 },
    'audio.merge': { input: ['audio', 'otherAudio'] }, 'audio.tags': { title: 'testing' },
    'audio.fade': { fade_in: 0.1, fade_out: 0.1 }, 'audio.waveform': { peaks: true, points: 100 },
    'audio.normalize': { mode: 'peak' },
    'audio.spectrogram': { legend: false },
    'speech.transcript_convert': { file: 'subtitle' }, 'speech.subtitle_shift': { file: 'subtitle', offset: 0.5 },
    'speech.vad': speech, 'speech.extract_segments': speech, 'speech.split_by_speech': speech,
  };
  const tools = catalog.tools.filter(t => ['audio', 'video', 'speech'].includes(t.category) && textHandlers[t.id]);
  expect(tools.length).toBeGreaterThanOrEqual(34);
  // Every task of a merged tool runs, by the id it had as a tool of its own.
  const retired = toolAliases as Record<string, { id: string; preset: { task?: string } }>;
  const jobs = tools.flatMap(tool => {
    const task = tool.params.find(p => p.name === 'task') as { options?: { value: string }[] } | undefined;
    if (!task?.options) return [{ tool, id: tool.id }];
    return task.options.map(o => ({
      tool,
      id: Object.keys(retired).find(old => retired[old].id === tool.id && retired[old].preset.task === o.value) ?? tool.id,
    }));
  });
  expect(jobs.length).toBeGreaterThanOrEqual(51);
  for (const { tool, id } of jobs) {
    const input = tool.params.find(p => p.name === 'input');
    const ref = tool.category === 'video' ? 'video' : 'audio';
    const params = { ...(input && { input: 'multiple' in input && input.multiple ? [ref] : ref }), ...overrides[id] };
    try {
      const result = await textHandlers[id](params, ctx);
      for (const a of result.artifacts ?? []) expect(a.blob.size).toBeGreaterThan(0);
      if (id === 'video.subtitles_add') {
        const a = result.artifacts![0];
        files.set('subbed', new File([a.blob], a.name));
      }
    } catch (error) {
      throw new Error(id + ': ' + String(error));
    }
  }
}, 120_000);

it.skipIf(!existsSync(rustAsset))('finds the last frame of a long video that carries no duration', async () => {
  const coreAsset = readFileSync(require.resolve('@ffmpeg/core/wasm'));
  const rust = readFileSync(rustAsset);
  vi.stubGlobal('fetch', async (url: string) => {
    if (url.includes('ffmpeg-core.wasm')) return new Response(coreAsset);
    if (url.includes('dogubako.wasm')) return new Response(rust);
    throw new Error('Unexpected network access: ' + url);
  });
  // Raw H.264, red with one green frame at the very end. Finding it means
  // reading a log of every frame, which is longer than what is kept of it.
  const frames = 9000;
  av.reset();
  expect(av.exec('-v', 'error', '-f', 'lavfi', '-i', `color=c=red:s=32x24:r=30,drawbox=c=lime:t=fill:enable='eq(n,${frames - 1})'`,
    '-frames:v', String(frames), '-c:v', 'libx264', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p', '/long.h264')).toBe(0);
  const video = new File([new Uint8Array(av.FS.readFile('/long.h264'))], 'long.h264');
  const result = await textHandlers['video.thumbnail']({ input: ['v'], mode: 'time', time: '100%', format: 'png' }, { file: () => video });
  const time = (result.data as { files: { time: number }[] }).files[0].time;
  expect(time).toBeCloseTo((frames - 1) / 30, 2);
  av.FS.writeFile('/last.png', new Uint8Array(await result.artifacts![0].blob.arrayBuffer()));
  av.reset();
  expect(av.exec('-v', 'error', '-i', '/last.png', '-vf', 'scale=1:1,format=rgb24', '-f', 'rawvideo', '/last.rgb')).toBe(0);
  const [r, g, b] = av.FS.readFile('/last.rgb');
  expect([r < 60, g > 200, b < 60]).toEqual([true, true, true]);
}, 120_000);
