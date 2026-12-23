//! Windows update handoff. The running app, its temporary copy and the new
//! app each wait for the next process to acknowledge startup before exiting.
use super::Asset;
use crate::i18n::{tr, tr_fmt, Language};
use crate::process::SpawnLocked;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io;
use std::os::windows::{
    ffi::{OsStrExt, OsStringExt},
    fs::OpenOptionsExt,
    io::{AsRawHandle, FromRawHandle, OwnedHandle},
};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::null;
use std::time::Duration;
use tempfile::TempDir;
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Storage::FileSystem::{ReplaceFileW, FILE_FLAG_DELETE_ON_CLOSE, FILE_SHARE_READ},
    System::Threading::{
        CreateEventW, OpenEventW, OpenProcess, QueryFullProcessImageNameW, SetEvent,
        WaitForMultipleObjects, WaitForSingleObject, EVENT_MODIFY_STATE, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    },
};

const PREFIX: &str = ".gitmanager-update-";
const HELPER: &str = "helper.exe";
const START_TIMEOUT_MS: u32 = 60_000;

fn workspace(folder: &Path) -> io::Result<TempDir> {
    tempfile::Builder::new()
        .prefix(PREFIX)
        .rand_bytes(24)
        .tempdir_in(folder)
}

fn valid_token(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .is_some_and(|id| id.len() == 24 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn parent(path: &Path) -> io::Result<&Path> {
    path.parent()
        .ok_or_else(|| io::ErrorKind::InvalidInput.into())
}

pub fn download(
    asset: &Asset,
    lang: Language,
    progress: impl FnMut(u64) -> bool,
) -> Result<TempDir, String> {
    let dir = std::env::current_exe()
        .and_then(|exe| workspace(parent(&exe)?))
        .map_err(|e| tr_fmt(lang, "update_write_error", &[&e.to_string()]))?;
    let response = ureq::get(&asset.url)
        .header("User-Agent", "gitmanager")
        .config()
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(300)))
        .timeout_recv_response(Some(Duration::from_secs(20)))
        .build()
        .call()
        .map_err(|e| tr_fmt(lang, "update_download_error", &[&e.to_string()]))?;
    if response.status() != 200 {
        return Err(tr_fmt(
            lang,
            "update_download_error",
            &[&response.status().to_string()],
        ));
    }
    let file = File::create_new(dir.path().join("new.exe"))
        .map_err(|e| tr_fmt(lang, "update_write_error", &[&e.to_string()]))?;
    asset
        .copy_verified(response.into_body().into_reader(), &file, progress)
        .and_then(|_| file.sync_all())
        .map_err(|e| {
            if e.kind() == io::ErrorKind::InvalidData {
                tr(lang, "update_integrity_error")
            } else {
                tr_fmt(lang, "update_download_error", &[&e.to_string()])
            }
        })?;
    Ok(dir)
}

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain([0]).collect()
}

fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: only called for newly opened process/event handles.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn event_name(token: &str) -> Vec<u16> {
    wide(format!("Local\\GitManager-{token}"))
}

fn listen(token: &str) -> io::Result<OwnedHandle> {
    let name = event_name(token);
    // SAFETY: NUL-terminated name and default security attributes.
    unsafe {
        let handle = CreateEventW(null(), 0, 0, name.as_ptr());
        let error = GetLastError();
        let event = owned(handle)?;
        if error == ERROR_ALREADY_EXISTS {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        Ok(event)
    }
}

fn signal(token: &str) -> io::Result<()> {
    let name = event_name(token);
    // SAFETY: the name and handle live through the corresponding calls.
    unsafe {
        let event = owned(OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()))?;
        if SetEvent(event.as_raw_handle()) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn wait(handle: &OwnedHandle, millis: u32) -> io::Result<bool> {
    // SAFETY: the caller keeps the handle open while waiting.
    match unsafe { WaitForSingleObject(handle.as_raw_handle(), millis) } {
        WAIT_OBJECT_0 => Ok(true),
        WAIT_TIMEOUT => Ok(false),
        _ => Err(io::Error::last_os_error()),
    }
}

fn launch(cmd: &mut Command, token: &str) -> io::Result<()> {
    let event = listen(token)?;
    let mut child = cmd.spawn_locked()?;
    let handles = [event.as_raw_handle(), child.as_raw_handle()];
    // SAFETY: both handles remain valid for the duration of the wait.
    let result = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, START_TIMEOUT_MS) };
    if result == WAIT_OBJECT_0 {
        return Ok(());
    }
    // Only the child just created by this call can be terminated on timeout.
    let error = match result {
        WAIT_TIMEOUT => io::ErrorKind::TimedOut.into(),
        1 => io::ErrorKind::UnexpectedEof.into(),
        _ => io::Error::last_os_error(),
    };
    if child.kill().is_ok() {
        let _ = child.wait();
    }
    Err(error)
}

