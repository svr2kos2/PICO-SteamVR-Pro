// node analyze.mjs [--json] <probe.out> ...  (use - for stdin)
// Join by the actual stereo base pixels, never by the candidate under test.
import { readFileSync } from 'node:fs';

function parse(text) {
    const apps = new Map(), presents = new Map();
    for (const raw of text.split(/\r?\n/)) {
        const [type, ...s] = raw.trim().split(/\s+/);
        if (type !== 'APP' && type !== 'PRESENT') continue;
        const numbers = s.slice(0, type === 'APP' ? 8 : 9).map(Number);
        const bad = () => { throw new Error(`Invalid or duplicate timing record: ${raw}`); };
        if (type === 'APP') {
            const [id, , targetUs, begin, ready, before, after] = numbers;
            const content = /^\d+$/.test(s[8]) ? Number(s[8]) : id; // Legacy probes drew every submission.
            if (s.length < 8 || apps.has(id) || !Number.isSafeInteger(id) || id < 1 ||
                !Number.isSafeInteger(content) || content < 1 ||
                ![targetUs, begin, ready, before, after].every(Number.isFinite) ||
                !(begin <= ready && ready <= before && before <= after)) bad();
            const app = { id, content, phase: s[1], targetUs, before, after, duration: before - begin };
            if (s.length >= 11) {
                const gateUs = Number(s[9]);
                app.completedAtSubmit = Number(s[10]);
                if (![gateUs, app.completedAtSubmit].every(n => Number.isSafeInteger(n) && n >= 0)) bad();
                if (gateUs) app.gate = gateUs - begin;
            }
            apps.set(id, app);
        } else {
            const [seq, time, left, right, dl, dr, ready, before, after] = numbers;
            if (s.length < 9 || presents.has(seq) ||
                !numbers.every(n => Number.isSafeInteger(n) && n >= 0)) bad();
            const sample = { seq, time, left, right, dl, dr, ready, before, after };
            if (s.length >= 10) {
                sample.completedAtPresent = Number(s[9]);
                if (!Number.isSafeInteger(sample.completedAtPresent) || sample.completedAtPresent < 0) bad();
            }
            presents.set(seq, sample);
        }
    }
    if (!apps.size || !presents.size) throw new Error('Missing APP or PRESENT data');
    const queued = apps.values().next().value.completedAtSubmit != null;
    if ([...apps.values()].some(f => (f.completedAtSubmit != null) !== queued) ||
        [...presents.values()].some(p => (p.completedAtPresent != null) !== queued))
        throw new Error('Incomplete GPU queue timing fields');
    return { apps, presents: [...presents.values()].sort((a, b) => a.seq - b.seq) };
}

function percentiles(us) {
    us.sort((a, b) => a - b);
    return [0.50, 0.95].map(p => us.length ? us[Math.ceil(p * us.length) - 1] / 1000 : null);
}

function summarize(frames) {
    const samples = frames.flatMap(f => f.samples);
    function score(key, rows = samples) {
        const deltas = rows.filter(p => p[key]).map(p => p[key] - p.left);
        const newer = deltas.filter(d => d > 0).length;
        const older = deltas.filter(d => d < 0).length;
        const valid = deltas.length, wrong = newer + older;
        return {
            valid, wrong, missing: rows.length - valid,
            percent: valid ? 100 * wrong / valid : null, newer, older,
            maxSkew: deltas.reduce((n, d) => Math.max(n, Math.abs(d)), 0)
        };
    }
    return {
        ...(frames[0].completedAtSubmit == null ? {} : {
            pendingAtSubmit: frames.filter(f => f.completedAtSubmit < f.content).length,
            pendingAtPresent: samples.filter(p => p.completedAtPresent < p.before).length,
            latestCompleted: score('completedAtPresent'),
            gateMs: percentiles(frames.flatMap(f => f.gate == null ? [] : [f.gate]))
        }),
        submitted: frames.length, unseen: frames.filter(f => !f.samples.length).length,
        skipped: frames.filter(f => f.skipped).length, presents: samples.length,
        repeats: samples.filter(p => p.repeat).length,
        reusedSubmissions: frames.filter(f => f.content !== f.id).length,
        reusedPresents: samples.filter(p => p.submission !== p.left).length,
        sameSubmissionRepeats: samples.filter(p => p.sameSubmission).length,
        inEnd: samples.filter(p => p.inEnd).length,
        beforeEntry: samples.filter(p => p.lag < 0).length,
        lagMs: percentiles(samples.map(p => p.lag)),
        sequence: score('submission'), preSequence: score('preSubmission'),
        durationMs: percentiles(frames.map(f => f.duration)),
        intervalMs: percentiles(frames.flatMap(f => f.interval == null ? [] : [f.interval])),
        detail: score('detail'), fresh: score('detail', samples.filter(p => !p.repeat)),
        repeat: score('detail', samples.filter(p => p.repeat)),
        ready: score('ready'), before: score('before'), after: score('after')
    };
}

