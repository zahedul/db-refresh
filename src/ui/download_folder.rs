use dioxus::prelude::*;
use rfd::AsyncFileDialog;

use crate::ui::app_context::AppContext;

/// Asks where dumps are saved from now on. Files already downloaded stay where they are.
pub fn choose_download_folder(app: AppContext) {
    spawn(async move {
        let picked = AsyncFileDialog::new()
            .set_title("Choose where dumps are saved")
            .set_directory(app.settings.peek().download_folder())
            .pick_folder()
            .await;
        let Some(folder) = picked else {
            return;
        };
        let mut settings = app.settings;
        settings.with_mut(|settings| {
            settings.custom_download_folder = Some(folder.path().to_path_buf());
        });
    });
}
