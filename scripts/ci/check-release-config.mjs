// Checks the native app's bundle configuration without building anything: the install identity, the
// updater key and the macOS plist additions are pinned here against `tools/packager/src/main.rs`,
// the single place that assembles the `cargo-packager` bundle config.
//
// The identity is pinned on purpose. 2.0 installs in place over 1.x, so changing the identifier,
// product name, NSIS options or bundle metadata silently turns an upgrade into a second installation.
//
// Usage: node scripts/ci/check-release-config.mjs
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";

const ROOT = resolve(import.meta.dirname, "..", "..");

const say = (line) => {
  process.stdout.write(`${line}\n`);
};

const read = (...parts) => {
  return readFileSync(join(ROOT, ...parts), "utf8");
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

// Extracts string literals from the packager source, e.g. `const PRODUCTION_PRODUCT: &str = "KwikPaste";`.
const source = read("tools", "packager", "src", "main.rs");
const constant = (name) => {
  const match = source.match(
    new RegExp(`const ${name}: &str = "((?:[^"\\\\]|\\\\.)*)";`),
  );
  if (!match) {
    problems.push(`tools/packager/src/main.rs lost const ${name}`);
    return "";
  }
  return match[1];
};

// Extracts the builder chain snippet between two markers; used for the NSIS/macOS option pins.
const snippet = (from, to) => {
  const start = source.indexOf(from);
  const end = source.indexOf(to, start + from.length);
  if (start < 0 || end < 0) {
    problems.push(`tools/packager/src/main.rs lost the ${from.trim()} section`);
    return "";
  }
  return source.slice(start, end);
};

expect(
  "PRODUCTION_PRODUCT",
  constant("PRODUCTION_PRODUCT"),
  "KwikPaste",
);
expect("TEST_PRODUCT", constant("TEST_PRODUCT"), "KwikPasteBundleTest");
expect(
  "production identifier",
  snippet('identifier = if production {', 'let publisher').match(
    /"(com\.fastthree\.kwikpaste)"/,
  )?.[1],
  "com.fastthree.kwikpaste",
);
expect(
  "production publisher",
  snippet('let publisher = if production {', 'let exe_name').match(
    /"(fastthree)"/,
  )?.[1],
  "fastthree",
);
expect(
  "copyright",
  snippet('.copyright(', '.homepage(').match(/\.copyright\("([^"]*)"\)/)?.[1],
  "Copyright 2026 FastThree",
);
expect(
  "description",
  snippet('.description(', '.license_file(')
    .match(/\.description\("([^"]*)"\)/)?.[1],
  "快贴 - 本地优先剪贴板管理器",
);

const nsis = snippet('.nsis(', '.macos(');
expect(
  "nsis.install_mode",
  nsis.includes("NSISInstallerMode::Both"),
  true,
);
expect(
  "nsis.languages",
  nsis.match(/\.languages\(\[([^\]]*)\]\)/)?.[1]?.split(",").map((part) => {
    return part.trim().replace(/^"|"$/g, "");
  }),
  ["English", "SimpChinese"],
);
expect(
  "nsis.display_language_selector",
  nsis.includes(".display_language_selector(true)"),
  true,
);
expect(
  "nsis.compression",
  nsis.includes("NsisCompression::Lzma"),
  true,
);
expect(
  "windows.allow_downgrades",
  source.includes("WindowsConfig::new().allow_downgrades(true)"),
  true,
);
expect(
  "nsis.template",
  nsis.includes('NsisConfig::new()') && nsis.includes('packaging/windows/installer.nsi'),
  true,
);

const macos = snippet('let mut macos = MacOsConfig::new()', 'config.category');
expect(
  "macOS.minimumSystemVersion",
  macos.match(/\.minimum_system_version\("([^"]*)"\)/)?.[1],
  "10.15",
);
expect(
  "macOS.info_plist_path",
  macos.includes('app_dir.join("Info.plist")'),
  true,
);

expect(
  "file associations",
  source.match(/FileAssociation::new\(\["([a-z]+)"\]\)/)?.[1],
  "kwikpastebak",
);

const pubkey = read("crates", "kwikpaste-updater", "pubkey.txt").trim();
expect("pubkey.txt is a base64 minisign key", /^[A-Za-z0-9+/=]+$/.test(pubkey), true);

const plist = read("crates", "kwikpaste-app", "Info.plist");
if (!plist.includes("NSLocalNetworkUsageDescription")) {
  problems.push("Info.plist lost NSLocalNetworkUsageDescription");
}
if (!plist.includes("_kwikpaste._tcp")) {
  problems.push("Info.plist lost the _kwikpaste._tcp Bonjour service");
}

if (problems.length > 0) {
  for (const problem of problems) {
    say(`::error::${problem}`);
  }
  process.exit(1);
}
say(
  "ok  packager config keeps the released identity, updater key and Info.plist",
);
