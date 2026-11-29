import { Legacy } from './apps.js';
import { cpSync, rmSync } from 'node:fs';
import { chromium } from 'playwright';
const app = new Legacy('C:/Users/Trist/source/repos/_NULLRADIX/NULLRADIX-Harness-legacy');
const home = 'C:/Users/Trist/AppData/Local/Temp/nullradix-perf/work-dbg';
rmSync(home, { recursive: true, force: true });
cpSync('C:/Users/Trist/AppData/Local/Temp/nullradix-perf/legacy-300-200', home, {
  recursive: true,
});
await app.start(home);
const seed = JSON.parse((await import('node:fs')).readFileSync(home + '/bench-seed.json', 'utf8'));
const entry = await app.uiEntry(seed);
const browser = await chromium.launch();
const page = await (await browser.newContext({ viewport: { width: 1600, height: 900 } })).newPage();
await page.goto(app.baseUrl + entry.path);
await page.waitForSelector('article');
await page.waitForFunction(() => !document.getElementById('start-anim'));
const ticket = seed.tickets.find((t) => t.status === 'planned').key;
console.log('ticket', ticket);
await page
  .locator('article', { hasText: ticket })
  .first()
  .locator('button, .db-card-open')
  .first()
  .click();
const panel = page.locator('aside.db-panel');
await panel
  .getByText(/\(\d+\/\d+\)/)
  .first()
  .waitFor();
const sel = panel.locator('select').first();
console.log(
  await sel.evaluate(
    (s) => [...s.options].map((o) => o.value + ':' + o.textContent).join(',') + ' sel=' + s.value,
  ),
);
await sel.selectOption('in_progress');
await page.waitForTimeout(2500);
await page.screenshot({ path: 'C:/Users/Trist/AppData/Local/Temp/shot-dbg.png' });
console.log(await sel.evaluate((s) => s.value));
console.log(
  await page.evaluate((k) => {
    const c = [...document.getElementsByTagName('article')].find((a) => a.textContent.includes(k));
    return c?.closest('section, .column')?.querySelector('h2')?.textContent;
  }, ticket),
);
await browser.close();
await app.stop();
