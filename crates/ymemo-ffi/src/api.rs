//! The API exposed to Flutter.
//!
//! flutter_rust_bridge v2 generates Dart from the public functions and structs here. Dart
//! calls in from several threads, so the vault sits behind a global Mutex (a rusqlite
//! Connection is not Sync).
//!
//! Transport (Syncthing) runs as the same bundled child process as on the desktop; see the
//! "Transport" section near the bottom for what mobile does differently.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{anyhow, Result};
use ymemo_core::{
    lan_pair, now_millis,
    history::RevisionKind,
    pairing::{self, PairingCode},
    sync::{Syncthing, VAULT_FOLDER_ID},
    vault::Vault,
    Attachment, Group, Memo, Store,
};
use ymemo_core::diag;

use crate::globals::{
    decide_device, lan_lock, rejected_lock, relock, remember_delete, settle_decided, sync_lock,
    vault_lock, with_sync, with_vault, DECIDED, LAST_DELETE, LAST_FILE_REMOVAL, LAST_HISTORY,
    LAST_PHOTO_REMOVAL,
};
use ymemo_i18n::t;

/// A memo as handed to Dart; same fields as the core `Memo`.
pub struct FfiMemo {
    pub id: String,
    pub title: String,
    pub body: String,
    pub color: String,
    pub opacity: i64,
    pub group_id: String,
    /// Whether the memo has a photo on it. A memo with nothing written but a picture would
    /// otherwise be one "New memo" row beside another.
    pub has_photo: bool,
    /// The same for a file.
    pub has_file: bool,
    /// The whole memo is markdown, not only what a bare fence marks off.
    pub markdown: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

impl From<Memo> for FfiMemo {
    fn from(m: Memo) -> Self {
        Self {
            id: m.id,
            title: m.title,
            body: m.body,
            color: m.color,
            opacity: m.opacity,
            group_id: m.group_id,
            // Filled in by the list, which asks once for the whole list rather than once a
            // row; on its own a memo does not know.
            has_photo: false,
            has_file: false,
            markdown: m.markdown,
            created_at: m.created_at,
            updated_at: m.updated_at,
        }
    }
}

/// A photo attachment as handed to Dart.
///
/// The bytes are not included: photos run to megabytes and carrying them in every list
/// would be waste. Fetch them by hash with [`attachment_bytes`] when drawing.
pub struct FfiAttachment {
    pub id: String,
    pub memo_id: String,
    pub hash: String,
    pub name: String,
    pub mime: String,
    /// Original pixel size for the aspect ratio; 0 when unknown.
    pub width_px: i64,
    pub height_px: i64,
    /// Display width in 1/1000 em; pixels = value / 1000 * the platform's base font px.
    pub width_em_milli: i64,
    /// Top-left corner on the note, in per-mille of the note area (0..=1000 across and down).
    pub x_permille: i64,
    pub y_permille: i64,
    /// How the photo sits against the writing.
    pub mode: FfiPhotoMode,
    /// For [`FfiPhotoMode::InWriting`]: how many lines of the body the photo stands after.
    pub anchor_line: i64,
    pub created_at: i64,
}

/// How a photo sits against the writing, as the UI needs to draw it.
///
/// An enum rather than the two booleans this used to be: there are three places a photo can
/// be, and a pair of flags can say a fourth thing that does not exist.
pub enum FfiPhotoMode {
    /// Lying on the writing, at the corner it was left at.
    Float,
    /// In a band of its own under the writing. Not offered any more, but still drawn: memos
    /// have photos in it, and so do other devices.
    Flow,
    /// Standing **in** the writing, in room the memo makes for it.
    InWriting,
}

impl From<Attachment> for FfiAttachment {
    fn from(a: Attachment) -> Self {
        let mode = match a.mode() {
            ymemo_core::PhotoMode::Flow => FfiPhotoMode::Flow,
            ymemo_core::PhotoMode::Inline => FfiPhotoMode::InWriting,
            ymemo_core::PhotoMode::Float => FfiPhotoMode::Float,
        };
        Self {
            id: a.id,
            memo_id: a.memo_id,
            hash: a.hash,
            name: a.name,
            mime: a.mime,
            width_px: a.width_px,
            height_px: a.height_px,
            width_em_milli: a.width_em_milli,
            x_permille: a.x_permille,
            y_permille: a.y_permille,
            mode,
            anchor_line: a.anchor_line,
            created_at: a.created_at,
        }
    }
}

/// A group (folder) as handed to Dart.
pub struct FfiGroup {
    pub id: String,
    pub name: String,
    pub parent_id: String,
    /// Palette key, the same set memos use; the core never turns it into a real color.
    pub color: String,
    pub created_at: i64,
    pub updated_at: i64,
}

impl From<Group> for FfiGroup {
    fn from(g: Group) -> Self {
        Self {
            id: g.id,
            name: g.name,
            parent_id: g.parent_id,
            color: g.color,
            created_at: g.created_at,
            updated_at: g.updated_at,
        }
    }
}

/// Sets the language of core error messages (`"ko"`, `"en"`, or a locale like `"ko-KR"`).
///
/// An unknown value falls back to the system locale. Call it once before the other APIs,
/// and again whenever the language changes, or the screen ends up mixing languages.
pub fn set_language(code: String) {
    let lang = ymemo_i18n::Lang::parse(&code).unwrap_or_else(ymemo_i18n::system_lang);
    ymemo_i18n::set_lang(lang);
}

/// The mobile UI strings in the current language; Dart fetches these once at startup.
///
/// Keeping them in Dart instead would split the languages — catalog for core errors,
/// hardcoded for the screens. Reading the keys **in Rust** also puts mobile strings under
/// `ymemo-i18n`'s "every key used in code exists in the catalog" test. After
/// [`set_language`], fetch this again.
pub struct FfiStrings {
    pub add_photo: String,
    pub body_hint: String,
    pub camera_error: String,
    pub connected: String,
    pub copied: String,
    pub copy: String,
    pub disconnected: String,
    pub lan_connect: String,
    pub lan_done: String,
    pub lan_enter_code: String,
    pub lan_my_code: String,
    pub lan_not_found: String,
    pub lan_pairing: String,
    pub lan_searching: String,
    pub days_unit: String,
    pub keep_versions: String,
    pub keep_versions_hint: String,
    pub log: String,
    pub log_hint: String,
    pub log_view: String,
    pub log_empty: String,
    pub language: String,
    pub language_auto: String,
    pub lock_now: String,
    pub advanced_hint: String,
    pub merge_seconds: String,
    pub merge_seconds_hint: String,
    pub watch_delay: String,
    pub watch_delay_hint: String,
    pub rescan: String,
    pub rescan_hint: String,
    pub seconds_unit: String,
    pub wifi_only: String,
    pub wifi_only_hint: String,
    pub paused_metered: String,
    pub biometric_failed: String,
    pub biometric_prompt: String,
    pub biometric_unavailable: String,
    pub biometric_unlock: String,
    pub biometric_unlock_hint: String,
    pub lock_on_background: String,
    pub lock_on_background_hint: String,
    pub saved: String,
    pub settings: String,
    pub unlock_days: String,
    pub unlock_days_hint: String,
    pub setup_question: String,
    pub setup_new_title: String,
    pub setup_new_detail: String,
    pub setup_link_title: String,
    pub setup_link_detail: String,
    pub rename_vault: String,
    pub vault_name: String,
    pub update_available: String,
    pub update_check: String,
    pub update_check_hint: String,
    pub update_checking: String,
    pub update_latest: String,
    pub update_now: String,
    pub update_open: String,
    pub version: String,
    pub cancel: String,
    pub delete: String,
    pub delete_group_hint: String,
    pub deleted: String,
    /// What the undo bar says after a folder, not a memo, was deleted.
    pub deleted_group: String,
    pub undo: String,
    pub empty_folder: String,
    pub folder_name: String,
    pub move_to: String,
    pub history: String,
    pub history_empty: String,
    pub photo_removed: String,
    /// Relative times as templates, `{n}`/`{month}`/`{day}`/`{year}` left in for Dart to
    /// fill — the desktop's own phrasing, so the two lists say "3시간 전" the same way.
    pub time_now: String,
    pub time_minutes: String,
    pub time_hours: String,
    pub time_yesterday: String,
    pub time_date: String,
    pub time_date_year: String,
    pub when_today: String,
    pub when_yesterday: String,
    pub when_date: String,
    pub when_date_year: String,
    pub other_network: String,
    pub reorder: String,
    pub reorder_done: String,
    pub first_memo: String,
    pub show_password: String,
    pub hide_password: String,
    pub clear_search: String,
    pub export_title: String,
    pub export_hint: String,
    pub export_button: String,
    pub exported: String,
    pub export_failed: String,
    pub share: String,
    pub default_color: String,
    pub history_current: String,
    pub history_restore: String,
    pub history_restored: String,
    pub new_group: String,
    pub ok: String,
    /// The button that makes the thing a dialog names, where "OK" would not say what happens.
    pub create: String,
    pub rename: String,
    pub root_folder: String,
    pub list_title: String,
    pub search: String,
    pub search_none: String,
    pub empty_hint: String,
    pub master_password: String,
    pub my_code: String,
    pub peer_code: String,
    pub peer_code_hint: String,
    pub add_device: String,
    pub new_memo: String,
    pub no_devices: String,
    pub opening: String,
    pub photo_camera: String,
    pub photo_gallery: String,
    pub photo_missing: String,
    pub photo_remove: String,
    pub photo_size: String,
    /// The two ways a photo can sit on a note; each label says what pressing it does.
    pub photo_under_text: String,
    pub photo_over_text: String,
    pub photo_save: String,
    pub photo_saved: String,
    pub photo_save_failed: String,
    pub save: String,
    pub scan_hint: String,
    pub scan_qr: String,
    pub sync_devices: String,
    pub connected_devices: String,
    pub sync_now: String,
    pub sync_starting: String,
    pub sync_unavailable: String,
    pub title_hint: String,
    pub unlock: String,
    pub unpair: String,
    pub unpair_warning: String,

    // Colors, and the master password / recovery code screens. The `msg.*` ones are shared
    // word for word with the desktop, which raises them from Rust.
    pub color: String,
    /// The five palette keys by name, for screen readers: the swatches are only colour.
    /// The desktop's own words (`ui.color_*`).
    pub color_yellow: String,
    pub color_pink: String,
    pub color_green: String,
    pub color_blue: String,
    pub color_purple: String,
    pub change_password: String,
    pub confirm_password: String,
    pub repeat_password: String,
    pub repeat_mismatch: String,
    pub create_vault: String,
    pub current_password: String,
    pub forgot_password: String,
    pub issue_recovery: String,
    pub new_password: String,
    pub new_vault_hint: String,
    pub no_recovery: String,
    pub password_changed: String,
    pub password_hint: String,
    pub password_mismatch: String,
    pub password_too_short: String,
    pub recovery_absent: String,
    pub recovery_ack: String,
    pub recovery_code: String,
    pub recovery_hint: String,
    pub recovery_present: String,
    pub recovery_prompt: String,
    pub recovery_warning: String,
    pub reissue_recovery: String,
    pub reissue_warning: String,
    pub reset_done: String,
    pub reset_password: String,
    pub reset_vault: String,
    pub reset_vault_confirm: String,
    pub reset_vault_hint: String,
    pub security_section: String,

