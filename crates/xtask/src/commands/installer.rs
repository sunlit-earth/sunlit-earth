//! The Windows installer, made from a release archive.
//!
//! Everything it installs comes out of the archive `bundle --verify` has
//! proved, so the list of files stays in `bundle::layout`, and the version is
//! the one in the archive's name. `assets/windows/sunlit-earth.iss` is the
//! rest of it, compiled by Inno Setup's command line compiler.
//!
//! `--verify` installs for real, into the registry and the Start menu of
//! whoever runs it, and is meant for a release runner or a throwaway guest. It
//! refuses to start where a copy is already installed or running, and what it takes back
//! after a failure is only what points into its own scratch directory.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::commands::bundle::{self, Arch, Format, Platform};
use crate::runner::{Cmd, Runner, powershell, ps_quote};
use crate::store;
use crate::util;

/// The script, relative to the repository root.
pub const SCRIPT: &str = "assets/windows/sunlit-earth.iss";

/// The compiler, and the folder its own installer puts it in.
const COMPILER: &str = "ISCC.exe";
const COMPILER_DIR: &str = "Inno Setup 6";

const UNINSTALLER: &str = "unins000.exe";

/// What an uninstaller adds beside the files of the archive.
const UNINSTALLER_FILES: [&str; 2] = [UNINSTALLER, "unins000.dat"];

const STAGE_DIR: &str = ".installer-stage";
const VERIFY_DIR: &str = ".installer-verify";

const SILENT: [&str; 3] = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"];

/// The uninstaller hands over to a copy of itself in the temporary folder and
/// exits, so its end is not the end of the uninstall.
const UNINSTALL_TIMEOUT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, clap::Args)]
pub struct Options {
    /// The Windows archive `cargo xtask bundle` wrote.
    #[arg(long, value_name = "ZIP")]
    pub archive: PathBuf,
    /// Where the installer goes.
    #[arg(long, value_name = "DIR")]
    pub out: PathBuf,
    /// Install it for the current user, render from the installed copy, and
    /// uninstall it. For a release runner or a throwaway guest.
    #[arg(long)]
    pub verify: bool,
}

/// The version out of a Windows archive's name, which is also the name of the
/// one directory it unpacks to.
pub fn archive_version(file_name: &str) -> Option<&str> {
    let suffix = format!(
        "-{}-{}.{}",
        Platform::Windows.slug(),
        Arch::X86_64.slug(),
        Format::Zip.extension()
    );
    file_name
        .strip_prefix(bundle::PACKAGE)?
        .strip_prefix('-')?
        .strip_suffix(suffix.as_str())
        .filter(|version| version.starts_with(|c: char| c.is_ascii_digit()))
}

/// The version for the executable's version resource, which holds numbers only.
pub fn numeric_version(version: &str) -> &str {
    version.split(['-', '+']).next().unwrap_or(version)
}

/// The installer's file name without its extension, as Inno Setup wants it.
pub fn installer_stem(version: &str) -> String {
    format!(
        "{}-setup",
        bundle::bundle_name(version, Platform::Windows, Arch::X86_64)
    )
}

/// The value of a `#define NAME "value"` line.
pub fn define<'a>(script: &'a str, name: &str) -> Option<&'a str> {
    script.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("#define")?.trim_start();
        let value = rest.strip_prefix(name)?;
        value
            .starts_with(char::is_whitespace)
            .then(|| value.trim().strip_prefix('"')?.strip_suffix('"'))?
    })
}

/// Where the compiler is: on `PATH`, or where its installer puts it.
fn find_compiler(
    on_path: Option<PathBuf>,
    env: impl Fn(&str) -> Option<String>,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    on_path.or_else(|| {
        let programs = [
            env("ProgramFiles(x86)").map(PathBuf::from),
            env("ProgramFiles").map(PathBuf::from),
            env("LOCALAPPDATA").map(|dir| Path::new(&dir).join("Programs")),
        ];
        programs
            .into_iter()
            .flatten()
            .map(|dir| dir.join(COMPILER_DIR).join(COMPILER))
            .find(|path| exists(path))
    })
}

