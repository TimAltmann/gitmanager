//! Bestehende .NET-Ausgaben finden und laufende Programme per Pfad zuordnen.
use super::Watch;
use std::collections::{BTreeMap, HashMap, HashSet};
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

/// Eigenschaften, die Name, Art oder Ordner der EXE bestimmen.
const OUTPUT_PROPERTIES: [&str; 15] = [
    "AssemblyName",
    "TargetName",
    "OutputType",
    "UseAppHost",
    "OutputPath",
    "BaseOutputPath",
    "OutDir",
    "ArtifactsPath",
    "UseArtifactsOutput",
    "TargetFramework",
    "TargetFrameworks",
    "RuntimeIdentifier",
    "RuntimeIdentifiers",
    "AppendTargetFrameworkToOutputPath",
    "AppendRuntimeIdentifierToOutputPath",
];

fn defines(doc: &roxmltree::Document<'_>, name: &'static str) -> bool {
    properties(doc, name).next().is_some()
}

/// Steht die Ausgabe allein in der Projektdatei? Bestimmen gemeinsame
/// Build-Dateien sie mit, kennt erst MSBuild den Pfad. Eine EXE im
/// Standardordner kann dann ein Überrest eines früheren Builds sein.
fn output_is_static(project: &Path, root: &Path, doc: &roxmltree::Document<'_>) -> bool {
    if [
        "TargetName",
        "BaseOutputPath",
        "OutDir",
        "ArtifactsPath",
        "UseArtifactsOutput",
    ]
    .iter()
    .any(|name| defines(doc, name))
    {
        return false;
    }
    let dirs: Vec<_> = project
        .ancestors()
        .skip(1)
        .take_while(|dir| key(dir).starts_with(root))
        .collect();
    let nearest = |name: &str| dirs.iter().map(|d| d.join(name)).find(|p| p.is_file());
    let mut imports = Vec::new();
    let mut dynamic = add_imports(project, doc, &mut imports);
    // MSBuild liest .props vor dem Projekt und .targets danach. Nur
    // Vorgaben aus .props kann das Projekt selbst überschreiben.
    let mut files: Vec<_> = imports.into_iter().map(|path| (path, false)).collect();
    files.extend(nearest("Directory.Build.targets").map(|path| (path, false)));
    files.extend(nearest("Directory.Build.props").map(|path| (path, true)));
    let mut checked_index = false;
    let mut seen = HashSet::new();
    loop {
        if dynamic && !checked_index {
            checked_index = true;
            let (Some(repo), mut versioned) = (dirs.last(), Vec::new()) else {
                return false;
            };
            if add_build_files(repo, &mut versioned).is_none() {
                return false;
            }
            // Directory.Build-Dateien gelten nur unterhalb ihres Ordners.
            versioned.retain(|path| {
                !path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("Directory."))
                    || path.parent().is_some_and(|dir| project.starts_with(dir))
            });
            files.extend(versioned.into_iter().map(|path| (path, false)));
        }
        let Some((path, before_project)) = files.pop() else {
            return true;
        };
        let Ok(path) = path.canonicalize() else {
            continue;
        };
        if !key(&path).starts_with(root) || !seen.insert(path.clone()) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            return false;
        };
        let Ok(shared) = roxmltree::Document::parse(text.trim_start_matches('\u{feff}')) else {
            return false;
        };
        if OUTPUT_PROPERTIES
            .iter()
            .any(|name| defines(&shared, name) && !(before_project && defines(doc, name)))
        {
            return false;
        }
        let mut nested = Vec::new();
        dynamic |= add_imports(&path, &shared, &mut nested);
        files.extend(nested.into_iter().map(|path| (path, before_project)));
    }
}

fn is_test_project(doc: &roxmltree::Document<'_>) -> bool {
    match properties(doc, "IsTestProject").last() {
        Some(value) => value.eq_ignore_ascii_case("true"),
        // Das Paket setzt OutputType=Exe und IsTestProject=true.
        None => doc
            .descendants()
            .filter(|n| n.has_tag_name("PackageReference"))
            .filter_map(|n| n.attribute("Include"))
            .any(|name| name.eq_ignore_ascii_case("Microsoft.NET.Test.Sdk")),
    }
}

