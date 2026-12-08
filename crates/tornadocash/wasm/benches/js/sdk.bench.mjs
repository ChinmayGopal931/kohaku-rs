import { inject, test } from 'vitest';
import { loadSdk, loadArtifactBytes } from '#runtime';

const runOptions = {
  iterations: 10, time: 0,
  warmup: true, warmupIterations: 1, warmupTime: 0,
};
const options = name => ({
  perProject: true,
  writeResult: `${inject('resultPath')}/${name}.json`,
});
let sdk, bytes;
async function initialize() {
  sdk ??= await loadSdk();
  bytes ??= await loadArtifactBytes();
}

// Use a fresh generated module; artifacts are deliberately not loaded here.
test('cold start: generated bindings and WASM initialization', async ({ bench }) => {
  let fresh;
  await bench('cold-start', { ...options('cold-start'), afterEach() {
    if (fresh && typeof fresh.Note !== 'function') throw new Error('SDK did not initialize');
    fresh = undefined;
  } }, async () => { fresh = await loadSdk(); }).run(runOptions);
});

test('load artifacts: CircuitArtifacts.fromBytes', async ({ bench }) => {
  await initialize();
  await bench('load-artifacts', options('load-artifacts'),
    () => sdk.CircuitArtifacts.fromBytes(bytes)).run(runOptions);
});

test('proving: Withdrawal.prove', async ({ bench }) => {
  await initialize();
  const artifacts = sdk.CircuitArtifacts.fromBytes(bytes);
  const pool = sdk.Pool.known()[0];
  const note = new sdk.Note(`0x${'01'.repeat(31)}`, `0x${'02'.repeat(31)}`);
  const tree = sdk.MerkleTree.fromLeaves([note.commitment()]);
  const proof = tree.proof(0);
  const withdrawal = new sdk.Withdrawal(pool, note, '0x0000000000000000000000000000000000000022');
  let proven;
  await bench('proving', { ...options('proving'), afterEach() {
    proven?.data(); proven = undefined;
  } }, () => { proven = withdrawal.prove(proof, artifacts); }).run({ ...runOptions, iterations: 3 });
});

for (const batchSize of [1, 128]) {
  test(`merkle insertion: ${batchSize} leaves into a 1024-leaf tree`, async ({ bench }) => {
    await initialize();
    const hex = n => `0x${n.toString(16).padStart(64, '0')}`;
    const leaves = Array.from({ length: 1024 }, (_, i) => hex(i + 1));
    const batch = Array.from({ length: batchSize }, (_, i) => hex(1025 + i));
    let current;
    await bench(`merkle-insert-${batchSize}`, {
      ...options(`merkle-insert-${batchSize}`),
      beforeEach() { current = sdk.MerkleTree.fromLeaves(leaves); },
      afterEach() { current.root(); current = undefined; },
    }, () => { current.splice(1024, batch); }).run(runOptions);
  });
}
