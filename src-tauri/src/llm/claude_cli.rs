use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Looks `claude` up on `PATH` the way a shell would, without spawning one.
pub fn is_available() -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    find_in_path("claude", &path, &executable_extensions()).is_some()
}

/// First `<dir>/<name><extension>` that is an executable file, trying the
/// directories of `path_var` in order and, within each, `extensions` in order.
fn find_in_path(name: &str, path_var: &OsStr, extensions: &[OsString]) -> Option<PathBuf> {
    std::env::split_paths(path_var)
        .flat_map(|dir| {
            extensions.iter().map(move |ext| {
                let mut file = OsString::from(name);
                file.push(ext);
                dir.join(file)
            })
        })
        .find(|candidate| is_executable(candidate))
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// Windows resolves `claude` to `claude.exe`, `claude.cmd`… following
/// `PATHEXT`; elsewhere the name is used as is.
#[cfg(windows)]
fn executable_extensions() -> Vec<OsString> {
    let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string());
    pathext
        .split(';')
        .filter(|ext| !ext.is_empty())
        .map(OsString::from)
        .collect()
}

#[cfg(not(windows))]
fn executable_extensions() -> Vec<OsString> {
    vec![OsString::new()]
}

/// `--` ends the options, so a prompt that starts with "-" (a Markdown list,
/// say) is read as the prompt and not as an unknown option.
fn prompt_args(prompt: &str) -> [&str; 3] {
    ["-p", "--", prompt]
}

pub fn complete(prompt: &str) -> Result<String, String> {
    let output = Command::new("claude")
        .args(prompt_args(prompt))
        .output()
        .map_err(|e| format!("Failed to run claude CLI: {}", e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("claude CLI failed: {}", stderr));
    }

    let summary = String::from_utf8(output.stdout)
        .map_err(|e| format!("Invalid UTF-8 from claude CLI: {}", e))?;

    Ok(summary.trim().to_string())
}

#[cfg(test)]
mod prompt_args_tests {
    use super::*;

    #[test]
    fn prompt_goes_after_the_end_of_options_marker() {
        assert_eq!(
            prompt_args("- Liste os tópicos"),
            ["-p", "--", "- Liste os tópicos"]
        );
    }
}

#[cfg(all(test, unix))]
mod path_lookup_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn executable(dir: &Path, name: &str, mode: u32) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, "").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        path
    }

    fn no_extension() -> Vec<OsString> {
        vec![OsString::new()]
    }

    #[test]
    fn finds_an_executable_in_a_path_directory() {
        let empty = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let claude = executable(dir.path(), "claude", 0o755);
        let path = std::env::join_paths([empty.path(), dir.path()]).unwrap();
        assert_eq!(find_in_path("claude", &path, &no_extension()), Some(claude));
    }

    #[test]
    fn skips_a_file_without_execute_permission() {
        let dir = tempfile::tempdir().unwrap();
        executable(dir.path(), "claude", 0o644);
        assert_eq!(
            find_in_path("claude", dir.path().as_os_str(), &no_extension()),
            None
        );
    }

    #[test]
    fn skips_a_directory_with_the_same_name() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("claude")).unwrap();
        assert_eq!(
            find_in_path("claude", dir.path().as_os_str(), &no_extension()),
            None
        );
    }

    #[test]
    fn tries_extensions_in_order() {
        let extensions = vec![OsString::from(".exe"), OsString::from(".cmd")];
        let dir = tempfile::tempdir().unwrap();
        let cmd = executable(dir.path(), "claude.cmd", 0o755);
        assert_eq!(
            find_in_path("claude", dir.path().as_os_str(), &extensions),
            Some(cmd)
        );
        let exe = executable(dir.path(), "claude.exe", 0o755);
        assert_eq!(
            find_in_path("claude", dir.path().as_os_str(), &extensions),
            Some(exe)
        );
    }

    #[test]
    fn returns_none_when_absent_or_path_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            find_in_path("claude", dir.path().as_os_str(), &no_extension()),
            None
        );
        assert_eq!(
            find_in_path("claude", OsStr::new(""), &no_extension()),
            None
        );
    }
}