fn discover_project(project: &Path, root: &Path, found: &mut Vec<PathBuf>) {
    let Ok(text) = std::fs::read_to_string(project) else {
        return;
    };
    let Ok(doc) = roxmltree::Document::parse(text.trim_start_matches('\u{feff}')) else {
        return;
    };
    let executable = match properties(&doc, "OutputType").next() {
        Some(kind) => kind.eq_ignore_ascii_case("Exe") || kind.eq_ignore_ascii_case("WinExe"),
        None => doc.root_element().attribute("Sdk") == Some("Microsoft.NET.Sdk.Web"),
    };
    if !executable
        || properties(&doc, "UseAppHost").any(|s| s.eq_ignore_ascii_case("false"))
        || is_test_project(&doc)
        || !output_is_static(project, root, &doc)
    {
        return;
    }
    let Some(name) = assembly(project, &doc) else {
        return;
    };
    let exe = format!("{name}.exe");
    let Some(base) = project.parent() else { return };
    let mut dirs = Vec::new();
    for path in properties(&doc, "OutputPath") {
        for configuration in ["Debug", "Release"] {
            let path = path.replace("$(Configuration)", configuration);
            // Andere Variablen kann nur MSBuild auflösen. Der Standardordner
            // enthält dann höchstens eine veraltete EXE.
            if path.contains('$') {
                return;
            }
            dirs.push(base.join(path.replace('\\', "/")));
        }
    }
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

/// Laufende Programme mit einer EXE unterhalb von `dir`.
pub(super) fn running_below(dir: &Path) -> Vec<PathBuf> {
    let Ok(dir) = dir.canonicalize() else {
        return vec![];
    };
    let dir = key(&dir);
    let mut found = process_images();
    found.retain(|exe| key(exe).starts_with(&dir));
    found.sort();
    found.dedup();
    found
}

pub(super) fn detect(targets: &[Watch]) -> HashMap<PathBuf, Vec<PathBuf>> {
    if targets.is_empty() {
        return HashMap::new();
    }
    detect_in(targets, process_images())
}

fn detect_in(targets: &[Watch], images: Vec<PathBuf>) -> HashMap<PathBuf, Vec<PathBuf>> {
    let images: BTreeMap<_, _> = images.into_iter().map(|p| (key(&p), p)).collect();
    let mut running = HashMap::new();
    for (repo, file, known) in targets {
        let matching = |paths: &mut dyn Iterator<Item = &PathBuf>| {
            let mut found: Vec<_> = paths.filter_map(|p| images.get(&key(p))).cloned().collect();
            found.sort();
            found.dedup();
            found
        };
        let mut found = matching(&mut known.iter().chain(std::iter::once(file)));
        // Nur wenn noch keine Ausgaben bekannt sind, die gleichen
        // Projekt-, Framework- und Runtime-Pfade wie für „Start“ prüfen.
        if found.is_empty() && known.is_empty() && super::supported(file) {
            let root = key(repo);
            if images.keys().any(|p| {
                p.starts_with(&root) && p.extension().is_some_and(|s| s.eq_ignore_ascii_case("exe"))
            }) {
                found = matching(&mut discover(repo, file).iter());
            }
        }
        if !found.is_empty() {
            running.insert(file.clone(), found);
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

// Importe der installierten Werkzeuge liegen außerhalb des Repos.
const TOOL_IMPORTS: [&str; 5] = [
    "$(MSBuildToolsPath",
    "$(MSBuildExtensionsPath",
    "$(MSBuildBinPath",
    "$(MSBuildFrameworkToolsPath",
    "$(VSToolsPath",
];

/// Liefert true, wenn für einen Import erst MSBuild den Pfad auflösen kann.
fn add_imports(path: &Path, doc: &roxmltree::Document<'_>, inputs: &mut Vec<PathBuf>) -> bool {
    let mut dynamic = false;
    for name in doc
        .descendants()
        .filter(|node| node.tag_name().name() == "Import")
        .filter_map(|node| node.attribute("Project"))
        .filter(|name| !TOOL_IMPORTS.iter().any(|tool| name.starts_with(tool)))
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

/// Stand der Dateien, aus denen MSBuild die Ausgaben ableitet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SelectionKey {
    /// Auswahl und Projektdateien, die ein Build normalerweise nicht ändert.
    projects: u64,
    /// Importierte Dateien. Ein Build kann sie selbst erzeugen.
    imports: u64,
}

impl SelectionKey {
    pub fn same_projects(&self, other: &Self) -> bool {
        self.projects == other.projects
    }
}

/// MSBuild kann Ausgaben außerhalb von bin melden. Auch ein geänderter
/// Import kann AssemblyName oder OutputPath der Auswahl ändern.
pub(crate) fn selection_key(repo: &Path, file: &Path) -> Option<SelectionKey> {
    use std::hash::{DefaultHasher, Hash, Hasher};

    let repo = repo.canonicalize().ok()?;
    let root = key(&repo);
    let file = file.canonicalize().ok()?;
    if !key(&file).starts_with(&root) {
        return None;
    }
    let mut hash = DefaultHasher::new();
    let mut import_hash = DefaultHasher::new();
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
    let projects: HashSet<_> = inputs.iter().cloned().collect();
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
        let hash = if projects.contains(&path) {
            &mut hash
        } else {
            &mut import_hash
        };
        path.hash(hash);
        let contents = std::fs::read(&path).ok()?;
        contents.hash(hash);
        let dynamic = std::str::from_utf8(&contents)
            .ok()
            .and_then(|text| roxmltree::Document::parse(text.trim_start_matches('\u{feff}')).ok())
            .is_none_or(|doc| add_imports(&path, &doc, &mut inputs));
        if dynamic && !checked_index {
            add_build_files(&repo, &mut inputs)?;
            checked_index = true;
        }
    }
    Some(SelectionKey {
        projects: hash.finish(),
        imports: import_hash.finish(),
    })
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
            // MSBuild baut nur Projekte, die auch in der Solution stehen.
            let extension = path.extension()?;
            if !["sln", "slnx"]
                .iter()
                .any(|s| extension.eq_ignore_ascii_case(s))
            {
                return None;
            }
            let text = std::fs::read_to_string(&path).ok()?;
            let included: HashSet<_> = solution_projects(&path, &text)?
                .iter()
                .map(|project| key(project))
                .collect();
            solution["projects"]
                .as_array()?
                .iter()
                .filter_map(|v| v.as_str())
                .map(|project| join(folder, project))
                .filter(|project| included.contains(&key(project)))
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

    const SHOP_SLN: &str = r#"Project("{abc}") = "Shop", "Shop\Shop.csproj", "{def}""#;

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
            write(&root, "App.sln", SHOP_SLN);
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
    fn filter_only_offers_projects_of_an_existing_solution() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let filter = write(
            root,
            "Only.slnf",
            r#"{"solution":{"path":"App.sln","projects":["Shop\\Shop.csproj"]}}"#,
        );
        write(root, "Shop/Shop.csproj", EXE);
        let exe = write(root, "Shop/bin/Debug/Shop.exe", "");
        assert!(discover(root, &filter).is_empty(), "missing solution");
        assert!(selection_key(root, &filter).is_none());
        let solution = write(root, "App.sln", "");
        assert!(discover(root, &filter).is_empty(), "project not included");
        fs::write(&solution, SHOP_SLN).unwrap();
        assert_eq!(discover(root, &filter), [exe]);
        assert!(selection_key(root, &filter).is_some());
    }

    const EXE: &str =
        "<Project><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup></Project>";

    #[test]
    fn dynamic_output_path_never_falls_back_to_an_old_default_output() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "bin/Debug/App.exe", "old");
        let current = write(root, "artifacts/Debug/App.exe", "");
        let configure = |path: &str| {
            write(
                root,
                "App.csproj",
                &EXE.replace(
                    "</PropertyGroup>",
                    &format!("<OutputPath>{path}</OutputPath></PropertyGroup>"),
                ),
            )
        };
        let file = configure(r"artifacts\$(Configuration)\");
        assert_eq!(discover(root, &file), [current]);
        let file = configure(r"$(Artifacts)\$(Configuration)\");
        assert!(discover(root, &file).is_empty());
    }

    #[test]
    fn output_properties_in_shared_build_files_require_a_build() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let project = "src/App.csproj";
        let file = write(root, project, EXE);
        let exe = write(root, "src/bin/Debug/App.exe", "");
        let shared = |property: &str| {
            format!("<Project><PropertyGroup><{property}>x</{property}></PropertyGroup></Project>")
        };
        for name in ["Directory.Build.props", "src/Directory.Build.targets"] {
            for property in ["AssemblyName", "OutDir", "UseArtifactsOutput"] {
                let path = write(root, name, &shared(property));
                assert!(discover(root, &file).is_empty(), "{property} in {name}");
                fs::remove_file(path).unwrap();
            }
            let path = write(root, name, &shared("Version"));
            assert_eq!(discover(root, &file), std::slice::from_ref(&exe), "{name}");
            fs::remove_file(path).unwrap();
        }
        // Das Projekt überschreibt vorher importierte Vorgaben,
        // später importierte .targets überschreiben dagegen das Projekt.
        write(
            root,
            project,
            &EXE.replace(
                "</PropertyGroup>",
                "<AssemblyName>App</AssemblyName></PropertyGroup>",
            ),
        );
        let path = write(root, "Directory.Build.props", &shared("AssemblyName"));
        assert_eq!(discover(root, &file), std::slice::from_ref(&exe));
        fs::remove_file(path).unwrap();
        write(root, "Directory.Build.targets", &shared("AssemblyName"));
        assert!(discover(root, &file).is_empty());
    }

    #[test]
    fn output_properties_in_imported_files_require_a_build() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let import = |name: &str| {
            write(
                root,
                "App.csproj",
                &EXE.replace(
                    "<Project>",
                    &format!(r#"<Project><Import Project="{name}"/>"#),
                ),
            )
        };
        let exe = write(root, "bin/Debug/App.exe", "");
        write(
            root,
            "custom.props",
            "<Project><PropertyGroup><OutputPath>out</OutputPath></PropertyGroup></Project>",
        );
        assert!(discover(root, &import("custom.props")).is_empty());
        // Importe der installierten Werkzeuge liegen nicht im Repo.
        let file = import(r"$(MSBuildToolsPath)\Microsoft.CSharp.targets");
        assert_eq!(discover(root, &file), [exe]);
    }

    #[test]
    fn test_projects_are_not_offered_as_programs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let exe = write(root, "bin/Debug/App.exe", "");
        for (extra, offered) in [
            (
                "<PropertyGroup><IsTestProject>true</IsTestProject></PropertyGroup>",
                false,
            ),
            (
                r#"<ItemGroup><PackageReference Include="Microsoft.NET.Test.Sdk"/></ItemGroup>"#,
                false,
            ),
            (
                r#"<PropertyGroup><IsTestProject>false</IsTestProject></PropertyGroup>
                <ItemGroup><PackageReference Include="Microsoft.NET.Test.Sdk"/></ItemGroup>"#,
                true,
            ),
            (
                r#"<ItemGroup><PackageReference Include="Serilog"/></ItemGroup>"#,
                true,
            ),
        ] {
            let file = write(
                root,
                "App.csproj",
                &EXE.replace("</Project>", &format!("{extra}</Project>")),
            );
            let expected = if offered {
                std::slice::from_ref(&exe)
            } else {
                &[]
            };
            assert_eq!(discover(root, &file), expected, "{extra}");
        }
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
                Some(&vec![exe.clone()])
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
            HashMap::from([(solution.clone(), vec![exe])])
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
        write(
            root,
            "Shop.sln",
            r#"Project("{abc}") = "Shop", "src\Shop\Shop.csproj", "{def}""#,
        );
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
            Some(&vec![exe.clone()])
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
                Some(&vec![exe.clone()])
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
        assert_eq!(detect(&targets).get(&selected), Some(&vec![exe]));
    }
}
