//! A relocatable tarball: `folio-<v>-<arch>-linux/{bin,share}` (the CLI finds the data
//! tree at `<exe>/../share/folio/texmf`). zstd when available, else gzip.

use super::{arch, install, Format, Payload};
use crate::util::{self, Result};
use std::path::PathBuf;
use std::process::Command;

pub struct Tar;

impl Format for Tar {
    fn name(&self) -> &'static str {
        "tar"
    }

    fn build(&self, p: &Payload<'_>) -> Result<PathBuf> {
        let (machine, _) = arch();
        let dir = match p.binary {
            Some(_) => format!("{}-{}-{machine}-linux", p.tier.package(), p.version),
            None => format!("{}-{}", p.tier.package(), p.version),
        };
        let stage = p.work.join("tar");
        install(p, &stage.join(&dir), "bin", "share")?;
        let zstd = util::which("zstd").is_some();
        let out = p
            .out
            .join(format!("{dir}.tar.{}", if zstd { "zst" } else { "gz" }));
        let _ = std::fs::remove_file(&out);
        let mut tar = Command::new("tar");
        tar.current_dir(&stage)
            .args(["--sort=name", "--owner=0", "--group=0", "--numeric-owner"])
            .arg(format!("--mtime=@{}", p.epoch))
            .arg(if zstd {
                "--use-compress-program=zstd -19 -T0 -q"
            } else {
                "--use-compress-program=gzip -9n"
            })
            .arg("-cf")
            .arg(&out)
            .arg(&dir);
        util::run(&mut tar)?;
        Ok(out)
    }
}
