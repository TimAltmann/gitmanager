//! Hintergrundaufträge und Programmauswahl der Repo-Karten.
use super::{MainView, MyApp};
use crate::config::AppConfig;
use crate::i18n::{tr, tr_fmt};
use crate::process::SpawnLocked;
use crate::project::{self, Action, SelectionKey, Status};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

const POLL_INTERVAL: Duration = Duration::from_secs(3);
// Seltener nach neuen externen Builds suchen. Bekannte Ausgaben werden
// bei jedem Poll und unmittelbar vor dem Start auf Existenz geprüft.
const DISCOVERY_INTERVAL: Duration = Duration::from_secs(15);

struct Request {
    repo: PathBuf,
    file: PathBuf,
    choose: bool,
}

impl Request {
    fn key(&self) -> String {
        AppConfig::path_key(self.file.strip_prefix(&self.repo).unwrap_or(&self.file))
    }
}

enum Dialog {
    Choose(Request, Vec<PathBuf>),
    Failed(PathBuf, String),
}

enum Outcome {
    Built(BuildOutputs, Vec<PathBuf>),
    Missing(PathBuf),
    AlreadyRunning(PathBuf),
    Launched(PathBuf, Child, bool),
}

impl Outcome {
    fn built(
        repo: &Path,
        file: &Path,
        outputs: Vec<PathBuf>,
        before: Option<SelectionKey>,
    ) -> Self {
        // Ein Build kann seine eigenen Importe erzeugen (z. B. version.props).
        // Solange Auswahl und Projekte gleich blieben, gilt der neue Stand.
        let selection = before.map(|before| {
            project::selection_key(repo, file)
                .filter(|after| after.same_projects(&before))
                .unwrap_or(before)
        });
        // Während des Builds verwirft die Oberfläche ältere Prozessabfragen.
        let paths: Vec<_> = outputs.into_iter().map(BuildTarget::new).collect();
        let known = paths.iter().map(|p| p.path.clone()).collect();
        let target = (repo.to_owned(), file.to_owned(), known);
        let running = project::detect(&[target]).remove(file).unwrap_or_default();
        Self::Built(BuildOutputs { paths, selection }, running)
    }
}

#[derive(Clone)]
struct BuildTarget {
    /// Ohne Verzeichnislinks, wie bei der Suche und in der Prozessliste.
    path: PathBuf,
    resolved: Option<PathBuf>,
    stamp: Option<(SystemTime, u64)>,
}

fn file_stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = path.metadata().ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

impl BuildTarget {
    fn new(path: PathBuf) -> Self {
        let resolved = path.canonicalize().ok();
        Self {
            path: resolved.as_deref().map_or(path, crate::git::strip_verbatim),
            stamp: resolved.as_deref().and_then(file_stamp),
            resolved,
        }
    }

    /// Hat z. B. die IDE die Datei seit dem eigenen Build ersetzt?
    fn rebuilt(&self) -> bool {
        file_stamp(&self.path).is_some_and(|stamp| Some(stamp) != self.stamp)
    }

    fn verified(&self) -> Option<&Path> {
        let resolved = self.resolved.as_deref()?;
        (self.path.canonicalize().ok()? == resolved && resolved.is_file()).then_some(resolved)
    }
}

#[derive(Clone)]
struct BuildOutputs {
    paths: Vec<BuildTarget>,
    selection: Option<SelectionKey>,
}

impl BuildOutputs {
    fn reported(&self, exe: &Path) -> Option<&BuildTarget> {
        let key = project::path_key(exe);
        self.paths
            .iter()
            .find(|p| project::path_key(&p.path) == key)
    }

    fn current(&self, repo: &Path, file: &Path) -> bool {
        self.selection.is_some() && self.selection == project::selection_key(repo, file)
    }
}

// Auch eine bereits geöffnete Auswahl kann nach einer Änderung des
// Solution-Filters oder einer Pfadumleitung noch alte Treffer enthalten.
fn launch_path<'a>(
    repo: &Path,
    file: &Path,
    exe: &'a Path,
    built: Option<&'a BuildOutputs>,
) -> Option<&'a Path> {
    if let Some(outputs) = built {
        if let Some(program) = outputs.reported(exe) {
            if outputs.current(repo, file) {
                return program.verified();
            }
            if !program.rebuilt() {
                return None;
            }
        }
    }
    project::discover(repo, file)
        .iter()
        .any(|p| p == exe)
        .then_some(exe)
}

/// Programme für „Start“. Was MSBuild für den aktuellen Stand gemeldet hat,
/// geht vor: Im Standardordner kann noch eine alte EXE liegen.
fn programs(repo: &Path, file: &Path, built: Option<&BuildOutputs>) -> Vec<PathBuf> {
    let Some(built) = built else {
        return project::discover(repo, file);
    };
    let current = built.current(repo, file);
    if current {
        let verified: Vec<_> = built
            .paths
            .iter()
            .filter(|p| p.verified().is_some())
            .map(|p| p.path.clone())
            .collect();
        if built.paths.is_empty() || !verified.is_empty() {
            return verified;
        }
    }
    // Eine ungültige Meldung darf nicht über die statische Suche nach
    // gleichnamigen Standardausgaben zurückkehren. Hat sich das Projekt
    // geändert, zählt eine seither außerhalb neu gebaute Datei aber wieder.
    let mut found = project::discover(repo, file);
    found.retain(|path| {
        built
            .reported(path)
            .is_none_or(|program| !current && program.rebuilt())
    });
    found
}

struct Job {
    request: Request,
    result: Receiver<Result<Outcome, String>>,
}

/// Von GitManager gestartetes Programm.
struct Program {
    exe: PathBuf,
    child: Child,
    started: Instant,
}

type Children = HashMap<PathBuf, Vec<Program>>;

/// Erkannte Prozesse um die selbst gestarteten ergänzen.
fn with_children(children: &Children, file: &Path, mut running: Vec<PathBuf>) -> Vec<PathBuf> {
    running.extend(
        children
            .get(file)
            .into_iter()
            .flatten()
            .map(|p| p.exe.clone()),
    );
    running.sort();
    running.dedup();
    running
}