fn compile_command(
    compiler: &Path,
    script: &Path,
    source: &Path,
    version: &str,
    out: &Path,
) -> Cmd {
    Cmd::new(compiler.to_string_lossy()).args([
        format!("/DAppVersion={version}"),
        format!("/DNumericVersion={}", numeric_version(version)),
        format!("/DSourceDir={}", source.display()),
        format!("/O{}", out.display()),
        format!("/F{}", installer_stem(version)),
        script.to_string_lossy().into_owned(),
    ])
}

/// What Windows knows about an installed copy.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
struct Registration {
    /// The uninstall entry's values, `None` without an entry.
    entry: Option<Entry>,
    /// What the Start menu shortcut starts, `None` without a shortcut.
    shortcut: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
struct Entry {
    version: Option<String>,
    location: Option<String>,
}

/// The two places an install shows itself, as `PowerShell` expressions.
struct Places {
    key: String,
    link: String,
}

impl Places {
    fn of(script: &str) -> Result<Self, String> {
        let read = |name: &str| {
            define(script, name).ok_or_else(|| format!("{SCRIPT} has no `#define {name} \"...\"`"))
        };
        Ok(Self {
            key: ps_quote(&format!(
                r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{{{}}}_is1",
                read("AppGuid")?
            )),
            link: format!(
                "(Join-Path ([Environment]::GetFolderPath('Programs')) {})",
                ps_quote(&format!("{}.lnk", read("AppName")?))
            ),
        })
    }

    fn query(&self) -> String {
        format!(
            "$entry = $null\n\
             if (Test-Path -LiteralPath {key}) {{\n\
             \x20 $found = Get-ItemProperty -LiteralPath {key}\n\
             \x20 $entry = @{{ version = $found.DisplayVersion; location = $found.InstallLocation }}\n\
             }}\n\
             $target = $null\n\
             $link = {link}\n\
             if (Test-Path -LiteralPath $link) {{\n\
             \x20 $target = [string](New-Object -ComObject WScript.Shell).CreateShortcut($link).TargetPath\n\
             }}\n\
             @{{ entry = $entry; shortcut = $target }} | ConvertTo-Json -Compress\n",
            key = self.key,
            link = self.link,
        )
    }

