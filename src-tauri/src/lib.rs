// Scanner (M2), rules and selection (M3), quarantine (M4); see SPEC.md.
// The frontend never gets fs access; every command takes ids, not paths.

mod commands;
pub mod core;

use std::sync::Arc;

use core::quarantine::{self, guard};
use core::session::ScanSession;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // One app per user (M4 design 6): a second copy says so and ends. If the mutex cannot be
    // made at all, the app runs: one job at a time still holds inside this copy.
    let _one_app = match guard::one_app(&guard::app_mutex_name()) {
        Ok(Some(held)) => Some(held),
        Ok(None) => {
            guard::tell_already_running();
            return;
        }
        Err(_) => None,
    };
    let session = Arc::new(ScanSession::default());
    let at_start = session.clone();
    tauri::Builder::default()
        .manage(session)
        .manage(Arc::new(commands::Jobs::default()))
        .setup(move |_| {
            // Records and quarantine folder settled before anything is done (design 2).
            std::thread::spawn(move || {
                if let Ok(env) = quarantine::Env::system() {
                    let _ = quarantine::startup(&at_start, &env);
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_scan_targets,
            commands::start_scan,
            commands::cancel_scan,
            commands::get_scan_result,
            commands::toggle_select,
            commands::toggle_group,
            commands::clear_auto_selection,
            commands::clear_selection,
            commands::get_selection,
            commands::search_folder_name,
            commands::open_settings,
            commands::ai_status,
            commands::save_api_key_from_clipboard,
            commands::delete_api_key,
            commands::ai_preview,
            commands::run_ai,
            commands::cancel_ai,
            commands::quarantine_selected,
            commands::cancel_quarantine,
            commands::list_quarantine,
            commands::restore_item,
            commands::purge_items,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
