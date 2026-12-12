// Checks the native app's bundle configuration without building anything: the install identity, the
// updater key, the macOS plist additions and the exact Tauri CLI pin (2.12 changed how the NSIS installer
// closes a running app).
//
// The identity is pinned here on purpose. 2.0 installs in place over 1.x, so changing the identifier,
// product name, NSIS options or bundle metadata silently turns an upgrade into a second installation.
//
// Usage: node scripts/ci/check-release-config.mjs
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";

const ROOT = resolve(import.meta.dirname, "..", "..");
const CLI_VERSION = "2.11.4";

const say = (line) => {
  process.stdout.write(`${line}\n`);
};

const readJson = (...parts) => {
  return JSON.parse(readFileSync(join(ROOT, ...parts), "utf8"));
};

const same = (left, right) => {
  return JSON.stringify(left) === JSON.stringify(right);
};

const problems = [];
const expect = (label, actual, expected) => {
  if (!same(actual, expected)) {
    problems.push(
      `${label} is ${JSON.stringify(actual)}, expected ${JSON.stringify(expected)}`,
    );
  }
};

const native = readJson("crates", "kwikpaste-app", "tauri.conf.json");

expect("identifier", native.identifier, "com.fastthree.kwikpaste");
expect("productName", native.productName, "KwikPaste");
expect("mainBinaryName", native.mainBinaryName, "KwikPaste");
expect("bundle.copyright", native.bundle.copyright, "Copyright 2026 FastThree");
expect("bundle.license", native.bundle.license, "Apache-2.0");
expect(
  "bundle.shortDescription",
  native.bundle.shortDescription,
  "快贴 - 本地优先剪贴板管理器",
);
expect(
  "bundle.fileAssociations",
  native.bundle.fileAssociations.map(({ ext, exportedType }) => {
    return [ext, exportedType.identifier];
  }),
  [[["kwikpastebak"], "com.fastthree.kwikpaste.backup"]],
);
expect(
  "bundle.createUpdaterArtifacts",
  native.bundle.createUpdaterArtifacts,
  true,
);
expect(
  "bundle.licenseFile",
  resolve(ROOT, "crates", "kwikpaste-app", native.bundle.licenseFile),
  resolve(ROOT, "LICENSE"),
);
expect(
  "bundle.windows.nsis.installMode",
  native.bundle.windows.nsis.installMode,
  "both",
);
expect(
  "bundle.windows.nsis.languages",
  native.bundle.windows.nsis.languages,
  ["English", "SimpChinese"],
);
expect(
  "bundle.windows.nsis.displayLanguageSelector",
  native.bundle.windows.nsis.displayLanguageSelector,
  true,
);
expect(
  "bundle.windows.webviewInstallMode",
  native.bundle.windows.webviewInstallMode,
  { type: "skip" },
);
expect(
  "bundle.macOS.minimumSystemVersion",
  native.bundle.macOS?.minimumSystemVersion,
  "10.15",
);

const pubkey = readFileSync(
  join(ROOT, "crates", "kwikpaste-updater", "pubkey.txt"),
  "utf8",
).trim();
expect("plugins.updater.pubkey", native.plugins.updater.pubkey, pubkey);

const plist = readFileSync(
  join(ROOT, "crates", "kwikpaste-app", "Info.plist"),
  "utf8",
);
if (!plist.includes("NSLocalNetworkUsageDescription")) {
  problems.push("Info.plist lost NSLocalNetworkUsageDescription");
}
if (!plist.includes("_kwikpaste._tcp")) {
  problems.push("Info.plist lost the _kwikpaste._tcp Bonjour service");
}

const manifest = readJson("package.json");
expect(
  "@tauri-apps/cli in package.json",
  manifest.devDependencies["@tauri-apps/cli"],
  CLI_VERSION,
);
const lock = readFileSync(join(ROOT, "pnpm-lock.yaml"), "utf8");
const locked = lock.match(
  /'@tauri-apps\/cli':\s*\n\s*specifier: (\S+)\s*\n\s*version: (\S+)/,
);
expect("@tauri-apps/cli in pnpm-lock.yaml", locked && [locked[1], locked[2]], [
  CLI_VERSION,
  CLI_VERSION,
]);

if (problems.length > 0) {
  for (const problem of problems) {
    say(`::error::${problem}`);
  }
  process.exit(1);
}
say(
  `ok  bundle config keeps the released identity, updater key and Info.plist; Tauri CLI pinned to ${CLI_VERSION}`,
);
