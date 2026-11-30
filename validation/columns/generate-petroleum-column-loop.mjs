// Independent binary PR MESH reference for two connected petroleum columns.
// Inputs are the independently characterised cuts of petroleum-v1.json.
// A total condenser and B partial-vapor condenser at one pressure. Liquid
// bottoms from A feed B, while B can return its vapor distillate to A.
// Run: node validation/columns/generate-petroleum-column-loop.mjs
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';

const sourceBytes = readFileSync(new URL('petroleum-v1.json', import.meta.url));
const source = JSON.parse(sourceBytes);
const components = [1, 3].map(i => source.cases[0].components[i]);
const fresh = { flow: 100, temperature: 350, composition: [0.55, 0.45] };
const pressure = 150000;
const sections = [
    { id: 'A', trays: 2, condenser: 'total', refluxRatio: 1.6, distillateFraction: 0.33, feedStage: 3 },
    { id: 'B', trays: 1, condenser: 'partial_vapor', refluxRatio: 1.2, distillateFraction: 0.22, feedStage: 2 },
];
const returnStage = 2;
const R = 8.31446261815324;
const sqrt2 = Math.sqrt(2);
const sum = values => values.reduce((a, b) => a + b, 0);
const norm = values => Math.max(...values.map(Math.abs));

// Bracket every physical PR compressibility root at the polynomial extrema.
function roots(A, B) {
    const c2 = B - 1;
    const c1 = A - 3 * B ** 2 - 2 * B;
    const c0 = -A * B + B ** 2 + B ** 3;
    const cubic = z => ((z + c2) * z + c1) * z + c0;
    const extrema = c2 ** 2 - 3 * c1;
    const bounds = [B];
    if (extrema > 0) {
        for (const z of [(-c2 - Math.sqrt(extrema)) / 3, (-c2 + Math.sqrt(extrema)) / 3]) {
            if (z > B) bounds.push(z);
        }
    }
    bounds.push(Math.max(2, 2 * B));
    const zeros = [];
    for (let i = 1; i < bounds.length; i++) {
        let lo = bounds[i - 1];
        let hi = bounds[i];
        const sign = cubic(lo);
        if (sign * cubic(hi) > 0) continue;
        for (let k = 0; k < 58; k++) {
            const mid = (lo + hi) / 2;
            if (cubic(mid) * sign > 0) lo = mid;
            else hi = mid;
        }
        const z = (lo + hi) / 2;
        if ((3 * z + 2 * c2) * z + c1 > 0) zeros.push(z);
    }
    assert.ok(zeros.length);
    return zeros;
}

function properties(temperature, x) {
    assert.ok(250 <= temperature && temperature <= 600);
    const pure = components.map(c => {
        const omega = c.acentric_factor;
        const m = 0.37464 + 1.54226 * omega - 0.26992 * omega ** 2;
        const tr = temperature / c.critical_temperature_K;
        const alphaRoot = 1 + m * (1 - Math.sqrt(tr));
        const reducedPressure = pressure / c.critical_pressure_Pa;
        return {
            A: 0.4572355289213822 * alphaRoot ** 2 * reducedPressure / tr ** 2,
            B: 0.07779607390388846 * reducedPressure / tr,
            logSlope: -m * Math.sqrt(tr) / alphaRoot,
            idealH: R * sum(c.ideal_gas_cp_over_R.map((cp, j) =>
                cp * (temperature ** (j + 1) - 298.15 ** (j + 1)) / (j + 1))),
        };
    });
    // Symmetric quadratic attraction and linear covolume mixing, kij = 0.
    const mixed = pure.map(c => sum(pure.map((other, j) => x[j] * Math.sqrt(c.A * other.A))));
    const A = sum(mixed.map((m, i) => x[i] * m));
    const B = sum(pure.map((c, i) => x[i] * c.B));
    const temperatureSlope = sum(mixed.map((m, i) => x[i] * m * pure[i].logSlope));
    const idealH = sum(pure.map((c, i) => x[i] * c.idealH));
    return roots(A, B).map(z => {
        const logRatio = Math.log((z + (1 + sqrt2) * B) / (z + (1 - sqrt2) * B));
        const phi = pure.map((c, i) => c.B / B * (z - 1) - Math.log(z - B)
            - A / (2 * sqrt2 * B) * (2 * mixed[i] / A - c.B / B) * logRatio);
        const gibbs = sum(phi.map((f, i) => x[i] * f));
        const h = idealH + R * temperature * (z - 1 + (temperatureSlope - A) / (2 * sqrt2 * B) * logRatio);
        return { z, phi, h, gibbs };
    });
}

