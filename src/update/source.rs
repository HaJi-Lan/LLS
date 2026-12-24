use serde::Deserialize;

use super::{checked_update, get_json, version, Update, PACKAGE, REPOSITORY, VERSION};

const CHANNEL_URL: &str = "https://haji-lan.github.io/LLS";
const BUILD_PATHS: [&str; 6] = [
    "src",
    "assets",
    "Cargo.toml",
    "Cargo.lock",
    "build.rs",
    "LICENSE",
];

pub enum SourceStatus {
    Unchanged,
    WaitingForBuild,
    Available(Update),
}

#[derive(Deserialize)]
struct Tree {
    tree: Vec<TreeEntry>,
}

#[derive(Deserialize)]
struct TreeEntry {
    path: String,
    sha: String,
}

#[derive(Deserialize)]
struct Build {
    commit: String,
    version: String,
    size: u64,
    sha256: String,
}

pub fn check() -> Result<SourceStatus, String> {
    let release_tag = format!("v{VERSION}");
    let installed_ref = option_env!("LLS_BUILD_COMMIT").unwrap_or(&release_tag);
    let installed = match tree_at(installed_ref)? {
        Some(tree) => tree,
        None if installed_ref == release_tag => {
            tree_at(VERSION)?.ok_or("找不到当前版本对应的 Git 标签，无法比较源码")?
        }
        None => return Err("找不到当前构建对应的 Git 提交，无法比较源码".into()),
    };
    let upstream = tree_at("main")?.ok_or("找不到 GitHub main 分支的源码")?;
    if upstream == installed {
        return Ok(SourceStatus::Unchanged);
    }

    let Some(build) = get_json::<Build>(&format!("{CHANNEL_URL}/latest.json"))? else {
        return Ok(SourceStatus::WaitingForBuild);
    };
    update_from_build(build, &upstream, tree_at)
}

fn update_from_build(
    build: Build,
    upstream: &[String],
    lookup: impl FnOnce(&str) -> Result<Option<Vec<String>>, String>,
) -> Result<SourceStatus, String> {
    if !valid_commit(&build.commit) {
        return Err("代码更新包的 Git 提交编号无效".into());
    }
    let build_version = version(&build.version).ok_or("代码更新包的版本格式无效")?;
    let installed_version = version(VERSION).ok_or("当前程序版本格式无效")?;
    if build_version < installed_version || lookup(&build.commit)?.as_deref() != Some(upstream) {
        return Ok(SourceStatus::WaitingForBuild);
    }

    let url = format!("{CHANNEL_URL}/builds/{}/{PACKAGE}", build.commit);
    let label = format!("{} · {}", build.version, &build.commit[..7]);
    checked_update(label, url, build.size, &build.sha256).map(SourceStatus::Available)
}

fn valid_commit(commit: &str) -> bool {
    commit.len() == 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn tree_at(reference: &str) -> Result<Option<Vec<String>>, String> {
    let url = format!("https://api.github.com/repos/{REPOSITORY}/git/trees/{reference}");
    get_json::<Tree>(&url)?
        .map(|tree| build_tree(&tree))
        .transpose()
}

fn build_tree(tree: &Tree) -> Result<Vec<String>, String> {
    BUILD_PATHS
        .iter()
        .map(|path| {
            tree.tree
                .iter()
                .find(|entry| entry.path == *path)
                .map(|entry| entry.sha.clone())
                .ok_or_else(|| format!("GitHub 源码缺少构建路径 {path}"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_packaged_source_and_assets_affect_update_detection() {
        let mut tree = Tree {
            tree: BUILD_PATHS
                .iter()
                .map(|path| TreeEntry {
                    path: (*path).into(),
                    sha: "original".into(),
                })
                .collect(),
        };
        let installed = build_tree(&tree).unwrap();
        tree.tree.push(TreeEntry {
            path: "README.md".into(),
            sha: "new".into(),
        });
        assert_eq!(build_tree(&tree).unwrap(), installed);
        tree.tree[0].sha = "task code changed".into();
        assert_ne!(build_tree(&tree).unwrap(), installed);
    }

    #[test]
    fn accepts_a_same_version_build_only_when_its_source_matches_main() {
        let build = || Build {
            commit: "a".repeat(40),
            version: VERSION.into(),
            size: 1024,
            sha256: "b".repeat(64),
        };
        let upstream = vec!["new source".into()];
        let ready = update_from_build(build(), &upstream, |commit| {
            assert_eq!(commit, "a".repeat(40));
            Ok(Some(upstream.clone()))
        });
        assert!(matches!(ready, Ok(SourceStatus::Available(_))));
        let stale = update_from_build(build(), &upstream, |_| Ok(Some(vec!["old source".into()])));
        assert!(matches!(stale, Ok(SourceStatus::WaitingForBuild)));
    }
}
