//! Bestehende .NET-Ausgaben finden und laufende Programme per Pfad zuordnen.
use super::Watch;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Vor dem ersten Build nur statisch zuordenbare Ausgaben im Worktree anbieten.
pub(super) fn discover(repo: &Path, file: &Path) -> Vec<PathBuf> {
    let (Ok(root), Ok(file)) = (repo.canonicalize(), file.canonicalize()) else {
        return vec![];
    };
    let root = key(&root);
    if !super::supported(&file) || !key(&file).starts_with(&root) {
        return vec![];
    }
    let Some(mut projects) = projects(&file) else {
        return vec![];
    };
    projects.sort();
    projects.dedup();
    let mut found = Vec::new();
    for project in projects
        .iter()
        .filter(|p| is_project(p) && key(p).starts_with(&root))
    {
        let Ok(project) = project.canonicalize() else {
            continue;
        };
        if key(&project).starts_with(&root) {
            discover_project(&project, &root, &mut found);
        }
    }
    found.sort();
    found.dedup();
    found
}

fn properties<'a>(
    doc: &'a roxmltree::Document<'_>,
    name: &'static str,
) -> impl Iterator<Item = &'a str> {
    doc.descendants()
        .filter(move |n| n.tag_name().name().eq_ignore_ascii_case(name))
        .filter_map(|n| n.text())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn assembly<'a>(project: &'a Path, doc: &'a roxmltree::Document<'_>) -> Option<&'a str> {
    properties(doc, "AssemblyName")
        .next()
        .or_else(|| project.file_stem()?.to_str())
        .filter(|s| !s.contains(['/', '\\', ':', '$']))
}

fn discover_project(project: &Path, root: &Path, found: &mut Vec<PathBuf>) {
    let Ok(text) = std::fs::read_to_string(project) else {
        return;
    };
    let Ok(doc) = roxmltree::Document::parse(&text) else {
        return;
    };
    let executable = match properties(&doc, "OutputType").next() {
        Some(kind) => kind.eq_ignore_ascii_case("Exe") || kind.eq_ignore_ascii_case("WinExe"),
        None => doc.root_element().attribute("Sdk") == Some("Microsoft.NET.Sdk.Web"),
    };
    if !executable || properties(&doc, "UseAppHost").any(|s| s.eq_ignore_ascii_case("false")) {
        return;
    }
    let Some(name) = assembly(project, &doc) else {
        return;
    };
    let exe = format!("{name}.exe");
    let Some(base) = project.parent() else { return };
    let mut dirs: Vec<_> = properties(&doc, "OutputPath")
        .filter(|s| !s.contains('$'))
        .map(|s| base.join(s.replace('\\', "/")))
        .collect();
    if dirs.is_empty() {
        dirs.extend([base.join("bin/Debug"), base.join("bin/Release")]);
    }
    dirs.retain(|d| key(d).starts_with(root) && d.is_dir());
    // Nur benannte Zielverzeichnisse prüfen. Ein bin-Ordner kann Tausende
    // fremde DLLs, Tools und Kopien früherer Veröffentlichungen enthalten.
    for (flag, single, multiple) in [
        (
            "AppendTargetFrameworkToOutputPath",
            "TargetFramework",
            "TargetFrameworks",
        ),
        (
            "AppendRuntimeIdentifierToOutputPath",
            "RuntimeIdentifier",
            "RuntimeIdentifiers",
        ),
    ] {
        if properties(&doc, flag)
            .last()
            .is_some_and(|s| s.eq_ignore_ascii_case("false"))
        {
            continue;
        }
        let explicit = properties(&doc, single).next().is_some();
        let field = if explicit { single } else { multiple };
        let values: Vec<_> = properties(&doc, field)
            .flat_map(|s| s.split(';'))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if values.is_empty() {
            continue;
        }
        // RuntimeIdentifiers listet mögliche Restore-Ziele. Erst ein
        // konkreter RuntimeIdentifier macht den Unterordner verpflichtend.
        let parents = std::mem::take(&mut dirs);
        for value in values {
            if matches!(value, "." | "..") || value.contains(['/', '\\', ':', '$']) {
                continue;
            }
            dirs.extend(
                parents
                    .iter()
                    .map(|dir| dir.join(value))
                    .filter(|dir| dir.is_dir()),
            );
        }
        if field == "RuntimeIdentifiers" {
            dirs.extend(parents);
        }
    }
    for path in dirs
        .iter()
        .map(|dir| dir.join(&exe))
        .filter(|path| path.is_file())
    {
        let Ok(actual) = path.canonicalize() else {
            continue;
        };
        let actual_key = key(&actual);
        if actual_key.starts_with(root) && actual_key == key(&path) {
            found.push(crate::git::strip_verbatim(&actual));
        }
    }
}