    // Incoming and outgoing pairing requests.
    pub allow: String,
    pub device_id: String,
    pub pair_cancel_wait: String,
    pub pair_connected: String,
    pub pair_request: String,
    pub pair_request_hint: String,
    pub pair_verification: String,
    pub pair_verify: String,
    pub pair_waiting: String,
    pub pair_waiting_hint: String,
    pub reject: String,

    /// Settings: the section that holds export and the problem log.
    pub data_section: String,
    /// The settings' other sections, named as the desktop's side menu names its pages.
    pub section_general: String,
    pub section_notes: String,
    pub section_lock: String,
    pub section_sync: String,
    pub section_about: String,
    /// The row that opens the security screen, and the one that locks.
    pub security_title: String,
    pub security_hint: String,
    pub lock_now_hint: String,
    /// The sync section's way to the device screen, worded as the desktop's sync page has it.
    pub devices_title: String,
    pub devices_hint: String,
    /// About: what Ymemo is, and where it lives.
    pub tagline: String,
    pub project_page: String,
    pub open: String,
    /// Leaving a panel of the lock screen without doing what it offers.
    pub back: String,

    // Files, links and tags.
    pub add_attachment: String,
    pub attach_file: String,
    pub file_missing: String,
    pub file_remove: String,
    pub file_removed: String,
    pub file_save: String,
    pub file_not_opened: String,
    pub file_unreadable: String,
    pub whole_markdown: String,
    pub link_not_opened: String,
    pub memo_link_missing: String,
}

/// Collects the mobile strings for the current language.
pub fn mobile_strings() -> FfiStrings {
    FfiStrings {
        add_photo: t!("mobile.add_photo"),
        body_hint: t!("mobile.body_hint"),
        camera_error: t!("mobile.camera_error"),
        connected: t!("mobile.connected"),
        copied: t!("mobile.copied"),
        copy: t!("mobile.copy"),
        disconnected: t!("mobile.disconnected"),
        lan_connect: t!("mobile.lan_connect"),
        lan_done: t!("mobile.lan_done"),
        lan_enter_code: t!("mobile.lan_enter_code"),
        lan_my_code: t!("mobile.lan_my_code"),
        lan_not_found: t!("mobile.lan_not_found"),
        lan_pairing: t!("mobile.lan_pairing"),
        lan_searching: t!("mobile.lan_searching"),
        days_unit: t!("mobile.days_unit"),
        keep_versions: t!("mobile.keep_versions"),
        keep_versions_hint: t!("mobile.keep_versions_hint"),
        log: t!("mobile.log"),
        log_hint: t!("mobile.log_hint"),
        log_view: t!("mobile.log_view"),
        log_empty: t!("mobile.log_empty"),
        language: t!("mobile.language"),
        language_auto: t!("mobile.language_auto"),
        lock_now: t!("mobile.lock_now"),
        advanced_hint: t!("mobile.advanced_hint"),
        merge_seconds: t!("mobile.merge_seconds"),
        merge_seconds_hint: t!("mobile.merge_seconds_hint"),
        watch_delay: t!("mobile.watch_delay"),
        watch_delay_hint: t!("mobile.watch_delay_hint"),
        rescan: t!("mobile.rescan"),
        rescan_hint: t!("mobile.rescan_hint"),
        seconds_unit: t!("mobile.seconds_unit"),
        wifi_only: t!("mobile.wifi_only"),
        wifi_only_hint: t!("mobile.wifi_only_hint"),
        paused_metered: t!("mobile.paused_metered"),
        biometric_failed: t!("mobile.biometric_failed"),
        biometric_prompt: t!("mobile.biometric_prompt"),
        biometric_unavailable: t!("mobile.biometric_unavailable"),
        biometric_unlock: t!("mobile.biometric_unlock"),
        biometric_unlock_hint: t!("mobile.biometric_unlock_hint"),
        lock_on_background: t!("mobile.lock_on_background"),
        lock_on_background_hint: t!("mobile.lock_on_background_hint"),
        saved: t!("mobile.saved"),
        settings: t!("mobile.settings"),
        unlock_days: t!("mobile.unlock_days"),
        unlock_days_hint: t!("mobile.unlock_days_hint"),
        setup_question: t!("mobile.setup_question"),
        setup_new_title: t!("mobile.setup_new_title"),
        setup_new_detail: t!("mobile.setup_new_detail"),
        setup_link_title: t!("mobile.setup_link_title"),
        setup_link_detail: t!("mobile.setup_link_detail"),
        rename_vault: t!("mobile.rename_vault"),
        vault_name: t!("mobile.vault_name"),
        update_available: t!("mobile.update_available"),
        update_check: t!("mobile.update_check"),
        update_check_hint: t!("mobile.update_check_hint"),
        update_checking: t!("mobile.update_checking"),
        update_latest: t!("mobile.update_latest"),
        update_now: t!("mobile.update_now"),
        update_open: t!("mobile.update_open"),
        version: t!("mobile.version"),
        cancel: t!("mobile.cancel"),
        delete: t!("mobile.delete"),
        delete_group_hint: t!("mobile.delete_group_hint"),
        deleted: t!("mobile.deleted"),
        deleted_group: t!("mobile.deleted_group"),
        undo: t!("mobile.undo"),
        empty_folder: t!("mobile.empty_folder"),
        folder_name: t!("mobile.folder_name"),
        move_to: t!("mobile.move_to"),
        history: t!("mobile.history"),
        history_empty: t!("mobile.history_empty"),
        photo_removed: t!("mobile.photo_removed"),
        time_now: t!("msg.time_now"),
        time_minutes: t!("msg.time_minutes"),
        time_hours: t!("msg.time_hours"),
        time_yesterday: t!("msg.time_yesterday"),
        time_date: t!("msg.time_date"),
        time_date_year: t!("msg.time_date_year"),
        when_today: t!("msg.when_today"),
        when_yesterday: t!("msg.when_yesterday"),
        when_date: t!("msg.when_date"),
        when_date_year: t!("msg.when_date_year"),
        other_network: t!("ui.pair_tab_remote"),
        reorder: t!("mobile.reorder"),
        reorder_done: t!("mobile.reorder_done"),
        first_memo: t!("mobile.first_memo"),
        show_password: t!("mobile.show_password"),
        hide_password: t!("mobile.hide_password"),
        clear_search: t!("mobile.clear_search"),
        export_title: t!("ui.settings_export"),
        export_hint: t!("mobile.export_hint"),
        export_button: t!("mobile.export_button"),
        exported: t!("mobile.exported"),
        export_failed: t!("mobile.export_failed"),
        share: t!("mobile.share"),
        default_color: t!("ui.settings_default_color"),
        history_current: t!("mobile.history_current"),
        history_restore: t!("mobile.history_restore"),
        history_restored: t!("mobile.history_restored"),
        new_group: t!("mobile.new_group"),
        ok: t!("mobile.ok"),
        create: t!("mobile.create"),
        rename: t!("mobile.rename"),
        root_folder: t!("mobile.root_folder"),
        list_title: t!("mobile.list_title"),
        search: t!("mobile.search"),
        search_none: t!("mobile.search_none"),
        empty_hint: t!("mobile.empty_hint"),
        master_password: t!("mobile.master_password"),
        my_code: t!("mobile.my_code"),
        peer_code: t!("mobile.peer_code"),
        peer_code_hint: t!("mobile.peer_code_hint"),
        add_device: t!("mobile.add_device"),
        new_memo: t!("mobile.new_memo"),
        no_devices: t!("mobile.no_devices"),
        opening: t!("mobile.opening"),
        photo_camera: t!("mobile.photo_camera"),
        photo_gallery: t!("mobile.photo_gallery"),
        photo_missing: t!("mobile.photo_missing"),
        photo_remove: t!("mobile.photo_remove"),
        photo_size: t!("mobile.photo_size"),
        photo_under_text: t!("mobile.photo_under_text"),
        photo_over_text: t!("mobile.photo_over_text"),
        photo_save: t!("mobile.photo_save"),
        photo_saved: t!("mobile.photo_saved"),
        photo_save_failed: t!("mobile.photo_save_failed"),
        save: t!("mobile.save"),
        scan_hint: t!("mobile.scan_hint"),
        scan_qr: t!("mobile.scan_qr"),
        sync_devices: t!("mobile.sync_devices"),
        connected_devices: t!("mobile.connected_devices"),
        sync_now: t!("mobile.sync_now"),
        sync_starting: t!("mobile.sync_starting"),
        sync_unavailable: t!("mobile.sync_unavailable"),
        title_hint: t!("mobile.title_hint"),
        unlock: t!("mobile.unlock"),
        unpair: t!("mobile.unpair"),
        unpair_warning: t!("mobile.unpair_warning"),

        color: t!("mobile.color"),
        color_yellow: t!("ui.color_yellow"),
        color_pink: t!("ui.color_pink"),
        color_green: t!("ui.color_green"),
        color_blue: t!("ui.color_blue"),
        color_purple: t!("ui.color_purple"),
        change_password: t!("mobile.change_password"),
        confirm_password: t!("mobile.confirm_password"),
        repeat_password: t!("mobile.repeat_password"),
        repeat_mismatch: t!("mobile.repeat_mismatch"),
        create_vault: t!("mobile.create_vault"),
        current_password: t!("mobile.current_password"),
        forgot_password: t!("mobile.forgot_password"),
        issue_recovery: t!("mobile.issue_recovery"),
        new_password: t!("mobile.new_password"),
        new_vault_hint: t!("mobile.new_vault_hint"),
        no_recovery: t!("mobile.no_recovery"),
        password_changed: t!("msg.password_changed"),
        password_hint: t!("mobile.password_hint"),
        password_mismatch: t!("mobile.password_mismatch"),
        password_too_short: t!("mobile.password_too_short"),
        recovery_absent: t!("mobile.recovery_absent"),
        recovery_ack: t!("mobile.recovery_ack"),
        recovery_code: t!("mobile.recovery_code"),
        recovery_hint: t!("mobile.recovery_hint"),
        recovery_present: t!("mobile.recovery_present"),
        recovery_prompt: t!("mobile.recovery_prompt"),
        recovery_warning: t!("ui.lock_code_warning"),
        reissue_recovery: t!("mobile.reissue_recovery"),
        reissue_warning: t!("mobile.reissue_warning"),
        reset_done: t!("msg.reset_done"),
        reset_password: t!("mobile.reset_password"),
        reset_vault: t!("mobile.reset_vault"),
        reset_vault_confirm: t!("mobile.reset_vault_confirm"),
        reset_vault_hint: t!("mobile.reset_vault_hint"),
        security_section: t!("mobile.security_section"),

        allow: t!("mobile.allow"),
        device_id: t!("mobile.device_id"),
        pair_cancel_wait: t!("mobile.pair_cancel_wait"),
        pair_connected: t!("mobile.pair_connected"),
        pair_request: t!("mobile.pair_request"),
        pair_request_hint: t!("mobile.pair_request_hint"),
        pair_verification: t!("mobile.pair_verification"),
        pair_verify: t!("mobile.pair_verify"),
        pair_waiting: t!("mobile.pair_waiting"),
        pair_waiting_hint: t!("mobile.pair_waiting_hint"),
        reject: t!("mobile.reject"),

        data_section: t!("mobile.data_section"),
        section_general: t!("ui.settings_nav_general"),
        section_notes: t!("ui.settings_nav_notes"),
        section_lock: t!("ui.settings_nav_lock"),
        section_sync: t!("ui.settings_nav_sync"),
        section_about: t!("ui.settings_nav_about"),
        security_title: t!("ui.settings_security"),
        security_hint: t!("ui.settings_security_hint"),
        lock_now_hint: t!("ui.settings_lock_now_hint"),
        devices_title: t!("ui.settings_devices"),
        devices_hint: t!("ui.settings_devices_hint"),
        tagline: t!("ui.settings_tagline"),
        project_page: t!("ui.settings_project"),
        open: t!("ui.list_menu_open"),
        back: t!("mobile.back"),

        add_attachment: t!("ui.sticky_attach"),
        attach_file: t!("mobile.attach_file"),
        file_missing: t!("ui.sticky_file_missing"),
        file_remove: t!("ui.sticky_file_remove"),
        file_removed: t!("ui.sticky_file_removed"),
        file_save: t!("ui.sticky_file_save"),
        file_not_opened: t!("msg.file_not_opened"),
        file_unreadable: t!("msg.file_unreadable"),
        whole_markdown: t!("ui.sticky_markdown"),
        link_not_opened: t!("msg.link_not_opened"),
        memo_link_missing: t!("msg.memo_link_missing"),
    }
}

/// Opens the vault, creating it if needed. `vault_dir` is the synced directory,
/// `cache_db_path` the device-local SQLite file.
pub fn vault_open(vault_dir: String, cache_db_path: String, password: String) -> Result<()> {
    let store = Store::open(&cache_db_path)?;
    let vault = Vault::open_or_create(&vault_dir, password.as_bytes(), store)?;
    *vault_lock() = Some(vault);
    Ok(())
}

/// What this vault is called, empty until it has been named.
///
/// The name is part of the synced document, so it is the same on every paired device and
/// arrives on a new one with the memos.
pub fn vault_name() -> Result<String> {
    with_vault(|v| Ok(v.name()))
}

/// Renames the vault everywhere. Returns the name as stored — trimmed and cut to length —
/// so the screen shows what actually synced rather than what was typed.
pub fn vault_set_name(name: String) -> Result<String> {
    with_vault(|v| {
        v.set_name(&name)?;
        Ok(v.name())
    })
}

/// Closes the vault (log out).
pub fn vault_close() -> Result<()> {
    *vault_lock() = None;
    // A pending undo holds a memo's title and body in memory. A closed vault must leave no
    // memo text behind it, and an undo offered across a lock would put a memo back into a
    // vault the user has just shut.
    remember_delete(None);
    relock(&LAST_PHOTO_REMOVAL).take();
    relock(&LAST_FILE_REMOVAL).take();
    relock(&LAST_HISTORY).take();
    Ok(())
}

// ===========================================================================
// Master password and recovery code
// ===========================================================================
//
// The core does all of this by rewriting `vault.json`'s wrapper alone — no log and no blob
// is touched — so every call here is two Argon2id runs at worst and nothing to show progress
// for. See `ymemo_core::vault` for why that is safe.

/// Shortest new master password the app accepts; see `ymemo_core::crypto::MIN_PASSWORD_CHARS`.
pub fn password_min_chars() -> u32 {
    ymemo_core::crypto::MIN_PASSWORD_CHARS as u32
}

/// Whether `vault_dir` already holds a vault.
///
/// The lock screen asks before anything is unlocked, to tell "set a password" from "enter
/// the password" — and to know that the vault it just created is the one to show a recovery
/// code for.
pub fn vault_exists(vault_dir: String) -> bool {
    Path::new(&vault_dir).join("vault.json").exists()
}

/// Whether the vault at `vault_dir` has a recovery code, without opening it.
pub fn vault_has_recovery_code(vault_dir: String) -> bool {
    ymemo_core::vault::recovery_code_exists(&vault_dir)
}

/// Replaces the master password of the open vault, after checking the current one.
pub fn vault_change_password(current: String, new_password: String) -> Result<()> {
    with_vault(|v| v.change_password(current.as_bytes(), new_password.as_bytes()))
}

/// Issues a fresh recovery code, retiring any earlier one, and returns it.
///
/// **The only time the code is readable.** Only its Argon2id wrapper is stored, so a code
/// that is not written down is gone.
pub fn vault_issue_recovery_code() -> Result<String> {
    with_vault(|v| v.issue_recovery_code())
}

/// Sets a new master password from the recovery code, for a vault nobody can unlock.
///
/// Takes the directory rather than an open vault, because the whole point is that it cannot
/// be opened. Unlock with the new password afterwards; the recovery code stays valid.
pub fn vault_reset_password_with_recovery(
    vault_dir: String,
    code: String,
    new_password: String,
) -> Result<()> {
    ymemo_core::vault::reset_password_with_recovery(&vault_dir, &code, new_password.as_bytes())
}

/// Deletes this device's vault and its cache: the way out of a forgotten password when there
/// is no recovery code either.
///
/// **Unsharing comes first and is not optional.** Syncthing propagates deletions, so emptying
/// a folder it still carries would delete the memos on every paired device too. If the folder
/// cannot be released, nothing is deleted at all. The daemon keeps running: it is still this
/// device's identity, and the vault created next registers a folder under the same id.
pub fn vault_reset(vault_dir: String, cache_db_path: String) -> Result<()> {
    // Scoped so the sync lock is released before the vault lock is taken; the two are
    // reached from different Dart threads and one consistent order is what keeps that safe.
    {
        let guard = sync_lock();
        if let Some(st) = guard.as_ref() {
            // Wrapped so the message says *nothing was deleted*: a bare REST error here
            // reads like the wipe half-happened, which is the one thing it never does.
            st.remove_folder(VAULT_FOLDER_ID)
                .map_err(|_| anyhow!(t!("msg.unshare_before_reset")))?;
        }
    }

    ymemo_core::vault::wipe(&vault_dir)?;
    // The cache is a plaintext copy of everything the vault held, so it goes with it — and so
    // do the sidecars WAL mode keeps beside it, or a reset hands the memos back.
    Store::delete_file(&cache_db_path)?;
    relock(&DECIDED).clear();
    vault_close()
}

/// Turns memos into rows that say what is on them, asked once for the whole list.
fn rows_of(v: &Vault) -> Result<impl Fn(Memo) -> FfiMemo> {
    let (photos, files) = (v.store().memos_with_attachments()?, v.store().memos_with_files()?);
    Ok(move |m: Memo| FfiMemo {
        has_photo: photos.contains(&m.id),
        has_file: files.contains(&m.id),
        ..FfiMemo::from(m)
    })
}

/// Memos, most recently updated first.
pub fn memo_list() -> Result<Vec<FfiMemo>> {
    with_vault(|v| {
        let rows = rows_of(v)?;
        Ok(v.store()
            .list()?
            .into_iter()
            .map(rows)
            .collect())
    })
}

/// Creates (`id` = None) or updates (`id` = Some) a memo and returns its id.
pub fn memo_upsert(id: Option<String>, title: String, body: String) -> Result<String> {
    with_vault(|v| {
        let memo = match id {
            Some(id) => {
                let mut memo = v
                    .store()
                    .get(&id)?
                    .ok_or_else(|| anyhow!(t!("core.memo_not_found", id = id)))?;
                memo.title = title;
                memo.body = body;
                memo.updated_at = now_millis();
                memo
            }
            None => Memo::new(title, body),
        };
        v.upsert(&memo)?;
        Ok(memo.id)
    })
}

/// Throws away a memo that was opened and never written on, and says whether it did.
///
/// The composer creates the memo before the screen appears, so backing out of it without
/// typing used to leave a "New memo" row with nothing in it — one for every time anyone
/// tapped the button and changed their mind. The desktop discards the same way when a blank
/// sticky is closed; this is that rule, over the wire.
///
/// Deliberately **not** [`memo_delete`]: this leaves no undo behind it. A note that never
/// existed is not something to offer back, and putting it in the undo slot would stand in
/// front of a real delete the user might still want to take back.
pub fn memo_discard_if_blank(id: String) -> Result<bool> {
    with_vault(|v| {
        let Some(memo) = v.store().get(&id)? else {
            return Ok(false);
        };
        if !memo.is_blank() {
            return Ok(false);
        }
        // A photo or a file makes it a note, and a cache that cannot be read is not grounds
        // for deleting anything.
        if !v.store().attachments_of(&id)?.is_empty() || !v.store().files_of(&id)?.is_empty() {
            return Ok(false);
        }
        v.delete(&id)?;
        Ok(true)
    })
}

/// Deletes a memo, keeping it for one [`memo_undelete`]. One another device already deleted
/// is an error: said to be deleted here, it was offered back with nothing to put back.
pub fn memo_delete(id: String) -> Result<()> {
    let removed = with_vault(|v| {
        v.delete(&id)?.ok_or_else(|| anyhow!(t!("core.memo_not_found", id = id)))
    })?;
    remember_delete(Some(removed));
    Ok(())
}

/// Puts back whatever the last delete removed. Does nothing when there is nothing to undo.
///
/// Not a rollback: the deletion stays in the log and in the memo's history, and this is an
/// ordinary edit on top of it — so two devices acting on the same deletion merge instead of
/// fighting over it. See `Vault::undelete`.
pub fn memo_undelete() -> Result<bool> {
    let Some(deleted) = relock(&LAST_DELETE).take() else {
        return Ok(false);
    };
    // Kept when it could not be written: this is the only copy left, and can be tried again.
    with_vault(|v| v.undelete(&deleted).inspect_err(|_| remember_delete(Some(deleted.clone()))))?;
    Ok(true)
}

/// One past version of a memo, as the phone's history screen shows it.
///
/// The labels are built here rather than in Dart so that both platforms say the same words
/// about the same thing — they are the desktop's own `ui.history_*` strings, which is the
/// point: the two UIs drifting apart on wording is what makes them read as two products.
pub struct FfiRevision {
    /// Position in the core's own ordering, oldest first. What [`memo_restore`] takes.
    pub index: i32,
    /// Unix epoch millis; the phone formats it.
    pub at: i64,
    /// "This device" or "another device", already in the user's language.
    pub device: String,
    /// Created / edited / deleted.
    pub kind: String,
    /// The fields this revision changed, comma-separated and translated.
    pub changed: String,
    pub title: String,
    pub body: String,
    pub color: String,
    /// False for the revision that recorded a deletion; there is nothing in it to go back to.
    pub restorable: bool,
}

/// Every past version of one memo, **newest first** — the one you want back is nearly always
/// a recent one.
///
/// Read from the logs rather than the cache, so it is unaffected by the merge timer; see
/// `ymemo_core::history`.
pub fn memo_history(id: String) -> Result<Vec<FfiRevision>> {
    with_vault(|v| {
        let this_device = v.device_id().to_string();
        let revisions = v.history(ymemo_core::history::Entity::Memo, &id)?;
        let rows = revisions
            .iter()
            .enumerate()
            .rev()
            .map(|(index, r)| FfiRevision {
                index: index as i32,
                at: r.at,
                device: if r.device == this_device {
                    t!("ui.history_this_device")
                } else {
                    t!("ui.history_other_device")
                },
                kind: match r.kind {
                    RevisionKind::Created => t!("ui.history_created"),
                    RevisionKind::Edited => t!("ui.history_edited"),
                    RevisionKind::Deleted => t!("ui.history_deleted"),
                },
                // `created_at` is left out: it only moves when a deleted memo comes back, and
                // listing it beside the fields the user actually changed is noise. So is every
                // field there is, on the revision that made the memo.
                changed: if r.kind == RevisionKind::Created {
                    String::new()
                } else {
                    changes(r, index.checked_sub(1).map(|before| &revisions[before]))
                },
                title: r.field("title").to_string(),
                body: r.field("body").to_string(),
                color: r.field("color").to_string(),
                restorable: r.kind != RevisionKind::Deleted,
            })
            .collect();
        *relock(&LAST_HISTORY) = Some((id, revisions));
        Ok(rows)
    })
}

/// Writes one past version back as a new edit; `index` comes from [`FfiRevision::index`].
///
/// It is looked up in the history last read for this memo, the one on the screen: a merge
/// since then may have put other versions in between.
pub fn memo_restore(id: String, index: i32) -> Result<()> {
    with_vault(|v| {
        let revision = relock(&LAST_HISTORY)
            .as_ref()
            .filter(|(of, _)| *of == id)
            .and_then(|(_, revisions)| revisions.get(usize::try_from(index).ok()?).cloned())
            .ok_or_else(|| anyhow!(t!("msg.history_gone")))?;
        v.restore(ymemo_core::history::Entity::Memo, &id, &revision)
    })
}

/// What a version changed, the writing last and with the line itself: "내용" alone was on
/// every row of a memo's history. The desktop's window words it the same way.
fn changes(r: &ymemo_core::history::Revision, before: Option<&ymemo_core::history::Revision>) -> String {
    let named = |f: &&String| !["created_at", "body"].contains(&f.as_str());
    let mut out: Vec<String> = r.changed.iter().filter(named).map(|f| field_label(f)).collect();
    if r.changed.iter().any(|f| f == "body") {
        let before = before.map_or("", |b| b.field("body"));
        let line = ymemo_core::history::changed_line(before, r.field("body"));
        let label = field_label("body");
        out.push(line.map_or(label.clone(), |line| format!("{label}: {line}")));
    }
    out.join(", ")
}

/// A document field name in the user's language; the desktop's own labels.
fn field_label(field: &str) -> String {
    match field {
        "title" => t!("ui.history_field_title"),
        "body" => t!("ui.history_field_body"),
        "name" => t!("ui.history_field_name"),
        "color" => t!("ui.history_field_color"),
        "opacity" => t!("ui.history_field_opacity"),
        "group_id" | "parent_id" => t!("ui.history_field_folder"),
        other => other.to_string(),
    }
}

/// Sets the palette key.
pub fn memo_set_color(id: String, color: String) -> Result<()> {
    with_vault(|v| {
        let mut memo = v
            .store()
            .get(&id)?
            .ok_or_else(|| anyhow!(t!("core.memo_not_found", id = id)))?;
        memo.color = color;
        memo.updated_at = now_millis();
        v.upsert(&memo)
    })
}

/// Turns the whole memo into markdown, or back. A title taken from the writing is taken again:
/// a heading loses its hashes, or gets them back.
pub fn memo_set_markdown(id: String, markdown: bool) -> Result<()> {
    with_vault(|v| {
        let mut memo = v
            .store()
            .get(&id)?
            .ok_or_else(|| anyhow!(t!("core.memo_not_found", id = id)))?;
        if memo.markdown == markdown {
            return Ok(());
        }
        let derived = |m: &Memo| ymemo_core::title::derive_title(&m.body, m.markdown);
        let taken = !memo.title.is_empty() && memo.title == derived(&memo);
        memo.markdown = markdown;
        if taken {
            memo.title = derived(&memo);
        }
        memo.updated_at = now_millis();
        v.upsert(&memo)
    })
}

/// Moves a memo into a group; an empty `group_id` moves it to the top level.
pub fn memo_set_group(id: String, group_id: String) -> Result<()> {
    with_vault(|v| {
        let mut memo = v
            .store()
            .get(&id)?
            .ok_or_else(|| anyhow!(t!("core.memo_not_found", id = id)))?;
        memo.group_id = group_id;
        memo.updated_at = now_millis();
        v.upsert(&memo)
    })
}

/// Photos on one memo, in the order they were added.
pub fn attachment_list(memo_id: String) -> Result<Vec<FfiAttachment>> {
    with_vault(|v| {
        Ok(v.store()
            .attachments_of(&memo_id)?
            .into_iter()
            .map(FfiAttachment::from)
            .collect())
    })
}

/// Attaches a photo; `data` is the original file bytes.
///
/// Dart decodes and passes `width_px`/`height_px`, so the core needs no image decoder. Pass
/// 0 when unknown and the aspect ratio falls back to 1:1.
pub fn attachment_add(
    memo_id: String,
    data: Vec<u8>,
    name: String,
    mime: String,
    width_px: i64,
    height_px: i64,
) -> Result<FfiAttachment> {
    with_vault(|v| {
        Ok(v.attach(&memo_id, &data, &name, &mime, width_px, height_px)?
            .into())
    })
}

/// Every memo as Markdown files in a zip, photos included; see `ymemo_core::export`.
/// **Plaintext** — for the user's own "save as" and nothing else. Written to `fd`, which is
/// closed here: whole in memory, a vault with many photos was more than the phone allows.
pub fn export_markdown_zip(fd: i32) -> Result<()> {
    let file = open_fd(fd)?;
    let export = with_vault(|v| ymemo_core::export::Export::of(v))?;
    export.write_to(std::io::BufWriter::new(file))
}

/// Photo bytes. Errors while the blob has not synced yet; draw a placeholder instead.
pub fn attachment_bytes(hash: String) -> Result<Vec<u8>> {
    with_vault(|v| v.attachment_bytes(&hash))
}

/// Whether the photo has arrived on this device; do not ask for bytes if it has not.
pub fn attachment_has_blob(hash: String) -> Result<bool> {
    with_vault(|v| Ok(v.has_blob(&hash)))
}

/// Sets where the photo sits on the note and how wide it is, in one write.
///
/// The position is a fraction of the note (per-mille) rather than pixels, so a photo dropped
/// two thirds of the way down a phone screen is two thirds of the way down a desktop sticky
/// too. Both are clamped by the core.
pub fn attachment_set_layout(
    id: String,
    x_permille: i64,
    y_permille: i64,
    width_em_milli: i64,
) -> Result<()> {
    with_vault(|v| v.set_attachment_layout(&id, x_permille, y_permille, width_em_milli))
}

/// Puts a photo **into** the writing after `after_line` lines of it, opening `rows` blank
/// lines to stand in.
///
/// A fact about the memo, not about this device: a photo put into the writing here is in the
/// writing on the desktop sticky too, at the same words. The room is real blank lines in the
/// body — see `Vault::place_attachment_in_writing`, which writes both halves together.
/// Returns the memo's body **after** the room was opened, because that is what the editor on
/// screen now has to be showing: the writing it is holding is a version of the note without
/// the gap in it, and saving that back over the top would close the room again.
pub fn attachment_place_in_writing(id: String, after_line: i64, rows: u32) -> Result<String> {
    with_vault(|v| {
        v.place_attachment_in_writing(&id, after_line, rows as usize)?;
        body_of_attachment(v, &id)
    })
}

/// Takes a photo back out of the writing, closing the room it stood in, and lays it on top.
/// Returns the body without the room, for the same reason as above.
pub fn attachment_take_out_of_writing(id: String) -> Result<String> {
    with_vault(|v| {
        v.take_attachment_out_of_writing(&id, ymemo_core::PhotoMode::Float)?;
        body_of_attachment(v, &id)
    })
}

/// The body of the memo a photo belongs to; empty when either has gone.
fn body_of_attachment(v: &mut Vault, attachment_id: &str) -> Result<String> {
    let Some(a) = v.store().get_attachment(attachment_id)? else {
        return Ok(String::new());
    };
    Ok(v.store().get(&a.memo_id)?.map(|m| m.body).unwrap_or_default())
}

/// Removes a photo, closing its room in the writing if it stood in one, and keeps it for
/// [`attachment_restore`]. Returns the memo's body afterwards, for the editor to show — the
/// room's blank lines may just have gone from it. Save the editor first, as for moving a
/// photo into the writing.
pub fn attachment_remove(id: String) -> Result<String> {
    with_vault(|v| {
        // Already gone is an error, not an empty body: the editor would take that for the memo.
        let Some(memo_id) = v.store().get_attachment(&id)?.map(|a| a.memo_id) else {
            return Err(anyhow!(t!("core.attachment_not_found", id = id)));
        };
        let removed = v.remove_attachment(&id)?;
        *relock(&LAST_PHOTO_REMOVAL) = removed;
        Ok(v.store().get(&memo_id)?.map(|m| m.body).unwrap_or_default())
    })
}

/// Puts back the photo [`attachment_remove`] last took, room and all. Returns the memo's body
/// afterwards, or `None` when there was nothing to put back.
pub fn attachment_restore() -> Result<Option<String>> {
    let Some(removed) = relock(&LAST_PHOTO_REMOVAL).take() else {
        return Ok(None);
    };
    with_vault(|v| {
        // Kept when it could not be written, to be tried again.
        v.restore_attachment(&removed)
            .inspect_err(|_| *relock(&LAST_PHOTO_REMOVAL) = Some(removed.clone()))?;
        Ok(v.store().get(&removed.attachment.memo_id)?.map(|m| m.body))
    })
}

/// A file on a memo, as handed to Dart; its bytes only ever go to a file.
pub struct FfiFile {
    pub id: String,
    pub memo_id: String,
    pub hash: String,
    pub name: String,
    /// `name` made safe to write a file under, its extension kept.
    pub safe_name: String,
    pub size: i64,
    /// Its bytes have not arrived from the other device yet.
    pub missing: bool,
}

fn file_row(v: &Vault, f: ymemo_core::AttachedFile) -> FfiFile {
    FfiFile {
        missing: !v.has_blob(&f.hash),
        safe_name: ymemo_core::export::file_name(&f.name),
        id: f.id,
        memo_id: f.memo_id,
        hash: f.hash,
        name: f.name,
        size: f.size,
    }
}

/// The files on a memo, oldest first.
pub fn file_list(memo_id: String) -> Result<Vec<FfiFile>> {
    with_vault(|v| Ok(v.store().files_of(&memo_id)?.into_iter().map(|f| file_row(v, f)).collect()))
}

/// Puts what `fd` reads on the memo as a file called `name`, and closes it. One over the limit
/// is refused before it is all in memory.
pub fn file_add(memo_id: String, name: String, fd: i32) -> Result<FfiFile> {
    use std::io::Read;
    let source = open_fd(fd)?;
    let mut data = Vec::new();
    source.take(ymemo_core::MAX_FILE_BYTES + 1).read_to_end(&mut data)?;
    let added = with_vault(|v| {
        let file = v.attach_file(&memo_id, &data, &name)?;
        Ok(file_row(v, file))
    });
    drop(data);
    ymemo_core::give_back_memory();
    added
}

/// Writes a file's bytes to `fd`, a place the user chose, and closes it.
pub fn file_save(id: String, fd: i32) -> Result<()> {
    use std::io::Write;
    let mut to = open_fd(fd)?;
    to.write_all(&bytes_of_file(&id)?)?;
    ymemo_core::give_back_memory();
    Ok(())
}

/// Writes a plaintext copy of a file under `dir` for another app to open, and returns its
/// path. The caller clears `dir` when the vault is locked.
pub fn file_open_copy(id: String, dir: String) -> Result<String> {
    let name = with_vault(|v| {
        let file = v.store().get_file(&id)?;
        file.map(|f| f.name).ok_or_else(|| anyhow!(t!("core.file_not_found", id = id)))
    })?;
    let own = Path::new(&dir).join(&id);
    std::fs::create_dir_all(&own)?;
    let path = own.join(ymemo_core::export::file_name(&name));
    if !path.exists() {
        ymemo_core::fsutil::write_atomic_private(&path, &bytes_of_file(&id)?)?;
        ymemo_core::give_back_memory();
    }
    Ok(path.to_string_lossy().into_owned())
}

/// Takes a file off its memo, keeping it for one [`file_restore`].
pub fn file_remove(id: String) -> Result<()> {
    let removed = with_vault(|v| {
        v.remove_file(&id)?.ok_or_else(|| anyhow!(t!("core.file_not_found", id = id)))
    })?;
    *relock(&LAST_FILE_REMOVAL) = Some(removed);
    Ok(())
}

/// Puts back the file [`file_remove`] last took. False when there is none.
pub fn file_restore() -> Result<bool> {
    let Some(removed) = relock(&LAST_FILE_REMOVAL).take() else { return Ok(false) };
    with_vault(|v| {
        // Kept when it could not be written, to be tried again.
        v.restore_file(&removed)
            .inspect_err(|_| *relock(&LAST_FILE_REMOVAL) = Some(removed.clone()))
    })?;
    Ok(true)
}

fn bytes_of_file(id: &str) -> Result<Vec<u8>> {
    with_vault(|v| {
        let file = v.store().get_file(id)?;
        let file = file.ok_or_else(|| anyhow!(t!("core.file_not_found", id = id)))?;
        v.attachment_bytes(&file.hash)
    })
}

/// Takes over a descriptor the host detached for this call.
#[cfg(unix)]
fn open_fd(fd: i32) -> Result<std::fs::File> {
    use std::os::fd::FromRawFd;
    // SAFETY: the host detached the descriptor for this call, so nothing else owns it.
    Ok(unsafe { std::fs::File::from_raw_fd(fd) })
}

#[cfg(not(unix))]
fn open_fd(fd: i32) -> Result<std::fs::File> {
    anyhow::bail!("no descriptor {fd} on this system")
}

/// All groups, sorted by name.
pub fn group_list() -> Result<Vec<FfiGroup>> {
    with_vault(|v| Ok(v.store().list_groups()?.into_iter().map(FfiGroup::from).collect()))
}

/// The folders directly inside `parent_id` (`""` for the top level), name-sorted.
///
/// The resolution is the core's, not Dart's, so the same defence applies on both platforms:
/// a group whose ancestry loops — which CRDTs allow, since a concurrent move on two devices
/// keeps both parents — or whose parent is gone surfaces at the top level instead of being
/// unreachable. Dart walking `parent_id` itself could loop forever on exactly that case.
pub fn group_children(parent_id: String) -> Result<Vec<FfiGroup>> {
    with_vault(|v| {
        let groups = v.store().list_groups()?;
        Ok(ymemo_core::group_children(&groups)
            .remove(&parent_id)
            .unwrap_or_default()
            .into_iter()
            .map(FfiGroup::from)
            .collect())
    })
}

/// The memos in one folder, newest first.
///
/// A memo whose group has been deleted elsewhere is shown at the **top level** rather than
/// nowhere, which is what the desktop list does too. Anything else would read as data loss.
pub fn memos_in_group(group_id: String) -> Result<Vec<FfiMemo>> {
    with_vault(|v| {
        let known: std::collections::HashSet<String> =
            v.store().list_groups()?.into_iter().map(|g| g.id).collect();
        let rows = rows_of(v)?;
        let at_root = group_id.is_empty();
        Ok(v.store()
            .list()?
            .into_iter()
            .filter(|m| {
                if known.contains(&m.group_id) {
                    m.group_id == group_id
                } else {
                    at_root // no group, or one that is gone
                }
            })
            .map(rows)
            .collect())
    })
}

/// Places a memo between two others in a folder, arranging the folder if nothing ever has.
///
/// `after` is the memo it goes below and `before` the one it goes above, both by id and both
/// from the destination folder; `None` on either side means the end of the folder. Passing a
/// folder other than the memo's current one moves it there and places it in one write.
///
/// The arrangement syncs, and two devices rearranging the same folder at once keep both
/// changes — see `ymemo_core::order` for why it is a key between neighbours and not a
/// position number.
pub fn memo_move(
    id: String,
    group_id: String,
    after: Option<String>,
    before: Option<String>,
) -> Result<()> {
    with_vault(|v| v.move_memo(&id, &group_id, after.as_deref(), before.as_deref()))
}

/// Creates a group and returns its id.
pub fn group_create(name: String, parent_id: String) -> Result<String> {
    with_vault(|v| {
        let mut group = Group::new(name);
        group.parent_id = parent_id;
        v.upsert_group(&group)?;
        Ok(group.id)
    })
}

/// Renames a group.
pub fn group_rename(id: String, name: String) -> Result<()> {
    with_vault(|v| {
        let mut group = v
            .store()
            .get_group(&id)?
            .ok_or_else(|| anyhow!(t!("core.group_not_found", id = id)))?;
        group.name = name;
        group.updated_at = now_millis();
        v.upsert_group(&group)
    })
}

/// Sets a group's palette key. Folders carry a color just like memos and sync it the same
/// way, so the two UIs agree on what a folder looks like.
pub fn group_set_color(id: String, color: String) -> Result<()> {
    with_vault(|v| {
        let mut group = v
            .store()
            .get_group(&id)?
            .ok_or_else(|| anyhow!(t!("core.group_not_found", id = id)))?;
        group.color = color;
        group.updated_at = now_millis();
        v.upsert_group(&group)
    })
}

/// Deletes a group; its memos and subgroups move up instead of being deleted. One already
/// gone is an error, as for [`memo_delete`].
pub fn group_delete(id: String) -> Result<()> {
    let removed = with_vault(|v| {
        v.delete_group(&id)?.ok_or_else(|| anyhow!(t!("core.group_not_found", id = id)))
    })?;
    remember_delete(Some(removed));
    Ok(())
}

/// Merges the other devices' logs into the local state; call it after the transport has
/// delivered new logs. Whether there was anything new from them; this device's own writes are
/// not.
pub fn sync_rebuild() -> Result<bool> {
    let merged = with_vault(|v| {
        settle_decided(v);
        v.rebuild()
    })?;
    apply_revocations();
    Ok(merged)
}

/// Tells the daemon about the removals the vault carries; see the desktop's twin in
/// `ymemo-desktop/src/sync.rs`.
///
/// Best effort and silent: it runs after every merge, the daemon may be down, and a failure
/// here is not something the person reading their memos can act on.
fn apply_revocations() {
    let sync_guard = sync_lock();
    let Some(st) = sync_guard.as_ref() else { return };
    let vault_guard = vault_lock();
    let Some(v) = vault_guard.as_ref() else { return };

    match v.is_revoked_here() {
        // Removed from the vault by another device: stop carrying the folder. What is already
        // on this phone stays — a removal is not a remote wipe.
        Ok(true) => {
            if let Err(e) = st.remove_folder(VAULT_FOLDER_ID) {
                diag!("could not stop syncing after being removed from the vault: {e}");
            }
            return;
        }
        Ok(false) => {}
        Err(e) => diag!("could not tell whether this device was removed: {e}"),
    }
    let ids: Vec<String> = match v.revoked_devices() {
        Ok(list) => list.into_iter().map(|d| d.device_id).collect(),
        Err(e) => {
            diag!("could not read the removed devices: {e}");
            return;
        }
    };
    // The daemon can take seconds to answer, and saving a memo needs this lock.
    drop(vault_guard);
    if let Err(e) = st.apply_revocations(VAULT_FOLDER_ID, &ids) {
        diag!("could not apply the removed devices: {e}");
    }
}

// ===========================================================================
// Transport (Syncthing)
// ===========================================================================
//
// Same daemon as the desktop, same core code driving it (`ymemo_core::sync`); only the way
// it is started differs. Android may execute a binary **only** from the app's native library
// directory, so the app ships syncthing as `libsyncthing.so` in `jniLibs/` and hands the path
// down here — there is no `find_binary()` guessing on mobile, and none is wanted.
//
// **The daemon runs only while the app is in the foreground.** Dart starts it on resume and
// stops it on pause. Android freezes background processes anyway, so pretending otherwise
// would only cost battery and a permanent notification; a memo app can sync while it is
// open. (If the process is killed outright, `PR_SET_PDEATHSIG` in the core takes the daemon
// with it, so nothing is left running.)

/// Another device sharing this vault.
pub struct FfiSharedDevice {
    /// Syncthing device id — also what unpairing takes.
    pub id: String,
    /// Name the peer announced; empty when it has none.
    pub name: String,
    pub connected: bool,
}

/// Starts the daemon and registers the vault directory, returning this device's pairing code.
///
/// Idempotent, which is what makes it safe to call on every resume. The first start generates
/// the device key and can take a few seconds; flutter_rust_bridge runs this off the UI thread
/// on its own.
pub fn sync_start(binary_path: String, home_dir: String, vault_dir: String) -> Result<String> {
    let mut guard = sync_lock();

    // Holding a handle is not the same as having a daemon: Android kills backgrounded child
    // processes under memory pressure, and nothing tells us when it does. Ask the daemon
    // something, and if it does not answer, drop it and start a fresh one — otherwise the app
    // would report sync as running until it was restarted by hand.
    if let Some(st) = guard.as_ref() {
        match st.device_id() {
            Ok(id) => return Ok(PairingCode::new(&id).encode()),
            Err(_) => *guard = None,
        }
    }

    // Sync starts before the vault is unlocked, so this may be a device where the directory
    // does not exist yet; syncthing is being pointed at it either way.
    std::fs::create_dir_all(&vault_dir)?;
    let st = Syncthing::spawn(Path::new(&binary_path), Path::new(&home_dir))?;
    st.ensure_folder(VAULT_FOLDER_ID, "Ymemo Vault", Path::new(&vault_dir))?;
    // For the peers paired before the app asked for introductions; see `ensure_introducers`.
    st.ensure_introducers(VAULT_FOLDER_ID)?;
    let id = st.device_id()?;
    *guard = Some(st);
    Ok(PairingCode::new(&id).encode())
}

/// Tells the daemon what to call this device, which is the name its peers show.
///
/// Android has no useful hostname — Syncthing falls back to `localhost` — so Dart passes the
/// name the platform knows. Doing nothing when the daemon is down is correct; Dart calls this
/// again once it is up. See `Syncthing::set_my_name` for why the name has to be in place
/// before a peer first connects.
pub fn sync_set_device_name(name: String) -> Result<()> {
    let guard = sync_lock();
    let Some(st) = guard.as_ref() else { return Ok(()) };
    st.set_my_name(&name)
}

/// Re-registers the vault directory with the running daemon.
///
/// [`sync_start`] does this on its first run and then short-circuits, so a vault created
/// after [`vault_reset`] — which removes the folder on purpose — would sit there unshared
/// until the app was next restarted. Doing nothing when the daemon is down is correct: the
/// next `sync_start` registers it anyway.
pub fn sync_ensure_folder(vault_dir: String) -> Result<()> {
    let guard = sync_lock();
    let Some(st) = guard.as_ref() else { return Ok(()) };
    st.ensure_folder(VAULT_FOLDER_ID, "Ymemo Vault", Path::new(&vault_dir))?;
    st.ensure_introducers(VAULT_FOLDER_ID)
}

/// Applies the sync timings to the vault folder of the running daemon.
///
/// Separate from [`sync_ensure_folder`] for the reason the core keeps them apart: that one
/// returns early on a folder that already exists — every device after its first run — so a
/// settings change would never reach the daemon through it.
///
/// Doing nothing while the daemon is down is correct; Dart calls this again once it is up.
pub fn sync_set_timing(watch_delay_seconds: i32, rescan_seconds: i32) -> Result<()> {
    let guard = sync_lock();
    let Some(st) = guard.as_ref() else { return Ok(()) };
    st.set_folder_timing(VAULT_FOLDER_ID, watch_delay_seconds, rescan_seconds)
}

/// Applies the `.stversions` retention to the vault folder of the running daemon.
///
/// Kept apart from [`sync_set_timing`] because the two are different questions — how fast
/// syncing is versus how much disk it may keep — and a phone is where the second one bites.
pub fn sync_set_versioning(keep_days: i32) -> Result<()> {
    let guard = sync_lock();
    let Some(st) = guard.as_ref() else { return Ok(()) };
    st.set_folder_versioning(VAULT_FOLDER_ID, keep_days)
}

/// Holds or releases file transfer, for "sync only on Wi-Fi".
///
/// The daemon keeps running either way: paused only stops the vault folder, so a device can
/// still be paired over mobile data and starts catching up the moment the phone is back on
/// an unmetered network.
pub fn sync_set_paused(paused: bool) -> Result<()> {
    let guard = sync_lock();
    let Some(st) = guard.as_ref() else { return Ok(()) };
    st.set_folder_paused(VAULT_FOLDER_ID, paused)
}

/// Stops the daemon. Safe to call when it is not running.
pub fn sync_stop() -> Result<()> {
    // Dropping it shuts the daemon down over REST, then kills it if it will not go.
    *sync_lock() = None;
    Ok(())
}

/// Pairs with a scanned or typed code: registers the peer and shares the vault with it.
///
/// Returns the peer's device id, which the screen then waits on: this side is now dialling a
/// device that has never heard of it, so nothing syncs until the **other** device allows the
/// request in (`sync_pending_devices` there). It no longer has to be given this device's code
/// by hand — that was the second scan nobody remembered to do.
pub fn sync_pair_with(code: String) -> Result<String> {
    let peer = PairingCode::decode(&code)?.syncthing_device_id;
    with_sync(|st| st.share_folder_with(VAULT_FOLDER_ID, &peer))?;
    // Deliberately pairing with a device again lifts an earlier removal, or the other devices
    // would go on dropping it.
    let _ = decide_device(&peer, true);
    Ok(peer)
}

/// Devices this vault is shared with, ourselves excluded.
pub fn sync_devices() -> Result<Vec<FfiSharedDevice>> {
    with_sync(|st| {
        Ok(st
            .shared_devices(VAULT_FOLDER_ID)?
            .into_iter()
            .map(|d| FfiSharedDevice { id: d.id, name: d.name, connected: d.connected })
            .collect())
    })
}

/// Removes a peer from the vault, on every device that shares it.
///
/// The decision goes into the vault first so it travels: every peer is an introducer, so a
/// peer dropped here alone is handed straight back by the devices that still have it. The
/// device being removed keeps the memos it already has — this is not a remote wipe, and not
/// a lock either; see `RevokedDevice`.
pub fn sync_unpair(device_id: String) -> Result<()> {
    // Also reachable from the lock screen, where it is written down once the vault opens.
    decide_device(&device_id, false)?;
    with_sync(|st| st.unshare_folder_with(VAULT_FOLDER_ID, &device_id))?;
    // Straight away, rather than on the next merge: the peer's entry is parked so a
    // re-introduction in the meantime lands on nothing live.
    apply_revocations();
    Ok(())
}

// ===========================================================================
// Incoming pairing requests
// ===========================================================================
//
// The half of pairing that used to be missing. A device that scans this one's code adds it
// and starts dialling; Syncthing here refuses the unknown caller and files it as a pending
// device, which is what turns up in `sync_pending_devices`. Allowing one is the same
// `share_folder_with` the scan side already did, in the other direction.

/// A device asking to be let in.
pub struct FfiPendingDevice {
    /// Syncthing device id; the handle for approving or rejecting.
    pub id: String,
    /// The name it announced. **It chose this itself**, so the UI must show it as a hint
    /// next to the id and never in place of one.
    pub name: String,
    /// The eight characters the other device is showing on its own screen right now. The
    /// user comparing the two is what makes an approval safe; see `ymemo_core::pairing`.
    pub verification_code: String,
}

/// Requests waiting for an answer, oldest first, minus the ones already rejected.
pub fn sync_pending_devices() -> Result<Vec<FfiPendingDevice>> {
    let rejected = rejected_lock().clone().unwrap_or_default();
    with_sync(|st| {
        let my_id = st.device_id()?;
        Ok(st
            .pending_devices()?
            .into_iter()
            .filter(|d| !rejected.contains(&d.id))
            .map(|d| FfiPendingDevice {
                verification_code: pairing::verification_code(&my_id, &d.id),
                id: d.id,
                name: d.name,
            })
            .collect())
    })
}

/// Allows a device in: shares the vault with it, completing the link.
///
/// Syncthing drops the pending entry as soon as the device is in the config, so there is
/// nothing to clear afterwards.
pub fn sync_approve_device(device_id: String) -> Result<()> {
    // An id that was rejected and then approved must not stay filtered out of the list.
    if let Some(set) = rejected_lock().as_mut() {
        set.remove(&device_id);
    }
    with_sync(|st| st.share_folder_with(VAULT_FOLDER_ID, &device_id))?;
    // Allowing a device that had been removed lifts the removal, or the next merge would
    // apply the list and park it again.
    let _ = decide_device(&device_id, true);
    Ok(())
}

/// Turns a device away and stops asking about it for the rest of this run.
pub fn sync_reject_device(device_id: String) -> Result<()> {
    rejected_lock().get_or_insert_with(HashSet::new).insert(device_id.clone());
    // Best effort: the local answer is what actually silences the prompt, and a daemon that
    // has already gone away has no list to clear.
    let _ = with_sync(|st| st.dismiss_pending_device(&device_id));
    Ok(())
}

/// The verification code to show while waiting for `peer_device_id` to allow this device in.
///
/// The same eight characters the other side sees on its approval prompt, derived from the
/// two device ids alone.
pub fn sync_verification_code(peer_device_id: String) -> Result<String> {
    let peer = PairingCode::decode(&peer_device_id)?.syncthing_device_id;
    with_sync(|st| Ok(pairing::verification_code(&st.device_id()?, &peer)))
}

// ===========================================================================
// LAN pairing (the 6-digit code)
// ===========================================================================
//
// Two devices on one network swap ids over a rotating 6-digit code instead of a scanned or
// typed 63-character one (`ymemo_core::lan_pair`). Unlike the QR path this finishes **both**
// halves: whichever side answers registers the other, so nobody has to go and do a second
// step on the other device.
//
// The listener runs only while the pairing screen is open. That is what the core intends by
// "pairing mode", and on a phone it also keeps a UDP socket and a wifi multicast lock from
// sitting there all day.

/// Registers a peer learnt over LAN with the running daemon.
///
/// Kept separate so the LAN lock is never held while the sync lock is taken — the two are
/// touched from a Dart timer and a Dart button at the same time, and one consistent order is
/// what keeps that from deadlocking.
fn share_with_peer(peer_id: &str) -> Result<()> {
    with_sync(|st| st.share_folder_with(VAULT_FOLDER_ID, peer_id))?;
    // As with a scanned code: pairing again on purpose lifts an earlier removal.
    let _ = decide_device(peer_id, true);
    Ok(())
}

/// Enters pairing mode and returns the code to show. Needs the daemon, since the code's whole
/// purpose is to hand over its device id.
pub fn lan_start() -> Result<String> {
    let device_id = with_sync(|st| st.device_id())?;
    let mut guard = lan_lock();
    if guard.is_none() {
        // In the user's words, the desktop's: it was "Address already in use (os error 98)".
        let listener = lan_pair::PairListener::start(device_id).map_err(|e| {
            diag!("no pairing code: {e}");
            anyhow!(t!("ui.pair_lan_no_code"))
        })?;
        *guard = Some(listener);
    }
    Ok(guard.as_ref().expect("just started").code())
}

/// The code currently on offer. It rotates every minute, so the screen re-reads it.
pub fn lan_code() -> Result<Option<String>> {
    Ok(lan_lock().as_ref().map(|l| l.code()))
}

/// Leaves pairing mode: the socket closes and the code stops being answered.
pub fn lan_stop() -> Result<()> {
    *lan_lock() = None;
    Ok(())
}

/// Picks up devices that paired with **us** (they typed our code) and shares the vault with
/// each. Returns their ids, for the screen to report. Poll it while pairing mode is on.
pub fn lan_poll_paired() -> Result<Vec<String>> {
    let peers: Vec<String> = {
        let guard = lan_lock();
        let Some(listener) = guard.as_ref() else { return Ok(Vec::new()) };
        std::iter::from_fn(|| listener.next_paired_peer()).collect()
    };
    // Taken off the listener already, so one that fails must not take the rest with it.
    Ok(peers
        .into_iter()
        .filter(|peer| match share_with_peer(peer) {
            Ok(()) => true,
            Err(e) => {
                diag!("could not share the vault with a paired device: {e}");
                false
            }
        })
        .collect())
}

/// Pairs with the device showing `code`: broadcasts for it, and on an answer shares the vault
/// with it. `None` means nobody answered in time — a wrong or expired code, or a network that
/// drops broadcasts.
///
/// Blocks for up to `timeout_secs`; flutter_rust_bridge keeps that off the UI thread.
pub fn lan_join(code: String, timeout_secs: u64) -> Result<Option<String>> {
    let device_id = with_sync(|st| st.device_id())?;
    let found = lan_pair::join(&code, &device_id, std::time::Duration::from_secs(timeout_secs))?;
    if let Some(peer) = &found {
        share_with_peer(peer)?;
    }
    Ok(found)
}

// ===========================================================================
// Device-local settings
// ===========================================================================
//
// The mobile counterpart of the desktop's `settings.json`, and the same rule applies: this is
// **device-local and never synced**. It lives in the app's private directory, not in the vault
// directory, because a synced preference would mean one device deciding another's language.
//
// Dart passes the path rather than the app deriving one: the platform directories are the
// Flutter side's business, exactly as they are for the vault.

/// Preferences as Dart sees them. Every field has a default, so a file written by an older
/// version still loads.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct FfiSettings {
    /// `"auto"` (system locale), `"ko"` or `"en"`.
    pub lang: String,
    /// Days the vault reopens without the password after one unlock; 0 asks every time.
    pub unlock_days: i32,
    /// Close the vault when the app leaves the foreground.
    pub lock_on_background: bool,
    /// How often other devices' changes are pulled in, in seconds.
    ///
    /// Was fixed at 15 in Dart before it became a setting; the default keeps that.
    pub merge_seconds: i32,
    /// How long Syncthing waits after a write before it ships the file, in seconds.
    ///
    /// The delay a user notices is this **plus** [`FfiSettings::merge_seconds`] on the other
    /// device; see `ymemo_core::sync::Syncthing::set_folder_timing`.
    pub watch_delay_seconds: i32,
    /// How often Syncthing sweeps the vault for changes its watcher missed, in seconds.
    pub rescan_seconds: i32,
    /// Days a replaced file's previous copy is kept in `.stversions`; 0 keeps none.
    ///
    /// **Not** where the memo history comes from — that is read back out of the logs. This is
    /// the backstop for a log file that got truncated, and on a phone it is also the one
    /// advanced setting that costs storage rather than battery.
    pub keep_versions_days: i32,
    /// Android only: hold syncing while the phone is on a metered network.
    ///
    /// Off by default, so an update never silently stops syncing for someone who was happy
    /// with it. Memos are tiny; what this really guards is photos.
    pub wifi_only_sync: bool,
    /// Android only: reopen the vault with the device's fingerprint instead of the password.
    ///
    /// The core has no part in this beyond remembering the answer — biometrics cannot derive
    /// a key, so what the switch really turns on is **a copy of the data key kept in the
    /// platform keystore**, released by the app once the fingerprint checks out. That is the
    /// same trade `unlock_days` makes and the reason both default to off.
    pub biometric_unlock: bool,
    /// Ask GitHub about newer releases. The app's only outbound request.
    pub update_check: bool,
    /// When that last happened (epoch millis), so it is not asked on every start.
    pub last_update_check: i64,
    /// Palette key a new memo starts with, as the desktop's setting of the same name.
    pub default_color: String,
}

