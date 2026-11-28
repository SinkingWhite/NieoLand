fn main() {
    println!("cargo:rerun-if-changed=assets/nieoland.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/nieoland.ico")
        .set("ProductName", "NieoLand")
        .set("FileDescription", "NieoLand")
        .set("OriginalFilename", "nieoland.exe")
        .compile()
        .expect("无法编译 NieoLand Windows 图标与版本资源");
}
