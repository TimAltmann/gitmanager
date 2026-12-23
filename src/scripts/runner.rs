//! Führt ein bestätigtes Skript im Hintergrund aus. Kein Laufzeitlimit,
//! da ein vorzeitiges Beenden z. B. eine Wiederherstellung unterbrechen kann.

use crate::i18n::{tr, tr_fmt, Language};
use crate::process;
use std::env;
use std::ffi::OsStr;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Output(String),
    Progress(u8),
}

/// Namen und Werte stammen aus der validierten, bestätigten Karte.
pub fn run(
    path: &Path,
    args: &[(String, String)],
    lang: Language,
    emit: impl FnMut(Event),
) -> Result<i32, String> {
    if !super::valid_script_path(path) || !path.is_file() {
        return Err(tr_fmt(lang, "runner_file", &[&path.to_string_lossy()]));
    }

    let exe = env::var_os("PATH").and_then(|path| pwsh(&path));
    #[cfg(windows)]
    let exe = exe.or_else(|| {
        let exe = PathBuf::from(env::var_os("SystemRoot")?)
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        (exe.is_absolute() && exe.is_file()).then_some(exe)
    });
    let exe = exe.ok_or_else(|| tr(lang, "runner_runtime"))?;
    execute(command(&exe, path, args), lang, emit)
}

// Kein implizites Suchen im Arbeitsverzeichnis des Programms oder Skripts.
fn pwsh(path: &OsStr) -> Option<PathBuf> {
    let name = format!("pwsh{}", env::consts::EXE_SUFFIX);
    env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(&name))
        .find(|exe| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                exe.metadata()
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            }
            #[cfg(not(unix))]
            exe.is_file()
        })
}

fn command(exe: &Path, path: &Path, args: &[(String, String)]) -> Command {
    let mut cmd = Command::new(exe);
    cmd.current_dir(path.parent().expect("absolute script file"))
        .args(["-NoProfile", "-NonInteractive", "-File"])
        .arg(path);
    for (name, value) in args {
        cmd.arg(format!("-{name}")).arg(value);
    }
    cmd
}

fn execute(mut cmd: Command, lang: Language, mut emit: impl FnMut(Event)) -> Result<i32, String> {
    process::set_creation_flags(&mut cmd, process::CREATE_NO_WINDOW);
    // Erst beide Leser bereitstellen. Scheitert ein Thread- oder Pipe-Start,
    // darf noch kein Skript laufen, das die App nicht mehr überwachen kann.
    let start_error = |e: io::Error| tr_fmt(lang, "runner_start", &[&e.to_string()]);
    let (tx, rx) = mpsc::sync_channel(16);
    cmd.stdin(Stdio::null())
        .stdout(read_pipe(true, tx.clone()).map_err(start_error)?)
        .stderr(read_pipe(false, tx).map_err(start_error)?);

    // Der Scope wartet auch dann auf das Prozessende, wenn die Verarbeitung
    // der Ausgabe abbricht. Die App darf erst danach den nächsten Start erlauben.
    thread::scope(move |scope| {
        let process = thread::Builder::new()
            .spawn_scoped(scope, move || {
                let mut child = cmd.spawn().map_err(start_error)?;
                drop(cmd); // eigene Schreibenden schließen, damit EOF ankommt
                child
                    .wait()
                    .map_err(|e| tr_fmt(lang, "runner_wait", &[&e.to_string()]))
            })
            .map_err(start_error)?;
        let mut stdout = Lines::default();
        let mut stderr = Lines::default();
        let mut exited = None;
        loop {
            // Ein Enkelprozess kann die Pipes nach Prozessende offen halten.
            // Auch bei fortlaufender Ausgabe nur kurz auf Reste warten.
            if exited.is_none() && process.is_finished() {
                exited = Some(Instant::now());
            }
            if exited.is_some_and(|end| end.elapsed() >= Duration::from_secs(1)) {
                break;
            }
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok((true, Ok(data))) => stdout.feed(&data, true, &mut emit),
                Ok((false, Ok(data))) => stderr.feed(&data, false, &mut emit),
                Ok((_, Err(e))) => emit(Event::Output(
                    tr_fmt(lang, "runner_read", &[&e.to_string()]) + "\n",
                )),
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => continue,
            }
        }
        stdout.finish(true, &mut emit);
        stderr.finish(false, &mut emit);
        // Beide Pipes können vor dem Prozessende schließen.
        let status = process.join().expect("script worker panicked")?;
        status
            .code()
            .ok_or_else(|| tr_fmt(lang, "runner_exit", &[&status.to_string()]))
    })
}

