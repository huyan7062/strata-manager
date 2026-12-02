import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import ts from 'typescript';

/**
 * The community page used to offer only 32K/128K/256K while the official page offered the RoPE-extended
 * sizes too, so the same installer (setup.py takes --context on both paths) looked capable of more on one
 * tab than the other. Both lists are module-level number arrays; read them out of the syntax tree so a
 * preset added on one side has to be added on the other, then check the controls the page renders around
 * them rather than words that also appear in prose.
 */
const numbersOf = (file, name) => {
  const source = ts.createSourceFile(file, readFileSync(file, 'utf8'), ts.ScriptTarget.ES2022, true);
  const found = [];
  // only module-level declarations count: an array of the same name inside a function must not be picked up
  for (const statement of source.statements) {
    if (!ts.isVariableStatement(statement)) continue;
    for (const declaration of statement.declarationList.declarations) {
      if (declaration.name.getText() !== name || !declaration.initializer || !ts.isArrayLiteralExpression(declaration.initializer)) continue;
      const items = declaration.initializer.elements.filter(ts.isNumericLiteral).map(item => Number(item.getText()));
      if (items.length) found.push(items);
    }
  }
  assert.equal(found.length, 1, `expected exactly one numeric ${name} array in ${file}, found ${found.length}`);
  return found[0];
};

const here = fileURLToPath(new URL('./', import.meta.url));
const official = numbersOf(`${here}ModelDownloadPage.tsx`, 'DOWNLOAD_CONTEXT_PRESETS');
const community = numbersOf(`${here}CommunityModelDetail.tsx`, 'CONTEXTS');

test('the community page offers the same context presets as the official page', () => {
  assert.deepEqual(community, official);
});

test('the community presets still cover the trained window and the RoPE-extended sizes', () => {
  assert.deepEqual(community, [32768, 131072, 262144, 393216, 524288, 1048576]);
});

test('the community page labels the extended presets, keeps the length field and gates the download', () => {
  const page = readFileSync(`${here}CommunityModelDetail.tsx`, 'utf8');
  // inside the preset map itself, so moving the words into a comment does not pass
  assert.match(page, /CONTEXTS\.map\(value =>[\s\S]{0,700}core\.isExtendedContext\(value\)[\s\S]{0,150}<small>\{text\('实验性', 'exp\.'\)\}/);
  // the same free length field the official page offers, with the same range
  assert.match(page, /<NumberField[\s\S]{0,200}min=\{512\} max=\{1048576\}/);
  // and the download button cannot fire while the value is out of that range
  assert.match(page, /disabled=\{[^}]*\|\| !contextValid\}/);
});
