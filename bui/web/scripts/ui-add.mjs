// Adds shadcn/ui components to src/components/ui: `pnpm ui:add dialog popover`.
//
// The package imports itself with relative paths only (no self-reference by name, which bundlers resolve
// unevenly), so this runs the shadcn CLI and rewrites its alias imports: `@ehsandar/bui/lib/utils` →
// `../../lib/utils`, `@ehsandar/bui/components/ui/x` → `./x`. The CLI also mangles the utils alias into
// `from "cn"` and installs an unrelated npm package named `cn`; that is undone too.
import { execFileSync } from 'node:child_process';
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const names = process.argv.slice(2);
if (names.length === 0) {
  console.error('usage: pnpm ui:add <component>…');
  process.exit(2);
}
const run = (cmd, args) => execFileSync(cmd, args, { cwd: root, stdio: 'inherit' });
run('pnpm', ['dlx', 'shadcn@latest', 'add', '--yes', ...names]);

const ui = resolve(root, 'src/components/ui');
for (const file of readdirSync(ui)) {
  const path = resolve(ui, file);
  const text = readFileSync(path, 'utf8');
  const fixed = text
    .replaceAll('from "cn"', 'from "../../lib/utils"')
    .replaceAll('"@ehsandar/bui/lib/utils"', '"../../lib/utils"')
    .replace(/"@ehsandar\/bui\/components\/ui\/([a-z-]+)"/g, '"./$1"');
  if (fixed !== text) writeFileSync(path, fixed);
}
const pkg = JSON.parse(readFileSync(resolve(root, 'package.json'), 'utf8'));
if (pkg.dependencies?.cn) run('pnpm', ['remove', 'cn']);
console.log('Pin any new dependency to an exact version in package.json, then `pnpm install`.');
