//! Release versions: the one place where folio's semver version (`Cargo.toml`,
//! `0.1.0-alpha.1`) is mapped to the Debian version (`0.1.0~alpha1`), the git tag
//! (`v0.1.0-alpha.1`), the APT suite and the PEP 440 version of the PyPI wheels
//! (`0.1.0a1`; RELEASING.md).
//!
//! Debian sorts `~` before everything, even the end of the string, so
//! `0.1.0~alpha1 < 0.1.0~beta1 < 0.1.0~rc1 < 0.1.0`: the final release supersedes every
//! pre-release. A semver pre-release written as `0.1.0-alpha.1` would instead be read by
//! dpkg as upstream `0.1.0` with Debian revision `alpha.1`, which sorts *after* `0.1.0`.

use crate::util::Result;

/// The pre-release channels folio uses, in release order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Channel {
    Alpha,
    Beta,
    Rc,
    Stable,
}

impl Channel {
    /// The APT suite a release of this channel is published to (`publish.sh`).
    pub fn suite(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            _ => "alpha",
        }
    }
}

/// A parsed `MAJOR.MINOR.PATCH[-(alpha|beta|rc).N][+BUILD]` version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub core: String,
    pub pre: Option<(Channel, u32)>,
    /// Build metadata (`dirty`); never part of a published release.
    pub build: Option<String>,
}

