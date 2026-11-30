/* global window, document, requestAnimationFrame */
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import { chromium } from 'playwright';
import { memory, now, pidsWithCommandLine, sleep, stats } from './lib.js';

const SETTLE_MS = 500;

// Runs before page scripts and records card times, the end of the start overlay and React commits.
function probe() {
  const noop = () => undefined;
  const state = {
    first: null,
    last: 0,
    count: 0,
    overlayGone: null,
    commits: 0,
    longTasks: 0,
    longTaskMs: 0,
  };
  window.__bench = state;
  state.cardOf = (key) =>
    [...document.getElementsByTagName('article')].find(
      (article) =>
        article.dataset.id === key || article.querySelector('.card-id')?.textContent === key,
    ) ?? null;
  // the heading of the column a card sits in, to see a ticket change its status
  state.headingOf = (key) =>
    state.cardOf(key)?.closest('section, .column')?.querySelector('h2')?.textContent ?? null;
  // columns that scroll; a long one may only put the cards in view into the page
  state.scrollers = () =>
    [...document.querySelectorAll('section, .column')].filter(
      (column) => column.scrollHeight > column.clientHeight,
    );
  window.__REACT_DEVTOOLS_GLOBAL_HOOK__ = {
    supportsFiber: true,
    renderers: new Map(),
    inject() {
      return 1;
    },
    onScheduleFiberRoot: noop,
    onCommitFiberRoot() {
      state.commits += 1;
    },
    onCommitFiberUnmount: noop,
    checkDCE: noop,
  };
  const cards = document.getElementsByTagName('article');
  const tick = () => {
    const at = performance.now();
    if (cards.length !== state.count) {
      state.count = cards.length;
      state.last = at;
      if (state.first === null && cards.length > 0) state.first = at;
    }
    if (state.overlayGone === null && document.readyState !== 'loading') {
      const overlay = document.getElementById('start-anim');
      if (overlay === null || overlay.classList.contains('is-done')) state.overlayGone = at;
    }
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
  new PerformanceObserver((list) => {
    for (const entry of list.getEntries()) {
      state.longTasks += 1;
      state.longTaskMs += entry.duration;
    }
  }).observe({ type: 'longtask', buffered: true });
}

async function launch() {
  const profile = mkdtempSync(join(tmpdir(), 'nullradix-perf-browser-'));
  const context = await chromium.launchPersistentContext(profile, {
    headless: true,
    viewport: { width: 1600, height: 900 },
    args: ['--disable-extensions', '--no-first-run'],
  });
  await context.addInitScript(probe);
  return {
    context,
    profile,
    async close() {
      await context.close();
      rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
    },
  };
}

// Memory of every process of this browser, found through its unique profile folder.
async function browserMemory(profile) {
  return memory(await pidsWithCommandLine(basename(profile)));
}

async function settled(page) {
  await page.waitForFunction(
    (quiet) => {
      const state = window.__bench;
      return (
        state.first !== null && performance.now() - state.last > quiet && state.overlayGone !== null
      );
    },
    SETTLE_MS,
    { timeout: 60_000, polling: 50 },
  );
}

// Cold load of the board in a new browser, one run.
async function coldLoad(app, seed) {
  const browser = await launch();
  try {
    const page = await browser.context.newPage();
    const entry = await app.uiEntry(seed);
    // a first visit signs in and warms the server; the browser then drops its cache and reloads
    await page.goto(app.baseUrl + (entry.signIn ?? entry.path), { waitUntil: 'commit' });
    await settled(page);
    const cdp = await browser.context.newCDPSession(page);
    await cdp.send('Network.enable');
    await cdp.send('Network.clearBrowserCache');
    await cdp.send('Performance.enable');
    await page.evaluate(() => {
      sessionStorage.removeItem('nullradix-started');
    });
    await page.goto('about:blank');
    const before = await cdp.send('Performance.getMetrics');
    const begin = now();
    await page.goto(app.baseUrl + entry.path, { waitUntil: 'commit' });
    await settled(page);
    const wall = now() - begin;
    const probe = await page.evaluate(() => {
      const state = window.__bench;
      const navigation = performance.getEntriesByType('navigation')[0];
      const resources = performance.getEntriesByType('resource');
      return {
        firstCard: state.first,
        allCards: state.last,
        overlayGone: state.overlayGone,
        commits: state.commits,
        longTasks: state.longTasks,
        longTaskMs: state.longTaskMs,
        cards: state.count,
        domNodes: document.getElementsByTagName('*').length,
        domContentLoaded: navigation.domContentLoadedEventEnd,
        requests: resources.length + 1,
        transferKb: resources.reduce((sum, entry) => sum + entry.encodedBodySize, 0) / 1024,
        scriptKb:
          resources
            .filter((entry) => entry.initiatorType === 'script' || entry.name.endsWith('.js'))
            .reduce((sum, entry) => sum + entry.encodedBodySize, 0) / 1024,
      };
    });
    const named = (found) =>
      Object.fromEntries(found.metrics.map((metric) => [metric.name, metric.value]));
    const [start, end] = [named(before), named(await cdp.send('Performance.getMetrics'))];
    const metrics = Object.fromEntries(
      Object.keys(end).map((name) => [name, end[name] - (start[name] ?? 0)]),
    );
    await sleep(1500);
    const heapMb = (await cdp.send('Runtime.getHeapUsage')).usedSize / 1048576;
    const total = await browserMemory(browser.profile);
    return {
      ...probe,
      wall,
      scriptMs: metrics.ScriptDuration * 1000,
      layoutMs: metrics.LayoutDuration * 1000,
      styleMs: metrics.RecalcStyleDuration * 1000,
      heapMb,
      browserRssMb: total.rssMb,
      browserProcesses: total.processes,
    };
  } finally {
    await browser.close();
  }
}

// Scrolls the columns until the card of the key is in the page and in view, as a user would.
async function reveal(page, key) {
  await page.evaluate(async (wanted) => {
    const state = window.__bench;
    const frame = () =>
      new Promise((resolve) => {
        requestAnimationFrame(() => requestAnimationFrame(resolve));
      });
    for (const column of state.scrollers()) {
      if (state.cardOf(wanted) !== null) break;
      column.scrollTop = 0;
      await frame();
      while (
        state.cardOf(wanted) === null &&
        column.scrollTop + column.clientHeight < column.scrollHeight
      ) {
        column.scrollTop += column.clientHeight / 2;
        await frame();
      }
    }
    const card = state.cardOf(wanted);
    if (card === null) throw new Error(`no card ${wanted} on the board`);
    card.scrollIntoView({ block: 'nearest' });
    await frame();
  }, key);
}

// Scrolls every column back to its top, where a board opens.
async function toTop(page) {
  await page.evaluate(() => {
    for (const column of window.__bench.scrollers()) column.scrollTop = 0;
  });
  await sleep(SETTLE_MS);
}

// Interactions on one loaded board: open a ticket, change its status, switch boards.
async function interactions(app, seed, runs, log) {
  const browser = await launch();
  const out = { openTicket: [], moveTicket: [], switchToSide: [], switchBack: [] };
  try {
    const page = await browser.context.newPage();
    const entry = await app.uiEntry(seed);
    // as in the cold load: the sign-in lands on the board once the key is kept, then a reload
    await page.goto(app.baseUrl + (entry.signIn ?? entry.path), { waitUntil: 'commit' });
    await settled(page);
    await page.goto(app.baseUrl + entry.path, { waitUntil: 'commit' });
    await settled(page);
    const ticket = seed.tickets.filter((candidate) => candidate.status === 'planned')[1].key;
    const card = page
      .locator(`article[data-id="${ticket}"], article:has(.card-id:text-is("${ticket}"))`)
      .first();
    const panel = page.locator('aside.db-panel');
    for (let i = -1; i < runs; i += 1) {
      await reveal(page, ticket);
      const begin = now();
      await card.locator('button, .db-card-open').first().click();
      await panel
        .getByText(/\(\d+\/\d+\)/)
        .first()
        .waitFor({ state: 'visible' });
      const took = now() - begin;
      await panel.locator('button.db-panel-close').click();
      await panel.waitFor({ state: 'detached' });
      if (i >= 0) out.openTicket.push(took);
    }
    log('  ui: open ticket done');
    await reveal(page, ticket);
    await card.locator('button, .db-card-open').first().click();
    await panel
      .getByText(/\(\d+\/\d+\)/)
      .first()
      .waitFor({ state: 'visible' });
    const status = panel.locator('select').first();
    for (let i = -1; i < runs; i += 1) {
      const before = await page.evaluate((key) => window.__bench.headingOf(key), ticket);
      const target = (i + 1) % 2 === 0 ? app.uiStatus('in-progress') : app.uiStatus('planned');
      const begin = now();
      await status.selectOption(target);
      await page.waitForFunction(
        ([key, heading]) => window.__bench.headingOf(key) !== heading,
        [ticket, before],
        { polling: 'raf', timeout: 30_000 },
      );
      const took = now() - begin;
      if (i >= 0) out.moveTicket.push(took);
      await sleep(300);
    }
    await panel.locator('button.db-panel-close').click();
    log('  ui: move ticket done');
    // a board comes back with its columns at the top: count the cards there
    await toTop(page);
    const mainCards = await page.evaluate(() => window.__bench.count);
    for (let i = -1; i < runs; i += 1) {
      const begin = now();
      await app.uiSwitchBoard(page, 'Side');
      await page.waitForFunction(
        (count) => window.__bench.count !== count && window.__bench.count > 0,
        mainCards,
        { polling: 'raf', timeout: 30_000 },
      );
      const toSide = now() - begin;
      await app.uiAfterSwitch(page);
      await sleep(300);
      const back = now();
      await app.uiSwitchBoard(page, 'Main');
      await page.waitForFunction((count) => window.__bench.count === count, mainCards, {
        polling: 'raf',
        timeout: 30_000,
      });
      const toMain = now() - back;
      await app.uiAfterSwitch(page);
      if (i >= 0) {
        out.switchToSide.push(toSide);
        out.switchBack.push(toMain);
      }
      await sleep(300);
    }
    log('  ui: board switch done');
  } finally {
    await browser.close();
  }
  return Object.fromEntries(Object.entries(out).map(([name, values]) => [name, stats(values)]));
}

function summarize(runs) {
  const keys = Object.keys(runs[0]);
  return Object.fromEntries(keys.map((key) => [key, stats(runs.map((run) => run[key]))]));
}

// Memory of a browser showing nothing, to subtract from the pages.
async function blankBrowser() {
  const browser = await launch();
  try {
    const page = await browser.context.newPage();
    await page.goto('about:blank');
    await sleep(1500);
    return await browserMemory(browser.profile);
  } finally {
    await browser.close();
  }
}

// Browser scenarios: cold board load with a browser per run, and actions on a loaded board.
export async function runUi(app, seed, runs, log) {
  const loads = [];
  for (let i = 0; i < runs + 1; i += 1) {
    const load = await coldLoad(app, seed);
    if (i > 0) loads.push(load);
  }
  log(`  ui: cold board ${String(stats(loads.map((load) => load.allCards)).median)} ms`);
  return {
    blankBrowser: await blankBrowser(),
    coldLoad: summarize(loads),
    interactions: await interactions(app, seed, runs, log),
  };
}