impl Default for FfiSettings {
    fn default() -> Self {
        Self {
            lang: "auto".into(),
            unlock_days: 0,
            lock_on_background: true,
            merge_seconds: 15,
            // Syncthing's own defaults, so an existing install behaves as it did before.
            watch_delay_seconds: 10,
            rescan_seconds: 60,
            keep_versions_days: 30,
            wifi_only_sync: false,
            biometric_unlock: false,
            update_check: true,
            last_update_check: 0,
            default_color: "yellow".into(),
        }
    }
}

impl FfiSettings {
    /// Clamps everything on the way in and out, so a hand-edited file cannot put the app in a
    /// state its own UI could not produce.
    fn sanitize(&mut self) {
        if self.lang != "auto" && ymemo_i18n::Lang::parse(&self.lang).is_none() {
            self.lang = "auto".into();
        }
        self.unlock_days = self.unlock_days.clamp(0, UNLOCK_DAYS_MAX);
        self.merge_seconds = self.merge_seconds.clamp(MERGE_SECONDS_RANGE.0, MERGE_SECONDS_RANGE.1);
        self.watch_delay_seconds =
            self.watch_delay_seconds.clamp(WATCH_DELAY_RANGE.0, WATCH_DELAY_RANGE.1);
        self.rescan_seconds =
            self.rescan_seconds.clamp(RESCAN_SECONDS_RANGE.0, RESCAN_SECONDS_RANGE.1);
        self.keep_versions_days = self.keep_versions_days.clamp(0, KEEP_VERSIONS_DAYS_MAX);
        if !matches!(self.default_color.as_str(), "yellow" | "pink" | "green" | "blue" | "purple") {
            self.default_color = "yellow".into();
        }
        if self.last_update_check < 0 || self.last_update_check > now_millis() {
            self.last_update_check = 0;
        }
    }
}