#[derive(Default)]
pub(super) struct Projects {
    pub status: HashMap<PathBuf, Status>,
    /// Auch projektspezifische MSBuild-Pfade außerhalb der üblichen bin-Ordner.
    built: HashMap<PathBuf, BuildOutputs>,
    jobs: Vec<Job>,
    children: Children,
    dialogs: VecDeque<Dialog>,
    poll: Option<Receiver<HashMap<PathBuf, Programs>>>,
    last_poll: Option<Instant>,
    last_discovery: Option<Instant>,
}

struct Programs {
    available: Vec<PathBuf>,
    running: Vec<PathBuf>,
}

fn inspect(
    mut targets: Vec<project::Watch>,
    discovery: Option<HashMap<PathBuf, BuildOutputs>>,
) -> HashMap<PathBuf, Programs> {
    use rayon::prelude::*;

    targets.par_iter_mut().for_each(|(repo, file, known)| {
        if let Some(built) = &discovery {
            *known = programs(repo, file, built.get(file));
        } else {
            known.retain(|p| p.is_file());
        }
    });
    let mut running = project::detect(&targets);
    targets
        .into_iter()
        .map(|(_, file, available)| {
            let active = running.remove(&file).unwrap_or_default();
            (
                file,
                Programs {
                    available,
                    running: active,
                },
            )
        })
        .collect()
}

fn background<T: Send + 'static>(
    ctx: &egui::Context,
    run: impl FnOnce() -> T + Send + 'static,
) -> Receiver<T> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(run());
        ctx.request_repaint();
    });
    rx
}

fn program_to_start<'a>(
    outputs: &'a [PathBuf],
    saved: Option<&Path>,
    choose: bool,
) -> Option<&'a Path> {
    if let [only] = outputs {
        return Some(only);
    }
    if choose {
        return None;
    }
    // Nur unter den ermittelten Ausgaben wählen. Die Konfiguration
    // selbst liefert keinen ausführbaren Befehl.
    let key = AppConfig::path_key(saved?);
    outputs
        .iter()
        .find(|p| AppConfig::path_key(p) == key)
        .map(PathBuf::as_path)
}

impl Projects {
    #[cfg(any(windows, test))]
    pub(super) fn has_jobs(&self) -> bool {
        !self.jobs.is_empty()
    }

    pub(super) fn works_on(&self, repo: &Path) -> bool {
        let same =
            |request: &Request| AppConfig::path_key(&request.repo) == AppConfig::path_key(repo);
        self.jobs.iter().any(|job| same(&job.request))
            || self
                .dialogs
                .iter()
                .any(|dialog| matches!(dialog, Dialog::Choose(request, _) if same(request)))
    }

    pub(super) fn refresh(&mut self) {
        self.poll = None;
        self.last_poll = None;
        self.last_discovery = None;
    }

    fn fail(&mut self, file: PathBuf, error: String) {
        let status = self.status.entry(file.clone()).or_default();
        status.building = None;
        status.last = Some(Err(error.clone()));
        self.dialogs.push_back(Dialog::Failed(file, error));
    }

    fn launch(&mut self, ctx: &egui::Context, request: Request, exe: PathBuf, remember: bool) {
        let status = self.status.entry(request.file.clone()).or_default();
        if status.is_running(&exe) {
            return;
        }
        status.building = Some(Action::Start);
        let target = (
            request.repo.clone(),
            request.file.clone(),
            vec![exe.clone()],
        );
        let built = self.built.get(&request.file).cloned();
        let result = background(ctx, move || {
            // Zwischen dem letzten Poll und der Auswahl kann die IDE
            // das Programm bereits gestartet haben.
            if !project::detect(std::slice::from_ref(&target)).is_empty() {
                return Ok(Outcome::AlreadyRunning(exe));
            }
            let (repo, file, _) = &target;
            let Some(resolved) = launch_path(repo, file, &exe, built.as_ref()) else {
                return Ok(Outcome::Missing(exe));
            };
            let mut cmd = Command::new(resolved);
            if let Some(dir) = resolved.parent() {
                cmd.current_dir(dir);
            }
            cmd.spawn_locked()
                .map(|child| Outcome::Launched(exe.clone(), child, remember))
                .map_err(|error| format!("{}\n{error}", exe.display()))
        });
        self.jobs.push(Job { request, result });
    }

