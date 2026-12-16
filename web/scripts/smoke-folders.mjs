// Drive Chromium's real drag-and-drop filesystem handles using a disk fixture.
// This exercises directory transfer into a worker, native WASI walking, empty
// directories, and timestamps without depending on the system picker dialog.
import assert from 'node:assert/strict';
import { mkdtemp, mkdir, readFile, rm, utimes, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

export async function smokeFolders(page, baseURL) {
  const parent = await mkdtemp(join(tmpdir(), 'dogubako-folders-'));
  const folder = join(parent, 'chosen');
  const cdp = await page.context().newCDPSession(page);
  try {
    await mkdir(join(folder, 'empty'), { recursive: true });
    await writeFile(join(folder, 'sample.txt'), 'private folder contents');
    const modified = new Date('2023-04-05T06:07:08Z');
    await utimes(join(folder, 'sample.txt'), modified, modified);
    await page.goto(baseURL + '#/tool/files.manifest');
    const box = page.locator('[data-param="path"] input');
    await box.waitFor();
    const rect = await box.boundingBox();
    const position = { x: Math.floor(rect.x + rect.width / 2), y: Math.floor(rect.y + rect.height / 2) };
    const drag = { items: [], files: [folder], dragOperationsMask: 1 };
    for (const type of ['dragEnter', 'dragOver', 'drop']) {
      await cdp.send('Input.dispatchDragEvent', { type, ...position, data: drag });
    }
    await page.waitForFunction(() => document.querySelector('[data-param="path"] input')?.value === 'chosen');
    // The default CSV export lists files. Turn on folders as well.
    const advanced = page.getByRole('button', { name: /Advanced/ }).first();
    if (!await page.locator('[data-param="include_dirs"]').isVisible()) await advanced.click();
    await page.locator('[data-param="include_dirs"] [role="switch"]').click();
    await page.getByRole('button', { name: /^Run( now)?$/ }).click();
    const artifact = page.getByText('chosen-manifest.csv', { exact: true }).first();
    await artifact.waitFor();
    const [download] = await Promise.all([
      page.waitForEvent('download'),
      page.locator('li.artifact').filter({ hasText: 'chosen-manifest.csv' }).getByRole('button', { name: 'Save…' }).click(),
    ]);
    const csv = await readFile(await download.path(), 'utf8');
    assert.match(csv, /sample\.txt,23,2023-04-05T06:07:08Z/);
    assert.match(csv, /empty,0,,inode\/directory/);
    assert.equal(await readFile(join(folder, 'sample.txt'), 'utf8'), 'private folder contents');
    const limited = await page.context().newPage();
    try {
      await limited.addInitScript(() => Object.defineProperty(window, 'showDirectoryPicker', { value: undefined }));
      await limited.goto(baseURL + '#/tool/files.manifest');
      await limited.getByRole('heading', { name: 'Page not found' }).waitFor();
      await limited.goto(baseURL + '#/tool/text.case');
      await limited.locator('[data-param="text"] textarea').waitFor();
    } finally {
      await limited.close();
    }
  } finally {
    await cdp.detach();
    await rm(parent, { recursive: true, force: true });
  }
}