impl Version {
    pub fn parse(s: &str) -> Result<Version> {
        let bad = || {
            format!(
                "version `{s}` is not MAJOR.MINOR.PATCH[-(alpha|beta|rc).N][+BUILD] \
                 (xtask/src/dist/version.rs)"
            )
        };
        let (rest, build) = match s.split_once('+') {
            Some((r, b)) if !b.is_empty() && b.chars().all(|c| c.is_ascii_alphanumeric()) => {
                (r, Some(b.to_string()))
            }
            Some(_) => return Err(bad()),
            None => (s, None),
        };
        let (core, pre) = match rest.split_once('-') {
            Some((c, p)) => {
                let (name, n) = p.split_once('.').ok_or_else(bad)?;
                let ch = match name {
                    "alpha" => Channel::Alpha,
                    "beta" => Channel::Beta,
                    "rc" => Channel::Rc,
                    _ => return Err(bad()),
                };
                (c, Some((ch, n.parse().map_err(|_| bad())?)))
            }
            None => (rest, None),
        };
        let parts: Vec<&str> = core.split('.').collect();
        if parts.len() != 3
            || parts
                .iter()
                .any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()))
        {
            return Err(bad());
        }
        Ok(Version {
            core: core.to_string(),
            pre,
            build,
        })
    }

    pub fn channel(&self) -> Channel {
        self.pre.map_or(Channel::Stable, |(c, _)| c)
    }

    fn pre_name(&self) -> Option<(&'static str, u32)> {
        self.pre.map(|(c, n)| {
            let name = match c {
                Channel::Alpha => "alpha",
                Channel::Beta => "beta",
                Channel::Rc => "rc",
                Channel::Stable => unreachable!("not a pre-release"),
            };
            (name, n)
        })
    }

    /// `core`, the pre-release as `<sep><name><dot><n>`, then `+build`.
    fn render(&self, sep: char, dot: &str) -> String {
        let mut s = self.core.clone();
        if let Some((name, n)) = self.pre_name() {
            s = format!("{s}{sep}{name}{dot}{n}");
        }
        if let Some(b) = &self.build {
            s = format!("{s}+{b}");
        }
        s
    }

    /// The semver form (`0.1.0-alpha.1+dirty`).
    pub fn semver(&self) -> String {
        self.render('-', ".")
    }

    /// The Debian form (`0.1.0~alpha1+dirty`), also used in every artifact name.
    pub fn debian(&self) -> String {
        self.render('~', "")
    }

    /// The PEP 440 form used by the wheels (`0.1.0a1+dirty`). PEP 440 sorts
    /// `0.1.0a1 < 0.1.0b1 < 0.1.0rc1 < 0.1.0` and calls `+dirty` a local version,
    /// which PyPI refuses: a dirty build cannot be uploaded.
    pub fn pep440(&self) -> String {
        let mut s = self.core.clone();
        if let Some((c, n)) = self.pre {
            let tag = match c {
                Channel::Alpha => "a",
                Channel::Beta => "b",
                Channel::Rc => "rc",
                Channel::Stable => unreachable!("not a pre-release"),
            };
            s = format!("{s}{tag}{n}");
        }
        if let Some(b) = &self.build {
            s = format!("{s}+{b}");
        }
        s
    }

    /// The git tag (`v0.1.0-alpha.1`); build metadata is not part of it.
    pub fn tag(&self) -> String {
        let mut v = self.clone();
        v.build = None;
        format!("v{}", v.semver())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_every_channel() {
        let cases = [
            ("0.1.0-alpha.1", "0.1.0~alpha1", "v0.1.0-alpha.1", "alpha"),
            ("0.1.0-beta.2", "0.1.0~beta2", "v0.1.0-beta.2", "alpha"),
            ("0.1.0-rc.10", "0.1.0~rc10", "v0.1.0-rc.10", "alpha"),
            ("0.1.0", "0.1.0", "v0.1.0", "stable"),
            ("1.20.3+dirty", "1.20.3+dirty", "v1.20.3", "stable"),
            (
                "0.1.0-alpha.1+dirty",
                "0.1.0~alpha1+dirty",
                "v0.1.0-alpha.1",
                "alpha",
            ),
        ];
        for (sem, deb, tag, suite) in cases {
            let v = Version::parse(sem).expect(sem);
            assert_eq!(v.semver(), sem);
            assert_eq!(v.debian(), deb, "{sem}");
            assert_eq!(v.tag(), tag, "{sem}");
            assert_eq!(v.channel().suite(), suite, "{sem}");
        }
        for bad in [
            "0.1",
            "0.1.0-alpha",
            "0.1.0-dev.1",
            "0.1.0+",
            "0.1.0-alpha.x",
            "v0.1.0",
        ] {
            assert!(Version::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn maps_to_pep440() {
        for (sem, pep) in [
            ("0.1.0-alpha.2", "0.1.0a2"),
            ("0.1.0-beta.1", "0.1.0b1"),
            ("0.1.0-rc.10", "0.1.0rc10"),
            ("0.1.0", "0.1.0"),
            ("0.1.0-alpha.1+dirty", "0.1.0a1+dirty"),
        ] {
            assert_eq!(Version::parse(sem).expect(sem).pep440(), pep);
        }
    }

    /// The PEP 440 versions sort in release order (checked with Python's `packaging`
    /// when it is installed).
    #[test]
    fn pep440_versions_sort_in_release_order() {
        let order = [
            "0.1.0-alpha.1",
            "0.1.0-alpha.2",
            "0.1.0-alpha.10",
            "0.1.0-beta.1",
            "0.1.0-rc.1",
            "0.1.0",
            "0.1.1-alpha.1",
            "0.2.0",
        ];
        let peps: Vec<String> = order
            .iter()
            .map(|s| Version::parse(s).expect(s).pep440())
            .collect();
        let script = "import sys\ntry:\n from packaging.version import Version as V\n\
                      except ImportError:\n sys.exit(3)\n\
                      a = [V(x) for x in sys.argv[1:]]\n\
                      sys.exit(0 if a == sorted(a) and len(set(a)) == len(a) else 1)";
        let Ok(st) = std::process::Command::new("python3")
            .args(["-I", "-c", script])
            .args(&peps)
            .status()
        else {
            eprintln!("python3 not installed; PEP 440 order not confirmed");
            return;
        };
        match st.code() {
            Some(0) => {}
            Some(3) => eprintln!("python `packaging` not installed; PEP 440 order not confirmed"),
            _ => panic!("PEP 440 order wrong: {peps:?}"),
        }
    }

    #[test]
    fn workspace_version_parses() {
        Version::parse(env!("CARGO_PKG_VERSION")).expect("workspace version");
    }

    /// The Debian versions sort in release order (checked with dpkg when available).
    #[test]
    fn debian_versions_sort_in_release_order() {
        let order = [
            "0.1.0-alpha.1",
            "0.1.0-alpha.2",
            "0.1.0-alpha.10",
            "0.1.0-beta.1",
            "0.1.0-rc.1",
            "0.1.0-rc.2",
            "0.1.0",
            "0.1.1-alpha.1",
            "0.1.1",
            "0.2.0-alpha.1",
        ];
        let debs: Vec<String> = order
            .iter()
            .map(|s| Version::parse(s).expect(s).debian())
            .collect();
        if crate::util::which("dpkg").is_none() {
            eprintln!("dpkg not installed; ordering not confirmed with dpkg --compare-versions");
            return;
        }
        let lt = |a: &str, b: &str| {
            std::process::Command::new("dpkg")
                .args(["--compare-versions", a, "lt", b])
                .status()
                .expect("dpkg")
                .success()
        };
        for w in debs.windows(2) {
            assert!(lt(&w[0], &w[1]), "dpkg: {} !< {}", w[0], w[1]);
        }
        // the dirty build sorts after its base but before the next pre-release
        assert!(lt("0.1.0~alpha1", "0.1.0~alpha1+dirty"));
        assert!(lt("0.1.0~alpha1+dirty", "0.1.0~alpha2"));
        // the reason for `~`: the semver form would sort after the final release
        assert!(lt("0.1.0", "0.1.0-alpha.1"));
    }
}