    fn refresh_running(&mut self, ctx: &egui::Context, repos: &[crate::git::RepoInfo]) {
        if let Some(rx) = &self.poll {
            match rx.try_recv() {
                Ok(found) => {
                    for (file, programs) in found {
                        let running = with_children(&self.children, &file, programs.running);
                        let status = self.status.entry(file).or_default();
                        if status.building.is_none() {
                            status.running = running;
                            status.available = programs.available;
                        }
                    }
                }
                Err(TryRecvError::Disconnected) => {}
                Err(TryRecvError::Empty) => return,
            }
            self.poll = None;
        }
        let remaining = self
            .last_poll
            .map(|t| POLL_INTERVAL.saturating_sub(t.elapsed()))
            .unwrap_or_default();
        if !remaining.is_zero() {
            ctx.request_repaint_after(remaining);
            return;
        }
        let discover = self
            .last_discovery
            .is_none_or(|t| t.elapsed() >= DISCOVERY_INTERVAL);
        let targets: Vec<_> = repos
            .iter()
            .filter_map(|repo| {
                let file = repo.selected_solution.as_ref()?;
                if !(project::supported(file)
                    || file
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")))
                {
                    return None;
                }
                // Bei einer neuen Suche auch ausgeschlossene Projekte aus
                // geänderten Filtern aus der bisherigen Trefferliste entfernen.
                let known = if discover {
                    vec![]
                } else {
                    self.status
                        .get(file)
                        .map(|s| s.available.clone())
                        .unwrap_or_default()
                };
                Some((repo.path.clone(), file.clone(), known))
            })
            .collect();
        if !targets.is_empty() {
            self.last_poll = Some(Instant::now());
            if discover {
                self.last_discovery = self.last_poll;
            }
            let discovery = discover.then(|| self.built.clone());
            self.poll = Some(background(ctx, move || inspect(targets, discovery)));
        }
    }
}

impl MyApp {
    pub(super) fn start_project(
        &mut self,
        repo: PathBuf,
        file: PathBuf,
        action: Action,
        choose: bool,
    ) {
        if !project::supported(&file)
            || !self
                .repos
                .iter()
                .any(|r| r.path == repo && r.selected_solution.as_ref() == Some(&file))
        {
            return;
        }
        if self.git_busy.works_on(&repo)
            || self
                .branch_switch
                .as_ref()
                .is_some_and(|(path, _)| AppConfig::path_key(path) == AppConfig::path_key(&repo))
        {
            self.set_status(tr(self.config.language, "project_git_busy"));
            return;
        }
        let busy = self.projects.works_on(&repo);
        let status = self.projects.status.entry(file.clone()).or_default();
        if status.building.is_some() || busy {
            self.set_status(tr(self.config.language, "project_busy"));
            return;
        }
        if action == Action::Start && status.all_running() {
            self.set_status(tr(self.config.language, "project_already_running"));
            return;
        }
        let request = Request {
            repo,
            file: file.clone(),
            choose,
        };
        if action == Action::Start {
            if status.available.is_empty() {
                return;
            }
            let outputs = status.available.clone();
            status.last = None;
            self.choose_program(&self.ctx.clone(), request, outputs);
            return;
        }
        status.building = Some(action);
        status.last = None;
        let repo = request.repo.clone();
        let result = background(&self.ctx, move || {
            let selection = project::selection_key(&repo, &file);
            project::compile(&file, action == Action::Rebuild)
                .map(|outputs| Outcome::built(&repo, &file, outputs, selection))
                .map_err(|e| format!("{e:#}"))
        });
        self.projects.jobs.push(Job { request, result });
    }

    fn choose_program(&mut self, ctx: &egui::Context, request: Request, outputs: Vec<PathBuf>) {
        // Laufende Programme stehen nicht noch einmal zur Wahl.
        let mut outputs = outputs;
        if let Some(status) = self.projects.status.get(&request.file) {
            outputs.retain(|exe| !status.is_running(exe));
        }
        let saved = self.saved_program(&request);
        if let Some(exe) = program_to_start(&outputs, saved.as_deref(), request.choose) {
            self.projects.launch(ctx, request, exe.to_owned(), false);
        } else if !outputs.is_empty() {
            self.projects
                .dialogs
                .push_back(Dialog::Choose(request, outputs));
        }
    }

    fn saved_program(&self, request: &Request) -> Option<PathBuf> {
        self.config
            .get_repo_state(&request.repo)
            .and_then(|state| state.startup_programs.get(&request.key()))
            .map(|path| request.repo.join(path))
    }

    fn project_result(
        &mut self,
        ctx: &egui::Context,
        request: Request,
        result: Result<Outcome, String>,
    ) {
        let lang = self.config.language;
        let file = &request.file;
        let saved = self.saved_program(&request);
        let status = self.projects.status.entry(file.clone()).or_default();
        status.building = None;
        match result {
            Err(error) => {
                self.projects.fail(request.file, error);
                self.projects.refresh();
            }
            Ok(Outcome::Missing(exe)) => {
                status.available.retain(|p| p != &exe);
                self.projects.refresh();
                self.set_status(tr(lang, "project_missing_exe"));
            }
            Ok(Outcome::AlreadyRunning(exe)) => {
                if !status.is_running(&exe) {
                    status.running.push(exe);
                }
                self.set_status(tr(lang, "project_already_running"));
            }
            Ok(Outcome::Launched(exe, child, remember)) => {
                status.running.push(exe.clone());
                self.projects
                    .children
                    .entry(file.clone())
                    .or_default()
                    .push(Program {
                        exe: exe.clone(),
                        child,
                        started: Instant::now(),
                    });
                if remember {
                    let path = exe.strip_prefix(&request.repo).unwrap_or(&exe);
                    self.config
                        .get_repo_state_mut(&request.repo)
                        .startup_programs
                        .insert(request.key(), path.to_owned());
                    self.save_config();
                }
                self.set_status(tr_fmt(
                    lang,
                    "project_started",
                    &[&exe.display().to_string()],
                ));
            }
            Ok(Outcome::Built(built, running)) => {
                let outputs: Vec<_> = built.paths.iter().map(|p| p.path.clone()).collect();
                status.running = with_children(&self.projects.children, file, running);
                // Keine alte Ausgabe als Ersatz verwenden, falls ein Build
                // keine EXE geliefert hat. Auch ein älterer Poll darf den
                // gerade ermittelten Stand nicht wieder überschreiben.
                self.projects.poll = None;
                status.last = Some(Ok(outputs.len()));
                self.projects.built.insert(file.clone(), built);
                status.available = outputs.clone();
                // Läuft bereits ein Programm, nur eine eindeutige Auswahl
                // zusätzlich starten. Weitere bietet „Start“ an.
                let running = !status.running.is_empty()
                    && program_to_start(&outputs, saved.as_deref(), false)
                        .is_none_or(|exe| status.is_running(exe));
                if outputs.is_empty() {
                    self.set_status(tr(lang, "project_no_exe"));
                } else if running {
                    self.set_status(tr(lang, "project_already_running"));
                } else {
                    self.choose_program(ctx, request, outputs);
                }
            }
        }
    }

