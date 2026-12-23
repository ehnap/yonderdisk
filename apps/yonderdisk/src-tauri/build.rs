fn main() {
    // The window links the mount code, which imports winfsp-x64.dll. Delay-load
    // it so the process still starts when WinFsp is not installed. The display
    // page checks for the DLL itself and shows the install prompt.
    println!("cargo:rustc-link-lib=dylib=delayimp");
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:winfsp-x64.dll");
    tauri_build::build();
}
