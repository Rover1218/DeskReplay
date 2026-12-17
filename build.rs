fn main() {
    // The NVIDIA driver only reads this flag if the program exports it.
    println!("cargo:rustc-link-arg-bins=/EXPORT:NvOptimusEnablement");
}