/// Longest stay-unlocked window, matching the desktop's.
pub const UNLOCK_DAYS_MAX: i32 = 365;
/// The three timing bounds, matching the desktop's so the two UIs offer the same range.
pub const MERGE_SECONDS_RANGE: (i32, i32) = (3, 3600);
pub const WATCH_DELAY_RANGE: (i32, i32) = (1, 60);
pub const RESCAN_SECONDS_RANGE: (i32, i32) = (60, 3600);
/// Longest a replaced file's previous copy is kept; 0 turns versioning off entirely.
pub const KEEP_VERSIONS_DAYS_MAX: i32 = 365;

/// Reads the settings; a missing or damaged file gives the defaults rather than an error,
/// since preferences must never be what stops the app from starting.
pub fn settings_load(path: String) -> FfiSettings {
    let mut settings = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<FfiSettings>(&bytes).ok())
        .unwrap_or_default();
    settings.sanitize();
    settings
}

/// Writes the settings back, sanitized. Returns the values as stored, so the screen can show
/// what was actually kept.
pub fn settings_save(path: String, settings: FfiSettings) -> Result<FfiSettings> {
    let mut settings = settings;
    settings.sanitize();
    ymemo_core::fsutil::write_atomic(std::path::Path::new(&path), &serde_json::to_vec_pretty(&settings)?)?;
    Ok(settings)
}