    pub(super) fn poll_projects(&mut self, ctx: &egui::Context) {
        let mut i = 0;
        while i < self.projects.jobs.len() {
            let result = match self.projects.jobs[i].result.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Disconnected) => {
                    Err(tr(self.config.language, "project_failed_title"))
                }
                Err(TryRecvError::Empty) => {
                    i += 1;
                    continue;
                }
            };
            let job = self.projects.jobs.swap_remove(i);
            self.project_result(ctx, job.request, result);
            // poll_scan lief in diesem Frame bereits vor den Projektaufträgen.
            if !self.pending_branch_switches.is_empty() {
                ctx.request_repaint();
            }
        }
        let state = &mut self.projects;
        let mut errors = Vec::new();
        state.children.retain(|file, programs| {
            programs.retain_mut(|program| {
                let failure = match program.child.try_wait() {
                    Ok(None) => return true,
                    Ok(Some(exit))
                        if !exit.success()
                            && program.started.elapsed() < Duration::from_secs(10) =>
                    {
                        Some(exit.to_string())
                    }
                    Err(error) => Some(error.to_string()),
                    _ => None,
                };
                if let Some(status) = state.status.get_mut(file) {
                    status.running.retain(|exe| exe != &program.exe);
                }
                if let Some(error) = failure {
                    let exe = program.exe.display();
                    errors.push((file.clone(), format!("{exe}\n{error}")));
                }
                // Eine laufende Abfrage kennt das Programm noch als aktiv.
                state.poll = None;
                state.last_poll = None;
                false
            });
            !programs.is_empty()
        });
        for (file, error) in errors {
            state.fail(file, error);
        }
        if !state.children.is_empty() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        if self.window_visible && self.main_view == MainView::Repos {
            state.refresh_running(ctx, &self.repos);
        }
    }

    pub(super) fn show_project_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.projects.dialogs.front() else {
            return;
        };
        let lang = self.config.language;
        let mut chosen = None;
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("project_dialog")).show(ctx, |ui| {
            ui.set_width(500.0_f32.min(ctx.content_rect().width() - 48.0));
            match dialog {
                Dialog::Choose(request, outputs) => {
                    ui.heading(tr(lang, "project_picker_title"));
                    ui.label(request.file.display().to_string());
                    ui.label(tr(lang, "project_picker_hint"));
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .max_height(280.0)
                        .show(ui, |ui| {
                            for path in outputs {
                                let name = path
                                    .strip_prefix(&request.repo)
                                    .unwrap_or(path)
                                    .display()
                                    .to_string();
                                if ui
                                    .selectable_label(false, name)
                                    .on_hover_text(path.display().to_string())
                                    .clicked()
                                {
                                    chosen = Some(path.clone());
                                }
                            }
                        });
                    ui.separator();
                    close = ui.button(tr(lang, "cancel")).clicked();
                }
                Dialog::Failed(file, error) => {
                    ui.heading(tr(lang, "project_failed_title"));
                    ui.label(file.display().to_string());
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .stick_to_bottom(true)
                        .max_height(280.0)
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(egui::RichText::new(error).monospace())
                                    .wrap()
                                    .selectable(true),
                            );
                        });
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button(tr(lang, "project_copy_error")).clicked() {
                            ui.ctx().copy_text(error.clone());
                        }
                        close = ui.button(tr(lang, "close")).clicked();
                    });
                }
            }
        });
        if close || chosen.is_some() || modal.should_close() {
            ctx.request_repaint();
            if let (Some(Dialog::Choose(request, _)), Some(exe)) =
                (self.projects.dialogs.pop_front(), chosen)
            {
                // Ein zusätzliches Programm ersetzt die gemerkte Auswahl nicht.
                let remember = request.choose
                    || self
                        .projects
                        .status
                        .get(&request.file)
                        .is_none_or(|status| status.running.is_empty());
                self.projects.launch(ctx, request, exe, remember);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::GitBusy;

    fn request() -> Request {
        Request {
            repo: PathBuf::from("/worktree"),
            file: PathBuf::from("/worktree/App.slnf"),
            choose: false,
        }
    }

    #[test]
    fn project_actions_wait_for_worktree_changes() {
        let req = request();
        let mut info = crate::git::RepoInfo::new(req.repo.clone(), "main".into(), false, false);
        info.selected_solution = Some(req.file.clone());
        for state in [
            GitBusy::Pull {
                repo: req.repo.clone(),
            },
            GitBusy::Remove {
                path: req.repo.clone(),
            },
            GitBusy::Cleanup,
            GitBusy::Idle,
        ] {
            let mut app = crate::app::tests::test_app();
            app.repos.push(info.clone());
            if state == GitBusy::Idle {
                app.branch_switch = Some((req.repo.clone(), "other".into()));
            }
            app.set_git_busy(state);
            app.projects
                .status
                .entry(req.file.clone())
                .or_default()
                .available = vec![req.repo.join("App.exe")];
            for action in [Action::Start, Action::Build, Action::Rebuild] {
                app.start_project(req.repo.clone(), req.file.clone(), action, false);
                assert!(
                    app.projects.jobs.is_empty(),
                    "{action:?} during {:?}",
                    app.git_busy
                );
            }
        }
    }

    #[test]
    fn build_blocks_pull_and_defers_only_its_own_branch_switch() {
        let mut app = crate::app::tests::test_app();
        let ctx = app.ctx.clone();
        let repo = request().repo;
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("other-worktree");
        let (_tx, result) = mpsc::channel();
        app.projects.jobs.push(Job {
            request: request(),
            result,
        });
        app.start_pull(repo.clone());
        assert_eq!(app.git_busy, GitBusy::Idle);
        app.pending_branch_switches = vec![
            (repo.clone(), "topic".into()),
            (other.clone(), "main".into()),
        ];
        app.poll_scan(&ctx);
        assert_eq!(app.branch_switch, Some((other, "main".into())));
        assert_eq!(app.pending_branch_switches, [(repo, "topic".into())]);
    }

    #[test]
    fn build_does_not_block_pull_in_another_worktree() {
        let mut app = crate::app::tests::test_app();
        let (_tx, result) = mpsc::channel();
        app.projects.jobs.push(Job {
            request: request(),
            result,
        });
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("other-worktree");
        app.start_pull(other.clone());
        assert_eq!(app.git_busy, GitBusy::Pull { repo: other });
    }

    #[test]
    fn start_without_an_executable_never_builds() {
        let mut app = crate::app::tests::test_app();
        let req = request();
        let mut info = crate::git::RepoInfo::new(req.repo.clone(), "main".into(), false, false);
        info.selected_solution = Some(req.file.clone());
        app.repos.push(info);
        app.start_project(req.repo, req.file, Action::Start, false);
        assert!(app.projects.jobs.is_empty());
        assert!(app.projects.dialogs.is_empty());
    }

    fn built(outputs: Vec<PathBuf>) -> Outcome {
        Outcome::built(&request().repo, &request().file, outputs, None)
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn build_detects_a_new_external_process_before_showing_the_picker() {
        let mut app = crate::app::tests::test_app();
        let ctx = app.ctx.clone();
        let exe = std::env::current_exe().unwrap();
        app.project_result(
            &ctx,
            request(),
            Ok(built(vec![request().repo.join("other.exe"), exe.clone()])),
        );
        assert_eq!(app.projects.status[&request().file].running, [exe]);
        assert!(app.projects.dialogs.is_empty());
    }

    #[test]
    fn build_rechecks_an_external_process_that_exited_during_compilation() {
        let mut app = crate::app::tests::test_app();
        let ctx = app.ctx.clone();
        let req = request();
        let file = req.file.clone();
        let exe = req.repo.join("exited.exe");
        let status = app.projects.status.entry(file.clone()).or_default();
        status.building = Some(Action::Build);
        status.running = vec![exe.clone()];
        app.project_result(&ctx, req, Ok(built(vec![exe])));
        assert!(app.projects.status[&file].running.is_empty());
        assert_eq!(app.projects.status[&file].building, Some(Action::Start));
    }

    #[test]
    fn build_and_rebuild_prompt_for_the_application_after_success() {
        for action in [Action::Build, Action::Rebuild] {
            let mut app = crate::app::tests::test_app();
            let ctx = app.ctx.clone();
            let req = request();
            app.projects
                .status
                .entry(req.file.clone())
                .or_default()
                .building = Some(action);
            let outputs = vec![req.repo.join("shop.exe"), req.repo.join("tools.exe")];
            app.project_result(&ctx, req, Ok(built(outputs.clone())));
            let Some(Dialog::Choose(_, choices)) = app.projects.dialogs.pop_front() else {
                panic!("{action:?} must offer to start its outputs");
            };
            assert_eq!(choices, outputs);
        }
    }

    #[test]
    fn failed_build_never_uses_previous_output() {
        let mut app = crate::app::tests::test_app();
        let ctx = app.ctx.clone();
        let file = request().file;
        app.projects
            .status
            .entry(file.clone())
            .or_default()
            .available = vec!["old.exe".into()];
        app.project_result(&ctx, request(), Err("compiler failure".into()));
        assert!(app.projects.jobs.is_empty());
        assert!(matches!(
            app.projects.dialogs.pop_front(),
            Some(Dialog::Failed(_, _))
        ));
        assert!(matches!(app.projects.status[&file].last, Some(Err(_))));
    }

    #[test]
    fn library_build_succeeds_without_starting_a_previous_output() {
        let mut app = crate::app::tests::test_app();
        let ctx = app.ctx.clone();
        let file = request().file;
        app.projects
            .status
            .entry(file.clone())
            .or_default()
            .available = vec!["old.exe".into()];
        app.project_result(&ctx, request(), Ok(built(vec![])));
        assert!(app.projects.jobs.is_empty());
        assert!(app.projects.dialogs.is_empty());
        assert_eq!(app.projects.status[&file].last, Some(Ok(0)));
        assert!(app.projects.status[&file].available.is_empty());
        assert_eq!(
            app.status_message,
            Some(tr(app.config.language, "project_no_exe"))
        );
    }

    const EXE: &str = "<Project><PropertyGroup><OutputType>Exe</OutputType><Version>1</Version></PropertyGroup></Project>";

    fn write(path: &Path, content: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    /// Projekt `App` mit einer von MSBuild gemeldeten Ausgabe.
    fn built_app(root: &Path, project: &str, output: &str) -> (PathBuf, PathBuf, BuildOutputs) {
        let file = root.join("App.csproj");
        let exe = root.join(output);
        write(&file, project);
        write(&exe, "built");
        let key = project::selection_key(root, &file);
        let Outcome::Built(outputs, _) = Outcome::built(root, &file, vec![exe.clone()], key) else {
            unreachable!()
        };
        (file, exe, outputs)
    }

    #[test]
    fn reported_output_replaces_an_old_default_output() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        write(&root.join("bin/Debug/App.exe"), "old");
        let (file, exe, outputs) = built_app(&root, EXE, "artifacts/App.exe");
        assert_eq!(programs(&root, &file, Some(&outputs)), [exe]);
    }

    #[test]
    fn external_rebuild_after_a_project_change_can_be_started() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (file, exe, outputs) = built_app(&root, EXE, "bin/Debug/App.exe");
        write(&file, &EXE.replace("<Version>1", "<Version>2"));
        assert!(programs(&root, &file, Some(&outputs)).is_empty());
        assert_eq!(launch_path(&root, &file, &exe, Some(&outputs)), None);
        write(&exe, "rebuilt by the IDE");
        assert_eq!(
            programs(&root, &file, Some(&outputs)),
            std::slice::from_ref(&exe)
        );
        assert_eq!(
            launch_path(&root, &file, &exe, Some(&outputs)),
            Some(exe.as_path())
        );
    }

    #[test]
    fn import_generated_by_the_build_keeps_its_output() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let project = EXE.replace("<Project>", r#"<Project><Import Project="version.props"/>"#);
        let (file, exe, _) = built_app(&root, &project, "bin/Debug/App.exe");
        let build = |change: &Path, content: &str| {
            let before = project::selection_key(&root, &file);
            write(change, content);
            let Outcome::Built(outputs, _) =
                Outcome::built(&root, &file, vec![exe.clone()], before)
            else {
                unreachable!()
            };
            outputs.current(&root, &file)
        };
        assert!(build(&root.join("version.props"), "<Project/>"));
        // Eine währenddessen geänderte Projektdatei gilt nicht als gebaut.
        assert!(!build(&file, &project.replace("<Version>1", "<Version>2")));
    }

    #[cfg(unix)]
    #[test]
    fn repository_behind_a_directory_link_offers_each_program_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let link = root.join("link");
        std::fs::create_dir(root.join("real")).unwrap();
        std::os::unix::fs::symlink(root.join("real"), &link).unwrap();
        let (file, _, outputs) = built_app(&link, EXE, "bin/Debug/App.exe");
        let exe = [root.join("real/bin/Debug/App.exe")];
        assert_eq!(programs(&link, &file, Some(&outputs)), exe);
        assert_eq!(programs(&link, &file, None), exe);
    }

    #[cfg(unix)]
    #[test]
    fn second_program_starts_while_the_first_one_is_running() {
        let mut app = crate::app::tests::test_app();
        let ctx = app.ctx.clone();
        let req = request();
        let file = req.file.clone();
        let [api, web, tool] = ["Api.exe", "Web.exe", "Tool.exe"].map(|n| req.repo.join(n));
        let mut info = crate::git::RepoInfo::new(req.repo.clone(), "main".into(), false, false);
        info.selected_solution = Some(file.clone());
        app.repos.push(info);
        app.projects
            .status
            .entry(file.clone())
            .or_default()
            .available = vec![api.clone(), web.clone(), tool.clone()];
        let child = Command::new("sleep").arg("30").spawn_locked().unwrap();
        app.project_result(
            &ctx,
            request(),
            Ok(Outcome::Launched(api.clone(), child, true)),
        );

        // Nur die übrigen Programme anbieten.
        app.start_project(req.repo.clone(), file.clone(), Action::Start, false);
        let Some(Dialog::Choose(choice, others)) = app.projects.dialogs.pop_front() else {
            panic!("picker")
        };
        assert_eq!(others, [web.clone(), tool.clone()]);
        app.projects.launch(&ctx, choice, web.clone(), false);
        assert_eq!(app.projects.jobs.len(), 1);
        app.projects.jobs.clear();

        // Ein Branch-Wechsel aktualisiert die Auswahl trotz laufendem Programm.
        let status = app.projects.status.get_mut(&file).unwrap();
        status.building = None;
        app.projects.refresh();
        app.projects.refresh_running(&ctx, &app.repos);
        let found = app.projects.poll.take().expect("Abfrage trotz Kindprozess");
        drop(found);
        let (tx, rx) = mpsc::channel();
        tx.send(HashMap::from([(
            file.clone(),
            Programs {
                available: vec![web.clone()],
                running: vec![],
            },
        )]))
        .unwrap();
        app.projects.poll = Some(rx);
        app.projects.refresh_running(&ctx, &app.repos);
        let status = &app.projects.status[&file];
        assert_eq!(status.available, [web]);
        assert_eq!(status.running, [api]);
        assert!(!status.all_running());

        let mut program = app.projects.children.remove(&file).unwrap().remove(0);
        program.child.kill().unwrap();
        program.child.wait().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn exit_of_one_program_keeps_the_others_running() {
        let mut app = crate::app::tests::test_app();
        let ctx = app.ctx.clone();
        let file = request().file;
        for (exe, script) in [("a.exe", "exit 0"), ("b.exe", "sleep 30")] {
            let mut child = Command::new("sh")
                .args(["-c", script])
                .spawn_locked()
                .unwrap();
            if exe == "a.exe" {
                child.wait().unwrap();
            }
            app.project_result(
                &ctx,
                request(),
                Ok(Outcome::Launched(exe.into(), child, false)),
            );
        }
        app.poll_projects(&ctx);
        assert_eq!(app.projects.status[&file].running, [PathBuf::from("b.exe")]);
        let mut program = app.projects.children.remove(&file).unwrap().remove(0);
        assert_eq!(program.exe, Path::new("b.exe"));
        program.child.kill().unwrap();
        program.child.wait().unwrap();
    }

    #[test]
    fn picker_does_not_launch_an_already_running_program() {
        let mut app = crate::app::tests::test_app();
        let ctx = app.ctx.clone();
        let outputs = vec![PathBuf::from("first.exe"), PathBuf::from("second.exe")];
        app.project_result(&ctx, request(), Ok(built(outputs)));
        let Some(Dialog::Choose(req, choices)) = app.projects.dialogs.pop_front() else {
            panic!("choose")
        };
        app.projects.status.get_mut(&req.file).unwrap().running = vec![choices[0].clone()];
        app.projects.launch(&ctx, req, choices[0].clone(), true);
        assert!(app.projects.jobs.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn immediate_failure_clears_the_running_badge_and_shows_the_exit_code() {
        let mut app = crate::app::tests::test_app();
        let ctx = app.ctx.clone();
        let mut child = Command::new("sh")
            .args(["-c", "exit 42"])
            .spawn_locked()
            .unwrap();
        child.wait().unwrap();
        let file = request().file;
        app.project_result(
            &ctx,
            request(),
            Ok(Outcome::Launched("App.exe".into(), child, false)),
        );
        app.poll_projects(&ctx);
        assert!(app.projects.status[&file].running.is_empty());
        let Some(Dialog::Failed(_, why)) = app.projects.dialogs.pop_front() else {
            panic!("error")
        };
        assert!(why.contains("42") && why.contains("App.exe"), "{why}");
    }

    #[test]
    fn launch_requires_a_current_build_output_and_unambiguous_choice() {
        let a = Path::new("one/bin/Debug/Shop.exe");
        let b = Path::new("two/bin/Debug/Shop.exe");
        let outputs = [a.to_owned(), b.to_owned()];
        assert_eq!(program_to_start(&[], Some(a), false), None);
        assert_eq!(program_to_start(&outputs[..1], None, false), Some(a));
        assert_eq!(program_to_start(&outputs, None, false), None);
        assert_eq!(program_to_start(&outputs, Some(b), false), Some(b));
        assert_eq!(program_to_start(&outputs, Some(b), true), None);
        assert_eq!(
            program_to_start(&outputs, Some(Path::new("old.exe")), false),
            None
        );
    }

    #[test]
    fn changed_filter_invalidates_custom_build_outputs_on_launch_and_discovery() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().to_owned();
        let file = repo.join("App.slnf");
        let exe = repo.join("custom.exe");
        let select = |name: &str| {
            std::fs::write(
                &file,
                format!(r#"{{"solution":{{"path":"App.sln","projects":["{name}.csproj"]}}}}"#),
            )
            .unwrap()
        };
        for name in ["A", "B"] {
            std::fs::write(repo.join(format!("{name}.csproj")), "<Project/>").unwrap();
        }
        std::fs::write(
            repo.join("App.sln"),
            "Project(\"{x}\") = \"A\", \"A.csproj\", \"{a}\"\n\
             Project(\"{x}\") = \"B\", \"B.csproj\", \"{b}\"\n",
        )
        .unwrap();
        std::fs::write(&exe, "").unwrap();
        select("A");
        let mut app = crate::app::tests::test_app();
        let ctx = app.ctx.clone();
        let mut info = crate::git::RepoInfo::new(repo.clone(), "main".into(), false, false);
        info.selected_solution = Some(file.clone());
        app.repos.push(info);
        let req = Request {
            repo: repo.clone(),
            file: file.clone(),
            choose: true,
        };
        let result = Outcome::built(
            &repo,
            &file,
            vec![exe.clone(), repo.join("other.exe")],
            project::selection_key(&repo, &file),
        );
        app.project_result(&ctx, req, Ok(result));
        let Some(Dialog::Choose(req, _)) = app.projects.dialogs.pop_front() else {
            panic!("picker")
        };
        let discover = |app: &mut MyApp| {
            app.projects.refresh();
            app.projects.refresh_running(&ctx, &app.repos);
            let found = app
                .projects
                .poll
                .take()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            found[&file].available.clone()
        };
        assert_eq!(discover(&mut app), std::slice::from_ref(&exe));
        select("B");
        app.projects.launch(&ctx, req, exe, true);
        let job = app.projects.jobs.pop().unwrap();
        let outcome = job.result.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(outcome, Ok(Outcome::Missing(_))));
        assert!(discover(&mut app).is_empty());
    }

    #[test]
    fn stale_build_output_is_not_rediscovered_or_launched_after_an_import_change() {
        check_stale_build_output(|repo| {
            std::fs::write(repo.join("Directory.Build.props"),
                "<Project><PropertyGroup><AssemblyName>Other</AssemblyName></PropertyGroup></Project>").unwrap();
        });
    }

    #[cfg(unix)]
    #[test]
    fn redirected_build_output_is_not_rediscovered_or_launched() {
        check_stale_build_output(|repo| {
            let other = repo.parent().unwrap().join("other");
            std::fs::create_dir(&other).unwrap();
            std::fs::write(other.join("App.exe"), "").unwrap();
            std::fs::rename(repo.join("bin/Debug"), repo.join("old")).unwrap();
            std::os::unix::fs::symlink(other, repo.join("bin/Debug")).unwrap();
        });
    }

    fn check_stale_build_output(change: impl FnOnce(&Path)) {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let file = repo.join("App.csproj");
        let exe = repo.join("bin/Debug/App.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(
            &file,
            "<Project><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup></Project>",
        )
        .unwrap();
        std::fs::write(&exe, "").unwrap();
        let Outcome::Built(built, _) = Outcome::built(
            &repo,
            &file,
            vec![exe.clone()],
            project::selection_key(&repo, &file),
        ) else {
            unreachable!()
        };
        let mut projects = Projects::default();
        projects.built.insert(file.clone(), built);
        let discover = || {
            let targets = vec![(repo.clone(), file.clone(), vec![])];
            inspect(targets, Some(projects.built.clone()))
                .remove(&file)
                .unwrap()
                .available
        };
        assert_eq!(discover(), std::slice::from_ref(&exe));
        assert_eq!(
            launch_path(&repo, &file, &exe, projects.built.get(&file)),
            Some(exe.canonicalize().unwrap().as_path())
        );
        change(&repo);
        assert!(discover().is_empty());
        let req = Request {
            repo,
            file,
            choose: false,
        };
        projects.launch(&egui::Context::default(), req, exe, false);
        let job = projects.jobs.pop().unwrap();
        let result = job.result.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(result, Ok(Outcome::Missing(_))));
    }

    #[test]
    fn deleted_exe_is_removed_on_poll_and_rechecked_before_launch() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Shop.sln");
        let exe = dir.path().join("Shop.exe");
        std::fs::write(&exe, "").unwrap();
        let targets = vec![(dir.path().to_owned(), file.clone(), vec![exe.clone()])];
        let available = inspect(targets.clone(), None)
            .remove(&file)
            .unwrap()
            .available;
        assert_eq!(available, std::slice::from_ref(&exe));
        std::fs::remove_file(&exe).unwrap();
        assert!(inspect(targets, None)[&file].available.is_empty());

        let mut app = crate::app::tests::test_app();
        let ctx = app.ctx.clone();
        let repo = dir.path().to_owned();
        let mut info = crate::git::RepoInfo::new(repo.clone(), "main".into(), false, false);
        info.selected_solution = Some(file.clone());
        app.repos.push(info);
        app.projects
            .status
            .entry(file.clone())
            .or_default()
            .available = available;
        app.start_project(repo, file.clone(), Action::Start, false);
        let job = app.projects.jobs.pop().unwrap();
        let outcome = job.result.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(outcome, Ok(Outcome::Missing(_))));
        app.project_result(&ctx, job.request, outcome);
        assert!(app.projects.status[&file].available.is_empty());
        assert!(app.projects.children.is_empty());
    }

    #[test]
    fn start_rejects_builds_in_progress_and_a_running_app() {
        let mut app = crate::app::tests::test_app();
        let repo = PathBuf::from("/worktree");
        let file = repo.join("App.slnf");
        let mut info = crate::git::RepoInfo::new(repo.clone(), "main".into(), false, false);
        info.selected_solution = Some(file.clone());
        app.repos.push(info);
        app.projects.status.entry(file.clone()).or_default().running = vec![repo.join("App.exe")];
        app.start_project(repo.clone(), file.clone(), Action::Start, false);
        assert_eq!(app.projects.status[&file].building, None);
        app.projects.status.get_mut(&file).unwrap().building = Some(Action::Build);
        app.start_project(repo, file.clone(), Action::Rebuild, false);
        assert_eq!(app.projects.status[&file].building, Some(Action::Build));
    }
}

