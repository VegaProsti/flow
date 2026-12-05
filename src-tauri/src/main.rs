#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
fn main() {
    if let Err(message) = potok_lib::desktop::run() {
        rfd::MessageDialog::new()
            .set_title("Поток")
            .set_description(message)
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}