    fn read(&self, runner: &dyn Runner) -> Result<Registration, String> {
        let out = run_powershell(runner, &self.query())?;
        serde_json::from_str(out.trim())
            .map_err(|e| format!("cannot read what is installed out of {out:?}: {e}"))
    }
}

fn run_powershell(runner: &dyn Runner, script: &str) -> Result<String, String> {
    let out = runner
        .capture(&powershell(script))
        .map_err(|e| format!("cannot run PowerShell: {e}"))?;
    if out.success() {
        Ok(out.stdout)
    } else {
        Err(format!("PowerShell failed: {}", out.stderr.trim()))
    }
}

/// Whether `path` is `dir` or in it, the way Windows compares paths.
fn is_within(path: &str, dir: &Path) -> bool {
    let normal = |text: &str| {
        text.replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    let (path, dir) = (normal(path), normal(&dir.to_string_lossy()));
    path == dir || path.starts_with(&format!("{dir}\\"))
}

/// Why a verification must not start, or nothing.
fn refusal(found: &Registration) -> Option<String> {
    let what = match (&found.entry, &found.shortcut) {
        (Some(entry), _) => format!(
            "Sunlit Earth {} is already installed in {}",
            entry.version.as_deref().unwrap_or("(no version)"),
            entry.location.as_deref().unwrap_or("(no folder)")
        ),
        (None, Some(target)) => {
            format!("the Start menu already has a Sunlit Earth shortcut, to {target}")
        }
        (None, None) => return None,
    };
    Some(format!(
        "{what}, and --verify installs and uninstalls for real, which would replace \
         and then remove it. Run it on a release runner or in a throwaway guest."
    ))
}

/// The process name of the app, and the mutex a copy in tray mode holds.
fn running_query(script: &str) -> Result<String, String> {
    let mutex =
        define(script, "AppMutex").ok_or_else(|| format!("{SCRIPT} has no `#define AppMutex`"))?;
    Ok(format!(
        "$found = @(Get-Process -Name {name} -ErrorAction SilentlyContinue | ForEach-Object {{
         \x20 if ($_.Path) {{ $_.Path }} else {{ \"process $($_.Id)\" }}
         }})
         $mutex = $null
         if ($found.Count -eq 0 -and [Threading.Mutex]::TryOpenExisting({mutex}, [ref]$mutex)) {{
         \x20 $mutex.Dispose()
         \x20 $found = @('a process of another name')
         }}
         $found
",
        name = ps_quote(bundle::PACKAGE),
        mutex = ps_quote(mutex),
    ))
}

/// Refuse a verification where it would touch somebody's copy: an installed
/// one, which it would replace, or a running one, which its uninstaller closes.
fn check_untouched(runner: &dyn Runner, places: &Places, script: &str) -> Result<(), String> {
    if let Some(why) = refusal(&places.read(runner)?) {
        return Err(why);
    }
    let running = run_powershell(runner, &running_query(script)?)?;
    let running: Vec<&str> = running.lines().map(str::trim).collect();
    if running.iter().all(|line| line.is_empty()) {
        return Ok(());
    }
    Err(format!(
        "Sunlit Earth is running ({}), and --verify runs the uninstaller, which would close \
         it. Quit it first, or run this on a release runner or in a throwaway guest.",
        running.join(", ")
    ))
}

/// Whether what Windows shows after the install is this install.
fn check_registration(found: &Registration, version: &str, dir: &Path) -> Result<(), String> {
    let entry = found
        .entry
        .as_ref()
        .ok_or("the installer wrote no uninstall entry")?;
    if entry.version.as_deref() != Some(version) {
        return Err(format!(
            "the uninstall entry says version {:?} rather than {version}",
            entry.version
        ));
    }
    if !entry
        .location
        .as_deref()
        .is_some_and(|location| is_within(location, dir))
    {
        return Err(format!(
            "the uninstall entry names the folder {:?} rather than {}",
            entry.location,
            dir.display()
        ));
    }
    let target = found
        .shortcut
        .as_deref()
        .ok_or("the installer wrote no Start menu shortcut")?;
    if !is_within(target, &dir.join(bundle::exe_name(Platform::Windows))) {
        return Err(format!("the Start menu shortcut starts {target}"));
    }
    Ok(())
}

/// Whether the installed folder holds the archive's files and the uninstaller.
fn check_files(archived: &[(String, u64)], installed: &[(String, u64)]) -> Result<(), String> {
    for (path, bytes) in archived {
        match installed.iter().find(|(other, _)| other == path) {
            None => return Err(format!("the installer did not install {path}")),
            Some((_, found)) if found != bytes => {
                return Err(format!(
                    "{path} is {found} bytes installed and {bytes} in the archive"
                ));
            }
            Some(_) => {}
        }
    }
    for (path, _) in installed {
        if !archived.iter().any(|(other, _)| other == path)
            && !UNINSTALLER_FILES.contains(&path.as_str())
        {
            return Err(format!(
                "the installer added {path}, which the archive lacks"
            ));
        }
    }
    Ok(())
}

/// What is left of an install, or nothing.
fn leftovers(found: &Registration, dir: &Path) -> Vec<String> {
    let mut left = Vec::new();
    if found.entry.is_some() {
        left.push("the uninstall entry".to_owned());
    }
    if found.shortcut.is_some() {
        left.push("the Start menu shortcut".to_owned());
    }
    if dir.exists() {
        left.push(format!("the program folder {}", dir.display()));
    }
    left
}

/// Run an installer or uninstaller silently and quote its log on a failure.
fn run_silently(
    runner: &dyn Runner,
    program: &Path,
    extra: &[String],
    log: &Path,
) -> Result<(), String> {
    let cmd = Cmd::new(program.to_string_lossy())
        .args(SILENT)
        .args(extra.iter().cloned())
        .arg(format!("/LOG={}", log.display()));
    let out = runner
        .capture(&cmd)
        .map_err(|e| format!("cannot run `{}`: {e}", cmd.display()))?;
    if out.success() {
        return Ok(());
    }
    Err(format!(
        "`{}` exited with {:?}\n{}",
        cmd.display(),
        out.code,
        log_tail(log)
    ))
}

fn log_tail(log: &Path) -> String {
    let text = std::fs::read(log).map_or_else(
        |e| format!("(no log at {}: {e})", log.display()),
        |bytes| String::from_utf8_lossy(&bytes).into_owned(),
    );
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(40)..].join("\n")
}

