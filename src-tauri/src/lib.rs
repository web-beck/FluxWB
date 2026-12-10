mod datadir;
mod db;
mod error;
mod secrets;
mod settings;

use std::sync::Mutex;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let default = app.path().app_data_dir()?;
            std::fs::create_dir_all(&default)?;
            let dir = datadir::DataDir::resolve(default);
            let conn = db::open(&dir.current.join(datadir::DB_FILE))?;
            app.manage(db::Db(Mutex::new(conn)));
            app.manage(dir);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            settings::get_settings,
            settings::save_settings,
            secrets::secret_status,
            secrets::set_secret,
            secrets::clear_secret,
            datadir::get_data_dir,
            datadir::move_data_dir,
        ])
        .run(tauri::generate_context!())
        .expect("error while running FluxWB");
}
