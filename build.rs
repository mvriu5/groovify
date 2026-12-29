fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/groovify.ico");
        winresource::WindowsResource::new()
            .set_icon("assets/groovify.ico")
            .set("ProductName", "Groovify")
            .set("FileDescription", "Groovify")
            .compile()
            .expect("Groovify Windows resources");
    }
}
