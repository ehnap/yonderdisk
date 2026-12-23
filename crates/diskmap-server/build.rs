fn main() {
    // Delay-load only the server binary. The integration test does not call
    // WinFsp, and a package-wide /DELAYLOAD warns when nothing imports the DLL.
    println!("cargo:rustc-link-lib=dylib=delayimp");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:winfsp-x64.dll");
}
