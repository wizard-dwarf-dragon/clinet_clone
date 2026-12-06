//! The run log: everything the client prints, kept on disk, the job `run.sh` used to do with `tee`
//! and `grep`. Starting the binary directly now leaves the same two files:
//!
//! - `logs/run_<stamp>.log`: stdout and stderr together, as they appeared on screen, with
//!   `logs/latest.log` linked to the newest.
//! - `logs/errors_<stamp>.log`: only the addon/Lua failures and crashes (a warning or error
//!   naming `ui_script`, a line naming `panicked` or `RUST_BACKTRACE`, or one starting `thread `)
//!   and up to 6 lines after each (stopping at the next log line), where a Lua traceback or a
//!   panic's message is.
//!   `logs/errors.log` links to the newest.
//!
//! `logs/` sits beside the state folder ([`crate::local_state::home`]): the project folder on a
//! dev build, beside the binary on a player build. A capture run, which has no state folder,
//! writes no log. `BENILLA_RUN_LOG=0` turns it off.
//!
//! How: file descriptors 1 and 2 are pointed at a pipe, and a thread copies the pipe to the
//! terminal and to the files. The errors file is written as lines arrive, so a crash still leaves
//! it. [`finish`] (the guard's drop, or the stall backstop before `_exit`) points 1 and 2 back at
//! the terminal and waits for the thread to drain. A death that runs neither (a signal, an abort)
//! can lose whatever was still in the pipe.
//!
//! Unix only; elsewhere [`start`] does nothing and output goes to the console as before.

/// Turns the run log off for the guard's lifetime: dropping it calls [`finish`].
pub(crate) struct RunLog(());

impl Drop for RunLog {
    fn drop(&mut self) {
        finish();
    }
}

/// Start logging this run, or `None` when there is nowhere to write (capture run, opted out,
/// not Unix) or a step failed, in which case output simply stays on the terminal.
pub(crate) fn start() -> Option<RunLog> {
    if std::env::var("BENILLA_RUN_LOG").is_ok_and(|v| v == "0") {
        return None;
    }
    let dir = crate::local_state::home()?.parent()?.join("logs");
    imp::start(&dir).map(|()| RunLog(()))
}

/// Stop logging: restore the terminal, wait (briefly) for the copy thread to drain, and print
/// the errors summary `run.sh` printed. Safe to call more than once and from any thread; it takes
/// no lock another thread could be holding, so the stall backstop may call it.
pub(crate) fn finish() {
    imp::finish();
}

/// Does this line start an entry in the errors file? A crash (`panicked`, `RUST_BACKTRACE`, a
/// line starting `thread `), or a script failure: a `WARN` or `ERROR` log line naming
/// `ui_script`. Every log line from the script modules names `ui_script` in its target, so the
/// level is what tells a Lua error from the interface's ordinary progress lines.
fn is_error_line(line: &[u8]) -> bool {
    let has = |needle: &[u8]| line.windows(needle.len()).any(|w| w == needle);
    line.starts_with(b"thread ")
        || has(b"panicked")
        || has(b"RUST_BACKTRACE")
        || (has(b"ui_script") && matches!(log_level(line), Some(b"WARN" | b"ERROR")))
}

/// A log line's level: the word after its timestamp (`2026-…Z  WARN target: …`), read past the
/// terminal colour codes the logger adds. `None` for a line that is not a log line.
fn log_level(line: &[u8]) -> Option<&[u8]> {
    let mut words = line
        .split(|&b| b == b' ')
        .map(strip_colour)
        .filter(|w| !w.is_empty());
    let stamp = words.next()?;
    if !(stamp.first()?.is_ascii_digit() && stamp.ends_with(b"Z")) {
        return None;
    }
    words.next()
}

/// A word without the `ESC [ … m` colour codes around it (the logger only adds them at its ends).
fn strip_colour(mut w: &[u8]) -> &[u8] {
    while let Some(rest) = w.strip_prefix(b"\x1b[") {
        w = rest
            .iter()
            .position(|&b| b == b'm')
            .map_or(&[][..], |i| &rest[i + 1..]);
    }
    if let Some(i) = w.iter().position(|&b| b == 0x1b) {
        w = &w[..i];
    }
    w
}

/// Lines kept after each error line: its continuation (a Lua traceback, a panic's message), up
/// to this many, ending early at the next log line, which belongs to something else.
const AFTER: usize = 6;

/// The errors-file filter, fed whole lines.
#[derive(Default)]
struct ErrorFilter {
    after: usize,
    lines: usize,
}

impl ErrorFilter {
    /// Whether `line` belongs in the errors file.
    fn keep(&mut self, line: &[u8]) -> bool {
        if is_error_line(line) {
            self.after = AFTER;
        } else if self.after > 0 && log_level(line).is_none() {
            self.after -= 1;
        } else {
            self.after = 0;
            return false;
        }
        if line.iter().any(|b| !b.is_ascii_whitespace()) {
            self.lines += 1;
        }
        true
    }
}

