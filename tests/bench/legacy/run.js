// Measures the legacy app (tag legacy-final) and the current main on the same boards.
//
//   node tests/bench/legacy/run.js --legacy ../NULLRADIX-Harness-legacy --out result.json
//
// Both servers must be built in release mode first; see the options below.
import { execFileSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { arch, cpus, release, tmpdir, totalmem } from 'node:os';
import { join, resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { Legacy, Main } from './apps.js';
import { cpuLoad, stats } from './lib.js';
import { BIG_LOG_LINES, SIZES, seedBoards, seedLegacyRuns, seedMainRuns } from './seed.js';
import { bigRun, httpScenarios, idleMemory, loadedMemory, startTimes } from './scenarios.js';
import { runUi } from './ui.js';

process.removeAllListeners('warning');

const HELP = `Options:
  --legacy <dir>     worktree of legacy-final with target/release/nullradix.exe and packages/web/dist
  --main <dir>       main checkout with target/release/nullradix.exe and web/dist (default: this repository)
  --apps <list>      legacy,main (default both)
  --sizes <list>     tickets on the main board (default ${SIZES.join(',')})
  --reps <n>         repetitions of starts and UI scenarios (default 7)
  --samples <n>      requests per HTTP scenario (default 30)
  --lines <n>        log lines of a ticket run (default 200)
  --cache <dir>      where seeded homes are kept (default <temp>/nullradix-perf)
  --out <file>       write the result as JSON
  --no-ui            skip the browser scenarios
  --reseed           throw away cached homes first`;

const { values } = parseArgs({
  options: {
    legacy: { type: 'string' },
    main: { type: 'string', default: resolve(import.meta.dirname, '..', '..', '..') },
    apps: { type: 'string', default: 'legacy,main' },
    sizes: { type: 'string', default: SIZES.join(',') },
    reps: { type: 'string', default: '7' },
    samples: { type: 'string', default: '30' },
    lines: { type: 'string', default: '200' },
    cache: { type: 'string', default: join(tmpdir(), 'nullradix-perf') },
    out: { type: 'string' },
    'no-ui': { type: 'boolean', default: false },
    reseed: { type: 'boolean', default: false },
    help: { type: 'boolean', default: false },
  },
});

if (values.help || (values.apps.includes('legacy') && values.legacy === undefined)) {
  console.log(HELP);
  process.exit(values.help ? 0 : 1);
}

const log = (line) => process.stderr.write(`${line}\n`);
const reps = Number(values.reps);
const samples = Number(values.samples);
const lines = Number(values.lines);

function create(name) {
  return name === 'legacy' ? new Legacy(values.legacy) : new Main(values.main);
}

// A home holding the seeded boards, runs and logs of one app; built once and reused.
async function prepare(app, size) {
  const home = join(values.cache, `${app.name}-${String(size)}-${String(lines)}`);
  const seedFile = join(home, 'bench-seed.json');
  if (values.reseed) rmSync(home, { recursive: true, force: true });
  if (existsSync(seedFile)) return { home, seed: JSON.parse(readFileSync(seedFile, 'utf8')) };
  log(`seeding ${app.name} with ${String(size)} tickets`);
  mkdirSync(home, { recursive: true });
  await app.start(home);
  const seed = await seedBoards(app, size, log);
  await app.stop();
  log('  adding runs and logs');
  seed.big = app.name === 'legacy'
    ? seedLegacyRuns(home, seed.tickets, lines, 1, seed.main.id, BIG_LOG_LINES)
    : seedMainRuns(home, seed.tickets, lines, BIG_LOG_LINES);
  writeFileSync(seedFile, JSON.stringify(seed));
  return { home, seed };
}

function machine() {
  return { os: release(), arch: arch(), cpu: cpus()[0].model, cpus: cpus().length, memGb: Math.round(totalmem() / 2 ** 30), node: process.version };
}

const commit = (dir) => execFileSync('git', ['-C', dir, 'rev-parse', '--short', 'HEAD'], { encoding: 'utf8' }).trim();
const result = { commits: { main: commit(values.main), legacy: values.legacy ? commit(values.legacy) : null }, date: new Date().toISOString(), machine: machine(), options: { reps, samples, lines, bigLogLines: BIG_LOG_LINES }, apps: {} };

for (const name of values.apps.split(',')) {
  const app = create(name);
  result.apps[name] = {};

  const empty = join(values.cache, `${name}-empty`);
  rmSync(empty, { recursive: true, force: true });
  const emptyStarts = [];
  for (let i = 0; i < reps + 1; i += 1) {
    rmSync(empty, { recursive: true, force: true });
    mkdirSync(empty, { recursive: true });
    emptyStarts.push(await app.start(empty));
    if (i === reps) result.apps[name].idleEmpty = await idleMemory(app, 3000);
    await app.stop();
  }
  result.apps[name].startEmpty = stats(emptyStarts.slice(1));
  log(`${name}: start on an empty home ${String(result.apps[name].startEmpty.median)} ms`);

  for (const size of values.sizes.split(',').map(Number)) {
    log(`${name} / ${String(size)} tickets`);
    const { home: pristine, seed } = await prepare(app, size);
    // measure on a copy, so the seeded home stays as it was after the run
    const home = join(values.cache, `work-${name}`);
    rmSync(home, { recursive: true, force: true });
    cpSync(pristine, home, { recursive: true });
    const entry = { cpuLoadBefore: await cpuLoad() };
    entry.startSeeded = await startTimes(app, home, seed, reps);
    log(`  start on the seeded home ${String(entry.startSeeded.health.median)} ms, to the board ${String(entry.startSeeded.board.median)} ms`);
    await app.start(home);
    entry.idleSeeded = await idleMemory(app);
    Object.assign(entry, await httpScenarios(app, seed, samples, log));
    entry.bigRun = await bigRun(app, seed, Math.min(samples, 10));
    entry.loadedMemory = await loadedMemory(app, seed);
    if (!values['no-ui']) entry.ui = await runUi(app, seed, reps, log);
    await app.stop();
    result.apps[name][size] = entry;
  }
}

if (values.out) writeFileSync(values.out, JSON.stringify(result, null, 2));
console.log(JSON.stringify(result, null, 2));