fn read_pipe(stdout: bool, tx: SyncSender<(bool, io::Result<Vec<u8>>)>) -> io::Result<Stdio> {
    let (mut pipe, writer) = io::pipe()?;
    thread::Builder::new().spawn(move || {
        let mut buf = [0; 8192];
        loop {
            match pipe.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if tx.send((stdout, Ok(buf[..n].to_vec()))).is_err() {
                        // Auch nach einem Fehler im Ausgabe-Callback soll das
                        // Skript weiter schreiben können.
                        let _ = io::copy(&mut pipe, &mut io::sink());
                        break;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    let _ = tx.send((stdout, Err(e)));
                    break;
                }
            }
        }
    })?;
    Ok(writer.into())
}

#[derive(Default)]
struct Lines {
    pending: Vec<u8>,
    truncated: bool,
}

impl Lines {
    // Erst am Zeilenende decodieren, damit über Puffergrenzen verteilte
    // UTF-8-Zeichen und Fortschrittsmeldungen vollständig bleiben.
    fn feed(&mut self, data: &[u8], stdout: bool, emit: &mut impl FnMut(Event)) {
        const LIMIT: usize = 16 * 1024;
        let mut output = String::new();
        for part in data.split_inclusive(|&b| b == b'\n') {
            self.pending.extend_from_slice(part);
            if self.pending.len() > LIMIT {
                let mut cut = self.pending.len() - LIMIT / 2;
                // Den Auszug nicht mit einem UTF-8-Fortsetzungsbyte beginnen.
                while matches!(self.pending.get(cut), Some(0x80..=0xbf)) {
                    cut += 1;
                }
                self.pending.drain(..cut);
                self.truncated = true;
            }
            let Some(line) = self.pending.strip_suffix(b"\n") else {
                continue;
            };
            let line = String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line));
            if self.truncated {
                output.push('…');
            }
            if let Some(percent) = progress(&line).filter(|_| stdout && !self.truncated) {
                if !output.is_empty() {
                    emit(Event::Output(std::mem::take(&mut output)));
                }
                emit(Event::Progress(percent));
            } else {
                output.push_str(&line);
                output.push('\n');
            }
            self.pending.clear();
            self.truncated = false;
        }
        if !output.is_empty() {
            emit(Event::Output(output));
        }
    }

    fn finish(&mut self, stdout: bool, emit: &mut impl FnMut(Event)) {
        if self.truncated || !self.pending.is_empty() {
            self.feed(b"\n", stdout, emit);
        }
    }
}

