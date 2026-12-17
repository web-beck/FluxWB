mod accounts;
mod browse;
mod cloud;
mod content;
mod datadir;
mod db;
mod downloads;
mod error;
mod http;
mod instances;
mod jobs;
mod launch;
mod links;
mod logs;
#[cfg(test)]
mod mock_http;
mod nbt;
mod news;
mod presence;
mod presets;
mod problems;
mod recommend;
mod screenshots;
mod secrets;
mod servers;
mod settings;
mod skins;
mod snapshots;
mod sources;
mod sync;
mod transfer;
mod updates;
mod util;
mod worlds;

use std::sync::Mutex;

use tauri::Manager;

/// The webview only ever shows the app itself. Links in mod pages open in the system
/// browser from the UI; this refuses anything that would navigate the window away.
fn is_app_url(url: &tauri::Url) -> bool {
    match url.host_str() {
        _ if url.scheme() == "tauri" || url.scheme() == "about" => true,
        Some("tauri.localhost") => true,
        Some("localhost") => cfg!(debug_assertions), // the dev server
        _ => false,
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("nav-guard")
                .on_navigation(|_, url| is_app_url(url))
                .build(),
        )
        .setup(|app| {
            // FLUXWB_DATA_DIR runs a separate copy with its own data (tests, QA).
            let default = match std::env::var_os("FLUXWB_DATA_DIR") {
                Some(dir) => dir.into(),
                None => app.path().app_data_dir()?,
            };
            std::fs::create_dir_all(&default)?;
            let dir = datadir::DataDir::resolve(default);
            let conn = db::open(&dir.current.join(datadir::DB_FILE))?;
            app.manage(db::Db(Mutex::new(conn)));
            app.manage(dir);
            app.manage(jobs::Jobs::default());
            presence::start(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            accounts::list_accounts,
            accounts::add_account,
            accounts::check_account,
            accounts::set_active_account,
            accounts::remove_account,
            cloud::cloud_account,
            cloud::cloud_sign_in,
            cloud::cloud_sessions,
            cloud::cloud_revoke_session,
            cloud::cloud_sign_out,
            cloud::cloud_api,
            settings::get_settings,
            settings::save_settings,
            secrets::secret_status,
            secrets::set_secret,
            secrets::clear_secret,
            datadir::get_data_dir,
            datadir::move_data_dir,
            instances::list_instances,
            instances::scan_instances,
            instances::add_instance,
            instances::update_instance,
            instances::redetect_instance,
            instances::remove_instance,
            instances::set_instance_icon,
            launch::loader::list_loader_versions,
            instances::managed::create_instance,
            instances::managed::convert_instance,
            launch::prepare_instance,
            content::list_content,
            content::set_content_enabled,
            content::trash_content,
            content::content_stamp,
            content::clear_cache,
            transfer::add_files,
            updates::check_updates,
            updates::apply_updates,
            updates::set_content_pref,
            updates::upgrade_preview,
            updates::list_game_versions,
            browse::search_projects,
            browse::get_project,
            browse::get_projects,
            browse::list_categories,
            browse::list_project_versions,
            browse::get_changelog,
            browse::install_plan,
            browse::install_versions,
            recommend::recommendations,
            problems::list_problems,
            presets::list_presets,
            presets::save_preset,
            presets::delete_preset,
            links::github_releases,
            links::set_github_pattern,
            links::github_link,
            links::github_unlink,
            transfer::export_instance,
            transfer::import_mrpack,
            transfer::search_modpacks,
            transfer::install_modpack,
            sync::sync_preview,
            sync::sync_apply,
            sync::list_sync_profiles,
            sync::save_sync_profile,
            sync::delete_sync_profile,
            skins::list_skins,
            skins::import_skin_file,
            skins::import_skin_url,
            skins::import_skin_player,
            skins::update_skin,
            skins::delete_skin,
            skins::apply_skin,
            skins::reset_skin,
            skins::account_capes,
            skins::set_cape,
            skins::save_render,
            skins::save_skin_edit,
            skins::skin_palettes,
            skins::save_skin_palettes,
            launch::options::instance_options,
            launch::options::save_instance_options,
            launch::options::system_memory_mb,
            snapshots::list_snapshots,
            snapshots::rollback_snapshot,
            snapshots::delete_snapshot,
            logs::get_logs,
            logs::debug_info,
            launch::launch_instance,
            launch::launch_demo,
            launch::stop_instance,
            launch::running_instances,
            jobs::cancel_job,
            worlds::list_worlds,
            worlds::list_backups,
            worlds::backup_world,
            worlds::delete_backup,
            worlds::restore_backup,
            worlds::export_world,
            worlds::import_world,
            worlds::duplicate_world,
            worlds::delete_world,
            worlds::list_datapacks,
            worlds::set_datapack_enabled,
            worlds::remove_datapack,
            worlds::add_datapacks,
            worlds::search_datapacks,
            worlds::install_datapack,
            servers::list_servers,
            servers::save_servers,
            servers::ping_server,
            servers::list_favorite_servers,
            servers::set_favorite_server,
            news::minecraft_news,
            news::patch_notes,
            screenshots::list_screenshots,
            screenshots::trash_screenshot,
        ])
        .run(tauri::generate_context!())
        .expect("error while running FluxWB");
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_app_urls_navigate() {
        let ok = |u: &str| super::is_app_url(&u.parse().unwrap());
        assert!(ok("http://tauri.localhost/index.html"));
        assert!(ok("tauri://localhost/"));
        assert!(!ok("https://evil.example/"));
        assert!(!ok("http://tauri.localhost.evil.example/"));
        assert!(!ok("file:///C:/Windows/"));
    }
}