const fLog = (x, phase) => x.map((v, i) => Math.log(v) + phase.phi[i]);
const pair = first => [first, 1 - first];
const logistic = z => pair(1 / (1 + Math.exp(-z)));
const logit = x => Math.log(x / (1 - x));

function checkPhase(t, x, phase) {
    const ref = fLog(x, phase);
    let minimum = Infinity;
    for (let i = 0; i <= 1000; i++) {
        const trial = pair(i / 1000);
        for (const p of properties(t, trial)) {
            const logF = fLog(trial, p);
            minimum = Math.min(minimum, sum(trial.map((z, j) => z > 0 ? z * (logF[j] - ref[j]) : 0)));
        }
    }
    assert.ok(minimum > -1e-9, `TPD ${minimum} at ${t} K, ${x}`);
}

const feed = { ...fresh, h: properties(fresh.temperature, fresh.composition)[0].h };

function stream(flow, temperature, composition, phase) {
    return { flow, temperature, composition, h: phase.h };
}

function rates(returnFraction) {
    const [a, b] = sections;
    const grossA = fresh.flow / (1 - returnFraction * b.distillateFraction * (1 - a.distillateFraction));
    const grossB = (1 - a.distillateFraction) * grossA;
    return [a.distillateFraction * grossA, b.distillateFraction * grossB];
}

function balances(unknowns, returnFraction) {
    let offset = 0;
    const distillates = rates(returnFraction);
    const columns = sections.map((section, k) => Array.from({ length: section.trays + 2 }, (_, j) => {
        const t = 400 * unknowns[offset++];
        const x = logistic(unknowns[offset++]);
        const y = logistic(unknowns[offset++]);
        const L = fresh.flow * Math.exp(unknowns[offset++]);
        const V = j === 0 ? (k === 0 ? 0 : distillates[k]) : fresh.flow * Math.exp(unknowns[offset++]);
        const liquid = properties(t, x)[0];
        const vapor = properties(t, y).at(-1);
        return { t, x, y, liquid, vapor, L: stream(L, t, x, liquid), V: stream(V, t, y, vapor) };
    }));
    assert.equal(offset, unknowns.length);
    const effects = [];
    const res = [];
    for (const [k, stages] of columns.entries()) {
        const section = sections[k];
        const duties = [];
        for (const [j, stage] of stages.entries()) {
            const inlets = [];
            const outlets = [stage.L, stage.V];
            if (j > 0) inlets.push(stages[j - 1].L);
            if (j < stages.length - 1) inlets.push(stages[j + 1].V);
            if (j + 1 === section.feedStage) inlets.push(k === 0 ? feed : columns[0].at(-1).L);
            if (k === 0 && j + 1 === returnStage) {
                const vapor = columns[1][0].V;
                inlets.push({ ...vapor, flow: returnFraction * vapor.flow });
            }
            if (k === 0 && j === 0) outlets.push({ ...stage.L, flow: distillates[0] });
            const component = (streams, i) => sum(streams.map(s => s.flow * s.composition[i]));
            const energy = streams => sum(streams.map(s => s.flow * s.h));
            const energyToStage = energy(outlets) - energy(inlets);
            const lnX = fLog(stage.x, stage.liquid);
            const lnY = fLog(stage.y, stage.vapor);
            for (const [i, v] of lnX.entries()) {
                res.push((component(inlets, i) - component(outlets, i)) / fresh.flow, v - lnY[i]);
            }
            if (j > 0 && j + 1 < stages.length) res.push(energyToStage / fresh.flow / 1e4);
            else duties.push(energyToStage);
        }
        res.push((stages[0].L.flow - section.refluxRatio * distillates[k]) / fresh.flow);
        effects.push(duties);
    }
    assert.equal(res.length, unknowns.length);
    return { columns, effects, res };
}

function initial() {
    const distillates = rates(0);
    const guessX = [[0.86, 0.71, 0.49, 0.39], [0.53, 0.36, 0.26]];
    return sections.flatMap((s, k) => guessX[k].flatMap((x, j) => {
        const D = distillates[k];
        const reflux = s.refluxRatio * D;
        const F = k === 0 ? fresh.flow : fresh.flow - distillates[0];
        let lo = 360;
        let hi = 490;
        const yWilson = t => pair(x).map((z, i) => {
            const c = components[i];
            return z * c.critical_pressure_Pa / pressure
                * Math.exp(5.373 * (1 + c.acentric_factor) * (1 - c.critical_temperature_K / t));
        });
        for (let i = 0; i < 45; i++) {
            const t = (lo + hi) / 2;
            if (sum(yWilson(t)) < 1) lo = t;
            else hi = t;
        }
        const t = (lo + hi) / 2;
        const y = yWilson(t);
        const L = j === s.trays + 1 ? F - D : reflux + (j + 1 >= s.feedStage ? F : 0);
        const v = [t / 400, logit(x), logit(y[0] / sum(y)), Math.log(L / fresh.flow)];
        if (j > 0) v.push(Math.log((reflux + D) / fresh.flow));
        return v;
    }));
}

