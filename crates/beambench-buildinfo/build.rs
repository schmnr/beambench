use std::process::Command;

fn main() {
    if let Err(err) = emit_vergen() {
        println!("cargo:warning=vergen build metadata unavailable: {err}");
        println!("cargo:rustc-env=VERGEN_CARGO_TARGET_TRIPLE=unknown-target");
        println!("cargo:rustc-env=VERGEN_BUILD_TIMESTAMP=unknown-time");
        println!("cargo:rustc-env=VERGEN_RUSTC_SEMVER=unknown-rustc");
    }

    // HEAD changes on checkout. On a branch its contents can stay the same
    // for many commits, so watch the resolved ref in this worktree too.
    for name in std::iter::once("HEAD".to_owned()).chain(git(&["symbolic-ref", "-q", "HEAD"])) {
        if let Some(path) = git(&["rev-parse", "--git-path", &name])
            && std::path::Path::new(&path).is_file()
        {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    let git_sha =
        git(&["rev-parse", "--short=12", "HEAD"]).unwrap_or_else(|| "unknown-git-sha".to_owned());
    println!("cargo:rustc-env=BB_GIT_SHA={git_sha}");
}

fn git(args: &[&str]) -> Option<String> {
    Command::new("git")
        .args(args)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|sha| sha.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn emit_vergen() -> Result<(), Box<dyn std::error::Error>> {
    use vergen::{BuildBuilder, CargoBuilder, Emitter, RustcBuilder};

    let build = BuildBuilder::default().build_timestamp(true).build()?;
    let cargo = CargoBuilder::default().target_triple(true).build()?;
    let rustc = RustcBuilder::default().semver(true).build()?;

    Emitter::default()
        .add_instructions(&build)?
        .add_instructions(&cargo)?
        .add_instructions(&rustc)?
        .emit()?;

    Ok(())
}
