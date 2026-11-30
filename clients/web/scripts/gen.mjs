// Generates TypeScript types in src/gen/ from the server-owned contracts in ../../contracts/.
// Placeholder for M0: the generators (quicktype for bui.schema.json, openapi-typescript for
// openapi.json) are wired in once the contracts exist. Always exits 0 so `just gen` never fails here.
import { existsSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const contracts = resolve(here, '../../../contracts');
const inputs = ['openapi.json', 'bui.schema.json'];

if (!existsSync(contracts)) {
  console.log(`gen: no contracts directory at ${contracts}; nothing to generate.`);
  process.exit(0);
}

const present = inputs.filter((name) => existsSync(resolve(contracts, name)));
if (present.length === 0) {
  console.log(`gen: no contract files (${inputs.join(', ')}) found; nothing to generate.`);
} else {
  console.log(`gen: found ${present.join(', ')}; type generation is not wired up yet (M1/M2).`);
}
process.exit(0);
