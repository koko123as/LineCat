use std::process::Command;

/// The concord submodule's commit and its commit time, which name the kernel the APK carries.
fn bundled_kernel() -> (String, String) {
    let git = |args: &[&str]| {
        Command::new("git")
            .args(["-C", "../concord"])
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    };
    (
        git(&["rev-parse", "HEAD"]),
        git(&["log", "-1", "--format=%ct"]),
    )
}

fn main() {
    let (commit, time) = bundled_kernel();
    println!("cargo:rustc-env=CONCORD_COMMIT={commit}");
    println!("cargo:rustc-env=CONCORD_COMMIT_TIME={time}");
    println!("cargo:rerun-if-changed=../.git/modules/concord/HEAD");
    println!("cargo:rerun-if-changed=../concord/schema/api.json");
    let config = slint_build::CompilerConfiguration::new().with_style("material".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("Slint UI must compile");
}