fn progress(line: &str) -> Option<u8> {
    let digits = line.strip_prefix("PROGRESS ")?;
    if digits.len() > 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|&value| value <= 100)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn file_and_named_values_are_separate_arguments_in_the_script_directory() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("Prüfung & Bericht.ps1");
        let exe = temp.path().join("pwsh");
        let value = "Müller $(exit 4); \"a b\" | & '$x'";
        let cmd = command(
            &exe,
            &path,
            &[
                ("Name".into(), value.into()),
                ("Format".into(), "csv".into()),
            ],
        );
        assert_eq!(cmd.get_program(), exe);
        assert_eq!(cmd.get_current_dir(), Some(temp.path()));
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            [
                "-NoProfile",
                "-NonInteractive",
                "-File",
                path.to_str().unwrap(),
                "-Name",
                value,
                "-Format",
                "csv",
            ]
        );
    }

    #[test]
    fn runtime_lookup_ignores_relative_path_entries() {
        let temp = tempfile::tempdir_in(".").unwrap();
        let dir = temp.path().canonicalize().unwrap();
        let name = format!("pwsh{}", std::env::consts::EXE_SUFFIX);
        let exe = dir.join(name);
        fs::write(&exe, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(pwsh(dir.file_name().unwrap()), None);
        assert_eq!(pwsh(dir.as_os_str()), Some(exe));
    }

    #[test]
    fn missing_file_and_wrong_extension_fail_before_runtime_lookup() {
        let temp = tempfile::tempdir().unwrap();
        let txt = temp.path().join("report.txt");
        fs::write(&txt, "").unwrap();
        for path in [txt, temp.path().join("missing.ps1")] {
            for lang in Language::all() {
                let err = run(&path, &[], lang, |_| panic!()).unwrap_err();
                assert!(err.contains(path.to_str().unwrap()), "{err}");
                assert!(!err.contains("runner_"), "{err}");
            }
        }
    }

    #[test]
    fn reports_a_start_failure_in_the_selected_language() {
        let temp = tempfile::tempdir().unwrap();
        let run = |lang| {
            let cmd = Command::new(temp.path().join("missing-pwsh.exe"));
            execute(cmd, lang, |_| panic!()).unwrap_err()
        };
        assert!(run(Language::En).contains("could not start"));
        assert!(run(Language::De).contains("nicht gestartet"));
    }

    #[test]
    fn only_complete_explicit_progress_lines_on_stdout_are_consumed() {
        let mut lines = Lines::default();
        let mut events = Vec::new();
        let mut emit = |event| events.push(event);
        lines.feed(b"PROGRE", true, &mut emit);
        lines.feed(b"SS 45\r\nPROGRESS 0\n", true, &mut emit);
        for text in [
            "PROGRESS 101",
            "PROGRESS -1",
            "PROGRESS +2",
            "PROGRESS 3.5",
            "PROGRESS 40%",
            "PROGRESS  5",
            "xPROGRESS 12",
            "PROGRESS 13 extra",
        ] {
            lines.feed(format!("{text}\n").as_bytes(), true, &mut emit);
        }
        lines.feed(b"PROGRESS 9\n", false, &mut emit);
        lines.feed(b"PROGRESS 100", true, &mut emit);
        lines.finish(true, &mut emit);
        assert_eq!(
            events,
            [
                Event::Progress(45),
                Event::Progress(0),
                Event::Output("PROGRESS 101\n".into()),
                Event::Output("PROGRESS -1\n".into()),
                Event::Output("PROGRESS +2\n".into()),
                Event::Output("PROGRESS 3.5\n".into()),
                Event::Output("PROGRESS 40%\n".into()),
                Event::Output("PROGRESS  5\n".into()),
                Event::Output("xPROGRESS 12\n".into()),
                Event::Output("PROGRESS 13 extra\n".into()),
                Event::Output("PROGRESS 9\n".into()),
                Event::Progress(100),
            ]
        );
    }

    #[test]
    fn oversized_line_keeps_a_bounded_tail_and_split_utf8_survives() {
        let mut lines = Lines::default();
        let mut events = Vec::new();
        let mut emit = |event| events.push(event);
        for _ in 0..1024 {
            lines.feed(&[b'x'; 8192], true, &mut emit);
            assert!(lines.pending.len() <= 32_768);
        }
        lines.feed(b"PROGRESS 88\nGr\xc3", true, &mut emit);
        lines.feed(b"\xbc\xc3\x9fe\r\n", true, &mut emit);
        let Event::Output(line) = &events[0] else {
            panic!()
        };
        assert!(line.len() < 33_000 && line.ends_with("PROGRESS 88\n"));
        assert_eq!(events[1..], [Event::Output("Grüße\n".into())]);
    }

    #[test]
    fn truncation_does_not_leave_fragments_of_utf8_characters() {
        let mut lines = Lines::default();
        let mut events = Vec::new();
        let data = "€".repeat(8192) + "\n";
        for bytes in data.as_bytes().chunks(8192) {
            lines.feed(bytes, true, &mut |event| events.push(event));
        }
        let [Event::Output(text)] = events.as_slice() else {
            panic!()
        };
        assert!(text.starts_with("…€") && text.ends_with("€\n"));
        assert!(!text.contains(char::REPLACEMENT_CHARACTER));
    }

    #[cfg(unix)]
    fn simulated(script: &str, emit: impl FnMut(Event)) -> Result<i32, String> {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", script]);
        execute(cmd, Language::En, emit)
    }

    #[cfg(unix)]
    #[test]
    fn progress_reaches_the_caller_while_the_process_is_still_running() {
        let temp = tempfile::tempdir().unwrap();
        let mut cmd = Command::new("/bin/sh");
        cmd.current_dir(temp.path()).args([
            "-c",
            "echo 'PROGRESS 10'; for i in 1 2 3 4 5; do \
             test -f received && exit 0; sleep 0.2; done; exit 1",
        ]);
        let code = execute(cmd, Language::En, |event| {
            if event == Event::Progress(10) {
                fs::write(temp.path().join("received"), "").unwrap();
            }
        })
        .unwrap();
        assert_eq!(code, 0);
    }

    #[cfg(unix)]
    #[test]
    fn signal_termination_does_not_count_as_success() {
        let err = simulated("kill -TERM $$", |_| {}).unwrap_err();
        assert!(err.contains("without an exit code"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn drains_both_full_pipes_and_preserves_nonzero_exit_and_unterminated_diagnostics() {
        let mut events = Vec::new();
        let code = simulated(
            "head -c 1000000 /dev/zero >&2; printf 'problem' >&2; \
             head -c 1000000 /dev/zero; printf 'ok\\nPROGRESS 83\\n'; exit 7",
            |event| events.push(event),
        )
        .unwrap();
        assert_eq!(code, 7);
        assert!(events.contains(&Event::Progress(83)));
        for tail in ["ok\n", "problem\n"] {
            assert!(events
                .iter()
                .any(|e| matches!(e, Event::Output(s) if s.ends_with(tail))));
        }
    }

    #[cfg(unix)]
    #[test]
    fn closed_pipes_do_not_signal_success_before_the_process_exits() {
        let code = simulated("exec 1>&- 2>&-; sleep 0.1; exit 5", |_| {}).unwrap();
        assert_eq!(code, 5);
    }

    #[cfg(unix)]
    #[test]
    fn an_output_callback_panic_cannot_release_the_job_while_the_process_is_running() {
        let temp = tempfile::tempdir().unwrap();
        let result = std::panic::catch_unwind(|| {
            let mut cmd = Command::new("/bin/sh");
            cmd.current_dir(temp.path()).args([
                "-c",
                "echo started; sleep 0.2; head -c 1000000 /dev/zero && echo done > finished",
            ]);
            execute(cmd, Language::En, |_| panic!("output callback failed"))
        });
        assert!(result.is_err());
        assert!(temp.path().join("finished").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn an_inherited_pipe_cannot_hold_up_completion() {
        let start = Instant::now();
        let mut events = Vec::new();
        let code = simulated("printf done; sleep 5 & exit 0", |e| events.push(e)).unwrap();
        assert_eq!(code, 0);
        assert_eq!(events, [Event::Output("done\n".into())]);
        assert!(start.elapsed() < Duration::from_secs(4));
    }
}
