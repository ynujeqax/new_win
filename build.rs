/// Libraries of Windows that only some pages and commands need. They load at the
/// first call, not with every start of the bar, of Start and of a window.
const LATE: [&str; 20] = [
    "cfgmgr32",
    "crypt32",
    "dxva2",
    "iphlpapi",
    "mfplat",
    "mfreadwrite",
    "netapi32",
    "pdh",
    "powrprof",
    "psapi",
    "rstrtmgr",
    "tbs",
    "userenv",
    "version",
    "wevtapi",
    "winhttp",
    "wintrust",
    "wscapi",
    "wtsapi32",
    "xmllite",
];

/// The commit that is checked out, for the log of failures. The last line of
/// this file of Git names it after every commit, merge and switch.
fn commit() -> Option<String> {
    let log = ".git/logs/HEAD";
    let text = std::fs::read_to_string(log).ok()?;
    println!("cargo::rerun-if-changed={log}");
    let id = text.lines().last()?.split(' ').nth(1)?.get(..7)?;
    id.chars().all(|c| c.is_ascii_hexdigit()).then(|| id.into())
}

/// The resource compiler of the newest Windows SDK, which the linker needs too.
fn compiler() -> Option<std::path::PathBuf> {
    let kits = std::env::var_os("ProgramFiles(x86)")?;
    let bin = std::path::Path::new(&kits).join(r"Windows Kits\10\bin");
    let found = std::fs::read_dir(bin).ok()?.flatten();
    let tools = found.map(|e| e.path().join(r"x64\rc.exe"));
    tools.filter(|p| p.exists()).max()
}

/// The icon and what the properties of the file say, as a file for the linker.
fn resources(root: &str, name: &str, about: &str) -> String {
    let var = |name: &str| std::env::var(name).expect("set by Cargo");
    let out = var("OUT_DIR");
    let part = |name: &str| var(&format!("CARGO_PKG_VERSION_{name}"));
    let number = format!("{},{},{},0", part("MAJOR"), part("MINOR"), part("PATCH"));
    let version = var("CARGO_PKG_VERSION");
    let text = format!(
        r#"1 ICON "new_win.ico"
1 VERSIONINFO FILEVERSION {number} PRODUCTVERSION {number} FILEOS 0x40004 FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "{about}"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "{name}"
      VALUE "OriginalFilename", "{name}.exe"
      VALUE "ProductName", "new_win"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let (source, result) = (format!("{out}/{name}.rc"), format!("{out}/{name}.res"));
    std::fs::write(&source, text).expect("a file in OUT_DIR");
    let compiler = compiler().expect("rc.exe of the Windows SDK");
    let mut command = std::process::Command::new(compiler);
    let icons = format!("{root}/assets/icons");
    let done = command.args(["/nologo", "/i", &icons, "/fo", &result, &source]);
    assert!(done.status().is_ok_and(|s| s.success()), "rc.exe failed");
    result
}

fn main() {
    println!("cargo::rerun-if-changed=src/app.manifest");
    println!("cargo::rerun-if-changed=assets/icons/new_win.ico");
    let commit = commit().unwrap_or_else(|| "unknown".into());
    println!("cargo::rustc-env=NEW_WIN_COMMIT={commit}");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let root = std::env::var("CARGO_MANIFEST_DIR").expect("Cargo workspace");
        for (name, about) in [("new_win", "new_win"), ("setup", "new_win setup")] {
            let link = format!("cargo::rustc-link-arg-bin={name}");
            println!("{link}=/MANIFEST:EMBED");
            println!("{link}=/MANIFESTINPUT:{root}/src/app.manifest");
            println!("{link}={}", resources(&root, name, about));
            // A downloaded file lies among others that nobody has checked, and
            // its libraries must not come from there. `src/late.rs` does the
            // same for those below.
            println!("{link}=/DEPENDENTLOADFLAG:0x800");
            // Keep the portable executable independent of link time and PDB identity.
            if std::env::var("PROFILE").as_deref() == Ok("release") {
                println!("{link}=/Brepro");
            }
        }
        println!("cargo::rustc-link-arg-bin=new_win=delayimp.lib");
        for name in LATE {
            println!("cargo::rustc-link-arg-bin=new_win=/DELAYLOAD:{name}.dll");
        }
    }
}