// ===========================================================================
// Staying unlocked
// ===========================================================================
//
// The key derived from the master password, handed out so the caller can keep it and reopen
// the vault without asking again. **While a copy of that key exists, the password buys
// nothing** — whoever can read it can read the memos. That is the inherent cost of "stay
// unlocked", the same one the desktop pays; on a phone the copy belongs in the platform's
// keystore, and `unlock_days = 0` (ask every time) stays a supported answer.

/// The open vault's key, for caching. Only meaningful right after an unlock.
pub fn vault_key() -> Result<Vec<u8>> {
    with_vault(|v| Ok(v.key_bytes().to_vec()))
}

/// Reopens the vault with a cached key instead of the password.
///
/// This **skips the divergent-key healing** that `vault_open` does, because healing needs the
/// password to re-derive old keys. A vault that has diverged therefore fails here; the caller
/// is expected to drop the cached key and ask for the password, which is exactly what the
/// desktop does.
pub fn vault_open_with_key(vault_dir: String, cache_db_path: String, key: Vec<u8>) -> Result<()> {
    let bytes: [u8; ymemo_core::crypto::KEY_LEN] = key
        .as_slice()
        .try_into()
        .map_err(|_| anyhow!(t!("core.session_key_bad")))?;
    let store = Store::open(&cache_db_path)?;
    let vault = Vault::open_with_key(&vault_dir, ymemo_core::crypto::MasterKey::from_bytes(&bytes)?, store)?;
    *vault_lock() = Some(vault);
    Ok(())
}

