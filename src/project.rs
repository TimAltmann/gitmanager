//! Bauen und Starten der in einer Repo-Karte ausgewählten Solution.
use std::path::{Path, PathBuf};

mod build;
mod running;

pub(crate) use running::{key as path_key, selection_key, SelectionKey};

pub type Watch = (PathBuf, PathBuf, Vec<PathBuf>);

pub fn detect(targets: &[Watch]) -> std::collections::HashMap<PathBuf, Vec<PathBuf>> {
    running::detect(targets)
}

pub fn running_below(dir: &Path) -> Vec<PathBuf> {
    running::running_below(dir)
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
    /// Alle laufenden Programme der Auswahl.
    pub running: Vec<PathBuf>,
    pub last: Option<Result<usize, String>>,
}

impl Status {
    pub fn is_running(&self, exe: &Path) -> bool {
        !self.running.is_empty() && {
            let exe = path_key(exe);
            self.running.iter().any(|p| path_key(p) == exe)
        }
    }

    /// Läuft etwas und bleibt kein weiteres Programm zum Starten übrig?
    pub fn all_running(&self) -> bool {
        !self.running.is_empty() && self.available.iter().all(|exe| self.is_running(exe))
    }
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