pub fn prepare(dir: TempDir, asset: &Asset, lang: Language) -> io::Result<()> {
    let token = dir.path().file_name().unwrap().to_str().unwrap();
    let helper = dir.path().join(HELPER);
    fs::copy(std::env::current_exe()?, &helper)?;
    let mut cmd = Command::new(helper);
    cmd.arg("--apply-update")
        .arg(std::process::id().to_string())
        .arg(asset.size.to_string())
        .arg(&asset.sha256)
        .arg(lang.code());
    launch(&mut cmd, &format!("prepare-{token}"))?;
    // The helper now owns the directory, including any recovery backup.
    let _ = dir.keep();
    Ok(())
}

fn update_lock(folder: &Path) -> io::Result<File> {
    File::options()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(folder.join(".gitmanager-update.lock"))
}

// Derive the target from a live process handle. Never accept a destination
// path supplied on the command line, and keep the handle across PID reuse.
fn original(pid: u32) -> io::Result<(OwnedHandle, PathBuf)> {
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    // SAFETY: writable buffer in UTF-16 code units, process handle kept alive.
    unsafe {
        let process = owned(OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        ))?;
        if QueryFullProcessImageNameW(
            process.as_raw_handle(),
            PROCESS_NAME_WIN32,
            buf.as_mut_ptr(),
            &mut len,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok((
            process,
            PathBuf::from(OsString::from_wide(&buf[..len as usize])),
        ))
    }
}

fn replace(target: &Path, source: &Path, backup: Option<&Path>) -> io::Result<()> {
    let target = wide(target);
    let source = wide(source);
    let backup = backup.map(wide);
    for attempt in 0..=10 {
        // SAFETY: all paths are NUL-terminated and live throughout the call.
        if unsafe {
            ReplaceFileW(
                target.as_ptr(),
                source.as_ptr(),
                backup.as_ref().map_or(null(), |b| b.as_ptr()),
                0,
                null(),
                null(),
            )
        } != 0
        {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        // Only retry access denied / sharing violations, never partial moves.
        if attempt == 10 || !matches!(err.raw_os_error(), Some(5 | 32 | 33)) {
            return Err(err);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    unreachable!()
}

fn swap_and_start(
    target: &Path,
    dir: &Path,
    start: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let backup = dir.join("old.exe");
    if let Err(e) = replace(target, &dir.join("new.exe"), Some(&backup)) {
        // ERROR_UNABLE_TO_MOVE_REPLACEMENT_2 can leave only the backup.
        if !target.try_exists()? && backup.try_exists()? {
            fs::rename(&backup, target)?;
        }
        return Err(e);
    }
    if let Err(e) = start() {
        replace(target, &backup, None)?;
        return Err(e);
    }
    let _ = fs::remove_file(backup);
    Ok(())
}

fn verified_file(path: &Path, asset: &Asset) -> io::Result<File> {
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)?;
    asset.copy_verified(&file, io::sink(), |_| true)?;
    Ok(file)
}

fn apply(pid: u32, asset: Asset, lang: Language) -> io::Result<()> {
    let (process, target) = original(pid)?;
    let helper = std::env::current_exe()?;
    let dir = parent(&helper)?;
    let token = dir.file_name().and_then(OsStr::to_str).unwrap_or_default();
    let folder = parent(&target)?;
    if !valid_token(token)
        || helper.file_name() != Some(OsStr::new(HELPER))
        || parent(dir)?.canonicalize()? != folder.canonicalize()?
        || fs::read(&helper)? != fs::read(&target)?
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let _lock = update_lock(folder)?;
    let staged = dir.join("new.exe");
    verified_file(&staged, &asset)?;
    signal(&format!("prepare-{token}"))?;
    if !wait(&process, START_TIMEOUT_MS)? {
        return Err(io::ErrorKind::TimedOut.into());
    }

    let result = swap_and_start(&target, dir, || {
        // Recheck the installed bytes and deny writes/deletion through launch.
        let _verified = verified_file(&target, &asset)?;
        launch(
            Command::new(&target).arg("--update-ready").arg(token),
            token,
        )
    });
    if let Err(err) = result {
        let _ = fs::remove_file(staged);
        // Never start an unknown file after a partial replacement.
        if fs::read(&target)
            .ok()
            .is_some_and(|old| fs::read(&helper).is_ok_and(|copy| copy == old))
            && launch(
                Command::new(&target).arg("--update-rollback").arg(token),
                token,
            )
            .is_ok()
        {
            return Ok(());
        }
        rfd::MessageDialog::new()
            .set_title("GitManager")
            .set_level(rfd::MessageLevel::Error)
            .set_description(tr_fmt(
                lang,
                "update_recovery_error",
                &[&err.to_string(), &dir.display().to_string()],
            ))
            .show();
    }
    Ok(())
}

pub fn run_helper() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new("--apply-update")) {
        return false;
    }
    let result = (|| {
        let mut next = || args.next().and_then(|s| s.into_string().ok());
        let pid = next()?.parse().ok()?;
        let size = next()?.parse().ok()?;
        let sha256 = next()?;
        let lang = if next()? == "de" {
            Language::De
        } else {
            Language::En
        };
        Some(apply(
            pid,
            Asset {
                url: String::new(),
                size,
                sha256,
            },
            lang,
        ))
    })();
    if let Some(Err(e)) = result {
        eprintln!("GitManager update: {e}");
    }
    true
}

