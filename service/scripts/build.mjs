#!/usr/bin/env node
// Bundles the worker with esbuild for the workerd runtime and checks that the output
// depends on no Node built-ins. `wrangler deploy` does its own bundling; this script is
// the host-agnostic artifact (dist/worker.js) and the test suite's portability check.
//
//   node scripts/build.mjs        → dist/worker.js

import { build } from 'esbuild';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const serviceDir = resolve(dirname(fileURLToPath(import.meta.url)), '..');

/**
 * @param {{ outdir?: string, format?: 'esm' | 'iife', write?: boolean }} [options]
 *   `iife` exposes the module as globalThis.__dollyscopeWorker (used by the sandbox test).
 */
export async function buildWorker({ outdir = join(serviceDir, 'dist'), format = 'esm', write = true } = {}) {
  return build({
    entryPoints: [join(serviceDir, 'src', 'index.ts')],
    bundle: true,
    format,
    ...(format === 'iife' ? { globalName: '__dollyscopeWorker' } : {}),
    // "neutral" resolves no Node built-ins: importing one fails the build.
    platform: 'neutral',
    conditions: ['workerd', 'worker', 'browser'],
    mainFields: ['module', 'main'],
    target: 'es2022',
    outfile: join(outdir, format === 'esm' ? 'worker.js' : 'worker.iife.js'),
    metafile: true,
    write,
    legalComments: 'none',
    logLevel: 'silent',
  });
}

const NODE_PATTERNS = [
  [/\bfrom\s*["']node:|\bimport\s*\(\s*["']node:/, 'node: import'],
  [/(?<![\w$.])require\s*\(/, 'require()'],
  [/(?<![\w$.])process\.(env|versions|platform|nextTick)\b/, 'process global'],
  [/(?<![\w$.])Buffer\.(from|alloc|concat|isBuffer)\b/, 'Buffer global'],
  [/(?<![\w$.])(__dirname|__filename)\b/, '__dirname/__filename'],
];

/** Returns a list of problems (empty = portable). */
export function findNodeDependencies(result) {
  const problems = [];
  for (const [file, output] of Object.entries(result.metafile.outputs)) {
    for (const imp of output.imports) problems.push(`${file} imports ${imp.path}`);
  }
  for (const file of result.outputFiles ?? []) {
    for (const [pattern, label] of NODE_PATTERNS) if (pattern.test(file.text)) problems.push(`${label} in ${file.path}`);
  }
  return problems;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const result = await buildWorker({ write: false });
  const problems = findNodeDependencies(result);
  if (problems.length) {
    console.error(`Worker bundle is not portable:\n  ${problems.join('\n  ')}`);
    process.exit(1);
  }
  const { mkdirSync, writeFileSync } = await import('node:fs');
  for (const file of result.outputFiles) {
    mkdirSync(dirname(file.path), { recursive: true });
    writeFileSync(file.path, file.contents);
    console.log(`${relative(process.cwd(), file.path)}  ${(file.contents.length / 1024).toFixed(1)} KiB, no Node built-ins`);
  }
}
