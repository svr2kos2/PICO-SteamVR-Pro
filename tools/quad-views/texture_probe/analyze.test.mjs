import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = fileURLToPath(new URL('./analyze.mjs', import.meta.url));
function report(input) {
    const stdout = execFileSync(process.execPath, [script, '--json', '-'], { input, encoding: 'utf8' });
    return JSON.parse(stdout)[0];
}

test('explicit content IDs retain timing, phase and policy statistics', () => {
    const { checks, overall: s, phase, buckets } = report(`
        APP 1 warmup 1000 0 800 1000 2000 11000000 1
        APP 2 fast 3000 10000 12000 13000 14000 22000000 2
        APP 3 slow 16000 20000 35000 36000 37000 44000000 3
        APP 4 tail 1000 40000 41000 41000 42000 55000000 4
        PRESENT 0 0 0 0 0 0 0 0 0
        PRESENT 1 1100 1 1 1 1 1 1 0
        PRESENT 2 13500 2 2 2 2 2 2 1
        PRESENT 3 36500 3 3 2 2 3 2 2
        PRESENT 4 42000 4 4 4 4 4 4 4
        PRESENT 5 54001 4 4 4 4 4 4 4
    `);
    assert.deepEqual(Object.keys(phase), ['fast', 'slow']);
    assert.equal(checks.outside, 2);
    assert.deepEqual(s.durationMs, [3, 16]);
    assert.deepEqual(s.intervalMs, [12, 23]);
    assert.equal(buckets['[15,22.22)ms'].detail.older, 1);
    assert.equal(s.detail.percent, 50);
    assert.equal(s.preSequence.wrong, 1);
    assert.equal(s.sequence.wrong, 0);
    assert.equal(s.after.wrong, 2);
    assert.equal(s.inEnd, 2);
    assert.equal(s.pendingAtSubmit, undefined);
});

test('same image resubmitted in a new phase is distinct from repeated Present', () => {
    const { overall: s, phase } = report(`
        APP 1 fast 1000 0 900 1000 2000 11000000 1
        APP 2 reuse 1000 10000 11000 11000 12000 22000000 1
        APP 3 reuse 1000 20000 20900 21000 22000 33000000 3
        PRESENT 0 1100 1 1 1 1 1 1 0
        PRESENT 1 10500 1 1 1 1 1 1 1
        PRESENT 2 11500 1 1 1 1 1 1 1
        PRESENT 3 22000 3 3 3 3 3 3 1
    `);
    assert.equal(s.repeats, 2);
    assert.equal(s.sameSubmissionRepeats, 1);
    assert.equal(s.reusedSubmissions, 1);
    assert.equal(s.reusedPresents, 1);
    assert.equal(s.inEnd, 3);
    assert.equal(s.unseen, 0);
    assert.equal(s.detail.wrong, 0);
    assert.equal(s.before.wrong, 0);
    assert.equal(s.sequence.wrong, 1);
    assert.equal(phase.reuse.preSequence.percent, 50);
    assert.deepEqual(phase.reuse.lagMs, [0.5, 1]);
    assert.deepEqual(phase.fast.lagMs, [0.1, 9.5]);
});

test('missing submissions and unreadable markers do not inflate unique skips or matches', () => {
    const { checks, overall: s } = report(`
        APP 1 reuse 1000 0 900 1000 2000 11000000 1
        APP 2 reuse 1000 10000 11000 11000 12000 22000000 1
        APP 3 reuse 1000 20000 21000 21000 22000 33000000 3
        APP 4 reuse 1000 30000 31000 31000 32000 44000000 4
        PRESENT 0 1100 1 1 1 1 1 1 0
        PRESENT 1 11500 2 2 0 0 1 1 1
        PRESENT 2 21500 3 4 3 3 3 3 1
        PRESENT 3 31500 4 4 4 3 4 4 3
    `);
    assert.equal(checks.baseUnavailable, 2);
    assert.equal(checks.baseSplit, 1);
    assert.equal(checks.detailSplit, 1);
    assert.equal(s.unseen, 2);
    assert.equal(s.skipped, 1);
    assert.equal(s.detail.missing, 1);
    assert.equal(s.detail.valid, 1);
});

test('queued GPU copies compare completed serials to the published content and ignore zero gates', () => {
    const { overall: s, phase } = report(`
        APP 1 fast 1000 0 900 1000 2000 11000000 1 1400 0
        APP 2 reuse 1000 10000 11000 11000 12000 22000000 1 0 1
        APP 3 slow 1000 20000 21000 21000 24000 33000000 3 23000 1
        PRESENT 0 1600 1 1 1 1 1 1 0 1
        PRESENT 1 11500 1 1 1 1 1 1 1 1
        PRESENT 2 21500 1 1 1 1 3 3 1 1
        PRESENT 3 23500 3 3 3 3 3 3 1 1
    `);
    assert.equal(s.pendingAtSubmit, 2);
    assert.equal(s.pendingAtPresent, 2);
    assert.equal(s.latestCompleted.wrong, 1);
    assert.equal(s.latestCompleted.older, 1);
    assert.equal(s.detail.wrong, 0);
    assert.equal(phase.fast.pendingAtSubmit, 1);
    assert.equal(phase.fast.pendingAtPresent, 0);
    assert.equal(phase.reuse.pendingAtSubmit, 0);
    assert.equal(phase.reuse.pendingAtPresent, 1);
    assert.deepEqual(phase.reuse.gateMs, [null, null]);
    assert.deepEqual(s.gateMs, [1.4, 3]);
});

test('rejects absent image IDs and incomplete GPU timing records', () => {
    for (const suffix of ['', ' 1 1400', ' invalid']) {
        assert.throws(() => report(`
            APP 1 fast 1000 0 900 1000 2000 11000000${suffix}
            PRESENT 0 1100 1 1 1 1 1 1 0
        `), /Invalid or duplicate timing record/);
    }
});
