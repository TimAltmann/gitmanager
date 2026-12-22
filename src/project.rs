//! Bauen und Starten der in einer Repo-Karte ausgewählten Solution.
use std::path::{Path, PathBuf};

mod build;
mod running;

pub(crate) use running::{key as path_key, selection_key};

pub type Watch = (PathBuf, PathBuf, Vec<PathBuf>);

pub fn detect(targets: &[Watch]) -> std::collections::HashMap<PathBuf, PathBuf> {
    running::detect(targets)
}

pub fn compile(file: &Path, rebuild: bool) -> anyhow::Result<Vec<PathBuf>> {
    build::build(file, rebuild)
}

pub fn discover(repo: &Path, file: &Path) -> Vec<PathBuf> {
    running::discover(repo, file)
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum Action {
    Build,
    Rebuild,
    Start,
}

#[derive(Debug, Default)]
pub struct Status {
    /// Vorhandene Programme für „Start“, im Hintergrund überprüft.
    pub available: Vec<PathBuf>,
    pub building: Option<Action>,
    pub running: Option<PathBuf>,
    pub last: Option<Result<usize, String>>,
}

pub fn supported(file: &Path) -> bool {
    file.extension().is_some_and(|ext| {
        ["sln", "slnf", "slnx", "csproj", "vbproj", "fsproj"]
            .iter()
            .any(|supported| ext.eq_ignore_ascii_case(supported))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_build_selected_dotnet_files() {
        for file in [
            "Shop.SLNF",
            "x.sln",
            "x.slnx",
            "x.csproj",
            "x.vbproj",
            "x.fsproj",
        ] {
            assert!(supported(Path::new(file)), "{file}");
        }
        for file in ["a.slnf.bak", "README", "package.json", "x.exe"] {
            assert!(!supported(Path::new(file)));
        }
    }
}
