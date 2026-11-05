//! `cargo xtask install-hooks`: point git at the versioned hooks in `.githooks/`.

use std::process::Command;

use crate::util::{self, Result};

pub fn install() -> Result<()> {
    let root = util::root();
    let hook = root.join(".githooks/pre-commit");
    if !hook.is_file() {
        return Err(format!("{} is missing", hook.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perm = std::fs::metadata(&hook)
            .map_err(|e| e.to_string())?
            .permissions();
        if perm.mode() & 0o111 != 0o111 {
            perm.set_mode(perm.mode() | 0o755);
            std::fs::set_permissions(&hook, perm).map_err(|e| e.to_string())?;
        }
    }
    util::run(Command::new("git").current_dir(&root).args([
        "config",
        "core.hooksPath",
        ".githooks",
    ]))?;
    eprintln!("hooks installed: git now runs .githooks/pre-commit (bypass with --no-verify)");
    Ok(())
}
