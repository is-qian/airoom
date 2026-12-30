import assert from 'node:assert/strict';
import { copyFile, mkdir, readFile, readdir } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import ts from 'typescript';

const ui = fileURLToPath(new URL('../', import.meta.url));
const repo = path.resolve(process.argv[2] || path.join(ui, '../plugins'));
const output = path.join(ui, '.plugins/test-panels');
const ids = (await readdir(path.join(repo, 'extensions'))).filter(id => /^[a-z][a-z0-9-]*$/.test(id));
assert.ok(ids.length);
assert.equal(await readFile(path.join(ui, 'src/workspaceExtension.ts'), 'utf8'),
  await readFile(path.join(repo, 'sdk/react/workspace.ts'), 'utf8'), 'Workspace SDK differs from host');
const config = ts.getParsedCommandLineOfConfigFile(path.join(repo, 'tsconfig.json'), {}, ts.sys);
const file = path.join(ui, 'panel-contract.ts');
const content = ids.map((id, i) => {
  const entry = path.relative(ui, path.join(repo, 'extensions', id, 'frontend/src/index.tsx')).split(path.sep).join('/');
  return `import * as panel${i} from './${entry}';\nconst check${i}: import('./src/workspaceExtension').PanelModule = panel${i};`;
}).join('\n');
const host = ts.createCompilerHost(config.options);
const get = host.getSourceFile.bind(host);
host.getSourceFile = (name, ...args) => name === file
  ? ts.createSourceFile(file, content, ts.ScriptTarget.Latest) : get(name, ...args);
const program = ts.createProgram([file], config.options, host);
const errors = ts.getPreEmitDiagnostics(program);
if (errors.length) throw Error(ts.formatDiagnostics(errors, host));
await mkdir(output, { recursive: true });
for (const id of ids) {
  if (process.argv[3] && id !== 'notebook') {
    await copyFile(path.join(process.argv[3], id, 'panel.js'), path.join(output, 'legacy-' + id + '.js'));
  }
  await copyFile(path.join(repo, 'target/panels', id + '.js'), path.join(output, id + '.js'));
}
console.log(ids.length, 'panel contracts checked');
