#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if !yeahshot_lib::commands::matting::worker::serve_if_worker()
        && !yeahshot_lib::ocr::serve_if_worker()
    {
        yeahshot_lib::run()
    }
}