pub(super) fn detect(targets: &[Watch]) -> HashMap<PathBuf, PathBuf> {
    if targets.is_empty() {
        return HashMap::new();
    }
    detect_in(targets, process_images())
}

fn detect_in(targets: &[Watch], images: Vec<PathBuf>) -> HashMap<PathBuf, PathBuf> {
    let images: BTreeMap<_, _> = images.into_iter().map(|p| (key(&p), p)).collect();
    let mut running = HashMap::new();
    for (repo, file, known) in targets {
        let exact = known
            .iter()
            .chain(std::iter::once(file))
            .find_map(|p| images.get(&key(p)));
        let found = exact.or_else(|| {
            // Nur wenn noch keine Ausgaben bekannt sind, die gleichen
            // Projekt-, Framework- und Runtime-Pfade wie für „Start“ prüfen.
            if !known.is_empty() || !super::supported(file) {
                return None;
            }
            let root = key(repo);
            if !images.keys().any(|p| {
                p.starts_with(&root) && p.extension().is_some_and(|s| s.eq_ignore_ascii_case("exe"))
            }) {
                return None;
            }
            discover(repo, file)
                .iter()
                .find_map(|p| images.get(&key(p)))
        });
        if let Some(exe) = found {
            running.insert(file.clone(), exe.clone());
        }
    }
    running
}

// Keine Dateisystemabfrage pro Prozess. Solution-Verweise können „..“ enthalten.
pub(crate) fn key(path: &Path) -> PathBuf {
    #[cfg(windows)]
    let path = PathBuf::from(
        crate::git::strip_verbatim(path)
            .to_string_lossy()
            .to_lowercase(),
    );
    let mut result = PathBuf::new();
    for part in path.components() {
        if part == std::path::Component::ParentDir {
            result.pop();
        } else {
            result.push(part);
        }
    }
    result
}

fn is_project(file: &Path) -> bool {
    file.extension().is_some_and(|ext| {
        ["csproj", "vbproj", "fsproj"]
            .iter()
            .any(|s| ext.eq_ignore_ascii_case(s))
    })
}

// Bei dynamischen Importpfaden konservativ die versionierten Build-Dateien
// einbeziehen. Der Index liefert die Namen ohne rekursiven Verzeichnisscan.
fn add_build_files(repo: &Path, inputs: &mut Vec<PathBuf>) -> Option<()> {
    let git = match git2::Repository::open(crate::git::strip_verbatim(repo)) {
        Ok(git) => git,
        Err(e) if e.code() == git2::ErrorCode::NotFound => return Some(()),
        Err(_) => return None,
    };
    let spec = git2::Pathspec::new(["*.props", "*.targets"]).ok()?;
    let files = spec
        .match_index(&git.index().ok()?, git2::PathspecFlags::IGNORE_CASE)
        .ok()?;
    for path in files.entries() {
        inputs.push(repo.join(std::str::from_utf8(path).ok()?));
    }
    Some(())
}

/// Liefert true, wenn für einen Import erst MSBuild den Pfad auflösen kann.
fn add_imports(path: &Path, contents: &[u8], inputs: &mut Vec<PathBuf>) -> bool {
    let Ok(text) = std::str::from_utf8(contents) else {
        return true;
    };
    let Ok(doc) = roxmltree::Document::parse(text) else {
        return true;
    };
    let mut dynamic = false;
    for name in doc
        .descendants()
        .filter(|node| node.has_tag_name("Import"))
        .filter_map(|node| node.attribute("Project"))
    {
        let name = name
            .strip_prefix("$(MSBuildThisFileDirectory)")
            .unwrap_or(name);
        if name.contains(['$', '*', '?']) {
            dynamic = true;
        } else {
            inputs.push(path.with_file_name(name.replace('\\', "/")));
        }
    }
    dynamic
}