function linear(matrix, rhs) {
    const rows = matrix.map((row, i) => [...row, rhs[i]]);
    const n = rows.length;
    for (let j = 0; j < n; j++) {
        let pivot = j;
        for (let i = j + 1; i < n; i++) {
            if (Math.abs(rows[i][j]) > Math.abs(rows[pivot][j])) pivot = i;
        }
        [rows[pivot], rows[j]] = [rows[j], rows[pivot]];
        assert.ok(Math.abs(rows[j][j]) > 1e-13, 'singular MESH Jacobian');
        for (let i = j + 1; i < n; i++) {
            const scale = rows[i][j] / rows[j][j];
            for (let k = j; k <= n; k++) rows[i][k] -= scale * rows[j][k];
        }
    }
    const x = Array(n).fill(0);
    for (let i = n - 1; i >= 0; i--) {
        x[i] = (rows[i][n] - sum(x.slice(i + 1).map((v, j) => v * rows[i][i + 1 + j]))) / rows[i][i];
    }
    return x;
}

function newton(u, returnFraction) {
    for (let i = 0; i < 60; i++) {
        const f = balances(u, returnFraction).res;
        if (norm(f) < 5e-12) return u;
        const h = 1e-6;
        const columns = u.map((_, j) => balances(u.map((v, k) => v + (j === k ? h : 0)), returnFraction)
            .res.map((v, k) => (v - f[k]) / h));
        const step = linear(f.map((_, j) => columns.map(column => column[j])), f.map(v => -v));
        let candidate;
        for (let scale = 1; scale >= 2 ** -16; scale /= 2) {
            const trial = u.map((v, j) => v + scale * step[j]);
            try {
                if (norm(balances(trial, returnFraction).res) < norm(f)) {
                    candidate = trial;
                    break;
                }
            } catch (error) {
                if (!(error instanceof assert.AssertionError)) throw error;
            }
        }
        assert.ok(candidate, 'MESH line search failed');
        u = candidate;
    }
    throw new Error('MESH iteration limit');
}

function record(u, returnFraction) {
    const { columns, effects, res } = balances(u, returnFraction);
    for (const stages of columns) {
        for (const st of stages) {
            assert.ok(st.liquid.z + 1e-3 < st.vapor.z);
            checkPhase(st.t, st.x, st.liquid);
            checkPhase(st.t, st.y, st.vapor);
        }
    }
    for (const [cooling, heating] of effects) assert.ok(cooling < 0 && heating > 0);
    const products = [
        { ...columns[0][0].L, flow: rates(returnFraction)[0] },
        columns[1].at(-1).L,
    ];
    const transfer = columns[0].at(-1).L;
    const vapor = columns[1][0].V;
    const external = returnFraction === 0 ? [...products, vapor] : products;
    for (const [i, x] of feed.composition.entries()) {
        assert.ok(Math.abs(sum(external.map(s => s.flow * s.composition[i])) - feed.flow * x) < 1e-8);
    }
    assert.ok(Math.abs(sum(external.map(s => s.flow * s.h)) - feed.flow * feed.h - sum(effects.flat())) < 1e-5);
    return {
        products, transfer, vapor, max_residual: norm(res),
        columns: columns.map((stages, k) => ({
            temperatures: stages.map(s => s.t), reflux: stages[0].L.flow,
            condenser_duty_w: effects[k][0], reboiler_duty_w: effects[k][1],
        })),
    };
}

checkPhase(feed.temperature, feed.composition, properties(feed.temperature, feed.composition)[0]);
let solution = newton(initial(), 0);
const onceThrough = record(solution, 0);
for (const fraction of [0.25, 0.5, 0.75, 1]) solution = newton(solution, fraction);
const coupled = record(solution, 1);
assert.ok(Math.abs(coupled.products[0].flow - onceThrough.products[0].flow) > 1);
assert.ok(Math.abs(coupled.products[0].composition[0] - onceThrough.products[0].composition[0]) > 1e-3);
console.log(JSON.stringify({
    schema: 'a17-petroleum-column-loop-v1',
    generator_sha256: createHash('sha256').update(readFileSync(new URL(import.meta.url))).digest('hex'),
    source_sha256: createHash('sha256').update(sourceBytes).digest('hex'),
    components: components.map(c => ({ id: c.id, tb: c.normal_boiling_point_K, sg: c.specific_gravity })),
    feed, pressure, sections, returnStage, once_through: onceThrough, coupled,
}, null, 2));
