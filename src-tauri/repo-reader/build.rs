use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    // 示例仓库只在编译时生成，桌面端与 Web 端共用同一份示例数据。
    println!("cargo:rerun-if-changed=sample.cjs");
    println!("cargo:rerun-if-changed=../../server/repository-state-service.js");
    let sample = Command::new("node").arg("sample.cjs").output().expect("构建需要 Node.js");
    assert!(sample.status.success(), "{}", String::from_utf8_lossy(&sample.stderr));
    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(dir.join("sample.json"), sample.stdout).unwrap();
}
