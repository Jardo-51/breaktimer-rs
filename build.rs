fn main() {
    slint_build::compile("ui/main.slint").expect("failed to compile the Slint UI");

    // The `cfg` is about the system that builds the app, the variable about the one
    // that it's built for.
    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // Not done by `winresource`. Without it, the old icon would be kept.
        println!("cargo:rerun-if-changed=assets/icon.ico");
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico")
            // Shown as the name of the app, for example in the task manager.
            .set("FileDescription", "BreakTimer RS")
            .set("ProductName", "BreakTimer RS")
            .compile()
            .expect("failed to compile the Windows resources");
    }
}
