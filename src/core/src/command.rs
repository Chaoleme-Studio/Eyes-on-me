use std::env;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub const DEFAULT_MAX_OUTPUT_BYTES: u64 = 4 * 1024 * 1024;
const POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Checks whether an executable exists on `PATH` without spawning it.
pub fn command_in_path(name: &str) -> bool {
    let candidate = Path::new(name);
    if candidate.components().count() > 1 {
        return is_executable(candidate);
    }
    let Some(paths) = env::var_os("PATH") else {
        return false;
    };
    for dir in env::split_paths(&paths) {
        let full = dir.join(name);
        if is_executable(&full) {
            return true;
        }
        #[cfg(target_os = "windows")]
        {
            if is_executable(&dir.join(format!("{name}.exe"))) {
                return true;
            }
        }
    }
    false
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|meta| meta.is_file() && (meta.permissions().mode() & 0o111 != 0))
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// Runs a command with a hard timeout while draining stdout/stderr on background
/// threads so children emitting large outputs (e.g. `swaymsg -t get_tree`) never deadlock.
pub fn run_command_with_timeout(
    command: &mut Command,
    timeout: Duration,
    max_output_bytes: u64,
) -> Option<Output> {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = command.spawn().ok()?;
    let stdout_handle = child.stdout.take().map(|stream| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stream.take(max_output_bytes).read_to_end(&mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|stream| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stream.take(max_output_bytes).read_to_end(&mut buf);
            buf
        })
    });

    let started_at = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started_at.elapsed() < timeout => {
                thread::sleep(POLL_INTERVAL);
            }
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };

    let stdout = stdout_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let stderr = stderr_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();

    Some(Output {
        status,
        stdout,
        stderr,
    })
}

/// Convenience helper returning trimmed UTF-8 stdout when the command exits 0.
pub fn run_command_stdout(program: &str, args: &[&str], timeout: Duration) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    let output = run_command_with_timeout(&mut cmd, timeout, DEFAULT_MAX_OUTPUT_BYTES)?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_common_command_in_path_without_executing() {
        #[cfg(unix)]
        assert!(command_in_path("sh"));
        assert!(!command_in_path("definitely-nonexistent-eyes-binary-xyz"));
    }

    #[test]
    fn times_out_slow_command() {
        #[cfg(unix)]
        {
            let mut cmd = Command::new("sleep");
            cmd.arg("5");
            let result = run_command_with_timeout(&mut cmd, Duration::from_millis(80), 1024);
            assert!(result.is_none());
        }
    }

    #[test]
    fn drains_large_output_without_deadlock() {
        #[cfg(unix)]
        {
            let mut cmd = Command::new("sh");
            cmd.args([
                "-c",
                "head -c 131072 /dev/zero | tr '\\0' 'a'",
            ]);
            let output =
                run_command_with_timeout(&mut cmd, Duration::from_secs(3), 256 * 1024).unwrap();
            assert!(output.status.success());
            assert_eq!(output.stdout.len(), 131_072);
        }
    }
}
