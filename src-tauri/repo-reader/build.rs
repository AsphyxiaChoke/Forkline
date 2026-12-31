use std::{env, fs, path::PathBuf};

fn main() {
    // 直接内嵌仓库内静态化示例数据，Rust 构建与测试全程零 Node.js 依赖。
    let manifest_dir = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set by Cargo"),
    );
    let sample_path = manifest_dir.join("../../shared/sample-state.json");
    println!("cargo:rerun-if-changed={}", sample_path.display());

    let raw = fs::read(&sample_path).unwrap_or_else(|err| {
        panic!(
            "无法读取静态示例数据 {}：{err}",
            sample_path.display()
        )
    });
    let parsed: serde_json::Value = serde_json::from_slice(&raw).unwrap_or_else(|err| {
        panic!(
            "静态示例数据 {} 不是合法 JSON：{err}",
            sample_path.display()
        )
    });
    assert!(
        parsed.get("repo").and_then(|v| v.get("isSample")).and_then(|v| v.as_bool()) == Some(true),
        "静态示例数据缺少 repo.isSample=true"
    );
    assert!(
        parsed.get("commits").and_then(|v| v.as_array()).is_some_and(|rows| !rows.is_empty()),
        "静态示例数据缺少提交列表"
    );

    let compact = serde_json::to_vec(&parsed).expect("serialize sample state");
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR must be set by Cargo"));
    fs::write(out_dir.join("sample.json"), compact).expect("write OUT_DIR/sample.json");
}
