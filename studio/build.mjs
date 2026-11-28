#!/usr/bin/env node
// Ballista Studio build: bundles src/main.ts (IIFE, minified, sourcemapped) and the stylesheet with
// the esbuild binary already installed in the workspace, then writes dist/index.html with relative
// asset paths so the page opens both from file:// and over HTTP. Zero new dependencies.
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = dirname(fileURLToPath(import.meta.url));
const esbuild = join(root, '..', 'node_modules', '.pnpm', 'esbuild@0.28.2', 'node_modules', 'esbuild', 'bin', 'esbuild');
if (!existsSync(esbuild)) {
  console.error(`esbuild binary not found at ${esbuild}`);
  process.exit(1);
}

const dist = join(root, 'dist');
const assets = join(dist, 'assets');
rmSync(dist, { recursive: true, force: true });
mkdirSync(assets, { recursive: true });

const run = (args) => execFileSync(esbuild, args, { cwd: root, stdio: ['ignore', 'inherit', 'inherit'] });

run([
  'src/main.ts',
  '--bundle',
  '--format=iife',
  '--global-name=BallistaStudio',
  '--minify',
  '--sourcemap',
  '--target=es2022',
  '--platform=browser',
  '--charset=utf8',
  '--legal-comments=none',
  `--outfile=${join(assets, 'studio.js')}`,
]);
run(['src/styles/studio.css', '--bundle', '--minify', '--sourcemap', '--charset=utf8', `--outfile=${join(assets, 'studio.css')}`]);

const sourceHtml = readFileSync(join(root, 'index.html'), 'utf8');
const html = sourceHtml
  .replace(/(href=")[^"]*studio\.css(")/, '$1./assets/studio.css$2')
  .replace(/(src=")[^"]*studio\.js(")/, '$1./assets/studio.js$2');
if (!html.includes('./assets/studio.js') || !html.includes('./assets/studio.css')) {
  console.error('index.html must reference studio.css and studio.js');
  process.exit(1);
}
writeFileSync(join(dist, 'index.html'), html);

const size = (p) => `${(statSync(p).size / 1024).toFixed(1)} KiB`;
console.log(`Ballista Studio built → ${dist}`);
console.log(`  index.html        ${size(join(dist, 'index.html'))}`);
console.log(`  assets/studio.js  ${size(join(assets, 'studio.js'))}`);
console.log(`  assets/studio.css ${size(join(assets, 'studio.css'))}`);
