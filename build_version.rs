// Shared by crate build scripts to expose the app version to Rust code as
// `env!("RABBY_VERSION")`.
//
// Resolution order:
//   1. `CI_COMMIT_TAG` (GitLab CI tag pipelines, and set by the GitHub release workflow)
//   2. `GITHUB_REF=refs/tags/<tag>` (GitHub tag pipelines)
//   3. `git describe --tags --exact-match` (local build on a tagged commit)
//   4. `CARGO_PKG_VERSION` from Cargo.toml (fallback)
//
// A leading `v` is stripped so `v0.0.1` becomes `0.0.1`.

fn resolve_rabby_version() -> String {
    let from_ci = std::env::var("CI_COMMIT_TAG")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            std::env::var("GITHUB_REF")
                .ok()
                .and_then(|r| r.strip_prefix("refs/tags/").map(str::to_string))
                .filter(|v| !v.trim().is_empty())
        });

    let from_git = || {
        std::process::Command::new("git")
            .args(["describe", "--tags", "--exact-match"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };

    let raw = from_ci
        .or_else(from_git)
        .unwrap_or_else(|| std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string()));

    raw.trim().trim_start_matches('v').to_string()
}

fn emit_rabby_version_env() {
    println!("cargo:rustc-env=RABBY_VERSION={}", resolve_rabby_version());
    println!("cargo:rerun-if-env-changed=CI_COMMIT_TAG");
    println!("cargo:rerun-if-env-changed=GITHUB_REF");
    println!("cargo:rerun-if-changed=../../.git/HEAD");
}
