//! MSBuild baut die Auswahl selbst, einschließlich Solution-Filtern.
//! Jede Projektausgabe meldet sich erst nach ihrem eigenen Build.

use crate::process::{self, Keep, Limits};
use anyhow::{bail, Context, Result};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

// Bei mehreren TargetFrameworks können die inneren Builds parallel laufen.
// Daher eine Datei je Meldung. SDK-Projekte mit DLL als TargetPath starten
// über den AppHost, klassische .NET-Framework-Projekte direkt über TargetPath.
const TARGETS: &str = r#"<Project xmlns="http://schemas.microsoft.com/developer/msbuild/2003">
  <Target Name="_GitManagerReportExecutable" AfterTargets="Build"
          Condition="'$(IsCrossTargetingBuild)' != 'true' and ('$(OutputType)' == 'Exe' or '$(OutputType)' == 'WinExe')">
    <PropertyGroup>
      <_GitManagerExe Condition="'$(TargetExt)' == '.exe'">$(TargetPath)</_GitManagerExe>
      <_GitManagerExe Condition="'$(TargetExt)' == '.dll' and '$(UseAppHost)' == 'true'">$(TargetDir)$(AssemblyName)$(_NativeExecutableExtension)</_GitManagerExe>
    </PropertyGroup>
    <WriteLinesToFile Condition="'$(_GitManagerExe)' != '' and Exists('$(_GitManagerExe)')"
                      File="$(MSBuildThisFileDirectory)$([System.Guid]::NewGuid()).path"
                      Lines="$(_GitManagerExe)" Encoding="UTF-8" />
  </Target>
</Project>"#;

fn msbuild() -> Command {
    if let Some(ide) = crate::git::resolve_vs_path() {
        if let Some(root) = ide.ancestors().nth(3) {
            let exe = root.join("MSBuild/Current/Bin/MSBuild.exe");
            if exe.is_file() {
                return Command::new(exe);
            }
        }
    }
    if crate::git::is_program_available("msbuild") {
        return Command::new("msbuild");
    }
    let mut cmd = Command::new("dotnet");
    cmd.arg("msbuild");
    cmd
}

pub(super) fn build(file: &Path, rebuild: bool) -> Result<Vec<PathBuf>> {
    build_with(msbuild(), file, rebuild)
}

fn build_with(mut cmd: Command, file: &Path, rebuild: bool) -> Result<Vec<PathBuf>> {
    let file = std::path::absolute(file)?;
    let dir = tempfile::tempdir()?;
    let hook = dir.path().join("GitManager.targets");
    {
        let mut import = fs::File::create(&hook)?;
        import.write_all(TARGETS.as_bytes())?;
        // MSBuildAllProjects zählt den Import zu den Compiler-Eingaben.
        // Ein neuer Zeitstempel würde jeden inkrementellen Build entwerten.
        let _ = import.set_modified(std::time::UNIX_EPOCH);
    }
    cmd.current_dir(file.parent().context("Missing project directory")?)
        .arg(file)
        .arg("-restore")
        .arg(if rebuild {
            "-target:Rebuild"
        } else {
            "-target:Build"
        })
        .arg(format!(
            "-property:CustomAfterMicrosoftCommonTargets={}",
            hook.display()
        ))
        .args(["-nologo", "-verbosity:minimal", "-nodeReuse:false"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    process::set_creation_flags(&mut cmd, process::CREATE_NO_WINDOW);
    let limits = Limits {
        timeout: Duration::from_secs(30 * 60),
        stdout: Keep::Tail(16 * 1024),
        stderr: Keep::Tail(16 * 1024),
    };
    let out = process::output(&mut cmd, limits)
        .map_err(|e| anyhow::anyhow!("{}: {e}", cmd.get_program().to_string_lossy()))?;
    if !out.status.success() {
        bail!(
            "MSBuild ({})\n{}\n{}",
            out.status,
            String::from_utf8_lossy(&out.stdout).trim(),
            String::from_utf8_lossy(&out.stderr).trim(),
        );
    }

    let mut targets = Vec::new();
    for entry in fs::read_dir(dir.path())? {
        let report = entry?.path();
        if report.extension().is_some_and(|ext| ext == "path") {
            let text = fs::read_to_string(report)?;
            let path = PathBuf::from(text.trim_start_matches('\u{feff}').trim_end());
            if path.is_absolute() && path.is_file() {
                targets.push(path);
            }
        }
    }
    targets.sort();
    targets.dedup();
    Ok(targets)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn fake_msbuild(script: &str) -> Command {
        let mut cmd = Command::new("sh");
        cmd.args(["-ec", script, "msbuild"]);
        cmd
    }

    #[test]
    fn filter_is_passed_verbatim_and_only_reported_outputs_are_returned() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Apps & Tools.slnf");
        for name in ["App 1.exe", "App 2.exe", "Excluded.exe"] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        let cmd = fake_msbuild(
            r#"
            test "$1" = "$PWD/Apps & Tools.slnf"
            test "$2" = "-restore"
            test "$3" = "-target:Rebuild"
            hook=${4#-property:CustomAfterMicrosoftCommonTargets=}
            test -s "$hook"
            test "$hook" -ot "$PWD/App 1.exe"
            out=${hook%/*}
            printf '\357\273\277%s\r\n' "$PWD/App 2.exe" > "$out/a.path"
            echo "$PWD/App 1.exe" > "$out/b.path"
            echo "$PWD/App 1.exe" > "$out/c.path"
            echo "$PWD/Missing.exe" > "$out/d.path"
            echo "Excluded.exe" > "$out/e.path"
            "#,
        );
        assert_eq!(
            build_with(cmd, &file, true).unwrap(),
            [dir.path().join("App 1.exe"), dir.path().join("App 2.exe")]
        );
    }

    #[test]
    fn build_failure_keeps_diagnostics_and_library_returns_no_executable() {
        let file = Path::new("Lib.csproj");
        let cmd = fake_msbuild(r#"test "$1" = "$PWD/Lib.csproj"; test "$3" = "-target:Build""#);
        assert!(build_with(cmd, file, false).unwrap().is_empty());
        let cmd = fake_msbuild("echo CS0123; echo 'build failed' >&2; exit 1");
        let err = build_with(cmd, file, false).unwrap_err().to_string();
        assert!(
            err.contains("CS0123") && err.contains("build failed"),
            "{err}"
        );
    }
}
