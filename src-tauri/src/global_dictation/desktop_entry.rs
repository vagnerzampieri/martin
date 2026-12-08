use std::path::Path;

pub const FILE_NAME: &str = "com.nuuvem.martin.desktop";

pub fn contents(exe: &Path) -> String {
    let exe = exe.display();
    let exec = if exe.to_string().contains(' ') {
        format!("\"{exe}\"")
    } else {
        exe.to_string()
    };
    format!("[Desktop Entry]\nType=Application\nName=Martin\nExec={exec}\nNoDisplay=true\n")
}

/// GNOME only keeps a global-shortcut bind for apps that have a `.desktop`
/// file matching the app id, so it must exist before the portal is used.
pub fn ensure(applications_dir: &Path, exe: &Path) -> Result<bool, String> {
    let path = applications_dir.join(FILE_NAME);
    let wanted = contents(exe);
    if std::fs::read_to_string(&path).is_ok_and(|current| current == wanted) {
        return Ok(false);
    }
    std::fs::create_dir_all(applications_dir).map_err(|e| e.to_string())?;
    std::fs::write(&path, wanted).map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn desktop_entry_contents_has_exec_and_is_hidden() {
        let text = contents(Path::new("/opt/martin/martin"));
        assert!(text.contains("Exec=/opt/martin/martin"));
        assert!(text.contains("NoDisplay=true"));
    }

    #[test]
    fn ensure_writes_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let exe = Path::new("/opt/martin/martin");
        assert_eq!(ensure(dir.path(), exe), Ok(true));
        let written = std::fs::read_to_string(dir.path().join(FILE_NAME)).unwrap();
        assert_eq!(written, contents(exe));
    }

    #[test]
    fn ensure_is_noop_when_up_to_date() {
        let dir = tempfile::tempdir().unwrap();
        let exe = Path::new("/opt/martin/martin");
        ensure(dir.path(), exe).unwrap();
        assert_eq!(ensure(dir.path(), exe), Ok(false));
    }

    #[test]
    fn ensure_rewrites_when_exe_changed() {
        let dir = tempfile::tempdir().unwrap();
        ensure(dir.path(), Path::new("/opt/a/martin")).unwrap();
        let b = Path::new("/opt/b/martin");
        assert_eq!(ensure(dir.path(), b), Ok(true));
        let written = std::fs::read_to_string(dir.path().join(FILE_NAME)).unwrap();
        assert_eq!(written, contents(b));
    }
}
