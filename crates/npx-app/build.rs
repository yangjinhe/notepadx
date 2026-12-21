//! Windows 构建脚本：把应用图标嵌入可执行文件资源。

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=../../assets/icons/app-icon.ico");
    // 仅 Windows 目标需要资源编译；其他平台没有 exe 图标概念。
    #[cfg(target_os = "windows")]
    embed_resource::compile("app.rc", embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
