// Checks that the migrations released with 1.x are still byte-identical.
//
// A released database stores the sha384 of each migration as checked out on the user's platform (CRLF on
// Windows, LF on macOS). The 2.0 app opens those same databases, so the five files 1.x shipped must keep
// their exact content and their exact git attributes: no `eol` / `-text` / `binary` rule may ever touch
// `*.sql`. Editing one of them in place would make every existing install fail the migration check, so a
// change has to be a new migration that comes after 0005.
//
// Usage: node scripts/ci/check-migrations.mjs
import { execFileSync } from "node:child_process";
import { resolve } from "node:path";

const ROOT = resolve(import.meta.dirname, "..", "..");
const CORE_DIR = "crates/kwikpaste-core/migrations";

const RELEASED = {
  "0001_init.sql": "05485928e0109503626ea9c827ab1dbd674baac2",
  "0002_fts_update_trigger.sql": "29ddfde97f4a0bb05fd7e20c029affbb8f92a92d",
  "0003_list_sort_indexes.sql": "45689d8598c4c91a9dcf8d3ceb7f3049f0fb0ddd",
  "0004_last_used_at.sql": "b231290d182e695cf51f69f396ebebcabcacd56a",
  "0005_origin_device.sql": "6b4657744e23df21a2c333216b5fd52e1f54cf41",
};

const say = (line) => {
  process.stdout.write(`${line}\n`);
};

const git = (args) => {
  return execFileSync("git", args, { cwd: ROOT, encoding: "utf8" });
};

/**
 * Returns the git blob id of every tracked .sql file in the core migrations directory.
 */
const coreBlobs = () => {
  const blobs = new Map();

  for (const line of git(["ls-files", "--stage", "--", CORE_DIR]).split("\n")) {
    const match = line.match(/^\d+ ([0-9a-f]+) \d+\t(.+)$/);
    if (match?.[2].endsWith(".sql")) {
      blobs.set(match[2].slice(CORE_DIR.length + 1), match[1]);
    }
  }

  return blobs;
};

/**
 * Returns `{ text, eol }` as git resolves them for one file, e.g. `{ text: "auto", eol: "unspecified" }`.
 */
const attributes = (path) => {
  const attrs = {};

  for (const line of git(["check-attr", "text", "eol", "--", path]).split("\n")) {
    const match = line.match(/: (text|eol): (.+)$/);
    if (match) {
      attrs[match[1]] = match[2];
    }
  }

  return attrs;
};

const problems = [];
const blobs = coreBlobs();

for (const [name, blob] of Object.entries(RELEASED)) {
  const actual = blobs.get(name);
  if (actual === undefined) {
    problems.push(`${name} is gone; released migrations cannot be removed`);
    continue;
  }
  if (actual !== blob) {
    problems.push(
      `${name} was edited after release; add a new migration instead`,
    );
  }
}

for (const name of Object.keys(RELEASED)) {
  const attrs = attributes(`${CORE_DIR}/${name}`);
  if (attrs.text !== "auto" || attrs.eol !== "unspecified") {
    problems.push(
      `${name} has git attributes text=${attrs.text} eol=${attrs.eol}; *.sql must stay text=auto eol=unspecified`,
    );
  }
}

if (blobs.size < Object.keys(RELEASED).length) {
  problems.push(
    `expected at least ${Object.keys(RELEASED).length} migrations, found ${blobs.size}`,
  );
}

if (problems.length > 0) {
  for (const problem of problems) {
    say(`::error::${problem}`);
  }
  process.exit(1);
}
say(
  `ok  the ${Object.keys(RELEASED).length} released migrations are unchanged and untouched by git attributes`,
);
