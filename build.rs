fn main() {
    // The NVIDIA driver only reads this flag if the program exports it.
    println!("cargo:rustc-link-arg-bins=/EXPORT:NvOptimusEnablement");
    // The app's window uses the modern look of Windows' standard controls (version 6).
    println!("cargo:rustc-link-arg-bin=deskreplay=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bin=deskreplay=/MANIFESTDEPENDENCY:type='win32' \
         name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' \
         publicKeyToken='6595b64144ccf1df' language='*'"
    );
}
