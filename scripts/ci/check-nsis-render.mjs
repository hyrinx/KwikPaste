// Checks the NSIS script that cargo-packager rendered through our forked template
// (target/<triple>/release/bundle/.cargo-packager/nsis/<arch>/installer.nsi) against the install
// identity 1.x shipped with. 2.x installs over 1.x and keeps its data only if these stay the same:
// product and binary name, identifier, publisher (the `Software\fastthree` key), the uninstall key,
// the install mode, the start menu shortcut and the .kwikpastebak association.
//
// It also checks the four KwikPaste changes baked into packaging/windows/installer.nsi: the OS build
// gate in .onInit, the autostart snapshot in .onInit, the graceful `--quit` before
// `CheckIfAppIsRunning`, and the tray-icon cleanup + autostart restore at the end of the install
// section. --identity test checks the opposite for a throwaway package: nothing of the real identity
// is left, so installing it on a developer machine cannot touch the installed 1.x.
//
// Usage: node scripts/ci/check-nsis-render.mjs <dir with installer.nsi> --version <v> --arch <x64|arm64> [--identity production|test]
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const say = (line) => {
  process.stdout.write(`${line}\n`);
};

export const PRODUCTION = {
  IDENTIFIER: "com.fastthree.kwikpaste",
  MAINBINARYNAME: "KwikPaste",
  MANUFACTURER: "fastthree",
  PRODUCTNAME: "KwikPaste",
};

const SHARED = {
  ALLOWDOWNGRADES: "true",
  DISPLAYLANGUAGESELECTOR: "true",
  INSTALLMODE: "both",
  MANUPRODUCTKEY: "Software\\${MANUFACTURER}\\${PRODUCTNAME}",
  UNINSTKEY:
    "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\${PRODUCTNAME}",
};

// SetContext as cargo-packager 0.11.8 ships it; our fork must not change it.
const SET_CONTEXT = `!macro SetContext
  !if "\${INSTALLMODE}" == "currentUser"
    SetShellVarContext current
  !else if "\${INSTALLMODE}" == "perMachine"
    SetShellVarContext all
  !endif

  \${If} \${RunningX64}
    !if "\${ARCH}" == "x64"
      SetRegView 64
    !else if "\${ARCH}" == "arm64"
      SetRegView 64
    !else
      SetRegView 32
    !endif
  \${EndIf}
!macroend`;

const squash = (text) => {
  return text.replace(/\s+/g, " ").trim();
};

/** Reads installer.nsi, which cargo-packager writes as UTF-16 LE with a BOM. */
export const readInstaller = (dir) => {
  const raw = readFileSync(join(dir, "installer.nsi"));
  const utf16 =
    raw[0] === 0xff && raw[1] === 0xfe
      ? raw.subarray(2).toString("utf16le")
      : raw.toString("utf8");
  return utf16.replace(/^﻿/, "").replace(/\u0000/g, "");
};

/**
 * The `!define NAME "value"` lines at the top level of the rendered script.
 */
export const defines = (script) => {
  const result = {};
  for (const match of script.matchAll(/^\s*!define (\w+) "?(.*?)"?\s*$/gm)) {
    result[match[1]] ??= match[2];
  }

  return result;
};

/**
 * The body of `Function <name>` … `FunctionEnd` / `Section <name>` … `SectionEnd`.
 */
const blockBody = (script, header) => {
  const match = new RegExp(`^${header}\\r?$`, "m").exec(script);
  if (!match) {
    return undefined;
  }
  return script.slice(match.index, script.indexOf("SectionEnd", match.index));
};

/**
 * Returns the list of problems with a rendered installer.nsi.
 */
