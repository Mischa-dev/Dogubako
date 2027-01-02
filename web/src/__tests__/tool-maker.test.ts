import { describe, expect, it } from 'vitest';
import { accessLines, makeTool, makerPrompt, parseAnswer, reportProblem } from '../lib/assistant/maker';
import type { Backend } from '../lib/backend';
import type { ExtensionReport } from '../lib/types';

const ok = (id = 'data.isbn_made', extra: Partial<ExtensionReport> = {}): ExtensionReport => ({
  id, name: 'ISBN Lookup', version: '1.0.0', sha256: 'x', passed: true, loaded: true, trusted: false, dev: true,
  tests: [{ name: 'test 1', status: 'passed' }, { name: 'test 2', status: 'passed' }],
  access: { http_host: 'openlibrary.org', any_network: false, files: [], folders: [], writes_folders: false, secrets: [], destructive: false },
  ...extra,
});

const fence = (id: string) => '```toml\n[tool]\nid = "' + id + '"\n```';

function fakeBackend(answers: string[], installs: (ExtensionReport | Error)[]) {
  const calls: string[] = [];
  const sent: any[] = [];
  const b = {
    mode: 'desktop',
    async assistantChat(_t: unknown, body: any) {
      sent.push(structuredClone(body));
      return { choices: [{ message: { content: answers.shift() ?? '' } }] };
    },
    async installDevManifest(m: string, replace?: boolean) {
      calls.push(`install:${replace ? 'replace' : 'new'}:${/id = "([^"]+)"/.exec(m)?.[1]}`);
      const r = installs.shift()!;
      if (r instanceof Error) throw r;
      return r;
    },
    async uninstallExtension(id: string) { calls.push(`uninstall:${id}`); },
  } as unknown as Backend;
  return { b, calls, sent };
}

describe('tool maker', () => {
  it('uses the agent skill and asks for a manifest or CANNOT', () => {
    const p = makerPrompt();
    expect(p).toContain('name: add-a-dogubako-tool');
    expect(p).toContain('CANNOT:');
  });

  it('reads a fenced manifest, a bare one, or a CANNOT line', () => {
    expect(parseAnswer('Here:\n```toml\n[tool]\nid = "a.b"\n```').manifest).toBe('[tool]\nid = "a.b"\n');
    expect(parseAnswer('[tool]\nid = "a.b"').manifest).toBe('[tool]\nid = "a.b"\n');
    expect(parseAnswer('CANNOT: it needs to rename files').cannot).toBe('it needs to rename files');
    expect(parseAnswer('sure!')).toEqual({});
  });

  it('counts failed and skipped tests and too few tests as problems', () => {
    expect(reportProblem(ok())).toBeNull();
    expect(reportProblem(ok('x', { tests: [{ name: 'test 1', status: 'passed' }] }))).toMatch(/at least two/);
    expect(reportProblem(ok('x', { tests: [{ name: 'test 1', status: 'passed' }, { name: 'test 2', status: 'skipped', error: 'unset settings: key' }] }))).toMatch(/skipped: unset settings/);
    expect(reportProblem(ok('x', { tests: [{ name: 'test 2', status: 'failed', error: "expected error 'not_found', got 'failed'" }] }))).toMatch(/test 2 failed/);
  });

  it('sends a failing test back to the model and replaces its own draft', async () => {
    const failing = ok('data.isbn_made', { passed: false, tests: [{ name: 'test 1', status: 'passed' }, { name: 'test 2', status: 'failed', error: "expected error 'not_found', got 'failed'" }] });
    const { b, calls, sent } = fakeBackend([fence('data.isbn_made'), fence('data.isbn_made')], [failing, ok()]);
    const stages: string[] = [];
    const r = await makeTool({ backend: b, target: {}, model: 'm', request: 'look up a book by ISBN', onStage: (s) => stages.push(s.kind) });
    expect(r.kind).toBe('made');
    expect(r.kind === 'made' && r.rounds).toBe(2);
    expect(calls).toEqual(['install:new:data.isbn_made', 'install:replace:data.isbn_made']);
    expect(stages).toEqual(['writing', 'testing', 'fixing', 'writing', 'testing']);
    const feedback = sent[1].messages.at(-1).content as string;
    expect(feedback).toContain("got 'failed'");
  });

  it('removes the old draft when the model renames the tool', async () => {
    const bad = ok('data.a_made', { passed: false, error: 'boom' });
    const { b, calls } = fakeBackend([fence('data.a_made'), fence('data.b_made')], [bad, ok('data.b_made')]);
    const r = await makeTool({ backend: b, target: {}, model: 'm', request: 'x' });
    expect(r.kind).toBe('made');
    expect(calls).toEqual(['install:new:data.a_made', 'install:replace:data.b_made', 'uninstall:data.a_made']);
  });

  it('stops with the reason when one manifest cannot do it', async () => {
    const { b, calls } = fakeBackend(['CANNOT: renaming files in a folder needs more than one tool. Try Batch Rename.'], []);
    const r = await makeTool({ backend: b, target: {}, model: 'm', request: 'rename my scans by date and shop' });
    expect(r).toEqual({ kind: 'cannot', reason: 'renaming files in a folder needs more than one tool. Try Batch Rename.' });
    expect(calls).toEqual([]);
  });

  it('gives up after three rounds and keeps the last draft for review', async () => {
    const err = new Error("invalid input for 'manifest': unknown field `methd`");
    const { b } = fakeBackend([fence('a.b_made'), fence('a.b_made'), fence('a.b_made')], [err, err, err]);
    const r = await makeTool({ backend: b, target: {}, model: 'm', request: 'x' });
    expect(r.kind).toBe('failed');
  });

  it('names the built-in tool a preset runs and the folder it changes', () => {
    const lines = accessLines(ok('files.rename_scans_made', { access: { preset_of: 'files.batch_rename', preset_values: { template: '{doc_date}_{first_line}{ext}' }, any_network: false, files: [], folders: ['path'], writes_folders: true, secrets: [], destructive: true } }));
    expect(lines.map((l) => l.text)).toEqual([
      'Runs the built-in tool files.batch_rename with template = {doc_date}_{first_line}{ext}',
      'Can change the folder you choose for path',
      'Changes files, so it shows a preview first and agents ask before running it',
      'No internet and no programs',
    ]);
  });

  it('describes access in plain words, warnings for programs with internet', () => {
    const http = accessLines(ok());
    expect(http[0].text).toContain('openlibrary.org only');
    expect(http.some((l) => l.text === 'No access to your other files or folders')).toBe(true);
    const cmd = accessLines(ok('x', { access: { program: 'lp', any_network: true, files: ['file'], folders: [], writes_folders: false, secrets: [], destructive: true }, missing: ['cups'] }));
    expect(cmd.filter((l) => l.tone === 'warn').map((l) => l.text)).toEqual([
      'Runs the program lp inside the sandbox, with internet access',
      'Changes something outside Dogubako, so agents ask before running it',
      'Needs cups, which is not installed here',
    ]);
  });
});
