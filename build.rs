use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=src/power-monitor.rc");
    println!("cargo:rerun-if-changed=src/power-monitor.ico");
    println!("cargo:rerun-if-env-changed=POWER_MONITOR_ZIG");
    println!("cargo:rerun-if-env-changed=POWER_MONITOR_RESINATOR");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    let output = out.join(if msvc { "app-icon.res" } else { "app-icon.o" });
    let mut compiler;
    if let Some(resinator) = env::var_os("POWER_MONITOR_RESINATOR") {
        let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
        compiler = Command::new(resinator);
        compiler
            .args(["/:no-preprocess", "/:target", &arch, "power-monitor.rc"])
            .arg(&output);
    } else if let Some(zig) = env::var_os("POWER_MONITOR_ZIG") {
        let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
        compiler = Command::new(zig);
        compiler
            .args([
                "rc",
                "/:no-preprocess",
                "/:target",
                &arch,
                "power-monitor.rc",
            ])
            .arg(&output);
    } else if msvc {
        compiler = Command::new("rc.exe");
        compiler
            .args(["/nologo", "/fo"])
            .arg(&output)
            .arg("power-monitor.rc");
    } else {
        compiler = Command::new("windres");
        compiler
            .args(["-i", "power-monitor.rc", "-O", "coff", "-o"])
            .arg(&output);
    }
    let status = compiler
        .current_dir("src")
        .status()
        .expect("Install Windows SDK rc.exe or GNU windres, or set POWER_MONITOR_ZIG to zig.exe");
    assert!(status.success(), "Could not compile the application icon");
    println!("cargo:rustc-link-arg={}", output.display());
}
