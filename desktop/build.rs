fn main() {
    println!("cargo:rerun-if-changed=icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut about = winresource::WindowsResource::new();
        about.set_icon("icon.ico").set("FileDescription", "Analog to Digital Highlighter");
        about.set("ProductName", "Analog to Digital Highlighter").compile().expect("the icon goes into the program");
    }
}
