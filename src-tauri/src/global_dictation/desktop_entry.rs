use std::path::Path;

pub const FILE_NAME: &str = "com.nuuvem.martin.desktop";

const EXEC_RESERVED: &str = " \t\n\"'\\><~|&;$*?#()`";

/// Escapes one Exec argument per the Desktop Entry spec: quote when it has
/// reserved characters, backslash-escape `"`, `` ` ``, `$` and `\` inside the
/// quotes, double every backslash for the string-value layer, and `%` as `%%`.
fn escape_exec_arg(arg: &str) -> String {
    let quoted = arg.chars().any(|c| EXEC_RESERVED.contains(c));
    let mut out = String::new();
    for c in arg.chars() {
        match c {
            '%' => out.push_str("%%"),
            '"' | '`' | '$' | '\\' if quoted => {
                out.push_str("\\\\");
                if c == '\\' {
                    out.push_str("\\\\");
                } else {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    if quoted {
        format!("\"{out}\"")
    } else {
        out
    }
}

pub fn contents(exe: &Path) -> String {
    let exec = escape_exec_arg(&exe.to_string_lossy());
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
    fn exec_plain_path_is_unchanged() {
        assert_eq!(escape_exec_arg("/opt/martin/martin"), "/opt/martin/martin");
    }

    #[test]
    fn exec_path_with_space_is_quoted() {
        assert_eq!(
            escape_exec_arg("/opt/my app/martin"),
            "\"/opt/my app/martin\""
        );
    }

    #[test]
    fn exec_percent_is_doubled() {
        assert_eq!(escape_exec_arg("/opt/100%/martin"), "/opt/100%%/martin");
    }

    #[test]
    fn exec_quote_and_dollar_are_escaped_for_both_layers() {
        assert_eq!(escape_exec_arg("/a\"b$c"), "\"/a\\\\\"b\\\\$c\"");
    }

    #[test]
    fn exec_backslash_is_quadrupled_inside_quotes() {
        assert_eq!(escape_exec_arg("/a\\b"), "\"/a\\\\\\\\b\"");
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
