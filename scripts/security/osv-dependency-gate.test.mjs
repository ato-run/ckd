import { test } from 'node:test';
import assert from 'node:assert/strict';
import { analyzeReport, severityOf } from './osv-dependency-gate.mjs';

const report = (packages) => ({ results: [{ source: { path: 'services/example/go.mod' }, packages }] });
const v = (id, severity, extra = {}) => ({ id, aliases: extra.aliases ?? [], database_specific: severity ? { severity } : {}, ...extra });
const pkg = (name, version, ...vulns) => ({ package: { name, version }, vulnerabilities: vulns });

test('clean report passes', () => {
  const out = analyzeReport({ results: [] });
  assert.equal(out.findings.length, 0); assert.equal(out.failing.length, 0);
});

test('LOW/MODERATE do not fail the gate', () => {
  const out = analyzeReport(report([pkg('hono', '4.13.17', v('GHSA-low', 'LOW'))]));
  assert.equal(out.findings.length, 1); assert.equal(out.failing.length, 0); assert.equal(out.bySeverity.LOW, 1);
});

test('HIGH and CRITICAL fail the gate', () => {
  const out = analyzeReport(report([pkg('bad', '1.0.0', v('GHSA-high', 'HIGH'), v('GHSA-crit', 'CRITICAL'))]));
  assert.equal(out.failing.length, 2);
  assert.deepEqual(out.failing.map((f) => f.severity).sort(), ['CRITICAL', 'HIGH']);
});

test('UNKNOWN severity fails closed when no alias resolves it', () => {
  const out = analyzeReport(report([pkg('crate', '0.1.0', v('RUSTSEC-unknown', null))]));
  assert.equal(out.failing.length, 1); assert.equal(out.failing[0].severity, 'UNKNOWN');
});

test('a Go vuln without severity inherits the severity of its GHSA alias in the same report', () => {
  const out = analyzeReport(report([pkg('github.com/gorilla/csrf', '1.7.3', v('GO-2025-3884', null, { aliases: ['GHSA-82ff-hg59-8x73'] }), v('GHSA-82ff-hg59-8x73', 'MODERATE', { aliases: ['GO-2025-3884'] }))]));
  assert.equal(out.findings.length, 1, 'alias duplicates are one finding');
  assert.equal(out.findings[0].severity, 'MODERATE');
  assert.equal(out.failing.length, 0);
});

test('groups max_severity is used when database_specific is absent', () => {
  assert.equal(severityOf({ groups: [{ max_severity: '9.8' }] }), 'CRITICAL');
  assert.equal(severityOf({ groups: [{ max_severity: '7.5' }] }), 'HIGH');
  assert.equal(severityOf({ groups: [{ max_severity: '5' }] }), 'MODERATE');
  assert.equal(severityOf({}), null);
});

test('malformed report throws rather than passing silently', () => {
  assert.throws(() => analyzeReport(null), /results array/);
  assert.throws(() => analyzeReport({}), /results array/);
});

test('same advisory in two lockfiles is reported twice (not deduplicated across lockfiles)', () => {
  const out = analyzeReport({ results: [{ source: { path: 'a/package-lock.json' }, packages: [pkg('ser', '1.0.0', v('GHSA-x', 'HIGH'))] }, { source: { path: 'b/package-lock.json' }, packages: [pkg('ser', '1.0.0', v('GHSA-x', 'HIGH'))] }] });
  assert.equal(out.failing.length, 2);
});