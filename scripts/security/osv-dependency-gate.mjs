#!/usr/bin/env node
// Dependency advisory gate for the ato (CKD) repository.
//
// Input is the JSON report produced by OSV-Scanner (scan source -r . --format=json).
// Severity comes from database_specific.severity; when an entry has no severity
// (for example Go vulnerability GO-2025-3884, the same advisory as GHSA-82ff-hg59-8x73)
// it is resolved through its aliases in the same report. Duplicate entries of one
// advisory (shared aliases) are counted once per package/version.
//
// Exits 0 when no HIGH, CRITICAL or unresolved-severity advisory remains.
import { readFile, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';

export const FAILING = new Set(['CRITICAL', 'HIGH', 'UNKNOWN']);

const severityRank = ['UNKNOWN', 'LOW', 'MODERATE', 'MEDIUM', 'HIGH', 'CRITICAL'];

export function severityOf(vulnerability) {
  const raw = vulnerability?.database_specific?.severity;
  if (typeof raw === 'string' && raw.trim()) return raw.trim().toUpperCase();
  const groups = vulnerability?.groups ?? [];
  const max = Math.max(0, ...groups.map((g) => Number(g.max_severity) || 0));
  if (max >= 9) return 'CRITICAL';
  if (max >= 7) return 'HIGH';
  if (max >= 4) return 'MODERATE';
  if (max > 0) return 'LOW';
  return null;
}

export function analyzeReport(report) {
  if (!report || typeof report !== 'object' || !Array.isArray(report.results)) {
    throw new Error('OSV report has no results array; refusing to treat malformed output as clean');
  }
  // First pass: map every id and alias to the best severity observed anywhere in the report.
  const aliasSeverity = new Map();
  const all = [];
  for (const result of report.results) {
    for (const pkg of result?.packages ?? []) {
      for (const vuln of pkg?.vulnerabilities ?? []) {
        const severity = severityOf(vuln);
        const ids = [vuln?.id, ...(vuln?.aliases ?? [])].filter(Boolean);
        all.push({ result, pkg, vuln, ids, severity });
        if (severity) {
          for (const id of ids) {
            const current = aliasSeverity.get(id);
            if (!current || severityRank.indexOf(severity) > severityRank.indexOf(current)) aliasSeverity.set(id, severity);
          }
        }
      }
    }
  }
  const findings = [];
  const seen = new Set();
  for (const { result, pkg, vuln, ids, severity } of all) {
    const resolved = severity ?? ids.map((id) => aliasSeverity.get(id)).filter(Boolean).sort((a, b) => severityRank.indexOf(b) - severityRank.indexOf(a))[0] ?? 'UNKNOWN';
    const canonical = [...ids].sort().join('|');
    const pkgName = pkg?.package?.name ?? 'unknown';
    const version = pkg?.package?.version ?? 'unknown';
    const key = `${result?.source?.path ?? ''}|${pkgName}@${version}|${canonical}`;
    if (seen.has(key)) continue;
    seen.add(key);
    findings.push({ lockfile: result?.source?.path ?? '', package: pkgName, version, advisory: canonical, severity: resolved });
  }
  const bySeverity = {};
  for (const f of findings) bySeverity[f.severity] = (bySeverity[f.severity] ?? 0) + 1;
  const failing = findings.filter((f) => FAILING.has(f.severity));
  return { findings, bySeverity, failing };
}

async function main() {
  const argv = process.argv.slice(2);
  const input = argv.find((a) => !a.startsWith('--'));
  if (!input) throw new Error('usage: node scripts/security/osv-dependency-gate.mjs <osv-report.json> [--summary <path>]');
  const report = JSON.parse(await readFile(resolve(input), 'utf8'));
  const { findings, bySeverity, failing } = analyzeReport(report);
  const sIdx = argv.indexOf('--summary');
  const summary = { schema: 'ato.osv-dependency-gate/1', input: resolve(input), generatedAt: new Date().toISOString(), total: findings.length, bySeverity, failing: failing.length, findings };
  console.log(`[security] OSV report: ${findings.length} advisories (${JSON.stringify(bySeverity)}), ${failing.length} blocking`);
  for (const f of failing) console.log(`[security] FAIL ${f.severity} ${f.package}@${f.version} ${f.advisory} (${f.lockfile})`);
  for (const f of findings.filter((x) => !FAILING.has(x.severity))) console.log(`[security] tracked ${f.severity} ${f.package}@${f.version} ${f.advisory}`);
  if (sIdx >= 0 && argv[sIdx + 1]) await writeFile(resolve(argv[sIdx + 1]), JSON.stringify(summary, null, 2) + '\n');
  if (failing.length > 0) {
    console.error(`[security] ${failing.length} HIGH/CRITICAL/UNKNOWN advisory(ies) block this workflow. Update the dependency or record an approved exception in the security ledger.`);
    process.exit(1);
  }
  console.log('[security] PASS: no HIGH/CRITICAL/UNKNOWN advisories unresolved in the ato dependency manifests.');
}

if (process.argv[1] && resolve(process.argv[1]).endsWith('osv-dependency-gate.mjs')) {
  main().catch((e) => { console.error(`[security] ${e.message}`); process.exit(2); });
}