/// MSBuild kann Ausgaben außerhalb von bin melden. Auch ein geänderter
/// Import kann AssemblyName oder OutputPath der Auswahl ändern.
pub(crate) fn selection_key(repo: &Path, file: &Path) -> Option<u64> {
    use std::collections::HashSet;
    use std::hash::{DefaultHasher, Hash, Hasher};

    let repo = repo.canonicalize().ok()?;
    let root = key(&repo);
    let file = file.canonicalize().ok()?;
    if !key(&file).starts_with(&root) {
        return None;
    }
    let mut hash = DefaultHasher::new();
    let mut inputs = if is_project(&file) {
        vec![file]
    } else {
        let contents = std::fs::read_to_string(&file).ok()?;
        contents.hash(&mut hash);
        solution_projects(&file, &contents)?
    };
    inputs.retain(|p| is_project(p) && key(p).starts_with(&root));

    // Auch neu angelegte oder entfernte Directory.Build-Dateien beachten.
    let mut dirs = HashSet::new();
    for project in &mut inputs {
        *project = project.canonicalize().ok()?;
        for dir in project.parent()?.ancestors() {
            if !key(dir).starts_with(&root) || !dirs.insert(dir.to_owned()) {
                break;
            }
        }
    }
    for dir in dirs {
        inputs.push(dir.join("Directory.Build.props"));
        inputs.push(dir.join("Directory.Build.targets"));
    }
    inputs.sort();

    // Lokale Imports transitiv lesen, ohne MSBuild während eines Polls
    // auszuführen. Ein Import kann über mehrere Projekte erreichbar sein.
    let mut seen = HashSet::new();
    let mut checked_index = false;
    while let Some(path) = inputs.pop() {
        if !key(&path).starts_with(&root) {
            continue;
        }
        let path = match path.canonicalize() {
            Ok(path) => path,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        };
        if !key(&path).starts_with(&root) || !seen.insert(path.clone()) {
            continue;
        }
        if !path.is_file() {
            return None;
        }
        path.hash(&mut hash);
        let contents = std::fs::read(&path).ok()?;
        contents.hash(&mut hash);
        if add_imports(&path, &contents, &mut inputs) && !checked_index {
            add_build_files(&repo, &mut inputs)?;
            checked_index = true;
        }
    }
    Some(hash.finish())
}

pub(super) fn projects(file: &Path) -> Option<Vec<PathBuf>> {
    if is_project(file) {
        return Some(vec![file.to_owned()]);
    }
    let text = std::fs::read_to_string(file).ok()?;
    solution_projects(file, &text)
}

fn solution_projects(file: &Path, text: &str) -> Option<Vec<PathBuf>> {
    let base = file.parent()?;
    let text = text.trim_start_matches('\u{feff}');
    let join = |root: &Path, path: &str| root.join(path.replace('\\', "/"));
    let paths = match file.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "sln" => text
            .lines()
            .filter_map(|line| {
                line.trim_start()
                    .strip_prefix("Project(")?
                    .split('"')
                    .nth(5)
            })
            .map(|path| join(base, path))
            .collect(),
        "slnx" => roxmltree::Document::parse(text)
            .ok()?
            .descendants()
            .filter(|node| node.tag_name().name() == "Project")
            .filter_map(|node| node.attribute("Path"))
            .map(|path| join(base, path))
            .collect(),
        "slnf" => {
            let filter: serde_json::Value = serde_json::from_str(text).ok()?;
            let solution = &filter["solution"];
            let path = join(base, solution["path"].as_str()?);
            let folder = path.parent()?;
            solution["projects"]
                .as_array()?
                .iter()
                .filter_map(|v| v.as_str())
                .map(|project| join(folder, project))
                .collect()
        }
        _ => return None,
    };
    Some(paths)
}

#[cfg(windows)]
fn process_images() -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let mut images = Vec::new();
    let mut path = vec![0u16; 32768];
    // SAFETY: Snapshot und Prozesshandles werden geprüft und geschlossen.
    // Die Größe des UTF-16-Puffers wird vor jeder Abfrage neu gesetzt.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return images;
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snap, &mut entry);
        while ok != 0 {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID);
            if !handle.is_null() {
                let mut len = path.len() as u32;
                let read = QueryFullProcessImageNameW(
                    handle,
                    PROCESS_NAME_WIN32,
                    path.as_mut_ptr(),
                    &mut len,
                );
                CloseHandle(handle);
                if read != 0 {
                    images.push(std::ffi::OsString::from_wide(&path[..len as usize]).into());
                }
            }
            ok = Process32NextW(snap, &mut entry);
        }
        CloseHandle(snap);
    }
    images
}

#[cfg(target_os = "linux")]
fn process_images() -> Vec<PathBuf> {
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            entry.file_name().to_str()?.parse::<u32>().ok()?;
            std::fs::read_link(entry.path().join("exe")).ok()
        })
        .collect()
}

