//! SKILL.md loading in the open Agent Skills format.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum SkillError {
    #[error("{0}: {1}")]
    Io(PathBuf, std::io::Error),
    #[error("{0}: {1}")]
    Invalid(PathBuf, String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Bundled,
    User,
    /// Installed for every agent on this computer, for example by `npx skills add`.
    Shared,
    /// Comes from a repository, so it needs approval first (SK-06).
    Project,
    /// Shipped with Caius from a public skill pack. Off until the user switches it on.
    Preinstalled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    pub origin: Origin,
    /// Hash over every file; approval is bound to it.
    pub hash: String,
    pub files: Vec<String>,
    #[serde(skip)]
    body: Option<&'static str>,
}

#[derive(Deserialize)]
struct Front {
    name: String,
    description: String,
}

/// Split and validate frontmatter (SK-01, SK-02). `folder` must equal the name.
fn parse(text: &str, folder: &str) -> Result<(String, String, usize), String> {
    let text_lf = text.strip_prefix('\u{feff}').unwrap_or(text);
    let skip = text.len() - text_lf.len();
    let rest = text_lf.strip_prefix("---").ok_or("must start with `---` frontmatter")?;
    let end = rest.find("\n---").ok_or("frontmatter is not closed with `---`")?;
    let f: Front = serde_yaml_ng::from_str(&rest[..end]).map_err(|e| format!("frontmatter: {e}"))?;
    let ok = (1..=64).contains(&f.name.len())
        && f.name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !f.name.starts_with('-')
        && !f.name.ends_with('-');
    if !ok {
        return Err(format!("name `{}` must be 1-64 lowercase letters, digits or hyphens", f.name));
    }
    if f.name != folder {
        return Err(format!("name `{}` does not match its folder `{folder}`", f.name));
    }
    let n = f.description.chars().count();
    if !(1..=1024).contains(&n) {
        return Err(format!("description must be 1-1024 characters, it has {n}"));
    }
    let body = skip + 3 + end + 4;
    Ok((f.name, f.description, body + text[body..].find('\n').map_or(0, |i| i + 1)))
}

fn files(dir: &Path, base: &Path, out: &mut Vec<PathBuf>) -> Result<(), SkillError> {
    let io = |e| SkillError::Io(dir.into(), e);
    let mut es: Vec<_> = std::fs::read_dir(dir).map_err(io)?.collect::<Result<_, _>>().map_err(io)?;
    es.sort_by_key(|e| e.file_name());
    for e in es {
        let t = e.file_type().map_err(io)?;
        if e.file_name() == ".git" {
            continue;
        }
        if t.is_symlink() {
            return Err(SkillError::Invalid(e.path(), "skills may not contain symbolic links".into()));
        }
        if t.is_dir() {
            files(&e.path(), base, out)?;
        } else {
            out.push(e.path());
        }
        if out.len() > 500 {
            return Err(SkillError::Invalid(base.into(), "more than 500 files".into()));
        }
    }
    Ok(())
}

/// Load one skill folder.
pub fn load(dir: &Path, origin: Origin) -> Result<Skill, SkillError> {
    let md = dir.join("SKILL.md");
    let text = std::fs::read_to_string(&md).map_err(|e| SkillError::Io(md.clone(), e))?;
    let folder = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (name, description, _) = parse(&text, &folder).map_err(|e| SkillError::Invalid(md, e))?;
    let mut fs = vec![];
    files(dir, dir, &mut fs)?;
    let mut h = blake3::Hasher::new();
    let mut names = vec![];
    for f in &fs {
        let rel = f.strip_prefix(dir).unwrap_or(f).to_string_lossy().replace('\\', "/");
        let data = std::fs::read(f).map_err(|e| SkillError::Io(f.clone(), e))?;
        h.update(rel.as_bytes());
        h.update(&[0]);
        h.update(blake3::hash(&data).as_bytes());
        names.push(rel);
    }
    Ok(Skill {
        name,
        description,
        path: dir.into(),
        origin,
        hash: h.finalize().to_hex().to_string(),
        files: names,
        body: None,
    })
}

impl Skill {
    /// Full instructions, read only when the skill is used (SK-04).
    pub fn body(&self) -> Result<String, SkillError> {
        if let Some(b) = self.body {
            return Ok(b.to_string());
        }
        let md = self.path.join("SKILL.md");
        let text = std::fs::read_to_string(&md).map_err(|e| SkillError::Io(md.clone(), e))?;
        let (_, _, at) = parse(&text, &self.name).map_err(|e| SkillError::Invalid(md, e))?;
        Ok(text[at..].to_string())
    }
}