export const checkRender = (script, { version, arch, identity, osGate }) => {
  const problems = [];
  const values = defines(script);
  const expect = (name, value) => {
    if (values[name] !== value) {
      problems.push(
        `${name} is ${JSON.stringify(values[name])}, expected ${JSON.stringify(value)}`,
      );
    }
  };

  for (const [name, value] of Object.entries(SHARED)) {
    expect(name, value);
  }
  expect("VERSION", version);
  expect("ARCH", arch);
  expect(
    "KWIKPASTE_MINBUILD",
    osGate ? "99999" : "17134",
  );

  if (identity === "production") {
    for (const [name, value] of Object.entries(PRODUCTION)) {
      expect(name, value);
    }
    if (
      !script.includes(
        '!insertmacro APP_ASSOCIATE "kwikpastebak" "快贴备份" "快贴历史备份"',
      )
    ) {
      problems.push("the .kwikpastebak association is missing or changed");
    }
  } else {
    for (const [name, value] of Object.entries(PRODUCTION)) {
      if (values[name] === value) {
        problems.push(
          `${name} is the real ${JSON.stringify(value)} in a test-identity package`,
        );
      }
    }
    if (/APP_ASSOCIATE "kwikpastebak"/.test(script)) {
      problems.push("a test-identity package must not register .kwikpastebak");
    }
    if (!/APP_ASSOCIATE "kwikpastebundletest"/.test(script)) {
      problems.push("a test-identity package must register .kwikpastebundletest");
    }
  }

  for (const language of ["English", "SimpChinese"]) {
    if (!script.includes(`!insertmacro MUI_LANGUAGE "${language}"`)) {
      problems.push(`language ${language} is missing`);
    }
  }

  // The graceful quit must run before the template's running-app check.
  const install = blockBody(script, "Section Install");
  if (!install) {
    problems.push("Section Install is missing");
  } else {
    const quitOffset = install.indexOf("!insertmacro KwikPasteQuitRunning");
    const checkOffset = install.indexOf("!insertmacro CheckIfAppIsRunning");
    if (quitOffset < 0 || checkOffset < 0 || quitOffset > checkOffset) {
      problems.push(
        "the graceful quit hook must run before CheckIfAppIsRunning",
      );
    }
    if (!install.includes('Delete "$INSTDIR\\assets\\tray.ico"')) {
      problems.push("the legacy tray.ico cleanup is missing from the install section");
    }
    if (
      !install.includes(
        'WriteRegStr HKCU "${KWIKPASTE_RUN_KEY}" "${PRODUCTNAME}"',
      )
    ) {
      problems.push("the autostart restore is missing from the install section");
    }
  }

  const onInit = blockBody(script, "Function .onInit");
  if (!onInit) {
    problems.push(".onInit is missing");
  } else {
    if (!onInit.includes("!insertmacro SetContext")) {
      problems.push(".onInit no longer inserts SetContext");
    }
    if (!onInit.includes("!insertmacro KwikPasteRequireWindowsBuild")) {
      problems.push(".onInit no longer runs the OS build gate");
    }
    if (
      !onInit.includes(
        'ReadRegStr $KwikPasteAutostart HKCU "${KWIKPASTE_RUN_KEY}" "${PRODUCTNAME}"',
      )
    ) {
      problems.push(".onInit no longer snapshots the autostart value");
    }
  }
  if (!blockBody(script, "Function un.onInit")?.includes("!insertmacro SetContext")) {
    problems.push("un.onInit no longer inserts SetContext");
  }
  if (
    !blockBody(script, "Function .onInstSuccess")?.includes(
      'Exec \'"$INSTDIR\\${MAINBINARYNAME}.exe"\'',
    )
  ) {
    problems.push(".onInstSuccess no longer restarts the app after silent install");
  }

  const quit = script.match(/!macro KwikPasteQuitRunning[\s\S]*?!macroend/);
  if (!quit) {
    problems.push("the KwikPasteQuitRunning macro is missing");
  } else if (
    !quit[0].includes('ExecWait \'\"$INSTDIR\\${MAINBINARYNAME}.exe\" --quit\'') ||
    !quit[0].includes('nsis_tauri_utils::FindProcess "${MAINBINARYNAME}.exe"') ||
    !quit[0].includes("Sleep 100") ||
    !quit[0].includes("StrCpy $1 30")
  ) {
    problems.push(
      "KwikPasteQuitRunning no longer waits up to three seconds for --quit to land",
    );
  }

  const context = script.match(/!macro SetContext[\s\S]*?!macroend/);
  if (!context || squash(context[0]) !== squash(SET_CONTEXT)) {
    problems.push("SetContext changed; update check-nsis-render.mjs to match");
  }

  return problems;
};

const main = () => {
  const args = process.argv.slice(2);
  const option = (name) => {
    const index = args.indexOf(name);
    return index >= 0 ? args[index + 1] : undefined;
  };
  const dir = args[0];
  const version = option("--version");
  const arch = option("--arch");
  const identity = option("--identity") ?? "production";
  const osGate = args.includes("--os-gate");
  if (!dir || !version || !arch) {
    say(
      "Usage: node scripts/ci/check-nsis-render.mjs <dir> --version <v> --arch <x64|arm64> [--identity production|test] [--os-gate]",
    );
    process.exit(2);
  }

  const script = readInstaller(dir);
  const problems = checkRender(script, { arch, identity, osGate, version });
  if (problems.length > 0) {
    for (const problem of problems) {
      say(`::error::${dir}: ${problem}`);
    }
    process.exit(1);
  }
  say(
    `ok  ${dir}: ${identity} identity, graceful quit hook before running-app check, OS gate in .onInit`,
  );
};

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  main();
}
