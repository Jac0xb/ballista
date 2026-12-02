#!/usr/bin/env node
// Ballista Studio build: bundles src/main.ts (IIFE, minified) and src/styles/studio.css using the
// esbuild package already installed in the workspace (cross-platform JS API).
//
// Modes:
//   node studio/build.mjs
//     -> studio/dist/index.html + studio/dist/assets/studio.{js,css} (+ sourcemaps)
//   node studio/build.mjs --out-dir docs/public/studio --single-file
//     -> single self-contained index.html (CSS + JS inlined) so /studio, /studio/,
//        /ballista/studio/, and file:// all load with zero relative-asset 404s.
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { dirname, isAbsolute, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(root, '..');

function parseArgs(argv) {
  let outDir = join(root, 'dist');
  let singleFile = false;
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--single-file') {
      singleFile = true;
    } else if (arg === '--out-dir') {
      const next = argv[++i];
      if (!next) {
        console.error('--out-dir requires a path');
        process.exit(1);
      }
      outDir = isAbsolute(next) ? next : resolve(repoRoot, next);
    } else {
      console.error(`Unknown argument: ${arg}`);
      process.exit(1);
    }
  }
  return { outDir, singleFile };
}

async function loadEsbuild() {
  const pnpmDir = join(repoRoot, 'node_modules', '.pnpm');
  const candidates = [];
  if (existsSync(pnpmDir)) {
    for (const entry of readdirSync(pnpmDir)) {
      if (entry.startsWith('esbuild@')) {
        candidates.push(join(pnpmDir, entry, 'node_modules', 'esbuild', 'lib', 'main.js'));
      }
    }
  }
  candidates.push(join(repoRoot, 'node_modules', 'esbuild', 'lib', 'main.js'));
  for (const candidate of candidates) {
    if (existsSync(candidate)) {
      return import(pathToFileURL(candidate).href);
    }
  }
  console.error('Could not locate esbuild in workspace node_modules');
  process.exit(1);
}

const { outDir, singleFile } = parseArgs(process.argv.slice(2));
const esbuild = await loadEsbuild();

rmSync(outDir, { recursive: true, force: true });
mkdirSync(outDir, { recursive: true });

const jsOptions = {
  absWorkingDir: root,
  entryPoints: ['src/main.ts'],
  bundle: true,
  format: 'iife',
  globalName: 'BallistaStudio',
  minify: true,
  target: 'es2022',
  platform: 'browser',
  charset: 'utf8',
  legalComments: 'none',
};

const cssOptions = {
  absWorkingDir: root,
  entryPoints: ['src/styles/studio.css'],
  bundle: true,
  minify: true,
  charset: 'utf8',
};

const sourceHtml = readFileSync(join(root, 'index.html'), 'utf8');
const size = (p) => `${(statSync(p).size / 1024).toFixed(1)} KiB`;

if (singleFile) {
  const [jsRes, cssRes] = await Promise.all([
    esbuild.build({ ...jsOptions, write: false }),
    esbuild.build({ ...cssOptions, write: false }),
  ]);
  const css = cssRes.outputFiles[0].text.replace(/<\/style/gi, '<\\/style');
  const js = jsRes.outputFiles[0].text.replace(/<\/script/gi, '<\\/script');

  const cssTagRe = /<link\s+rel="stylesheet"\s+href="[^"]*studio\.css"\s*\/>/;
  const jsTagRe = /<script\s+src="[^"]*studio\.js"\s*><\/script>/;
  if (!cssTagRe.test(sourceHtml) || !jsTagRe.test(sourceHtml)) {
    console.error('index.html must contain studio.css link and studio.js script tags');
    process.exit(1);
  }
  const html = sourceHtml
    .replace(cssTagRe, () => `<style>${css}</style>`)
    .replace(jsTagRe, () => `<script>${js}</script>`);
  const outHtml = join(outDir, 'index.html');
  writeFileSync(outHtml, html);
  console.log(`Ballista Studio built (single-file) → ${outHtml} (${size(outHtml)})`);
} else {
  const assets = join(outDir, 'assets');
  mkdirSync(assets, { recursive: true });
  await Promise.all([
    esbuild.build({ ...jsOptions, sourcemap: true, outfile: join(assets, 'studio.js') }),
    esbuild.build({ ...cssOptions, sourcemap: true, outfile: join(assets, 'studio.css') }),
  ]);
  const html = sourceHtml
    .replace(/(href=")[^"]*studio\.css(")/, '$1./assets/studio.css$2')
    .replace(/(src=")[^"]*studio\.js(")/, '$1./assets/studio.js$2');
  if (!html.includes('./assets/studio.js') || !html.includes('./assets/studio.css')) {
    console.error('index.html must reference studio.css and studio.js');
    process.exit(1);
  }
  writeFileSync(join(outDir, 'index.html'), html);
  console.log(`Ballista Studio built → ${outDir}`);
  console.log(`  index.html        ${size(join(outDir, 'index.html'))}`);
  console.log(`  assets/studio.js  ${size(join(assets, 'studio.js'))}`);
  console.log(`  assets/studio.css ${size(join(assets, 'studio.css'))}`);
}