/// All skills, first match by name wins: user, then project, then bundled.
/// Broken ones are returned as messages rather than hidden.
pub fn discover(user_dir: &Path, project: Option<&Path>) -> (Vec<Skill>, Vec<String>) {
    let mut dirs = vec![(user_dir.to_path_buf(), Origin::User)];
    // Where `npx skills add` and Claude Code put skills for all projects.
    if let Some(home) = std::env::home_dir().filter(|_| !cfg!(test)) {
        dirs.push((home.join(".agents/skills"), Origin::Shared));
        dirs.push((home.join(".claude/skills"), Origin::Shared));
    }
    if let Some(p) = project {
        dirs.push((p.join(".caius/skills"), Origin::Project));
        dirs.push((p.join(".agents/skills"), Origin::Project));
        dirs.push((p.join(".claude/skills"), Origin::Project));
    }
    let (mut out, mut errs): (Vec<Skill>, _) = (vec![], vec![]);
    for (d, origin) in dirs {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        let mut es: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.join("SKILL.md").is_file()).collect();
        es.sort();
        for e in es {
            match load(&e, origin.clone()) {
                // The same skill is often linked into several of these folders.
                Ok(s) if out.iter().any(|o| o.name == s.name && o.hash == s.hash) => {}
                Ok(s) if out.iter().any(|o| o.name == s.name) => {
                    errs.push(format!("{} is hidden by another skill of the same name", e.display()))
                }
                Ok(s) => out.push(s),
                Err(e) => errs.push(e.to_string()),
            }
        }
    }
    for b in bundled().into_iter().chain(preinstalled()) {
        if !out.iter().any(|o| o.name == b.name) {
            out.push(b);
        }
    }
    (out, errs)
}

mod preinstalled_list {
    include!("preinstalled.rs");
}

/// The skills of the public packs in `preinstalled/`, copied by `scripts/skills/import_preinstalled.py`.
pub fn preinstalled() -> Vec<Skill> {
    preinstalled_list::SKILLS
        .iter()
        .filter_map(|&(pack, n, text)| {
            let (name, description, at) = parse(text, n).ok()?;
            Some(Skill {
                name,
                description,
                path: PathBuf::from(format!("preinstalled:{pack}/{n}")),
                origin: Origin::Preinstalled,
                hash: blake3::hash(text.as_bytes()).to_hex().to_string(),
                files: vec!["SKILL.md".into()],
                body: Some(&text[at..]),
            })
        })
        .collect()
}

pub fn bundled() -> Vec<Skill> {
    [
        ("verify", include_str!("../bundled/verify.md")),
        ("plan", include_str!("../bundled/plan.md")),
        ("review", include_str!("../bundled/review.md")),
        ("handoff", include_str!("../bundled/handoff.md")),
        ("security-check", include_str!("../bundled/security-check.md")),
        ("ui-check", include_str!("../bundled/ui-check.md")),
        ("skill-creator", include_str!("../bundled/skill-creator.md")),
    ]
    .into_iter()
    .filter_map(|(n, text)| {
        let (name, description, at) = parse(text, n).ok()?;
        Some(Skill {
            name,
            description,
            path: PathBuf::from(format!("bundled:{n}")),
            origin: Origin::Bundled,
            hash: blake3::hash(text.as_bytes()).to_hex().to_string(),
            files: vec!["SKILL.md".into()],
            body: Some(&text[at..]),
        })
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
        let d = dir.join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("SKILL.md"), text).unwrap();
        d
    }

    #[test]
    fn all_bundled_skills_parse() {
        let b = bundled();
        assert_eq!(b.len(), 7);
        assert!(b.iter().all(|s| !s.body().unwrap().trim().is_empty()));
    }

    #[test]
    fn all_preinstalled_skills_parse() {
        // The importer checks the same rules, so every copied skill must load here.
        let p = preinstalled();
        assert_eq!(p.len(), preinstalled_list::SKILLS.len());
        assert!(p.iter().all(|s| s.origin == Origin::Preinstalled && !s.body().unwrap().trim().is_empty()));
    }

    #[test]
    fn validation() {
        let t = tempfile::tempdir().unwrap();
        let ok = write(t.path(), "good", "---\nname: good\ndescription: Does it.\n---\n\nBody here\n");
        let s = load(&ok, Origin::User).unwrap();
        assert_eq!(s.body().unwrap().trim(), "Body here");
        for (folder, text) in [
            ("bad", "---\nname: other\ndescription: x\n---\n"),
            ("Bad", "---\nname: Bad\ndescription: x\n---\n"),
            ("nodesc", "---\nname: nodesc\ndescription: ''\n---\n"),
            ("open", "---\nname: open\n"),
        ] {
            assert!(load(&write(t.path(), folder, text), Origin::User).is_err(), "{folder}");
        }
    }

    #[test]
    fn hash_changes_with_any_file() {
        let t = tempfile::tempdir().unwrap();
        let d = write(t.path(), "s", "---\nname: s\ndescription: x\n---\nhi\n");
        let a = load(&d, Origin::Project).unwrap().hash;
        std::fs::create_dir(d.join("scripts")).unwrap();
        std::fs::write(d.join("scripts/x.sh"), "echo").unwrap();
        assert_ne!(a, load(&d, Origin::Project).unwrap().hash);
    }
}
