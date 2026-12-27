// Runs what an install without scripts left out, in the order `npm ci` uses:
// each package's install scripts, then the app's own. One package at a time,
// because `npm rebuild` alone stops at the first script that fails and leaves
// the other packages without theirs. After pnpm or Yarn there is no npm
// lockfile in node_modules, so only the app's own scripts run.
const { spawnSync } = require("node:child_process");
const { readFileSync } = require("node:fs");

const read = (file) => {
  try {
    return JSON.parse(readFileSync(file, "utf8"));
  } catch {
    return {};
  }
};
let failed = 0;
const npm = (...args) => {
  if (spawnSync("npm", args, { stdio: "inherit" }).status !== 0) failed = 1;
};

const { packages = {} } = read("node_modules/.package-lock.json");
const names = new Set();
for (const [at, entry] of Object.entries(packages)) {
  const name = at.split("node_modules/").pop();
  const target = entry.link ? packages[entry.resolved] : entry;
  if (at.includes("node_modules/") && target?.hasInstallScript) names.add(name);
}
for (const name of names) npm("rebuild", "--", name);

// `npm run` adds a script's own pre and post.
const { scripts = {} } = read("package.json");
for (const main of ["install", "prepublish", "prepare"])
  for (const name of scripts[main] ? [main] : [`pre${main}`, `post${main}`])
    if (scripts[name]) npm("run", name);

process.exit(failed);
