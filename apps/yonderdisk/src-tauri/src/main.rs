#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if !yonderdisk::webview_present() && !yonderdisk::install_webview() {
        std::process::exit(1);
    }
    yonderdisk::run();
}