function analyze(path) {
    const { apps, presents } = parse(readFileSync(path === '-' ? 0 : path, 'utf8'));
    const frames = [...apps.values()].sort((a, b) => a.id - b.id);
    const start = frames[0].before, end = frames.at(-1).after + 12000;
    const byContent = new Map();
    for (const f of frames) {
        const prev = apps.get(f.id - 1);
        if (prev && prev.before > f.before) throw new Error('APP timestamps regressed');
        if (prev) f.interval = f.before - prev.before;
        f.samples = [];
        if (!byContent.has(f.content)) byContent.set(f.content, []);
        byContent.get(f.content).push(f);
    }
    // Releasing the same images again does not change the stereo marker. Match
    // the call in progress, or the last matching submission that has started.
    // Keep anomalous early observations visible via negative lag.
    function submission(content, time) {
        const calls = byContent.get(content);
        return calls?.findLast(f => f.before <= time) ?? calls?.[0];
    }
    const checks = { outside: 0, baseUnavailable: 0, baseSplit: 0, detailSplit: 0,
        detailVsBefore: 0, baseRegression: 0, seqGaps: 0, metadataOrder: 0 };
    let previous;
    for (const p of presents) {
        if (p.time < start || p.time > end) { ++checks.outside; continue; }
        if (p.left !== p.right) ++checks.baseSplit;
        if (p.dl !== p.dr) ++checks.detailSplit;
        if (p.dl !== p.before || p.dr !== p.before) ++checks.detailVsBefore;
        if (p.after > p.before || p.before > p.ready) ++checks.metadataOrder;
        if (previous) checks.seqGaps += p.seq - previous.seq - 1;
        const f = submission(p.left, p.time);
        p.repeat = previous?.left === p.left && previous?.right === p.right;
        p.sameSubmission = p.repeat && previous.submission === f?.id;
        if (f && previous?.left > p.left && byContent.has(previous.left)) ++checks.baseRegression;
        previous = p;
        if (!f || p.left !== p.right) { ++checks.baseUnavailable; continue; }
        p.submission = f.id;
        p.preSubmission = submission(p.before, p.time)?.id;
        p.lag = p.time - f.before;
        p.inEnd = p.lag >= 0 && p.time <= f.after;
        // Zero and unequal stereo pairs are unavailable, never matches.
        p.detail = p.dl === p.dr && byContent.has(p.dl) ? p.dl : 0;
        f.samples.push(p);
    }
    const seen = frames.filter(f => f.samples.length);
    if (!seen.length) throw new Error('No readable stereo base samples in measurement window');
    // Do not report a clipped start or end of the trace as a skipped image.
    const seenContent = new Set(seen.map(f => f.content));
    for (const [content, [f]] of byContent)
        f.skipped = !seenContent.has(content) && f.id > seen[0].id && f.id < seen.at(-1).id;
    const measured = frames.filter(f => !/^(warm(up)?|tail|drain)$/i.test(f.phase));
    if (!measured.some(f => f.samples.length)) throw new Error('No measured stereo samples');
    const phase = Object.fromEntries([...new Set(measured.map(f => f.phase))].map(name =>
        [name, summarize(measured.filter(f => f.phase === name))]));
    const buckets = {};
    let lower = 0;
    for (const upper of [5000, 10000, 1e6 / 90, 15000, 2e6 / 90, 33000, Infinity]) {
        const group = measured.filter(f => f.duration >= lower && f.duration < upper);
        const lo = +(lower / 1000).toFixed(2), hi = +(upper / 1000).toFixed(2);
        if (group.length) buckets[Number.isFinite(hi) ? `[${lo},${hi})ms` : `>=${lo}ms`] = summarize(group);
        lower = upper;
    }
    return { path, checks, overall: summarize(measured), phase, buckets };
}

function print({ path, checks, overall, phase, buckets }) {
    const rate = s => `${s.wrong}/${s.valid}`;
    const ms = a => a.map(v => v?.toFixed(2) ?? '-').join('/');
    console.log('\n' + path);
    const queued = overall.pendingAtSubmit != null;
    if (queued) console.log('GPU queue: ready=copy queued, pending=copy incomplete, gate-ms=CPU release minus begin');
    console.log('checks', Object.entries(checks).map(([k,v]) => k + '=' + v).join(' '));
    const lines = [['group','apps','skip','unseen','presents','rep','work-ms','interval-ms',
        'wrong/valid','%','missing','newer','older','maxΔ','fresh','repeat','ready','pre','post',
        'inEnd','early','lag-ms','reuseApp','reuseP','sameAppRep','seq','preSeq']];
    if (queued) lines[0].push('pendingAtSubmit', 'pendingAtPresent', 'latestDone', 'gate-ms');
    for (const [name, s] of [['ALL', overall], ...Object.entries(phase), ...Object.entries(buckets)]) {
        const d = s.detail;
        lines.push([name,s.submitted,s.skipped,s.unseen,s.presents,s.repeats,ms(s.durationMs),
            ms(s.intervalMs),rate(d),d.percent?.toFixed(2) ?? '-',d.missing,d.newer,d.older,d.maxSkew,
            rate(s.fresh),rate(s.repeat),rate(s.ready),rate(s.before),rate(s.after),
            s.inEnd,s.beforeEntry,ms(s.lagMs),s.reusedSubmissions,s.reusedPresents,
            s.sameSubmissionRepeats,rate(s.sequence),rate(s.preSequence),
            ...(queued ? [s.pendingAtSubmit,s.pendingAtPresent,rate(s.latestCompleted),ms(s.gateMs)] : [])].map(String));
    }
    const widths = lines[0].map((_,i) => Math.max(...lines.map(row => row[i].length)));
    for (const row of lines) console.log(row.map((s,i) => s.padStart(widths[i])).join(' '));
}

const args = process.argv.slice(2);
const json = args[0] === '--json';
if (json) args.shift();
if (!args.length) throw new Error('Usage: node analyze.mjs [--json] <probe.out> ...');
const reports = args.map(analyze);
if (json) console.log(JSON.stringify(reports, null, 2));
else {
    console.log('ms=p50/p95, buckets by xrBeginFrame return to xrEndFrame entry, ratios=wrong/valid, Δ=detail ID minus base ID');
    console.log('inEnd=Present during matching xrEndFrame, lag=Present minus entry, seq/preSeq=assuming fresh pixels per matching/latest pre-submit ID');
    reports.forEach(print);
}