#[cfg(not(any(windows, target_os = "linux")))]
fn process_images() -> Vec<PathBuf> {
    vec![]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn project(root: &Path) {
        let project = root.join("src/Shop/Shop.csproj");
        fs::create_dir_all(project.parent().unwrap()).unwrap();
        fs::write(
            &project,
            "<Project><PropertyGroup><OutputType>Exe</OutputType>
            <AssemblyName>Shop.UI</AssemblyName><TargetFramework>net8.0</TargetFramework>
        </PropertyGroup></Project>",
        )
        .unwrap();
        write(root, "src/Shop/bin/Debug/net8.0/Shop.UI.exe", "");
    }

    fn write(root: &Path, relative: &str, content: &str) -> PathBuf {
        let file = root.join(relative);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, content).unwrap();
        file
    }

    #[test]
    fn discover_is_scoped_to_filter_and_worktree_and_drops_deleted_outputs() {
        let dir = tempfile::tempdir().unwrap();
        let [(first, filter, exe), (second, other, expected)] = ["repo", "repo-other"].map(|name| {
            let root = dir.path().join(name);
            let filter = write(
                &root,
                "filters/Only.slnf",
                r#"{"solution":{"path":"..\\App.sln","projects":["Shop\\Shop.csproj","Shop\\Shop.csproj"]}}"#,
            );
            write(&root, "Shop/Shop.csproj", "<Project><PropertyGroup>
                <OutputType>WinExe</OutputType>
                <AssemblyName>Shop.UI</AssemblyName>
                <TargetFrameworks>net8.0;net9.0</TargetFrameworks>
                <RuntimeIdentifier>win-x64</RuntimeIdentifier>
            </PropertyGroup></Project>");
            write(&root, "Shop/bin/Debug/net8.0/win-x64/Helper.exe", "");
            write(&root, "Shop/bin/Debug/net8.0/win-x64/Shop.exe", "");
            write(&root, "Shop/bin/Debug/backup/Shop.UI.exe", "");
            write(&root, "Shop/bin/Debug/net7.0/Shop.UI.exe", "");
            write(
                &root,
                "Other/Other.csproj",
                r#"<Project Sdk="Microsoft.NET.Sdk.Web"/>"#,
            );
            write(&root, "Other/bin/Debug/Other.exe", "");
            let exe = write(&root, "Shop/bin/Debug/net8.0/win-x64/Shop.UI.exe", "");
            assert_eq!(discover(&root, &filter), std::slice::from_ref(&exe));
            (root, filter, exe)
        });
        fs::remove_file(exe).unwrap();
        assert!(discover(&first, &filter).is_empty());
        assert_eq!(discover(&second, &other), [expected]);
        assert!(discover(&first, &other).is_empty());
    }

    #[test]
    fn discover_only_uses_the_configured_sdk_output_directories() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let configure = |props: &str| {
            write(
                root,
                "App.csproj",
                &format!(
                    r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup>
                <OutputType>Exe</OutputType>
                <TargetFramework>net8.0</TargetFramework>
                {props}
            </PropertyGroup></Project>"#
                ),
            )
        };
        let flat = write(root, "bin/Debug/App.exe", "");
        assert!(discover(root, &configure("")).is_empty());
        let framework = write(root, "bin/Debug/net8.0/App.exe", "");
        let runtime = write(root, "bin/Debug/win-x64/App.exe", "");
        let both = write(root, "bin/Debug/net8.0/win-x64/App.exe", "");
        let rid = "<RuntimeIdentifier>win-x64</RuntimeIdentifier>";
        let no_rid =
            "<AppendRuntimeIdentifierToOutputPath>false</AppendRuntimeIdentifierToOutputPath>";
        let no_tfm = "<AppendTargetFrameworkToOutputPath>False</AppendTargetFrameworkToOutputPath>";
        for (props, expected) in [
            (rid.to_owned(), both),
            (format!("{rid}{no_rid}"), framework),
            (format!("{rid}{no_tfm}"), runtime),
            (format!("{rid}{no_tfm}{no_rid}"), flat),
        ] {
            assert_eq!(discover(root, &configure(&props)), [expected], "{props}");
        }
    }

    #[test]
    fn discover_handles_classic_output_paths_and_web_default_but_skips_libraries() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let selected = write(
            root,
            "Apps.slnx",
            r#"<Solution><Project Path="Classic.vbproj"/><Project Path="Site.csproj"/><Project Path="Library.fsproj"/></Solution>"#,
        );
        write(
            root,
            "Classic.vbproj",
            r#"<Project xmlns="http://schemas.microsoft.com/developer/msbuild/2003">
                <PropertyGroup><OutputType>Exe</OutputType></PropertyGroup>
                <PropertyGroup Condition="'$(Configuration)' == 'Debug'">
                    <OutputPath>artifacts\Debug\</OutputPath>
                </PropertyGroup>
            </Project>"#,
        );
        write(
            root,
            "Site.csproj",
            r#"<Project Sdk="Microsoft.NET.Sdk.Web"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
        );
        write(
            root,
            "Library.fsproj",
            "<Project><PropertyGroup><OutputType>Library</OutputType></PropertyGroup></Project>",
        );
        let classic = write(root, "artifacts/Debug/Classic.exe", "");
        let site = write(root, "bin/Release/net8.0/Site.exe", "");
        write(root, "bin/Debug/Library.exe", "");
        assert_eq!(discover(root, &selected), [classic, site]);
        fs::remove_file(&selected).unwrap();
        assert!(discover(root, &selected).is_empty());
    }

    #[test]
    fn discover_rejects_output_paths_outside_the_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let file = write(
            root,
            "repo/App.csproj",
            "<Project><PropertyGroup>
            <OutputType>Exe</OutputType>
            <OutputPath>../other</OutputPath>
        </PropertyGroup></Project>",
        );
        write(root, "other/App.exe", "");
        assert!(discover(&root.join("repo"), &file).is_empty());
    }

    #[test]
    fn discover_accepts_projects_next_to_the_solution_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let file = write(
            root,
            "solutions/App.sln",
            r#"Project("{abc}") = "App", "..\app\App.csproj", "{def}""#,
        );
        write(
            root,
            "app/App.csproj",
            "<Project><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup></Project>",
        );
        let exe = write(root, "app/bin/Debug/App.exe", "");
        assert_eq!(discover(root, &file), [exe]);
    }

    #[cfg(unix)]
    #[test]
    fn discover_rejects_symlinked_outputs_in_another_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let file = write(
            &root,
            "App.csproj",
            "<Project><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup></Project>",
        );
        write(dir.path(), "other/bin/Debug/App.exe", "");
        std::os::unix::fs::symlink(dir.path().join("other/bin"), root.join("bin")).unwrap();
        assert!(discover(&root, &file).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn discover_handles_verbatim_worktree_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let project = write(
            root,
            "App.csproj",
            "<Project><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup></Project>",
        );
        let exe = write(root, "bin/Debug/App.exe", "").canonicalize().unwrap();
        let expected = [crate::git::strip_verbatim(&exe)];
        assert_eq!(discover(&root.canonicalize().unwrap(), &project), expected);
        assert_eq!(discover(root, &project.canonicalize().unwrap()), expected);
    }

    #[test]
    fn process_matches_only_selected_output_directories_and_frameworks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let file = write(
            root,
            "App.csproj",
            "<Project><PropertyGroup><OutputType>Exe</OutputType>
              <OutputPath>bin/custom</OutputPath><TargetFramework>net9.0</TargetFramework>
            </PropertyGroup></Project>",
        );
        let exe = write(root, "bin/custom/net9.0/App.exe", "");
        for known in [vec![], vec![exe.clone()]] {
            let targets = [(root.to_owned(), file.clone(), known)];
            for other in [
                "bin/backup/App.exe",
                "bin/Debug/net9.0/App.exe",
                "bin/custom/net8.0/App.exe",
            ] {
                let path = write(root, other, "");
                assert!(detect_in(&targets, vec![path]).is_empty(), "{other}");
            }
            assert_eq!(
                detect_in(&targets, vec![exe.clone()]).get(&file),
                Some(&exe)
            );
        }
    }

    #[test]
    fn selection_includes_directory_build_files_and_nested_imports() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let project = write(
            root,
            "src/App.csproj",
            r#"<Project><Import Project="../custom.props"/></Project>"#,
        );
        let solution = write(
            root,
            "App.slnx",
            r#"<Solution><Project Path="src/App.csproj"/></Solution>"#,
        );
        write(
            root,
            "custom.props",
            r#"<Project><Import Project="nested.targets"/></Project>"#,
        );
        let keys = || [&project, &solution].map(|file| selection_key(root, file).unwrap());
        for name in [
            "Directory.Build.props",
            "src/Directory.Build.targets",
            "nested.targets",
        ] {
            let before = keys();
            let path = write(root, name, "<Project/>");
            let created = keys();
            write(root, name, "<Project><PropertyGroup><AssemblyName>Other</AssemblyName></PropertyGroup></Project>");
            let changed = keys();
            for i in 0..2 {
                assert_ne!(before[i], created[i], "created {name}");
                assert_ne!(created[i], changed[i], "changed {name}");
            }
            fs::remove_file(path).unwrap();
            assert_eq!(keys(), before);
        }
    }

    #[test]
    fn selection_includes_versioned_build_files_for_dynamic_imports() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let repo = git2::Repository::init(root).unwrap();
        let project = write(
            root,
            "App.csproj",
            r#"<Project><PropertyGroup><Settings>build</Settings></PropertyGroup>
               <Import Project="$(Settings)/*.props"/></Project>"#,
        );
        let path = "build/outputs.props";
        write(root, path, "<Project/>");
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(path)).unwrap();
        index.write().unwrap();
        let before = selection_key(root, &project).unwrap();
        write(
            root,
            path,
            "<Project><PropertyGroup><OutputPath>other</OutputPath></PropertyGroup></Project>",
        );
        assert_ne!(before, selection_key(root, &project).unwrap());
    }

    #[test]
    fn same_solution_and_exe_in_two_worktrees_only_marks_the_running_one() {
        let dir = tempfile::tempdir().unwrap();
        let mut targets = Vec::new();
        for name in ["app", "app-2"] {
            let root = dir.path().join(name);
            project(&root);
            let solution = root.join("Shop.sln");
            fs::write(
                &solution,
                r#"Project("{abc}") = "Shop", "src\Shop\Shop.csproj", "{def}""#,
            )
            .unwrap();
            targets.push((root, solution, vec![]));
        }
        let (root, solution, _) = &targets[1];
        let exe = root.join("src/Shop/bin/Debug/net8.0/Shop.UI.exe");
        assert_eq!(
            detect_in(&targets, vec![exe.clone()]),
            HashMap::from([(solution.clone(), exe)])
        );
        for wrong in [
            "src/Shop/bin/Shop.exe",
            "src/Shop/obj/Shop.UI.exe",
            "other/bin/Shop.UI.exe",
        ] {
            assert!(detect_in(&targets, vec![root.join(wrong)]).is_empty());
        }
    }

    #[test]
    fn filter_paths_are_relative_to_the_solution_and_exclude_other_projects() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        project(root);
        fs::create_dir(root.join("filters")).unwrap();
        let filter = root.join("filters/Only.slnf");
        fs::write(
            &filter,
            r#"{"solution":{"path":"..\\Shop.sln","projects":["src\\Shop\\Shop.csproj"]}}"#,
        )
        .unwrap();
        let targets = [(root.to_owned(), filter.clone(), vec![])];
        let exe = root.join("src/Shop/bin/Debug/net8.0/Shop.UI.exe");
        assert_eq!(
            detect_in(&targets, vec![exe.clone()]).get(&filter),
            Some(&exe)
        );
        fs::write(
            &filter,
            r#"{"solution":{"path":"..\\Shop.sln","projects":["Other.csproj"]}}"#,
        )
        .unwrap();
        assert!(detect_in(&targets, vec![exe]).is_empty());
    }

    #[test]
    fn slnx_and_direct_projects_use_the_project_stem_by_default() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let file = root.join("Code.slnx");
        let project = root.join("Demo.App.fsproj");
        fs::write(&file, r#"<Solution><Folder Name="/App/"><Project Path="Demo.App.fsproj"/></Folder></Solution>"#).unwrap();
        fs::write(
            &project,
            "<Project><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup></Project>",
        )
        .unwrap();
        let exe = write(root, "bin/Release/Demo.App.exe", "");
        for selected in [file, project, exe.clone()] {
            let targets = [(root.to_owned(), selected.clone(), vec![])];
            assert_eq!(
                detect_in(&targets, vec![exe.clone()]).get(&selected),
                Some(&exe)
            );
        }
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn known_output_matches_the_actual_process_outside_the_repository() {
        let dir = tempfile::tempdir().unwrap();
        let exe = std::env::current_exe().unwrap();
        let selected = dir.path().join("Custom.vbproj");
        let targets = [(dir.path().to_owned(), selected.clone(), vec![exe.clone()])];
        assert_eq!(detect(&targets).get(&selected), Some(&exe));
    }
}
