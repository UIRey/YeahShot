// Run after "npm run tauri -- bundle -b nsis". Only dummy files in a private fixture.
// No app shutdown, registry writes, shortcuts, runtime bootstrapper or real uninstaller.
const fs = require("node:fs"),
  path = require("node:path"),
  os = require("node:os"),
  assert = require("node:assert/strict");
const { spawnSync } = require("node:child_process");
const root = path.resolve("src-tauri/target/release/nsis/x64");
const tmp = fs.realpathSync.native(
  fs.mkdtempSync(path.join(os.tmpdir(), "ys-inst-")),
);
const read = (p) =>
  fs
    .readFileSync(p, "utf8")
    .replace(/\r/g, "")
    .replace(/^\uFEFF/, "");
const write = (p, s) => fs.writeFileSync(path.join(tmp, p), s);
const testExe = path.join(tmp, "probe.exe");
let source = read(path.join(root, "installer.nsi"));
const bundleVersion = source.match(/^!define VERSION "([^"]+)"/m)[1];
const ux = read("src-tauri/installer/experience.nsh");
source = source
  .replace(/!include .*experience\.nsh"/, () => ux)
  .replace(/!define OUTFILE .*/, '!define OUTFILE "probe.exe"')
  .replace(/!define INSTALLWEBVIEW2MODE .*/, '!define INSTALLWEBVIEW2MODE ""')
  .replace(
    /!define MAINBINARYSRCPATH .*/,
    '!define MAINBINARYSRCPATH "$' + '{__FILEDIR__}\\yeahshot.exe"',
  )
  .replace(
    /!define MANUFACTURER .*/,
    '!define MANUFACTURER "YSInstallerFixture"',
  )
  .replace(/!define PRODUCTNAME .*/, '!define PRODUCTNAME "YSInstallerFixture"')
  .replace(/!include "pages\\reinstall.nsh"/, () =>
    read(path.join(root, "pages/reinstall.nsh"))
      .replace(
        /Function FindWixInstall[\s\S]*?FunctionEnd/,
        'Function FindWixInstall\n  StrCpy $WixSearchResult ""\nFunctionEnd',
      )
      .replace(
        /reinst_uninstall:[\s\S]*?reinst_done:/,
        "reinst_uninstall:\n  SetErrorLevel 42\n  Quit\nreinst_done:",
      ),
  )
  .replace(
    /ReadRegStr (\$\w+) SHCTX "[^"]+" "([^"]*)"/g,
    (_, reg, key) =>
      "ReadINIStr " +
      reg +
      ' "$EXEDIR\\mock.ini" "fixture" "' +
      (key || "Directory") +
      '"',
  )
  .replace(
    /  ; Create uninstaller[\s\S]*?SectionEnd/,
    '  WriteINIStr "$EXEDIR\\result.ini" "fixture" "action" "$ActionText"\n  WriteINIStr "$EXEDIR\\result.ini" "fixture" "update" "$UpdateMode"\n  SetAutoClose true\nSectionEnd',
  )
  .replace(
    /Function RunMainBinary[\s\S]*?FunctionEnd/,
    "Function RunMainBinary\nFunctionEnd",
  )
  .replace(
    /Function \.onInstSuccess[\s\S]*?FunctionEnd/,
    "Function .onInstSuccess\nFunctionEnd",
  )
  .replace(/!insertmacro CheckIfAppIsRunning .*/g, "")
  .replace(/  ; Copy resources[\s\S]*?  WriteINIStr/, "  WriteINIStr")
  .replace(
    /  SetOutPath \$INSTDIR/,
    '  StrCmp $INSTDIR "$EXEDIR\\MyApp" +2\n  Abort\n  SetOutPath $INSTDIR',
  )
  .replace("Function .onInit", "Function .onInit\n  StrCpy $LANGUAGE 2052")
  .replace(
    /!define MUI_FINISHPAGE_SHOWREADME_FUNCTION .*/,
    "!define MUI_FINISHPAGE_SHOWREADME_FUNCTION RunMainBinary",
  );
assert(
  source.includes("Call PrepareExperience") &&
    source.includes("SetOutPath $INSTDIR") &&
    source.includes("SetErrorLevel 42"),
);
assert(
  !/WriteReg|ExecWait|CheckIfAppIsRunning|Call CreateOrUpdate/.test(
    source.split("Function un.onInit")[0],
  ),
);
write("probe.nsi", '!addincludedir "' + root + '"\n' + source);
write("yeahshot.exe", "new");
const run = (exe, args) =>
  spawnSync(exe, args, {
    cwd: tmp,
    encoding: "utf8",
    windowsHide: true,
    timeout: 20000,
  });
const result = run(
  path.join(process.env.LOCALAPPDATA, "tauri/NSIS-3.13/makensis.exe"),
  ["-INPUTCHARSET", "UTF8", "-V2", "probe.nsi"],
);
assert.equal(result.status, 0, result.stderr + result.stdout.slice(-450));
const location = path.join(tmp, "MyApp");
fs.mkdirSync(location);
try {
  for (const [version, flags, action] of [
    ["", "/S", "安装"],
    ["2.11.1", "/S", "立即更新"],
    ["2.11.2", "/S", "立即更新"],
    ["2.11.3", "/S", "立即更新"],
    ["2.11.4", "/S", "立即更新"],
    ["2.11.5", "/S", "立即更新"],
    ["2.11.6", "/S", "立即更新"],
    ["2.11.7", "/S", "立即更新"],
    ["2.11.8", "/S", "立即更新"],
    ["2.11.9", "/S", "立即更新"],
    ["2.12.0", "/S", "立即更新"],
    ["2.12.1", "/S", "立即更新"],
    ["2.12.2", "/S", "立即更新"],
    ["2.12.3","/S","立即更新"],
    ...(bundleVersion==="2.13.4" ? [["2.13.1","/S","立即更新"],["2.13.2","/S","立即更新"],["2.13.3","/S","立即更新"]] : []),
    ...(bundleVersion==="2.13.3" ? [["2.13.1","/S","立即更新"],["2.13.2","/S","立即更新"]] : []),
    ...(bundleVersion==="2.13.2" ? [["2.13.1","/S","立即更新"]] : []),
    ...(bundleVersion==="2.13.1" ? [["2.13.0","/S","立即更新"]] : []),
    ...(bundleVersion==="2.13.0-2" ? [["2.13.0-1","/S","立即更新"]] : []),
    ...(bundleVersion==="2.13.0-3" ? [["2.13.0-2","/S","立即更新"]] : []),
    ...(bundleVersion==="2.13.0-4" ? [["2.13.0-3","/S","立即更新"]] : []),
    [bundleVersion, "/S", "修复安装"],
    ["2.11.1", "/P", "立即更新"],
    [bundleVersion, "/UPDATE /S", "修复安装"],
    ["99.0.0", "/S", "blocked"],
    ["2.11.1", "/UPDATE /S", "立即更新"],
    ["2.11.1", "/S", "blocked"],
  ]) {
    write(
      "mock.ini",
      "[fixture]\r\n" +
        (version
          ? "Directory=" +
            location +
            "\r\nDisplayVersion=" +
            version +
            "\r\nUninstallString=stub\r\n"
          : ""),
    );
    if (action === "blocked" && version === "2.11.1")
      write("MyApp/portable.flag", "");
    write("MyApp/yeahshot.exe", "old");
    write("MyApp/history.txt", "untouched");
    write("result.ini", Buffer.from("\uFEFF[fixture]\r\n", "utf16le"));
    if (flags === "/UPDATE /S" && version === "2.11.1")
      write(
        "mock.ini",
        '[fixture]\r\nInstallLocation="' +
          location +
          '"\r\nDisplayVersion=' +
          version +
          "\r\nUninstallString=stub\r\n",
      );
    const r = run(testExe, [
      ...flags.split(" "),
      ...(version ? [] : ["/D=" + location]),
    ]);
    assert.ifError(r.error);
    assert.equal(
      fs.readFileSync(path.join(location, "history.txt"), "utf8"),
      "untouched",
    );
    const contents = fs.readFileSync(
      path.join(location, "yeahshot.exe"),
      "utf8",
    );
    if (action === "blocked") {
      assert.equal(contents, "old");
      assert.notEqual(r.status, 0);
    } else {
      assert.equal(
        r.status,
        0,
        JSON.stringify([r.status, r.error, version, flags]),
      );
      assert.equal(contents, "new");
      const ini = fs.readFileSync(path.join(tmp, "result.ini"), "utf16le");
      assert(ini.includes("action=" + action), ini);
      if (version) assert(ini.includes("update=1"), ini);
    }
    console.log(version || "fresh", flags, action);
  }
} finally {
  fs.rmSync(tmp, { recursive: true, force: true, maxRetries: 3 });
}