/// One verification: the scratch folders and what to look for.
struct Verification<'a> {
    runner: &'a dyn Runner,
    places: Places,
    setup: &'a Path,
    version: &'a str,
    /// The files of the archive, by path and size.
    archived: &'a [(String, u64)],
    /// The scratch directory everything below is in.
    work: PathBuf,
}

impl Verification<'_> {
    fn installed(&self) -> PathBuf {
        self.work.join("installed")
    }

    fn run(&self) -> Result<(), String> {
        let _ = std::fs::remove_dir_all(&self.work);
        std::fs::create_dir_all(&self.work)
            .map_err(|e| format!("cannot create {}: {e}", self.work.display()))?;
        let outcome = self.install_and_uninstall();
        if let Err(why) = outcome {
            return Err(match self.take_back() {
                Ok(()) => format!("{why}\nnothing of the trial install is left"),
                Err(left) => format!("{why}\nthe trial install was not fully removed: {left}"),
            });
        }
        std::fs::remove_dir_all(&self.work)
            .map_err(|e| format!("cannot remove {}: {e}", self.work.display()))
    }

    fn install_and_uninstall(&self) -> Result<(), String> {
        let dir = self.installed();
        run_silently(
            self.runner,
            self.setup,
            &[format!("/DIR={}", dir.display())],
            &self.work.join("install.log"),
        )?;
        check_registration(&self.places.read(self.runner)?, self.version, &dir)?;
        check_files(self.archived, &bundle::walk(&dir)?)?;
        println!(
            "  installed {}, registered, in the Start menu",
            util::count(self.archived.len(), "file")
        );

        let render = self.work.join("render");
        let delta = bundle::render_comparison(
            self.runner,
            &dir.join(bundle::exe_name(Platform::Windows)),
            &render,
        )?;
        println!("  the installed copy rendered: {delta:.2} of a channel step from the grid");

        self.uninstall()?;
        println!("  uninstalled: no files, no entry, no shortcut left");
        Ok(())
    }

    fn uninstall(&self) -> Result<(), String> {
        let dir = self.installed();
        let log = self.work.join("uninstall.log");
        run_silently(self.runner, &dir.join(UNINSTALLER), &[], &log)?;
        let deadline = Instant::now() + UNINSTALL_TIMEOUT;
        loop {
            let left = leftovers(&self.places.read(self.runner)?, &dir);
            if left.is_empty() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "the uninstaller left {}\n{}",
                    left.join(", "),
                    log_tail(&log)
                ));
            }
            std::thread::sleep(POLL);
        }
    }

    /// Remove what a failed verification left, and only that: the entry and the
    /// shortcut go only when they point into the scratch directory.
    fn take_back(&self) -> Result<(), String> {
        let dir = self.installed();
        if dir.join(UNINSTALLER).is_file() {
            let _ = self.uninstall();
        }
        let found = self.places.read(self.runner)?;
        let ours = |path: Option<&String>| path.is_some_and(|path| is_within(path, &dir));
        if ours(found.entry.as_ref().and_then(|e| e.location.as_ref())) {
            run_powershell(
                self.runner,
                &format!("Remove-Item -LiteralPath {} -Recurse\n", self.places.key),
            )?;
        }
        if ours(found.shortcut.as_ref()) {
            run_powershell(
                self.runner,
                &format!("Remove-Item -LiteralPath {}\n", self.places.link),
            )?;
        }
        if self.work.exists() {
            std::fs::remove_dir_all(&self.work)
                .map_err(|e| format!("cannot remove {}: {e}", self.work.display()))?;
        }
        let left = leftovers(&self.places.read(self.runner)?, &dir);
        if left.is_empty() {
            Ok(())
        } else {
            Err(left.join(", "))
        }
    }
}

