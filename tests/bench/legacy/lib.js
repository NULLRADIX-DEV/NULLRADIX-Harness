import { execFile, spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { promisify } from 'node:util';

const run = promisify(execFile);

export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

export const now = () => performance.now();

// Median, spread and extremes of a list of timings; values rounded to a tenth.
export function stats(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const pick = (share) => sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * share))];
  const round = (value) => Math.round(value * 10) / 10;
  const middle = sorted.length >> 1;
  const median =
    sorted.length % 2 === 1 ? sorted[middle] : (sorted[middle - 1] + sorted[middle]) / 2;
  return {
    median: round(median),
    min: round(sorted[0]),
    max: round(sorted[sorted.length - 1]),
    p90: round(pick(0.9)),
    runs: sorted.length,
  };
}

// Calls `action` `runs` times after `warmup` unmeasured calls; it may return its own time.
export async function repeat(runs, action, warmup = 1) {
  for (let i = 0; i < warmup; i += 1) await action(-1 - i);
  const times = [];
  for (let i = 0; i < runs; i += 1) {
    const start = now();
    const own = await action(i);
    times.push(typeof own === 'number' ? own : now() - start);
  }
  return stats(times);
}

export async function freePort() {
  return new Promise((resolve, reject) => {
    const probe = createServer();
    probe.on('error', reject);
    probe.listen(0, '127.0.0.1', () => {
      const { port } = probe.address();
      probe.close(() => {
        resolve(port);
      });
    });
  });
}

// Spawns a program and keeps the last output for error messages.
export function spawnQuiet(command, args, options) {
  const child = spawn(command, args, {
    windowsHide: true,
    stdio: ['ignore', 'pipe', 'pipe'],
    ...options,
  });
  const tail = { text: '' };
  const keep = (chunk) => {
    tail.text = `${tail.text}${chunk}`.slice(-4000);
  };
  child.stdout.on('data', keep);
  child.stderr.on('data', keep);
  child.exited = new Promise((resolve) => child.once('exit', resolve));
  child.tail = tail;
  return child;
}

export async function killTree(child) {
  if (child.exitCode !== null || child.pid === undefined) return;
  await run('taskkill', ['/pid', String(child.pid), '/T', '/F']).catch(() => undefined);
  await Promise.race([child.exited, sleep(5000)]);
}

// Memory of processes in megabytes: resident (working set) and private commit.
export async function memory(pids) {
  if (pids.length === 0) return { rssMb: 0, privateMb: 0, processes: 0 };
  const script =
    `$ids = @(${pids.join(',')}); $p = Get-Process -Id $ids -ErrorAction SilentlyContinue; ` +
    `@{ rss = ($p | Measure-Object WorkingSet64 -Sum).Sum; priv = ($p | Measure-Object PrivateMemorySize64 -Sum).Sum; n = @($p).Count } | ConvertTo-Json -Compress`;
  const { stdout } = await run('powershell', ['-NoProfile', '-NonInteractive', '-Command', script]);
  const found = JSON.parse(stdout);
  const mb = (bytes) => Math.round((bytes / 1048576) * 10) / 10;
  return { rssMb: mb(found.rss ?? 0), privateMb: mb(found.priv ?? 0), processes: found.n };
}

// Ids of the processes whose command line mentions `marker`, with all their descendants.
export async function pidsWithCommandLine(marker) {
  const script =
    `$all = Get-CimInstance Win32_Process; ` +
    `$set = New-Object 'System.Collections.Generic.HashSet[int]'; ` +
    `foreach ($p in $all) { if ($p.ProcessId -ne $PID -and $p.CommandLine -like '*${marker.replaceAll("'", "''")}*') { [void]$set.Add([int]$p.ProcessId) } }; ` +
    `do { $added = $false; foreach ($p in $all) { if ($set.Contains([int]$p.ParentProcessId) -and -not $set.Contains([int]$p.ProcessId)) { [void]$set.Add([int]$p.ProcessId); $added = $true } } } while ($added); ` +
    `$set -join ' '`;
  const { stdout } = await run('powershell', ['-NoProfile', '-NonInteractive', '-Command', script]);
  return stdout.split(/\s+/).filter(Boolean).map(Number);
}

// Small seeded generator so that both apps get the same tickets.
export function random(seed) {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export function formatTable(rows, columns) {
  const widths = columns.map((column) =>
    Math.max(column.length, ...rows.map((row) => String(row[column] ?? '').length)),
  );
  const line = (cells) => cells.map((cell, i) => String(cell).padEnd(widths[i])).join('  ');
  return [
    line(columns),
    line(widths.map((width) => '-'.repeat(width))),
    ...rows.map((row) => line(columns.map((c) => row[c] ?? ''))),
  ].join('\n');
}

// Load of the whole machine in percent right now; busy neighbours such as a compiler show up here.
export async function cpuLoad() {
  const { stdout } = await run('powershell', [
    '-NoProfile',
    '-NonInteractive',
    '-Command',
    '(Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average',
  ]);
  return Number(stdout.trim());
}