/// Called once after the first complete UI pass. A live, randomly named
/// event is required even for cleanup. Never recursively delete a directory.
pub fn acknowledge_start() {
    let mut args = std::env::args_os().skip(1);
    if !matches!(
        args.next().as_deref().and_then(OsStr::to_str),
        Some("--update-ready" | "--update-rollback")
    ) {
        return;
    }
    let Some(token) = args.next().and_then(|s| s.into_string().ok()) else {
        return;
    };
    if !valid_token(&token) || signal(&token).is_err() {
        return;
    }
    std::thread::spawn(move || {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let dir = exe.with_file_name(token);
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(100));
            if fs::remove_file(dir.join(HELPER)).is_ok() {
                let _ = fs::remove_dir(dir);
                break;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn commits_only_after_startup_and_keeps_custom_filename() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("Meine Repos ä.exe");
        let backup = dir.path().join("old.exe");
        fs::write(&target, b"old").unwrap();
        fs::write(dir.path().join("new.exe"), b"new").unwrap();
        let result = swap_and_start(&target, dir.path(), || {
            assert_eq!(fs::read(&target).unwrap(), b"new");
            assert_eq!(fs::read(&backup).unwrap(), b"old");
            Ok(())
        });
        result.unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert!(!backup.exists());
    }

    #[test]
    fn failed_launch_restores_original() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("Git Manager.exe");
        fs::write(&target, b"old").unwrap();
        fs::write(dir.path().join("new.exe"), b"new").unwrap();
        let result = swap_and_start(&target, dir.path(), || Err(io::ErrorKind::TimedOut.into()));
        assert!(result.is_err());
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert!(!dir.path().join("old.exe").exists());
    }

    #[test]
    fn locked_target_is_preserved_and_never_launched() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("locked.exe");
        let mut locked = File::options()
            .create_new(true)
            .write(true)
            .share_mode(0)
            .open(&target)
            .unwrap();
        locked.write_all(b"old").unwrap();
        fs::write(dir.path().join("new.exe"), b"new").unwrap();
        let result = swap_and_start(&target, dir.path(), || panic!("locked"));
        assert!(result.is_err());
        drop(locked);
        assert_eq!(fs::read(&target).unwrap(), b"old");
    }

    #[test]
    fn exclusive_update_lock_is_released_on_close() {
        let dir = tempfile::tempdir().unwrap();
        let lock = update_lock(dir.path()).unwrap();
        assert!(update_lock(dir.path()).is_err());
        drop(lock);
        assert!(update_lock(dir.path()).is_ok());
    }

    #[test]
    fn handoff_requires_an_active_listener_and_valid_directory_name() {
        let dir = workspace(&std::env::temp_dir()).unwrap();
        let token = dir.path().file_name().unwrap().to_str().unwrap();
        assert!(valid_token(token));
        for unsafe_path in [
            "..",
            ".gitmanager-update-abc/../abc",
            "C:\\folder",
            ".gitmanager-update-:stream",
        ] {
            assert!(!valid_token(unsafe_path));
        }
        assert!(signal(token).is_err());
        let event = listen(token).unwrap();
        signal(token).unwrap();
        assert!(wait(&event, 50).unwrap());
    }
}