pub fn run(runner: &dyn Runner, options: &Options) -> Result<u8, String> {
    if Platform::host() != Some(Platform::Windows) {
        return Err("the installer is compiled by Inno Setup, which runs on Windows only".into());
    }
    let absolute = |path: &Path| {
        std::path::absolute(path).map_err(|e| format!("cannot resolve {}: {e}", path.display()))
    };
    let archive = absolute(&options.archive)?;
    let out = absolute(&options.out)?;
    let version = archive
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(archive_version)
        .ok_or_else(|| {
            format!(
                "{} is not named like a Windows release archive, {}",
                archive.display(),
                bundle::archive_name("<version>", Platform::Windows, Arch::X86_64)
            )
        })?;

    let script_path = store::repo_root().join(SCRIPT);
    let script = std::fs::read_to_string(&script_path)
        .map_err(|e| format!("cannot read {}: {e}", script_path.display()))?;
    let places = Places::of(&script)?;
    if options.verify {
        check_untouched(runner, &places, &script)?;
    }

    let compiler =
        find_compiler(runner.which(COMPILER), util::env_var, Path::is_file).ok_or_else(|| {
            format!(
                "there is no {COMPILER} on PATH or in a `{COMPILER_DIR}` folder: install Inno \
                 Setup 6 from https://jrsoftware.org/isdl.php"
            )
        })?;

    std::fs::create_dir_all(&out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;
    let stage = out.join(STAGE_DIR);
    let _ = std::fs::remove_dir_all(&stage);
    let outcome = (|| {
        bundle::unpack(Format::Zip, &archive, &stage)?;
        let source = stage.join(bundle::bundle_name(
            version,
            Platform::Windows,
            Arch::X86_64,
        ));
        let exe = source.join(bundle::exe_name(Platform::Windows));
        let built_for = Arch::of(&exe)?;
        if built_for != (Platform::Windows, Arch::X86_64) {
            return Err(format!(
                "{} holds a {} {} binary",
                archive.display(),
                built_for.0,
                built_for.1
            ));
        }
        let setup = compile(runner, &compiler, &script_path, &source, version, &out)?;
        if options.verify {
            Verification {
                runner,
                places,
                setup: &setup,
                version,
                archived: &bundle::walk(&source)?,
                work: out.join(VERIFY_DIR),
            }
            .run()?;
        } else {
            println!("  nothing has run this installer: --verify was not given");
        }
        Ok(setup)
    })();
    let _ = std::fs::remove_dir_all(&stage);
    println!("windows: {}", outcome?.display());
    Ok(0)
}

/// Compile the installer and answer where it is.
fn compile(
    runner: &dyn Runner,
    compiler: &Path,
    script: &Path,
    source: &Path,
    version: &str,
    out: &Path,
) -> Result<PathBuf, String> {
    let setup = out.join(format!("{}.exe", installer_stem(version)));
    let _ = std::fs::remove_file(&setup);
    let cmd = compile_command(compiler, script, source, version, out);
    let output = runner
        .capture(&cmd)
        .map_err(|e| format!("cannot run `{}`: {e}", cmd.display()))?;
    if !output.success() {
        return Err(format!(
            "`{}` failed:\n{}\n{}",
            cmd.display(),
            output.stdout.trim(),
            output.stderr.trim()
        ));
    }
    for line in output.stdout.lines().chain(output.stderr.lines()) {
        if line.contains("engine version") || line.contains("Warning") {
            println!("  {}", line.trim());
        }
    }
    let bytes = std::fs::metadata(&setup)
        .map_err(|e| format!("the compiler left no {}: {e}", setup.display()))?
        .len();
    println!(
        "installer: {} ({})",
        installer_stem(version),
        util::format_bytes(bytes)
    );
    Ok(setup)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::CommandOutput;
    use crate::runner::fake::FakeRunner;

    fn script() -> String {
        std::fs::read_to_string(store::repo_root().join(SCRIPT)).expect("the installer script")
    }

    fn installed_at(dir: &str, version: &str) -> Registration {
        Registration {
            entry: Some(Entry {
                version: Some(version.to_owned()),
                location: Some(format!("{dir}\\")),
            }),
            shortcut: Some(format!("{dir}\\sunlit-earth.exe")),
        }
    }

    #[test]
    fn the_version_comes_out_of_the_archives_name() {
        for version in ["0.6.0", "0.6.0-beta.1"] {
            let name = bundle::archive_name(version, Platform::Windows, Arch::X86_64);
            assert_eq!(archive_version(&name), Some(version));
        }
        for other in [
            "sunlit-earth-0.6.0-linux-x86_64.tar.gz",
            "sunlit-earth-0.6.0-windows-aarch64.zip",
            "sunlit-earth-windows-x86_64.zip",
            "something-0.6.0-windows-x86_64.zip",
        ] {
            assert_eq!(archive_version(other), None, "{other}");
        }
    }

    #[test]
    fn the_version_resource_has_no_suffix() {
        assert_eq!(numeric_version("0.6.0-beta.1"), "0.6.0");
        assert_eq!(numeric_version("0.6.0+build"), "0.6.0");
        assert_eq!(numeric_version("0.6.0"), "0.6.0");
    }

    #[test]
    fn the_installers_name_does_not_match_the_archive_pattern() {
        let name = format!("{}.exe", installer_stem("0.6.0"));
        assert_eq!(name, "sunlit-earth-0.6.0-windows-x86_64-setup.exe");
        assert!(!name.ends_with("-windows-x86_64.zip"));
    }

    #[test]
    fn a_define_is_found_by_its_whole_name() {
        let text = "#define AppNameLong \"no\"\n  #define AppName \"yes\"\n#define Flag\n";
        assert_eq!(define(text, "AppName"), Some("yes"));
        assert_eq!(define(text, "Flag"), None);
        assert_eq!(define(text, "Missing"), None);
    }

    #[test]
    fn the_script_names_what_the_command_looks_for() {
        let places = Places::of(&script()).expect("the script's names");
        let guid = define(&script(), "AppGuid").expect("a GUID").to_owned();
        assert_eq!(guid.len(), 36, "{guid}");
        assert!(places.key.contains(&format!("{{{guid}}}_is1")));
        assert_eq!(
            define(&script(), "AppExe"),
            Some(bundle::exe_name(Platform::Windows))
        );
    }

    #[test]
    fn the_compiler_on_the_path_wins_over_its_own_folder() {
        let env = |name: &str| (name == "ProgramFiles(x86)").then(|| "C:/x86".to_owned());
        let own = Path::new("C:/x86").join(COMPILER_DIR).join(COMPILER);
        assert_eq!(find_compiler(None, env, |p| p == own), Some(own.clone()));
        assert_eq!(find_compiler(None, env, |_| false), None);
        let on_path = PathBuf::from("D:/tools/ISCC.exe");
        assert_eq!(
            find_compiler(Some(on_path.clone()), env, |_| true),
            Some(on_path)
        );
    }

    #[test]
    fn the_compiler_gets_both_versions_and_absolute_paths() {
        let cmd = compile_command(
            Path::new("ISCC.exe"),
            Path::new("C:/repo/a.iss"),
            Path::new("C:/out dir/stage"),
            "0.6.0-beta.1",
            Path::new("C:/out dir"),
        );
        assert_eq!(
            cmd.args,
            [
                "/DAppVersion=0.6.0-beta.1",
                "/DNumericVersion=0.6.0",
                "/DSourceDir=C:/out dir/stage",
                "/OC:/out dir",
                "/Fsunlit-earth-0.6.0-beta.1-windows-x86_64-setup",
                "C:/repo/a.iss",
            ]
        );
    }

    #[test]
    fn a_path_is_within_a_folder_only_at_a_separator() {
        let dir = Path::new(r"C:\Work\installed");
        assert!(is_within(r"c:\work\Installed\", dir));
        assert!(is_within(r"C:\Work\installed\sunlit-earth.exe", dir));
        assert!(!is_within(r"C:\Work\installed-too\sunlit-earth.exe", dir));
        assert!(!is_within(r"C:\Work", dir));
        assert!(!is_within("", dir));
    }

    #[test]
    fn an_installed_copy_or_its_shortcut_refuses_a_verification() {
        assert_eq!(refusal(&Registration::default()), None);
        let why = refusal(&installed_at(r"C:\Users\me\app", "0.5.0")).expect("a refusal");
        assert!(
            why.contains("0.5.0") && why.contains(r"C:\Users\me\app"),
            "{why}"
        );
        let shortcut = Registration {
            entry: None,
            shortcut: Some(r"D:\mine\sunlit-earth.exe".to_owned()),
        };
        assert!(refusal(&shortcut).is_some_and(|why| why.contains(r"D:\mine")));
    }

    #[test]
    fn a_running_copy_refuses_a_verification() {
        let check = |running: &str| {
            let runner = FakeRunner::new()
                .on(
                    "ConvertTo-Json",
                    CommandOutput::ok(r#"{"entry":null,"shortcut":null}"#),
                )
                .on("Get-Process", CommandOutput::ok(running));
            check_untouched(&runner, &Places::of(&script()).unwrap(), &script())
        };
        assert_eq!(check(""), Ok(()));
        assert_eq!(check("\r\n"), Ok(()));
        let why = check("D:\\apps\\sunlit-earth.exe\r\n").expect_err("a refusal");
        assert!(
            why.contains("is running") && why.contains(r"D:\apps\sunlit-earth.exe"),
            "{why}"
        );
    }

    /// The default VM store is inside the folder the uninstaller offers to
    /// delete.
    #[test]
    fn the_uninstaller_keeps_the_vm_store() {
        let script = script();
        assert_eq!(define(&script, "DataFolder"), Some(store::DATA_FOLDER));
        assert_eq!(define(&script, "VmFolder"), Some(store::STORE_FOLDER));
        assert!(script.contains("CompareText(Found.Name, '{#VmFolder}') <> 0"));
    }

    #[test]
    fn nothing_is_deleted_before_the_new_files_are_in_place() {
        let script = script();
        assert!(!script.contains("[InstallDelete]"));
        assert!(script.contains("AllowCancelDuringInstall=no"));
    }

    #[test]
    fn only_this_install_passes_the_registration_check() {
        let dir = Path::new(r"C:\out\installed");
        let check = |found: &Registration| check_registration(found, "0.6.0", dir);
        assert_eq!(check(&installed_at(r"C:\out\installed", "0.6.0")), Ok(()));
        assert!(check(&installed_at(r"C:\out\installed", "0.5.0")).is_err());
        assert!(check(&installed_at(r"C:\other", "0.6.0")).is_err());
        assert!(check(&Registration::default()).is_err());
        let mut no_shortcut = installed_at(r"C:\out\installed", "0.6.0");
        no_shortcut.shortcut = None;
        assert!(check(&no_shortcut).is_err());
    }

    #[test]
    fn the_installed_files_are_the_archives_and_the_uninstaller() {
        let file = |path: &str, bytes| (path.to_owned(), bytes);
        let archived = [file("sunlit-earth.exe", 10), file("textures/a.jxl", 3)];
        let mut installed = archived.to_vec();
        installed.extend(UNINSTALLER_FILES.map(|name| file(name, 1)));
        assert_eq!(check_files(&archived, &installed), Ok(()));

        assert!(check_files(&archived, &installed[1..]).is_err(), "missing");
        let mut truncated = installed.clone();
        truncated[1].1 = 2;
        assert!(check_files(&archived, &truncated).is_err(), "truncated");
        installed.push(file("stray.txt", 1));
        assert!(check_files(&archived, &installed).is_err(), "extra");
    }

    #[test]
    fn the_query_reads_back_as_a_registration() {
        let read = |json: &str| {
            let runner = FakeRunner::new().on("ConvertTo-Json", CommandOutput::ok(json));
            Places::of(&script()).unwrap().read(&runner).unwrap()
        };
        assert_eq!(
            read(r#"{"entry":null,"shortcut":null}"#),
            Registration::default()
        );
        assert_eq!(
            read(
                r#"{"shortcut":"C:\\a\\sunlit-earth.exe","entry":{"version":"0.6.0","location":"C:\\a\\"}}"#
            ),
            installed_at(r"C:\a", "0.6.0")
        );
    }

    /// A verification over a scratch directory holding an install without its
    /// uninstaller, which is what a setup that died halfway leaves. Answers with
    /// the number of commands run beside the two queries.
    fn taken_back(found: impl Fn(&Path) -> Registration) -> (Result<(), String>, usize) {
        let work = std::env::temp_dir().join(format!(
            "sunlit-installer-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let dir = work.join("installed");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("sunlit-earth.exe"), b"MZ").unwrap();

        let answer = |found: &Registration| {
            let entry = found
                .entry
                .as_ref()
                .map(|e| serde_json::json!({ "version": e.version, "location": e.location }));
            CommandOutput::ok(
                serde_json::json!({ "entry": entry, "shortcut": found.shortcut }).to_string(),
            )
        };
        let before = found(&dir);
        let foreign = refusal(&before).is_some_and(|why| why.contains("elsewhere"));
        let after = if foreign {
            before.clone()
        } else {
            Registration::default()
        };
        let runner = FakeRunner::new()
            .on_each("ConvertTo-Json", [answer(&before), answer(&after)])
            .on("Remove-Item", CommandOutput::ok(""));
        let result = Verification {
            runner: &runner,
            places: Places::of(&script()).unwrap(),
            setup: Path::new("setup.exe"),
            version: "0.6.0",
            archived: &[],
            work: work.clone(),
        }
        .take_back();
        assert!(!work.exists(), "the scratch directory goes either way");
        let removals = runner.calls.borrow().len() - 2;
        (result, removals)
    }

    #[test]
    fn a_failed_verification_takes_its_own_entry_and_shortcut_back() {
        let (result, removals) = taken_back(|dir| installed_at(&dir.to_string_lossy(), "0.6.0"));
        assert_eq!(result, Ok(()));
        assert_eq!(removals, 2);
    }

    #[test]
    fn a_failed_verification_leaves_another_copy_alone() {
        let (result, removals) = taken_back(|_| installed_at(r"C:\elsewhere", "0.5.0"));
        assert!(result.is_err());
        assert_eq!(removals, 0);
    }
}
