use std::{env, path::Path, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=shaders/nv12.comp");
    println!("cargo:rerun-if-changed=src/nvenc.c");
    let out = Path::new(&env::var("OUT_DIR").unwrap()).join("nv12.spv");
    let status = Command::new("glslc")
        .args(["-O", "--target-env=vulkan1.3", "shaders/nv12.comp", "-o"])
        .arg(&out)
        .status()
        .expect("glslc (package shaderc) is needed to build");
    assert!(status.success(), "shader compilation failed");
    cc::Build::new().file("src/nvenc.c").warnings(true).compile("sky_nvenc");
}
