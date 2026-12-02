import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import ts from 'typescript';

/**
 * The community page used to offer only 32K/128K/256K while the official page offered the RoPE-extended
 * sizes too, so the same installer (setup.py takes --context on both paths) looked capable of more on one
 * tab than the other. Both lists are module-level number arrays; read them out of the syntax tree so a
 * preset added on one side has to be added on the other.
 */
const numbersOf = (file, name) => {
  const source = ts.createSourceFile(file, readFileSync(file, 'utf8'), ts.ScriptTarget.ES2022, true);
  const found = [];
  const visit = node => {
    if (ts.isVariableDeclaration(node) && node.name.getText() === name && node.initializer
      && ts.isArrayLiteralExpression(node.initializer)) {
      for (const item of node.initializer.elements) {
        if (ts.isNumericLiteral(item)) found.push(Number(item.getText()));
      }
    }
    node.forEachChild(visit);
  };
  visit(source);
  assert.ok(found.length, `no numeric ${name} array in ${file}`);
  return found;
};

const here = fileURLToPath(new URL('./', import.meta.url));
const official = numbersOf(`${here}ModelDownloadPage.tsx`, 'DOWNLOAD_CONTEXT_PRESETS');
const community = numbersOf(`${here}CommunityModelDetail.tsx`, 'CONTEXTS');

test('the community page offers the same context presets as the official page', () => {
  assert.deepEqual(community, official);
});

test('the community presets still cover the trained window and the RoPE-extended sizes', () => {
  assert.deepEqual(community, [32768, 131072, 262144, 393216, 524288, 1048576]);
  const communitySource = readFileSync(`${here}CommunityModelDetail.tsx`, 'utf8');
  // past 262,144 setup scales RoPE instead of staying in spec, so the page has to say so and keep the field open
  assert.match(communitySource, /isExtendedContext/);
  assert.match(communitySource, /实验性/);
  assert.match(communitySource, /max=\{1048576\}/);
});
