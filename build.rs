fn main() {
    println!("cargo:rerun-if-changed=src/vision.m");
    cc::Build::new()
        .file("src/vision.m")
        .flag("-fobjc-arc")
        .compile("book_vision");
    println!("cargo:rustc-link-lib=framework=Vision");
}
