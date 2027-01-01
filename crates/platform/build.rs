use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    for path in ["../vss", "../../Cargo.lock", "../../Cargo.toml", "build.rs"] {
        println!("cargo:rerun-if-changed={path}");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let target = env::var("TARGET").unwrap();
    // A separate target directory avoids recursive Cargo build locks. The
    // helper has no dependency on Harbor's UI, engine or platform crate.
    let status = Command::new(env::var_os("CARGO").unwrap())
        .args([
            "build",
            "--locked",
            "--release",
            "-p",
            "harbor-vss",
            "--target",
            &target,
            "--target-dir",
        ])
        .arg(out.join("helper"))
        .status()
        .unwrap();
    assert!(status.success(), "building the native VSS helper failed");
    let exe = out
        .join("helper")
        .join(target)
        .join("release/HarborVss.exe");
    let embedded = out.join("HarborVss.exe");
    fs::copy(exe, &embedded).unwrap();
    println!("cargo:rerun-if-env-changed=HARBOR_VSS_SIGN_CERT");
    if let Ok(cert) = env::var("HARBOR_VSS_SIGN_CERT") {
        assert!(cert.len() == 40 && cert.bytes().all(|b| b.is_ascii_hexdigit()));
        for args in [
            vec!["sign", "/sha1", &cert, "/fd", "SHA256"],
            vec!["verify", "/pa"],
        ] {
            let status = Command::new("signtool.exe")
                .args(args)
                .arg(&embedded)
                .status()
                .unwrap();
            assert!(status.success(), "helper signing or verification failed");
        }
    }
    let bytes = fs::read(embedded).unwrap();
    println!(
        "cargo:rustc-env=HARBOR_VSS_HASH={:x}",
        Sha256::digest(&bytes)
    );
}
