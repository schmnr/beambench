#!/usr/bin/env node

// Checks, signs and publishes the laser catalog. The catalog carries data
// only, and is signed with its own key, never the app update key.

import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline/promises';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = dirname(fileURLToPath(import.meta.url));
const APP_DIR = resolve(SCRIPT_DIR, '..');
const ROOT_DIR = resolve(APP_DIR, '..');
const PUBLIC_URL = 'https://updates.beambench.com/lasers/catalog.json';

function usage() {
  console.log(`Usage: npm run catalog:publish -- <catalog.json> --host <ssh host> --remote-dir <folder> [--initial]

Checks the catalog as the app reads it, signs it with the laser catalog key,
uploads it beside the live copy and, after you confirm, puts it in place.

Required:
  <catalog.json>          The catalog to publish.
  --host <ssh host>       The web server, as your ssh configuration names it.
  --remote-dir <folder>   The folder served as ${PUBLIC_URL.replace(/catalog\.json$/, '')}

Options:
  --initial               The first publish only, when no catalog is live yet.

Environment:
  BEAMBENCH_CATALOG_KEY_PATH          The laser catalog private key file.
  TAURI_SIGNING_PRIVATE_KEY_PASSWORD  Its password, if it has one (empty when unset).`);
}

function fail(message) {
  console.error(`Error: ${message}`);
  process.exit(1);
}

function parseArgs(argv) {
  const args = { initial: false };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === '-h' || arg === '--help') {
      usage();
      process.exit(0);
    } else if (arg === '--initial') {
      args.initial = true;
    } else if (arg === '--host' || arg === '--remote-dir') {
      const value = argv[index + 1];
      if (!value || value.startsWith('--')) fail(`${arg} needs a value`);
      args[arg === '--host' ? 'host' : 'remoteDir'] = value;
      index += 1;
    } else if (arg.startsWith('--')) {
      fail(`unknown option ${arg}`);
    } else if (!args.file) {
      args.file = resolve(arg);
    } else {
      fail(`unexpected argument ${arg}`);
    }
  }
  if (!args.file || !args.host || !args.remoteDir) {
    usage();
    process.exit(1);
  }
  return args;
}

/** Quote a value for the remote shell. */
function shellQuote(value) {
  return `'${String(value).replaceAll("'", "'\\''")}'`;
}

function cli(args) {
  return execFileSync('cargo', ['run', '--quiet', '-p', 'beambench-cli', '--', ...args], {
    cwd: ROOT_DIR,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'inherit'],
  });
}

async function fetchText(url) {
  const response = await fetch(url, { headers: { 'Cache-Control': 'no-cache' }, redirect: 'error' });
  return { status: response.status, text: response.ok ? await response.text() : '' };
}

/** The serial of the live catalog. Never guessed: a failure stops. */
async function liveSerial(initial) {
  let live;
  try {
    live = await fetchText(PUBLIC_URL);
  } catch (error) {
    fail(`could not fetch the live catalog: ${error.message}`);
  }
  if (initial) {
    if (live.status !== 404) fail(`--initial is for the first publish, but ${PUBLIC_URL} answered ${live.status}`);
    return 0;
  }
  if (live.status !== 200) fail(`could not fetch the live catalog: ${PUBLIC_URL} answered ${live.status}`);
  const serial = JSON.parse(live.text).serial;
  if (!Number.isSafeInteger(serial)) fail('the live catalog has no serial');
  return serial;
}

/** Ask, and take input that ends before an answer as no. */
async function confirm(question) {
  const prompt = createInterface({ input: process.stdin, output: process.stdout });
  const closed = new Promise((resolve) => prompt.once('close', () => resolve('')));
  try {
    return /^y(es)?$/i.test((await Promise.race([prompt.question(question), closed])).trim());
  } finally {
    prompt.close();
  }
}

/** Run a command that shows its output but never reads the answer meant for confirm(). */
function run(command, args, options = {}) {
  execFileSync(command, args, { ...options, stdio: ['ignore', 'inherit', 'inherit'] });
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const key = process.env.BEAMBENCH_CATALOG_KEY_PATH;
  if (!key) fail('set BEAMBENCH_CATALOG_KEY_PATH to the laser catalog private key');

  const live = await liveSerial(args.initial);
  const checked = JSON.parse(cli(['laser-catalog', 'check', args.file, '--live-serial', String(live), '--json']));
  const serial = checked.serial;

  const work = mkdtempSync(join(tmpdir(), 'laser-catalog-'));
  try {
    const staged = join(work, 'catalog.json');
    copyFileSync(args.file, staged);
    // Only the catalog key signs: never the app update key from this shell.
    const signerEnv = { ...process.env, TAURI_SIGNING_PRIVATE_KEY_PASSWORD: process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD ?? '' };
    delete signerEnv.TAURI_SIGNING_PRIVATE_KEY;
    delete signerEnv.TAURI_SIGNING_PRIVATE_KEY_PATH;
    run('npx', ['tauri', 'signer', 'sign', '-f', key, staged], { cwd: APP_DIR, env: signerEnv });
    // The key in this release must accept the signature, or no app will.
    cli(['laser-catalog', 'verify', staged, `${staged}.sig`]);

    const remote = args.remoteDir.replace(/\/+$/, '');
    run('ssh', [args.host, `mkdir -p ${shellQuote(`${remote}/backups`)}`]);
    run('scp', ['-O', '-p', staged, `${args.host}:${remote}/catalog.json.new`]);
    run('scp', ['-O', '-p', `${staged}.sig`, `${args.host}:${remote}/catalog.json.sig.new`]);

    const dir = shellQuote(remote);
    if (!(await confirm(`Publish serial ${serial} (live: ${live})? [y/N] `))) {
      run('ssh', [args.host, `rm -f ${dir}/catalog.json.new ${dir}/catalog.json.sig.new`]);
      console.log('Nothing was published.');
      return;
    }
    // Keep the live pair, then put the new one in place, in one call.
    const stamp = `catalog-${live}-$(date -u +%Y%m%dT%H%M%SZ)`;
    run('ssh', [args.host, [
      'set -e',
      `cd ${dir}`,
      `if [ -f catalog.json ]; then cp -p catalog.json "backups/${stamp}.json"; fi`,
      `if [ -f catalog.json.sig ]; then cp -p catalog.json.sig "backups/${stamp}.json.sig"; fi`,
      'mv catalog.json.new catalog.json',
      'mv catalog.json.sig.new catalog.json.sig',
    ].join(' && ')]);

    // Check what the public address now serves, as the app will see it.
    const fetched = join(work, 'fetched');
    const [catalog, signature] = await Promise.all([fetchText(PUBLIC_URL), fetchText(`${PUBLIC_URL}.sig`)]);
    if (catalog.status !== 200 || signature.status !== 200) fail('the published catalog could not be fetched back');
    writeFileSync(`${fetched}.json`, catalog.text);
    writeFileSync(`${fetched}.json.sig`, signature.text);
    cli(['laser-catalog', 'verify', `${fetched}.json`, `${fetched}.json.sig`]);
    if (readFileSync(`${fetched}.json`, 'utf8') !== readFileSync(staged, 'utf8')) {
      fail('the public address serves a different catalog; a cache may still hold the old one');
    }
    console.log(`Published laser catalog ${serial}.`);
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

await main();