#[cfg(unix)]
mod imp {
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::fd::{FromRawFd, RawFd};
    use std::path::{Path, PathBuf};
    use std::sync::mpsc;
    use std::sync::Mutex;
    use std::time::Duration;

    use super::ErrorFilter;

    struct Active {
        saved_out: RawFd,
        saved_err: RawFd,
        done: mpsc::Receiver<usize>,
        errors: PathBuf,
    }

    static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

    /// How long [`finish`] waits for the copy thread: a child process that inherited the pipe
    /// (a dialog helper) keeps it open, and an exit must not wait on that.
    const DRAIN_WAIT: Duration = Duration::from_secs(2);

    pub(super) fn start(dir: &Path) -> Option<()> {
        std::fs::create_dir_all(dir).ok()?;
        let stamp = stamp();
        let run_name = format!("run_{stamp}.log");
        let err_name = format!("errors_{stamp}.log");
        let run_file = File::create(dir.join(&run_name)).ok()?;
        let err_path = dir.join(&err_name);
        let err_file = File::create(&err_path).ok()?;
        relink(dir, &run_name, "latest.log");
        relink(dir, &err_name, "errors.log");

        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
        let mut fds = [0 as RawFd; 2];
        // SAFETY: plain fd syscalls on descriptors this function owns or the process's own 1/2;
        // every failure unwinds what was done before it.
        unsafe {
            if libc::pipe(fds.as_mut_ptr()) != 0 {
                return None;
            }
            let [read_end, write_end] = fds;
            libc::fcntl(read_end, libc::F_SETFD, libc::FD_CLOEXEC);
            let saved_out = libc::dup(1);
            let saved_err = libc::dup(2);
            if saved_out < 0 || saved_err < 0 {
                for fd in [read_end, write_end, saved_out, saved_err] {
                    if fd >= 0 {
                        libc::close(fd);
                    }
                }
                return None;
            }
            libc::fcntl(saved_out, libc::F_SETFD, libc::FD_CLOEXEC);
            libc::fcntl(saved_err, libc::F_SETFD, libc::FD_CLOEXEC);
            // The terminal copy goes through its own descriptor, so restoring 1 and 2 in
            // `finish` cannot close it under the thread.
            let term_fd = libc::dup(saved_out);
            if term_fd < 0 || libc::dup2(write_end, 1) < 0 || libc::dup2(write_end, 2) < 0 {
                libc::dup2(saved_out, 1);
                libc::dup2(saved_err, 2);
                for fd in [read_end, write_end, saved_out, saved_err, term_fd] {
                    if fd >= 0 {
                        libc::close(fd);
                    }
                }
                return None;
            }
            libc::close(write_end);

            let pipe = File::from_raw_fd(read_end);
            let term = File::from_raw_fd(term_fd);
            let (tx, rx) = mpsc::channel();
            let spawned = std::thread::Builder::new()
                .name("run-log".into())
                .spawn(move || {
                    let n = copy(pipe, term, run_file, err_file);
                    let _ = tx.send(n);
                });
            if spawned.is_err() {
                libc::dup2(saved_out, 1);
                libc::dup2(saved_err, 2);
                libc::close(saved_out);
                libc::close(saved_err);
                return None;
            }
            *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Active {
                saved_out,
                saved_err,
                done: rx,
                errors: err_path,
            });
        }
        println!("run log: {}", dir.join(&run_name).display());
        Some(())
    }

    /// The copy loop: pipe -> terminal + run file, whole lines -> the errors filter. Returns the
    /// errors file's line count at end of input.
    fn copy(mut pipe: File, mut term: File, mut run: File, mut errors: File) -> usize {
        let mut filter = ErrorFilter::default();
        let mut buf = [0u8; 16 * 1024];
        let mut partial: Vec<u8> = Vec::new();
        loop {
            let n = match pipe.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            let chunk = &buf[..n];
            let _ = term.write_all(chunk);
            let _ = run.write_all(chunk);
            partial.extend_from_slice(chunk);
            let mut start = 0;
            while let Some(nl) = partial[start..].iter().position(|&b| b == b'\n') {
                let line = &partial[start..=start + nl];
                if filter.keep(line) {
                    let _ = errors.write_all(line);
                }
                start += nl + 1;
            }
            partial.drain(..start);
        }
        if !partial.is_empty() && filter.keep(&partial) {
            let _ = errors.write_all(&partial);
            let _ = errors.write_all(b"\n");
        }
        let _ = run.flush();
        let _ = errors.flush();
        filter.lines
    }

    pub(super) fn finish() {
        let Some(active) = ACTIVE.try_lock().ok().and_then(|mut a| a.take()) else {
            return;
        };
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
        // SAFETY: restores the descriptors `start` saved; closing the pipe's last write ends is
        // what lets the copy thread see end of input.
        unsafe {
            libc::dup2(active.saved_out, 1);
            libc::dup2(active.saved_err, 2);
            libc::close(active.saved_out);
            libc::close(active.saved_err);
        }
        match active.done.recv_timeout(DRAIN_WAIT) {
            Ok(0) => println!("run log: no addon or Lua errors logged"),
            Ok(n) => println!(
                "run log: {n} error line(s) → {}  (linked as logs/errors.log)",
                active.errors.display()
            ),
            Err(_) => {} // still held open elsewhere; the files are flushed as written
        }
    }

    /// Point `dir/link` at `target` (a name in `dir`), replacing any old link in one step.
    fn relink(dir: &Path, target: &str, link: &str) {
        let tmp = dir.join(format!(".{link}.{}", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        if std::os::unix::fs::symlink(target, &tmp).is_ok()
            && std::fs::rename(&tmp, dir.join(link)).is_err()
        {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    /// Local time as `2026-12-05_20-29-58`, `run.sh`'s `date +%Y-%m-%d_%H-%M-%S`.
    fn stamp() -> String {
        // SAFETY: `time` and `localtime_r` write only the locals passed in.
        unsafe {
            let now = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&now, &mut tm).is_null() {
                return format!("{now}");
            }
            format!(
                "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
                tm.tm_year + 1900,
                tm.tm_mon + 1,
                tm.tm_mday,
                tm.tm_hour,
                tm.tm_min,
                tm.tm_sec
            )
        }
    }
}

#[cfg(not(unix))]
mod imp {
    pub(super) fn start(_dir: &std::path::Path) -> Option<()> {
        None
    }
    pub(super) fn finish() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(lines: &[&str]) -> Vec<String> {
        let mut f = ErrorFilter::default();
        lines
            .iter()
            .filter(|l| f.keep(l.as_bytes()))
            .map(|l| l.to_string())
            .collect()
    }

    /// A log line as the logger writes it to a terminal, colour codes included.
    const LUA_ERROR: &str = "\x1b[2m2026-12-06T04:03:34.712751Z\x1b[0m \x1b[33m WARN\x1b[0m \
        \x1b[1msystem\x1b[0m: benilla_app::ui_script::extract: ui_script: runtime error: \
        Blizzard_InspectUI\\InspectTalentsFrame.lua:82: attempt to index nil";

    #[test]
    fn the_filter_keeps_a_lua_error_and_six_lines_after() {
        let mut input = vec!["boot", LUA_ERROR];
        let tail = ["t1", "t2", "t3", "t4", "t5", "t6", "t7 dropped"];
        input.extend(tail);
        let kept = run(&input);
        assert_eq!(kept.len(), 7, "{kept:?}");
        assert_eq!(kept[0], input[1]);
        assert_eq!(kept.last().unwrap(), "t6");
    }

    #[test]
    fn a_panic_and_its_thread_line_are_kept() {
        let kept = run(&[
            "fine",
            "thread 'main' panicked at src/x.rs:1:1:",
            "boom",
            "note: run with `RUST_BACKTRACE=1`",
        ]);
        assert_eq!(kept.len(), 3, "{kept:?}");
    }

    #[test]
    fn an_ordinary_run_keeps_nothing() {
        assert!(run(&["INFO render: up", "normal maps: 53805 indexed"]).is_empty());
    }

    /// The script modules' progress lines name `ui_script` in their target at INFO: they are not
    /// failures, with or without colour.
    #[test]
    fn script_progress_at_info_is_not_an_error() {
        let coloured = "\x1b[2m2026-12-06T19:55:30.684314Z\x1b[0m \x1b[32m INFO\x1b[0m \
            \x1b[1msystem\x1b[0m: benilla_app::ui_script::lifecycle: ui_script: loaded";
        let plain = "2026-12-06T19:55:30.684314Z  INFO benilla_app::ui_script: ui_script: up";
        assert!(run(&[coloured, plain]).is_empty());
    }

    #[test]
    fn a_script_error_at_either_level_with_or_without_colour_is_kept() {
        for line in [
            LUA_ERROR,
            "2026-12-06T04:03:34.712751Z  WARN benilla_app::ui_script: ui_script: chunk failed",
            "2026-12-06T04:03:34.712751Z ERROR benilla_app::ui_script: ui_script: VM init failed",
        ] {
            assert!(is_error_line(line.as_bytes()), "{line}");
        }
        assert!(!is_error_line(
            b"2026-12-06T04:03:34Z  WARN benilla_world::zone: late map"
        ));
    }

    /// The tail is the error's own continuation: the next log line is about something else.
    #[test]
    fn the_next_log_line_ends_the_tail() {
        let kept = run(&[
            LUA_ERROR,
            "stack traceback:",
            "\t[C]: in function 'error'",
            "2026-12-06T04:03:34.800000Z  INFO benilla_world::terrain: chunk loaded",
            "not a continuation any more",
        ]);
        assert_eq!(kept.len(), 3, "{kept:?}");
    }

    #[test]
    fn an_error_inside_the_tail_extends_it() {
        let mut lines = vec!["x panicked"];
        lines.extend(["a"; 5]);
        lines.push(LUA_ERROR);
        lines.extend(["b"; 6]);
        lines.push("gone");
        let kept = run(&lines);
        assert_eq!(kept.len(), 13, "{kept:?}");
    }
}
