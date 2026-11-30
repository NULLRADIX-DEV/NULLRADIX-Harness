import { readFile, readdir } from 'node:fs/promises';
import { join } from 'node:path';
import { expect, test } from '@playwright/test';
import { webDist } from '../support/paths';

// elkjs is EPL or GPL; the build points Mermaid at a stub instead.
test('the built web UI ships no ELK layout', async () => {
  const assets = join(webDist, 'assets');
  const scripts = (await readdir(assets)).filter((name) => name.endsWith('.js'));
  expect(scripts.length).toBeGreaterThan(0);
  const shipped: string[] = [];
  for (const name of scripts) {
    const code = await readFile(join(assets, name), 'utf8');
    if (/org\.eclipse\.elk|Eclipse Public License/.test(code)) shipped.push(name);
  }
  expect(shipped).toEqual([]);
});
