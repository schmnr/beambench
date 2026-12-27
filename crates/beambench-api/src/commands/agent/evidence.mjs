// A fresh, offline calculation. Only the TypeScript modules embedded in the
// host binary can be loaded. Client data is passed separately as JSON.
import { registerHooks, stripTypeScriptTypes } from 'node:module';

const chunks = [];
for await (const chunk of process.stdin) chunks.push(chunk);
const { sources, task, input } = JSON.parse(Buffer.concat(chunks).toString('utf8'));
registerHooks({
  resolve(name) {
    if (!Object.hasOwn(sources, name)) throw new Error('Unknown evidence module.');
    return { shortCircuit: true, url: 'beam:' + name };
  },
  load(url) {
    const source = stripTypeScriptTypes(sources[url.slice('beam:'.length)]);
    return { shortCircuit: true, format: 'module', source };
  },
});

const { evidenceTool } = await import('./laserEvidenceTools');
try {
  const result = await evidenceTool(task, input);
  process.stdout.write(JSON.stringify({ result }));
} catch (error) {
  process.stdout.write(JSON.stringify({ error: error.message }));
}