// ===========================================================================
// Update check
// ===========================================================================

/// A release newer than the running build.
pub struct FfiRelease {
    pub version: String,
    /// Where the update button goes: the apk built for this device's ABI when the release
    /// carries one, the release page otherwise. The app opens it and installs nothing itself.
    pub url: String,
    /// File name behind [`FfiRelease::url`], empty when it is the release page. Shown so the
    /// user can see it is the apk for their phone and not one of the other two.
    pub file: String,
}

/// The running build's version — the same number the release tag carries, since CI checks
/// the two against each other. Shown in settings, where it is what a bug report needs.
pub fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Asks GitHub whether there is a newer release. `None` means this build is current.
///
/// The **only** request the app makes to anyone's server, which is why it sits behind a
/// setting; see `ymemo_core::update` for what it does and does not send.
pub fn update_check() -> Result<Option<FfiRelease>> {
    Ok(
        ymemo_core::update::check(env!("CARGO_PKG_VERSION"))?.map(|r| {
            let url = r.download_url().to_string();
            FfiRelease { version: r.version, url, file: r.asset_name }
        }),
    )
}

/// Points the diagnostic log at the app's private directory and writes the opening line.
///
/// Android sends a process's stderr to `/dev/null`, so every `diag!` in the core — a log that
/// would not decrypt, a daemon that would not start — was invisible on the phone. Call this
/// once, before anything else, and the same messages land in `<dir>/ymemo.log`.
pub fn diag_init(dir: String) {
    ymemo_core::diag::init(Path::new(&dir));
    ymemo_core::diag!("--- ymemo {} starting on android ---", env!("CARGO_PKG_VERSION"));
}