#[cfg(all(test, windows))]
#[test]
#[ignore = "Visual Studio MSBuild mit .NET Framework 4.8 erforderlich"]
fn windows_filter_build_rebuild_start_and_exit() {
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path();
    let file = repo.join("Shop only.slnf");
    let exe = repo.join(r"bin\Debug\Shop.exe");
    fs::write(
        repo.join("NuGet.Config"),
        "<configuration><packageSources><clear/></packageSources></configuration>",
    )
    .unwrap();
    fs::write(
        &file,
        r#"{"solution":{"path":"Shop.sln","projects":["Shop.csproj"]}}"#,
    )
    .unwrap();
    fs::write(repo.join("Shop.sln"), r#"Microsoft Visual Studio Solution File, Format Version 12.00
# Visual Studio Version 17
Project("{FAE04EC0-301F-11D3-BF4B-00C04F79EFBC}") = "Shop", "Shop.csproj", "{22222222-2222-2222-2222-222222222222}"
EndProject
Global
    GlobalSection(SolutionConfigurationPlatforms) = preSolution
        Debug|Any CPU = Debug|Any CPU
    EndGlobalSection
    GlobalSection(ProjectConfigurationPlatforms) = postSolution
        {22222222-2222-2222-2222-222222222222}.Debug|Any CPU.ActiveCfg = Debug|Any CPU
        {22222222-2222-2222-2222-222222222222}.Debug|Any CPU.Build.0 = Debug|Any CPU
    EndGlobalSection
EndGlobal"#).unwrap();
    fs::write(repo.join("Shop.csproj"), r#"<Project ToolsVersion="15.0" DefaultTargets="Build" xmlns="http://schemas.microsoft.com/developer/msbuild/2003">
    <PropertyGroup>
        <ProjectGuid>{22222222-2222-2222-2222-222222222222}</ProjectGuid>
        <OutputType>WinExe</OutputType>
        <AssemblyName>Shop</AssemblyName>
        <TargetFrameworkVersion>v4.8</TargetFrameworkVersion>
        <OutputPath>bin\Debug\</OutputPath>
        <UseSharedCompilation>false</UseSharedCompilation>
    </PropertyGroup>
    <ItemGroup><Compile Include="Program.cs" /></ItemGroup>
    <Import Project="$(MSBuildToolsPath)\Microsoft.CSharp.targets" />
</Project>"#).unwrap();
    fs::write(repo.join("Program.cs"), r#"class Program {
        public static void Main() {
            System.IO.File.WriteAllText("started.txt", "ok");
            for (int i=0; i<200 && !System.IO.File.Exists("exit.txt"); i++) System.Threading.Thread.Sleep(50);
        }
    }"#).unwrap();
    let mut app = crate::app::tests::test_app();
    let ctx = app.ctx.clone();
    let mut info = crate::git::RepoInfo::new(repo.to_owned(), "main".into(), false, false);
    info.selected_solution = Some(file.clone());
    app.repos.push(info);
    let wait = |app: &mut MyApp, ready: fn(&Projects) -> bool| {
        let start = Instant::now();
        while !ready(&app.projects) {
            assert!(start.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(50));
            app.poll_projects(&ctx);
        }
    };
    let marker = exe.with_file_name("started.txt");
    let exit = exe.with_file_name("exit.txt");
    let watch = [(repo.to_owned(), file.clone(), vec![])];
    for action in [Action::Build, Action::Rebuild, Action::Start] {
        if action == Action::Start {
            // Frische App, unbaubarer Quelltext und vorhandene EXE:
            // ausschließlich „Start“ darf das Programm noch ausführen.
            fs::write(repo.join("Program.cs"), "this should not compile").unwrap();
            app.projects = Projects::default();
            app.poll_projects(&ctx);
            wait(&mut app, |p| p.poll.is_none());
            assert_eq!(
                app.projects.status[&file].available,
                std::slice::from_ref(&exe)
            );
        }
        assert!(!marker.exists());
        app.start_project(repo.to_owned(), file.clone(), action, false);
        wait(&mut app, |p| p.jobs.is_empty());
        let status = &app.projects.status[&file];
        assert_eq!(
            status.last,
            (action != Action::Start).then_some(Ok(1)),
            "{action:?}"
        );
        assert_eq!(status.running, std::slice::from_ref(&exe), "{action:?}");
        assert_eq!(project::detect(&watch).get(&file), Some(&vec![exe.clone()]));
        fs::write(&exit, "").unwrap();
        wait(&mut app, |p| p.children.is_empty());
        assert_eq!(fs::read_to_string(&marker).unwrap(), "ok");
        assert!(app.projects.status[&file].running.is_empty());
        assert!(project::detect(&watch).is_empty());
        fs::remove_file(&marker).unwrap();
        fs::remove_file(&exit).unwrap();
    }
    // Ein fehlgeschlagener Build darf niemals die alte EXE starten.
    app.start_project(repo.to_owned(), file.clone(), Action::Build, false);
    wait(&mut app, |p| p.jobs.is_empty());
    assert!(matches!(app.projects.status[&file].last, Some(Err(_))));
    assert!(app.projects.children.is_empty() && !marker.exists());
}
