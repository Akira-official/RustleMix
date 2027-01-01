//! Gives the program its icon and version details in Windows.

fn main() {
    println!("cargo:rerun-if-changed=assets/rustlemix.ico");
    let mut details = winresource::WindowsResource::new();
    details.set_icon("assets/rustlemix.ico");
    details.set("ProductName", "RustleMix").set("FileDescription", "RustleMix").set("LegalCopyright", "Apache License 2.0");
    details.compile().expect("the Windows SDK's resource compiler is needed");
}