/// One line into the log, for the Dart side to funnel its own errors through.
pub fn diag_log(message: String) {
    ymemo_core::diag::write(&message);
}

/// The tail of the log, for the settings screen to show and offer to copy. A phone has no
/// file manager worth sending someone to, so this is how a bug report gets one.
pub fn diag_tail(max_bytes: u32) -> String {
    ymemo_core::diag::tail(max_bytes as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The vault is process-global, so tests that open one would clobber each other in
    /// parallel; they take this lock instead. A poisoned lock is reused as-is, since it only
    /// isolates tests.
    static VAULT_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn lock_vault_for_test() -> std::sync::MutexGuard<'static, ()> {
        VAULT_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Round-trip over the FFI surface: open, upsert, list, update, delete, close. It is one
    /// test because the vault is global.
    #[test]
    fn ffi_surface_roundtrip() {
        let _guard = lock_vault_for_test();
        let base = std::env::temp_dir().join(format!("ymemo-ffi-{}", uuid_like()));
        std::fs::create_dir_all(&base).unwrap();
        let vault_dir = base.join("vault");
        let db = base.join("cache.db");

        vault_open(
            vault_dir.to_string_lossy().into(),
            db.to_string_lossy().into(),
            "pw".into(),
        )
        .unwrap();

        let id = memo_upsert(None, "mobile memo".into(), "body".into()).unwrap();
        assert_eq!(memo_list().unwrap().len(), 1);

        memo_upsert(Some(id.clone()), "edited".into(), "body".into()).unwrap();
        let all = memo_list().unwrap();
        assert_eq!(all[0].title, "edited");
        assert_eq!(all[0].id, id);

        sync_rebuild().unwrap();
        assert_eq!(memo_list().unwrap().len(), 1);

        assert!(!memo_discard_if_blank(id.clone()).unwrap());
        memo_delete(id).unwrap();
        assert!(memo_list().unwrap().is_empty());

        // A space or a line break is no writing: the row stayed in the list with no name.
        let blank = memo_upsert(None, " ".into(), "\n  ".into()).unwrap();
        assert!(memo_discard_if_blank(blank).unwrap());
        assert!(memo_list().unwrap().is_empty());

        vault_close().unwrap();
        // Once closed, calls must fail with the catalog's message — a hardcoded string would
        // be caught here.
        for code in ["en", "ko"] {
            set_language(code.into());
            let lang = ymemo_i18n::Lang::parse(code).unwrap();
            let Err(e) = memo_list() else {
                panic!("closed vault still listed memos");
            };
            assert_eq!(e.to_string(), ymemo_i18n::raw(lang, "core.vault_not_open").unwrap());
        }

        // Reopen: restored from the logs, empty because the delete is in there too.
        vault_open(
            vault_dir.to_string_lossy().into(),
            db.to_string_lossy().into(),
            "pw".into(),
        )
        .unwrap();
        assert!(memo_list().unwrap().is_empty());
        vault_close().unwrap();

        std::fs::remove_dir_all(&base).ok();
    }

    /// Deleting what another device already deleted offers nothing back and says so, and the
    /// undo of the delete before it stays.
    #[test]
    fn deleting_what_is_gone_keeps_the_last_undo() {
        let _guard = lock_vault_for_test();
        let base = std::env::temp_dir().join(format!("ymemo-ffi-gone-{}", uuid_like()));
        std::fs::create_dir_all(&base).unwrap();
        let path = |name: &str| base.join(name).to_string_lossy().into_owned();
        vault_open(path("vault"), path("cache.db"), "pw".into()).unwrap();

        let id = memo_upsert(None, "memo".into(), "".into()).unwrap();
        memo_delete(id.clone()).unwrap();
        assert!(memo_delete(id).is_err());
        assert!(group_delete("gone".into()).is_err());
        assert!(memo_undelete().unwrap());
        assert_eq!(memo_list().unwrap().len(), 1);

        vault_close().unwrap();
        std::fs::remove_dir_all(&base).ok();
    }

    /// Attachment surface: add, list, resize, read bytes, remove.
    #[cfg(unix)]
    #[test]
    fn a_file_goes_on_a_memo_and_out_again() {
        use std::os::fd::IntoRawFd;
        let _guard = lock_vault_for_test();
        let base = std::env::temp_dir().join(format!("ymemo-ffi-file-{}", uuid_like()));
        std::fs::create_dir_all(&base).unwrap();
        let at = |name: &str| base.join(name);
        vault_open(at("vault").to_string_lossy().into(), at("cache.db").to_string_lossy().into(), "pw".into())
            .unwrap();
        let memo_id = memo_upsert(None, "".into(), "".into()).unwrap();
        std::fs::write(at("in"), b"a document").unwrap();
        let read = || std::fs::File::open(at("in")).unwrap().into_raw_fd();
        let file = file_add(memo_id.clone(), "a/b.pdf".into(), read()).unwrap();
        assert!(!file.missing && file.size == 10 && !file.safe_name.contains('/'));
        assert!(!memo_discard_if_blank(memo_id.clone()).unwrap(), "a file makes it a memo");
        assert!(memo_list().unwrap()[0].has_file);

        file_save(file.id.clone(), std::fs::File::create(at("out")).unwrap().into_raw_fd()).unwrap();
        assert_eq!(std::fs::read(at("out")).unwrap(), b"a document");
        let copy = file_open_copy(file.id.clone(), at("opened").to_string_lossy().into()).unwrap();
        assert!(copy.ends_with(&file.safe_name) && std::fs::read(copy).unwrap() == b"a document");

        file_remove(file.id.clone()).unwrap();
        assert!(file_remove(file.id).is_err() && file_list(memo_id.clone()).unwrap().is_empty());
        assert!(file_restore().unwrap() && !file_restore().unwrap());
        assert_eq!(file_list(memo_id.clone()).unwrap().len(), 1);

        // Over the limit, and sparse: refused without writing 50 MB.
        let big = std::fs::File::create(at("big")).unwrap();
        big.set_len(ymemo_core::MAX_FILE_BYTES + 5).unwrap();
        let big = std::fs::File::open(at("big")).unwrap().into_raw_fd();
        assert!(file_add(memo_id.clone(), "big".into(), big).is_err());

        // A title taken from the writing is taken again; one somebody chose is not.
        let titled = |id: &str| memo_list().unwrap().into_iter().find(|m| m.id == id).unwrap().title;
        let own = memo_upsert(None, "# 회의".into(), "# 회의\n본문".into()).unwrap();
        memo_set_markdown(own.clone(), true).unwrap();
        assert_eq!(titled(&own), "회의");
        memo_set_markdown(own.clone(), false).unwrap();
        assert_eq!(titled(&own), "# 회의");
        vault_close().unwrap();
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn attachment_surface_roundtrip() {
        let _guard = lock_vault_for_test();
        let base = std::env::temp_dir().join(format!("ymemo-ffi-att-{}", uuid_like()));
        std::fs::create_dir_all(&base).unwrap();
        vault_open(
            base.join("vault").to_string_lossy().into(),
            base.join("cache.db").to_string_lossy().into(),
            "pw".into(),
        )
        .unwrap();

        let memo_id = memo_upsert(None, "photo memo".into(), "".into()).unwrap();
        let photo = b"fake jpeg bytes".repeat(20);
        let a = attachment_add(
            memo_id.clone(),
            photo.clone(),
            "p.jpg".into(),
            "image/jpeg".into(),
            1200,
            800,
        )
        .unwrap();
        assert!(attachment_has_blob(a.hash.clone()).unwrap());
        assert_eq!(attachment_bytes(a.hash.clone()).unwrap(), photo);

        let listed = attachment_list(memo_id.clone()).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].width_em_milli, ymemo_core::DEFAULT_WIDTH_EM_MILLI);

        // Moving and resizing at once is one call, and comes back on the next list.
        attachment_set_layout(a.id.clone(), 250, 750, 12_000).unwrap();
        let placed = &attachment_list(memo_id.clone()).unwrap()[0];
        assert_eq!((placed.x_permille, placed.y_permille), (250, 750));
        assert_eq!(placed.width_em_milli, 12_000);

        attachment_remove(a.id.clone()).unwrap();
        assert!(attachment_list(memo_id.clone()).unwrap().is_empty());
        // Twice, as a double tap does: no empty body to show, and the way back stays.
        assert!(attachment_remove(a.id).is_err());
        assert!(attachment_restore().unwrap().is_some());
        assert_eq!(attachment_list(memo_id).unwrap().len(), 1);

        vault_close().unwrap();
        std::fs::remove_dir_all(&base).ok();
    }

    /// The version picked on the screen is the one put back, whatever a merge brought since.
    #[test]
    fn a_restore_takes_the_version_that_was_on_the_screen() {
        let _guard = lock_vault_for_test();
        let base = std::env::temp_dir().join(format!("ymemo-ffi-hist-{}", uuid_like()));
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.join("vault");
        vault_open(
            dir.to_string_lossy().into(),
            base.join("cache.db").to_string_lossy().into(),
            "pw".into(),
        )
        .unwrap();
        let id = memo_upsert(None, "".into(), "first".into()).unwrap();
        let mut other = Vault::open(&dir, b"pw", Store::open_in_memory().unwrap()).unwrap();
        memo_upsert(Some(id.clone()), "".into(), "second".into()).unwrap();
        memo_upsert(Some(id.clone()), "".into(), "third".into()).unwrap();
        let shown = memo_history(id.clone()).unwrap();

        // Another device, which has not seen the last two, wrote as well.
        for color in ["blue", "pink", "green"] {
            let mut memo = other.store().get(&id).unwrap().unwrap();
            memo.color = color.into();
            other.upsert(&memo).unwrap();
        }
        sync_rebuild().unwrap();
        for picked in shown {
            memo_restore(id.clone(), picked.index).unwrap();
            let now = memo_list().unwrap().into_iter().find(|m| m.id == id).unwrap();
            assert_eq!((now.body, now.color), (picked.body, picked.color));
        }

        vault_close().unwrap();
        std::fs::remove_dir_all(&base).ok();
    }

    /// Rejecting is the local answer, so it must not depend on the daemon being up.
    ///
    /// It runs with no daemon here, which is exactly the case the "best effort" dismissal
    /// exists for: an app that was backgrounded between the prompt and the tap still has to
    /// record the refusal, or the request would come straight back.
    #[test]
    fn rejecting_works_without_a_running_daemon() {
        let id = format!("TESTDEV-{}", uuid_like());
        sync_reject_device(id.clone()).unwrap();
        assert!(rejected_lock().as_ref().is_some_and(|s| s.contains(&id)));

        // Approving the same device has to lift the refusal, or a change of mind would leave
        // it filtered out of the list forever.
        let _ = sync_approve_device(id.clone());
        assert!(!rejected_lock().as_ref().is_some_and(|s| s.contains(&id)));
    }

    /// Removed or let in again on the lock screen, the vault is told once it opens.
    #[test]
    fn a_device_decided_on_while_locked_is_written_down_later() {
        let _guard = lock_vault_for_test();
        let base = std::env::temp_dir().join(format!("ymemo-ffi-dev-{}", uuid_like()));
        std::fs::create_dir_all(&base).unwrap();
        let open = || {
            vault_open(
                base.join("vault").to_string_lossy().into(),
                base.join("cache.db").to_string_lossy().into(),
                "pw".into(),
            )
            .unwrap();
            sync_rebuild().unwrap();
        };
        let removed = || with_vault(|v| v.revoked_devices()).unwrap().len();

        open();
        vault_close().unwrap();
        // No daemon here to drop the peer from, but the decision stands.
        assert!(sync_unpair("PEER".into()).is_err());
        open();
        assert_eq!(removed(), 1);
        vault_close().unwrap();
        decide_device("PEER", true).unwrap();
        open();
        assert_eq!(removed(), 0);

        vault_close().unwrap();
        std::fs::remove_dir_all(&base).ok();
    }

    /// Written to the descriptor the phone's file picker gave, which is closed after.
    #[cfg(unix)]
    #[test]
    fn an_export_goes_to_the_picked_file() {
        use std::os::fd::IntoRawFd;
        let _guard = lock_vault_for_test();
        let base = std::env::temp_dir().join(format!("ymemo-ffi-zip-{}", uuid_like()));
        std::fs::create_dir_all(&base).unwrap();
        vault_open(
            base.join("vault").to_string_lossy().into(),
            base.join("cache.db").to_string_lossy().into(),
            "pw".into(),
        )
        .unwrap();
        let zip = base.join("out.zip");
        export_markdown_zip(std::fs::File::create(&zip).unwrap().into_raw_fd()).unwrap();
        assert_eq!(std::fs::read(&zip).unwrap()[..4], *b"PK\x05\x06", "an empty vault's zip");

        vault_close().unwrap();
        let fd = std::fs::File::create(&zip).unwrap().into_raw_fd();
        assert!(export_markdown_zip(fd).is_err());
        std::fs::remove_dir_all(&base).ok();
    }

    fn uuid_like() -> String {
        format!("{}-{}", std::process::id(), now_millis())
    }
}
