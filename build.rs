//! Gives the Windows program its icon. Everything else needs no build step.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    if let Err(e) = winresource::WindowsResource::new().set_icon("assets/icon.ico").compile() {
        println!("cargo:warning=the program will have no icon: {e}");
    }
}
