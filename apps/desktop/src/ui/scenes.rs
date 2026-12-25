//! Named states for headless previews: `teamspeak-native --snap out.png --scene connected`.
//! They change only what the view shows; no session, device or file is touched.

pub mod lyl;

use std::sync::{LazyLock, OnceLock};
use std::time::{Duration, Instant};

use crate::permissions::{Kind, Status};
use crate::{
    App, ServerSession, SettingsPage, Tab,
    alerts::Source,
    audio_processing, chat, client, hub, onboarding, settings, transmission,
    updater::{self, Build, Phase, Progress, Retry},
    usage,
    whisper::Key as WhisperKey,
};

type Scene = (&'static str, fn(&mut App));

pub const SCENES: &[Scene] = &[
    ("setup", setup),
    ("devices", devices),
    ("servers", servers_rail),
    ("server-switch", server_switch),
    ("server-switch-two", server_switch_two),
    ("server-switch-light", server_switch_light),
    ("servers-poked", servers_poked),
    ("servers-switched", servers_switched),
    ("servers-blocked", servers_blocked),
    ("servers-connecting", servers_connecting),
    ("servers-connecting-waiting", servers_connecting_waiting),
    ("server-reconnecting", server_reconnecting),
    ("server-reconnecting-waiting", server_reconnecting_waiting),
    (
        "server-reconnecting-requested",
        server_reconnecting_requested,
    ),
    (
        "server-reconnecting-waiting-light",
        server_reconnecting_waiting_light,
    ),
    ("server-unstable", server_unstable),
    ("server-unstable-severe", server_unstable_severe),
    ("servers-add", servers_add),
    ("servers-eight", servers_eight),
    ("servers-eight-light", servers_eight_light),
    ("servers-heard", servers_heard),
    ("servers-heard-light", servers_heard_light),
    ("servers-nobody-hears", servers_nobody_hears),
    ("servers-live-elsewhere", servers_live_elsewhere),
    ("servers-reconnecting", servers_reconnecting),
    ("servers-rail-menu", servers_rail_menu),
    ("servers-found-me", servers_found_me),
    ("setup-ts6-offer", setup_ts6_offer),
    ("setup-ts6-server", setup_ts6_server),
    ("setup-ts6-devices", setup_ts6_devices),
    ("permissions-not-asked", permissions_not_asked),
    ("permissions-allowed", permissions_allowed),
    ("permissions-denied", permissions_denied),
    ("permissions-mixed", permissions_mixed),
    ("permissions-windows", permissions_windows),
    ("home", home),
    ("connected", connected),
    ("connected-quiet", connected_quiet),
    ("connected-system-clients", connected_system_clients),
    ("connected-deafened", connected_deafened),
    ("member-states", member_states),
    ("streaming-elsewhere", streaming_elsewhere),
    ("live-elsewhere", live_elsewhere),
    ("own-channel-only", own_channel_only),
    ("limited", limited),
    ("connection-card", connection_card),
    ("statistics", statistics),
    ("settings", settings_page),
    ("settings-nickname-empty", settings_nickname_empty),
    ("settings-appearance", settings_appearance),
    ("settings-general", settings_general),
    ("settings-omarchy", settings_omarchy),
    ("account-sync-syncing", settings_sync_syncing),
    ("account-sync-up-to-date", settings_sync_up_to_date),
    ("account-sync-choose", settings_sync_choose),
    ("account-sync-offline", settings_sync_offline),
    ("monster-empty", monster_empty),
    ("monster-board", monster_board),
    ("monster-add-confirm", monster_add_confirm),
    ("monster-add-confirm-caffeine", monster_add_confirm_caffeine),
    (
        "monster-add-confirm-caffeine-light",
        monster_add_confirm_caffeine_light,
    ),
    ("monster-usual", monster_usual),
    ("monster-usual-light", monster_usual_light),
    ("monster-add-line", monster_add_line),
    ("monster-caffeine-plan", monster_caffeine_plan),
    ("monster-caffeine-offered", monster_caffeine_offered),
    ("monster-year-flavours", monster_year_flavours),
    ("monster-year-cards", monster_year_cards),
    ("monster-year-lit", monster_year_lit),
    ("monster-collection-every", monster_collection_every),
    ("monster-collection-rarity", monster_collection_rarity),
    ("monster-viewer", monster_viewer),
    ("monster-viewer-light", monster_viewer_light),
    ("monster-album", monster_album),
    ("monster-album-light", monster_album_light),
    ("monster-album-missing", monster_album_missing),
    ("monster-album-search", monster_album_search),
    ("monster-flavour-usual", monster_flavour_usual),
    ("monster-flavour-usual-light", monster_flavour_usual_light),
    ("monster-caffeine", monster_caffeine),
    ("monster-caffeine-light", monster_caffeine_light),
    ("monster-caffeine-reading", monster_caffeine_reading),
    (
        "monster-caffeine-reading-light",
        monster_caffeine_reading_light,
    ),
    ("monster-caffeine-options", monster_caffeine_options),
    ("monster-caffeine-quiet", monster_caffeine_quiet),
    ("monster-caffeine-sleep", monster_caffeine_sleep),
    ("monster-caffeine-sleep-light", monster_caffeine_sleep_light),
    ("monster-caffeine-sleep-now", monster_caffeine_sleep_now),
    ("monster-caffeine-weight", monster_caffeine_weight),
    (
        "monster-caffeine-weight-light",
        monster_caffeine_weight_light,
    ),
    ("caffeine-names", caffeine_names),
    ("caffeine-names-light", caffeine_names_light),
    ("caffeine-names-long", caffeine_names_long),
    ("caffeine-low", caffeine_low),
    ("microphone-on", microphone_on),
    ("microphone-on-light", microphone_on_light),
    ("talking-while-muted", talking_while_muted),
    ("caffeine-low-light", caffeine_low_light),
    ("monster-connected", monster_connected),
    ("monster-unboxed", monster_unboxed),
    ("monster-unboxed-rare", monster_unboxed_rare),
    ("monster-unboxed-own", monster_unboxed_own),
    ("monster-search", monster_search),
    ("monster-search-none", monster_search_none),
    ("monster-search-alias", monster_search_alias),
    ("monster-rarities", monster_rarities),
    ("monster-common", monster_common),
    ("monster-uncommon", monster_uncommon),
    ("monster-rare", monster_rare),
    ("monster-mythic", monster_mythic),
    ("monster-legendary", monster_legendary),
    ("monster-leaderboard", monster_leaderboard),
    ("monster-leaderboard-light", monster_leaderboard_light),
    (
        "monster-leaderboard-legendary",
        monster_leaderboard_legendary,
    ),
    ("monster-leaderboard-hidden", monster_leaderboard_hidden),
    ("monster-leaderboard-local", monster_leaderboard_local),
    ("monster-person-loading", monster_person_loading),
    ("monster-person", monster_person),
    ("monster-signed-in", monster_signed_in),
    ("monster-signed-out", monster_signed_out),
    ("account-signed-in", account_signed_in),
    ("account-erasing", account_erasing),
    ("account-delete", account_delete),
    ("account-delete-failed", account_delete_failed),
    ("account-deleting", account_deleting),
    ("account-delete-usage-data", recap_delete),
    ("data-notice", data_notice),
    ("data-notice-usage", data_notice_usage),
    ("data-notice-reports", data_notice_reports),
    ("monster-loading", monster_loading),
    ("monster-unreachable", monster_unreachable),
    ("monster-adding", monster_adding),
    ("account-sign-in-email", account_sign_in_email),
    ("account-sign-in-code", account_sign_in_code),
    ("account-sign-in-code-wrong", account_sign_in_code_wrong),
    ("account-sign-in-code-expired", account_sign_in_code_expired),
    ("account-sign-in-passkey", account_sign_in_passkey),
    (
        "account-sign-in-passkey-confirm",
        account_sign_in_passkey_confirm,
    ),
    (
        "account-sign-in-passkey-waiting",
        account_sign_in_passkey_waiting,
    ),
    (
        "account-sign-in-passkey-existing",
        account_sign_in_passkey_existing,
    ),
    ("account-sign-in-username", account_sign_in_username),
    (
        "account-sign-in-username-taken",
        account_sign_in_username_taken,
    ),
    ("account-username", account_username),
    ("account-unnamed", account_unnamed),
    ("monster-leaderboard-unnamed", monster_leaderboard_unnamed),
    ("account-sign-in-identity", account_sign_in_identity),
    (
        "account-sign-in-identity-linked",
        account_sign_in_identity_linked,
    ),
    ("monster-opening-common", monster_opening_common),
    ("monster-opening-uncommon", monster_opening_uncommon),
    ("monster-opening-rare", monster_opening_rare),
    ("monster-opening-mythic", monster_opening_mythic),
    ("monster-opening-legendary", monster_opening_legendary),
    ("monster-opening-java", monster_opening_java),
    ("monster-opening-rehab", monster_opening_rehab),
    ("monster-opening-reserve", monster_opening_reserve),
    ("monster-opening-espresso", monster_opening_espresso),
    ("monster-opening-other", monster_opening_other),
    ("monster-opening-dark", monster_opening_dark),
    ("monster-opening-pale", monster_opening_pale),
    ("monster-opening-again", monster_opening_again),
    ("monster-opening-light-theme", monster_opening_light_theme),
    ("monster-opening-opened", monster_opening_opened),
    ("monster-opening-live-common", monster_opening_live_common),
    ("monster-opening-live-rare", monster_opening_live_rare),
    (
        "monster-opening-live-legendary",
        monster_opening_live_legendary,
    ),
    ("monster-opening-card", monster_opening_card),
    ("monster-can-hover", monster_can_hover),
    ("monster-can-lid", monster_can_lid),
    ("monster-can-base", monster_can_base),
    ("monster-flavours", monster_flavours),
    ("monster-flavours-empty", monster_flavours_empty),
    ("monster-flavour", monster_flavour),
    ("monster-flavour-aka", monster_flavour_aka),
    ("monster-flavour-new", monster_flavour_new),
    ("settings-sounds", settings_sounds),
    ("settings-sounds-pack", settings_sounds_pack),
    ("server-log", server_log),
    ("server-log-tall", server_log_tall),
    ("server-log-folded", server_log_folded),
    ("server-log-search", server_log_search),
    ("server-log-people", server_log_people),
    ("server-log-person", server_log_person),
    ("server-log-none", server_log_none),
    ("settings-sounds-no-teamspeak", settings_sounds_no_teamspeak),
    ("settings-sounds-open", settings_sounds_open),
    ("settings-sounds-search", settings_sounds_search),
    ("settings-more-themes", settings_more_themes),
    ("settings-audio", settings_audio),
    ("settings-audio-ptt", settings_audio_ptt),
    ("settings-audio-ptt-recording", settings_audio_ptt_recording),
    ("settings-audio-as-left", settings_audio_as_left),
    ("settings-audio-even-out", settings_audio_even_out),
    ("settings-audio-unplugged", settings_audio_unplugged),
    ("member-volume-even-out", member_volume_even_out),
    ("member-volume-left-out", member_volume_left_out),
    ("settings-streaming", settings_streaming),
    ("settings-streaming-even-out", settings_streaming_even_out),
    (
        "settings-streaming-even-out-light",
        settings_streaming_even_out_light,
    ),
    ("settings-picker", settings_picker),
    ("settings-auto-connect", settings_auto_connect),
    ("settings-default-channel", settings_default_channel),
    ("server-add", server_add),
    ("server-add-connect", server_add_connect),
    ("server-edit", server_edit),
    ("server-edit-connected", server_edit_connected),
    ("server-edit-remove", server_edit_remove),
    ("server-edit-identity", server_edit_identity),
    ("server-edit-identities", server_edit_identities),
    ("server-edit-nickname", server_edit_nickname),
    ("settings-server-nickname", settings_server_nickname),
    ("home-server-nickname", home_server_nickname),
    ("server-add-import", server_add_import),
    ("settings-identities", settings_identities),
    ("settings-identities-light", settings_identities_light),
    ("settings-identities-none", settings_identities_none),
    ("setup-identity", setup_identity),
    ("setup-identity-import", setup_identity_import),
    ("account-identities", account_identities),
    ("home-connecting", home_connecting),
    ("home-connecting-waiting", home_connecting_waiting),
    ("settings-shortcuts", settings_shortcuts),
    ("settings-shortcuts-recording", settings_shortcuts_recording),
    ("settings-shortcuts-layout", settings_shortcuts_layout),
    ("settings-shortcuts-taken", settings_shortcuts_taken),
    ("settings-shortcuts-extra", settings_shortcuts_extra),
    ("settings-shortcuts-extra-pad", settings_shortcuts_extra_pad),
    ("settings-permissions", settings_permissions),
    ("settings-file", settings_file),
    ("settings-search", settings_search),
    ("settings-tray", settings_tray),
    ("settings-empty-search", settings_empty_search),
    ("settings-search-opened", settings_search_opened),
    ("settings-search-picked", settings_search_picked),
    ("settings-connected", settings_connected),
    ("settings-light", settings_light),
    ("themes", themes),
    ("connected-light", connected_light),
    ("interface-size-large", interface_size_large),
    ("settings-interface-size", settings_interface_size),
    ("audio-processing", audio_processing_page),
    ("audio-processing-standard", audio_processing_standard),
    ("push-to-talk", push_to_talk_page),
    ("push-to-talk-connected", push_to_talk_connected),
    ("settings-whisper-empty", settings_whisper_empty),
    ("settings-whisper", settings_whisper),
    ("settings-whisper-edit", settings_whisper_edit),
    ("settings-whisper-new", settings_whisper_new),
    ("settings-whisper-group", settings_whisper_group),
    ("settings-whisper-import", settings_whisper_import),
    (
        "settings-whisper-import-empty",
        settings_whisper_import_empty,
    ),
    ("connected-whispering", connected_whispering),
    ("connected-whisper-toggled", connected_whisper_toggled),
    ("connected-whisper-nobody", connected_whisper_nobody),
    ("connected-whisper-muted", connected_whisper_muted),
    ("connected-whisper-elsewhere", connected_whisper_elsewhere),
    ("whispered", whispered),
    ("member-menu-whisper", member_menu_whisper),
    ("member-menu", member_menu),
    ("member-menu-auto-join", member_menu_auto_join),
    ("member-menu-restricted", member_menu_restricted),
    ("member-menu-friend", member_menu_friend),
    ("member-menu-blocked", member_menu_blocked),
    ("contacts-tree", contacts_tree),
    ("contacts-tree-light", contacts_tree_light),
    ("contacts-tree-hackerman", contacts_tree_hackerman),
    ("contacts-chat", contacts_chat),
    ("settings-contacts", settings_contacts),
    ("settings-contacts-off", settings_contacts_off),
    ("settings-contacts-hackerman", settings_contacts_hackerman),
    ("settings-contacts-many", settings_contacts_many),
    ("settings-contacts-import", settings_contacts_import),
    (
        "settings-contacts-import-light",
        settings_contacts_import_light,
    ),
    ("settings-contacts-sounds", settings_contacts_sounds),
    ("setup-ts3-offer", setup_ts3_offer),
    ("setup-ts3-done", setup_ts3_done),
    ("member-menu-manage", member_menu_manage),
    ("member-menu-light", member_menu_light),
    ("member-menu-changed", member_menu_changed),
    ("member-menu-self", member_menu_self),
    ("member-stats", member_stats),
    ("member-stats-loading", member_stats_loading),
    ("member-stats-flexspeak", member_stats_flexspeak),
    ("member-stats-refused", member_stats_refused),
    ("member-groups", member_groups),
    ("member-groups-selection", member_groups_selection),
    ("member-channel-group", member_channel_group),
    ("member-groups-guest", member_groups_guest),
    ("member-kick", member_kick),
    ("member-kick-several", member_kick_several),
    ("member-ban", member_ban),
    ("servers-menu", servers_menu),
    ("member-volume", member_volume),
    ("member-muted", member_muted),
    ("member-selection", member_selection),
    ("member-drag", member_drag),
    ("poke", poke),
    ("poked", poked),
    ("poked-bbcode", poked_bbcode),
    ("share", share),
    ("share-opened", share_opened),
    ("share-windows", share_windows),
    ("share-camera", share_camera),
    ("share-mac", share_mac),
    ("share-advanced", share_advanced),
    ("share-custom", share_custom),
    ("share-quick", share_quick),
    ("share-quick-no-game", share_quick_no_game),
    ("share-quick-streams", share_quick_streams),
    ("channel-tree", channel_tree),
    ("channel-tree-spacers", channel_tree_spacers),
    ("channel-tree-spacer-lobby", channel_tree_spacer_lobby),
    ("channel-tree-large", channel_tree_large),
    ("channel-tree-large-open", channel_tree_large_open),
    ("channel-tree-large-light", channel_tree_large_light),
    ("channel-tree-large-narrowed", channel_tree_large_narrowed),
    ("channel-tree-large-menu", channel_tree_large_menu),
    ("lyl", lyl::lyl),
    ("lyl-empty", lyl::lyl_empty),
    ("lyl-police", lyl::lyl_police),
    ("lyl-clans", lyl::lyl_clans),
    ("lyl-light", lyl::lyl_light),
    ("channel-tree-mic-deactivated", channel_tree_mic_deactivated),
    (
        "channel-tree-mic-deactivated-light",
        channel_tree_mic_deactivated_light,
    ),
    ("channel-menu", channel_menu),
    ("channel-menu-default", channel_menu_default),
    ("sharing", sharing),
    ("sharing-stream-options", sharing_stream_options),
    (
        "sharing-stream-options-unavailable",
        sharing_stream_options_unavailable,
    ),
    (
        "sharing-fast-capture-fallback",
        sharing_fast_capture_fallback,
    ),
    ("sharing-alone", sharing_alone),
    ("sharing-sound", sharing_sound),
    ("sharing-audio-off", sharing_audio_off),
    ("sharing-audio-no-device", sharing_audio_no_device),
    (
        "sharing-audio-no-device-light",
        sharing_audio_no_device_light,
    ),
    (
        "sharing-dialog-audio-no-device",
        sharing_dialog_audio_no_device,
    ),
    ("sharing-sound-lost", sharing_sound_lost),
    ("sharing-dialog-sound-lost", sharing_dialog_sound_lost),
    ("not-shared-again", not_shared_again),
    ("sharing-preview", sharing_preview),
    ("sharing-preview-hover", sharing_preview_hover),
    ("sharing-screen-hover", sharing_screen_hover),
    ("sharing-starting", sharing_starting),
    ("sharing-two", sharing_two),
    ("sharing-two-request", sharing_two_request),
    ("sharing-three", sharing_three),
    ("sharing-two-watching", sharing_two_watching),
    ("sharing-two-watching-hover", sharing_two_watching_hover),
    ("share-another", share_another),
    ("watching", watching),
    ("watching-light", watching_light),
    ("watching-second", watching_second),
    ("watching-second-light", watching_second_light),
    ("watching-solo", watching_solo),
    ("watching-solo-hover", watching_solo_hover),
    ("watching-solo-wide", watching_solo_wide),
    ("watching-solo-wide-light", watching_solo_wide_light),
    ("evening", evening),
    ("evening-light", evening_light),
    ("evening-watching", evening_watching),
    ("evening-watching-light", evening_watching_light),
    ("evening-talking", evening_talking),
    ("evening-four", evening_four),
    ("evening-game", evening_game),
    ("evening-share-open", evening_share_open),
    ("evening-share-open-light", evening_share_open_light),
    ("evening-share-another", evening_share_another),
    ("sharing-open", sharing_open),
    ("sharing-two-open", sharing_two_open),
    ("evening-log", evening_log),
    ("evening-no-log", evening_no_log),
    ("evening-servers", evening_servers),
    ("channel-tree-folded", channel_tree_folded),
    ("watching-fullscreen", watching_fullscreen),
    ("watching-others-hidden", watching_others_hidden),
    ("watching-others-hidden-hover", watching_others_hidden_hover),
    ("watching-toolbar", watching_toolbar),
    ("watching-1440p", watching_1440p),
    ("streams-live", streams_live),
    ("streams-live-hidden", streams_live_hidden),
    ("streams-live-one", streams_live_one),
    ("stream-playing", stream_playing),
    ("watching-hide-unjoined", watching_hide_unjoined),
    ("watching-hide-unjoined-hover", watching_hide_unjoined_hover),
    ("watching-two-hide-unjoined", watching_two_hide_unjoined),
    ("sharing-watching", sharing_watching),
    ("watching-crowded", watching_crowded),
    ("watching-five", watching_five),
    ("watching-five-below", watching_five_below),
    ("watching-five-beside", watching_five_beside),
    ("watching-five-drag", watching_five_drag),
    ("watching-five-beside-drag", watching_five_beside_drag),
    ("watching-grid", watching_grid),
    ("watching-focus", watching_focus),
    ("watching-grid-live", watching_grid_live),
    ("watching-grid-hover", watching_grid_hover),
    ("multiview-three", multiview_three),
    ("multiview-four", multiview_four),
    ("multiview-three-below", multiview_three_below),
    ("multiview-three-beside", multiview_three_beside),
    ("watching-reconnecting", watching_reconnecting),
    ("multiview-reconnecting", multiview_reconnecting),
    ("multiview-fullscreen", multiview_fullscreen),
    ("multiview-fullscreen-hover", multiview_fullscreen_hover),
    ("multiview-fullscreen-light", multiview_fullscreen_light),
    ("multiview-strip-hover", multiview_strip_hover),
    ("multiview-fold-beside", multiview_fold_beside),
    ("multiview-fold-below", multiview_fold_below),
    ("multiview-fold-chat", multiview_fold_chat),
    ("multiview-folded-beside", multiview_folded_beside),
    ("multiview-folded-below", multiview_folded_below),
    ("multiview-folded-chat", multiview_folded_chat),
    ("multiview-folded-fullscreen", multiview_folded_fullscreen),
    ("multiview-folded-light", multiview_folded_light),
    ("multiview-hidden-one", multiview_hidden_one),
    ("multiview-hidden-menu", multiview_hidden_menu),
    ("multiview-hidden-grid", multiview_hidden_grid),
    ("multiview-hidden-fullscreen", multiview_hidden_fullscreen),
    ("multiview-offer-hover", multiview_offer_hover),
    ("multiview-strip-turned", multiview_strip_turned),
    ("multiview-strip-menu", multiview_strip_menu),
    ("watching-offer-menu", watching_offer_menu),
    ("multiview-strip-hover-light", multiview_strip_hover_light),
    ("streams-crowded", streams_crowded),
    ("watching-grid-hover-light", watching_grid_hover_light),
    ("watching-focus-hover", watching_focus_hover),
    ("watching-stats", watching_stats),
    ("watching-trouble-yours", watching_trouble_yours),
    ("watching-trouble-streamer", watching_trouble_streamer),
    ("watching-trouble-between", watching_trouble_between),
    ("watching-trouble-paused", watching_trouble_paused),
    ("watching-trouble-computer", watching_trouble_computer),
    ("watching-trouble-fewer", watching_trouble_fewer),
    (
        "watching-trouble-reconnecting",
        watching_trouble_reconnecting,
    ),
    (
        "watching-trouble-streamer-reconnecting",
        watching_trouble_streamer_reconnecting,
    ),
    ("watching-trouble-thumbnail", watching_trouble_thumbnail),
    ("watching-trouble-hover", watching_trouble_hover),
    ("watching-loud", watching_loud),
    ("watching-same-streamer", watching_same_streamer),
    ("watching-same-streamer-light", watching_same_streamer_light),
    ("sharing-live-audio", sharing_live_audio),
    ("install", install),
    ("close-prompt", close_prompt),
    ("close-prompt-no-tray", close_prompt_no_tray),
    ("disconnect-sharing", disconnect_sharing),
    ("password", password),
    ("server-password", server_password),
    ("server-password-wrong", server_password_wrong),
    ("alert", alert),
    ("alert-dropped", alert_dropped),
    ("alert-kicked", alert_kicked),
    ("alert-audio-fallback", alert_audio_fallback),
    ("alert-no-audio", alert_no_audio),
    ("alert-shortcut-taken", alert_shortcut_taken),
    ("alert-several", alert_several),
    ("alert-details", alert_details),
    ("alert-settings", alert_settings),
    ("settings-error-log", settings_error_log),
    ("settings-error-log-empty", settings_error_log_empty),
    ("settings-diagnostics-debug", settings_diagnostics_debug),
    ("update-available", update_available),
    ("update-whats-new", update_whats_new),
    ("update-downloading", update_downloading),
    ("update-ready", update_ready),
    ("update-installing", update_installing),
    ("update-download-failed", update_download_failed),
    ("update-install-failed", update_install_failed),
    ("update-settings", update_settings),
    ("update-settings-first-check", update_settings_first_check),
    ("update-settings-changelog", update_settings_changelog),
    ("update-settings-downloading", update_settings_downloading),
    ("update-check-failed", update_check_failed),
    ("chat-tabs", chat_tabs),
    ("chat-tabs-private", chat_tabs_private),
    ("chat-tabs-light", chat_tabs_light),
    ("chat-new-messages", chat_new_messages),
    ("chat-search", chat_search),
    ("chat-search-light", chat_search_light),
    ("chat-search-empty", chat_search_empty),
    ("chat-search-none", chat_search_none),
    ("chat-earlier", chat_earlier),
    ("chat-line-menu", chat_line_menu),
    ("chat-composer-lines", chat_composer_lines),
    ("chat-composer-limit", chat_composer_limit),
    ("chat-composer-cut", chat_composer_cut),
    ("chat-feed", chat_feed),
    ("chat-feed-private", chat_feed_private),
    ("chat-feed-target", chat_feed_target),
    ("chat-empty", chat_empty),
    ("chat-offline", chat_offline),
    ("chat-tabs-stream", chat_tabs_stream),
    ("chat-feed-stream", chat_feed_stream),
    ("chat-hidden", chat_hidden),
    ("chat-hidden-message", chat_hidden_message),
    ("chat-hidden-private", chat_hidden_private),
    ("chat-hidden-settings", chat_hidden_settings),
    ("chat-hidden-fullscreen", chat_hidden_fullscreen),
    ("chat-hidden-collection", chat_hidden_collection),
    ("chat-fullscreen", chat_fullscreen),
    ("chat-fullscreen-light", chat_fullscreen_light),
    ("chat-fullscreen-files", chat_fullscreen_files),
    ("chat-streams", chat_streams),
    ("chat-fullscreen-streams", chat_fullscreen_streams),
    ("chat-stage-empty", chat_stage_empty),
    ("chat-collection", chat_collection),
    ("chat-collection-waiting", chat_collection_waiting),
    ("evening-chat-hidden", evening_chat_hidden),
    ("evening-chat-private", evening_chat_private),
    ("evening-chat-waiting", evening_chat_waiting),
    ("evening-chat-open", evening_chat_open),
    ("evening-chat-open-light", evening_chat_open_light),
    ("evening-chat-log", evening_chat_log),
    ("evening-fullscreen", evening_fullscreen),
    (
        "evening-fullscreen-heard-elsewhere",
        evening_fullscreen_heard_elsewhere,
    ),
    ("evening-more", evening_more),
    ("evening-live", evening_live),
    ("evening-quiet", evening_quiet),
    ("evening-quiet-sound", evening_quiet_sound),
    ("evening-server-switch", evening_server_switch),
    ("chat-pokes-tabs", chat_pokes_tabs),
    ("chat-pokes-feed", chat_pokes_feed),
    ("chat-servers", chat_servers),
    ("chat-history-tabs", chat_history_tabs),
    ("chat-history-open", chat_history_open),
    ("chat-grouped", chat_grouped),
    ("chat-grouped-channels", chat_grouped_channels),
    ("chat-grouped-people", chat_grouped_people),
    ("chat-grouped-private", chat_grouped_private),
    ("chat-grouped-history", chat_grouped_history),
    ("chat-tabs-all", chat_tabs_all),
    ("chat-grouped-all", chat_grouped_all),
    ("chat-feed-grouped", chat_feed_grouped),
    ("chat-feed-grouped-channels", chat_feed_grouped_channels),
    ("chat-feed-grouped-people", chat_feed_grouped_people),
    ("chat-feed-grouped-channel", chat_feed_grouped_channel),
    ("chat-feed-grouped-person", chat_feed_grouped_person),
    ("chat-mention", chat_mention),
    ("chat-files", chat_files),
    ("chat-files-light", chat_files_light),
    ("chat-files-many", chat_files_many),
    ("chat-files-drop", chat_files_drop),
    ("chat-files-drop-light", chat_files_drop_light),
    ("chat-attached", chat_attached),
    ("chat-attached-light", chat_attached_light),
    ("chat-attached-one", chat_attached_one),
    ("chat-attached-busy", chat_attached_busy),
    ("chat-folder", chat_folder),
    ("chat-folder-light", chat_folder_light),
    ("chat-folder-one", chat_folder_one),
    ("chat-folder-zipping", chat_folder_zipping),
    ("chat-folder-zipping-light", chat_folder_zipping_light),
    ("chat-file-cards", chat_file_cards),
    ("chat-file-cards-light", chat_file_cards_light),
    ("chat-file-code-open", chat_file_code_open),
    ("chat-file-text", chat_file_text),
    ("chat-file-text-light", chat_file_text_light),
    ("chat-file-states", chat_file_states),
    ("chat-file-viewer", chat_file_viewer),
    ("chat-mention-light", chat_mention_light),
    ("chat-mention-feed", chat_mention_feed),
    ("chat-drafts", chat_drafts),
    ("chat-grouped-drafts", chat_grouped_drafts),
    ("chat-history-unread", chat_history_unread),
    ("chat-grouped-history-unread", chat_grouped_history_unread),
    ("chat-restored", chat_restored),
    ("chat-restored-feed", chat_restored_feed),
    ("chat-restored-tabs", chat_restored_tabs),
    ("chat-welcome", chat_welcome),
    ("chat-welcome-light", chat_welcome_light),
    ("chat-welcome-feed", chat_welcome_feed),
    ("chat-teamspeak-links", chat_teamspeak_links),
    ("chat-pokes-bbcode", chat_pokes_bbcode),
    ("chat-private-hidden", chat_private_hidden),
    ("chat-line-menu-left", chat_line_menu_left),
    ("chat-shared-history", chat_shared_history),
    ("settings-chat-history", settings_chat_history),
    ("settings-chat", settings_chat),
    ("settings-chat-light", settings_chat_light),
    ("setup-chat", setup_chat),
    ("setup-shortcuts", setup_shortcuts),
    ("setup-account", setup_account),
    ("setup-account-code", setup_account_code),
    ("setup-account-passkey", setup_account_passkey),
    ("setup-account-signed-in", setup_account_signed_in),
    ("setup-chat-feed", setup_chat_feed),
];

/// Scenes keep a fixed scheme, so previews don't depend on the machine's appearance.
/// `FLEXSPEAK_DEMO_APPEARANCE` gives them another for one run, written as `appearance` is in
/// settings.json: `{"scheme":"dark","dark_theme":"ember"}`.
fn dark(s: &mut App) {
    s.appearance = match std::env::var("FLEXSPEAK_DEMO_APPEARANCE") {
        Ok(chosen) => serde_json::from_str(&chosen).expect("the demo appearance reads"),
        Err(_) => settings::Appearance {
            scheme: settings::ColorScheme::Dark,
            ..Default::default()
        },
    };
}

fn saved(s: &mut App) {
    dark(s);
    s.onboarding = None;
    // Previews start from the default log, whatever this machine last left it at.
    s.log_pane = Default::default();
    s.chat_options = Default::default();
    // And without the collection server built in: the online scenes set their own.
    s.monster.server = None;
    s.monster.session = None;
    // Asked about once; its own scenes ask.
    s.problem_reports = Some(false);
    let servers = vec![
        settings::Server {
            name: "Zirkumflex".into(),
            address: "ts.zirkumflex.io".into(),
            ..Default::default()
        },
        settings::Server {
            name: "Friday Squad".into(),
            address: "voice.friday.gg:9988".into(),
            ..Default::default()
        },
        settings::Server::new("ts3.example.org"),
    ];
    s.saved = Some(settings::Settings {
        servers: servers.clone(),
        nickname: "Jan".into(),
        ..settings::Settings::default()
    });
    s.servers = servers;
    s.address = "ts.zirkumflex.io".into();
    s.nickname = "Jan".into();
    s.alerts = Default::default();
    s.sync_fields();
}

fn setup(s: &mut App) {
    dark(s);
    s.begin_setup();
    s.nickname = "Jan".into();
    s.onboarding = Some(onboarding::Step::Server);
    s.address = "ts.zirkumflex.io".into();
    s.alerts = Default::default();
    s.sync_fields();
}

fn setup_ts6_offer(s: &mut App) {
    setup(s);
    s.onboarding = Some(onboarding::Step::Username);
    s.ts6_path = Some("settings.db".into());
    s.ts6 = None;
}

fn setup_ts6_server(s: &mut App) {
    setup_ts6_offer(s);
    let input = s.devices.inputs.first().map(|device| device.name.clone());
    let output = s.devices.outputs.first().map(|device| device.name.clone());
    s.ts6 = Some(crate::ts6_import::Imported {
        nickname: Some("Jan".into()),
        servers: vec![
            "ts.zirkumflex.io".into(),
            "games.example.org:1234".into(),
            "friends.example.net".into(),
        ],
        names: [("ts.zirkumflex.io".to_owned(), "Zirkumflex".to_owned())].into(),
        input,
        output,
        push_to_talk: true,
        ptt_release_ms: 200,
    });
    s.onboarding = Some(onboarding::Step::Server);
}

fn setup_ts6_devices(s: &mut App) {
    setup_ts6_server(s);
    s.onboarding = Some(onboarding::Step::Devices);
}

/// One more server, connected, with nothing on screen for it yet.
fn another_server(s: &mut App, name: &str, address: &str) -> hub::SessionId {
    let id = add_session(s, name, address);
    let session = s.session_mut(id).expect("just added");
    session.connected = true;
    session.state.server = name.into();
    session.state.server_version = "6.0.0".into();
    id
}

/// Four servers at once, showing each kind of state the rail draws.
fn servers(s: &mut App) -> [hub::SessionId; 3] {
    connected(s);
    let mine = s.server_mut();
    mine.muted = false;
    mine.talking = [2].into();
    let raid = another_server(s, "Raid Night", "raid.example");
    if let Some(session) = s.session_mut(raid) {
        session.muted = true;
    }
    let work = another_server(s, "Work", "work.example");
    if let Some(session) = s.session_mut(work) {
        session.muted = true;
        session.deafened = true;
    }
    let friends = add_session(s, "Friends", "friends.example");
    if let Some(session) = s.session_mut(friends) {
        session.status = "Resolving server and connecting…".into();
    }
    [raid, work, friends]
}

/// One server has no rail: its name in the sidebar opens the servers, the saved ones to
/// connect to and the way to add one.
fn server_switch(s: &mut App) {
    connected_quiet(s);
    s.server_mut().talking.clear();
    s.ui.servers_menu = Some(super::ServersMenu::Name);
}

/// On two servers the rail stands, and the name lists both above the saved ones.
fn server_switch_two(s: &mut App) {
    server_switch(s);
    let friday = another_server(s, "Friday Squad", "voice.friday.gg:9988");
    if let Some(session) = s.session_mut(friday) {
        session.muted = true;
    }
}

fn server_switch_light(s: &mut App) {
    server_switch(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

fn servers_rail(s: &mut App) {
    servers(s);
}

/// Someone poked you twice on a server you aren't looking at.
fn servers_poked(s: &mut App) {
    let [_, work, _] = servers(s);
    if let Some(session) = s.session_mut(work) {
        session.unseen_pokes = 2;
    }
}

/// Eight servers, each in a colour of its own, with every kind of thing that can wait there.
fn servers_eight(s: &mut App) {
    let [raid, work, _] = servers(s);
    let names = [
        ("Friday Squad", "friday.example"),
        ("Minecraft", "craft.example"),
        ("Uni", "uni.example"),
        ("Beta", "beta.example"),
    ];
    let more = names.map(|(name, address)| another_server(s, name, address));
    s.session_mut(raid).expect("raid").unseen_mentions = 3;
    s.session_mut(work).expect("work").unseen_pokes = 1;
    let friday = s.session_mut(more[0]).expect("friday");
    friday.muted = false;
    friday.unseen_mentions = 12;
    let craft = s.session_mut(more[1]).expect("craft");
    craft.connected = false;
    craft.reconnecting = true;
    craft.muted = false;
    craft.outage = Some(crate::Outage {
        cause: client::Cause::ServerStopped,
        next_try: Instant::now() + Duration::from_millis(11_500),
    });
}

fn servers_eight_light(s: &mut App) {
    servers_eight(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// You speak and two servers hear you; on one of them, off screen, somebody answers.
fn servers_heard(s: &mut App) {
    let [raid, ..] = servers(s);
    let me = s.server().own_id().expect("you are in the channel");
    s.server_mut().talking = [me].into();
    let session = s.session_mut(raid).expect("raid");
    session.muted = false;
    let lobby = client::Channel {
        id: 1,
        name: "Raid night".into(),
        members: vec![
            member(1, "Jan", true, false),
            member(2, "Theo", false, false),
        ],
        members_visible: true,
        ..client::Channel::default()
    };
    session.state.channels = vec![lobby.clone()];
    session.state.current = Some(lobby);
    session.talking = [1, 2].into();
}

fn servers_heard_light(s: &mut App) {
    servers_heard(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Muted on each of them: every mark on the rail is struck, and the button with them.
fn servers_nobody_hears(s: &mut App) {
    servers_heard(s);
    for session in &mut s.sessions {
        session.muted = true;
        session.talking.clear();
    }
}

/// Your screen goes out on a server that isn't on screen, and two watch it.
fn servers_live_elsewhere(s: &mut App) {
    let [raid, ..] = servers(s);
    let session = s.session_mut(raid).expect("raid");
    session.muted = false;
    let sharing = &mut session.streaming.sharing;
    sharing.update(crate::streaming::publishing::Status {
        key: 1,
        active: true,
        live: true,
        viewers: vec![(2, "Theo".into(), true), (3, "Ines".into(), true)],
        ..Default::default()
    });
}

/// The server on screen dropped out: its page is dimmed, the rail beside it isn't.
fn servers_reconnecting(s: &mut App) {
    servers(s);
    let session = s.server_mut();
    session.connected = false;
    session.reconnecting = true;
    session.talking.clear();
    session.outage = Some(crate::Outage {
        cause: client::Cause::Restarting,
        next_try: Instant::now() + Duration::from_millis(11_500),
    });
}

/// A right-click on a server in the rail, while you share there.
fn servers_rail_menu(s: &mut App) {
    servers_live_elsewhere(s);
    let raid = s.rail_sessions().nth(1).expect("raid").id;
    many_channels(s, raid);
    s.ui.rail_menu = Some((raid, rune::PointerPress { x: 40.0, y: 150.0 }));
}

/// Find Me was just picked: your own row is marked for a moment.
fn servers_found_me(s: &mut App) {
    let [raid, ..] = servers(s);
    many_channels(s, raid);
    s.activate(Some(raid));
    let session = s.server_mut();
    session.collapsed_channels.clear();
    // From a little above it on, as it is scrolled to.
    session.state.channels.drain(..90);
    s.ui.finds = 1;
    s.ui.found_me = true;
}

/// A server with 120 channels in groups of ten, every group folded. You are in the 95th.
fn many_channels(s: &mut App, id: hub::SessionId) {
    let session = s.session_mut(id).expect("the server");
    let channels = (1..=120).map(|id| {
        let group = id % 10 == 1;
        client::Channel {
            id,
            name: if group {
                format!("Squadron {}", id / 10 + 1)
            } else {
                format!("Flight {id}")
            },
            depth: usize::from(!group),
            members: match id {
                95 => vec![
                    member(1, "Jan", true, false),
                    member(2, "Theo", false, false),
                ],
                97 => vec![member(3, "Ines", false, true)],
                _ => Vec::new(),
            },
            members_visible: true,
            join_access: client::JoinAccess::Allowed,
            ..client::Channel::default()
        }
    });
    session.state.channels = channels.collect();
    session.state.current = session.state.channels.get(94).cloned();
    session.collapsed_channels = (0..12).map(|group| group * 10 + 1).collect();
}

/// Switched to a server where the mic is off, and the button with it: the marks on the rail say
/// who still hears you.
fn servers_switched(s: &mut App) {
    let [raid, ..] = servers(s);
    s.activate(Some(raid));
    if let Some(session) = s.session_mut(raid) {
        let lobby = client::Channel {
            id: 1,
            name: "Raid night".into(),
            members: vec![
                member(1, "Jan", true, true),
                member(2, "Theo", false, false),
            ],
            members_visible: true,
            join_access: client::JoinAccess::Allowed,
            ..client::Channel::default()
        };
        session.state.channels = vec![lobby.clone()];
        session.state.current = Some(lobby);
        session.server_controls = Some(crate::command_flow::AudioState {
            muted: true,
            deafened: false,
        });
    }
}

/// Unmuted there, but the channel doesn't let you talk: a lock, not the strike of a muted one.
fn servers_blocked(s: &mut App) {
    servers_switched(s);
    let session = s.server_mut();
    session.muted = false;
    session.state.silenced = true;
    session.server_controls = Some(crate::command_flow::AudioState {
        muted: false,
        deafened: false,
    });
}

/// A second server still connecting, chosen from the rail.
fn servers_connecting(s: &mut App) {
    let [.., friends] = servers(s);
    s.activate(Some(friends));
}

/// A server that connects at sign-in, beside one that is there already: it says why it isn't
/// yet and when it is tried next.
fn servers_connecting_waiting(s: &mut App) {
    servers_connecting(s);
    s.server_mut().outage = Some(crate::Outage {
        cause: client::Cause::NoAnswer,
        next_try: Instant::now() + Duration::from_millis(8_500),
    });
}

/// The server shut down: the last known channels and chat stay, dimmed, under one line, while
/// an attempt to reconnect is under way.
fn server_reconnecting(s: &mut App) {
    connected(s);
    let session = s.server_mut();
    session.connected = false;
    session.reconnecting = true;
    session.status = crate::client::CONNECTION_LOST.into();
    session.outage = Some(crate::Outage {
        cause: client::Cause::ServerStopped,
        next_try: Instant::now(),
    });
}

/// Between two attempts: the line says why the server isn't back and when it is tried next,
/// and Try Now doesn't wait.
fn server_reconnecting_waiting(s: &mut App) {
    server_reconnecting(s);
    s.server_mut().outage = Some(crate::Outage {
        cause: client::Cause::Restarting,
        next_try: Instant::now() + Duration::from_millis(11_500),
    });
}

/// Reconnect Now, from the Connection unstable band: a new connection is on its way, and there
/// is nothing to explain.
fn server_reconnecting_requested(s: &mut App) {
    server_reconnecting(s);
    s.server_mut().outage = Some(crate::Outage {
        cause: client::Cause::Requested,
        next_try: Instant::now(),
    });
}

fn server_reconnecting_waiting_light(s: &mut App) {
    server_reconnecting_waiting(s);
    s.appearance.scheme = settings::ColorScheme::Light;
    s.appearance.light_theme = settings::ThemeName::Ocean;
}

/// Still connected, but the server has answered nothing for a while: an amber band over the
/// window, which stays usable, and the ping says so.
fn server_unstable(s: &mut App) {
    connected(s);
    s.server_mut().connection_usage.server_silent_seconds = Some(8);
}

/// The server has been quiet for over half the time before the connection gives up: the band
/// turns red.
fn server_unstable_severe(s: &mut App) {
    connected(s);
    s.server_mut().connection_usage.server_silent_seconds = Some(18);
}

/// The rail's +: the saved servers you aren't on, beside it.
fn servers_add(s: &mut App) {
    servers(s);
    s.ui.servers_menu = Some(super::ServersMenu::Rail);
}

/// A line of chat at a fixed time, so previews don't change with the clock. Someone the tree
/// shows keeps their line, as a received one does.
fn say(
    s: &mut App,
    scope: chat::Scope,
    own: bool,
    from: &str,
    place: &str,
    text: &str,
    time: &str,
) -> chat::Entry {
    let who = s
        .server()
        .state
        .channels
        .iter()
        .flat_map(|channel| &channel.members)
        .find(|member| !own && member.name == from)
        .map_or_else(String::new, |member| {
            client::chat_key(&member.uid, member.id)
        });
    let line = s.server_mut().chat.add(
        scope,
        chat::Kind::Message,
        own,
        from.into(),
        place.into(),
        text,
        time.into(),
    );
    line.who = who;
    line.clone()
}

fn poke_line(s: &mut App, own: bool, peer: (&str, &str), text: &str, time: &str) {
    s.server_mut().chat.add(
        chat::Scope::Private(peer.0.into()),
        chat::Kind::Poke,
        own,
        if own { "You" } else { peer.1 }.into(),
        peer.1.into(),
        text,
        time.into(),
    );
}

const MARA: (&str, &str) = ("uid-2", "Mara");
const THEO: (&str, &str) = ("uid-3", "Theo");
const INES: (&str, &str) = ("uid-4", "Ines");

fn mara() -> chat::Scope {
    chat::Scope::Private(MARA.0.into())
}

/// An evening in the Lobby: channel talk, a server note, and Mara writing privately, unread.
fn chat_talk(s: &mut App) {
    s.chat_options.hidden = false;
    use chat::Scope;
    say(
        s,
        Scope::Server,
        false,
        "Lukas",
        "",
        "Server restarts at 4 for the update",
        "20:58",
    );
    say(
        s,
        Scope::Channel,
        false,
        "Theo",
        "Lobby",
        "back, had to restart my router",
        "21:04",
    );
    say(
        s,
        Scope::Channel,
        false,
        "Mara",
        "Lobby",
        "we start the raid at half past, Ines is setting up",
        "21:05",
    );
    say(
        s,
        mara(),
        false,
        "Mara",
        "Mara",
        "psst, can you bring the spare key for the vault run?",
        "21:06",
    );
    say(
        s,
        mara(),
        false,
        "Mara",
        "Mara",
        "and don't tell Theo yet",
        "21:06",
    );
    say(
        s,
        Scope::Channel,
        true,
        "Jan",
        "Lobby",
        "I'll join after this match",
        "21:06",
    );
    say(
        s,
        Scope::Channel,
        false,
        "Theo",
        "Lobby",
        "can someone share the boss notes again? https://notes.zirkumflex.io/vault",
        "21:07",
    );
    let chat = &mut s.server_mut().chat;
    chat.open(Scope::Private(INES.0.into()), INES.1, true);
    chat.open(Scope::Channel, "", true);
    chat.mark_unread(&mara());
    chat.mark_unread(&mara());
}

fn chat_tabs(s: &mut App) {
    connected(s);
    chat_talk(s);
}

/// The private tab open: its underline, audience line and close button are violet's.
fn chat_tabs_private(s: &mut App) {
    chat_tabs(s);
    say(
        s,
        mara(),
        true,
        "Jan",
        "Mara",
        "haha ok, I'll grab it before we start",
        "21:08",
    );
    s.server_mut().chat.open(mara(), MARA.1, true);
    s.server_mut().chat.mark_seen(chat::Layout::Tabs);
    s.server_mut().chat.draft = "on my way".into();
    s.sync_fields();
}

fn chat_tabs_light(s: &mut App) {
    chat_tabs(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The search just opened: its field stands in for the tabs, over the conversation.
fn chat_search_empty(s: &mut App) {
    chat_tabs(s);
    s.server_mut().chat.searching = true;
    s.ui.chat_search.focused = true;
}

/// What a search found, from every conversation, each tagged with where it was said.
fn chat_search(s: &mut App) {
    chat_search_empty(s);
    s.server_mut().chat.query = "raid".into();
    for (scope, own, from, text) in [
        (mara(), true, "Jan", "is the raid still on for Friday?"),
        (mara(), false, "Mara", "yes, same raid group as last week"),
        (chat::Scope::Server, false, "Lukas", "Raid night moves up"),
    ] {
        say(s, scope, own, from, "Mara", text, "21:09");
    }
    s.sync_fields();
}

fn chat_search_light(s: &mut App) {
    chat_search(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

fn chat_search_none(s: &mut App) {
    chat_search_empty(s);
    s.server_mut().chat.query = "dentist".into();
    s.sync_fields();
}

/// A conversation longer than the column draws at once, read back to the oldest line it shows,
/// where the ones before that can be asked for.
fn chat_earlier(s: &mut App) {
    chat_tabs(s);
    for n in 1..=700 {
        say(
            s,
            chat::Scope::Channel,
            n % 5 == 0,
            if n % 5 == 0 { "Jan" } else { "Theo" },
            "Lobby",
            &format!("pull {n}"),
            "21:10",
        );
    }
    let shown = s.server().chat.shown(chat::Layout::Tabs);
    s.ui.chat_reveal = Some(shown[shown.len() - super::CHAT_LINES + 1].id);
}

/// Read back while three lines came in: they wait under a control that jumps to them.
fn chat_new_messages(s: &mut App) {
    chat_tabs(s);
    s.ui.chat_back = true;
    for _ in 0..3 {
        s.server_mut().chat.mark_unread(&chat::Scope::Channel);
    }
}

/// Right-clicking someone's line that holds a link.
fn chat_line_menu(s: &mut App) {
    chat_tabs(s);
    let entry = say(
        s,
        chat::Scope::Channel,
        false,
        MARA.1,
        "Lobby",
        "route is on www.example.org/raid",
        "21:10",
    );
    s.ui.chat_line_menu = Some((entry.id, rune::PointerPress { x: 900.0, y: 420.0 }));
}

/// A draft of three lines: the box grows with it.
fn chat_composer_lines(s: &mut App) {
    chat_tabs(s);
    s.server_mut().chat.draft = "pull order:\n1. tank pulls left\n2. we burn the adds".into();
    s.ui.chat_input.focused = true;
    s.sync_fields();
}

/// Near the limit, the box counts the bytes left.
fn chat_composer_limit(s: &mut App) {
    chat_tabs(s);
    s.server_mut().chat.draft = "notes ".repeat(160);
    s.sync_fields();
}

/// A paste that didn't fit was cut, and the box says so.
fn chat_composer_cut(s: &mut App) {
    chat_tabs(s);
    let chat = &mut s.server_mut().chat;
    chat.draft = "log ".repeat(256);
    chat.draft_cut = true;
    s.sync_fields();
}

fn chat_feed(s: &mut App) {
    chat_tabs(s);
    s.chat_options.layout = chat::Layout::Feed;
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
}

/// A line that names you: an accent wash behind it, and your name in the accent.
fn chat_mention(s: &mut App) {
    connected(s);
    s.server_mut().chat.set_me("Jan");
    chat_talk(s);
    say(
        s,
        chat::Scope::Channel,
        false,
        "Ines",
        "Lobby",
        "jan, can you take the left side tonight?",
        "21:08",
    );
}

fn chat_mention_light(s: &mut App) {
    chat_mention(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

fn chat_mention_feed(s: &mut App) {
    chat_mention(s);
    s.chat_options.layout = chat::Layout::Feed;
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
}

/// Text written to the server and left there waits on its tab, which shows a pencil.
fn chat_drafts(s: &mut App) {
    chat_tabs(s);
    leave_draft(s, chat::Scope::Server, "", "can we do 5 instead?");
}

/// Grouped, the pencil is on the server's tab and on the person's row in the list of people.
fn chat_grouped_drafts(s: &mut App) {
    chat_grouped(s);
    leave_draft(s, chat::Scope::Server, "", "can we do 5 instead?");
    let ines = chat::Scope::Private(INES.0.into());
    leave_draft(s, ines, INES.1, "sure, after this round");
    s.ui.chat_lists[1].pinned = true;
}

/// Writes `text` to a conversation and goes back to the channel without sending it.
fn leave_draft(s: &mut App, scope: chat::Scope, name: &str, text: &str) {
    let chat = &mut s.server_mut().chat;
    chat.open(scope, name, true);
    chat.draft = text.into();
    chat.open(chat::Scope::Channel, "", true);
    s.sync_fields();
}

/// The feed narrowed to private messages.
fn chat_feed_private(s: &mut App) {
    chat_feed(s);
    s.server_mut().chat.filter = chat::Filter::Private;
}

/// The feed's message box pointed at Mara, with the list of places open.
fn chat_feed_target(s: &mut App) {
    chat_feed(s);
    s.server_mut().chat.open(mara(), MARA.1, true);
    s.ui.chat_lists[2].pinned = true;
}

fn chat_empty(s: &mut App) {
    connected(s);
    s.chat_options.hidden = false;
}

/// A private conversation with someone who has left: the message box says so and is locked.
fn chat_offline(s: &mut App) {
    connected(s);
    s.chat_options.hidden = false;
    let nora = chat::Scope::Private("uid-9".into());
    say(
        s,
        nora.clone(),
        false,
        "Nora",
        "Nora",
        "gotta go, see you tomorrow",
        "20:31",
    );
    s.server_mut().chat.open(nora, "Nora", true);
}

fn chat_tabs_stream(s: &mut App) {
    watching_solo(s);
    chat_talk(s);
}

fn chat_feed_stream(s: &mut App) {
    chat_tabs_stream(s);
    s.chat_options.layout = chat::Layout::Feed;
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
}

/// The chat folded away, nothing waiting.
fn chat_hidden(s: &mut App) {
    chat_tabs_stream(s);
    s.chat_options.hidden = true;
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
}

fn chat_toast(s: &mut App, entry: chat::Entry) {
    s.server_mut().chat.mark_unread(&entry.scope);
    s.ui.chat_toast = Some(super::ChatToast {
        entry,
        until: Instant::now() + Duration::from_secs(3600),
    });
}

/// A channel message while folded: it shows on the stage's corner, where the chat opens.
fn chat_hidden_message(s: &mut App) {
    chat_hidden(s);
    let entry = say(
        s,
        chat::Scope::Channel,
        false,
        "Theo",
        "Lobby",
        "anyone up for one more round after the raid?",
        "21:12",
    );
    chat_toast(s, entry);
}

/// A private one, in its violet edge, with Mara marked in the tree.
fn chat_hidden_private(s: &mut App) {
    chat_hidden(s);
    let entry = say(
        s,
        mara(),
        false,
        "Mara",
        "Mara",
        "you coming? we're about to pull",
        "21:12",
    );
    chat_toast(s, entry);
}

/// Settings covers the stage, so a message that arrives then is a notice card.
fn chat_hidden_settings(s: &mut App) {
    chat_hidden_private(s);
    s.settings_page = Some(SettingsPage::Sounds);
}

/// The same over a full-screen picture.
fn chat_hidden_fullscreen(s: &mut App) {
    chat_hidden_private(s);
    s.ui.fullscreen = Some(s.server().streaming.arrangement());
    s.ui.window_fullscreen = true;
}

/// The collection takes the stream's place, and a message shows over its corner.
fn chat_hidden_collection(s: &mut App) {
    chat_hidden_private(s);
    stocked(s);
    // Stocking starts from the saved defaults.
    s.chat_options.hidden = true;
}

/// Full screen with the chat open over the picture's corner.
fn chat_fullscreen(s: &mut App) {
    chat_tabs_stream(s);
    s.ui.fullscreen = Some(s.server().streaming.arrangement());
    s.ui.window_fullscreen = true;
    s.ui.chat_input.focused = true;
}

fn chat_fullscreen_light(s: &mut App) {
    chat_fullscreen(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// A file, an opened card and the server's own words in the talk, and a file waiting in the
/// message box.
fn chat_fullscreen_files(s: &mut App) {
    chat_fullscreen(s);
    s.chat_options.layout = chat::Layout::Feed;
    s.server_mut().chat.add(
        chat::Scope::Server,
        chat::Kind::Notice,
        false,
        "Zirkumflex".into(),
        String::new(),
        "Maintenance on Sunday from 03:00 to 05:00.",
        "21:10".into(),
    );
    file_line(s, "Mara", "raid-notes-week-49.pdf", 2_400_000, "21:12", 1);
    let card = crate::monster::Unboxed {
        rarity: crate::monster::Rarity::Legendary,
        flavour: "Ultra Gold".into(),
        number: 487,
    };
    say(
        s,
        chat::Scope::Channel,
        false,
        "Theo",
        "Lobby",
        &card.announcement(),
        "21:13",
    );
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
    s.server_mut().files_ready = true;
    attach(s, "boss-timers.zip", 18_200_000);
}

/// Several streams, which keep the chat's button among the stage's tools.
fn chat_streams(s: &mut App) {
    multiview_four(s);
    chat_talk(s);
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
}

fn chat_fullscreen_streams(s: &mut App) {
    chat_streams(s);
    s.ui.fullscreen = Some(s.server().streaming.arrangement());
    s.ui.window_fullscreen = true;
    s.ui.chat_input.focused = true;
}

/// The chat open with nobody streaming: the words stay clear of it.
fn chat_stage_empty(s: &mut App) {
    evening_quiet(s);
    s.chat_options.hidden = false;
}

/// The chat open over the collection.
fn chat_collection(s: &mut App) {
    chat_tabs_stream(s);
    stocked(s);
    s.chat_options.hidden = false;
}

/// Folded there, its button shows once something waits.
fn chat_collection_waiting(s: &mut App) {
    chat_hidden_collection(s);
    s.ui.chat_toast = None;
}

fn chat_pokes(s: &mut App) {
    connected(s);
    s.chat_options.hidden = false;
    poke_line(s, false, MARA, "you there? raid soon", "20:41");
    say(
        s,
        mara(),
        true,
        "Jan",
        "Mara",
        "sorry, was making food, joining in 5",
        "20:43",
    );
    poke_line(s, true, MARA, "", "20:58");
    say(
        s,
        chat::Scope::Channel,
        false,
        "Theo",
        "Lobby",
        "back, had to restart my router",
        "21:04",
    );
    say(
        s,
        mara(),
        false,
        "Mara",
        "Mara",
        "psst, can you bring the spare key for the vault run?",
        "21:06",
    );
    poke_line(s, true, THEO, "", "21:07");
    say(
        s,
        chat::Scope::Channel,
        false,
        "Theo",
        "Lobby",
        "what",
        "21:07",
    );
    poke_line(s, false, MARA, "come to Raid night pls", "21:09");
}

/// Pokes sit in the private tab with that person, both ways, faded.
fn chat_pokes_tabs(s: &mut App) {
    chat_pokes(s);
    s.server_mut().chat.open(mara(), MARA.1, true);
}

/// In the feed they sit where they happened.
fn chat_pokes_feed(s: &mut App) {
    chat_pokes(s);
    s.chat_options.layout = chat::Layout::Feed;
}

/// Private messages waiting on a server that isn't on screen mark its tile on the rail.
fn chat_servers(s: &mut App) {
    s.chat_options.hidden = false;
    servers(s);
    if let Some(other) = s
        .sessions
        .iter_mut()
        .find(|session| Some(session.id) != s.active)
    {
        let scope = chat::Scope::Private("uid-7".into());
        other.chat.mark_unread(&scope);
        other.chat.mark_unread(&scope);
        other.chat.mark_unread(&scope);
    }
}

/// Earlier in the evening you were in Raid night and AFK; what was said there stays to read.
fn chat_past(s: &mut App) {
    s.chat_options.hidden = false;
    let chat = &mut s.server_mut().chat;
    chat.enter(2, "Raid night");
    let said = |chat: &mut chat::Chat, from: &str, place: &str, text: &str, time: &str| {
        chat.add(
            chat::Scope::Channel,
            chat::Kind::Message,
            false,
            from.into(),
            place.into(),
            text,
            time.into(),
        );
    };
    said(
        chat,
        "Ines",
        "Raid night",
        "tank goes left, everyone else stacks",
        "20:12",
    );
    said(
        chat,
        "Ines",
        "Raid night",
        "wipe at 2%, again in five",
        "20:31",
    );
    chat.enter(4, "AFK");
    said(chat, "Lukas", "AFK", "brb, dinner", "20:40");
    chat.enter(1, "Lobby");
}

/// Side by side: the channels you left keep a tab after the others, fainter.
fn chat_history_tabs(s: &mut App) {
    connected(s);
    chat_past(s);
    say(
        s,
        chat::Scope::Channel,
        false,
        "Theo",
        "Lobby",
        "back, had to restart my router",
        "21:04",
    );
    say(
        s,
        chat::Scope::Channel,
        false,
        "Mara",
        "Lobby",
        "we start the raid at half past, Ines is setting up",
        "21:05",
    );
}

/// A line said in AFK before you left it, and not yet read, waits on its tab.
fn chat_history_unread(s: &mut App) {
    chat_history_tabs(s);
    let chat = &mut s.server_mut().chat;
    chat.close_past(2);
    chat.mark_unread(&chat::Scope::Past(4));
}

/// Grouped, the channel group counts what waits in the channels you left, and their rows in
/// its list say where.
fn chat_grouped_history_unread(s: &mut App) {
    chat_grouped(s);
    let chat = &mut s.server_mut().chat;
    chat.mark_unread(&chat::Scope::Past(2));
    chat.mark_unread(&chat::Scope::Past(2));
    s.ui.chat_lists[0].pinned = true;
}

/// A left channel's tab open: fainter, closable, and the message box offers to join again.
fn chat_history_open(s: &mut App) {
    chat_history_tabs(s);
    s.server_mut().chat.open(chat::Scope::Past(2), "", true);
}

/// Tabs grouped by kind: channels, the server, people.
fn chat_grouped(s: &mut App) {
    connected(s);
    chat_past(s);
    chat_talk(s);
    s.chat_options.tab_bar = chat::TabBar::Grouped;
}

/// Pointing at the channel group lists the channel you're in and the ones you left.
fn chat_grouped_channels(s: &mut App) {
    chat_grouped(s);
    s.ui.chat_lists[0].pinned = true;
}

fn chat_grouped_people(s: &mut App) {
    chat_grouped(s);
    s.ui.chat_lists[1].pinned = true;
}

/// A private conversation open in the grouped bar: the people group carries its name.
fn chat_grouped_private(s: &mut App) {
    chat_grouped(s);
    s.server_mut().chat.open(mara(), MARA.1, true);
    s.server_mut().chat.mark_seen(chat::Layout::Tabs);
}

fn chat_grouped_history(s: &mut App) {
    chat_grouped(s);
    s.server_mut().chat.open(chat::Scope::Past(2), "", true);
}

/// Tabs on its All tab: every conversation together, tagged, and the message box chooses
/// where it sends.
fn chat_tabs_all(s: &mut App) {
    connected(s);
    chat_past(s);
    chat_talk(s);
    s.server_mut().chat.everything = true;
    s.server_mut().chat.mark_seen(chat::Layout::Tabs);
}

fn chat_grouped_all(s: &mut App) {
    chat_tabs_all(s);
    s.chat_options.tab_bar = chat::TabBar::Grouped;
}

/// One Feed with its chips grouped: Channels and People list what they hold.
fn chat_feed_grouped(s: &mut App) {
    chat_grouped(s);
    s.chat_options.layout = chat::Layout::Feed;
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
}

fn chat_feed_grouped_channels(s: &mut App) {
    chat_feed_grouped(s);
    s.ui.chat_lists[0].pinned = true;
}

fn chat_feed_grouped_people(s: &mut App) {
    chat_feed_grouped(s);
    s.ui.chat_lists[1].pinned = true;
}

/// The feed narrowed to a channel you left: its chip carries the name.
fn chat_feed_grouped_channel(s: &mut App) {
    chat_feed_grouped(s);
    s.server_mut().chat.narrow(chat::Scope::Past(2));
}

/// Narrowed to one person: the message box follows.
fn chat_feed_grouped_person(s: &mut App) {
    chat_feed_grouped(s);
    s.server_mut().chat.narrow(mara());
}

/// After a restart: yesterday's conversations are back from the history, a line between the
/// days, and today's follow.
fn chat_restored(s: &mut App) {
    use crate::chat_store::{Loaded, Stored};
    connected(s);
    s.chat_options.hidden = false;
    // Yesterday evening by this computer's clock, whatever today is.
    let midnight = chrono::Local::now()
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|time| time.and_local_timezone(chrono::Local).single())
        .map_or(0, |time| time.timestamp());
    let line = |scope: chat::Scope, from: &str, place: &str, text: &str, before: i64| Stored {
        room: if scope == chat::Scope::Channel { 1 } else { 0 },
        scope,
        kind: chat::Kind::Message,
        own: from == "Jan",
        from: from.into(),
        who: writer(from),
        place: place.into(),
        text: text.into(),
        at: midnight - before * 60,
    };
    s.server_mut().chat.restore(Loaded {
        lines: vec![
            line(
                chat::Scope::Channel,
                "Theo",
                "Lobby",
                "same time tomorrow?",
                228,
            ),
            line(
                chat::Scope::Channel,
                "Mara",
                "Lobby",
                "yes, eight sharp",
                226,
            ),
            line(mara(), "Mara", "Mara", "bring the spare key tomorrow", 220),
            line(chat::Scope::Channel, "Jan", "Lobby", "see you then", 219),
        ],
        closed: Vec::new(),
        tabs: vec![1],
    });
    s.server_mut().chat.enter(1, "Lobby");
    say(
        s,
        chat::Scope::Channel,
        false,
        "Theo",
        "Lobby",
        "back, had to restart my router",
        "21:04",
    );
    say(
        s,
        chat::Scope::Channel,
        false,
        "Mara",
        "Lobby",
        "we start the raid at half past",
        "21:05",
    );
}

fn chat_restored_feed(s: &mut App) {
    chat_restored(s);
    s.chat_options.layout = chat::Layout::Feed;
}

/// The key someone in the scenes' tree writes under, as their lines keep it.
fn writer(name: &str) -> String {
    [MARA, THEO, INES]
        .iter()
        .find(|(_, person)| *person == name)
        .map_or_else(String::new, |(key, _)| (*key).to_owned())
}

/// Midnight today by this computer's clock, in Unix seconds, for history from last night.
fn last_midnight() -> i64 {
    chrono::Local::now()
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|time| time.and_local_timezone(chrono::Local).single())
        .map_or(0, |time| time.timestamp())
}

/// After a restart, back in the Lobby: Raid night's tab was open when Flexspeak closed, so it
/// comes back; AFK's had been closed long before, so its lines wait in the history without one.
fn chat_restored_tabs(s: &mut App) {
    use crate::chat_store::{Loaded, Stored};
    connected(s);
    s.chat_options.hidden = false;
    let midnight = last_midnight();
    let line = |room: u64, place: &str, from: &str, text: &str, before: i64| Stored {
        scope: chat::Scope::Channel,
        kind: chat::Kind::Message,
        own: false,
        from: from.into(),
        who: writer(from),
        place: place.into(),
        room,
        text: text.into(),
        at: midnight - before * 60,
    };
    let chat = &mut s.server_mut().chat;
    chat.enter(1, "Lobby");
    chat.restore(Loaded {
        lines: vec![
            line(4, "AFK", "Lukas", "brb, dinner", 300),
            line(2, "Raid night", "Ines", "wipe at 2%, again tomorrow", 240),
            line(1, "Lobby", "Theo", "same time tomorrow?", 228),
            line(1, "Lobby", "Mara", "yes, eight sharp", 226),
        ],
        closed: Vec::new(),
        tabs: vec![1, 2],
    });
}

/// What the server says to everyone who connects, at the top of its tab: a globe for its face,
/// its name, then its welcome message and its host message, each with its link.
fn chat_welcome(s: &mut App) {
    connected(s);
    // As the connection hands them over and `Chat::welcome` adds them, at a fixed time.
    for text in [
        "Welcome to [b]Zirkumflex[/b]! House rules and the raid calendar: [URL]https://zirkumflex.io/rules[/URL]",
        "Maintenance on Sunday from 03:00 to 05:00.",
    ] {
        s.server_mut().chat.add(
            chat::Scope::Server,
            chat::Kind::Notice,
            false,
            "Zirkumflex".into(),
            String::new(),
            text,
            "20:57".into(),
        );
    }
    chat_talk(s);
    s.server_mut().chat.open(chat::Scope::Server, "", true);
}

fn chat_welcome_light(s: &mut App) {
    chat_welcome(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// In the feed it is the first line, tagged Server.
fn chat_welcome_feed(s: &mut App) {
    chat_welcome(s);
    s.chat_options.layout = chat::Layout::Feed;
    s.server_mut().chat.open(chat::Scope::Channel, "", false);
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
}

/// TeamSpeak's own links to a person and to a channel read as their names; a web address next
/// to them is still a link.
fn chat_teamspeak_links(s: &mut App) {
    chat_tabs(s);
    say(
        s,
        chat::Scope::Channel,
        false,
        "Theo",
        "Lobby",
        "[URL=client://2/bWFyYQ==~Mara]Mara[/URL] is in [URL=channelid://2]Raid night[/URL] already",
        "21:08",
    );
    say(
        s,
        chat::Scope::Channel,
        false,
        "Mara",
        "Lobby",
        "ask [URL]client://4/aW5lcw==~Ines%20B[/URL] for the notes: [URL]https://notes.zirkumflex.io/vault[/URL]",
        "21:09",
    );
}

/// A poke whose note has BBCode in it: its words, in italics, with the address a link.
fn chat_pokes_bbcode(s: &mut App) {
    chat_pokes(s);
    poke_line(
        s,
        false,
        MARA,
        "[b]raid[/b] starts now: [URL]https://raid.zirkumflex.io/tonight[/URL]",
        "21:11",
    );
    s.server_mut().chat.open(mara(), MARA.1, true);
}

/// A server query bot the tree doesn't show wrote to you: its tab can be written back to.
fn chat_private_hidden(s: &mut App) {
    connected(s);
    s.chat_options.hidden = false;
    let bot = chat::Scope::Private("uid-41".into());
    say(
        s,
        bot.clone(),
        false,
        "Rank Bot",
        "Rank Bot",
        "You reached [b]Veteran[/b]. Reply !rank to see your progress.",
        "21:02",
    );
    let chat = &mut s.server_mut().chat;
    chat.wrote("uid-41", 41);
    chat.open(bot, "Rank Bot", true);
}

/// Right-clicking a line by someone who has left, whose name someone else has taken since:
/// there is nobody to write to, so the menu only copies.
fn chat_line_menu_left(s: &mut App) {
    chat_tabs(s);
    let line = s.server_mut().chat.add(
        chat::Scope::Channel,
        chat::Kind::Message,
        false,
        MARA.1.into(),
        "Lobby".into(),
        "route is on www.example.org/raid",
        "21:10".into(),
    );
    // An earlier Mara, not the one in the tree now.
    line.who = "uid-9".into();
    let id = line.id;
    s.ui.chat_line_menu = Some((id, rune::PointerPress { x: 900.0, y: 420.0 }));
}

/// On the server the backend keeps channel history for, the Lobby shows what was said there
/// last night, read back after you came in, above what you saw said since.
fn chat_shared_history(s: &mut App) {
    connected(s);
    s.chat_options.hidden = false;
    let midnight = chrono::Local::now()
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|time| time.and_local_timezone(chrono::Local).single())
        .map_or(0, |time| time.timestamp());
    s.server_mut().chat.enter(1, "Lobby");
    say(
        s,
        chat::Scope::Channel,
        false,
        "Theo",
        "Lobby",
        "morning! still on for tonight?",
        "09:12",
    );
    let kept = |number: i64, own: bool, from: &str, text: &str, before: i64| chat::KeptLine {
        number,
        at_ms: (midnight - before * 60) * 1000,
        own,
        from: from.into(),
        who: writer(from),
        text: text.into(),
    };
    s.server_mut().chat.merge_kept(
        1,
        "Lobby",
        vec![
            kept(1, false, "Mara", "anyone up for a round tomorrow?", 150),
            kept(2, false, "Theo", "after 8, I'm in", 148),
            kept(3, true, "Jan", "same, see you then", 146),
        ],
    );
}

/// On the backend's server, files on their way from the chat: one on Files whose line couldn't
/// be posted, one turned away, one going and one waiting. The paperclip shows by the send
/// button.
fn chat_files(s: &mut App) {
    use crate::chat_files::Source;
    chat_tabs(s);
    let session = s.server_mut();
    session.files_ready = true;
    let files = &mut session.files;
    let room = |n: u32| flexspeak_api::ChatFile {
        upload_url: format!("https://files.zirkumflex.io/api/v1/chat/uploads/{n}"),
        upload_token: String::new(),
        link: format!("https://files.zirkumflex.io/share#{n}"),
        expires_at: 0,
    };
    let mut add = |name: &str, size: u64| {
        files
            .add(
                chat::Scope::Channel,
                1,
                Source::Path(name.into()),
                name.into(),
                size,
            )
            .unwrap_or_default()
    };
    let held = add("raid-notes.pdf", 2_400_000);
    let turned = add("patch-day-vod.mp4", 18_500_000_000);
    let going = add("Clip 2026-12-08 21-14.mp4", 845_000_000);
    add("screenshot.png", 1_300_000);
    files.next();
    files.asked(held, Ok(room(1)));
    files.sent(held, Ok(()));
    files.held(held, "You left the channel it was for.".into());
    files.next();
    files.asked(
        turned,
        Err(flexspeak_api::Problem {
            error: flexspeak_api::problem::SLOW_DOWN.into(),
            message: "Files sent in a day can come to 50 GB, and 41.2 GB went in the last day. Wait a while or send a smaller file."
                .into(),
            tries_left: None,
        }),
    );
    files.next();
    files.asked(going, Ok(room(3)));
    files.progress(going, 312_000_000, Some(9_400_000.0));
}

fn chat_files_light(s: &mut App) {
    chat_files(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// As many files as the list takes, one on its way: the list scrolls and the message box stays.
/// Snap it short, `--size 1040x560`.
fn chat_files_many(s: &mut App) {
    use crate::chat_files::{LISTED, Source};
    chat_tabs(s);
    let session = s.server_mut();
    session.files_ready = true;
    let files = &mut session.files;
    let mut first = None;
    for n in 1..=LISTED {
        let name = format!("raid-{n:02}.png");
        let id = files
            .add(
                chat::Scope::Channel,
                1,
                Source::Path(name.clone().into()),
                name,
                1_200_000 + n as u64 * 37_000,
            )
            .unwrap_or_default();
        first.get_or_insert(id);
    }
    let first = first.unwrap_or_default();
    files.next();
    files.asked(
        first,
        Ok(flexspeak_api::ChatFile {
            upload_url: "https://files.zirkumflex.io/api/v1/chat/uploads/1".into(),
            upload_token: String::new(),
            link: "https://files.zirkumflex.io/share#1".into(),
            expires_at: 0,
        }),
    );
    files.progress(first, 700_000, Some(2_100_000.0));
}

/// Files dragged over the chat on the backend's server.
fn chat_files_drop(s: &mut App) {
    chat_tabs(s);
    s.server_mut().files_ready = true;
    s.ui.chat_drop = true;
}

fn chat_files_drop_light(s: &mut App) {
    chat_files_drop(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Puts a file in the message box as dropping or pasting does; a picture gets its thumbnail.
fn attach(s: &mut App, name: &str, size: u64) {
    use crate::chat_files::Source;
    let session = s.server_mut();
    let picture = crate::chat_preview::Kind::of(name) == crate::chat_preview::Kind::Image;
    if let Ok(id) = session.staged.add(
        Source::Bytes(std::sync::Arc::from(vec![0u8; size as usize])),
        name.into(),
        size,
    ) {
        session.chat.attached.push(id);
        if picture {
            session.staged.thumbnail(id, scene_picture(96, 54));
        }
    }
}

/// On the backend's server, three files dropped on the chat wait in the message box under who
/// gets them, with a line being written: nothing has gone yet.
fn chat_attached(s: &mut App) {
    chat_tabs(s);
    s.server_mut().files_ready = true;
    attach(s, "Pasted image 2026-12-08 21.14.07.png", 1_340_000);
    attach(s, "raid-notes-week-49.pdf", 2_400_000);
    attach(s, "boss-timers.zip", 18_200_000);
    s.server_mut().chat.draft = "tonight's plan, have a look".into();
    s.ui.chat_input.focused = true;
}

fn chat_attached_light(s: &mut App) {
    chat_attached(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// A screenshot pasted on its own: the box asks for an optional message, and Enter sends it.
fn chat_attached_one(s: &mut App) {
    chat_tabs(s);
    s.server_mut().files_ready = true;
    attach(s, "Pasted image 2026-12-08 21.14.07.png", 1_340_000);
    s.ui.chat_input.focused = true;
}

/// Both lists full: as many files on their way as can be, and eight more waiting in the box.
/// Snap it short, `--size 1040x560`, to see what is left of the conversation.
fn chat_attached_busy(s: &mut App) {
    chat_files_many(s);
    for n in 1..=8 {
        attach(
            s,
            &format!("raid-{:02}.png", 20 + n),
            1_100_000 + n * 41_000,
        );
    }
}

/// Puts a folder in the message box as dropping it does, counted or still being counted.
fn attach_folder(s: &mut App, name: &str, files: u64, bytes: u64, counted: bool) {
    use crate::{chat_files::Source, folder_zip::Count};
    let session = s.server_mut();
    let folder = Source::Folder(name.into());
    if let Ok(id) = session.staged.add(folder, name.into(), 0) {
        let count = Count { files, bytes };
        session.staged.counted(id, count, counted);
        session.chat.attached.push(id);
    }
}

/// Two folders dropped on the chat with a picture: one counted, and so ready to go, the other
/// still being counted.
fn chat_folder(s: &mut App) {
    chat_attached_one(s);
    attach_folder(s, "Raid logs week 51", 1_284, 3_200_000_000, true);
    attach_folder(s, "addons", 18_402, 845_000_000, false);
}

fn chat_folder_light(s: &mut App) {
    chat_folder(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// One folder on its own, counted: Enter zips and sends it.
fn chat_folder_one(s: &mut App) {
    chat_tabs(s);
    s.server_mut().files_ready = true;
    attach_folder(s, "Raid logs week 51", 1_284, 3_200_000_000, true);
    s.ui.chat_input.focused = true;
}

/// Sent folders: one being zipped beside a file on its way, one that couldn't be, one waiting.
fn chat_folder_zipping(s: &mut App) {
    use crate::chat_files::Source;
    chat_tabs(s);
    let session = s.server_mut();
    session.files_ready = true;
    let files = &mut session.files;
    let mut add = |name: &str, source: Source, size: u64| {
        files
            .add(chat::Scope::Channel, 1, source, name.into(), size)
            .unwrap_or_default()
    };
    let folder = |name: &str| Source::Folder(name.into());
    let clip = "Clip 2026-12-08 21-14.mp4";
    let locked = add("Outlook", folder("Outlook"), 2_100_000_000);
    let logs = add(
        "Raid logs week 51",
        folder("Raid logs week 51"),
        3_200_000_000,
    );
    let going = add(clip, Source::Path(clip.into()), 845_000_000);
    add("addons", folder("addons"), 845_000_000);
    files.next();
    files.zipped(
        locked,
        Err("mail.pst can't be read: The process cannot access the file because it is being used by another process. (os error 32)".into()),
    );
    files.next();
    files.zipping(logs, 1_340_000_000);
    files.next();
    files.asked(
        going,
        Ok(flexspeak_api::ChatFile {
            upload_url: "https://files.zirkumflex.io/api/v1/chat/uploads/1".into(),
            upload_token: String::new(),
            link: "https://files.zirkumflex.io/share#1".into(),
            expires_at: 0,
        }),
    );
    files.progress(going, 312_000_000, Some(9_400_000.0));
}

fn chat_folder_zipping_light(s: &mut App) {
    chat_folder_zipping(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// A file sent in chat, as its line reads, from `from` in the Lobby; returns its link's secret.
fn file_line(s: &mut App, from: &str, name: &str, size: u64, time: &str, n: u32) -> String {
    use chrono::TimeZone;
    let token = format!("{:A<43}", format!("scene{n}"));
    let link = format!("{}/share#{token}", crate::chat_preview::ORIGIN);
    // A fixed day, so the shot doesn't change with the date it is taken on.
    let expires = chrono::Local
        .with_ymd_and_hms(2026, 12, 15, 12, 0, 0)
        .single()
        .map_or(0, |when| when.timestamp());
    let text = crate::chat_files::message(name, size, &link, expires);
    say(
        s,
        chat::Scope::Channel,
        from == "Jan",
        from,
        "Lobby",
        &text,
        time,
    );
    token
}

/// A dusk over hills, drawn here: a screenshot someone sent.
fn scene_picture(width: u32, height: u32) -> crate::chat_preview::Picture {
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
        let t = t.clamp(0.0, 1.0);
        [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
        ]
    };
    for y in 0..height {
        for x in 0..width {
            let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
            let mut color = mix([38.0, 44.0, 102.0], [246.0, 158.0, 96.0], v / 0.62);
            let (dx, dy) = (u - 0.68, (v - 0.5) * height as f32 / width as f32);
            let sun = (dx * dx + dy * dy).sqrt();
            if sun < 0.055 {
                color = [255.0, 226.0, 168.0];
            } else if sun < 0.12 {
                color = mix(color, [255.0, 214.0, 150.0], (0.12 - sun) / 0.065 * 0.45);
            }
            let far = 0.56 + 0.05 * (u * 9.0).sin() + 0.03 * (u * 23.0 + 1.0).sin();
            let near = 0.70 + 0.06 * (u * 5.0 + 2.0).sin() + 0.02 * (u * 31.0).sin();
            if v > near {
                color = mix([42.0, 30.0, 58.0], [22.0, 18.0, 34.0], (v - near) / 0.3);
            } else if v > far {
                color = mix([104.0, 74.0, 120.0], [70.0, 52.0, 96.0], (v - far) / 0.15);
            }
            rgba.extend([color[0] as u8, color[1] as u8, color[2] as u8, 255]);
        }
    }
    crate::chat_preview::Picture {
        width,
        height,
        rgba,
    }
}

const SCENE_CODE: &str = "// raid_timer.rs: the pulls for tonight
use std::time::Duration;

pub struct Pull {
    pub name: &'static str,
    pub at: Duration,
}

pub const PULLS: [Pull; 3] = [
    Pull { name: \"Left adds\", at: Duration::from_secs(45) },
    Pull { name: \"Boss\", at: Duration::from_secs(120) },
    Pull { name: \"Burn phase\", at: Duration::from_secs(300) },
];

/// The next pull after `after` into the fight.
pub fn next(after: Duration) -> Option<&'static Pull> {
    PULLS.iter().find(|pull| pull.at > after)
}";

const SCENE_MARKDOWN: &str = "# Raid night

**Start:** 21:30 in *Raid night*, voice on.

## Pulls
1. Tank pulls left, we burn the adds
2. Boss at two minutes: stack behind Ines
3. Burn phase, everything on cooldown

> Bring potions. We wipe without them.

Route: https://www.example.org/raid";

/// Files in the channel: a picture and a code file, as their cards show them.
fn chat_file_cards(s: &mut App) {
    use crate::chat_preview::{Body, Fetched};
    chat_tabs(s);
    let picture = file_line(s, "Mara", "dusk-over-the-hills.png", 1_840_000, "21:12", 1);
    let code = file_line(s, "Ines", "raid_timer.rs", 612, "21:14", 2);
    s.previews.show(
        &picture,
        Ok(Fetched {
            name: "dusk-over-the-hills.png".into(),
            size: 1_840_000,
            expires_at: 0,
            body: Body::Image {
                thumbnail: scene_picture(480, 270),
                natural: (1920, 1080),
            },
        }),
    );
    s.previews.show(
        &code,
        Ok(Fetched {
            name: "raid_timer.rs".into(),
            size: 612,
            expires_at: 0,
            body: Body::Text {
                text: SCENE_CODE.into(),
                cut: false,
            },
        }),
    );
    s.server_mut().chat.mark_seen(chat::Layout::Tabs);
}

fn chat_file_cards_light(s: &mut App) {
    chat_file_cards(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The code file shown whole.
fn chat_file_code_open(s: &mut App) {
    chat_file_cards(s);
    s.previews.toggle(&format!("{:A<43}", "scene2"));
}

/// Notes in Markdown, rendered, and a zip's list of files.
fn chat_file_text(s: &mut App) {
    use crate::chat_preview::{Body, Fetched};
    chat_tabs(s);
    let notes = file_line(s, "Ines", "raid-notes.md", 284, "21:16", 3);
    let mods = file_line(s, "Theo", "modpack-1.20.zip", 48_200_000, "21:18", 4);
    s.previews.show(
        &notes,
        Ok(Fetched {
            name: "raid-notes.md".into(),
            size: 284,
            expires_at: 0,
            body: Body::Text {
                text: SCENE_MARKDOWN.into(),
                cut: false,
            },
        }),
    );
    let files = [
        ("mods/fabric-api-0.92.2.jar", 2_140_000),
        ("mods/sodium-0.5.8.jar", 1_020_000),
        ("mods/iris-1.7.0.jar", 2_610_000),
        ("mods/lithium-0.11.2.jar", 690_000),
        ("config/sodium-options.json", 1_200),
        ("shaderpacks/Complementary-r5.2.zip", 4_820_000),
        ("resourcepacks/Faithful-32x.zip", 36_400_000),
        ("README.txt", 2_300),
    ];
    s.previews.show(
        &mods,
        Ok(Fetched {
            name: "modpack-1.20.zip".into(),
            size: 48_200_000,
            expires_at: 0,
            body: Body::Zip {
                files: files
                    .iter()
                    .map(|(name, size)| ((*name).to_owned(), *size))
                    .collect(),
                count: 14,
            },
        }),
    );
    s.server_mut().chat.mark_seen(chat::Layout::Tabs);
}

fn chat_file_text_light(s: &mut App) {
    chat_file_text(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// A picture still loading, a file Files has let go, one with nothing to preview, and three
/// downloads over the message box: on its way, saved, and failed.
fn chat_file_states(s: &mut App) {
    use crate::chat_preview::{Download, Failure, Saving};
    use std::sync::{Arc, atomic::AtomicBool};
    chat_tabs(s);
    let loading = file_line(s, "Mara", "boss-kill.jpg", 3_400_000, "21:20", 5);
    let gone = file_line(s, "Theo", "patch-day-vod.mp4", 812_000_000, "21:21", 6);
    let setup = file_line(
        s,
        "Ines",
        "Raid Helper Setup 2.4.exe",
        18_300_000,
        "21:22",
        7,
    );
    s.previews.loading(&loading);
    s.previews.show(&gone, Err(Failure::Gone));
    let downloads = [
        (
            setup.clone(),
            "Raid Helper Setup 2.4.exe",
            7_100_000,
            Saving::Running(Arc::new(AtomicBool::new(false))),
        ),
        (
            format!("{:A<43}", "scene8"),
            "raid-notes.md",
            284,
            Saving::Done,
        ),
        (
            format!("{:A<43}", "scene9"),
            "modpack-1.20.zip",
            0,
            Saving::Failed("Zirkumflex Files broke off.".into()),
        ),
    ];
    for (token, name, got, state) in downloads {
        let total = if name.ends_with(".exe") {
            18_300_000
        } else if name.ends_with(".zip") {
            48_200_000
        } else {
            284
        };
        s.previews.show_download(
            &token,
            Download {
                name: name.into(),
                path: Some(format!("C:\\Users\\jan\\Downloads\\{name}").into()),
                got,
                total,
                state,
            },
        );
    }
    s.server_mut().chat.mark_seen(chat::Layout::Tabs);
}

/// The picture shown full size over the window, once it has loaded.
fn chat_file_viewer(s: &mut App) {
    chat_file_cards(s);
    let token = format!("{:A<43}", "scene1");
    s.previews.open(&token);
    static SENT: LazyLock<crate::chat_preview::Picture> =
        LazyLock::new(|| scene_picture(1920, 1080));
    s.previews.full(&token, Ok(SENT.clone()));
}

/// Settings › Chat with Clear History pressed once. History is low on the page, and the panel
/// stops growing at 800 points, so snap it with a `--script` that wheels the page down:
/// `[{"type": "wheel", "key": "settings-body-Chat", "dy": -3000}]`.
fn settings_chat_history(s: &mut App) {
    settings_chat(s);
    s.ui.chat_clear_armed = true;
}

/// Settings › Chat; the same script shows its History section.
fn settings_chat(s: &mut App) {
    settings_at(s, SettingsPage::Chat);
}

fn settings_chat_light(s: &mut App) {
    settings_chat(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

fn setup_chat(s: &mut App) {
    setup(s);
    s.chat_options = Default::default();
    s.onboarding = Some(onboarding::Step::Chat);
}

fn setup_chat_feed(s: &mut App) {
    setup_chat(s);
    s.chat_options.layout = chat::Layout::Feed;
}

/// The shortcuts step, which saves setup before the account step.
fn setup_shortcuts(s: &mut App) {
    setup(s);
    use_scene_server(s);
    s.onboarding = Some(onboarding::Step::Hotkeys);
}

/// Setup's last step: signing in, with the large button that skips it.
fn setup_account(s: &mut App) {
    setup(s);
    use_scene_server(s);
    s.monster.session_read = true;
    s.monster.gate = Some(crate::monster::Gate::Email);
    s.ui.monster_email.text = SCENE_EMAIL.into();
    s.onboarding = Some(onboarding::Step::Account);
}

fn setup_account_code(s: &mut App) {
    setup_account(s);
    s.monster.gate = Some(code_step(false, None));
}

/// After the code, for an account that has a passkey already.
fn setup_account_passkey(s: &mut App) {
    setup_account(s);
    s.monster.gate = Some(passkey_step(crate::monster::PasskeyStep::Confirm, true));
}

fn setup_account_signed_in(s: &mut App) {
    setup_account(s);
    s.monster.gate = None;
    s.monster.session = Some("scene".into());
    s.monster.me = Some(scene_me());
}

fn devices(s: &mut App) {
    setup(s);
    s.onboarding = Some(onboarding::Step::Devices);
}

/// The setup step with the OS reporting `status` for microphone, screen and system audio.
fn permissions_step(s: &mut App, status: [Status; 3]) {
    setup(s);
    s.onboarding = Some(onboarding::Step::Permissions);
    s.permissions.status = status;
}

fn permissions_not_asked(s: &mut App) {
    permissions_step(s, [Status::NotDetermined; 3]);
}

fn permissions_allowed(s: &mut App) {
    permissions_step(s, [Status::Granted; 3]);
}

fn permissions_denied(s: &mut App) {
    permissions_step(s, [Status::Denied; 3]);
    s.permissions.messages[Kind::Microphone.index()] = Some(
        "Microphone access is off. Enable it in System Settings → Privacy & Security → Microphone."
            .into(),
    );
}

fn permissions_mixed(s: &mut App) {
    permissions_step(s, [Status::Granted, Status::Denied, Status::NotDetermined]);
}

/// What Windows reports: only the microphone has a privacy switch.
fn permissions_windows(s: &mut App) {
    permissions_step(
        s,
        [Status::Denied, Status::NotRequired, Status::NotRequired],
    );
}

fn home(s: &mut App) {
    saved(s);
    s.server_mut().status = "Ready to connect".into();
}

fn member(id: u16, name: &str, is_self: bool, mic_muted: bool) -> client::Member {
    client::Member {
        uid: format!("uid-{id}"),
        id,
        name: name.into(),
        is_self,
        mic_muted,
        mic_deactivated: false,
        sound_muted: false,
        can_poke: None,
        can_move: (!is_self).then_some(id != 3),
        can_kick_channel: (!is_self).then_some(id != 3),
        can_kick_server: (!is_self).then_some(id != 3),
        can_ban: (!is_self).then_some(id != 3),
        server_groups: match id {
            3 => vec![12],
            4 => vec![8, 9],
            _ => vec![8],
        },
        channel_group: if id == 4 { 5 } else { 7 },
        system: false,
    }
}

/// A session as `connected` needs it, without a real connection behind it.
fn add_session(s: &mut App, name: &str, address: &str) -> hub::SessionId {
    let id = hub::SessionId(s.next_session);
    s.next_session += 1;
    s.sessions.push(ServerSession::new(
        id,
        name.into(),
        address.into(),
        String::new(),
        s.home.streaming.surfaces.clone(),
        s.home.streaming.visible.clone(),
    ));
    id
}

fn connected(s: &mut App) {
    saved(s);
    let id = add_session(s, "Zirkumflex", "ts.zirkumflex.io");
    s.activate(Some(id));
    s.server_mut().connected = true;
    s.server_mut().muted = false;
    s.level = 0.3;
    s.server_mut().transmitting = true;
    s.server_mut().state.server = "Zirkumflex".into();
    s.server_mut().state.server_version = "6.0.0".into();
    let lobby = client::Channel {
        id: 1,
        name: "Lobby".into(),
        members: vec![
            member(1, "Jan", true, false),
            member(2, "Mara", false, false),
            member(3, "Theo", false, true),
        ],
        members_visible: true,
        join_access: client::JoinAccess::Allowed,
        ..client::Channel::default()
    };
    let channels = vec![
        lobby.clone(),
        client::Channel {
            id: 2,
            name: "Raid night".into(),
            depth: 1,
            members: vec![member(4, "Ines", false, false)],
            members_visible: true,
            join_access: client::JoinAccess::Allowed,
            ..client::Channel::default()
        },
        client::Channel {
            id: 3,
            name: "Focus room".into(),
            has_password: true,
            members_visible: false,
            join_access: client::JoinAccess::Unknown,
            ..client::Channel::default()
        },
        client::Channel {
            id: 4,
            name: "AFK".into(),
            members_visible: true,
            join_access: client::JoinAccess::Denied,
            ..client::Channel::default()
        },
    ];
    s.server_mut().state.channels = channels;
    s.server_mut().state.current = Some(lobby);
    s.server_mut().talking = [2].into();
    s.server_mut().server_controls = Some(crate::command_flow::AudioState {
        muted: false,
        deafened: false,
    });
    s.server_mut().controls_pending = false;
    let now = Instant::now();
    for i in 0..60u64 {
        let wave = (i as f64 * 0.35).sin();
        s.server_mut().connection_history.push(
            now - Duration::from_secs(60 - i),
            usage::ConnectionUsage {
                packet_loss_in: Some((0.4 + 0.4 * wave).max(0.0) as f32),
                packet_loss_out: Some(if (40..44).contains(&i) { 2.5 } else { 0.1 }),
                ping_ms: Some(32.0 + 6.0 * wave),
                ping_deviation_ms: Some(4.0 + 2.0 * wave.abs()),
                idle_seconds: Some(i % 20),
                ..Default::default()
            },
        );
    }
    s.server_mut().connection_usage = usage::ConnectionUsage {
        packet_loss_in: Some(0.3),
        packet_loss_out: Some(0.1),
        ping_ms: Some(31.0),
        ping_deviation_ms: Some(4.0),
        idle_seconds: Some(3),
        ..Default::default()
    };
    s.server_mut().streaming.catalog = vec![crate::streaming::StreamInfo {
        id: "s1".into(),
        publisher: 2,
        name: "Mara’s screen".into(),
        viewers: 2,
        has_audio: true,
        server_relayed: false,
    }];
}

/// No one is sharing, and you are muted and deafened: the channel header over the empty state.
fn connected_quiet(s: &mut App) {
    connected(s);
    s.server_mut().streaming.catalog.clear();
    s.server_mut().muted = true;
    s.server_mut().deafened = true;
    s.server_mut().server_controls = Some(crate::command_flow::AudioState {
        muted: true,
        deafened: true,
    });
    s.level = 0.0;
    s.server_mut().transmitting = false;
}

/// Seeing only your own channel: the toggle beside the server's name is lit, and the other
/// channels keep their people to themselves.
fn own_channel_only(s: &mut App) {
    connected(s);
    s.subscribe_all
        .store(false, std::sync::atomic::Ordering::Relaxed);
    for channel in s.server_mut().state.channels.iter_mut().skip(1) {
        channel.members.clear();
        channel.members_visible = false;
    }
}

/// The server is refusing requests for a while: the footer says so, with no dialog.
fn limited(s: &mut App) {
    connected(s);
    s.server_mut().limited = true;
}

/// Every member row state: you quiet, Mara speaking, Theo muted on a poor connection, Ines
/// with her sound off.
fn member_states(s: &mut App) {
    connected(s);
    let now = Instant::now();
    s.server_mut().client_usage.insert(
        3,
        Ok(usage::ServerUsage::preview(
            usage::ConnectionUsage {
                ping_ms: Some(240.0),
                ping_deviation_ms: Some(12.0),
                packet_loss_in: Some(6.0),
                packet_loss_out: Some(0.0),
                ..Default::default()
            },
            now,
        )),
    );
    for channel in &mut s.server_mut().state.channels {
        for member in &mut channel.members {
            if member.id == 4 {
                member.mic_muted = true;
                member.sound_muted = true;
            }
        }
    }
    // Theo turned down to 30%, which his row doesn't show: only muting him would.
    s.user_audio.insert(
        "uid-3".into(),
        settings::UserAudio {
            volume_percent: 30,
            ..settings::UserAudio::default()
        },
    );
    s.server_mut().talking = [2].into();
}

/// Ines streams in Raid night while you sit in the Lobby: the tree marks her there too,
/// from the server's flag, with no stream to watch from here.
fn streaming_elsewhere(s: &mut App) {
    connected(s);
    s.server_mut().streaming.streamers = [4].into_iter().collect();
}

/// No one shares in your channel, but Ines is live in Raid night: the empty stage lists her,
/// with Join.
fn live_elsewhere(s: &mut App) {
    connected(s);
    s.server_mut().streaming.catalog.clear();
    s.server_mut().streaming.streamers = [4].into_iter().collect();
}

/// Deafened with the microphone left unmuted: the mute button shows the mic as off, since
/// nothing is sent, and its tooltip says why. The CPU reads to one decimal.
fn connected_deafened(s: &mut App) {
    connected_quiet(s);
    s.server_mut().muted = false;
    s.server_mut().server_controls = Some(crate::command_flow::AudioState {
        muted: false,
        deafened: true,
    });
    s.process_usage.cpu_percent = Some(23.415);
}

/// The reading in the title bar opened: packet loss and ping with their sparklines, then CPU
/// (one decimal, red under load) and memory (amber).
fn connection_card(s: &mut App) {
    connected(s);
    s.process_usage.cpu_percent = Some(64.0);
    s.process_usage.memory_bytes = Some(812 * 1024 * 1024);
    s.process_usage.memory_detail_bytes = Some(590 * 1024 * 1024);
    s.ui.connection_card.pinned = true;
}

fn statistics(s: &mut App) {
    connected(s);
    s.tab = Tab::Statistics;
    let now = Instant::now();
    s.cpu_history = usage::MetricHistory::new(now);
    s.ram_history = usage::MetricHistory::new(now);
    for i in 0..300u64 {
        let at = now - Duration::from_secs(300 - i);
        let x = i as f64;
        s.cpu_history.push(
            at,
            Some(2.0 + 1.5 * (x * 0.07).sin() + if i % 47 == 0 { 4.0 } else { 0.0 }),
        );
        s.ram_history
            .push(at, Some(92e6 + 4e6 * (x * 0.02).sin() + x * 2e4));
    }
    s.process_usage.cpu_percent = Some(2.4);
    s.server_mut().connection_usage.loss_in = usage::LossIn {
        voice: Some(0.2),
        keepalive: Some(0.0),
        control: Some(0.0),
    };
    s.voice_playback = crate::audio::VoicePlayback {
        played: 184_302,
        concealed: 412,
        recovered: 38,
        dropped: 6,
        timed_out: 1,
        queued: 2,
    };
}

/// Signed in to the collection server on Settings' Account page, settings sync's first check
/// out. The steps run on their own, so no request goes anywhere and nothing is saved.
fn settings_sync_started(s: &mut App, seen: i64) -> crate::settings_sync::SettingsSync {
    signed_in(s);
    s.open_settings(SettingsPage::Account);
    let mut sync = crate::settings_sync::SettingsSync::new(seen);
    let _ = sync.signed_in(Instant::now(), settings_sync_context(s));
    sync
}

fn settings_sync_context(s: &App) -> crate::settings_sync::Context<'_> {
    crate::settings_sync::Context {
        signed_in: true,
        onboarding: false,
        local: s.saved.as_ref(),
    }
}

/// The account's copy at `version`, holding what travels from `settings`.
fn settings_sync_copy(
    version: i64,
    settings: &settings::Settings,
) -> crate::backend_api::SyncedSettings {
    crate::backend_api::SyncedSettings {
        version,
        updated_at: 1_700_000_000,
        data: serde_json::to_value(settings::Synced::from_settings(settings)).unwrap_or_default(),
    }
}

/// The server's answer to the first check, as if it came at `at`.
fn settings_sync_answer(
    s: &mut App,
    mut sync: crate::settings_sync::SettingsSync,
    at: Instant,
    result: Result<Option<crate::backend_api::SyncedSettings>, crate::backend_api::Problem>,
) {
    let answer = crate::settings_sync::Answer::Fetched(sync.generation(), result);
    let _ = sync.answer(at, answer, settings_sync_context(s));
    s.settings_sync = sync;
}

fn settings_sync_syncing(s: &mut App) {
    s.settings_sync = settings_sync_started(s, 3);
}

/// The account's copy is the one this computer last saw, checked two minutes ago.
fn settings_sync_up_to_date(s: &mut App) {
    let sync = settings_sync_started(s, 3);
    let copy = s.saved.as_ref().map(|saved| settings_sync_copy(3, saved));
    let now = Instant::now();
    let at = now.checked_sub(Duration::from_secs(125)).unwrap_or(now);
    settings_sync_answer(s, sync, at, Ok(copy));
}

/// First contact, and the account keeps other settings: nothing changes until a choice.
fn settings_sync_choose(s: &mut App) {
    let sync = settings_sync_started(s, 0);
    let theirs = settings::Settings {
        nickname: "Sam".into(),
        ..settings::Settings::default()
    };
    settings_sync_answer(
        s,
        sync,
        Instant::now(),
        Ok(Some(settings_sync_copy(6, &theirs))),
    );
}

fn settings_sync_offline(s: &mut App) {
    let sync = settings_sync_started(s, 3);
    let problem = crate::backend_api::Problem {
        error: crate::backend_api::OFFLINE.into(),
        message: "Can't reach the Flexspeak server.".into(),
        tries_left: None,
    };
    settings_sync_answer(s, sync, Instant::now(), Err(problem));
}

fn monster_empty(s: &mut App) {
    saved(s);
    s.monster.open(None);
    s.tab = Tab::Monster;
}

/// A year of cans on and off: weekends and the odd run of busy weeks, so the board has some
/// shape. Rarities come from a fixed key, so they spread as the odds say.
fn year_of_cans() -> Vec<crate::monster::Can> {
    use crate::monster::{Can, FLAVOURS, draw};
    let now = chrono::Utc::now().timestamp();
    const DAY: i64 = 86_400;
    let mut cans = Vec::new();
    let mut state = 7u32;
    for day in (6..364).rev() {
        state = state.wrapping_mul(2_654_435_769).rotate_left(7) ^ day as u32;
        let cans_today = match (state % 11, day % 7) {
            (0..=3, _) => 0,
            (4..=7, 0 | 1) => 3,
            (4..=7, _) => 1,
            (8, _) => 4,
            _ => 2,
        };
        for n in 0..cans_today {
            let flavour = (state as usize + n) % (FLAVOURS.len() - 1);
            let id = cans.len() as i64 + 1;
            let (rarity, seed) = draw(&[7; 32], FLAVOURS[flavour].id, day, id);
            cans.push(Can {
                id,
                flavour: FLAVOURS[flavour].id.into(),
                at: now - day * DAY,
                rarity,
                seed,
            });
        }
    }
    cans
}

/// The flavours of the five newest scene cans, one of each rarity, Legendary newest.
const NEWEST: [&str; 5] = [
    "original",
    "ultra-violet",
    "mango-loco",
    "pacific-punch",
    "ultra-gold",
];

/// The identity of the newest scene can of that rarity.
fn can_rolling(rarity: crate::monster::Rarity) -> String {
    format!("can-{}", year_of_cans().len() + 1 + rarity.index())
}

/// A year of cans, ending with five days in a row of one can of each rarity, so the streak is
/// live and the grid varied.
fn stocked(s: &mut App) {
    use crate::monster::{Can, Rarity};
    monster_empty(s);
    let now = chrono::Utc::now().timestamp();
    const DAY: i64 = 86_400;
    let mut cans = year_of_cans();
    for (i, (rarity, flavour)) in Rarity::ALL.into_iter().zip(NEWEST).enumerate() {
        cans.push(Can {
            id: cans.len() as i64 + 1,
            flavour: flavour.into(),
            at: now - (4 - i as i64) * DAY,
            rarity,
            seed: 40_000 + i as u16 * 977,
        });
    }
    s.monster.cans = cans;
}

fn monster_board(s: &mut App) {
    stocked(s);
}

/// A flavour picked: the page asks before the can is added, since it can't be taken back.
fn monster_add_confirm(s: &mut App) {
    stocked(s);
    let (khaotic, _) = crate::monster::flavour_by_id("khaotic").unwrap();
    s.monster.confirming = Some(khaotic);
}

/// Asked again with three cans already today: the prompt says how far this one would push
/// sleep-ready back.
fn monster_add_confirm_caffeine(s: &mut App) {
    monster_caffeine(s);
    let (khaotic, _) = crate::monster::flavour_by_id("khaotic").unwrap();
    s.monster.confirming = Some(khaotic);
}

fn monster_add_confirm_caffeine_light(s: &mut App) {
    monster_add_confirm_caffeine(s);
    s.appearance.scheme = settings::ColorScheme::Light;
    s.appearance.light_theme = settings::ThemeName::Ocean;
}

/// A line of flavours picked in the Add panel, instead of the likely ones.
fn monster_add_line(s: &mut App) {
    monster_usual(s);
    s.ui.monster.line = Some("Ultra");
}

/// What a collection comes to in its first weeks: a can or two most days, nearly all of one
/// flavour, the first in the morning and the second after lunch. The last was an hour ago.
fn usual_cans() -> Vec<crate::monster::Can> {
    use crate::monster::{Can, draw};
    use chrono::{Duration, Local, TimeZone};
    const OTHERS: [&str; 7] = [
        "viking-berry",
        "ultra-strawberry",
        "viking-berry",
        "mango-loco",
        "ultra-strawberry",
        "khaotic",
        "ultra-peachy-keen",
    ];
    let now = Local::now();
    let mut cans: Vec<Can> = Vec::new();
    let mut state = 9u32;
    let mut add = |at: i64, flavour: &str| {
        let id = cans.len() as i64 + 1;
        let (rarity, seed) = draw(&[3; 32], flavour, at / 86_400, id);
        cans.push(Can {
            id,
            flavour: flavour.into(),
            at,
            rarity,
            seed,
        });
    };
    for ago in (0..44i64).rev() {
        let day = now.date_naive() - Duration::days(ago);
        state = state.wrapping_mul(2_654_435_769).rotate_left(9) ^ ago as u32;
        let drunk = match state % 10 {
            // A few days off, never in the last eleven.
            0 | 1 if ago > 10 => 0,
            0..=5 => 1,
            6..=8 => 2,
            _ => 3,
        };
        for n in 0..drunk {
            let minutes = [500, 805, 1_080][n] + (state >> (4 + n)) as i64 % 95;
            let at = day.and_hms_opt(0, 0, 0).unwrap() + Duration::minutes(minutes);
            let at = Local
                .from_local_datetime(&at)
                .earliest()
                .unwrap()
                .timestamp();
            let other = (state >> 11) as usize + n;
            let flavour = if other.is_multiple_of(4) {
                OTHERS[other / 4 % OTHERS.len()]
            } else {
                "ultra-white"
            };
            if at < now.timestamp() - 3 * 3600 {
                add(at, flavour);
            }
        }
    }
    add(now.timestamp() - 3_600, "ultra-white");
    cans
}

/// The page as someone who drinks a can or two a day sees it.
fn monster_usual(s: &mut App) {
    monster_empty(s);
    s.monster.cans = usual_cans();
}

fn monster_usual_light(s: &mut App) {
    monster_usual(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// A can tried out on the caffeine chart, four hours from now.
fn monster_caffeine_plan(s: &mut App) {
    monster_usual(s);
    s.ui.monster.plan = Some(chrono::Utc::now().timestamp() / 60 * 60 + 4 * 3600);
}

/// The pointer on a flavour in the Add panel: the chart shows what a can of it now would do.
fn monster_caffeine_offered(s: &mut App) {
    monster_usual(s);
    let (white, _) = crate::monster::flavour_by_id("ultra-white").unwrap();
    s.ui.monster.offered = Some(white);
    s.ui.can_hover = Some("monster-flavour-ultra-white".into());
}

/// The year in the colours of what was drunk each day.
fn monster_year_flavours(s: &mut App) {
    monster_usual(s);
    s.ui.monster.shading = super::monster::year::Shading::Flavours;
}

/// The year by the best card of each day.
fn monster_year_cards(s: &mut App) {
    monster_usual(s);
    s.ui.monster.shading = super::monster::year::Shading::Cards;
}

/// The pointer on a flavour beside the year: only its days are lit.
fn monster_year_lit(s: &mut App) {
    monster_usual(s);
    s.ui.monster.lit = Some("viking-berry");
}

/// Every can a card of its own, the rarest first.
fn monster_collection_every(s: &mut App) {
    monster_usual(s);
    s.ui.monster.every = true;
    s.ui.monster.order = super::monster::collection::Order::Rarest;
}

/// Only the cards of one rarity.
fn monster_collection_rarity(s: &mut App) {
    monster_usual(s);
    s.ui.monster.rarity = Some(crate::monster::Rarity::Rare);
}

/// A card of the collection open in the viewer.
fn monster_viewer(s: &mut App) {
    stocked(s);
    let among = s
        .monster
        .cans
        .iter()
        .rev()
        .map(crate::monster::Can::identity)
        .take(40)
        .collect();
    s.ui.monster.viewing = Some(super::monster::collection::Viewing {
        whose: None,
        at: 2,
        among,
    });
}

/// A search in the album.
fn monster_album_search(s: &mut App) {
    monster_album(s);
    s.ui.monster.album_query = "berry".into();
    s.sync_fields();
}

fn monster_viewer_light(s: &mut App) {
    monster_viewer(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The album of someone who has found a few flavours.
fn monster_album(s: &mut App) {
    monster_usual(s);
    s.monster.section = crate::monster::Section::Flavours;
}

fn monster_album_light(s: &mut App) {
    monster_album(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Only the flavours still to find.
fn monster_album_missing(s: &mut App) {
    monster_album(s);
    s.ui.monster.album = super::monster::flavours::Album::Missing;
}

/// The page of the flavour they drink most.
fn monster_flavour_usual(s: &mut App) {
    monster_usual(s);
    let (white, _) = crate::monster::flavour_by_id("ultra-white").unwrap();
    s.monster.section = crate::monster::Section::Flavour(white);
}

fn monster_flavour_usual_light(s: &mut App) {
    monster_flavour_usual(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Three cans today, five hours, two hours and ten minutes ago: the caffeine chart is still
/// climbing from the last one.
fn monster_caffeine(s: &mut App) {
    use crate::monster::{Can, Rarity};
    stocked(s);
    let now = chrono::Utc::now().timestamp();
    for (flavour, minutes) in [("ultra-white", 300), ("mango-loco", 120), ("original", 10)] {
        let id = s.monster.cans.len() as i64 + 1;
        s.monster.cans.push(Can {
            id,
            flavour: flavour.into(),
            at: now - minutes * 60,
            rarity: Rarity::Common,
            seed: 0,
        });
    }
}

fn monster_caffeine_light(s: &mut App) {
    monster_caffeine(s);
    s.appearance.scheme = settings::ColorScheme::Light;
    s.appearance.light_theme = settings::ThemeName::Ocean;
}

/// The pointer rests on the chart three hours and twenty minutes ahead: a line, a point on
/// the curve and the level it reads there.
fn monster_caffeine_reading(s: &mut App) {
    monster_caffeine(s);
    s.ui.caffeine_hover = Some(chrono::Utc::now().timestamp() / 60 * 60 + 200 * 60);
}

fn monster_caffeine_reading_light(s: &mut App) {
    monster_caffeine_light(s);
    s.ui.caffeine_hover = Some(chrono::Utc::now().timestamp() / 60 * 60 + 200 * 60);
}

/// The gear on the chart pressed: its rows unfold under it, Use My Weight still off.
fn monster_caffeine_options(s: &mut App) {
    monster_caffeine(s);
    s.ui.caffeine_options = true;
}

/// The switches under the chart off: no level line on it, and no slider beside a switch.
fn monster_caffeine_quiet(s: &mut App) {
    monster_caffeine_options(s);
    s.caffeine.beside_names = false;
    s.caffeine.low_notice = false;
}

/// One can two hours ago and nothing else in the last two days: the chart runs down to
/// sleep-ready within its hours, so the moon stands on them.
fn monster_caffeine_sleep(s: &mut App) {
    use crate::monster::{Can, Rarity};
    stocked(s);
    let now = chrono::Utc::now().timestamp();
    s.monster.cans.retain(|can| can.at < now - 48 * 3600);
    let id = s.monster.cans.len() as i64 + 1;
    s.monster.cans.push(Can {
        id,
        flavour: "mango-loco".into(),
        at: now - 2 * 3600,
        rarity: Rarity::Common,
        seed: 0,
    });
}

/// The one can was twelve hours ago: what is left is under the sleep mark already.
fn monster_caffeine_sleep_now(s: &mut App) {
    monster_caffeine_sleep(s);
    if let Some(can) = s.monster.cans.last_mut() {
        can.at -= 10 * 3600;
    }
}

fn monster_caffeine_sleep_light(s: &mut App) {
    monster_caffeine_sleep(s);
    s.appearance.scheme = settings::ColorScheme::Light;
    s.appearance.light_theme = settings::ThemeName::Ocean;
}

/// Use My Weight switched on under the chart, at 86 kg: its slider, and the half-life it
/// comes to.
fn monster_caffeine_weight(s: &mut App) {
    monster_caffeine_options(s);
    s.caffeine_weight = Some(86);
}

fn monster_caffeine_weight_light(s: &mut App) {
    monster_caffeine_light(s);
    s.ui.caffeine_options = true;
    s.caffeine_weight = Some(86);
}

/// Caffeine beside names in the tree: yours from your cans, Mara's and Theo's as the
/// collection server tells them.
fn caffeine_names(s: &mut App) {
    use crate::monster::{Can, Rarity};
    connected(s);
    let now = chrono::Utc::now().timestamp();
    s.monster.cans.push(Can {
        id: 1,
        flavour: "ultra-white".into(),
        at: now - 90 * 60,
        rarity: Rarity::Common,
        seed: 0,
    });
    s.levels.set("uid-2", vec![now - 4 * 3600, now - 40 * 60]);
    s.levels.set("uid-3", vec![now - 11 * 3600]);
}

/// Long names in the usual 260 pt sidebar, some sharing or muted: the level sits under the
/// name, so the name keeps the room it has without one.
fn caffeine_names_long(s: &mut App) {
    caffeine_names(s);
    let names = [
        "Tristan_Wild1",
        "Low Cortisol | Es eskaliert",
        "Totalverweigerer Florian",
    ];
    let state = &mut s.server_mut().state;
    for channel in state.channels.iter_mut().chain(state.current.as_mut()) {
        for (member, name) in channel.members.iter_mut().zip(names) {
            member.name = name.into();
        }
    }
    s.server_mut().streaming.streamers.insert(3);
}

fn caffeine_names_light(s: &mut App) {
    caffeine_names(s);
    s.appearance.scheme = settings::ColorScheme::Light;
    s.appearance.light_theme = settings::ThemeName::Ocean;
}

/// Your level has just fallen under the mark: the notice offers to add a can.
fn caffeine_low(s: &mut App) {
    use crate::monster::{Can, Rarity};
    connected(s);
    s.monster.cans.push(Can {
        id: 1,
        flavour: "original".into(),
        at: chrono::Utc::now().timestamp() - 5 * 3600 - 20 * 60,
        rarity: Rarity::Common,
        seed: 0,
    });
    s.caffeine_low = true;
}

fn caffeine_low_light(s: &mut App) {
    caffeine_low(s);
    s.appearance.scheme = settings::ColorScheme::Light;
    s.appearance.light_theme = settings::ThemeName::Ocean;
}

/// Connected with the microphone on, as it was left there.
fn microphone_on(s: &mut App) {
    connected(s);
    s.server_mut().muted = false;
    s.ui.mic_open = Some(super::MicOpen {
        servers: s.active.into_iter().collect(),
        until: Instant::now() + super::MIC_NOTICE * 60,
    });
}

fn microphone_on_light(s: &mut App) {
    microphone_on(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Said something while muted.
fn talking_while_muted(s: &mut App) {
    connected(s);
    s.server_mut().muted = true;
    s.ui.muted_talk = Some(Instant::now() + super::MIC_NOTICE * 60);
}

/// Mara opens a Legendary: her row lights up in its colour and the channel gets the card.
fn monster_unboxed(s: &mut App) {
    unboxed(s, crate::monster::Rarity::Legendary, "Ultra Gold", 487);
}

fn monster_unboxed_rare(s: &mut App) {
    unboxed(s, crate::monster::Rarity::Rare, "Pacific Punch", 212);
}

/// Your own Common, told to the channel once its reveal is over: your row lights up too.
fn monster_unboxed_own(s: &mut App) {
    connected(s);
    chat_talk(s);
    let card = crate::monster::Unboxed {
        rarity: crate::monster::Rarity::Common,
        flavour: "Mango Loco".into(),
        number: 488,
    };
    say(
        s,
        chat::Scope::Channel,
        true,
        "Jan",
        "Lobby",
        &card.announcement(),
        "21:10",
    );
    s.server_mut()
        .unboxed
        .insert(1, crate::monster::Lit::new(card));
}

fn unboxed(s: &mut App, rarity: crate::monster::Rarity, flavour: &str, number: u32) {
    connected(s);
    chat_talk(s);
    let card = crate::monster::Unboxed {
        rarity,
        flavour: flavour.into(),
        number,
    };
    say(
        s,
        chat::Scope::Channel,
        false,
        "Mara",
        "Lobby",
        &card.announcement(),
        "21:09",
    );
    s.server_mut()
        .unboxed
        .insert(2, crate::monster::Lit::new(card));
}

/// Connected, the collection takes the stage beside the channels and chat.
fn monster_connected(s: &mut App) {
    connected(s);
    stocked(s);
}

/// A search narrowing the flavours down.
fn monster_search(s: &mut App) {
    stocked(s);
    s.monster.query = "ultra".into();
    s.sync_fields();
}

/// A search for a drink there is no can of.
fn monster_search_none(s: &mut App) {
    stocked(s);
    s.monster.query = "red bull".into();
    s.sync_fields();
}

/// A search by a name the drink used to have: Top Speed, and the older LH44 can.
fn monster_search_alias(s: &mut App) {
    stocked(s);
    s.monster.query = "lewis hamilton".into();
    s.sync_fields();
}

fn monster_rarities(s: &mut App) {
    use crate::monster::Rarity;
    stocked(s);
    s.monster.selected = Some(can_rolling(Rarity::Mythic));
}

/// A year of someone else's cans: `busy` from 0 (now and then) to 3 (most days), and `seed`
/// so no two people match.
fn sample_cans(seed: u32, busy: u32) -> Vec<crate::monster::Can> {
    use crate::monster::{Can, FLAVOURS, draw};
    let now = chrono::Utc::now().timestamp();
    const DAY: i64 = 86_400;
    let mut cans = Vec::new();
    let mut state = seed;
    for day in (1..364).rev() {
        state = state.wrapping_mul(2_654_435_769).rotate_left(7) ^ day as u32;
        let cans_today = match state % 8 {
            n if n < 5 - busy => 0,
            7 => 2,
            _ => 1,
        };
        for n in 0..cans_today {
            // Some people stick to a few flavours, others try everything.
            let range = 6 + (seed as usize % 4) * 5;
            let flavour = (state as usize / 7 + n) % range.min(FLAVOURS.len() - 1);
            let id = cans.len() as i64 + 1;
            let (rarity, card) = draw(&[seed as u8; 32], FLAVOURS[flavour].id, day, id);
            cans.push(Can {
                id,
                flavour: FLAVOURS[flavour].id.into(),
                at: now - day * DAY,
                rarity,
                seed: card,
            });
        }
    }
    cans
}

/// The collection server the online scenes use. Nothing contacts it: scenes only draw.
const SCENE_SERVER: &str = "https://collection.example.com";

/// The scene server, standing in for the one built into the app.
fn use_scene_server(s: &mut App) {
    s.monster.server = Some(SCENE_SERVER.into());
}

/// Signed in to the collection server as Sam, with the collection the other scenes show.
fn signed_in(s: &mut App) {
    stocked(s);
    use_scene_server(s);
    s.monster.session = Some("scene".into());
    s.monster.session_read = true;
    s.monster.me = Some(scene_me());
}

/// Sam's account, as the server describes it.
fn scene_me() -> crate::monster::api::Me {
    crate::monster::api::Me {
        id: 1,
        name: "Sam".into(),
        needs_name: false,
        email: SCENE_EMAIL.into(),
        hidden: false,
        imported: true,
        identities: Vec::new(),
    }
}

fn monster_signed_in(s: &mut App) {
    signed_in(s);
}

/// Just opened with a kept session: the collection is on its way.
fn monster_loading(s: &mut App) {
    signed_in(s);
    s.monster.cans.clear();
    s.monster.loading = true;
}

/// The same, but the collection couldn't be fetched.
fn monster_unreachable(s: &mut App) {
    monster_loading(s);
    s.monster.loading = false;
    s.monster.notice = Some(crate::monster::Notice::Failed(
        "Can't reach the Flexspeak server. Check your connection.".into(),
    ));
}

/// A can on its way to the server, before its card comes back.
fn monster_adding(s: &mut App) {
    signed_in(s);
    s.monster.adding = true;
}

/// The scene people's cans, by their user id: Robin is 2, Kai 3, and so on.
fn scene_cans(user: i64) -> Vec<crate::monster::Can> {
    let busy = [3, 2, 1, 2, 0];
    let n = (user - 2) as u32;
    sample_cans(11 + n * 37, busy[n as usize % busy.len()])
}

/// You and five others, ranked by the server; their standings counted from their cans.
fn with_people(s: &mut App) {
    use crate::monster::{Person, standing};
    signed_in(s);
    let mut people = vec![Person {
        user: 1,
        name: "Sam".into(),
        you: true,
        standing: standing(&s.monster.cans),
    }];
    for (n, name) in ["Robin", "Kai", "Noor", "Alex", "Mika"]
        .into_iter()
        .enumerate()
    {
        let user = n as i64 + 2;
        people.push(Person {
            user,
            name: name.into(),
            you: false,
            standing: standing(&scene_cans(user)),
        });
    }
    s.monster.people = people;
}

fn monster_leaderboard(s: &mut App) {
    with_people(s);
    s.monster.section = crate::monster::Section::Leaderboard;
}

fn monster_leaderboard_light(s: &mut App) {
    monster_leaderboard(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

fn monster_leaderboard_legendary(s: &mut App) {
    monster_leaderboard(s);
    s.monster.ranking = crate::monster::Ranking::Legendary;
}

fn monster_leaderboard_hidden(s: &mut App) {
    monster_leaderboard(s);
    s.monster.hidden = true;
}

/// Without a collection server, the tab says where to set one.
fn monster_leaderboard_local(s: &mut App) {
    stocked(s);
    s.monster.section = crate::monster::Section::Leaderboard;
}

/// Kai's board, opened from the leaderboard, while it's on its way.
fn monster_person_loading(s: &mut App) {
    with_people(s);
    s.monster.section = crate::monster::Section::Person(3);
    s.monster.visit = Some(crate::monster::Visit {
        user: 3,
        name: "Kai".into(),
        cans: None,
        problem: None,
    });
}

fn monster_person(s: &mut App) {
    monster_person_loading(s);
    if let Some(visit) = &mut s.monster.visit {
        visit.cans = Some(scene_cans(3));
    }
}

/// The address the sign-in scenes type in.
const SCENE_EMAIL: &str = "sam@example.com";
/// A TeamSpeak identity uid of the usual shape, for the sign-in scenes.
const SCENE_UID: &str = "Zk3vQ0pT8mYw1LhNf6RdXc2Ae9s=";

/// Signing in to the scene server, at this step.
fn gated(s: &mut App, gate: crate::monster::Gate) {
    stocked(s);
    use_scene_server(s);
    s.monster.session_read = true;
    s.monster.cans.clear();
    s.monster.gate = Some(gate);
    s.recap = crate::recap::Recap::in_memory();
    s.recap.answer(true);
    s.problem_reports = Some(true);
    s.open_settings(SettingsPage::Account);
}

/// The Monster page while signed out points to the account.
fn monster_signed_out(s: &mut App) {
    gated(s, crate::monster::Gate::Email);
    s.settings_page = None;
}

/// Settings > Account, signed in, with usage data counted and both kinds sent.
fn account_signed_in(s: &mut App) {
    let sync = settings_sync_started(s, 3);
    let copy = s.saved.as_ref().map(|saved| settings_sync_copy(3, saved));
    settings_sync_answer(s, sync, Instant::now(), Ok(copy));
    s.recap = crate::recap::Recap::in_memory();
    s.recap.account(1);
    s.recap.answer(true);
    s.problem_reports = Some(true);
    s.identities.kept = vec![crate::identities::Kept::default()];
}

/// Both turned off, and the usage data deleted while the server couldn't be reached.
fn account_erasing(s: &mut App) {
    account_signed_in(s);
    s.recap.delete();
    s.problem_reports = Some(false);
}

fn account_delete(s: &mut App) {
    account_signed_in(s);
    s.ui.account_delete = true;
}

/// The request is out, and can't be called off.
fn account_deleting(s: &mut App) {
    account_delete(s);
    s.monster.deleting = true;
}

fn account_delete_failed(s: &mut App) {
    account_delete(s);
    s.monster.account_problem =
        Some("Can't reach the Flexspeak server. Check your connection.".into());
}

fn recap_delete(s: &mut App) {
    account_signed_in(s);
    s.ui.recap_delete = true;
}

/// The first launch with usage data and problem reports: nothing starts before the OK.
fn data_notice(s: &mut App) {
    saved(s);
    use_scene_server(s);
    s.recap = crate::recap::Recap::in_memory();
    s.problem_reports = None;
}

/// Another account signed in here, which says OK for itself.
fn data_notice_usage(s: &mut App) {
    data_notice(s);
    s.problem_reports = Some(true);
}

/// A computer where the usage data can't be kept is only told about the reports.
fn data_notice_reports(s: &mut App) {
    data_notice(s);
    s.recap = crate::recap::Recap::default();
}

fn account_sign_in_email(s: &mut App) {
    gated(s, crate::monster::Gate::Email);
    s.ui.monster_email.text = SCENE_EMAIL.into();
}

fn code_step(wrong: bool, tries_left: Option<u32>) -> crate::monster::Gate {
    crate::monster::Gate::Code {
        email: SCENE_EMAIL.into(),
        wrong,
        tries_left,
        resent: false,
    }
}

fn account_sign_in_code(s: &mut App) {
    gated(s, code_step(false, None));
    s.ui.monster_login_code.text = "482913".into();
}

/// The server's answer to a wrong code says how many tries it has left.
fn account_sign_in_code_wrong(s: &mut App) {
    gated(s, code_step(true, Some(4)));
    s.ui.monster_login_code.text = "482913".into();
}

/// A code that has run out, in the server's words.
fn account_sign_in_code_expired(s: &mut App) {
    gated(s, code_step(false, None));
    s.ui.monster_login_code.text = "482913".into();
    s.monster.gate_problem = Some("That code has run out. Send a new one.".into());
}

fn passkey_step(step: crate::monster::PasskeyStep, waiting: bool) -> crate::monster::Gate {
    crate::monster::Gate::Passkey {
        ticket: "scene-ticket".into(),
        step,
        waiting,
    }
}

fn account_sign_in_passkey(s: &mut App) {
    gated(s, passkey_step(crate::monster::PasskeyStep::Create, false));
}

/// The passkey page is open in the browser, and the app asks the server until it's done.
fn account_sign_in_passkey_waiting(s: &mut App) {
    gated(s, passkey_step(crate::monster::PasskeyStep::Create, true));
}

/// After a code, for an account that has a passkey already: it uses that one.
fn account_sign_in_passkey_confirm(s: &mut App) {
    gated(s, passkey_step(crate::monster::PasskeyStep::Confirm, false));
}

/// Signing in with a passkey made before, from the Email step's second button.
fn account_sign_in_passkey_existing(s: &mut App) {
    gated(s, passkey_step(crate::monster::PasskeyStep::SignIn, true));
}

/// Flexspeak's own identity, the one the last step offers.
fn own_identity(linked: bool) -> crate::monster::FoundIdentity {
    crate::monster::FoundIdentity {
        source: crate::monster::OWN_SOURCE,
        name: "Sam".into(),
        uid: SCENE_UID.into(),
        linked,
    }
}

/// Signed in, at the identity step: the session is there, the page not yet.
fn identity_step(s: &mut App, linked: bool) {
    gated(
        s,
        crate::monster::Gate::Identity(vec![own_identity(linked)]),
    );
    s.monster.session = Some("scene".into());
    s.monster.me = Some(scene_me());
    s.monster.found = vec![own_identity(false)];
}

/// Signed in to an account nobody picked a username for.
fn unnamed(s: &mut App) {
    if let Some(me) = &mut s.monster.me {
        me.name = "User 12".into();
        me.needs_name = true;
    }
}

/// A new account, with the nickname to start from.
fn account_sign_in_username(s: &mut App) {
    identity_step(s, false);
    unnamed(s);
    s.monster.gate = Some(crate::monster::Gate::Name { asked: false });
    s.ui.monster_name.text = "Sam".into();
}

fn account_sign_in_username_taken(s: &mut App) {
    account_sign_in_username(s);
    s.monster.gate_problem = Some("Someone else has that username. Try another.".into());
}

/// Another username, asked for from the account.
fn account_username(s: &mut App) {
    account_signed_in(s);
    s.monster.gate = Some(crate::monster::Gate::Name { asked: true });
    s.ui.monster_name.text = "Sam".into();
}

fn account_unnamed(s: &mut App) {
    account_signed_in(s);
    unnamed(s);
}

fn monster_leaderboard_unnamed(s: &mut App) {
    monster_leaderboard(s);
    unnamed(s);
    if let Some(you) = s.monster.people.iter_mut().find(|person| person.you) {
        you.name = "User 12".into();
    }
}

fn account_sign_in_identity(s: &mut App) {
    identity_step(s, false);
}

fn account_sign_in_identity_linked(s: &mut App) {
    identity_step(s, true);
}

fn monster_featuring(s: &mut App, rarity: crate::monster::Rarity) {
    use crate::monster::Notice;
    stocked(s);
    s.monster.selected = Some(can_rolling(rarity));
    s.monster.notice = Some(Notice::Added(rarity));
}

fn monster_common(s: &mut App) {
    monster_featuring(s, crate::monster::Rarity::Common);
}

fn monster_uncommon(s: &mut App) {
    monster_featuring(s, crate::monster::Rarity::Uncommon);
}

fn monster_rare(s: &mut App) {
    monster_featuring(s, crate::monster::Rarity::Rare);
}

fn monster_mythic(s: &mut App) {
    monster_featuring(s, crate::monster::Rarity::Mythic);
}

fn monster_legendary(s: &mut App) {
    monster_featuring(s, crate::monster::Rarity::Legendary);
}

/// A can of `flavour` being opened, from its first moment on. The window's clock carries it on
/// from there, so a film shows all of it and `--at` picks a moment. The line the flavour is of
/// decides how its liquid moves, so there is a scene for each of them.
fn opening_of(s: &mut App, rarity: crate::monster::Rarity, flavour: &str) {
    use crate::monster::{Can, Notice};
    stocked(s);
    let mut can: Can = s.monster.cans.last().unwrap().clone();
    can.id += 1;
    (can.flavour, can.rarity) = (flavour.into(), rarity);
    let identity = can.identity();
    s.monster.cans.push(can);
    s.monster.start_reveal(identity, false);
    s.monster.notice = Some(Notice::Added(rarity));
}

/// The same from one of its later beats on.
fn opening_from(s: &mut App, beat: crate::monster::Beat) {
    while s.monster.reveal.as_ref().is_some_and(|r| r.beat < beat) {
        s.monster.advance_reveal();
    }
}

fn monster_opening_common(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Common, "original");
}

fn monster_opening_uncommon(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Uncommon, "ultra-violet");
}

fn monster_opening_rare(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Rare, "mango-loco");
}

fn monster_opening_mythic(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Mythic, "pacific-punch");
}

fn monster_opening_legendary(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Legendary, "ultra-blue-hawaiian");
}

fn monster_opening_java(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Rare, "java-mean-bean");
}

fn monster_opening_rehab(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Rare, "rehab-peach");
}

fn monster_opening_reserve(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Rare, "reserve-watermelon");
}

fn monster_opening_espresso(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Rare, "espresso-salted-caramel");
}

fn monster_opening_other(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Rare, "other");
}

/// A flavour that is almost black, whose colour still has to be seen in the dark.
fn monster_opening_dark(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Rare, "java-big-black");
}

/// One that is almost white.
fn monster_opening_pale(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Mythic, "ultra-white");
}

/// A card you had before: no drop falls on its lid.
fn monster_opening_again(s: &mut App) {
    monster_opening_rare(s);
    let can = s.monster.cans.last().unwrap();
    let (identity, mut earlier) = (can.identity(), can.clone());
    earlier.id = s.monster.cans[0].id - 1;
    s.monster.cans.insert(0, earlier);
    s.monster.start_reveal(identity, false);
}

/// The cabinet stays dark in a light theme.
fn monster_opening_light_theme(s: &mut App) {
    monster_opening_legendary(s);
    s.appearance.ignore_omarchy = true;
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The mouth has given, and the drink is on its way.
fn monster_opening_opened(s: &mut App) {
    monster_opening_legendary(s);
    opening_from(s, crate::monster::Beat::Burst);
}

/// The same openings to watch in a window, which is there two seconds before the can comes.
fn monster_opening_live_common(s: &mut App) {
    monster_opening_common(s);
    s.monster.hold_reveal(2.0);
}

fn monster_opening_live_rare(s: &mut App) {
    monster_opening_rare(s);
    s.monster.hold_reveal(2.0);
}

fn monster_opening_live_legendary(s: &mut App) {
    monster_opening_legendary(s);
    s.monster.hold_reveal(2.0);
}

/// The card is out, still under its drink.
fn monster_opening_card(s: &mut App) {
    monster_opening_legendary(s);
    opening_from(s, crate::monster::Beat::Card);
}

/// The pointer resting on the newest card in the grid.
fn monster_can_hover(s: &mut App) {
    use crate::monster::Rarity;
    stocked(s);
    s.monster.selected = Some(can_rolling(Rarity::Common));
    s.ui.can_hover = Some(format!("card-{}", can_rolling(Rarity::Legendary)));
}

/// The large can dragged round and tipped forward, to look into its lid.
fn monster_can_lid(s: &mut App) {
    stocked(s);
    s.ui.can_spin = super::can3d::Spin::posed(-0.5, 0.95);
}

/// And tipped back, to look under it.
fn monster_can_base(s: &mut App) {
    stocked(s);
    s.ui.can_spin = super::can3d::Spin::posed(2.4, -0.7);
}

fn monster_flavours(s: &mut App) {
    stocked(s);
    s.monster.section = crate::monster::Section::Flavours;
}

fn monster_flavours_empty(s: &mut App) {
    monster_empty(s);
    s.monster.section = crate::monster::Section::Flavours;
}

fn monster_flavour(s: &mut App) {
    use crate::monster::{Section, flavour_by_id};
    stocked(s);
    let (gold, _) = flavour_by_id("ultra-gold").unwrap();
    s.monster.section = Section::Flavour(gold);
}

/// A flavour sold under other names, which its "i" lists.
fn monster_flavour_aka(s: &mut App) {
    use crate::monster::{Section, flavour_by_id};
    stocked(s);
    let (top_speed, _) = flavour_by_id("lewis-hamilton").unwrap();
    s.monster.section = Section::Flavour(top_speed);
}

/// A flavour with no cans yet; the scene's cans leave out the catch-all.
fn monster_flavour_new(s: &mut App) {
    use crate::monster::{FLAVOURS, Section};
    stocked(s);
    s.monster.section = Section::Flavour(FLAVOURS.len() - 1);
}

/// Hide system clients turned off: the server's query login sits in the Lobby. With it on,
/// as by default, the connection leaves them out and the tree reads as `connected`.
fn connected_system_clients(s: &mut App) {
    connected(s);
    s.hide_system_clients
        .store(false, std::sync::atomic::Ordering::Relaxed);
    let admin = client::Member {
        system: true,
        can_move: None,
        can_kick_channel: None,
        can_kick_server: None,
        can_ban: None,
        server_groups: vec![2],
        ..member(9, "serveradmin", false, false)
    };
    let state = &mut s.server_mut().state;
    state.channels[0].members.insert(2, admin);
    state.current = Some(state.channels[0].clone());
}

fn settings_page(s: &mut App) {
    settings_at(s, SettingsPage::Server);
}

fn settings_at(s: &mut App, page: SettingsPage) {
    saved(s);
    s.settings_path = Some("/Users/jan/Library/Application Support/Flexspeak/settings.json".into());
    s.log_folder = Some("/Users/jan/Library/Application Support/Flexspeak/logs".into());
    s.open_settings(page);
}

/// Searching for a theme by name, with the long theme list further down the page.
fn settings_more_themes(s: &mut App) {
    settings_appearance(s);
    s.settings_path = Some("/home/jan/.config/flexspeak/settings.json".into());
    s.settings_query = "mocha".into();
}

/// Settings › Sounds: one pack for all of them, and a switch for each group.
fn settings_sounds(s: &mut App) {
    connected(s);
    s.settings_page = Some(SettingsPage::Sounds);
}

/// Settings › General: the tray icon and running setup again.
fn settings_general(s: &mut App) {
    settings_at(s, SettingsPage::General);
}

/// Ten hours of a busy server, running past midnight.
fn server_log(s: &mut App) {
    connected(s);
    s.chat_options.hidden = true;
    server_log_lines(s);
}

fn server_log_lines(s: &mut App) {
    use crate::server_log::Tone;
    use chrono::{Duration, NaiveDate};
    let start = NaiveDate::from_ymd_opt(2026, 11, 8)
        .unwrap()
        .and_hms_opt(14, 16, 0)
        .unwrap();
    let people = ["Mara", "Theo", "Ines", "Lukas", "Priya with a long name"];
    let happenings = [
        (Tone::Arrived, "connected"),
        (Tone::Moved, "joined Raid night"),
        (Tone::Stream, "started sharing"),
        (Tone::Moved, "was moved to Lobby"),
        (Tone::Stream, "stopped sharing"),
        (Tone::Left, "lost connection"),
        (Tone::Arrived, "connected"),
        (Tone::Left, "disconnected"),
    ];
    let log = &mut s.server_mut().log;
    log.add_at(start, Tone::Arrived, "", "Connected");
    for index in 0..240 {
        let (tone, action) = happenings[index % happenings.len()];
        let at = start + Duration::minutes(index as i64 * 5 / 2 + 2);
        log.add_at(at, tone, people[index * 3 % people.len()], action);
    }
}

/// The log dragged up to take more of the sidebar.
fn server_log_tall(s: &mut App) {
    server_log(s);
    s.log_pane.height = 300;
}

/// The log folded down to its heading, giving the channels the sidebar.
fn server_log_folded(s: &mut App) {
    server_log(s);
    s.log_pane.collapsed = true;
}

fn server_log_search(s: &mut App) {
    server_log(s);
    s.server_mut().log.searching = true;
    s.server_mut().log.set_query("raid".into());
    s.sync_fields();
}

fn server_log_people(s: &mut App) {
    server_log(s);
    s.server_mut().log.searching = true;
    s.ui.log_people = true;
}

fn server_log_person(s: &mut App) {
    server_log(s);
    s.server_mut().log.searching = true;
    s.server_mut().log.set_person(Some("Mara".into()));
}

fn server_log_none(s: &mut App) {
    server_log(s);
    s.server_mut().log.searching = true;
    s.server_mut().log.set_query("zzz".into());
    s.sync_fields();
}

/// The Soft pack chosen, with the pack menu open.
fn settings_sounds_pack(s: &mut App) {
    settings_sounds(s);
    s.sounds.pack = crate::sounds::Pack::Soft;
    s.ui.open = Some("sound-pack");
}

/// A group opened to its sounds with one of them off, and another group switched off whole.
fn settings_sounds_open(s: &mut App) {
    use crate::sounds::{Group, Sound};
    settings_sounds(s);
    s.ui.sound_groups.insert(Group::Streams);
    s.sounds.set_sound(Sound::ViewerLeft, false);
    s.sounds.set_group(Group::Channel, false);
}

/// Searching for one sound lists it while its group is still closed.
fn settings_sounds_search(s: &mut App) {
    settings_sounds(s);
    s.settings_query = "whisper".into();
}

/// On a computer without TeamSpeak, with the pack menu open.
fn settings_sounds_no_teamspeak(s: &mut App) {
    settings_sounds(s);
    s.sound_bank = crate::sounds::Bank::default();
    s.ui.open = Some("sound-pack");
}

/// On an Omarchy desktop, following its Nord theme.
fn settings_omarchy(s: &mut App) {
    settings_appearance(s);
    s.settings_path = Some("/home/jan/.config/flexspeak/settings.json".into());
    let nord = s.theme_library.find("omarchy-nord").and_then(|t| t.dark);
    s.omarchy = nord.map(|colors| crate::omarchy::Current {
        name: "Nord".into(),
        dark: true,
        colors,
    });
}

fn settings_appearance(s: &mut App) {
    settings_at(s, SettingsPage::Appearance);
}

fn settings_audio(s: &mut App) {
    settings_at(s, SettingsPage::Audio);
}

/// Voices evened out.
fn settings_audio_even_out(s: &mut App) {
    settings_at(s, SettingsPage::Audio);
    s.even_out_voices = true;
}

/// The chosen microphone isn't plugged in: it stays chosen, and says so.
fn settings_audio_unplugged(s: &mut App) {
    settings_at(s, SettingsPage::Audio);
    s.input = Some(crate::audio::DeviceChoice {
        id: "unplugged".into(),
        name: "Yeti Stereo Microphone".into(),
    });
}

/// Someone's volume while voices are evened out: they can be left out of it.
fn member_volume_even_out(s: &mut App) {
    member_volume(s);
    s.even_out_voices = true;
}

/// A music bot left out of evening out.
fn member_volume_left_out(s: &mut App) {
    member_volume_even_out(s);
    s.user_audio.get_mut("uid-3").unwrap().even_out = false;
}

/// Push to talk chosen: its key is set right there, under the mode.
fn settings_audio_ptt(s: &mut App) {
    settings_at(s, SettingsPage::Audio);
    s.transmission.mode = crate::transmission::Mode::PushToTalk;
}

/// Its key being recorded; on Windows a mouse button will do as well.
fn settings_audio_ptt_recording(s: &mut App) {
    settings_audio_ptt(s);
    let _ = s.update(crate::Message::RecordShortcut(
        crate::shortcuts::Binding::PushToTalk,
    ));
    s.sync_fields();
}

/// The microphone goes back to how it was left on each server.
fn settings_audio_as_left(s: &mut App) {
    settings_at(s, SettingsPage::Audio);
    s.mic_start = settings::MicStart::AsLeft;
    s.muted_notice = false;
}

/// An emptied nickname, committed: the reason shows under the field.
fn settings_nickname_empty(s: &mut App) {
    settings_page(s);
    let _ = s.update(crate::Message::Nickname(String::new()));
    let _ = s.update(crate::Message::CommitNickname);
    s.sync_fields();
}

/// Settings > Streaming with both options on.
fn settings_streaming(s: &mut App) {
    settings_at(s, SettingsPage::Streaming);
    s.stream_options = crate::settings::Streaming {
        hardware_av1: true,
        fast_capture: true,
    };
}

/// Streams evened out and lowered for voices, under Watching.
fn settings_streaming_even_out(s: &mut App) {
    settings_streaming(s);
    s.even_out_streams = true;
    s.home.streaming.surfaces.set_lower(true);
}

fn settings_streaming_even_out_light(s: &mut App) {
    settings_streaming_even_out(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Adding a server, from the home card's + or Settings.
fn settings_auto_connect(s: &mut App) {
    settings_page(s);
    // A capture must never really connect.
    s.auto_connect_checked = true;
    s.servers[0].auto_connect = true;
}

/// A saved server with a channel to join on connecting, named under its address.
fn settings_default_channel(s: &mut App) {
    settings_auto_connect(s);
    s.servers[0].default_channel = Some(settings::DefaultChannel {
        id: 3,
        name: "Raid night".into(),
    });
}

fn server_add(s: &mut App) {
    settings_page(s);
    let _ = s.update(crate::Message::AddServer);
    let _ = s.update(crate::Message::ServerAddress("eu.voicehub.net".into()));
    let _ = s.update(crate::Message::ServerName("Voice Hub EU".into()));
    s.sync_fields();
}

/// Add Server from Home: saving connects too.
fn server_add_connect(s: &mut App) {
    home(s);
    let _ = s.update(crate::Message::AddServer);
    let _ = s.update(crate::Message::ServerAddress("eu.voicehub.net".into()));
    s.sync_fields();
}

fn server_edit(s: &mut App) {
    settings_page(s);
    let _ = s.update(crate::Message::EditServer(1));
    s.sync_fields();
}

/// Edit Server for one you are on, with a name of your own over the one it has: how it looks here
/// can change, the rest waits until you leave.
fn server_edit_connected(s: &mut App) {
    channel_tree_large(s);
    s.servers = vec![
        settings::Server::new("ts.zirkumflex.io"),
        settings::Server {
            name: "Roleplay".into(),
            own_name: "LiveYourLife".into(),
            icon: "ab.png".into(),
            ..settings::Server::new("ts.lyl.gg")
        },
    ];
    let _ = s.update(crate::Message::EditServer(1));
    s.sync_fields();
}

/// Three identities brought over from TeamSpeak, the first server connecting with one of them.
fn identities(s: &mut App) {
    let kept = |id: &str, name: &str, uid: &str, level| crate::identities::Kept {
        id: id.repeat(40),
        name: name.into(),
        uid: uid.into(),
        level,
    };
    s.identities.teamspeak = vec!["settings.db".into()];
    s.identities.kept = vec![
        kept("a", "Default", "q0Fz7mGQyV1oBk2sW8xTnLrHd4E=", 29),
        kept("b", "Raid Night", "Zt3pXc9LhUuK5wSaRj0vMyNbQe8=", 24),
        kept("c", "Work", "8mVdYqT1gJkCfPz6oXrIw2LsHbA=", 21),
    ];
    s.servers[0].identity = "a".repeat(40);
}

/// Edit Server with identities to choose from, one of them chosen.
fn server_edit_identity(s: &mut App) {
    settings_page(s);
    identities(s);
    let _ = s.update(crate::Message::EditServer(0));
    s.sync_fields();
}

/// Edit Server for one where you go by another name than usual.
fn server_edit_nickname(s: &mut App) {
    server_edit_identity(s);
    let _ = s.update(crate::Message::ServerNickname("Jan Petersen".into()));
    s.sync_fields();
}

/// The saved servers in Settings, one with a nickname and an identity of its own.
fn settings_server_nickname(s: &mut App) {
    settings_page(s);
    identities(s);
    s.servers[0].nickname = "Jan Petersen".into();
}

/// The same server on the home screen, whose heading says who you are on the others.
fn home_server_nickname(s: &mut App) {
    home(s);
    s.servers[1].nickname = "Jan Petersen".into();
}

/// The same with the list open.
fn server_edit_identities(s: &mut App) {
    server_edit_identity(s);
    s.ui.open = Some("server-identity");
}

/// Add Server on a computer that has TeamSpeak, before anything was imported.
fn server_add_import(s: &mut App) {
    settings_page(s);
    s.identities.teamspeak = vec!["settings.db".into()];
    let _ = s.update(crate::Message::AddServer);
    s.sync_fields();
}

/// Settings > Server right after importing.
fn settings_identities(s: &mut App) {
    settings_page(s);
    identities(s);
    s.identities.note = Some(Ok("3 identities added.".into()));
}

fn settings_identities_light(s: &mut App) {
    settings_identities(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// An import that found nothing.
fn settings_identities_none(s: &mut App) {
    settings_page(s);
    s.identities.teamspeak = vec!["settings.db".into()];
    s.identities.note = Some(Err("TeamSpeak has no identity on this computer.".into()));
}

/// Setup's Server step after using TeamSpeak's settings, its identities among them.
fn setup_identity(s: &mut App) {
    setup_ts6_server(s);
    s.servers.push(settings::Server::default());
    identities(s);
    s.servers.clear();
    s.setup_identity = Some((None, "a".repeat(40)));
}

/// The same where only TeamSpeak 3 is found, so there was nothing else to carry over.
fn setup_identity_import(s: &mut App) {
    setup(s);
    s.identities.teamspeak = vec!["settings.db".into()];
}

/// Identities opened from the account: one linked at sign-in, the rest brought over since.
fn account_identities(s: &mut App) {
    identity_step(s, true);
    let brought = |name: &str, uid: &str| crate::monster::FoundIdentity {
        source: crate::monster::TEAMSPEAK_SOURCE,
        name: name.into(),
        uid: uid.into(),
        linked: false,
    };
    s.monster.gate = Some(crate::monster::Gate::Identity(vec![
        own_identity(true),
        brought("Default", "q0Fz7mGQyV1oBk2sW8xTnLrHd4E="),
        brought("Raid Night", "Zt3pXc9LhUuK5wSaRj0vMyNbQe8="),
    ]));
    s.monster.identities_asked = true;
}

/// Remove pressed once in Edit Server: the second press removes the server.
fn server_edit_remove(s: &mut App) {
    server_edit(s);
    let _ = s.update(crate::Message::RemoveServer);
}

/// Connecting to the second server: the others wait for it.
fn home_connecting(s: &mut App) {
    home(s);
    let id = add_session(s, "Friday Squad", "voice.friday.gg:9988");
    s.activate(Some(id));
    s.server_mut().status = "Connecting to voice.friday.gg:9988…".into();
}

/// Signed in before the internet was up: the server set to connect at sign-in keeps trying.
fn home_connecting_waiting(s: &mut App) {
    home_connecting(s);
    s.server_mut().outage = Some(crate::Outage {
        cause: client::Cause::Lookup,
        next_try: Instant::now() + Duration::from_millis(4_500),
    });
}

/// The microphone menu open inside the window: it draws above the panel.
fn settings_picker(s: &mut App) {
    settings_audio(s);
    s.ui.open = Some("input-device");
}

fn settings_shortcuts_recording(s: &mut App) {
    settings_shortcuts(s);
    let _ = s.update(crate::Message::RecordShortcut(
        crate::shortcuts::Binding::Deafen,
    ));
    s.sync_fields();
}

fn settings_shortcuts(s: &mut App) {
    settings_at(s, SettingsPage::Shortcuts);
    s.keybind_draft.toggle_mute = "Ctrl+Shift+M".into();
    s.keybind_draft.toggle_deafen = "Ctrl+Shift+D".into();
    // A Flexspeak running meanwhile holds the ones in the settings file.
    s.taken_shortcuts.clear();
    s.sync_fields();
}

/// Keys that are named by what this computer's keyboard layout types with them: on a German one
/// `#` and `Ctrl+^`. The one just pressed for deafen can't be a shortcut.
fn settings_shortcuts_layout(s: &mut App) {
    settings_shortcuts_recording(s);
    s.keybinds.toggle_mute = "Slash".into();
    s.keybinds.push_to_talk = "Ctrl+Backslash".into();
    s.keybind_draft = s.keybinds.clone();
    let unusable = crate::shortcuts::Recorded::Unusable;
    let _ = s.update(crate::Message::Recorded(unusable));
}

/// Mute cleared, and another app holding the deafen shortcut.
fn settings_shortcuts_taken(s: &mut App) {
    settings_shortcuts(s);
    s.keybind_draft.toggle_mute.clear();
    s.taken_shortcuts = vec![crate::shortcuts::Binding::Deafen];
    s.sync_fields();
}

/// Shortcuts that also work while Shift, Ctrl or Alt is held: `#` on a German keyboard.
fn settings_shortcuts_extra(s: &mut App) {
    settings_shortcuts(s);
    s.keybind_draft.toggle_mute = "Slash".into();
    s.keybind_draft.extra_modifiers = true;
}

/// The same with a number pad digit, which Shift makes another key on Windows.
fn settings_shortcuts_extra_pad(s: &mut App) {
    settings_shortcuts_extra(s);
    s.keybind_draft.toggle_mute = "Numpad0".into();
}

/// A mix of answers, to show the same live status outside setup.
fn settings_permissions(s: &mut App) {
    settings_at(s, SettingsPage::Permissions);
    s.permissions.status = [Status::Granted, Status::Denied, Status::NotDetermined];
}

fn settings_file(s: &mut App) {
    settings_at(s, SettingsPage::General);
    s.settings_message = Some("Settings reloaded".into());
}

/// A query that finds rows in several categories, listed in the categories' place.
fn settings_search(s: &mut App) {
    settings_at(s, SettingsPage::Server);
    s.settings_query = "mic".into();
    s.sync_fields();
}

/// Settings searched for the notification-area icon's switch (Windows and macOS only).
fn settings_tray(s: &mut App) {
    settings_at(s, SettingsPage::Appearance);
    s.settings_query = "tray".into();
    s.sync_fields();
}

fn settings_empty_search(s: &mut App) {
    settings_at(s, SettingsPage::Server);
    s.settings_query = "bluetooth".into();
    s.sync_fields();
}

/// A search result just opened: its category, with the row it names marked.
fn settings_search_opened(s: &mut App) {
    settings_at(s, SettingsPage::Audio);
    s.ui.settings_target = Some(("row-processing-noise-suppression".into(), 1));
}

/// The arrow keys have moved down the results.
fn settings_search_picked(s: &mut App) {
    settings_search(s);
    s.ui.settings_pick = 2;
}

/// Settings over the connected server, with the server fields locked.
fn settings_connected(s: &mut App) {
    connected(s);
    s.settings_path = Some("/Users/jan/Library/Application Support/Flexspeak/settings.json".into());
    s.open_settings(SettingsPage::Server);
}

fn settings_light(s: &mut App) {
    settings_audio(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Different themes for light and dark, in dark.
fn themes(s: &mut App) {
    settings_appearance(s);
    s.appearance.light_theme = settings::ThemeName::Grove;
    s.appearance.dark_theme = settings::ThemeName::Ember;
}

fn connected_light(s: &mut App) {
    connected(s);
    s.appearance.scheme = settings::ColorScheme::Light;
    s.appearance.light_theme = settings::ThemeName::Ocean;
}

/// Settings > Appearance > Interface Size at 125%: the whole window drawn a quarter larger.
fn interface_size_large(s: &mut App) {
    member_states(s);
    s.interface_size = 125;
}

/// Settings opened at Interface Size, with 125% chosen.
fn settings_interface_size(s: &mut App) {
    settings_at(s, SettingsPage::Appearance);
    s.interface_size = 125;
}

/// Settings with every microphone effect on and voice activation chosen.
fn audio_processing_page(s: &mut App) {
    settings_at(s, SettingsPage::Audio);
    s.audio_processing = audio_processing::Settings {
        noise_suppression: true,
        suppression_level: audio_processing::SuppressionLevel::High,
        automatic_gain: true,
        echo_cancellation: true,
        typing_suppression: true,
    };
    s.transmission = transmission::Settings {
        mode: transmission::Mode::VoiceActivation,
        voice_threshold_db: -45,
        ..transmission::Settings::default()
    };
}

/// Standard noise suppression, which has a level of its own.
fn audio_processing_standard(s: &mut App) {
    audio_processing_page(s);
    s.audio_processing.typing_suppression = false;
}

/// Settings with push-to-talk chosen and its key set.
fn push_to_talk_page(s: &mut App) {
    settings_at(s, SettingsPage::Audio);
    s.transmission = transmission::Settings {
        mode: transmission::Mode::PushToTalk,
        ptt_release_ms: 200,
        ..transmission::Settings::default()
    };
    s.keybinds.push_to_talk = "Ctrl+Shift+Space".into();
    s.keybind_draft.push_to_talk = "Ctrl+Shift+Space".into();
    s.sync_fields();
}

/// Connected in push-to-talk with the key up: the voice panel waits instead of lighting up.
fn push_to_talk_connected(s: &mut App) {
    connected(s);
    s.transmission = transmission::Settings {
        mode: transmission::Mode::PushToTalk,
        ..transmission::Settings::default()
    };
    s.server_mut().transmitting = false;
    s.server_mut().talking = [2].into();
}

/// The list TeamSpeak 3 exported (tests/fixtures), as imported.
fn exported_whisper_list() -> crate::whisper::List {
    crate::ts3_import::parse_file(include_bytes!("../../tests/fixtures/POL20THW.whisperlist"))
        .remove(0)
        .list
}

fn whisper_lists() -> crate::whisper::Settings {
    use crate::whisper::{Entry, Group, GroupKind, List, Scope, Whom};
    let person = |id: u16, name: &str| Entry::Client {
        uid: format!("uid-{id}"),
        name: name.into(),
    };
    crate::whisper::Settings {
        lists: vec![
            List {
                key: "Ctrl+Shift+1".into(),
                ..exported_whisper_list()
            },
            List {
                server: "ts.zirkumflex.io".into(),
                key: "Ctrl+Shift+2".into(),
                to: Whom::Listed(vec![
                    person(12, "Mara"),
                    person(13, "Theo"),
                    person(14, "Ines"),
                ]),
                ..List::new("raid".into(), "Raid leads".into())
            },
            List {
                server: "ts.zirkumflex.io".into(),
                toggle: true,
                to: Whom::Group(Group {
                    kind: GroupKind::ServerGroup,
                    id: 12,
                    scope: Scope::Everywhere,
                }),
                ..List::new("officers".into(), "Officers".into())
            },
        ],
        reply_key: "Ctrl+Shift+R".into(),
        ..Default::default()
    }
}

fn settings_whisper_empty(s: &mut App) {
    settings_at(s, SettingsPage::Whisper);
}

fn settings_whisper(s: &mut App) {
    settings_at(s, SettingsPage::Whisper);
    s.whisper = whisper_lists();
}

/// A server whose channels the exported list names, with people in them.
fn connected_altis(s: &mut App) {
    connected(s);
    s.whisper = whisper_lists();
    let channel = |id: u64, parent: u64, depth: usize, name: &str, members: Vec<client::Member>| {
        client::Channel {
            id,
            parent,
            depth,
            name: name.into(),
            members,
            members_visible: true,
            join_access: client::JoinAccess::Allowed,
            ..client::Channel::default()
        }
    };
    let lobby = channel(
        1,
        0,
        0,
        "Lobby",
        vec![
            member(1, "Jan", true, false),
            member(15, "Lena", false, false),
        ],
    );
    s.server_mut().state.channels = vec![
        lobby.clone(),
        channel(20, 0, 0, "[cspacer42]Polizeistreifen - ALTIS", Vec::new()),
        channel(
            21,
            20,
            1,
            "Leitstelle - Altis",
            vec![
                member(12, "Mara", false, false),
                member(13, "Theo", false, false),
            ],
        ),
        channel(
            22,
            20,
            1,
            "Streife 1",
            vec![member(16, "Kai", false, false)],
        ),
        channel(30, 0, 0, "[cspacer46]THW Einsatz", Vec::new()),
        channel(
            31,
            30,
            1,
            "Einsatzleitung - ALTIS",
            vec![member(14, "Ines", false, false)],
        ),
        channel(40, 0, 0, "AFK", Vec::new()),
    ];
    s.server_mut().state.current = Some(lobby);
    s.server_mut().talking = [1].into();
    s.server_mut().state.server_groups = vec![client::Group {
        id: 12,
        name: "Officers".into(),
        icon: 0,
        fixed: false,
    }];
    for channel in &mut s.server_mut().state.channels {
        for member in &mut channel.members {
            if matches!(member.id, 12 | 14 | 15) {
                member.server_groups.push(12);
            }
        }
    }
}

/// Editing the imported list on the server it is for: both channels are found.
fn settings_whisper_edit(s: &mut App) {
    connected_altis(s);
    s.open_settings(SettingsPage::Whisper);
    let _ = s.update(crate::Message::Whisper(crate::whisper_app::Msg::Edit(0)));
    s.sync_fields();
}

fn settings_whisper_new(s: &mut App) {
    connected_altis(s);
    s.open_settings(SettingsPage::Whisper);
    let _ = s.update(crate::Message::Whisper(crate::whisper_app::Msg::Edit(1)));
    s.sync_fields();
}

fn settings_whisper_group(s: &mut App) {
    connected_altis(s);
    s.open_settings(SettingsPage::Whisper);
    let _ = s.update(crate::Message::Whisper(crate::whisper_app::Msg::Edit(2)));
    s.sync_fields();
}

/// The exported list, and lists TeamSpeak 3's settings had.
fn settings_whisper_import(s: &mut App) {
    use crate::whisper::{Entry, List, Whom};
    settings_at(s, SettingsPage::Whisper);
    let found = |list: List, unmapped: Option<&str>| crate::whisper_app::Candidate {
        found: crate::ts3_import::Found {
            list,
            server_uid: String::new(),
            server_name: String::new(),
            unmapped_key: unmapped.map(str::to_owned),
        },
        picked: true,
    };
    s.whisper_import = Some(crate::whisper_app::Import {
        found: vec![
            found(exported_whisper_list(), None),
            found(
                List {
                    server: "ts.zirkumflex.io".into(),
                    key: "F5".into(),
                    to: Whom::Listed(vec![
                        Entry::Client {
                            uid: "uid-12".into(),
                            name: "Mara".into(),
                        },
                        Entry::Client {
                            uid: "uid-13".into(),
                            name: "Theo".into(),
                        },
                    ]),
                    ..List::new("leads".into(), "Raid leads".into())
                },
                None,
            ),
            found(
                List {
                    to: Whom::Listed(vec![Entry::Channel {
                        path: "Ops/Briefing".into(),
                        subchannels: true,
                    }]),
                    ..List::new("briefing".into(), "Briefing".into())
                },
                Some("Mouse:4"),
            ),
        ],
        error: None,
    });
}

fn settings_whisper_import_empty(s: &mut App) {
    settings_at(s, SettingsPage::Whisper);
    s.whisper_import = Some(crate::whisper_app::Import::default());
}

/// Holding the exported list's key: both its channels hear you.
fn connected_whispering(s: &mut App) {
    connected_altis(s);
    s.start_whisper(WhisperKey::List(0), true);
}

/// Whispering to a group, started with one press of its key: Stop ends it too.
fn connected_whisper_toggled(s: &mut App) {
    connected_altis(s);
    s.start_whisper(WhisperKey::List(2), false);
}

/// Everyone on the list is away, so what you say goes nowhere.
fn connected_whisper_nobody(s: &mut App) {
    connected_altis(s);
    for channel in &mut s.server_mut().state.channels {
        channel.members.retain(|member| member.is_self);
    }
    s.start_whisper(WhisperKey::List(1), true);
}

/// Your microphone is off, which a whisper doesn't change.
fn connected_whisper_muted(s: &mut App) {
    connected_altis(s);
    s.server_mut().muted = true;
    s.start_whisper(WhisperKey::List(1), false);
}

/// A whisper on one server while another is on screen.
fn connected_whisper_elsewhere(s: &mut App) {
    servers_rail(s);
    s.whisper = whisper_lists();
    let raid = s.rail_sessions().nth(1).expect("raid").id;
    let channels = s.server().state.channels.clone();
    let session = s.session_mut(raid).expect("raid");
    session.muted = false;
    session.state.channels = channels;
    let address = session.address.clone();
    let list = &mut s.whisper.lists[1];
    list.server = address;
    list.to = crate::whisper::Whom::Group(crate::whisper::Group {
        kind: crate::whisper::GroupKind::Everyone,
        id: 0,
        scope: crate::whisper::Scope::Everywhere,
    });
    s.start_whisper(WhisperKey::List(1), true);
}

/// Someone is whispering to you.
fn whispered(s: &mut App) {
    connected_altis(s);
    let here = s.active.expect("connected");
    s.whispered(here, [14].into(), Some(14));
    s.server_mut().talking = [14].into();
}

fn member_menu_whisper(s: &mut App) {
    connected_altis(s);
    s.ui.member_menu = Some((15, rune::PointerPress { x: 150.0, y: 120.0 }));
    s.ui.whisper_menu = true;
}

fn member_menu(s: &mut App) {
    connected(s);
    s.ui.member_menu = Some((2, rune::PointerPress { x: 150.0, y: 200.0 }));
}

/// The person is picked to have their streams joined by themselves.
fn member_menu_auto_join(s: &mut App) {
    member_menu(s);
    s.auto_watch.insert("uid-2".into());
}

fn mark(s: &mut App, uid: &str, name: &str, standing: crate::contacts::Standing) {
    s.contacts.on = true;
    s.contacts.people.insert(
        uid.into(),
        crate::contacts::Contact {
            standing,
            name: name.into(),
        },
    );
    if standing == crate::contacts::Standing::Blocked {
        s.user_audio.entry(uid.into()).or_default().muted = true;
    }
}

/// Mara is a friend and Theo is blocked, which mutes him.
fn contacts_tree(s: &mut App) {
    use crate::contacts::Standing;
    connected(s);
    mark(s, "uid-2", "Mara", Standing::Friend);
    mark(s, "uid-3", "Theo", Standing::Blocked);
}

/// Their names in the chat are in the same colours.
fn contacts_chat(s: &mut App) {
    contacts_tree(s);
    chat_talk(s);
}

/// In a theme whose own red is a green.
fn contacts_tree_hackerman(s: &mut App) {
    contacts_tree(s);
    hackerman(s);
}

fn settings_contacts_hackerman(s: &mut App) {
    settings_contacts(s);
    hackerman(s);
}

fn hackerman(s: &mut App) {
    let theme = s.theme_library.find("omarchy-hackerman");
    s.omarchy = theme
        .and_then(|t| t.dark)
        .map(|colors| crate::omarchy::Current {
            name: "Hackerman".into(),
            dark: true,
            colors,
        });
}

fn contacts_tree_light(s: &mut App) {
    contacts_tree(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

fn member_menu_friend(s: &mut App) {
    contacts_tree(s);
    s.ui.member_menu = Some((2, rune::PointerPress { x: 150.0, y: 200.0 }));
}

fn member_menu_blocked(s: &mut App) {
    contacts_tree(s);
    s.ui.member_menu = Some((3, rune::PointerPress { x: 150.0, y: 220.0 }));
}

fn settings_contacts_off(s: &mut App) {
    settings_at(s, SettingsPage::Server);
    s.identities.teamspeak = vec!["TS3Client/settings.db".into()];
    s.ui.settings_target = Some(("contacts-title".into(), 1));
}

fn settings_contacts(s: &mut App) {
    use crate::contacts::Standing;
    settings_contacts_off(s);
    mark(s, "uid-2", "Mara", Standing::Friend);
    mark(s, "uid-3", "Theo", Standing::Blocked);
    mark(s, "uid-4", "Ines", Standing::Blocked);
    s.user_audio.remove("uid-4");
    s.contacts_note = Some(Ok("1 friend and 2 blocked people added.".into()));
}

fn settings_contacts_many(s: &mut App) {
    settings_contacts(s);
    s.contacts_note = None;
    for n in 0..20 {
        mark(
            s,
            &format!("uid-more-{n}"),
            &format!("Squad member {}", n + 1),
            crate::contacts::Standing::Friend,
        );
    }
}

fn settings_contacts_import(s: &mut App) {
    use crate::contacts::{Found, Import, Standing};
    settings_contacts_off(s);
    let found = |name: &str, standing| Found {
        uids: [name.to_owned()].into(),
        name: name.into(),
        standing,
        muted: standing == Standing::Blocked,
    };
    s.contacts.people.insert(
        "Raid Leader".into(),
        crate::contacts::Contact {
            standing: Standing::Friend,
            name: "Raid Leader".into(),
        },
    );
    let found = vec![
        found("Mara", Standing::Friend),
        found("Low Cortisol | Idle", Standing::Friend),
        found("Theo", Standing::Blocked),
        found("Raid Leader", Standing::Blocked),
    ];
    s.contacts_import = Some(Import::new(found, &s.contacts));
}

fn settings_contacts_import_light(s: &mut App) {
    settings_contacts_import(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The sounds they come and go with, listed only while they are marked.
fn settings_contacts_sounds(s: &mut App) {
    settings_sounds(s);
    s.contacts.on = true;
    s.ui.sound_groups.insert(crate::sounds::Group::Contacts);
}

/// Setup on a computer with TeamSpeak 3 alone.
fn setup_ts3_offer(s: &mut App) {
    setup_ts6_offer(s);
    s.ts6_path = None;
    s.identities.teamspeak = vec!["TS3Client/settings.db".into()];
}

fn setup_ts3_done(s: &mut App) {
    setup_ts3_offer(s);
    s.identities.note = Some(Ok("1 identity added.".into()));
    s.contacts_note = Some(Ok("2 friends added.".into()));
}

fn member_menu_restricted(s: &mut App) {
    connected(s);
    s.ui.member_menu = Some((3, rune::PointerPress { x: 150.0, y: 220.0 }));
}

/// What the people who run a server do with someone, a step away from the menu itself.
fn member_menu_manage(s: &mut App) {
    member_menu(s);
    s.ui.manage_menu = true;
}

/// The menu's quiet glyphs on a light palette.
fn member_menu_light(s: &mut App) {
    member_menu_manage(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Someone muted, at a volume of their own and always watched: the menu says so.
fn member_menu_changed(s: &mut App) {
    member_menu_auto_join(s);
    s.user_audio.insert(
        "uid-2".into(),
        settings::UserAudio {
            volume_percent: 65,
            muted: true,
            ..settings::UserAudio::default()
        },
    );
}

/// The menu on your own name.
fn member_menu_self(s: &mut App) {
    connected(s);
    s.ui.member_menu = Some((1, rune::PointerPress { x: 150.0, y: 90.0 }));
}

/// The member menu switched to its Stats page, with what the server said about them.
fn member_stats(s: &mut App) {
    member_stats_loading(s);
    let now = chrono::Local::now().timestamp();
    s.server_mut().member_stats.insert(
        2,
        (
            Instant::now(),
            client::MemberStats {
                online: Some(Duration::from_secs(2 * 3600 + 14 * 60)),
                idle: Some(Duration::from_secs(12 * 60)),
                first_seen: Some(1_710_403_200),
                last_connected: Some(now - (2 * 3600 + 14 * 60)),
                connections: Some(1284),
                version: Some("6.0.0-beta3".into()),
                platform: Some("Windows".into()),
                country: Some("de".into()),
                month_down: Some(5_153_960_755),
                month_up: Some(1_288_490_188),
                complete: true,
            },
        ),
    );
}

/// The Stats page for someone on Flexspeak, whose build came from their metadata.
fn member_stats_flexspeak(s: &mut App) {
    member_stats(s);
    if let Some((_, stats)) = s.server_mut().member_stats.get_mut(&2) {
        stats.version = Some("Flexspeak build 412".into());
    }
}

/// The Stats page on a server that keeps it all to itself.
fn member_stats_refused(s: &mut App) {
    member_stats_loading(s);
    let stats = client::MemberStats {
        complete: true,
        ..Default::default()
    };
    s.server_mut()
        .member_stats
        .insert(2, (Instant::now(), stats));
}

/// The Stats page before the server has answered.
fn member_stats_loading(s: &mut App) {
    member_menu(s);
    s.ui.member_stats = true;
}

fn with_groups(s: &mut App) {
    let group = |id: u64, name: &str| client::Group {
        id,
        name: name.into(),
        fixed: id == 12,
        icon: 0,
    };
    s.server_mut().state.server_groups = vec![
        group(12, "Guest"),
        group(6, "Server Admin"),
        group(7, "Moderator"),
        group(8, "Member"),
        group(9, "Streamer"),
        group(10, "Trusted"),
    ];
    s.server_mut().state.channel_groups = vec![
        group(5, "Channel Admin"),
        group(6, "Operator"),
        group(7, "Guest"),
    ];
}

fn member_groups(s: &mut App) {
    connected(s);
    with_groups(s);
    s.server_mut().group_edit = Some(crate::GroupEditDraft {
        ids: vec![2],
        wanted: [(7, true), (10, true)].into(),
        channel_group: Some(6),
    });
    s.ui.member_menu = Some((2, rune::PointerPress { x: 150.0, y: 200.0 }));
    s.ui.manage_menu = true;
    s.ui.groups_menu = Some(super::GroupsMenu::Server);
}

/// Someone with only the server's default group, which can't be changed.
fn member_groups_guest(s: &mut App) {
    connected(s);
    with_groups(s);
    s.server_mut().group_edit = Some(crate::GroupEditDraft {
        ids: vec![3],
        ..Default::default()
    });
    s.ui.member_menu = Some((3, rune::PointerPress { x: 150.0, y: 220.0 }));
    s.ui.manage_menu = true;
    s.ui.groups_menu = Some(super::GroupsMenu::Server);
}

fn member_channel_group(s: &mut App) {
    member_groups(s);
    s.ui.groups_menu = Some(super::GroupsMenu::Channel);
}

fn member_groups_selection(s: &mut App) {
    connected(s);
    with_groups(s);
    s.server_mut().selected_members = [2, 4].into();
    s.server_mut().group_edit = Some(crate::GroupEditDraft {
        ids: vec![2, 4],
        ..Default::default()
    });
    s.ui.member_menu = Some((4, rune::PointerPress { x: 150.0, y: 240.0 }));
    s.ui.manage_menu = true;
    s.ui.groups_menu = Some(super::GroupsMenu::Server);
}

fn moderation_draft(s: &mut App, action: client::Moderation, reason: &str) {
    connected(s);
    s.server_mut().moderation = Some(crate::ModerationDraft {
        ids: vec![2],
        action,
        reason: reason.into(),
    });
    s.sync_fields();
}

fn member_kick(s: &mut App) {
    moderation_draft(s, client::Moderation::KickServer, "Please read the rules");
}

/// Kicking several people at once names each of them.
fn member_kick_several(s: &mut App) {
    moderation_draft(s, client::Moderation::KickChannel, "");
    if let Some(draft) = &mut s.server_mut().moderation {
        draft.ids = vec![2, 3, 4];
    }
}

fn member_ban(s: &mut App) {
    moderation_draft(s, client::Moderation::Ban(Some(604_800)), "Repeated spam");
}

fn member_selection(s: &mut App) {
    connected(s);
    s.server_mut().selected_members = [2, 4].into();
    s.ui.member_menu = Some((4, rune::PointerPress { x: 150.0, y: 240.0 }));
    s.ui.move_menu = true;
}

fn member_volume(s: &mut App) {
    connected(s);
    s.user_audio.insert(
        "uid-3".into(),
        settings::UserAudio {
            volume_percent: 65,
            ..settings::UserAudio::default()
        },
    );
    s.ui.user_volume = Some(super::UserVolumeTarget {
        uid: "uid-3".into(),
        name: "Theo".into(),
    });
}

fn member_muted(s: &mut App) {
    connected(s);
    s.user_audio.insert(
        "uid-2".into(),
        settings::UserAudio {
            muted: true,
            ..settings::UserAudio::default()
        },
    );
}

/// Right-clicked a server in the rail.
fn servers_menu(s: &mut App) {
    let [_, raid, _] = servers(s);
    s.ui.rail_menu = Some((raid, rune::PointerPress { x: 60.0, y: 180.0 }));
}

fn member_drag(s: &mut App) {
    connected(s);
    s.server_mut().selected_members = [2, 4].into();
    s.ui.drag = Some(super::MemberDrag {
        ids: vec![2, 4],
        at: (150.0, 250.0),
        target: Some(4),
    });
}

fn poke(s: &mut App) {
    connected(s);
    s.server_mut().poke = Some(crate::PokeDraft {
        id: 2,
        name: "Mara".into(),
        message: "Raid starts in 5".into(),
    });
    s.sync_fields();
}

fn poked(s: &mut App) {
    connected(s);
    s.server_mut().pokes.push(crate::Poke {
        from: "Theo".into(),
        key: "uid-3".into(),
        message: "Can you hear me?".into(),
    });
}

/// A poke whose message has BBCode in it, kept as the chat shows it: its words, with the
/// address a link.
fn poked_bbcode(s: &mut App) {
    connected(s);
    s.server_mut().pokes.push(crate::Poke {
        from: "Theo".into(),
        key: "uid-3".into(),
        message: chat::plain(
            "[b]Raid[/b] starts now, the route is on [URL]https://raid.zirkumflex.io/tonight[/URL]",
        ),
    });
}

fn share_sources(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    s.server_mut().streaming.sharing.sources = vec![
        ShareSource {
            kind: SourceKind::Screen(Some(1)),
            name: "Built-in Retina Display".into(),
        },
        ShareSource {
            kind: SourceKind::Window(2),
            name: "Code — flexspeak".into(),
        },
        ShareSource {
            kind: SourceKind::Camera("demo-camera".into()),
            name: "Camera · Built-in camera".into(),
        },
    ];
    s.server_mut().streaming.sharing.selected =
        s.server_mut().streaming.sharing.sources.first().cloned();
    let source = s.server().streaming.sharing.selected.clone().unwrap();
    let (width, height) = (320_u32, 180_u32);
    let rgba = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            let band = ((x + y) / 24).is_multiple_of(2);
            [
                30,
                if band { 70 } else { 90 },
                if band { 130 } else { 160 },
                255_u8,
            ]
        })
        .collect();
    let sharing = &mut s.server_mut().streaming.sharing;
    assert!(sharing.begin_preview(&source));
    sharing.finish_preview(
        &source,
        Some(crate::streaming::publishing::Still {
            width,
            height,
            rgba,
        }),
    );
}

fn share_quick_no_game(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    connected_quiet(s);
    s.ui.quick_sources = vec![ShareSource {
        kind: SourceKind::Screen(Some(0)),
        name: "Main screen".into(),
    }];
}

fn share_quick(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    share_quick_no_game(s);
    s.ui.quick_sources.push(ShareSource {
        kind: SourceKind::Window(2),
        name: "Counter-Strike 2".into(),
    });
}

/// Someone else is live, so the pane is theirs and going live moves above the voice buttons.
fn share_quick_streams(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    connected(s);
    s.ui.quick_sources = vec![
        ShareSource {
            kind: SourceKind::Screen(Some(0)),
            name: "Main screen".into(),
        },
        ShareSource {
            kind: SourceKind::Window(2),
            name: "Counter-Strike 2".into(),
        },
    ];
}

/// A fuller server, as an evening looks: people in some channels and none in others, most of
/// them muted, and a subchannel. You are muted and deafened and no one is sharing.
fn channel_tree(s: &mut App) {
    share_quick_no_game(s);
    let person = |id, name: &str, mic_muted, sound_muted| client::Member {
        sound_muted,
        ..member(id, name, false, mic_muted)
    };
    let room = |id, name: &str, depth, members| client::Channel {
        id,
        name: name.into(),
        depth,
        members,
        members_visible: true,
        join_access: client::JoinAccess::Allowed,
        ..client::Channel::default()
    };
    let lobby = room(
        1,
        "Lobby",
        0,
        vec![
            member(1, "Jan", true, true),
            person(2, "Mara", true, true),
            person(3, "Theo", true, false),
        ],
    );
    s.server_mut().state.channels = vec![
        lobby.clone(),
        room(2, "War room", 0, Vec::new()),
        room(3, "Raid night", 0, vec![person(4, "Ines", true, false)]),
        room(4, "Scrims", 1, Vec::new()),
        room(5, "Strategy", 0, Vec::new()),
        room(
            6,
            "Late shift",
            0,
            vec![
                person(5, "Noor", true, false),
                person(6, "Kofi", false, false),
                person(7, "Lena", true, true),
            ],
        ),
    ];
    s.server_mut().state.current = Some(lobby);
    s.server_mut().talking.clear();
}

/// The evening tree with Kofi's microphone switched off in their client rather than muted, beside
/// Noor and Lena who muted theirs, so the two marks compare in one column.
fn channel_tree_mic_deactivated(s: &mut App) {
    channel_tree(s);
    for channel in &mut s.server_mut().state.channels {
        for member in &mut channel.members {
            if member.id == 6 {
                member.mic_deactivated = true;
            }
        }
    }
}

fn channel_tree_mic_deactivated_light(s: &mut App) {
    channel_tree_mic_deactivated(s);
    s.appearance.scheme = settings::ColorScheme::Light;
    s.appearance.light_theme = settings::ThemeName::Ocean;
}

/// A server that parts its tree into sections with spacer channels: centred, left, right and
/// repeated labels and an empty one, none of them joinable.
fn channel_tree_spacers(s: &mut App) {
    channel_tree(s);
    let spacer = |id, name: &str| client::Channel {
        id,
        name: name.into(),
        members_visible: true,
        join_access: client::JoinAccess::Allowed,
        ..client::Channel::default()
    };
    let channels = &mut s.server_mut().state.channels;
    channels.insert(1, spacer(101, "[cspacer]━━ Games ━━"));
    channels.insert(4, spacer(102, "[*spacer1]─"));
    channels.insert(6, spacer(103, "[lspacer0]Quiet rooms"));
    channels.push(spacer(104, "[spacer0]"));
    channels.push(spacer(105, "[rspacer]AFK"));
}

/// A server whose entrance is a spacer: everyone arrives in it, you too, and it lists its people
/// under its label as any channel does. A second one has people without you.
fn channel_tree_spacer_lobby(s: &mut App) {
    channel_tree(s);
    let server = s.server_mut();
    let channels = &mut server.state.channels;
    channels[0].name = "[cspacer38] Entrance hall".into();
    channels[5].name = "[cspacer]Away".into();
    server.state.current = Some(channels[0].clone());
    let rule = |id| client::Channel {
        id,
        name: format!("[*spacer{id}]─"),
        members_visible: true,
        ..client::Channel::default()
    };
    channels.insert(1, rule(101));
    channels.insert(0, rule(102));
}

/// A big community server beside your own: over a hundred channels under labels, parted by lines
/// and empty spacers, and a handful with people in them. The offices, the police and the VIPs are
/// closed to you.
fn channel_tree_large(s: &mut App) {
    connected(s);
    s.server_mut().muted = false;
    let id = add_session(s, "", "ts.lyl.gg");
    let mut next = 1;
    let mut channels: Vec<client::Channel> = Vec::new();
    let mut label = 0;
    let mut add = |name: String, visible: bool, people: &[&str]| {
        let members = people
            .iter()
            .enumerate()
            .map(|(place, name)| client::Member {
                can_move: Some(false),
                ..member(
                    next * 10 + place as u16,
                    name,
                    *name == "Jan",
                    *name == "Kofi",
                )
            });
        // Everything under a label is in it.
        let spacer = name.starts_with('[') && name.contains("spacer");
        if spacer {
            label = u64::from(next);
        }
        channels.push(client::Channel {
            id: u64::from(next),
            name,
            parent: if spacer { 0 } else { label },
            depth: usize::from(!spacer),
            members: members.collect(),
            members_visible: visible,
            join_access: if visible {
                client::JoinAccess::Allowed
            } else {
                client::JoinAccess::Denied
            },
            ..client::Channel::default()
        });
        next += 1;
    };
    add("[*spacer1]─".into(), true, &[]);
    add("[cspacer2] Entrance hall".into(), true, &["Jan"]);
    add("[*spacer3]─".into(), true, &[]);
    add("[cspacer4]Team offices".into(), true, &[]);
    for name in [
        "Management",
        "Administration",
        "Developers",
        "Artists",
        "Moderation",
        "Mapping",
        "Meeting (please knock)",
        "Support briefing",
    ] {
        add(name.into(), false, &[]);
    }
    add("[cspacer5]Lounges".into(), true, &[]);
    for number in 1..=7 {
        let people: &[&str] = match number {
            2 => &["Mara", "Theo", "Noor"],
            5 => &["Kofi"],
            _ => &[],
        };
        add(format!("Lounge {number}"), true, people);
    }
    add("[*spacer6]─".into(), true, &[]);
    add("[cspacer7]Support".into(), true, &[]);
    for number in 1..=10 {
        add(format!("Support desk {number}"), true, &[]);
    }
    add("[cspacer8]Waiting for support".into(), true, &[]);
    add("[cspacer9]Daily from 12 to 24".into(), true, &[]);
    for name in ["Projects", "Accounts", "Bans", "Refunds", "Questions"] {
        let people: &[&str] = if name == "Bans" { &["Ines"] } else { &[] };
        add(format!("Waiting room – {name}"), true, people);
    }
    add("[cspacer10]Factions".into(), true, &[]);
    for number in 1..=16 {
        add(format!("Faction {number}"), true, &[]);
    }
    add("[spacer11]".into(), true, &[]);
    add("[cspacer12]Diplomacy".into(), true, &[]);
    for (number, seats) in [(1, 2), (2, 2), (3, 4)] {
        let people: &[&str] = if number == 1 { &["Lena"] } else { &[] };
        add(format!("Talk {number} - [{seats} seats]"), true, people);
    }
    add("[*spacer13]_".into(), true, &[]);
    add("[cspacer14]Rules".into(), true, &[]);
    add("[*spacer15]- ".into(), true, &[]);
    add("[cspacer16]Events".into(), true, &[]);
    for name in ["Stage", "Backstage", "Quiz night", "Cinema"] {
        add(name.into(), true, &[]);
    }
    for number in 1..=4 {
        add(format!("Team {number}"), true, &[]);
    }
    add("[*spacer17]_".into(), true, &[]);
    add("[cspacer18]━━ VIP ━━".into(), true, &[]);
    for number in 1..=4 {
        add(format!("VIP {number}"), false, &[]);
    }
    add("[cspacer19]Streamers".into(), true, &[]);
    for name in ["Live", "Recording", "Break"] {
        add(name.into(), true, &[]);
    }
    add("[*spacer20]_".into(), true, &[]);
    add("[cspacer21]Police command".into(), true, &[]);
    for number in 1..=13 {
        add(format!("Patrol {number:02}"), false, &[]);
    }
    add("[cspacer22]Police liaison".into(), true, &[]);
    for number in 1..=5 {
        add(format!("Interview {number}"), true, &[]);
    }
    let session = s.session_mut(id).expect("just added");
    session.connected = true;
    session.muted = true;
    session.state = client::Snapshot {
        server: "LiveYourLife".into(),
        server_version: "6.0.0".into(),
        current: channels.get(1).cloned(),
        channels,
        ..client::Snapshot::default()
    };
    let _ = s.update(crate::Message::SwitchServer(id));
}

/// The same with the offices opened, which you can't join, and the lounges closed.
fn channel_tree_large_open(s: &mut App) {
    channel_tree_large(s);
    let _ = s.update(crate::Message::ToggleSection(4));
    let _ = s.update(crate::Message::ToggleSection(13));
}

/// A large server where you see only your own channel's people: nothing is folded away, since
/// nothing says which of the others are empty.
fn channel_tree_large_narrowed(s: &mut App) {
    channel_tree_large(s);
    s.subscribe_all
        .store(false, std::sync::atomic::Ordering::Relaxed);
}

fn channel_tree_large_light(s: &mut App) {
    channel_tree_large_open(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The servers' menu there: both servers with their pictures, a saved one you named yourself, and
/// the switch for every section at once.
fn channel_tree_large_menu(s: &mut App) {
    channel_tree_large(s);
    s.servers = vec![
        settings::Server::new("ts.zirkumflex.io"),
        settings::Server::new("ts.lyl.gg"),
        settings::Server {
            name: "Friday Squad".into(),
            own_name: "The Friday Night Raiders".into(),
            ..settings::Server::new("voice.friday.gg:9988")
        },
    ];
    s.ui.servers_menu = Some(super::ServersMenu::Name);
}

/// Right-clicking a channel you can join: Join, and fold it away.
fn channel_menu(s: &mut App) {
    channel_tree(s);
    s.ui.channel_menu = Some((3, rune::PointerPress { x: 150.0, y: 170.0 }));
}

/// The same menu on the channel this server joins on connecting.
fn channel_menu_default(s: &mut App) {
    channel_menu(s);
    let address = s.server().address.trim().to_owned();
    if let Some(server) = s
        .servers
        .iter_mut()
        .find(|server| server.address.trim() == address)
    {
        server.default_channel = Some(settings::DefaultChannel {
            id: 3,
            name: "Raid night".into(),
        });
    }
}

fn share(s: &mut App) {
    connected(s);
    share_sources(s);
    s.server_mut().streaming.share_open = true;
}

/// A stand-in picture of a source, striped in its own colours.
fn fake_still(dark: [u8; 3], light: [u8; 3]) -> crate::streaming::publishing::Still {
    let (width, height) = (320_u32, 180_u32);
    let rgba = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            let [r, g, b] = if ((x + y) / 24).is_multiple_of(2) {
                dark
            } else {
                light
            };
            [r, g, b, 255_u8]
        })
        .collect();
    crate::streaming::publishing::Still {
        width,
        height,
        rgba,
    }
}

/// Gives every preview the dialog asked for a stand-in picture, as if each capture came back.
fn finish_share_previews(s: &mut App) {
    let colours = [
        ([30, 70, 130], [30, 90, 160]),
        ([60, 40, 90], [80, 55, 120]),
        ([35, 80, 60], [45, 105, 80]),
        ([90, 60, 30], [120, 80, 40]),
    ];
    let sharing = &mut s.server_mut().streaming.sharing;
    let taking: Vec<_> = sharing
        .previews
        .iter()
        .filter(|preview| {
            matches!(
                preview.state,
                crate::streaming::publishing::PreviewState::Taking
            )
        })
        .map(|preview| preview.source.clone())
        .collect();
    for source in taking {
        let index = sharing
            .sources
            .iter()
            .position(|other| *other == source)
            .unwrap_or(0);
        let (dark, light) = colours[index % colours.len()];
        sharing.finish_preview(&source, Some(fake_still(dark, light)));
    }
}

/// The dialog as the voice panel's share button opens it: the screens, windows and cameras
/// were just found and nothing was picked by hand, so the main screen is.
fn share_opened(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    connected(s);
    s.ui.quick_sources = vec![
        ShareSource {
            kind: SourceKind::Screen(Some(1)),
            name: "Main screen".into(),
        },
        ShareSource {
            kind: SourceKind::Window(2),
            name: "Counter-Strike 2".into(),
        },
    ];
    s.server_mut().streaming.share_open = true;
    s.server_mut().streaming.sharing.loading = true;
    let window = |id, name: &str| ShareSource {
        kind: SourceKind::Window(id),
        name: name.into(),
    };
    let sources = vec![
        ShareSource {
            kind: SourceKind::Screen(Some(0)),
            name: "Screen 2".into(),
        },
        ShareSource {
            kind: SourceKind::Screen(Some(1)),
            name: "Main screen".into(),
        },
        window(3, "flexspeak — Visual Studio Code"),
        window(4, "Spotify Premium"),
        window(2, "Counter-Strike 2"),
        window(5, "Patch notes — Firefox"),
        window(6, "File Explorer"),
        window(7, "Steam"),
        ShareSource {
            kind: SourceKind::Camera("demo-camera".into()),
            name: "Camera · Built-in camera".into(),
        },
    ];
    let _ = s.update(crate::Message::ShareSources(Ok(sources)));
    finish_share_previews(s);
}

/// Window picked: the game being played is chosen and listed first, the others below it.
fn share_windows(s: &mut App) {
    use crate::streaming::publishing::SourceGroup;
    share_opened(s);
    let _ = s.update(crate::Message::ShareGroup(SourceGroup::Window));
    finish_share_previews(s);
}

/// Camera picked: it starts with a quality of its own, first among the presets.
fn share_camera(s: &mut App) {
    use crate::streaming::publishing::SourceGroup;
    share_opened(s);
    let _ = s.update(crate::Message::ShareGroup(SourceGroup::Camera));
    finish_share_previews(s);
}

/// On a Mac the system asks which screen or window once sharing starts, so the one tile says so.
fn share_mac(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    connected(s);
    s.server_mut().streaming.share_open = true;
    s.server_mut().streaming.sharing.loading = true;
    let sources = vec![
        ShareSource {
            kind: SourceKind::Screen(None),
            name: "Screen or window".into(),
        },
        ShareSource {
            kind: SourceKind::Camera("demo-camera".into()),
            name: "FaceTime HD Camera".into(),
        },
    ];
    let _ = s.update(crate::Message::ShareSources(Ok(sources)));
}

/// Every value one by one, and what gives way when the connection struggles.
fn share_advanced(s: &mut App) {
    share(s);
    s.ui.share_advanced = true;
}

/// A value changed on the Advanced tab: the simple tab picks neither preset and says so.
fn share_custom(s: &mut App) {
    share(s);
    s.server_mut().streaming.sharing.quality.frame_rate = 60;
}

/// Sharing with system audio going out: the sound button is lit and the meter moves.
fn sharing_sound(s: &mut App) {
    sharing(s);
    let status = first_share(s);
    status.audio_frames = 1200;
    status.audio_level = 0.45;
}

/// Sharing without system audio: the sound button is off and there is no meter.
fn sharing_audio_off(s: &mut App) {
    sharing(s);
    s.server_mut().streaming.sharing.audio = false;
    first_share(s).system_audio = false;
}

/// The sound button was pressed with no output device to take system audio from: it stays
/// off and a notice says why, rather than nothing happening.
fn sharing_audio_no_device(s: &mut App) {
    sharing_audio_off(s);
    no_system_audio_device(s);
}

fn sharing_audio_no_device_light(s: &mut App) {
    sharing_audio_no_device(s);
    s.appearance.scheme = settings::ColorScheme::Light;
    s.appearance.light_theme = settings::ThemeName::Ocean;
}

/// The same from the open dialog of the running share: its System audio switch stays off.
fn sharing_dialog_audio_no_device(s: &mut App) {
    sharing_stream_options(s);
    s.server_mut().streaming.sharing.audio = false;
    first_share(s).system_audio = false;
    no_system_audio_device(s);
}

/// The headset the sound came from went away and no other output works: the share carries on,
/// its sound button is off, and a notice says so once.
fn sharing_sound_lost(s: &mut App) {
    sharing(s);
    lose_sound(s);
}

/// The same from the open dialog: the switch stays on, as the sound is still wanted.
fn sharing_dialog_sound_lost(s: &mut App) {
    sharing_stream_options(s);
    s.server_mut().streaming.sharing.audio = true;
    lose_sound(s);
}

fn lose_sound(s: &mut App) {
    let share = first_share(s);
    (share.system_audio, share.sound_lost) = (false, true);
    let id = s.active.expect("connected").0;
    s.alerts.raise_in(
        id,
        None,
        Source::StreamAudio,
        "System audio stopped (the device is no longer available). Your share carries on, and the sound comes back as soon as an output works.",
    );
}

/// Back after an update: the second screen was unplugged, and the game is still minimized.
fn not_shared_again(s: &mut App) {
    use crate::streaming::publishing::{Access, Preset, ShareSource, SourceKind};
    connected(s);
    s.window_state = |_| crate::streaming::WindowState::Hidden;
    s.screen_allowed = || true;
    s.server_mut().state.server_version = "6.0.0".into();
    let share = |kind, name: &str| crate::resume::Share {
        source: ShareSource {
            kind,
            name: name.into(),
        },
        monitor: None,
        access: Access::Public,
        quality: Preset::Smooth.quality(),
        sound: None,
        game: false,
    };
    let saved = crate::resume::Server {
        channel: s.server().state.current.as_ref().map(|channel| channel.id),
        shares: vec![
            share(SourceKind::Screen(Some(1)), "Screen 2"),
            share(SourceKind::Window(7), "Game"),
        ],
        ..Default::default()
    };
    s.server_mut().reshare = crate::Reshare::new(&saved, std::time::SystemTime::now());
    let id = s.active.expect("connected");
    let nothing = crate::Shareable {
        sources: Vec::new(),
        outputs: Vec::new(),
    };
    s.shares_found(id, Ok(nothing));
}

fn no_system_audio_device(s: &mut App) {
    let id = s.active.expect("connected").0;
    s.alerts
        .raise_in(id, None, Source::StreamAudio, crate::NO_SYSTEM_AUDIO_DEVICE);
}

/// The open dialog of a running share says that AV1 and fast capture are both in use.
fn sharing_stream_options(s: &mut App) {
    sharing(s);
    let status = first_share(s);
    status.detail = "Public · Hardware AV1 · Fast capture".into();
    status.access = crate::streaming::publishing::Access::Public;
    let sharing = &mut s.server_mut().streaming;
    sharing.share_open = true;
    sharing.sharing.editing = Some(1);
}

/// AV1 and fast capture were asked for but are unavailable: the dialog says what runs.
fn sharing_stream_options_unavailable(s: &mut App) {
    sharing_stream_options(s);
    first_share(s).detail = "Public · VP8 · Standard capture".into();
}

/// Fast capture gave up during the share: a notice says so, and the dialog names the
/// standard capture the share carries on with.
fn sharing_fast_capture_fallback(s: &mut App) {
    sharing_stream_options(s);
    first_share(s).detail = "Public · Standard capture".into();
    s.alerts.raise(
        Source::StreamCapture,
        "Fast capture stopped working (the GPU has not finished a frame in 2 s). Your share carries on.",
    );
}

/// Your share is the only one in the channel: the pane says so in place of its empty state.
fn sharing_alone(s: &mut App) {
    sharing(s);
    s.server_mut().streaming.catalog.clear();
}

fn sharing(s: &mut App) {
    connected(s);
    share_sources(s);
    add_share(
        s,
        crate::streaming::publishing::Status {
            key: 1,
            source: "Counter-Strike 2".into(),
            kind: Some(crate::streaming::publishing::SourceKind::Window(7)),
            system_audio: true,
            viewers: vec![(2, "Mara".into(), true)],
            requests: vec![(4, "Ines".into())],
            ..live_share()
        },
    );
}

/// A share that is live, without viewers yet.
fn live_share() -> crate::streaming::publishing::Status {
    crate::streaming::publishing::Status {
        active: true,
        live: true,
        detail: "Private · Fast capture".into(),
        ..Default::default()
    }
}

/// Runs a share as the publisher reports it.
fn add_share(s: &mut App, status: crate::streaming::publishing::Status) {
    s.server_mut()
        .streaming
        .update(crate::streaming::Event::Publishing(status));
}

/// The first running share, to change what the scene shows.
fn first_share(s: &mut App) -> &mut crate::streaming::publishing::Status {
    s.server_mut()
        .streaming
        .sharing
        .shares
        .first_mut()
        .expect("a share runs")
}

/// Your own camera, as your share sends it, on the stage slot after `n` others of yours.
fn show_own(s: &mut App, mut status: crate::streaming::publishing::Status, n: usize) {
    let slot = crate::streaming::MAX_WATCHES + n;
    let surface = s.server().streaming.surfaces.get(slot).clone();
    let generation = surface.begin();
    status.preview = true;
    status.shown = Some((slot, generation));
    add_share(s, status);
    static DRAWN: Drawn = Drawn::new();
    publish_once(&surface, generation, &DRAWN, camera_picture);
    s.server_mut().streaming.sync_frame();
}

/// A stand-in for a webcam: a figure before a soft wall.
fn camera_picture() -> crate::streaming::Image {
    let (width, height) = (640_u32, 360_u32);
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let (fx, fy) = (x as f32 / width as f32, y as f32 / height as f32);
            let head = ((fx - 0.5) * 1.78).hypot(fy - 0.42) < 0.17;
            let shoulders = ((fx - 0.5) * 0.9).hypot((fy - 1.05) * 1.1) < 0.36;
            let [r, g, b] = if head {
                [214, 170, 140]
            } else if shoulders {
                [58, 74, 102]
            } else {
                let shade = 150.0 + 60.0 * (1.0 - fy);
                [shade, shade * 0.86, shade * 0.72].map(|c| c as u8)
            };
            pixels.extend([r, g, b, 255]);
        }
    }
    crate::streaming::Image {
        width,
        height,
        pixels,
    }
}

/// Your camera's share, its preview on.
fn camera_share(key: u64) -> crate::streaming::publishing::Status {
    crate::streaming::publishing::Status {
        key,
        source: "Built-in camera".into(),
        kind: Some(crate::streaming::publishing::SourceKind::Camera(
            "demo-camera".into(),
        )),
        viewers: vec![(2, "Mara".into(), true)],
        ..live_share()
    }
}

/// Your screen's share, without its preview.
fn screen_share(key: u64) -> crate::streaming::publishing::Status {
    crate::streaming::publishing::Status {
        key,
        source: "Built-in Retina Display".into(),
        kind: Some(crate::streaming::publishing::SourceKind::Screen(Some(1))),
        system_audio: true,
        viewers: vec![(2, "Mara".into(), true), (3, "Theo".into(), false)],
        ..live_share()
    }
}

/// Only your camera runs, and you see it: it fills the stage as a lone stream does.
fn sharing_preview(s: &mut App) {
    connected(s);
    share_sources(s);
    s.server_mut().streaming.catalog.clear();
    show_own(s, camera_share(1), 0);
}

/// The same with the pointer over it: its bar says it is yours, and hides it.
fn sharing_preview_hover(s: &mut App) {
    sharing_preview(s);
    s.ui.streams_hover = true;
}

/// Your screen alone on the stage, its sound along and nobody watching yet, with the pointer over
/// it.
fn sharing_screen_hover(s: &mut App) {
    connected(s);
    share_sources(s);
    s.server_mut().streaming.catalog.clear();
    let status = crate::streaming::publishing::Status {
        viewers: Vec::new(),
        ..screen_share(1)
    };
    show_own(s, status, 0);
    s.ui.streams_hover = true;
}

/// Your screen on its way: capture starts, and nobody can watch yet.
fn sharing_starting(s: &mut App) {
    evening(s);
    let status = first_share(s);
    status.live = false;
    status.viewers.clear();
}

/// Your screen and camera at once, each on its line; the camera's picture is on the stage.
fn sharing_two(s: &mut App) {
    connected(s);
    share_sources(s);
    s.server_mut().streaming.catalog.clear();
    add_share(s, screen_share(1));
    show_own(s, camera_share(2), 0);
}

/// Someone asks to watch the first of two: it shows under that one's line.
fn sharing_two_request(s: &mut App) {
    sharing_two(s);
    first_share(s).requests = vec![(4, "Ines".into())];
}

/// As many as can run: two screens, which go by their full names, and the camera on its way.
fn sharing_three(s: &mut App) {
    use crate::streaming::publishing::{SourceKind, Status};
    sharing_two(s);
    first_share(s).source = "Main screen".into();
    add_share(
        s,
        Status {
            source: "Screen 2".into(),
            kind: Some(SourceKind::Screen(Some(2))),
            system_audio: false,
            ..screen_share(3)
        },
    );
    let shares = &mut s.server_mut().streaming.sharing.shares;
    shares[1].live = false;
    shares[1].preview = false;
    shares[1].viewers.clear();
}

/// Two shares of yours beside a stream you watch: your camera sits in the grid with theirs.
fn sharing_two_watching(s: &mut App) {
    use crate::streaming::Phase;
    watch(s, &[("s1", 2, "Mara’s screen", Phase::Receiving)]);
    share_sources(s);
    add_share(s, screen_share(1));
    show_own(s, camera_share(2), 0);
}

/// The same with the pointer over your own camera: its bar beside theirs in the grid.
fn sharing_two_watching_hover(s: &mut App) {
    sharing_two_watching(s);
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("own-2".into());
}

/// Starting another share while your screen runs: the camera is picked, the screen marked.
fn share_another(s: &mut App) {
    connected(s);
    share_sources(s);
    s.server_mut().streaming.catalog.clear();
    add_share(s, screen_share(1));
    let _ = s.update(crate::Message::OpenShare(None));
}

/// Streams watched side by side, without frames yet: what a fresh view looks like before video
/// arrives.
fn watch(s: &mut App, streams: &[(&str, u16, &str, crate::streaming::Phase)]) {
    connected(s);
    play(s, streams);
}

fn play(s: &mut App, streams: &[(&str, u16, &str, crate::streaming::Phase)]) {
    for (slot, (id, publisher, name, phase)) in streams.iter().enumerate() {
        let info = crate::streaming::StreamInfo {
            id: (*id).into(),
            publisher: *publisher,
            name: (*name).into(),
            viewers: 2,
            has_audio: true,
            server_relayed: false,
        };
        let surface = s.server_mut().streaming.surfaces.get(slot).clone();
        let generation = surface.begin();
        s.server_mut()
            .streaming
            .update(crate::streaming::Event::State {
                generation,
                slot,
                stream: info,
                phase: *phase,
                detail: "Receiving stream · audio follows playback volume and deafen".into(),
            });
        if *phase == crate::streaming::Phase::Receiving {
            publish_demo(&surface, generation, slot);
        }
    }
    if streams.len() > 1 {
        s.server_mut().streaming.show_grid();
    }
    s.server_mut().streaming.sync_frame();
}

/// How many streams have a demo picture of their own.
const DEMO_PICTURES: usize = 5;

/// A stand-in's size and planes, once it was drawn.
type Drawn = OnceLock<((u32, u32), std::sync::Arc<dyn crate::streaming::Planes>)>;

/// Shows a stand-in for video, drawn and converted only the first time: many scenes have some,
/// and in the tests that took longer than the rest of the scene.
fn publish_once(
    surface: &crate::streaming::Surface,
    generation: u64,
    drawn: &Drawn,
    draw: impl FnOnce() -> crate::streaming::Image,
) {
    let (size, planes) = drawn.get_or_init(|| {
        let picture = draw();
        ((picture.width, picture.height), picture.planes())
    });
    surface.publish_planes(generation, *size, planes.clone(), 0.0);
}

/// Shows a stream's demo picture.
fn publish_demo(surface: &crate::streaming::Surface, generation: u64, slot: usize) {
    static DRAWN: [Drawn; DEMO_PICTURES] = [const { Drawn::new() }; DEMO_PICTURES];
    let slot = slot % DEMO_PICTURES;
    publish_once(surface, generation, &DRAWN[slot], || demo_picture(slot));
}

/// A stand-in for decoded video: each stream its own colour, and the fourth a 4:3 source. A light
/// line runs round its very edge, so a render shows whether any of the picture is cut off.
///
/// `FLEXSPEAK_DEMO_PICTURES` names a folder whose `1.png` to `5.png` are shown instead, for renders
/// that are to look like an evening: the website's (`apps/web/scripts/shots.mjs`).
fn demo_picture(slot: usize) -> crate::streaming::Image {
    if let Some(folder) = std::env::var_os("FLEXSPEAK_DEMO_PICTURES") {
        let file = std::path::Path::new(&folder).join(format!("{}.png", slot + 1));
        let picture = image::open(&file)
            .expect("a demo picture opens")
            .into_rgba8();
        return crate::streaming::Image {
            width: picture.width(),
            height: picture.height(),
            pixels: picture.into_raw(),
        };
    }
    const COLOURS: [[u8; 3]; DEMO_PICTURES] = [
        [46, 96, 168],
        [168, 72, 60],
        [52, 130, 96],
        [132, 92, 170],
        [176, 132, 48],
    ];
    let [r, g, b] = COLOURS[slot];
    let (width, height) = if slot == 3 { (320, 240) } else { (480, 270) };
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let stripe = ((x + y) / 24) % 2 == 0;
            let shade = 150 + 105 * y / height;
            let tint = if stripe { shade } else { shade * 4 / 5 };
            let edge = x == 0 || y == 0 || x == width - 1 || y == height - 1;
            pixels.extend(if edge {
                [235; 3]
            } else {
                [r, g, b].map(|c| (u32::from(c) * tint / 255) as u8)
            });
            pixels.push(255);
        }
    }
    crate::streaming::Image {
        width,
        height,
        pixels,
    }
}

fn watching_five(s: &mut App) {
    use crate::streaming::Phase;
    watch(
        s,
        &[
            ("s1", 2, "Mara’s screen", Phase::Receiving),
            ("s2", 3, "Theo’s game", Phase::Receiving),
            // An older client's name says only what kind of share it is: Kai's name leads.
            ("s3", 5, "Screen share", Phase::Receiving),
            ("s4", 6, "Noor’s old capture", Phase::Receiving),
            ("s5", 7, "Lin’s second monitor", Phase::Negotiating),
        ],
    );
    let lobby = s
        .server_mut()
        .state
        .current
        .as_mut()
        .expect("the demo joins the lobby");
    lobby.members.extend([
        member(5, "Kai", false, false),
        member(6, "Noor", false, false),
        member(7, "Lin", false, false),
    ]);
    s.server_mut().state.channels[0] = lobby.clone();
}

fn watching_five_below(s: &mut App) {
    watching_five(s);
    s.server_mut().streaming.focused = Some("s2".into());
}

fn watching_five_beside(s: &mut App) {
    watching_five_below(s);
    s.server_mut().streaming.strip = crate::streaming::Strip::Beside;
}

fn watching_five_drag(s: &mut App) {
    watching_five(s);
    s.ui.tile_drag = Some(super::TileDrag {
        id: "s1".into(),
        at: (620.0, 330.0),
        target: Some("s2".into()),
    });
}

fn watching_five_beside_drag(s: &mut App) {
    watching_five_beside(s);
    s.ui.tile_drag = Some(super::TileDrag {
        id: "s3".into(),
        at: (420.0, 330.0),
        target: Some("s2".into()),
    });
}

/// The pointer over the streams, with their toolbar showing.
fn watching_toolbar(s: &mut App) {
    watching_grid(s);
    s.ui.streams_hover = true;
}

/// The only stream in the channel: as large as fits, its bar hidden until the pointer is over it.
fn watching_solo(s: &mut App) {
    use crate::streaming::Phase;
    watch(s, &[("s1", 2, "Mara’s screen", Phase::Receiving)]);
}

fn watching_solo_hover(s: &mut App) {
    watching_solo(s);
    s.ui.streams_hover = true;
}

/// A lone stream in a wide window with the chat folded away, its sound turned up and evened out,
/// while streams you haven't joined are hidden: render at `--size 2560x1440 --scale 1`.
fn watching_solo_wide(s: &mut App) {
    use crate::streaming::Phase;
    watch(s, &[("s1", 2, "Screen share", Phase::Receiving)]);
    let streaming = &mut s.server_mut().streaming;
    streaming.set_volume("s1", 175);
    if !streaming.evened("s1") {
        streaming.toggle_even_out("s1");
    }
    s.stream_view.hide_unjoined = true;
    s.chat_options.hidden = true;
    s.ui.streams_hover = true;
}

fn watching_solo_wide_light(s: &mut App) {
    watching_solo_wide(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// A usual evening, for the frame around the picture: one server whose channels are mostly empty,
/// your share running while you watch a friend's, caffeine beside names, and the log and the chat
/// folded away. Render at `--size 2560x1440 --scale 1` as well as at the usual size.
fn evening(s: &mut App) {
    watching_solo_wide(s);
    s.chat_options.layout = chat::Layout::Feed;
    s.chat_options.tab_bar = chat::TabBar::Grouped;
    server_log_lines(s);
    s.log_pane.collapsed = true;
    let now = chrono::Utc::now().timestamp();
    s.monster.cans.push(crate::monster::Can {
        id: 1,
        flavour: "ultra-white".into(),
        at: now - 7 * 3600,
        rarity: crate::monster::Rarity::Common,
        seed: 0,
    });
    s.levels.set("uid-2", vec![now - 9 * 3600]);
    let place = |id, name: &str, members| client::Channel {
        id,
        name: name.into(),
        members,
        members_visible: true,
        join_access: client::JoinAccess::Allowed,
        ..client::Channel::default()
    };
    let own = place(
        2,
        "Night shift",
        vec![
            member(1, "Jan", true, false),
            member(2, "Mara", false, false),
            member(3, "Jukebox | Late night radio", false, false),
        ],
    );
    s.server_mut().state.channels = vec![
        place(1, "Lobby", vec![member(4, "Ines", false, true)]),
        own.clone(),
        place(3, "Gym", Vec::new()),
        place(4, "Reading room", Vec::new()),
        place(5, "Music", Vec::new()),
        place(6, "AFK", Vec::new()),
    ];
    s.server_mut().state.current = Some(own);
    s.server_mut().streaming.streamers.insert(2);
    share_sources(s);
    add_share(
        s,
        crate::streaming::publishing::Status {
            key: 1,
            source: "Main screen".into(),
            access: crate::streaming::publishing::Access::Public,
            viewers: vec![(2, "Mara".into(), true)],
            ..live_share()
        },
    );
}

fn evening_light(s: &mut App) {
    evening(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The evening as it looks most of the time: watching a friend's screen with your microphone
/// muted and nothing of your own shared, so going live is one click above the voice buttons,
/// and a music bot you turned down, which its row doesn't show, sits in the channel under a name
/// too long for the row.
/// Render at `--size 2560x1440 --scale 1`.
fn evening_watching(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    evening(s);
    s.server_mut().streaming.sharing.shares.clear();
    s.server_mut().muted = true;
    s.level = 0.0;
    s.server_mut().transmitting = false;
    for channel in &mut s.server_mut().state.channels {
        if channel.id == 1 {
            channel.members.clear();
        }
        for member in &mut channel.members {
            if member.id == 2 {
                member.mic_muted = true;
            }
        }
    }
    s.user_audio.insert(
        "uid-3".into(),
        settings::UserAudio {
            volume_percent: 40,
            ..settings::UserAudio::default()
        },
    );
    s.ui.quick_sources = vec![ShareSource {
        kind: SourceKind::Screen(Some(0)),
        name: "Main screen".into(),
    }];
}

/// The evening with the stream on the stage playing: a made-up 1080p picture that moves 30 times
/// a second, the way a decoder hands its own over. For measuring what a running stream costs the
/// window (see docs/streaming.md); a still shows its first picture.
fn stream_playing(s: &mut App) {
    evening_watching(s);
    let streaming = &s.server().streaming;
    let Some(watched) = streaming.watches().next() else {
        return;
    };
    let surface = streaming.surfaces.get(watched.slot).clone();
    let generation = watched.generation;
    static PICTURES: LazyLock<[std::sync::Arc<dyn crate::streaming::Planes>; 4]> =
        LazyLock::new(|| std::array::from_fn(crate::streaming::moving_picture));
    let mut show = {
        let mut next = PICTURES.iter().cloned().cycle();
        move || surface.publish_planes(generation, (1920, 1080), next.next().unwrap(), 0.0)
    };
    show();
    if !super::headless() {
        std::thread::spawn(move || {
            let mut due = std::time::Instant::now();
            loop {
                due += std::time::Duration::from_nanos(1_000_000_000 / 30);
                std::thread::sleep(due.saturating_duration_since(std::time::Instant::now()));
                show();
            }
        });
    }
    s.server_mut().streaming.sync_frame();
}

/// The same while you talk, with your microphone's level showing.
fn evening_talking(s: &mut App) {
    evening_watching(s);
    s.server_mut().muted = false;
    s.level = 0.3;
    s.server_mut().transmitting = true;
    s.server_mut().talking = [1].into();
}

/// Later the same evening: Ines, Theo and Kai came over from the lobby, and all but the music
/// bot show something. The four streams side by side, with your own microphone on.
fn evening_four(s: &mut App) {
    use crate::streaming::Phase;
    evening_talking(s);
    let server = s.server_mut();
    let own = server
        .state
        .channels
        .iter_mut()
        .find(|channel| channel.id == 2)
        .expect("the evening has its channel");
    own.members.extend([
        member(4, "Ines", false, false),
        member(5, "Theo", false, false),
        member(6, "Kai", false, true),
    ]);
    server.state.current = Some(own.clone());
    server.streaming.streamers.extend([4, 5, 6]);
    server.talking = [1, 5].into();
    play(
        s,
        &[
            ("s1", 2, "Screen share", Phase::Receiving),
            ("s2", 5, "Screen share", Phase::Receiving),
            ("s3", 4, "Screen share", Phase::Receiving),
            ("s4", 6, "Screen share", Phase::Receiving),
        ],
    );
}

/// The evening with a few lines said in the channel and the chat folded away.
fn evening_chat_hidden(s: &mut App) {
    use chat::Scope;
    evening_watching(s);
    for (own, from, text, time) in [
        (
            false,
            "Mara",
            "stream is up, tell me if it stutters",
            "21:04",
        ),
        (true, "Jan", "looks clean, 60 fps here", "21:05"),
        (
            false,
            "Mara",
            "boss notes are at https://notes.zirkumflex.io/vault",
            "21:06",
        ),
        (false, "Mara", "pulling in two minutes", "21:07"),
    ] {
        say(s, Scope::Channel, own, from, "Night shift", text, time);
    }
    s.chat_options.hidden = true;
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
}

/// A private message arrives: it shows on the stage's corner.
fn evening_chat_private(s: &mut App) {
    evening_chat_hidden(s);
    let entry = say(
        s,
        mara(),
        false,
        "Mara",
        "Mara",
        "you coming? we're about to pull",
        "21:12",
    );
    chat_toast(s, entry);
}

/// The message has gone again unanswered: the chat's button stays on the corner and counts it.
fn evening_chat_waiting(s: &mut App) {
    evening_chat_private(s);
    s.ui.chat_toast = None;
    s.ui.streams_hover = false;
}

/// The chat opened over the stage's corner. The picture stands where it stood.
fn evening_chat_open(s: &mut App) {
    evening_chat_hidden(s);
    s.chat_options.hidden = false;
    s.ui.chat_input.focused = true;
}

fn evening_chat_open_light(s: &mut App) {
    evening_chat_open(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The log and the chat open at once, each in its own place.
fn evening_chat_log(s: &mut App) {
    evening_chat_open(s);
    s.log_pane.collapsed = false;
}

/// The same evening in full screen, with the pointer over the picture: the voice buttons head
/// the stream's bar.
fn evening_fullscreen(s: &mut App) {
    evening_chat_hidden(s);
    s.ui.fullscreen = Some(s.server().streaming.arrangement());
    s.ui.window_fullscreen = true;
}

/// Muted on the server whose stream fills the screen, while another one hears you.
fn evening_fullscreen_heard_elsewhere(s: &mut App) {
    evening_fullscreen(s);
    s.server_mut().muted = true;
    let raid = another_server(s, "Raid Night", "raid.example");
    s.session_mut(raid).expect("just added").muted = false;
}

/// The menu behind the stream bar's three dots.
fn evening_more(s: &mut App) {
    evening_chat_hidden(s);
    s.ui.stream_menu = Some(super::StreamMenu::Stream("s1".into()));
}

/// Your friend streams and nobody watches yet: the stage offers it, and your own screen.
fn evening_live(s: &mut App) {
    evening_chat_hidden(s);
    s.server_mut().streaming.reset();
    s.server_mut().streaming.catalog = vec![crate::streaming::StreamInfo {
        id: "s1".into(),
        publisher: 2,
        name: "Screen share".into(),
        viewers: 0,
        has_audio: true,
        server_relayed: false,
    }];
    s.server_mut().streaming.streamers.insert(2);
}

/// Nobody streams at all.
fn evening_quiet(s: &mut App) {
    evening_chat_hidden(s);
    s.server_mut().streaming.reset();
}

/// The same with your PC's sound switched on for the next share.
fn evening_quiet_sound(s: &mut App) {
    evening_quiet(s);
    s.share_defaults.audio = true;
}

/// The server's name pressed: the saved servers, each a press from connected.
fn evening_server_switch(s: &mut App) {
    evening_chat_hidden(s);
    s.ui.servers_menu = Some(super::ServersMenu::Name);
}

fn evening_watching_light(s: &mut App) {
    evening_watching(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Your share's name pressed: who watches it, and the way to its settings.
fn evening_share_open(s: &mut App) {
    evening(s);
    let key = first_share(s).key;
    s.ui.share_menu = Some(super::ShareMenu::Share(key));
}

/// The + beside Live pressed: another screen and the camera, each a press from going live.
fn evening_share_another(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    evening(s);
    first_share(s).kind = Some(SourceKind::Screen(Some(1)));
    let source = |kind, name: &str| ShareSource {
        kind,
        name: name.into(),
    };
    s.ui.quick_sources = vec![source(SourceKind::Screen(Some(1)), "Main screen")];
    s.server_mut().streaming.sharing.sources = vec![
        source(SourceKind::Screen(Some(1)), "Main screen"),
        source(SourceKind::Screen(Some(2)), "Screen 2"),
        source(SourceKind::Window(7), "Code — flexspeak"),
        source(SourceKind::Camera("desk".into()), "Camera · Logitech BRIO"),
    ];
    s.ui.share_menu = Some(super::ShareMenu::Another);
}

/// Two shares, and the second one's name pressed.
fn sharing_two_open(s: &mut App) {
    sharing_two(s);
    s.ui.share_menu = Some(super::ShareMenu::Share(2));
}

/// A private share's name pressed, with someone asking to watch.
fn sharing_open(s: &mut App) {
    sharing(s);
    s.ui.share_menu = Some(super::ShareMenu::Share(1));
}

fn evening_share_open_light(s: &mut App) {
    evening_share_open(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The same with a game running, so there are two ways to go live with one click.
fn evening_game(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    evening_watching(s);
    s.ui.quick_sources.push(ShareSource {
        kind: SourceKind::Window(2),
        name: "Counter-Strike 2".into(),
    });
}

/// The same with the server log open under the channels.
fn evening_log(s: &mut App) {
    evening_watching(s);
    s.log_pane.collapsed = false;
}

/// Nothing in the log yet, so the sidebar has no log under the channels.
fn evening_no_log(s: &mut App) {
    evening_watching(s);
    s.server_mut().log = Default::default();
}

/// Channels folded away, yours among them: each says how many people it holds.
fn channel_tree_folded(s: &mut App) {
    evening(s);
    s.server_mut().collapsed_channels = [1, 2].into();
}

/// The same with a second server, whose rail then stays open at the window's edge.
fn evening_servers(s: &mut App) {
    evening(s);
    let id = add_session(s, "Friday Squad", "friday.example.net");
    if let Some(session) = s.sessions.iter_mut().find(|session| session.id == id) {
        session.connected = true;
    }
}

/// The stream fills the screen: no header, sidebar, chat or status bar, its bar on hover.
fn watching_fullscreen(s: &mut App) {
    watching_solo_hover(s);
    s.ui.fullscreen = Some(s.server().streaming.arrangement());
    s.ui.window_fullscreen = true;
}

/// The other stream tucked away: the watched one fills the pane, a tab brings the other back.
fn watching_others_hidden(s: &mut App) {
    watching(s);
    s.server_mut().streaming.others_hidden = true;
}

fn watching_others_hidden_hover(s: &mut App) {
    watching_others_hidden(s);
    s.ui.streams_hover = true;
}

fn watching(s: &mut App) {
    use crate::streaming::Phase;
    watch(s, &[("s1", 2, "Mara’s screen", Phase::Receiving)]);
    s.server_mut()
        .streaming
        .catalog
        .push(crate::streaming::StreamInfo {
            id: "s2".into(),
            publisher: 4,
            name: "Ines’s game".into(),
            viewers: 1,
            has_audio: false,
            server_relayed: false,
        });
}

fn watching_light(s: &mut App) {
    watching(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Right after pressing Watch on the second stream: it starts small and the first stays large.
fn watching_second(s: &mut App) {
    use crate::streaming::{Event, Phase};
    watching(s);
    let stream = s.server().streaming.catalog.last().unwrap().clone();
    let generation = s.server_mut().streaming.surfaces.get(1).begin();
    s.server_mut().streaming.update(Event::State {
        generation,
        slot: 1,
        stream,
        phase: Phase::Negotiating,
        detail: String::new(),
    });
}

fn watching_second_light(s: &mut App) {
    watching_second(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Five watched and more on offer than share the pane, so the grid scrolls in pairs.
fn watching_crowded(s: &mut App) {
    watching_five(s);
    for id in 0..8 {
        s.server_mut()
            .streaming
            .catalog
            .push(crate::streaming::StreamInfo {
                id: format!("extra-{id}"),
                publisher: 4,
                name: format!("Screen {id}"),
                viewers: 1,
                has_audio: false,
                server_relayed: false,
            });
    }
}

/// A 2560x1440 source shrunk into the stage: one-pixel lines show whether downscaling
/// averages them or aliases.
fn watching_1440p(s: &mut App) {
    watching(s);
    let surface = s.server().streaming.surfaces.get(0).clone();
    let Some(frame) = surface.latest() else {
        return;
    };
    static DRAWN: Drawn = Drawn::new();
    publish_once(&surface, frame.generation, &DRAWN, sharp_picture);
    s.server_mut().streaming.sync_frame();
}

/// Lines one pixel wide, which show whether a picture is drawn sharp.
fn sharp_picture() -> crate::streaming::Image {
    let (width, height) = (2560_u32, 1440_u32);
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            // Alternating one-pixel columns on the left, rows on the right, a grid below.
            let line = if y >= height / 2 {
                x % 8 == 0 || y % 8 == 0
            } else if x < width / 2 {
                x % 2 == 0
            } else {
                y % 2 == 0
            };
            let v = if line { 235 } else { 30 };
            pixels.extend([v, v, v, 255]);
        }
    }
    crate::streaming::Image {
        width,
        height,
        pixels,
    }
}

/// Streams running in the channel that you haven't joined.
/// Hide streams you haven't joined with one friend live: watching them leads, and going live
/// yourself steps back.
fn streams_live_one(s: &mut App) {
    share_quick(s);
    streams_live_hidden(s);
    s.server_mut().streaming.catalog.truncate(1);
}

/// Hide streams you haven't joined, watching nothing: the pane names who is live instead.
fn streams_live_hidden(s: &mut App) {
    streams_live(s);
    s.stream_view.hide_unjoined = true;
}

/// Hide streams you haven't joined, watching one: it fills the pane on its own.
fn watching_hide_unjoined(s: &mut App) {
    watching(s);
    s.stream_view.hide_unjoined = true;
}

/// The same with the pointer over it: the others wait above the bar, one click from joining.
fn watching_hide_unjoined_hover(s: &mut App) {
    watching_hide_unjoined(s);
    s.ui.streams_hover = true;
}

/// Hide streams you haven't joined, watching two: they share the stage, the third is a button.
fn watching_two_hide_unjoined(s: &mut App) {
    use crate::streaming::Phase;
    watch(
        s,
        &[
            ("s1", 2, "Mara’s screen", Phase::Receiving),
            ("s3", 3, "Theo’s window", Phase::Receiving),
        ],
    );
    s.server_mut()
        .streaming
        .catalog
        .push(crate::streaming::StreamInfo {
            id: "s2".into(),
            publisher: 4,
            name: "Ines’s game".into(),
            viewers: 1,
            has_audio: false,
            server_relayed: false,
        });
    s.stream_view.hide_unjoined = true;
}

fn streams_live(s: &mut App) {
    connected(s);
    for (id, publisher, name, viewers, has_audio) in [
        ("s2", 4, "Ines’s game", 1, false),
        ("s3", 3, "Theo’s window", 0, true),
    ] {
        s.server_mut()
            .streaming
            .catalog
            .push(crate::streaming::StreamInfo {
                id: id.into(),
                publisher,
                name: name.into(),
                viewers,
                has_audio,
                server_relayed: false,
            });
    }
}

/// Your own share running while you watch someone else's.
fn sharing_watching(s: &mut App) {
    watching(s);
    share_sources(s);
    add_share(
        s,
        crate::streaming::publishing::Status {
            key: 1,
            viewers: vec![(2, "Mara".into(), true)],
            ..live_share()
        },
    );
}

fn watching_grid(s: &mut App) {
    use crate::streaming::Phase;
    watch(
        s,
        &[
            ("s1", 2, "Mara’s screen", Phase::Receiving),
            ("s2", 4, "Ines’s game", Phase::Negotiating),
            ("s3", 3, "Theo’s window", Phase::Requesting),
        ],
    );
}

/// Every stream playing: pictures fill their boxes, no bar under them.
fn watching_grid_live(s: &mut App) {
    use crate::streaming::Phase;
    watch(
        s,
        &[
            ("s1", 2, "Mara’s screen", Phase::Receiving),
            ("s2", 4, "Ines’s game", Phase::Receiving),
            ("s3", 3, "Theo’s window", Phase::Receiving),
        ],
    );
}

/// Three streams playing with the chat folded away: render at `--size 2000x1100`, a wide pane.
fn multiview_three(s: &mut App) {
    use crate::streaming::Phase;
    watch(
        s,
        &[
            ("s1", 2, "Mara’s camera", Phase::Receiving),
            ("s2", 4, "Ines’s game", Phase::Receiving),
            ("s3", 3, "Theo’s camera", Phase::Receiving),
        ],
    );
    s.chat_options.hidden = true;
}

/// Four streams playing with the chat folded away, the fourth a 4:3 camera.
fn multiview_four(s: &mut App) {
    use crate::streaming::Phase;
    watch(
        s,
        &[
            ("s1", 2, "Mara’s camera", Phase::Receiving),
            ("s2", 4, "Ines’s game", Phase::Receiving),
            ("s3", 3, "Theo’s camera", Phase::Receiving),
            ("s4", 5, "Kai’s screen", Phase::Receiving),
        ],
    );
    s.chat_options.hidden = true;
}

/// Four streams full screen as the grid lays them out: nothing else on the screen.
fn multiview_fullscreen(s: &mut App) {
    multiview_four(s);
    s.ui.fullscreen = Some(s.server().streaming.arrangement());
    s.ui.window_fullscreen = true;
}

/// Four streams full screen with the pointer moving over them: the stage's tools float.
fn multiview_fullscreen_hover(s: &mut App) {
    multiview_fullscreen(s);
    s.ui.streams_hover = true;
}

/// More streams than the pane holds: the grid scrolls in pairs.
fn streams_crowded(s: &mut App) {
    connected(s);
    let base = s.server().streaming.catalog[0].clone();
    for id in 0..12 {
        s.server_mut()
            .streaming
            .catalog
            .push(crate::streaming::StreamInfo {
                id: format!("extra-{id}"),
                name: format!("Screen {id}"),
                ..base.clone()
            });
    }
}

/// The same in a light palette: full screen still sits on the dark the pictures do.
fn multiview_fullscreen_light(s: &mut App) {
    multiview_fullscreen(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The pointer over a small tile under the large stream: its name and sound float over it.
fn multiview_strip_hover(s: &mut App) {
    multiview_three_below(s);
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("s1".into());
}

/// The pointer over the large stream: the handle that folds the small ones away stands between
/// them.
fn multiview_fold_beside(s: &mut App) {
    multiview_three_beside(s);
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("s2".into());
}

/// The same with the small ones below.
fn multiview_fold_below(s: &mut App) {
    multiview_fold_beside(s);
    s.server_mut().streaming.strip = crate::streaming::Strip::Below;
}

/// The same with the chat open as tall as it goes, over the small streams and the handle's place.
fn multiview_fold_chat(s: &mut App) {
    multiview_fold_beside(s);
    s.chat_options.hidden = false;
    s.chat_height = Some(5000);
}

/// The small ones folded away from beside the large one: the handle is at the pane's edge.
fn multiview_folded_beside(s: &mut App) {
    multiview_fold_beside(s);
    s.server_mut().streaming.others_hidden = true;
}

/// Folded away from below it: the handle is above the bar.
fn multiview_folded_below(s: &mut App) {
    multiview_fold_below(s);
    s.server_mut().streaming.others_hidden = true;
}

/// Folded away with the chat open over the edge the handle is at.
fn multiview_folded_chat(s: &mut App) {
    multiview_fold_chat(s);
    s.server_mut().streaming.others_hidden = true;
}

fn multiview_folded_fullscreen(s: &mut App) {
    multiview_fold_beside(s);
    s.ui.fullscreen = Some(s.server().streaming.arrangement());
    s.ui.window_fullscreen = true;
    s.server_mut().streaming.others_hidden = true;
}

fn multiview_folded_light(s: &mut App) {
    multiview_folded_beside(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// One small stream put away: the others take its room, and a button in the header has it.
fn multiview_hidden_one(s: &mut App) {
    multiview_four(s);
    s.server_mut().streaming.focused = Some("s2".into());
    s.server_mut().streaming.hide("s3");
}

/// Two put away, and the list that brings them back.
fn multiview_hidden_menu(s: &mut App) {
    multiview_hidden_one(s);
    s.server_mut().streaming.hide("s4");
    s.ui.stream_menu = Some(super::StreamMenu::Hidden);
}

/// The grid without the one put away, and the pointer over another, whose bar has the button.
fn multiview_hidden_grid(s: &mut App) {
    multiview_four(s);
    s.server_mut().streaming.show_grid();
    s.server_mut().streaming.hide("s3");
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("s1".into());
}

/// The same button in full screen, on the toolbar that floats over the streams.
fn multiview_hidden_fullscreen(s: &mut App) {
    multiview_hidden_one(s);
    s.ui.fullscreen = Some(s.server().streaming.arrangement());
    s.ui.window_fullscreen = true;
    s.ui.streams_hover = true;
}

/// The pointer over a stream you haven't joined, beside the one you watch.
fn multiview_offer_hover(s: &mut App) {
    watching(s);
    s.stream_view.hide_unjoined = false;
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("s2".into());
}

/// The wheel turning a small tile's sound: its bar says how loud it is meanwhile.
fn multiview_strip_turned(s: &mut App) {
    multiview_strip_hover(s);
    s.server_mut().streaming.set_volume("s1", 85);
    s.ui.bar_hold = Some(super::BarHold {
        of: super::StreamMenu::Stream("s1".into()),
        until: std::time::Instant::now() + std::time::Duration::from_secs(600),
        volume: true,
    });
}

/// A right-click on a small tile: everything its little bar has no room for.
fn multiview_strip_menu(s: &mut App) {
    multiview_strip_hover(s);
    s.server_mut().streaming.strip = crate::streaming::Strip::Beside;
    s.ui.stream_menu = Some(super::StreamMenu::Stream("s1".into()));
    s.ui.stream_menu_at = Some(rune::PointerPress {
        x: 1010.0,
        y: 350.0,
    });
}

/// A right-click on a stream you haven't joined.
fn watching_offer_menu(s: &mut App) {
    watching(s);
    if let Some(stream) = s.server_mut().streaming.catalog.last_mut() {
        stream.publisher = 3;
        stream.name = "Theo’s game".into();
    }
    s.stream_view.hide_unjoined = false;
    s.server_mut().streaming.strip = crate::streaming::Strip::Beside;
    s.ui.stream_menu = Some(super::StreamMenu::Offer("s2".into()));
    s.ui.stream_menu_at = Some(rune::PointerPress {
        x: 1010.0,
        y: 440.0,
    });
}

/// The same in a light palette.
fn multiview_strip_hover_light(s: &mut App) {
    multiview_strip_hover(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Three streams with one on the stage and the others below it, in a wide pane.
fn multiview_three_below(s: &mut App) {
    multiview_three(s);
    s.server_mut().streaming.focused = Some("s2".into());
}

/// Three streams with one on the stage and the others beside it, in a wide pane.
fn multiview_three_beside(s: &mut App) {
    multiview_three_below(s);
    s.server_mut().streaming.strip = crate::streaming::Strip::Beside;
}

/// The pointer over one stream in the grid: its bar floats over the bottom of its picture.
fn watching_grid_hover(s: &mut App) {
    watching_grid_live(s);
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("s2".into());
}

/// The pointer over the stream on the stage: its bar floats over its picture.
fn watching_grid_hover_light(s: &mut App) {
    watching_grid_hover(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

fn watching_focus_hover(s: &mut App) {
    watching_grid_live(s);
    s.server_mut().streaming.focused = Some("s1".into());
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("s1".into());
}

fn watching_focus(s: &mut App) {
    watching_grid(s);
    s.server_mut().streaming.focused = Some("s2".into());
    s.server_mut().streaming.set_volume("s2", 40);
}

/// One watched stream's picture reads as `media`.
fn stream_media(s: &mut App, slot: usize, media: crate::streaming::health::Media) {
    if let Some(watch) = s
        .server_mut()
        .streaming
        .watching
        .iter_mut()
        .find(|watch| watch.slot == slot)
    {
        watch.stats.media = media;
    }
}

/// A poor reading that has lasted past the hold, so it shows.
fn poor_reading() -> usage::ConnectionUsage {
    usage::ConnectionUsage {
        ping_ms: Some(240.0),
        ping_deviation_ms: Some(60.0),
        packet_loss_in: Some(6.0),
        packet_loss_out: Some(4.0),
        ..Default::default()
    }
}

fn steady(health: usage::Health) -> usage::SteadyHealth {
    let mut steady = usage::SteadyHealth::default();
    let now = Instant::now();
    steady.update(health, now - Duration::from_secs(10));
    steady.update(health, now);
    steady
}

/// Your own connection struggles too: the stream's trouble is put on your side.
fn watching_trouble_yours(s: &mut App) {
    watching_solo(s);
    s.server_mut().connection_usage = poor_reading();
    s.server_mut().connection_health = steady(usage::Health::Poor);
    stream_media(s, 0, crate::streaming::health::Media::Choppy);
}

/// Mara's connection to the server struggles: the trouble is put on the streamer's side.
fn watching_trouble_streamer(s: &mut App) {
    watching_solo(s);
    s.server_mut().client_usage.insert(
        2,
        Ok(usage::ServerUsage::preview(poor_reading(), Instant::now())),
    );
    s.server_mut()
        .client_health
        .insert(2, steady(usage::Health::Poor));
    stream_media(s, 0, crate::streaming::health::Media::Choppy);
}

/// Both server connections are fine, yet the stream stutters.
fn watching_trouble_between(s: &mut App) {
    watching_solo(s);
    stream_media(s, 0, crate::streaming::health::Media::Choppy);
}

/// The connection is alive but no new picture arrives.
fn watching_trouble_paused(s: &mut App) {
    watching_solo(s);
    stream_media(s, 0, crate::streaming::health::Media::Paused);
}

/// Frames arrive but this computer drops them.
fn watching_trouble_computer(s: &mut App) {
    watching_solo(s);
    stream_media(s, 0, crate::streaming::health::Media::Decoding);
}

/// The picture stutters because far fewer pictures than usual are sent, though both
/// connections are fine.
fn watching_trouble_fewer(s: &mut App) {
    watching_solo(s);
    stream_media(s, 0, crate::streaming::health::Media::Sparse);
}

/// A stream that broke off by itself and is about to be tried again.
fn watching_reconnecting(s: &mut App) {
    watching_solo(s);
    s.server_mut().streaming.hold("s1");
}

/// The same for the large one of three, which keeps its place.
fn multiview_reconnecting(s: &mut App) {
    multiview_three_below(s);
    s.server_mut().streaming.hold("s2");
}

/// The connection dropped and is trying to recover; neither side's server link explains it.
fn watching_trouble_reconnecting(s: &mut App) {
    watching_solo(s);
    stream_media(s, 0, crate::streaming::health::Media::Reconnecting);
}

fn watching_trouble_streamer_reconnecting(s: &mut App) {
    watching_trouble_streamer(s);
    stream_media(s, 0, crate::streaming::health::Media::Reconnecting);
}

/// With the pointer over the streams, the sign steps below the floating toolbar.
fn watching_trouble_hover(s: &mut App) {
    watching_trouble_yours(s);
    s.ui.streams_hover = true;
}

/// Trouble on a small tile under the stage shows the sign alone.
fn watching_trouble_thumbnail(s: &mut App) {
    watching_five_below(s);
    stream_media(s, 2, crate::streaming::health::Media::Paused);
    stream_media(s, 1, crate::streaming::health::Media::Choppy);
}

/// A quiet streamer turned up past 100%, with the bar showing.
fn watching_loud(s: &mut App) {
    watching_solo_hover(s);
    s.server_mut().streaming.set_volume("s1", 250);
}

/// Two windows Mara shares, both with her computer's sound: one muted, the pointer over it,
/// while the other plays at full volume, evened out by its own button.
fn watching_same_streamer(s: &mut App) {
    use crate::streaming::Phase;
    watch(
        s,
        &[
            ("s1", 2, "Screen share", Phase::Receiving),
            ("s2", 2, "Screen share", Phase::Receiving),
        ],
    );
    s.server_mut().streaming.toggle_mute("s2");
    s.server_mut().streaming.toggle_even_out("s1");
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("s2".into());
}

/// The same two streams in a light palette, the pointer over the one still playing and evened
/// out.
fn watching_same_streamer_light(s: &mut App) {
    watching_same_streamer(s);
    s.ui.stream_hover = Some("s1".into());
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The open "You are sharing" dialog with system audio on: quality and sound change live.
fn sharing_live_audio(s: &mut App) {
    sharing_stream_options(s);
    s.server_mut().streaming.sharing.audio = true;
    let status = first_share(s);
    status.audio_frames = 1200;
    status.audio_level = 0.4;
}

fn watching_stats(s: &mut App) {
    watching(s);
    s.server_mut().streaming.show_stats = true;
    if let Some(watch) = s.server_mut().streaming.watching.first_mut() {
        watch.stats = crate::streaming::Stats {
            codec: "VP8".into(),
            width: 1280,
            height: 720,
            fps: 29.8,
            packets: 18_204,
            decoded_frames: 1_790,
            bytes: 21_000_000,
            decoder: "libvpx".into(),
            ice_path: "host → srflx (UDP)".into(),
            ..Default::default()
        };
    }
    // A few decoded frames were replaced by newer ones before a draw showed them.
    let surface = s.server().streaming.surfaces.get(0).clone();
    for _ in 0..1_786 {
        surface.note_presented();
    }
}

fn install(s: &mut App) {
    home(s);
    s.install_offer = Some(crate::install::Offer {
        from: "/Users/jan/Downloads/Flexspeak.app".into(),
        to: "/Applications/Flexspeak.app".into(),
    });
    s.install_prompt = true;
}

/// The window's close button while connected, with the tray icon on.
fn close_prompt(s: &mut App) {
    connected(s);
    s.appearance.hide_tray_icon = false;
    s.close_prompt = true;
}

/// The same with the tray icon switched off: nowhere to hide, so Quit is the default.
fn close_prompt_no_tray(s: &mut App) {
    connected(s);
    s.appearance.hide_tray_icon = true;
    s.close_prompt = true;
}

/// Disconnect while sharing live asks first.
fn disconnect_sharing(s: &mut App) {
    sharing(s);
    s.disconnect_prompt = s.active;
}

fn password(s: &mut App) {
    connected(s);
    s.server_mut().password_channel = Some(3);
}

/// The server refused to let you in without its password.
fn server_password(s: &mut App) {
    home(s);
    s.server_password_prompt = Some(crate::ServerPasswordPrompt {
        index: 0,
        title: "Zirkumflex".into(),
        ..Default::default()
    });
    s.ui.prompt_password.focused = true;
}

/// The password tried was wrong: the prompt stays with a reason.
fn server_password_wrong(s: &mut App) {
    server_password(s);
    if let Some(prompt) = &mut s.server_password_prompt {
        prompt.error = Some("That password wasn't accepted.".into());
    }
}

/// A saved server that never answered: the strip offers to try again.
fn alert(s: &mut App) {
    home(s);
    s.alerts.raise_at(
        "ts.zirkumflex.io",
        Some("Zirkumflex".into()),
        Source::Connection,
        "The server did not answer within 10 seconds. Check the address and your network, then try again.",
    );
}

/// Kicked from a server: back on the saved servers, with a way back in.
fn alert_dropped(s: &mut App) {
    home(s);
    s.alerts.raise_at(
        "ts.zirkumflex.io",
        Some("Zirkumflex".into()),
        Source::Dropped,
        "TeamSpeak connection failed: You were kicked from the server: Take a break",
    );
}

/// Kicked: the strip says so and offers no Reconnect.
fn alert_kicked(s: &mut App) {
    home(s);
    s.alerts.raise_refused_at(
        "ts.zirkumflex.io",
        Some("Zirkumflex".into()),
        Source::Dropped,
        crate::client::Refusal::Kicked.sentence(),
        "TeamSpeak connection failed: Connection aborted",
        false,
    );
}

const FALLBACK: &str = "“Arctis Nova 7” isn't connected, so you hear everyone through “Speakers (Realtek Audio)” until it's back.";

/// Headphones unplugged mid-call: still connected, playing through the speakers.
fn alert_audio_fallback(s: &mut App) {
    connected(s);
    s.alerts.raise(Source::AudioFallback, FALLBACK);
}

fn alert_no_audio(s: &mut App) {
    connected(s);
    s.alerts.raise(
        Source::Audio,
        "No playback device is connected. You stay connected, and Flexspeak picks your audio up again as soon as a device works.",
    );
}

const TAKEN: &str = "Another app is using Ctrl+Shift+M, so the mute shortcut is off. Flexspeak takes it as soon as it's free.";

/// Launched while another app holds a shortcut: the other shortcuts work.
fn alert_shortcut_taken(s: &mut App) {
    connected(s);
    s.alerts.raise(Source::Shortcuts, TAKEN);
}

fn alert_several(s: &mut App) {
    alert_shortcut_taken(s);
    s.alerts.raise(Source::AudioFallback, FALLBACK);
    let id = s.active.expect("connected").0;
    for _ in 0..2 {
        s.alerts.raise_in(
            id,
            None,
            Source::Poke,
            "That client is no longer on the server.",
        );
    }
}

/// A long detail, cut to fit the card.
fn alert_details(s: &mut App) {
    home(s);
    s.alerts.raise(
        Source::SettingsLoad,
        "expected `,` or `}` at line 14 column 3 in settings.json. The file was not changed. \
         Repair it and Reload, or Save to replace it with the values shown.",
    );
}

fn settings_error_log_empty(s: &mut App) {
    settings_at(s, SettingsPage::Errors);
}

/// Debug logging on, and a diagnostics bundle just saved for a bug report.
fn settings_diagnostics_debug(s: &mut App) {
    settings_at(s, SettingsPage::Errors);
    s.debug_logging = true;
    s.diagnostics_path =
        Some("/Users/jan/Downloads/flexspeak-diagnostics-20261113-142210.zip".into());
}

/// A session where a few things went wrong: some recovered, one repeated.
fn settings_error_log(s: &mut App) {
    connected(s);
    let id = s.active.expect("connected").0;
    s.alerts.raise(Source::Shortcuts, TAKEN);
    s.alerts.recover(Source::Shortcuts);
    s.alerts.raise(Source::AudioFallback, FALLBACK);
    s.alerts.raise(Source::AudioFallback, FALLBACK);
    s.alerts.recover(Source::AudioFallback);
    s.alerts.raise_at(
        "ts.zirkumflex.io",
        Some("Zirkumflex".into()),
        Source::Dropped,
        "TeamSpeak connection failed: The server closed the connection.",
    );
    s.alerts.recover_at("ts.zirkumflex.io");
    for _ in 0..3 {
        s.alerts.raise_in(
            id,
            None,
            Source::Poke,
            "That client is no longer on the server.",
        );
    }
    s.alerts = {
        // Their notices are long gone; only the log remains.
        let mut alerts = std::mem::take(&mut s.alerts);
        for incident in alerts
            .visible()
            .iter()
            .map(|incident| incident.id)
            .collect::<Vec<_>>()
        {
            alerts.dismiss(incident);
        }
        alerts
    };
    s.settings_path = Some("/Users/jan/Library/Application Support/Flexspeak/settings.json".into());
    s.log_folder = Some("/Users/jan/Library/Application Support/Flexspeak/logs".into());
    s.open_settings(SettingsPage::Errors);
}

/// Over Settings, the cards move to the bottom corner, clear of its header.
fn alert_settings(s: &mut App) {
    settings_shortcuts(s);
    s.alerts.raise(Source::Shortcuts, TAKEN);
}

const RUNNING: Build = Build {
    major: 0,
    minor: 1,
    patch: 0,
    number: 25,
};

/// A release build that has found build 26. Nothing is fetched; the scene only sets state.
fn with_update(s: &mut App, phase: Phase) {
    let mut u = updater::Updater::new(Some(RUNNING), Ok(updater::Package::MacApp), true);
    u.release = Some(updater::Release {
        tag: "v0.1.0-build.7".into(),
        build: Build {
            number: 26,
            ..RUNNING
        },
        asset: updater::Asset {
            name: updater::MACOS_DMG.into(),
            url: String::new(),
            size: 25_237_970,
            digest: None,
            mirror: None,
        },
        checksums_url: String::new(),
        notes: Box::new(demo_notes()),
    });
    u.phase = phase;
    s.updater = u;
}

fn downloading() -> Phase {
    Phase::Downloading(Progress {
        received: 12_118_000,
        total: Some(25_237_970),
        bytes_per_second: Some(3_420_000.0),
    })
}

/// The notice with its list of what's new open under the buttons.
fn update_whats_new(s: &mut App) {
    update_available(s);
    s.ui.update_notes = true;
}

fn demo_notes() -> updater::Notes {
    updater::Notes {
        new: vec![
            "Tokyo Night, Catppuccin and Omarchy themes".into(),
            "Your own themes in the settings file".into(),
        ],
        fixed: vec!["The channel error after restarting".into()],
        changed: vec!["Shortcuts can be a single key".into()],
    }
}

fn update_available(s: &mut App) {
    home(s);
    with_update(s, Phase::Available);
}

fn update_downloading(s: &mut App) {
    connected(s);
    with_update(s, downloading());
}

fn update_ready(s: &mut App) {
    connected(s);
    with_update(s, Phase::Ready);
}

fn update_installing(s: &mut App) {
    connected(s);
    with_update(s, Phase::Installing);
}

fn update_download_failed(s: &mut App) {
    home(s);
    with_update(
        s,
        Phase::Failed {
            retry: Retry::Download,
            detail: "The download ended after 12118000 of 25237970 bytes.".into(),
        },
    );
}

fn update_install_failed(s: &mut App) {
    home(s);
    with_update(
        s,
        Phase::Failed {
            retry: Retry::Install,
            detail: "Cannot update /Applications/Flexspeak.app: Permission denied (os error 13). Check that you can write to /Applications.".into(),
        },
    );
}

/// Settings with a downloaded build waiting and the notice closed. What's New leads with the
/// waiting build's notes.
fn update_settings(s: &mut App) {
    settings_at(s, SettingsPage::Updates);
    with_update(s, Phase::Ready);
    s.updater.dismissed = true;
}

/// The same page with every earlier release listed.
fn update_settings_changelog(s: &mut App) {
    update_settings(s);
    s.ui.changelog_open = true;
}

fn update_settings_downloading(s: &mut App) {
    settings_at(s, SettingsPage::Updates);
    with_update(s, downloading());
    s.updater.auto_download = false;
    s.updater.dismissed = true;
}

/// Just launched, before the first check.
fn update_settings_first_check(s: &mut App) {
    settings_at(s, SettingsPage::Updates);
    s.updater = updater::Updater::new(Some(RUNNING), Ok(updater::Package::MacApp), true);
}

/// A failed check stays on the Settings page; nothing pops up.
fn update_check_failed(s: &mut App) {
    settings_at(s, SettingsPage::Updates);
    s.updater = updater::Updater::new(Some(RUNNING), Ok(updater::Package::MacApp), false);
    s.updater.check_error = Some("error sending request for url (https://api.github.com/repos/zirkumflex-group/flexspeak/releases/latest): dns error".into());
}

#[cfg(test)]
mod tests {
    use super::super::ShareMenu;
    use super::super::home::initials;
    use super::super::theme;
    use super::*;
    use rune::{Env, Runtime};

    fn runtime(scene: fn(&mut App), size: (f32, f32)) -> Runtime<App> {
        let mut app = App::with_devices(crate::audio::Devices::default(), None);
        scene(&mut app);
        let mut rt = shown(app, size);
        rt.on_key = Some(super::super::on_key);
        rt.frame(0.0);
        rt
    }

    thread_local! {
        /// The text a window before this one had shaped and drawn.
        static TEXT: std::cell::Cell<Option<rune::text::TextSystem>> =
            const { std::cell::Cell::new(None) };
    }

    /// A window on `app`, with the fonts and glyphs of the last one [`put_away`] on this thread.
    fn shown(app: App, size: (f32, f32)) -> Runtime<App> {
        let env = Env::new(true, 2.0);
        match TEXT.take() {
            Some(text) => Runtime::with_text(app, super::super::view, size, env, text),
            None => Runtime::new(app, super::super::view, size, env),
        }
    }

    /// Keeps a window's fonts and glyphs for the next one. The app reads its fonts and draws its
    /// glyphs once too, and a test of many scenes took most of its time doing it for each.
    fn put_away(mut rt: Runtime<App>) {
        TEXT.set(Some(std::mem::take(rt.split_state_and_text_mut().1)));
    }

    thread_local! {
        static VIEWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// The window's view, counting how often it is built.
    fn counted_view(s: &App, cx: &mut rune::Cx<App>) -> rune::El {
        VIEWS.set(VIEWS.get() + 1);
        super::super::view(s, cx)
    }

    /// The events a quiet call brings in one second, and how often they built the view.
    fn a_second_in_a_call(
        rt: &mut Runtime<App>,
        mut level: impl FnMut(u64) -> f32,
        usage: usage::ConnectionUsage,
    ) -> usize {
        let id = rt.state.active.unwrap();
        let send = |rt: &mut Runtime<App>, message| {
            rt.update(|s, tx| super::super::dispatch(s, tx, message));
            rt.frame(0.02);
        };
        VIEWS.set(0);
        for tenth in 0..10 {
            let event = client::Event::Meter {
                level: level(tenth),
                sent: tenth,
                received: tenth,
                audio_buffer_bytes: 0,
            };
            send(rt, crate::Message::Backend(id, event));
        }
        let event = client::Event::Usage {
            network: Default::default(),
            connection: usage,
        };
        send(rt, crate::Message::Backend(id, event));
        send(rt, crate::Message::UsageTick);
        VIEWS.get()
    }

    #[test]
    fn a_call_builds_the_view_once_a_second_and_the_meter_still_moves() {
        let mut app = App::with_devices(crate::audio::Devices::default(), None);
        connected(&mut app);
        let good = app.server().connection_usage;
        let mut rt = Runtime::new(app, counted_view, (1180.0, 790.0), Env::new(true, 1.0));
        run(&mut rt, 60, 1.0 / 30.0);
        // Room noise and speech alike. The tick once a second is what is left.
        let speech = |tenth: u64| 0.1 + 0.05 * tenth as f32;
        assert_eq!(a_second_in_a_call(&mut rt, speech, good), 1);
        assert_eq!(rt.state.level, speech(9), "the reading itself is kept");
        let shown = rt.state.ui.microphone_meter.get();
        assert!((shown - speech(9).sqrt()).abs() <= 1.0 / 64.0, "{shown}");
        assert_eq!(
            a_second_in_a_call(&mut rt, |t| 0.0004 + 0.00005 * t as f32, good),
            1
        );
        assert_eq!(rt.state.ui.microphone_meter.get(), 0.0, "a quiet room");

        // A server that stops answering shows at once, and so does its recovery.
        let silent = |seconds| usage::ConnectionUsage {
            server_silent_seconds: Some(seconds),
            ..good
        };
        assert_eq!(a_second_in_a_call(&mut rt, |_| 0.0, silent(2)), 1);
        assert!(a_second_in_a_call(&mut rt, |_| 0.0, silent(6)) > 1);
        assert_eq!(a_second_in_a_call(&mut rt, |_| 0.0, silent(7)), 1);
        assert!(a_second_in_a_call(&mut rt, |_| 0.0, good) > 1);

        // Statistics shows the counters, so every one of them counts there.
        rt.state.tab = Tab::Statistics;
        assert!(a_second_in_a_call(&mut rt, |_| 0.0, good) >= 10);
    }

    #[test]
    fn every_scene_builds_at_the_minimum_and_a_large_size() {
        // Hundreds of scene runs take most of the suite's time, so spread them over every core.
        let cases: Vec<_> = SCENES
            .iter()
            .flat_map(|scene| [(scene, crate::MIN_SIZE), (scene, (1400.0, 900.0))])
            .collect();
        // One at a time: neighbours in the list are alike, so fixed shares left one thread with
        // all the slow ones.
        let next = std::sync::atomic::AtomicUsize::new(0);
        let take = || cases.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    while let Some(&((name, scene), size)) = take() {
                        let mut rt = runtime(*scene, size);
                        run(&mut rt, 30, 1.0 / 30.0);
                        assert!(
                            rt.find("content").is_some(),
                            "{name} at {size:?} has no content"
                        );
                        put_away(rt);
                    }
                });
            }
        });
    }

    /// Goes about the app as a person might, only faster and at random: other scenes, Settings
    /// and its pages, the tabs, the wheel, Escape, other window sizes, and rests in between.
    fn wander(seed: u64, steps: usize) {
        let mut random = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut pick = move |n: usize| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random >> 20) as usize % n
        };
        let mut rt = runtime(SCENES[pick(SCENES.len())].1, (1180.0, 790.0));
        for _ in 0..steps {
            match pick(12) {
                0 | 1 => {
                    let scene = SCENES[pick(SCENES.len())].1;
                    rt.update(move |s, _| {
                        *s = App::with_devices(crate::audio::Devices::default(), None);
                        scene(s);
                    });
                }
                2 | 3 => {
                    let page = SettingsPage::ALL[pick(SettingsPage::ALL.len())];
                    let _ = rt.state.update(crate::Message::OpenSettings(page));
                }
                4 | 5 => {
                    let _ = rt.state.update(crate::Message::CloseSettings);
                }
                6 => {
                    let tab = [Tab::Home, Tab::Statistics, Tab::Monster][pick(3)];
                    let _ = rt.state.update(crate::Message::ShowTab(tab));
                }
                7 => {
                    let (w, h) = rt.viewport();
                    let at = (pick(w as usize) as f32, pick(h as usize) as f32);
                    rt.pointer_move(at.0, at.1);
                    rt.wheel(at.0, at.1, if pick(2) == 0 { 240.0 } else { -240.0 });
                }
                8 => {
                    rt.key(rune::KeyEvent {
                        key: rune::Key::Escape,
                        mods: rune::Mods::default(),
                    });
                }
                9 => {
                    let size = [(900.0, 600.0), (1180.0, 790.0), (1600.0, 1000.0)][pick(3)];
                    rt.set_viewport(size, 1.0 + pick(2) as f32);
                }
                _ => rt.rest(),
            }
            if pick(3) == 0 {
                rt.invalidate();
            }
            for _ in 0..1 + pick(40) {
                rt.frame(1.0 / 60.0);
            }
            if pick(4) == 0 {
                rt.rest();
            }
        }
    }

    /// Rune keeps its tables of what is on screen from frame to frame and packs them once much
    /// of the screen has gone. Build 155 stopped the app that way a second after Settings was
    /// closed: one table still held the places from before the packing.
    #[test]
    fn wandering_about_the_app_never_stops_it() {
        let number = |name: &str| {
            std::env::var(name)
                .ok()
                .and_then(|value| value.parse().ok())
        };
        let from: u64 = number("FLEXSPEAK_WANDER_FROM").unwrap_or(1);
        let walks: u64 = number("FLEXSPEAK_WANDER_WALKS").unwrap_or(24);
        let steps = number("FLEXSPEAK_WANDER_STEPS").unwrap_or(40) as usize;
        let next = std::sync::atomic::AtomicU64::new(from);
        let failed = std::sync::Mutex::new(Vec::new());
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    loop {
                        let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if seed >= from + walks {
                            break;
                        }
                        let walk = std::panic::AssertUnwindSafe(|| wander(seed, steps));
                        if std::panic::catch_unwind(walk).is_err() {
                            failed.lock().unwrap().push(seed);
                        }
                    }
                });
            }
        });
        let failed = failed.into_inner().unwrap();
        assert!(failed.is_empty(), "these walks stopped it: {failed:?}");
    }

    fn peek_at(peek: &super::super::HoverList, base: Instant, ms: u64) -> bool {
        peek.open(base + Duration::from_millis(ms))
    }

    // Sharing, and so going live with one click, only exists on Mac and Windows.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn going_live_is_offered_in_the_empty_pane_or_above_the_voice_buttons_until_you_are_live() {
        let mut rt = runtime(share_quick, (900.0, 790.0));
        settle(&mut rt);
        assert!(rt.find("go-live-0").is_some(), "the main screen");
        assert!(rt.find("go-live-1").is_some(), "the game");
        assert!(rt.find("go-live-options").is_some(), "the dialog");
        assert!(rt.find("share-screen").is_some(), "always in one place");

        // Streams fill the pane, and the row over the voice buttons still offers both.
        let mut rt = runtime(share_quick_streams, (900.0, 790.0));
        settle(&mut rt);
        assert!(rt.find("go-live").is_none());
        assert!(rt.find("share-screen").is_some(), "the main screen");
        assert!(rt.find("share-1").is_some(), "the game");

        for scene in [sharing as fn(&mut App), sharing_alone] {
            let mut rt = runtime(scene, (900.0, 790.0));
            settle(&mut rt);
            assert!(rt.find("share-screen").is_none());
            assert!(rt.find("go-live").is_none());
        }
    }

    // Sharing only exists on Mac and Windows.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn switching_the_shares_sound_moves_nothing() {
        let mut rt = runtime(share_quick, (900.0, 790.0));
        let root = temp_settings(&mut rt, "share-sound");
        settle(&mut rt);
        let places = |rt: &Runtime<App>| {
            [
                "go-live-0",
                "go-live-1",
                "go-live-options",
                "go-live-sound",
                "share-screen",
                "share-sound",
                "share-options",
            ]
            .map(|key| rect(rt, key))
        };
        let (before, sound) = (places(&rt), rt.state.share_defaults.audio);
        // The same switch in both places.
        for (button, on) in [("go-live-sound", !sound), ("share-sound", sound)] {
            click(&mut rt, button);
            assert_eq!(rt.state.share_defaults.audio, on, "{button}");
            assert_eq!(places(&rt), before, "{button}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    /// What the client was asked to do since the last look.
    fn asked(
        commands: &mut tokio::sync::mpsc::Receiver<crate::client::Command>,
    ) -> Vec<crate::client::Command> {
        std::iter::from_fn(|| commands.try_recv().ok()).collect()
    }

    /// A menu of the live bar is as wide as the bar and a gap above it.
    fn stands_on(menu: [f32; 4], bar: [f32; 4]) {
        assert_eq!([menu[0], menu[2]], [bar[0], bar[2]]);
        assert_eq!(menu[1] + menu[3] + super::super::theme::size::GAP, bar[1]);
    }

    #[test]
    fn going_live_moves_nothing_and_a_second_share_keeps_the_columns() {
        let mut rt = runtime(sharing_starting, (1180.0, 790.0));
        settle(&mut rt);
        let around = |rt: &Runtime<App>| {
            ["mute", "disconnect", "log-line", "channel-scroll"].map(|key| rect(rt, key))
        };
        let controls = |rt: &Runtime<App>| {
            ["share-preview-toggle", "share-audio-toggle", "stop-sharing"].map(|key| rect(rt, key))
        };
        let (bar, before, starting) = (rect(&rt, "live-bar"), around(&rt), controls(&rt));
        let [mute, disconnect, ..] = before;
        assert_eq!(bar[0], mute[0]);
        assert_eq!(bar[0] + bar[2], disconnect[0] + disconnect[2]);
        assert!(rt.find("share-another").is_none(), "nothing is live yet");

        first_share(&mut rt.state).live = true;
        rt.invalidate();
        settle(&mut rt);
        assert_eq!(rect(&rt, "live-bar"), bar);
        assert_eq!(around(&rt), before);
        assert_eq!(controls(&rt), starting);
        let plus = rect(&rt, "share-another");

        // A second one grows the bar upwards: the + stays beside Live, and the last line's controls
        // are where the only line's were.
        add_share(&mut rt.state, camera_share(2));
        rt.invalidate();
        settle(&mut rt);
        let grown = rect(&rt, "live-bar");
        assert_eq!(grown[1] + grown[3], bar[1] + bar[3]);
        assert_eq!(rect(&rt, "share-another")[0], plus[0]);
        let stops: Vec<_> = rt
            .elements()
            .into_iter()
            .filter(|e| e.key.as_deref() == Some("stop-sharing") && !e.exiting)
            .map(|e| e.target)
            .collect();
        assert_eq!(stops.len(), 2);
        assert_eq!(stops[0][0], starting[2][0]);
        assert_eq!(stops[1], starting[2]);

        // Without any, Share stands in the same place.
        let sharing = &mut rt.state.server_mut().streaming.sharing;
        sharing.shares.clear();
        rt.invalidate();
        settle(&mut rt);
        assert_eq!(rect(&rt, "share-bar"), bar);
        assert_eq!(around(&rt), before);
    }

    #[test]
    fn everything_about_a_running_share_is_one_press_and_its_menus_move_nothing() {
        use crate::client::Command;
        let mut rt = runtime(evening, (1180.0, 790.0));
        let (sender, mut commands) = tokio::sync::mpsc::channel(8);
        rt.state.server_mut().session = Some(sender);
        settle(&mut rt);
        let places = |rt: &Runtime<App>| {
            [
                "share-name",
                "share-preview-toggle",
                "share-audio-toggle",
                "stop-sharing",
                "share-another",
                "mute",
                "log-line",
                "channel-scroll",
            ]
            .map(|key| rect(rt, key))
        };
        let before = places(&rt);
        let bar = rect(&rt, "live-bar");

        click(&mut rt, "share-preview-toggle");
        assert!(matches!(
            asked(&mut commands)[..],
            [Command::PreviewSharing(Some(1), true)]
        ));

        click(&mut rt, "share-name");
        assert_eq!(rt.state.ui.share_menu, Some(ShareMenu::Share(1)));
        assert!(rt.find("viewer-2").is_some(), "who watches");
        assert_eq!(places(&rt), before, "the menu stands over the sidebar");
        stands_on(rect(&rt, "share-menu-1-menu"), bar);
        click(&mut rt, "manage-share");
        assert_eq!(rt.state.ui.share_menu, None);
        assert_eq!(rt.state.server().streaming.sharing.editing, Some(1));
        deliver(&mut rt, crate::Message::CloseShare);
        settle(&mut rt);

        click(&mut rt, "share-another");
        assert_eq!(rt.state.ui.share_menu, Some(ShareMenu::Another));
        assert_eq!(places(&rt), before);
        stands_on(rect(&rt, "share-menu-another-menu"), bar);
        click(&mut rt, "share-another");
        assert_eq!(rt.state.ui.share_menu, None, "a second press closes it");
        asked(&mut commands);
        click(&mut rt, "stop-sharing");
        assert!(matches!(
            asked(&mut commands)[..],
            [Command::StopSharing(Some(1))]
        ));
    }

    #[test]
    fn another_stream_starts_from_the_menu_or_leads_to_the_windows() {
        use crate::client::Command;
        use crate::streaming::publishing::{SourceGroup, SourceKind};
        let mut rt = runtime(evening_share_another, (1180.0, 790.0));
        let (sender, mut commands) = tokio::sync::mpsc::channel(8);
        rt.state.server_mut().session = Some(sender);
        settle(&mut rt);
        click(&mut rt, "share-other-1");
        assert_eq!(rt.state.ui.share_menu, None);
        match &asked(&mut commands)[..] {
            [Command::StartSharing(options)] => {
                assert_eq!(options.source.kind, SourceKind::Camera("desk".into()));
            }
            other => panic!("Unexpected commands: {other:?}"),
        }
        click(&mut rt, "share-another");
        click(&mut rt, "share-other-options");
        assert!(rt.state.server().streaming.share_open);
        assert_eq!(rt.state.ui.share_group, Some(SourceGroup::Window));
        assert_eq!(rt.state.server().streaming.sharing.selected, None);
    }

    #[test]
    fn the_menu_offers_what_is_free_and_names_it_shortly() {
        use crate::streaming::publishing::{ShareSource, SourceKind};
        let mut rt = runtime(evening_share_another, (1180.0, 790.0));
        let names = |rt: &Runtime<App>| -> Vec<String> {
            super::super::streams::other_sources(&rt.state)
                .into_iter()
                .map(|(name, _)| name)
                .collect()
        };
        // Your main screen runs already, and windows are left to the dialog.
        assert_eq!(names(&rt), ["Screen 2", "Camera"]);
        // A game stands between them, and two cameras go by their names.
        rt.state.ui.quick_sources.push(ShareSource {
            kind: SourceKind::Window(9),
            name: "Counter-Strike 2".into(),
        });
        let sharing = &mut rt.state.server_mut().streaming.sharing;
        sharing.sources.push(ShareSource {
            kind: SourceKind::Camera("lid".into()),
            name: "Camera · Built-in".into(),
        });
        assert_eq!(
            names(&rt),
            ["Screen 2", "Counter-Strike 2", "Logitech BRIO", "Built-in"]
        );
    }

    #[test]
    fn two_shares_line_up_and_the_tree_marks_who_watches() {
        let mut rt = runtime(sharing_two, (1180.0, 790.0));
        settle(&mut rt);
        assert!(rt.find("watches-you-2").is_some() && rt.find("watches-you-3").is_some());
        assert!(rt.find("watches-you-1").is_none(), "not beside yourself");
        let watches = |id| super::super::streams::watches_you(&rt.state, id);
        assert_eq!(
            watches(2).as_deref(),
            Some("Watching your screen and camera")
        );
        assert_eq!(watches(3).as_deref(), Some("Connecting to your screen"));
        assert_eq!(watches(4), None);
        let of = |key: &str| -> Vec<[f32; 4]> {
            rt.elements()
                .into_iter()
                .filter(|e| e.key.as_deref() == Some(key) && !e.exiting)
                .map(|e| e.target)
                .collect()
        };
        for key in ["share-preview-toggle", "stop-sharing"] {
            let found = of(key);
            assert_eq!(found.len(), 2, "{key}");
            assert_eq!(found[0][0], found[1][0], "{key}");
        }
        // On its own the camera has nothing to line up with, so no gap stands for its sound.
        let sharing = &mut rt.state.server_mut().streaming.sharing;
        sharing.shares.retain(|share| share.key == 2);
        rt.invalidate();
        settle(&mut rt);
        assert!(rt.find("share-audio-toggle").is_none());
        let [eye, _, wide, _] = rect(&rt, "share-preview-toggle");
        assert_eq!(eye + wide, rect(&rt, "stop-sharing")[0]);
    }

    #[test]
    fn a_shares_menu_goes_with_its_line() {
        let mut rt = runtime(sharing_two_open, (1180.0, 790.0));
        settle(&mut rt);
        assert!(rt.find("manage-share").is_some());
        // The second line's menu covers neither line.
        stands_on(rect(&rt, "share-menu-2-menu"), rect(&rt, "live-bar"));
        let sharing = &mut rt.state.server_mut().streaming.sharing;
        sharing.shares.retain(|share| share.key != 2);
        crate::ui::streams::tick(&mut rt.state, Instant::now());
        assert_eq!(rt.state.ui.share_menu, None);
        // With as many shares as can run, there is no other to add.
        rt.state.ui.share_menu = Some(ShareMenu::Another);
        for key in 2..=crate::streaming::MAX_SHARES as u64 {
            add_share(&mut rt.state, camera_share(key));
        }
        crate::ui::streams::tick(&mut rt.state, Instant::now());
        assert_eq!(rt.state.ui.share_menu, None);
        rt.invalidate();
        settle(&mut rt);
        assert!(rt.find("share-another").is_none());
    }

    #[test]
    fn a_hover_list_opens_after_a_pause_and_forgives_a_slip() {
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);
        let mut peek = super::super::HoverList::default();
        assert!(!peek.open(base));
        peek.hover(at(0), |peek| peek.strip = true);
        assert!(
            !peek_at(&peek, base, 100),
            "crossing what opens it doesn't open it"
        );
        assert!(peek_at(&peek, base, 200));

        peek.hover(at(200), |peek| peek.card = true);
        peek.hover(at(210), |peek| peek.strip = false);
        assert!(
            peek_at(&peek, base, 2000),
            "resting on the open list keeps it"
        );

        peek.hover(at(2000), |peek| peek.card = false);
        assert!(peek_at(&peek, base, 2100), "a brief slip keeps it");
        peek.hover(at(2100), |peek| peek.card = true);
        assert!(peek_at(&peek, base, 2500), "coming back keeps it");
        peek.hover(at(2500), |peek| peek.card = false);
        assert!(!peek_at(&peek, base, 2900));

        peek.hover(at(3000), |peek| peek.strip = true);
        peek.hover(at(3050), |peek| peek.strip = false);
        assert!(
            !peek_at(&peek, base, 3400),
            "leaving before the pause cancels it"
        );

        // The chat's lists are picked from all the time, so they answer sooner.
        let mut quick = super::super::HoverList::quick();
        quick.hover(at(0), |peek| peek.strip = true);
        assert!(!peek_at(&quick, base, 30), "flying across still opens none");
        assert!(peek_at(&quick, base, 60));
        quick.hover(at(100), |peek| peek.strip = false);
        assert!(peek_at(&quick, base, 250), "a slip is forgiven here too");
        assert!(!peek_at(&quick, base, 320));
    }

    #[test]
    fn the_keyboard_holds_a_hover_list_open_until_pressed_again() {
        let now = Instant::now();
        let mut peek = super::super::HoverList::default();
        peek.press();
        assert!(peek.open(now));
        assert!(peek.unpin());
        assert!(!peek.open(now));
    }

    /// Rune paints a wake only when the poll asks for something. A decoder's new picture of
    /// the same shape changes no view, so the poll has to ask for the frame that shows it.
    #[test]
    fn a_new_picture_on_screen_asks_for_the_next_frame() {
        let mut rt = runtime(watching, (1400.0, 900.0));
        rt.poll = Some(super::super::poll);
        // Only the pictures wake the window here.
        rt.state.next_usage_tick = Instant::now() + Duration::from_secs(3600);
        settle(&mut rt);
        let away = |rt: &Runtime<App>| rt.wake_deadline().map(|at| at - rt.clock());
        assert!(
            away(&rt).is_some_and(|after| after > 60.0),
            "at rest nothing is due: {:?}",
            away(&rt)
        );
        let (slot, generation) = {
            let watch = &rt.state.server().streaming.watching[0];
            (watch.slot, watch.generation)
        };
        let surface = rt.state.server().streaming.surfaces.get(slot).clone();
        publish_demo(&surface, generation, slot);
        rt.frame(1.0 / 60.0);
        assert!(
            away(&rt).is_some_and(|after| after <= 0.0),
            "a new picture asks for the next frame: {:?}",
            away(&rt)
        );
        settle(&mut rt);
        assert!(
            away(&rt).is_some_and(|after| after > 60.0),
            "once it is shown, nothing more: {:?}",
            away(&rt)
        );
        // A picture nothing draws asks for no frame.
        surface.set_shown(false);
        publish_demo(&surface, generation, slot);
        rt.frame(1.0 / 60.0);
        assert!(
            away(&rt).is_some_and(|after| after > 60.0),
            "an unseen picture waits: {:?}",
            away(&rt)
        );
    }

    #[test]
    fn one_server_has_no_rail_and_its_name_lists_the_servers() {
        use super::super::ServersMenu;
        let mut rt = runtime(connected_quiet, (900.0, 790.0));
        settle(&mut rt);
        assert!(
            rt.find("server-rail").is_none(),
            "nothing to switch between"
        );
        assert!(rt.find("servers-menu").is_none());
        click(&mut rt, "server-switch");
        assert_eq!(rt.state.ui.servers_menu, Some(ServersMenu::Name));
        assert!(
            rt.find("servers-saved-1").is_some(),
            "Friday Squad isn't connected"
        );
        assert!(rt.find("servers-saved-0").is_none(), "Zirkumflex is");
        let only = rt.state.active.unwrap();
        assert!(
            rt.find(&format!("servers-on-{}", only.0)).is_none(),
            "one server isn't a list to switch in"
        );
        key(&mut rt, rune::Key::Escape, false);
        assert!(rt.state.ui.servers_menu.is_none(), "Escape puts it away");
        // Pressed again while open, the name closes its list.
        click(&mut rt, "server-switch");
        click(&mut rt, "server-switch");
        assert!(rt.state.ui.servers_menu.is_none());
        click(&mut rt, "server-switch");
        click(&mut rt, "servers-add");
        assert!(rt.state.ui.servers_menu.is_none());
        assert!(rt.state.server_editor.is_some(), "a new server to fill in");

        // A right-click has this server's own menu, as its tile in the rail would.
        let mut rt = runtime(connected_quiet, (900.0, 790.0));
        settle(&mut rt);
        let (x, y) = rt.find("server-switch").unwrap();
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        settle(&mut rt);
        assert_eq!(rt.state.ui.rail_menu.map(|(open, _)| open), rt.state.active);
        assert!(rt.state.ui.servers_menu.is_none());

        // With several, the rail stands and the name switches between them too.
        let mut rt = runtime(servers_rail, (900.0, 790.0));
        settle(&mut rt);
        assert!(rt.find("server-rail").is_some());
        let other = rt.state.sessions[1].id;
        click(&mut rt, "server-switch");
        click(&mut rt, &format!("servers-on-{}", other.0));
        assert_eq!(rt.state.active, Some(other));
        assert!(rt.state.ui.servers_menu.is_none());
    }

    #[test]
    fn clicking_tiles_switches_servers_and_the_plus_offers_the_rest() {
        use super::super::ServersMenu;
        let mut rt = runtime(servers_rail, (900.0, 790.0));
        settle(&mut rt);
        let first = rt.state.active.unwrap();
        let other = rt.state.sessions[1].id;
        click(&mut rt, &format!("rail-{}", other.0));
        assert_eq!(rt.state.active, Some(other));
        click(&mut rt, &format!("rail-{}", first.0));
        assert_eq!(rt.state.active, Some(first));
        click(&mut rt, "rail-add");
        assert_eq!(rt.state.ui.servers_menu, Some(ServersMenu::Rail));
        assert!(
            rt.find("servers-saved-1").is_some(),
            "Friday Squad isn't connected"
        );
        assert!(rt.find("servers-saved-0").is_none(), "Zirkumflex is");
        assert!(
            rt.find(&format!("servers-on-{}", other.0)).is_none(),
            "the tiles beside it switch"
        );
        key(&mut rt, rune::Key::Escape, false);
        assert!(rt.state.ui.servers_menu.is_none());
    }

    /// The chevron lies over the channel's row, and a click on the row joins.
    #[test]
    fn a_channels_chevron_folds_it_without_joining() {
        let mut rt = runtime(evening, (1280.0, 800.0));
        settle(&mut rt);
        let ([x, y, _, _], _) = rt.presented("channel-1").unwrap();
        let press = |rt: &mut Runtime<App>, x: f32| {
            let y = y + theme::size::TREE_ROW / 2.0;
            rt.pointer_move(x, y);
            rt.frame(1.0 / 60.0);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            settle(rt);
        };
        press(&mut rt, x + super::super::home::FOLD / 2.0);
        assert!(rt.state.server().collapsed_channels.contains(&1));
        assert_eq!(rt.state.server().expected_channel, None);
        // The sidebar's margin before it counts too.
        press(&mut rt, x - super::super::home::ROW_EDGE + 1.0);
        assert!(!rt.state.server().collapsed_channels.contains(&1));
        assert_eq!(rt.state.server().expected_channel, None);
        press(&mut rt, x + 100.0);
        assert_eq!(rt.state.server().expected_channel, Some(1));
    }

    /// The log opens and folds from its name and its chevron, and nothing on the stage moves.
    #[test]
    fn the_log_opens_at_the_sidebars_foot_without_moving_the_stage() {
        let mut rt = runtime(evening_watching, (2560.0, 1392.0));
        settle(&mut rt);
        let sidebar = rect(&rt, "sidebar");
        assert_eq!(sidebar[2], theme::size::SIDEBAR);
        let stage = rect(&rt, "main-pane");
        for (press, open) in [
            ("log-name", true),
            ("log-name", false),
            ("log-fold", true),
            ("log-fold", false),
        ] {
            click(&mut rt, press);
            settle(&mut rt);
            assert_eq!(!rt.state.log_pane.collapsed, open);
            assert_eq!(rect(&rt, "main-pane"), stage);
            assert_eq!(rect(&rt, "sidebar"), sidebar);
        }
    }

    /// The sidebar is as wide whatever is in it, and still leaves a maximised 1440p window a
    /// stage that a whole 16:9 picture spans, with only thin bars above and below.
    #[test]
    fn the_sidebar_keeps_one_width_and_a_lone_picture_spans_the_stage() {
        for scene in [
            evening_watching as fn(&mut App),
            evening_quiet,
            evening_log,
            evening_chat_open,
            evening_chat_log,
            evening_share_open,
        ] {
            let mut rt = runtime(scene, (2560.0, 1392.0));
            settle(&mut rt);
            assert_eq!(rect(&rt, "sidebar")[2], theme::size::SIDEBAR);
            let [_, _, wide, tall] = rect(&rt, "streams");
            assert_eq!(2560.0 - wide, theme::size::SIDEBAR + 1.0);
            assert_eq!(tall, 1392.0 - theme::size::HEADER);
            let bar = (tall - wide * 9.0 / 16.0) / 2.0;
            assert!((0.0..16.0).contains(&bar), "{bar}");
        }
    }

    /// The card opens with the pointer, not once it has rested.
    #[test]
    fn the_connection_card_opens_at_once() {
        let mut rt = runtime(evening_watching, (1280.0, 800.0));
        settle(&mut rt);
        assert!(rt.find("connection-card").is_none());
        let (x, y) = rt.find("connection").unwrap();
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("connection-card").is_some(), "in the next frame");
        // Within a tenth of a second it as good as stands there.
        for _ in 0..6 {
            rt.frame(1.0 / 60.0);
        }
        let (_, opacity) = rt.presented("connection-card").unwrap();
        assert!(opacity > 0.85, "{opacity}");
    }

    #[test]
    fn the_servers_name_is_in_the_title_bar_with_one_server_or_several() {
        for scene in [connected as fn(&mut App), servers_rail] {
            let mut rt = runtime(scene, (900.0, 790.0));
            settle(&mut rt);
            assert!(rect(&rt, "server-switch")[1] < theme::size::HEADER);
        }
    }

    /// Whatever happens on a server, its tile and its mark stay where they are.
    #[test]
    fn nothing_that_happens_on_a_server_moves_the_rail() {
        let place = |scene: fn(&mut App)| {
            let mut rt = runtime(scene, (1280.0, 800.0));
            settle(&mut rt);
            let ids: Vec<u64> = rt.state.rail_sessions().take(4).map(|s| s.id.0).collect();
            ids.iter()
                .map(|id| rect(&rt, &format!("rail-plate-{id}")))
                .collect::<Vec<_>>()
        };
        let still = place(servers_rail);
        assert_eq!(still.len(), 4);
        for scene in [
            servers_heard as fn(&mut App),
            servers_nobody_hears,
            servers_poked,
            servers_live_elsewhere,
            servers_reconnecting,
            servers_connecting,
            servers_eight,
        ] {
            assert_eq!(place(scene), still);
        }
    }

    #[test]
    fn a_servers_mark_mutes_it_and_its_tile_shows_it() {
        let mut rt = runtime(servers_heard, (1280.0, 800.0));
        let (first, second, third) = {
            let mut servers = rt.state.rail_sessions().map(|session| session.id);
            let mut next = || servers.next().unwrap();
            (next(), next(), next())
        };
        let mut receivers = Vec::new();
        for id in [first, second, third] {
            let (sender, receiver) = tokio::sync::mpsc::channel(16);
            rt.state.session_mut(id).unwrap().session = Some(sender);
            receivers.push(receiver);
        }
        settle(&mut rt);
        click(&mut rt, &format!("rail-mic-{}", second.0));
        assert!(rt.state.session(second).unwrap().muted);
        assert!(!rt.state.session(first).unwrap().muted);
        assert_eq!(rt.state.active, Some(first));
        // Deafened there, it undeafens.
        assert!(rt.state.session(third).unwrap().deafened);
        click(&mut rt, &format!("rail-mic-{}", third.0));
        assert!(!rt.state.session(third).unwrap().deafened);
        // The sidebar's button is about the server on screen, and says so.
        click(&mut rt, &format!("rail-mic-{}", second.0));
        let help = super::super::home::microphone_help(&rt.state);
        let title = rt.state.server().title();
        assert!(help.contains(&format!("Mute on {title}")), "{help}");
        click(&mut rt, "mute");
        assert!(rt.state.session(first).unwrap().muted);
        assert!(!rt.state.session(second).unwrap().muted);
        // One you muted by its mark opens with the button once it is on screen, whoever hears
        // you elsewhere.
        click(&mut rt, "mute");
        click(&mut rt, &format!("rail-mic-{}", second.0));
        click(&mut rt, &format!("rail-{}", second.0));
        assert_eq!(rt.state.active, Some(second));
        click(&mut rt, "mute");
        assert!(!rt.state.session(second).unwrap().muted);
        assert!(!rt.state.session(first).unwrap().muted);
    }

    /// Unmuting changed nothing you could see there, and the mark was dead after it.
    #[test]
    fn a_channel_that_does_not_let_you_talk_looks_unlike_a_muted_one() {
        let mut rt = runtime(servers_switched, (1280.0, 800.0));
        let shown = rt.state.active.unwrap();
        let (sender, _commands) = tokio::sync::mpsc::channel(16);
        rt.state.session_mut(shown).unwrap().session = Some(sender);
        rt.state.server_mut().state.silenced = true;
        settle(&mut rt);
        assert!(!rt.state.blocked_here(), "muted comes first");
        let mark = format!("rail-mic-{}", shown.0);
        click(&mut rt, &mark);
        assert!(!rt.state.server().muted && rt.state.blocked_here());
        assert!(rt.find("voice/blocked").is_some(), "your row says it too");
        let help = super::super::home::microphone_help(&rt.state);
        assert!(help.contains("doesn't let you talk"), "{help}");
        click(&mut rt, &mark);
        assert!(rt.state.server().muted, "and back");
    }

    #[test]
    fn ctrl_and_a_number_shows_that_server() {
        let mut rt = runtime(servers_rail, (1280.0, 800.0));
        settle(&mut rt);
        let servers: Vec<_> = rt.state.rail_sessions().map(|s| s.id).collect();
        for (number, shown) in [('2', 1), ('9', 1), ('1', 0)] {
            key(&mut rt, rune::Key::Command(number), true);
            assert_eq!(rt.state.active, Some(servers[shown]), "{number}");
        }
        rt.state.settings_page = Some(crate::SettingsPage::Server);
        key(&mut rt, rune::Key::Command('2'), true);
        assert_eq!(rt.state.active, Some(servers[0]), "not under Settings");
    }

    /// The hide button is in the same corner of every small box, and takes away only its own.
    #[test]
    fn one_press_hides_a_small_stream_and_one_brings_it_back() {
        let mut rt = runtime(multiview_three_below, (1600.0, 950.0));
        settle(&mut rt);
        let large = rect(&rt, "tile-s2");
        let hover = |rt: &mut Runtime<App>, id: &str| {
            let [x, y, width, height] = rect(rt, &format!("tile-{id}"));
            rt.pointer_move(x + width / 2.0, y + height / 2.0);
            settle(rt);
        };
        hover(&mut rt, "s2");
        assert!(rt.find("hide-stream").is_none(), "not on the large one");
        hover(&mut rt, "s1");
        click(&mut rt, "hide-stream");
        settle(&mut rt);
        assert!(rt.find("tile-s1").is_none() && rt.find("tile-s3").is_some());
        assert_eq!(rect(&rt, "tile-s2")[3], large[3], "the large one stays put");
        assert!(rt.find("show-hidden").is_some());
        click(&mut rt, "show-hidden");
        settle(&mut rt);
        assert!(rt.find("tile-s1").is_some() && rt.find("show-hidden").is_none());
        // Both away, the large one has the stage, with the tab that brings them back.
        for id in ["s1", "s3"] {
            hover(&mut rt, id);
            click(&mut rt, "hide-stream");
            settle(&mut rt);
        }
        assert!(rt.find("tile-s3").is_none() && rt.find("stage-header").is_none());
        hover(&mut rt, "s2");
        click(&mut rt, "fold-streams");
        double_click_over(&mut rt);
        settle(&mut rt);
        assert!(rt.find("tile-s1").is_some() && rt.find("tile-s3").is_some());
        assert!(rt.find("show-hidden").is_none());
        // So does Escape, rather than making a grid of the one that is left.
        for id in ["s1", "s3"] {
            hover(&mut rt, id);
            click(&mut rt, "hide-stream");
            settle(&mut rt);
        }
        key(&mut rt, rune::Key::Escape, false);
        settle(&mut rt);
        assert!(rt.find("tile-s1").is_some() && rt.find("tile-s3").is_some());
        assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s2"));
    }

    /// One press on the handle between them leaves only the large stream, and one on the same
    /// handle at the edge brings the small ones back where they were.
    #[test]
    fn the_handle_folds_the_small_streams_away_and_brings_them_back() {
        use crate::streaming::Strip;
        for strip in [Strip::Beside, Strip::Below] {
            let scene = match strip {
                Strip::Beside => multiview_three_beside,
                Strip::Below => multiview_three_below,
            };
            let mut rt = runtime(scene, (1600.0, 950.0));
            settle(&mut rt);
            assert!(rt.find("fold-streams").is_none(), "only with the pointer");
            let tiles = ["s1", "s2", "s3"].map(|id| format!("tile-{id}"));
            let before = tiles.each_ref().map(|tile| rect(&rt, tile));
            let [x, y] = [before[1][0] + 200.0, before[1][1] + 200.0];
            rt.pointer_move(x, y);
            settle(&mut rt);
            // In the middle of the gap between the large one and the small ones.
            let handle = rect(&rt, "fold-streams");
            let side = usize::from(strip == Strip::Below);
            let middle = handle[side] + handle[side + 2] / 2.0;
            let large_end = before[1][side] + before[1][side + 2];
            assert!(
                middle > large_end && middle < before[0][side],
                "{strip:?}: {handle:?} between {:?} and {:?}",
                before[1],
                before[0]
            );

            click(&mut rt, "fold-streams");
            assert!(rt.find("tile-s1").is_none() && rt.find("tile-s3").is_none());
            let pane = rect(&rt, "main-pane");
            assert_eq!(rect(&rt, "tile-s2"), pane, "the large one has the pane");
            let handle = rect(&rt, "fold-streams");
            if strip == Strip::Beside {
                assert_eq!(handle[0] + handle[2], pane[0] + pane[2], "at its edge");
            } else {
                let bar = rect(&rt, "solo-bar");
                assert!(handle[1] + handle[3] <= bar[1], "clear of the bar");
            }
            assert!(rt.find("fold-count").is_some(), "it says how many");

            click(&mut rt, "fold-streams");
            settle(&mut rt);
            assert_eq!(tiles.each_ref().map(|tile| rect(&rt, tile)), before);
            assert_eq!(
                rt.state.server().streaming.focused.as_deref(),
                Some("s2"),
                "the press is the handle's, not that of the stream now under the pointer"
            );
        }
    }

    /// Lets the time pass in which a press on the handle may be half a double-click.
    fn double_click_over(rt: &mut Runtime<App>) {
        let over = std::time::Instant::now() + super::super::streams::DOUBLE_CLICK;
        assert!(super::super::streams::tick(&mut rt.state, over).0);
    }

    /// The small streams the handle brings back slide under the pointer: the second press of a
    /// double one on the handle makes none of them large, joins none and hides none.
    #[test]
    fn a_double_click_on_the_fold_handle_only_brings_the_streams_back() {
        fn watched(s: &mut App) {
            watching_second(s);
            s.chat_options.hidden = true;
            s.server_mut().streaming.focused = Some("s1".into());
            s.server_mut().streaming.strip = crate::streaming::Strip::Beside;
            s.server_mut().streaming.others_hidden = true;
        }
        fn offered(s: &mut App) {
            watching(s);
            s.stream_view.hide_unjoined = false;
            s.chat_options.hidden = true;
            s.server_mut().streaming.strip = crate::streaming::Strip::Beside;
            s.server_mut().streaming.others_hidden = true;
        }
        // One picture under the pointer, one offer, and the eye in the upper one's bar.
        for (scene, large, small) in [
            (watched as fn(&mut App), "s1", "s2"),
            (offered, "s1", "s2"),
            (multiview_folded_beside, "s2", "s1"),
        ] {
            let mut rt = runtime(scene, (1400.0, 900.0));
            let (sender, mut commands) = tokio::sync::mpsc::channel(8);
            rt.state.server_mut().session = Some(sender);
            settle(&mut rt);
            hover(&mut rt, &format!("tile-{large}"));
            let [x, y, _, height] = rect(&rt, "fold-streams");
            // On its inner side, where the stream comes to lie.
            let (x, y) = (x + 4.0, y + height / 2.0);
            let press = |rt: &mut Runtime<App>| {
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
                for _ in 0..4 {
                    rt.frame(1.0 / 60.0);
                }
            };
            rt.pointer_move(x, y);
            press(&mut rt);
            // A hand is never quite still.
            rt.pointer_move(x + 1.0, y);
            press(&mut rt);
            settle(&mut rt);
            let under = rect(&rt, &format!("tile-{small}"));
            assert!(under[0] < x && x < under[0] + under[2], "under the pointer");
            assert!(under[1] < y && y < under[1] + under[3]);
            let streaming = &rt.state.server().streaming;
            assert!(!streaming.others_hidden);
            assert!(!streaming.is_hidden(small), "the eye there wasn't meant");
            assert_eq!(streaming.stage().unwrap().stream.id, large);
            assert!(rt.state.ui.fullscreen.is_none());
            assert!(commands.try_recv().is_err(), "not joined either");
            // Elsewhere a press counts at once, and there once a double-click's time is over.
            let (_, at) = rt.state.ui.streams_unfolded.expect("still that recent");
            double_click_over(&mut rt);
            assert!(rt.state.ui.streams_unfolded.is_none());
            let elsewhere = (at.0 - 200.0, at.1);
            rt.state.ui.streams_unfolded = Some((std::time::Instant::now(), elsewhere));
            rt.pointer_move(x, y);
            settle(&mut rt);
            press(&mut rt);
            settle(&mut rt);
            let streaming = &rt.state.server().streaming;
            let watched = matches!(
                commands.try_recv(),
                Ok(crate::client::Command::WatchStream(id)) if id == small
            );
            assert!(
                watched
                    || streaming.is_hidden(small)
                    || streaming.focused.as_deref() == Some(small),
                "what is under the pointer took it"
            );
        }
    }

    #[test]
    fn the_wheel_on_the_fold_handle_turns_the_stream_under_it() {
        for scene in [
            multiview_folded_beside as fn(&mut App),
            multiview_fold_beside,
        ] {
            let mut rt = runtime(scene, (1600.0, 950.0));
            rt.state.server_mut().streaming.set_volume("s2", 80);
            settle(&mut rt);
            let (x, y) = rt.find("fold-streams").unwrap();
            rt.pointer_move(x, y);
            rt.frame(1.0 / 60.0);
            rt.wheel_event(rune::WheelEvent::new(0.0, 120.0).at(x, y));
            settle(&mut rt);
            assert_eq!(rt.state.server().streaming.volume("s2"), 85);
        }
    }

    #[test]
    fn the_fold_handle_glides_to_the_edge_as_one_element() {
        let mut rt = runtime(multiview_fold_beside, (1600.0, 950.0));
        settle(&mut rt);
        glides(&mut rt, "fold-streams", "tile-s2");
        assert!(rt.state.server().streaming.others_hidden);
        let before = rect(&rt, "fold-streams")[0];
        let (x, y) = rt.find("fold-streams").unwrap();
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
        let (now, count) = drawn(&rt, "fold-streams");
        let after = rect(&rt, "fold-streams")[0];
        assert_eq!(count, 1);
        assert!(after < now[0] && now[0] < before, "on its way back in");
    }

    /// The grid has no large stream to leave alone, and a dragged stream may be dropped there.
    #[test]
    fn the_fold_handle_is_only_there_when_it_can_be_used() {
        let mut rt = runtime(multiview_three, (1600.0, 950.0));
        settle(&mut rt);
        hover(&mut rt, "tile-s2");
        assert!(rt.find("fold-streams").is_none(), "not in the grid");

        let mut rt = runtime(multiview_three_beside, (1600.0, 950.0));
        settle(&mut rt);
        hover(&mut rt, "tile-s1");
        assert!(rt.find("fold-streams").is_some(), "over a small one too");
        let (x, y) = rt.find("tile-s1").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x - 60.0, y);
        settle(&mut rt);
        assert!(rt.state.ui.tile_drag.is_some());
        assert!(rt.find("fold-streams").is_none(), "not during a drag");
        rt.pointer_up(x - 60.0, y);
    }

    /// Whatever the chat covers, in every size of window and chat, the handle isn't under it,
    /// nor under the toolbar of full screen.
    #[test]
    fn nothing_covers_the_fold_handle_in_a_small_window() {
        nothing_covers_the_fold_handle((1000.0, 640.0));
    }

    #[test]
    fn nothing_covers_the_fold_handle_on_a_laptop() {
        nothing_covers_the_fold_handle((1280.0, 720.0));
    }

    #[test]
    fn nothing_covers_the_fold_handle_on_a_large_screen() {
        nothing_covers_the_fold_handle((1920.0, 1080.0));
    }

    fn nothing_covers_the_fold_handle(size: (f32, f32)) {
        use crate::streaming::Strip;
        let mut cases = Vec::new();
        for tall in [None, Some(420), Some(636), Some(5000)] {
            for strip in [Strip::Beside, Strip::Below] {
                for (folded, full) in [(false, false), (true, false), (false, true)] {
                    cases.push((size, tall, strip, folded, full));
                }
            }
        }
        for case @ (size, tall, strip, folded, full) in cases {
            let mut app = App::with_devices(crate::audio::Devices::default(), None);
            // One of four put away, so that full screen's toolbar is at its widest.
            multiview_hidden_one(&mut app);
            app.ui.streams_hover = true;
            app.chat_options.hidden = false;
            app.chat_height = tall;
            app.server_mut().streaming.strip = strip;
            app.server_mut().streaming.others_hidden = folded;
            if full {
                app.ui.fullscreen = Some(app.server().streaming.arrangement());
                app.ui.window_fullscreen = true;
            }
            let mut rt = shown(app, size);
            settle(&mut rt);
            let handle = rect(&rt, "fold-streams");
            let apart = |other: [f32; 4]| {
                (0..2).any(|side| {
                    handle[side] + handle[side + 2] <= other[side] + 0.5
                        || other[side] + other[side + 2] <= handle[side] + 0.5
                })
            };
            let chat = rect(&rt, "chat");
            assert!(apart(chat), "{case:?}: {handle:?} under {chat:?}");
            if full {
                let voice = rect(&rt, "voice-buttons");
                let tools = rect(&rt, "streams-tools");
                assert!(apart(voice) && apart(tools), "{case:?}: {handle:?}");
            }
            let pane = rect(&rt, "main-pane");
            let inside = (0..2).all(|side| {
                handle[side] >= pane[side] - 0.5
                    && handle[side] + handle[side + 2] <= pane[side] + pane[side + 2] + 0.5
            });
            assert!(inside, "{case:?}: {handle:?} in {pane:?}");
            put_away(rt);
        }
    }

    /// A row of chips under the streams makes their room smaller, not the chat taller.
    #[test]
    fn the_fold_handle_stays_on_its_line_over_a_row_of_offers() {
        let mut app = App::with_devices(crate::audio::Devices::default(), None);
        multiview_fold_beside(&mut app);
        app.stream_view.hide_unjoined = true;
        let mut offer = app.server().streaming.watching[0].stream.clone();
        offer.id = "s9".into();
        app.server_mut().streaming.catalog.push(offer);
        app.chat_options.hidden = false;
        app.chat_height = Some(640);
        let mut rt = Runtime::new(
            app,
            super::super::view,
            (1280.0, 800.0),
            Env::new(true, 2.0),
        );
        settle(&mut rt);
        assert!(rt.find("also-live").is_some());
        let (large, small) = (rect(&rt, "tile-s2"), rect(&rt, "tile-s1"));
        let handle = rect(&rt, "fold-streams");
        let middle = handle[0] + handle[2] / 2.0;
        assert!(large[0] + large[2] < middle && middle < small[0]);
        assert!(handle[1] + handle[3] <= rect(&rt, "chat")[1]);
    }

    #[test]
    fn several_hidden_streams_come_back_from_a_list() {
        let mut rt = runtime(multiview_hidden_menu, (1600.0, 950.0));
        settle(&mut rt);
        click(&mut rt, "show-s3");
        settle(&mut rt);
        assert!(rt.find("tile-s3").is_some() && rt.find("tile-s4").is_none());
        assert!(rt.state.ui.stream_menu.is_none());
        click(&mut rt, "show-hidden");
        settle(&mut rt);
        assert!(rt.find("tile-s4").is_some());
    }

    #[test]
    fn servers_have_colours_of_their_own() {
        use super::super::rail::server_colour;
        let mut rt = runtime(servers_eight, (1280.0, 800.0));
        settle(&mut rt);
        let s = &rt.state;
        let addresses: Vec<_> = s.sessions.iter().map(|s| s.address.clone()).collect();
        let colours: Vec<_> = addresses
            .iter()
            .map(|address| format!("{:?}", server_colour(s, address)))
            .collect();
        let different: std::collections::BTreeSet<_> = colours.iter().collect();
        assert_eq!(different.len(), addresses.len());
    }

    #[test]
    fn a_tile_shows_the_server_state_without_a_fake_list() {
        assert_eq!(initials("Raid Night"), "RN");
        assert_eq!(initials("Zirkumflex"), "ZI");
        assert_eq!(initials("ts.example.org"), "TE");
        assert_eq!(initials(""), "");
    }

    #[test]
    fn sharing_dialog_fits_small_windows_and_keeps_actions_visible_while_scrolling() {
        let mut rt = runtime(share_advanced, crate::MIN_SIZE);
        run(&mut rt, 30, 1.0 / 60.0);
        let panel = rt.presented("share-dialog").unwrap().0;
        assert!(
            panel[1] >= 0.0 && panel[1] + panel[3] <= crate::MIN_SIZE.1,
            "Share dialog must fit the window: {panel:?}"
        );
        let before = rt.presented("start-sharing").unwrap().0;
        assert!(before[1] >= 0.0 && before[1] + before[3] <= crate::MIN_SIZE.1);
        let audio_before = rt.presented("share-audio-bitrate").unwrap().0[1];
        let (x, y) = rt.find("share-scroll").unwrap();
        for _ in 0..8 {
            rt.wheel(x, y, -120.0);
            rt.frame(1.0 / 60.0);
        }
        run(&mut rt, 30, 1.0 / 60.0);
        let audio_after = rt.presented("share-audio-bitrate").unwrap().0[1];
        assert!(
            audio_after < audio_before - 40.0,
            "The advanced controls must scroll into view"
        );
        assert_eq!(
            rt.presented("start-sharing").unwrap().0,
            before,
            "Go Live stays fixed"
        );
    }

    #[test]
    fn share_quality_controls_are_independent_validate_and_change_live() {
        use crate::Message;
        use crate::streaming::publishing::{Access, Preset, Resolution};
        let mut rt = runtime(share, (900.0, 790.0));
        let s = &mut rt.state;
        let _ = s.update(Message::ShareFrameRate(24));
        let _ = s.update(Message::ShareResolution(Resolution::P1440));
        let _ = s.update(Message::ShareVideoBitrate(8000));
        let _ = s.update(Message::ShareAudioBitrate(192));
        let _ = s.update(Message::ShareAccess(Access::Public));
        let quality = s.server().streaming.sharing.quality;
        assert_eq!(
            (quality.frame_rate, quality.video_kbps, quality.audio_kbps),
            (24, 8000, 192)
        );
        assert_eq!(quality.resolution, Resolution::P1440);
        assert!(quality.preset().is_none());
        let _ = s.update(Message::ShareFrameRate(0));
        assert_eq!(s.server().streaming.sharing.quality, quality);
        let camera = s.server().streaming.sharing.sources.last().unwrap().clone();
        let _ = s.update(Message::ShareSource(camera.clone()));
        assert!(
            !s.server().streaming.sharing.audio,
            "Camera selection must not unexpectedly share system sound"
        );
        // While live, quality and sound change at once; what is shared and who may watch stay.
        add_share(
            s,
            crate::streaming::publishing::Status {
                key: 1,
                active: true,
                ..Default::default()
            },
        );
        s.server_mut().streaming.sharing.editing = Some(1);
        // Sound on a running share needs an output to take it from.
        s.devices.output = Some(crate::audio::DeviceChoice {
            id: "speakers".into(),
            name: "Speakers".into(),
        });
        let _ = s.update(Message::ShareQuality(Preset::Performance.quality()));
        let _ = s.update(Message::ShareAudio(true));
        let _ = s.update(Message::ShareAccess(Access::Private));
        let _ = s.update(Message::ShareSource(
            s.server().streaming.sharing.sources[0].clone(),
        ));
        assert_eq!(
            s.server().streaming.sharing.quality,
            Preset::Performance.quality()
        );
        assert!(s.server().streaming.sharing.audio);
        assert_eq!(s.server().streaming.sharing.access, Access::Public);
        assert_eq!(s.server().streaming.sharing.selected, Some(camera));
    }

    /// On a server with very many channels you lose sight of yourself.
    #[test]
    fn find_me_brings_your_row_into_view_from_any_server() {
        let mut rt = runtime(servers_rail, (1280.0, 800.0));
        let raid = rt.state.rail_sessions().nth(1).unwrap().id;
        many_channels(&mut rt.state, raid);
        settle(&mut rt);
        assert_ne!(rt.state.active, Some(raid));
        let shown = |rt: &Runtime<App>| {
            let [_, top, _, height] = rect(rt, "channel-scroll");
            rt.find("member-1")
                .is_some_and(|(_, y)| y > top + height * 0.2 && y < top + height * 0.8)
        };

        // Off screen: shown, unfolded and scrolled to in one go.
        right_click(&mut rt, &format!("rail-{}", raid.0));
        click(&mut rt, "rail-menu-find");
        settle(&mut rt);
        assert_eq!(rt.state.active, Some(raid));
        assert!(rt.state.ui.rail_menu.is_none());
        assert!(shown(&rt), "at {:?}", rt.find("member-1"));
        assert!(rt.state.ui.found_me);
        let folded = &rt.state.server().collapsed_channels;
        assert!(!folded.contains(&91) && folded.len() == 11, "only its own");

        // Scrolled away and folded again, from the server's name as well.
        for key in ["server-switch".to_owned(), format!("rail-{}", raid.0)] {
            rt.state.server_mut().collapsed_channels.insert(91);
            rt.invalidate();
            settle(&mut rt);
            assert!(rt.find("member-1").is_none());
            right_click(&mut rt, &key);
            click(&mut rt, "rail-menu-find");
            settle(&mut rt);
            assert!(shown(&rt), "from {key}");
        }
    }

    /// In full screen there is no rail to say that another server hears you.
    #[test]
    fn full_screen_says_when_another_server_hears_you() {
        let mut rt = runtime(evening_fullscreen_heard_elsewhere, (2560.0, 1440.0));
        settle(&mut rt);
        rt.pointer_move(1280.0, 500.0);
        frames(&mut rt, 3);
        assert!(rt.find("heard-elsewhere").is_some());
        let help = super::super::home::microphone_help(&rt.state);
        assert!(help.contains("Heard on Raid Night"), "{help}");
        rt.state.server_mut().muted = false;
        rt.invalidate();
        frames(&mut rt, 3);
        assert!(rt.find("heard-elsewhere").is_none(), "heard here as well");
    }

    #[test]
    fn right_clicking_a_server_in_the_rail_offers_disconnect() {
        let mut rt = runtime(servers_rail, (900.0, 790.0));
        settle(&mut rt);
        let second = rt.state.rail_sessions().nth(1).unwrap();
        let (id, active) = (second.id, rt.state.active);
        right_click(&mut rt, &format!("rail-{}", id.0));
        assert_eq!(rt.state.ui.rail_menu.map(|(open, _)| open), Some(id));
        assert_eq!(rt.state.active, active, "right-clicking doesn't switch");
        click(&mut rt, "rail-menu-disconnect");
        assert!(rt.state.ui.rail_menu.is_none());
        assert!(rt.state.session(id).is_none_or(|session| session.stopping));
    }

    #[test]
    fn a_channel_joins_on_a_click_and_offers_a_menu() {
        let mut rt = runtime(channel_tree, (900.0, 790.0));
        settle(&mut rt);
        let name = "channel-2/name";
        let (x, y) = rt.find(name).unwrap();
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        settle(&mut rt);
        assert_eq!(rt.state.ui.channel_menu.map(|(open, _)| open), Some(2));
        rt.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        });
        settle(&mut rt);
        assert!(rt.state.ui.channel_menu.is_none());
        assert_eq!(
            rt.state.server().expected_channel,
            None,
            "the menu didn't join"
        );
        click(&mut rt, name);
        assert_eq!(
            rt.state.server().expected_channel,
            Some(2),
            "one click joins"
        );
        // A spacer is a label: it never joins.
        let mut rt = runtime(channel_tree_spacers, (900.0, 790.0));
        settle(&mut rt);
        let (x, y) = rt.find("channel-101/name").expect("the spacer");
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }
        settle(&mut rt);
        assert_eq!(rt.state.server().expected_channel, None);
    }

    /// TeamSpeak can put people in a spacer, and they were missing from the tree there, you
    /// among them.
    #[test]
    fn people_in_a_spacer_are_listed_under_it() {
        let mut rt = runtime(channel_tree_spacer_lobby, (900.0, 790.0));
        // From before the channel was made a spacer: nothing on the row could unfold it.
        rt.state.server_mut().collapsed_channels.insert(1);
        rt.invalidate();
        settle(&mut rt);
        let (_, label) = rt.find("channel-1/name").expect("the spacer");
        let (_, next) = rt.find("channel-101/name").expect("the spacer after it");
        for id in [1, 2, 3] {
            let (_, y) = rt
                .find(&format!("channel-1/members/member-{id}"))
                .expect("everyone in it");
            assert!(label < y && y < next, "member {id} at {y}");
        }
        assert!(rt.find("channel-6/members/member-6").is_some());
        right_click(&mut rt, "member-1");
        assert_eq!(rt.state.ui.member_menu.map(|(open, _)| open), Some(1));
    }

    /// The empty channels you can join are there from the start, a run of them as numbers, and
    /// one click on any joins it. Those you can't join wait behind their label.
    #[test]
    fn a_large_servers_empty_channels_are_a_click_from_joined() {
        let mut rt = runtime(channel_tree_large, (900.0, 1390.0));
        settle(&mut rt);
        let there = |rt: &Runtime<App>, id: u64| rt.find(&format!("channel-{id}/name")).is_some();
        // Lounges 1 to 4, the second with people in it.
        assert!((14..18).all(|lounge| there(&rt, lounge)));
        assert!(rt.find("channel-2/members/member-20").is_some(), "you");
        assert!(there(&rt, 4) && !there(&rt, 5), "the offices are closed");
        // Lounges 1 and 3 are numbers on one line, under the room with people.
        let at = |rt: &Runtime<App>, id: u64| rt.find(&format!("channel-{id}/name")).unwrap();
        let (one, three, two) = (at(&rt, 14), at(&rt, 16), at(&rt, 15));
        assert!(one.1 == three.1 && one.0 < three.0 && two.1 < one.1);
        right_click(&mut rt, "channel-16/name");
        assert_eq!(rt.state.ui.channel_menu.map(|(id, _)| id), Some(16));
        rt.state.ui.channel_menu = None;
        rt.invalidate();
        settle(&mut rt);
        click(&mut rt, "channel-16/name");
        assert_eq!(rt.state.server().expected_channel, Some(16));
    }

    #[test]
    fn a_large_servers_label_opens_and_closes_its_section() {
        let mut rt = runtime(channel_tree_large, (900.0, 1390.0));
        settle(&mut rt);
        let there = |rt: &Runtime<App>, id: u64| rt.find(&format!("channel-{id}/name")).is_some();
        click(&mut rt, "channel-13/name");
        assert!(!there(&rt, 14) && there(&rt, 15), "people always show");
        assert!(there(&rt, 22), "the others stay open");
        assert_eq!(rt.state.server().expected_channel, None, "it joins nothing");
        click(&mut rt, "channel-13/name");
        assert!(there(&rt, 14));
        click(&mut rt, "channel-4/name");
        assert!(there(&rt, 5), "also those you can't join");

        // All of them at once, from the servers' menu.
        let _ = rt.state.update(crate::Message::ShowEmptyChannels(false));
        rt.invalidate();
        settle(&mut rt);
        assert!(!there(&rt, 5) && !there(&rt, 14));
        // That holds for a channel that empties later, too.
        for channel in &mut rt.state.server_mut().state.channels {
            channel.members.retain(|member| member.is_self);
        }
        rt.invalidate();
        settle(&mut rt);
        assert!(!there(&rt, 15));
        // Back to how it starts: the offices, which you can't join, stay closed.
        let _ = rt.state.update(crate::Message::ShowEmptyChannels(true));
        rt.invalidate();
        settle(&mut rt);
        assert!(there(&rt, 14) && !there(&rt, 5));
        // Seeing only your own channel's people, nothing says which are empty: none is left out.
        let _ = rt.state.update(crate::Message::ShowEmptyChannels(false));
        rt.state
            .subscribe_all
            .store(false, std::sync::atomic::Ordering::Relaxed);
        rt.invalidate();
        settle(&mut rt);
        assert!(rt.find("channel-5/name").is_some());
    }

    /// LiveYourLife's police, factions and clans are a heading each, which opens and closes like
    /// a section's label. What it says there is kept, though the server has no such channel.
    #[test]
    fn a_heading_over_several_sections_opens_and_closes_them() {
        let mut rt = runtime(lyl::lyl, (900.0, 3900.0));
        settle(&mut rt);
        let there = |rt: &Runtime<App>, id: u64| rt.find(&format!("channel-{id}/name")).is_some();
        let clans = super::super::lyl::Part::Clans.id();
        let heading = format!("area-{clans}/name");
        assert!(there(&rt, 3003) && !there(&rt, 3002), "people always show");
        click(&mut rt, &heading);
        assert!(there(&rt, 3008) && !there(&rt, 3009), "its own headings");
        assert_eq!(rt.state.server().expected_channel, None, "it joins nothing");
        click(&mut rt, "channel-3008/name");
        click(&mut rt, "channel-3009/name");
        assert_eq!(rt.state.server().expected_channel, Some(3009));
        assert!(rt.state.server().tree(true).labels.contains(&clans));
        click(&mut rt, &heading);
        assert!(there(&rt, 3003) && !there(&rt, 3009));

        // All at once from the servers' menu: back on, what isn't for you stays closed, and what
        // was open in it before is again.
        let open = |rt: &Runtime<App>| {
            let heads = rt.state.server().tree(true).heads;
            let mut open: Vec<_> = heads.into_iter().filter(|(_, head)| head.open).collect();
            open.sort_unstable_by_key(|(id, _)| *id);
            open.into_iter().map(|(id, _)| id).collect::<Vec<_>>()
        };
        rt.state.server_mut().role_icons.standing.police = true;
        rt.state.server_mut().open_sections.clear();
        rt.state.server_mut().closed_sections.clear();
        let before = open(&rt);
        assert!(before.contains(&942), "the patrols");
        for on in [false, true] {
            let _ = rt.state.update(crate::Message::ShowEmptyChannels(on));
            assert_eq!(open(&rt), if on { before.as_slice() } else { &[] });
        }
    }

    /// Who someone is stands on their row there as pictures, and in words when pointed at.
    #[test]
    fn a_persons_roles_are_on_their_row() {
        let mut rt = runtime(lyl::lyl, (900.0, 2300.0));
        settle(&mut rt);
        let ida = rt.state.server().state.channels.iter();
        let ida = ida.flat_map(|channel| &channel.members);
        let ida = ida
            .clone()
            .find(|member| member.name.starts_with("Ida"))
            .unwrap()
            .id;
        let row = format!("member-{ida}");
        let (x, _) = rt.find(&row).expect("the row");
        let (roles, _) = rt.find(&format!("{row}/roles")).expect("the pictures");
        assert!(roles > x, "at its end");
        let mika = rt.state.server().state.current_members()[1].id;
        assert!(
            rt.find(&format!("member-{mika}/roles")).is_none(),
            "no rank"
        );
    }

    #[test]
    fn a_whisper_no_key_is_held_for_has_a_stop() {
        let mut rt = runtime(connected_whisper_toggled, (900.0, 790.0));
        settle(&mut rt);
        assert!(rt.state.whispering.is_some());
        click(&mut rt, "stop-whisper");
        settle(&mut rt);
        assert!(rt.state.whispering.is_none() && rt.find("whisper-bar").is_none());
        let mut rt = runtime(connected_whispering, (900.0, 790.0));
        settle(&mut rt);
        assert!(rt.find("whisper-bar").is_some() && rt.find("stop-whisper").is_none());
    }

    #[test]
    fn what_the_whisper_bar_says_stays_inside_it() {
        for scene in [
            connected_whispering,
            connected_whisper_muted,
            connected_whisper_elsewhere,
        ] {
            let mut rt = runtime(scene, (900.0, 790.0));
            settle(&mut rt);
            let ([x, y, w, h], _) = rt.presented("whisper-bar").expect("the bar");
            let ([tx, ty, tw, th], _) = rt.presented("whisper-words").expect("its words");
            assert!(tx >= x && tx + tw <= x + w && ty >= y && ty + th <= y + h);
            let ([mx, my, ..], _) = rt.presented("mute").expect("the microphone");
            assert!(
                my >= y + h && mx == x,
                "over the buttons, as wide as they are"
            );
        }
    }

    /// Ticking groups keeps the menu open, so several can be picked in a row.
    #[test]
    fn group_ticks_leave_the_menu_open() {
        let mut rt = runtime(member_groups, (900.0, 790.0));
        settle(&mut rt);
        rt.state
            .server_mut()
            .group_edit
            .as_mut()
            .unwrap()
            .wanted
            .clear();
        let row = "member-menu-server-groups-sub-item";
        click(&mut rt, &format!("{row}1"));
        settle(&mut rt);
        click(&mut rt, &format!("{row}4"));
        settle(&mut rt);
        assert!(
            rt.state.ui.member_menu.is_some(),
            "still open after ticking"
        );
        assert_eq!(
            rt.state.server().group_edit.as_ref().unwrap().wanted,
            [(6, true), (9, true)].into()
        );
    }

    /// Kicking is two presses from the menu, and one that opened shuts the others.
    #[test]
    fn a_kick_is_reached_through_manage() {
        let mut rt = runtime(member_menu, (900.0, 790.0));
        settle(&mut rt);
        assert!(rt.find("member-menu-kick-channel").is_none());
        click(&mut rt, "member-menu-move");
        settle(&mut rt);
        assert!(rt.state.ui.move_menu);
        click(&mut rt, "member-menu-manage");
        settle(&mut rt);
        assert!(rt.state.ui.manage_menu && !rt.state.ui.move_menu);
        assert!(
            rt.state.server().group_edit.is_some(),
            "its groups are ready to be ticked"
        );
        // Lost with the connection for a moment, they are again once a list opens.
        rt.state.server_mut().group_edit = None;
        rt.invalidate();
        settle(&mut rt);
        click(&mut rt, "member-menu-server-groups");
        settle(&mut rt);
        assert!(rt.state.server().group_edit.is_some());
        assert_eq!(
            rt.state.ui.groups_menu,
            Some(super::super::GroupsMenu::Server)
        );
        click(&mut rt, "member-menu-kick-channel");
        settle(&mut rt);
        let draft = rt.state.server().moderation.as_ref().expect("the dialog");
        assert_eq!(draft.ids, [2]);
        let ui = &rt.state.ui;
        assert!(ui.member_menu.is_none() && !ui.manage_menu && ui.groups_menu.is_none());
    }

    /// The name stays where it is between the menu and its Stats page, and Back leads back.
    #[test]
    fn stats_open_in_the_menus_place() {
        let mut rt = runtime(member_menu, (900.0, 790.0));
        settle(&mut rt);
        let (_, title) = rt.find("member-menu-title").expect("the name");
        click(&mut rt, "member-menu-stats");
        settle(&mut rt);
        assert!(rt.state.ui.member_stats && rt.find("member-menu-mute").is_none());
        let (_, back) = rt.find("member-menu-back").expect("the name, with Back");
        assert_eq!(title, back);
        click(&mut rt, "member-menu-back");
        settle(&mut rt);
        assert!(!rt.state.ui.member_stats && rt.find("member-menu-mute").is_some());
    }

    /// Crossing other rows on the way must not throw off where the drop lands.
    #[test]
    fn dragging_someone_targets_the_channel_under_the_cursor() {
        let mut rt = runtime(connected, (900.0, 790.0));
        settle(&mut rt);
        let (x, y) = rt.find("member-2").expect("Mara");
        let (past_x, past_y) = rt.find("member-3").expect("Theo");
        let (to_x, to_y) = rt.find("channel-2").expect("Raid night");
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_down(x, y);
        rt.pointer_move(past_x, past_y);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(to_x, to_y);
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        let drag = rt.state.ui.drag.clone().expect("dragging");
        assert_eq!(drag.target, Some(2), "the channel under the cursor");
        assert!(
            (drag.at.0 - to_x).abs() < 1.0 && (drag.at.1 - to_y).abs() < 1.0,
            "the drag follows the cursor: {:?} against {:?}",
            drag.at,
            (to_x, to_y),
        );
        rt.pointer_up(to_x, to_y);
        settle(&mut rt);
        assert!(rt.state.ui.drag.is_none());
    }

    #[test]
    fn the_update_notices_buttons_stay_put_while_whats_new_opens_and_folds() {
        // In Settings the notice stands on the window's foot instead of hanging from its top.
        fn in_settings(s: &mut App) {
            update_settings(s);
            s.updater.dismissed = false;
        }
        for (scene, button) in [
            (update_available as fn(&mut App), "download-update"),
            (update_ready, "restart-update"),
            (in_settings, "restart-update"),
        ] {
            let mut rt = runtime(scene, (900.0, 790.0));
            settle(&mut rt);
            let places =
                |rt: &Runtime<App>| [button, "later", "update-whats-new"].map(|key| rect(rt, key));
            let before = places(&rt);
            let card = rect(&rt, "update-notice");
            hover(&mut rt, "update-notice");
            assert_eq!(rect(&rt, "update-notice"), card, "pointing changes nothing");
            assert!(rt.find("update-notes-pane").is_none());

            click(&mut rt, "update-whats-new");
            assert!(rt.find("update-notes-pane").is_some());
            assert_eq!(places(&rt), before, "the buttons stay where they were");
            rt.pointer_move(20.0, 400.0);
            settle(&mut rt);
            assert!(
                rt.find("update-notes-pane").is_some(),
                "leaving keeps it open"
            );
            assert_eq!(places(&rt), before);

            click(&mut rt, "update-whats-new");
            assert!(rt.find("update-notes-pane").is_none());
            assert_eq!(rect(&rt, "update-notice"), card);
        }
    }

    #[test]
    fn notices_over_settings_take_presses_and_leave_settings_open() {
        fn scene(s: &mut App) {
            update_settings(s);
            s.updater.dismissed = false;
        }
        for (key, size) in [
            ("later", (900.0, 790.0)),
            ("dismiss-update", (1600.0, 1000.0)),
        ] {
            let mut rt = runtime(scene, size);
            settle(&mut rt);
            assert!(
                rt.portal_warnings().is_empty(),
                "{:?}",
                rt.portal_warnings()
            );
            click(&mut rt, key);
            assert!(rt.state.updater.dismissed, "{key}");
            assert!(rt.state.settings_page.is_some(), "{key}");
            assert!(rt.find("update-notice").is_none());
            // With no card left, its layer covers nothing.
            click(&mut rt, "close-settings");
            assert!(rt.state.settings_page.is_none());
        }
    }

    #[test]
    fn a_long_list_of_whats_new_scrolls_inside_the_smallest_window() {
        fn scene(s: &mut App) {
            update_whats_new(s);
            if let Some(release) = &mut s.updater.release {
                release.notes.new = (0..40).map(|n| format!("Improvement {n}")).collect();
            }
        }
        let mut rt = runtime(scene, crate::MIN_SIZE);
        settle(&mut rt);
        let card = rect(&rt, "update-notice");
        assert!(card[1] + card[3] <= crate::MIN_SIZE.1, "{card:?}");
        let list = rect(&rt, "update-notes-scroll");
        assert!(rect(&rt, "update-notes")[3] > list[3], "it scrolls");
    }

    #[test]
    fn omarchy_sets_the_theme_until_switched_off() {
        let mut rt = runtime(settings_omarchy, (1000.0, 1500.0));
        settle(&mut rt);
        let nord = rt.state.omarchy.as_ref().unwrap().colors;
        assert_eq!(super::super::theme(&rt.state).surface, nord.surface);
        click(&mut rt, "follow-omarchy");
        assert!(rt.state.appearance.ignore_omarchy);
        assert_ne!(super::super::theme(&rt.state).surface, nord.surface);
    }

    #[test]
    fn searching_names_a_theme_and_opens_its_collection() {
        let mut rt = runtime(settings_more_themes, (1000.0, 1500.0));
        settle(&mut rt);
        assert!(rt.find("found-appearance-catppuccin-mocha").is_some());
        assert!(rt.find("found-appearance-tokyo-night-night").is_none());
        // The page under the results is whole: nothing is filtered out of it.
        assert!(rt.find("extra-tokyo-night-night").is_some());
        assert!(rt.find("open-settings-folder").is_some());
        click(&mut rt, "result-0");
        assert_eq!(rt.state.settings_query, "");
        assert_eq!(
            rt.state
                .ui
                .settings_target
                .as_ref()
                .map(|(key, _)| key.as_str()),
            Some("row-more-themes-catppuccin")
        );
    }

    #[test]
    fn the_changelog_shows_the_latest_build_and_opens_to_all_earlier_ones() {
        let entries = crate::changelog::entries();
        let latest = format!("build-{}", entries[0].build.number);
        let oldest = format!("build-{}", entries[entries.len() - 1].build.number);
        let mut rt = runtime(update_settings, (1000.0, 1500.0));
        settle(&mut rt);
        assert!(rt.find(&latest).is_some());
        assert!(rt.find(&oldest).is_none());
        click(&mut rt, "changelog-earlier");
        settle(&mut rt);
        assert!(rt.find(&latest).is_some());
        assert!(rt.find(&oldest).is_some());
        click(&mut rt, "changelog-earlier");
        settle(&mut rt);
        assert!(rt.find(&oldest).is_none());
    }

    #[test]
    fn the_omarchy_section_only_shows_on_omarchy() {
        let mut rt = runtime(settings_appearance, (1000.0, 1500.0));
        settle(&mut rt);
        assert!(rt.find("follow-omarchy").is_none());
    }

    #[test]
    fn choosing_a_bundled_theme_uses_it_and_a_builtin_replaces_it() {
        let mut rt = runtime(settings_appearance, (1000.0, 1500.0));
        settle(&mut rt);
        scroll_into_view(
            &mut rt,
            "settings-body-Appearance",
            "tokyo-night-storm-dark",
        );
        click(&mut rt, "tokyo-night-storm-dark");
        assert_eq!(
            rt.state.appearance.dark_theme_id.as_deref(),
            Some("tokyo-night-storm")
        );
        let chosen = super::super::theme(&rt.state);
        let expected = super::super::theme::Theme::extra(
            rt.state
                .theme_library
                .find("tokyo-night-storm")
                .and_then(|theme| theme.dark.as_ref())
                .unwrap(),
            true,
        );
        assert_eq!(chosen.surface, expected.surface);
    }

    #[test]
    #[cfg(any(windows, target_os = "macos"))]
    fn the_tray_icon_stays_on_until_switched_off_in_general() {
        let mut rt = runtime(settings_general, (1000.0, 1500.0));
        settle(&mut rt);
        assert!(!rt.state.appearance.hide_tray_icon, "on by default");
        assert!(rt.state.tray_status().is_some());
        let root = std::env::temp_dir().join(format!("flexspeak-tray-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        crate::settings::save(&path, &crate::settings::Settings::default()).unwrap();
        rt.state.settings_path = Some(path.clone());
        scroll_into_view(&mut rt, "settings-body-General", "tray-icon");
        click(&mut rt, "tray-icon");
        assert!(rt.state.appearance.hide_tray_icon);
        assert!(rt.state.tray_status().is_none(), "no icon once it's off");
        let saved = crate::settings::load(&path).unwrap().unwrap();
        assert!(saved.appearance.hide_tray_icon, "saved right away");
        click(&mut rt, "tray-icon");
        assert!(!rt.state.appearance.hide_tray_icon);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn animations_stay_on_until_switched_off_in_appearance() {
        let mut rt = runtime(settings_appearance, (900.0, 790.0));
        settle(&mut rt);
        assert!(!rt.state.appearance.disable_animations, "on by default");
        let root = std::env::temp_dir().join(format!("flexspeak-motion-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        crate::settings::save(&path, &crate::settings::Settings::default()).unwrap();
        rt.state.settings_path = Some(path.clone());
        // Motion follows More Themes, below the fold.
        scroll_into_view(&mut rt, "settings-body-Appearance", "disable-animations");
        click(&mut rt, "disable-animations");
        assert!(rt.state.appearance.disable_animations);
        let saved = crate::settings::load(&path).unwrap().unwrap();
        assert!(saved.appearance.disable_animations, "saved right away");
        click(&mut rt, "disable-animations");
        assert!(!rt.state.appearance.disable_animations);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn pressing_change_records_the_next_key_combination() {
        use crate::shortcuts::Binding;
        let ctrl_shift = rune::Mods {
            ctrl: true,
            shift: true,
            ..rune::Mods::default()
        };
        let mut rt = runtime(settings_shortcuts, (900.0, 790.0));
        settle(&mut rt);
        let root = std::env::temp_dir().join(format!("flexspeak-record-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        rt.state.settings_path = Some(path.clone());
        let before = rt.state.keybind_draft.clone();

        click(&mut rt, "change-Mute");
        assert!(
            rt.state.ui.key_capture.focused,
            "the recorder takes the keys"
        );
        rt.key(rune::KeyEvent {
            key: rune::Key::Text("j".into()),
            mods: rune::Mods::default(),
        });
        settle(&mut rt);
        assert_eq!(
            rt.state.keybind_draft.toggle_mute, "J",
            "a single key is enough"
        );
        assert!(
            rt.state.ui.key_capture.text.is_empty(),
            "keys aren't typed in"
        );

        click(&mut rt, "change-Mute");
        rt.key(rune::KeyEvent {
            key: rune::Key::Text("k".into()),
            mods: ctrl_shift,
        });
        settle(&mut rt);
        assert_eq!(rt.state.keybind_draft.toggle_mute, "Ctrl+Shift+K");
        assert!(rt.state.key_capture.is_none());
        let saved = crate::settings::load(&path).unwrap().unwrap();
        assert_eq!(
            saved.keybinds.toggle_mute, "Ctrl+Shift+K",
            "saved right away"
        );

        // A combination already in use is refused and the recorder keeps listening.
        click(&mut rt, "change-Deafen");
        rt.key(rune::KeyEvent {
            key: rune::Key::Text("k".into()),
            mods: ctrl_shift,
        });
        settle(&mut rt);
        assert_eq!(rt.state.keybind_draft.toggle_deafen, before.toggle_deafen);
        assert!(rt.state.key_capture.as_ref().unwrap().error.is_some());

        // Escape stops listening and leaves the shortcut alone, without closing Settings.
        rt.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        });
        settle(&mut rt);
        assert!(rt.state.key_capture.is_none());
        assert_eq!(rt.state.settings_page, Some(SettingsPage::Shortcuts));
        assert_eq!(
            rt.state.keybind_draft.get(Binding::Deafen),
            before.toggle_deafen
        );

        // Only push-to-talk may be emptied.
        click(&mut rt, "change-PushToTalk");
        rt.key(rune::KeyEvent {
            key: rune::Key::Backspace,
            mods: rune::Mods::default(),
        });
        settle(&mut rt);
        assert!(rt.state.keybind_draft.push_to_talk.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn extra_modifiers_are_chosen_on_the_page_and_saved_with_the_shortcuts() {
        let mut rt = runtime(settings_shortcuts, (900.0, 790.0));
        settle(&mut rt);
        let root = std::env::temp_dir().join(format!("flexspeak-extra-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        rt.state.settings_path = Some(path.clone());
        let saved = || crate::settings::load(&path).unwrap().unwrap().keybinds;

        // Pressed while a key is being recorded, it ends that instead of taking the keys back.
        click(&mut rt, "change-Mute");
        click(&mut rt, "extra-modifiers");
        assert!(rt.state.key_capture.is_none());
        assert!(rt.state.keybinds.extra_modifiers && saved().extra_modifiers);
        assert_eq!(saved().toggle_mute, "Ctrl+Shift+M");

        // Recording another key keeps the choice.
        click(&mut rt, "change-Mute");
        rt.key(rune::KeyEvent {
            key: rune::Key::Text("j".into()),
            mods: rune::Mods::default(),
        });
        settle(&mut rt);
        assert!(saved().extra_modifiers && saved().toggle_mute == "J");
        click(&mut rt, "extra-modifiers");
        assert!(!rt.state.keybinds.extra_modifiers && !saved().extra_modifiers);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A dead key, `^` on a German keyboard, reaches the window only as a physical key: it types
    /// nothing until the next letter.
    #[test]
    fn a_dead_key_is_recorded_and_shown_as_what_is_printed_on_it() {
        use crate::keyboard;
        use global_hotkey::hotkey::Code;
        use rune::{PhysicalInput, PhysicalKeyCode};
        let mut rt = runtime(settings_shortcuts, (900.0, 790.0));
        settle(&mut rt);
        let press = |rt: &mut Runtime<App>, key| {
            let input = PhysicalInput::Key {
                key,
                mods: rune::Mods::default(),
                pressed: true,
                repeat: false,
                text: None,
                consumed_mods: rune::Mods::default(),
            };
            rt.physical_key_input_with_modifier(input, None, None, None);
            settle(rt);
        };
        click(&mut rt, "change-Mute");
        press(&mut rt, PhysicalKeyCode::Backquote);
        let Some(key) = keyboard::key_at(Code::Backquote) else {
            // Not on this computer's keyboard.
            assert!(rt.state.key_capture.as_ref().unwrap().error.is_some());
            return;
        };
        assert!(rt.state.key_capture.is_none(), "it was heard");
        let saved = rt.state.keybind_draft.toggle_mute.clone();
        assert_eq!(saved, keyboard::name(key));
        // The push-to-talk hint and the buttons' tooltips call it what the row does.
        rt.state.keybinds.toggle_mute = saved.clone();
        let help = crate::ui::home::microphone_help(&rt.state);
        assert!(help.contains(&keyboard::label(&saved)), "{help}");
    }

    #[test]
    fn the_monster_page_waits_for_the_sign_in_in_settings() {
        let mut rt = runtime(account_sign_in_passkey, (1100.0, 720.0));
        settle(&mut rt);
        assert!(rt.find("monster-sign-in").is_some());
        // A passkey can't be skipped.
        assert!(rt.find("monster-enter").is_none());
        // Closed halfway, the page leads back to the step it was at.
        rt.state.settings_page = None;
        rt.state.tab = crate::Tab::Monster;
        rt.invalidate();
        settle(&mut rt);
        assert!(rt.find("monster-add").is_none());
        click(&mut rt, "monster-open-account");
        settle(&mut rt);
        assert_eq!(rt.state.settings_page, Some(SettingsPage::Account));
        assert!(rt.find("monster-passkey").is_some());

        let mut rt = runtime(account_sign_in_identity, (1100.0, 720.0));
        settle(&mut rt);
        // Linking the identity is optional: the account opens without it.
        click(&mut rt, "monster-enter");
        settle(&mut rt);
        assert!(rt.find("monster-sign-in").is_none());
        assert!(rt.find("account-sign-out").is_some(), "signed in");
        rt.state.settings_page = None;
        rt.state.tab = crate::Tab::Monster;
        rt.invalidate();
        settle(&mut rt);
        assert!(rt.find("monster-needs-account").is_none());
        assert!(rt.find("monster-add").is_some());
    }

    #[test]
    fn the_card_about_usage_data_offers_ok_and_the_settings() {
        let mut rt = runtime(data_notice, (1280.0, 1200.0));
        settle(&mut rt);
        click(&mut rt, "notice-data-settings");
        settle(&mut rt);
        assert_eq!(rt.state.settings_page, Some(SettingsPage::Account));
        assert!(rt.find("notice-data").is_none(), "not over the switches");
        assert!(rt.state.recap.asks() && rt.state.problem_reports.is_none());
        // Switched off there, the card goes on about the other one.
        click(&mut rt, "recap-count");
        settle(&mut rt);
        assert!(!rt.state.recap.asks() && !rt.state.recap.counting());
        deliver(&mut rt, crate::Message::CloseSettings);
        settle(&mut rt);
        assert!(rt.find("notice-data").is_some(), "looking isn't an answer");
        click(&mut rt, "notice-data-ok");
        settle(&mut rt);
        assert!(rt.find("notice-data").is_none());
        assert_eq!(rt.state.problem_reports, Some(true));
        assert!(!rt.state.recap.counting(), "that stays off");

        // Nothing lies over the switches in the smallest window either.
        let mut rt = runtime(data_notice, (760.0, 560.0));
        settle(&mut rt);
        click(&mut rt, "notice-data-settings");
        settle(&mut rt);
        for switch in ["recap-count", "problem-reports"] {
            scroll_into_view(&mut rt, "settings-body-Account", switch);
            click(&mut rt, switch);
            settle(&mut rt);
        }
        assert!(!rt.state.recap.asks() && !rt.state.recap.counting());
        assert_eq!(rt.state.problem_reports, Some(false));

        let mut rt = runtime(data_notice, (1280.0, 1200.0));
        settle(&mut rt);
        click(&mut rt, "notice-data-ok");
        settle(&mut rt);
        assert!(rt.find("notice-data").is_none());
        assert!(rt.state.recap.counting());
        assert_eq!(rt.state.problem_reports, Some(true));
    }

    #[test]
    fn a_passkey_step_has_a_way_back_and_a_deletion_under_way_has_none() {
        let mut rt = runtime(account_sign_in_passkey_confirm, (1280.0, 1200.0));
        settle(&mut rt);
        click(&mut rt, "monster-other-address");
        settle(&mut rt);
        assert_eq!(rt.state.monster.gate, Some(crate::monster::Gate::Email));

        let mut rt = runtime(account_deleting, (1280.0, 1200.0));
        settle(&mut rt);
        click(&mut rt, "account-delete-prompt-cancel");
        settle(&mut rt);
        assert!(rt.state.ui.account_delete);
    }

    #[test]
    fn usage_data_is_deleted_only_when_confirmed() {
        let mut rt = runtime(account_signed_in, (1280.0, 1200.0));
        settle(&mut rt);
        click(&mut rt, "recap-delete");
        settle(&mut rt);
        click(&mut rt, "recap-delete-prompt-cancel");
        settle(&mut rt);
        assert!(rt.state.recap.counting() && !rt.state.recap.erasing());
        click(&mut rt, "recap-delete");
        settle(&mut rt);
        click(&mut rt, "recap-delete-prompt-confirm");
        settle(&mut rt);
        assert!(rt.find("recap-delete-prompt-confirm").is_none());
        assert!(!rt.state.recap.counting() && rt.state.recap.erasing());
        assert!(!rt.state.recap.asks(), "the card stays away");
    }

    #[test]
    fn without_a_server_the_page_needs_no_account() {
        let mut rt = runtime(monster_board, (1100.0, 900.0));
        settle(&mut rt);
        assert!(rt.find("monster-sign-in").is_none());
        assert!(rt.find("monster-account").is_none());
        click(&mut rt, "monster-tab-leaderboard");
        settle(&mut rt);
        assert!(rt.find("monster-leaderboard-local").is_some());
        assert!(
            rt.state.monster.sent.is_empty(),
            "nothing asked of a server"
        );
    }

    /// The list opens over the dialog, a pick changes this server alone, and Escape closes the
    /// list before the dialog.
    #[test]
    fn an_identity_is_picked_in_the_server_dialog() {
        let mut rt = runtime(server_edit_identity, (1280.0, 800.0));
        settle(&mut rt);
        click(&mut rt, "server-identity-trigger");
        assert_eq!(rt.state.ui.open, Some("server-identity"));
        key(&mut rt, rune::Key::Escape, false);
        assert_eq!(rt.state.ui.open, None);
        assert!(rt.state.server_editor.is_some(), "the dialog stays");
        click(&mut rt, "server-identity-trigger");
        click(&mut rt, "option2");
        assert_eq!(
            rt.state.server_editor.as_ref().unwrap().identity,
            "b".repeat(40)
        );
        assert_eq!(rt.state.servers[0].identity, "a".repeat(40), "not yet");
        click(&mut rt, "submit-server");
        assert_eq!(rt.state.servers[0].identity, "b".repeat(40));
        assert!(rt.state.servers[1].identity.is_empty());
    }

    /// The dialog tells the server's name from yours, and keeps each where it belongs.
    #[test]
    fn a_server_gets_a_nickname_of_its_own_in_its_dialog() {
        let mut rt = runtime(server_edit, (760.0, 560.0));
        settle(&mut rt);
        assert_eq!(rt.state.ui.server_name.text, "Friday Squad");
        assert_eq!(rt.state.ui.server_nickname.text, "");
        let _ = rt.state.update(crate::Message::ServerNickname("Jo".into()));
        rt.state.sync_fields();
        rt.invalidate();
        settle(&mut rt);
        click(&mut rt, "submit-server");
        assert!(rt.state.server_editor.is_some(), "too short for a server");
        let _ = rt
            .state
            .update(crate::Message::ServerNickname(" Jan P ".into()));
        rt.invalidate();
        settle(&mut rt);
        click(&mut rt, "submit-server");
        assert!(rt.state.server_editor.is_none());
        let server = &rt.state.servers[1];
        assert_eq!(server.own_nickname(), Some("Jan P"));
        assert_eq!(server.name, "Friday Squad");
        assert_eq!(rt.state.nickname, "Jan", "the others keep the usual one");
    }

    /// An identity a saved server connects with can't be removed from under it.
    #[test]
    fn only_an_unused_identity_is_removed_and_on_the_second_press() {
        let mut rt = runtime(settings_identities, (1280.0, 1000.0));
        settle(&mut rt);
        let remove = |id: &str| format!("remove-identity-{}", id.repeat(40));
        click(&mut rt, &remove("a"));
        assert_eq!(rt.state.identities.removing, None);
        click(&mut rt, &remove("b"));
        assert_eq!(rt.state.identities.removing, Some("b".repeat(40)));
    }

    #[test]
    fn the_identity_is_linked_through_the_server() {
        use crate::monster::{Answer, Effect, api};
        let mut rt = runtime(account_sign_in_identity, (1100.0, 900.0));
        settle(&mut rt);
        click(&mut rt, "monster-link-identity-0");
        settle(&mut rt);
        assert_eq!(rt.state.monster.sent, [Effect::Link(SCENE_UID.into())]);
        assert!(
            rt.find("monster-linked-0").is_none(),
            "not until it answers"
        );
        deliver(
            &mut rt,
            crate::Message::MonsterAnswer(Answer::Linked(
                SCENE_UID.into(),
                Ok(api::Me {
                    id: 1,
                    name: "Sam".into(),
                    needs_name: false,
                    email: SCENE_EMAIL.into(),
                    hidden: false,
                    imported: true,
                    identities: vec![api::LinkedIdentity {
                        uid: SCENE_UID.into(),
                        source: "Flexspeak".into(),
                        linked_at: 1,
                    }],
                }),
            )),
        );
        settle(&mut rt);
        assert!(rt.find("monster-linked-0").is_some());
        click(&mut rt, "monster-enter");
        settle(&mut rt);
        assert_eq!(rt.state.monster.gate, None);
    }

    #[test]
    fn a_leaderboard_row_opens_that_persons_board_and_back_returns() {
        use crate::monster::{Answer, Effect, Ranking, Section, api};
        let mut rt = runtime(monster_leaderboard, (1100.0, 1200.0));
        settle(&mut rt);
        click(&mut rt, "monster-person-3");
        settle(&mut rt);
        assert_eq!(rt.state.monster.section, Section::Person(3));
        assert_eq!(rt.state.monster.sent, [Effect::Person(3)]);
        assert!(rt.find("monster-person-loading").is_some());
        let cans = scene_cans(3);
        deliver(
            &mut rt,
            crate::Message::MonsterAnswer(Answer::Person(
                3,
                Ok(api::Collection {
                    user: 3,
                    name: "Kai".into(),
                    cans: cans
                        .iter()
                        .map(|can| api::Can {
                            id: can.id,
                            flavour: can.flavour.clone(),
                            at: can.at,
                            rarity: can.rarity,
                            seed: can.seed,
                            legacy: false,
                        })
                        .collect(),
                }),
            )),
        );
        settle(&mut rt);
        assert!(rt.find("monster-person-loading").is_none());
        assert!(rt.find("monster-person").is_some());
        // Someone else's cards open large too, but can't be put in your cabinet.
        let selected = rt.state.monster.selected.clone();
        let card = format!("card-{}", cans.last().unwrap().identity());
        scroll_into_view(&mut rt, "monster-scroll-person-3", &card);
        click(&mut rt, &card);
        assert!(viewer_open(&rt));
        assert!(rt.find("viewer-on").is_some(), "on to the next one");
        assert!(rt.find("viewer-feature").is_none());
        assert!(rt.find("viewer-replay").is_none());
        key(&mut rt, rune::Key::Escape, false);
        settle(&mut rt);
        assert!(rt.state.ui.monster.viewing.is_none());
        assert_eq!(rt.state.monster.section, Section::Person(3));
        assert_eq!(rt.state.monster.selected, selected);
        let back = rt.state.back();
        rt.state.update(back);
        settle(&mut rt);
        assert_eq!(rt.state.monster.section, Section::Leaderboard);
        assert_eq!(
            rt.state.monster.sent.last(),
            Some(&Effect::Leaderboard(Ranking::Collection)),
            "back to a fresh leaderboard"
        );
    }

    #[test]
    fn changing_the_ranking_asks_the_server_again() {
        use crate::monster::{Effect, Ranking};
        let mut rt = runtime(monster_leaderboard, (1100.0, 1200.0));
        settle(&mut rt);
        click(&mut rt, "monster-rank-1");
        settle(&mut rt);
        assert_eq!(rt.state.monster.ranking, Ranking::Legendary);
        assert_eq!(
            rt.state.monster.sent,
            [Effect::Leaderboard(Ranking::Legendary)]
        );
    }

    #[test]
    fn the_leaderboard_never_ranks_by_cans_drunk() {
        use crate::monster::{Can, Person, Ranking, ranked, standing};
        let can = |flavour: &str, n: i64| Can {
            id: n,
            flavour: flavour.into(),
            at: 0,
            rarity: crate::monster::Rarity::Common,
            seed: 0,
        };
        // A hundred cans of one flavour against three different flavours.
        let heavy: Vec<Can> = (0..100).map(|n| can("original", n)).collect();
        let varied: Vec<Can> = ["original", "ultra-gold", "mango-loco"]
            .iter()
            .enumerate()
            .map(|(n, flavour)| can(flavour, n as i64))
            .collect();
        let people = [
            Person {
                user: 1,
                name: "Heavy".into(),
                you: false,
                standing: standing(&heavy),
            },
            Person {
                user: 2,
                name: "Varied".into(),
                you: false,
                standing: standing(&varied),
            },
        ];
        assert_eq!(ranked(&people, Ranking::Flavours, true)[0].user, 2);
    }

    #[test]
    fn hiding_takes_you_off_the_leaderboard() {
        use crate::monster::Effect;
        let mut rt = runtime(monster_leaderboard, (1100.0, 1200.0));
        settle(&mut rt);
        assert!(rt.find("monster-person-1").is_some());
        click(&mut rt, "monster-hide-me");
        settle(&mut rt);
        assert_eq!(rt.state.monster.sent, [Effect::Hide(true)]);
        assert!(rt.find("monster-person-1").is_none(), "at once");
        assert!(rt.find("monster-show-me").is_some());
        click(&mut rt, "monster-show-me");
        settle(&mut rt);
        assert_eq!(rt.state.monster.sent.last(), Some(&Effect::Hide(false)));
        assert!(rt.find("monster-person-1").is_some());
    }

    #[test]
    fn a_code_is_sent_only_to_something_shaped_like_an_address() {
        use crate::monster::{Answer, Effect, Gate};
        let mut rt = runtime(account_sign_in_email, (1100.0, 720.0));
        settle(&mut rt);
        click(&mut rt, "monster-send-code");
        settle(&mut rt);
        assert_eq!(
            rt.state.monster.sent,
            [Effect::LoginStart(SCENE_EMAIL.into())]
        );
        assert_eq!(rt.state.monster.gate, Some(Gate::Email), "until it answers");
        deliver(
            &mut rt,
            crate::Message::MonsterAnswer(Answer::LoginStarted(SCENE_EMAIL.into(), Ok(()))),
        );
        settle(&mut rt);
        assert_eq!(rt.state.monster.gate, Some(code_step(false, None)));

        let mut rt = runtime(
            |s| {
                account_sign_in_email(s);
                s.ui.monster_email.text = "sam".into();
            },
            (1100.0, 720.0),
        );
        settle(&mut rt);
        click(&mut rt, "monster-send-code");
        settle(&mut rt);
        assert_eq!(rt.state.monster.gate, Some(Gate::Email));
        assert!(rt.state.monster.sent.is_empty());
    }

    #[test]
    fn a_wrong_code_shows_the_tries_the_server_counts() {
        use crate::monster::{Answer, Effect, api};
        let mut rt = runtime(account_sign_in_code, (1100.0, 720.0));
        settle(&mut rt);
        click(&mut rt, "monster-check-code");
        settle(&mut rt);
        assert_eq!(
            rt.state.monster.sent,
            [Effect::LoginFinish {
                email: SCENE_EMAIL.into(),
                code: "482913".into()
            }]
        );
        deliver(
            &mut rt,
            crate::Message::MonsterAnswer(Answer::LoginFinished(Err(api::Problem {
                error: api::problem::WRONG_CODE.into(),
                message: "That code doesn't match.".into(),
                tries_left: Some(2),
            }))),
        );
        settle(&mut rt);
        assert_eq!(rt.state.monster.gate, Some(code_step(true, Some(2))));
        assert!(rt.find("monster-wrong-code").is_some());
        // Typing again clears it.
        deliver(&mut rt, crate::Message::MonsterSignInTyped);
        settle(&mut rt);
        assert!(rt.find("monster-wrong-code").is_none());
    }

    #[test]
    fn the_passkey_opens_in_the_browser_and_cancel_stops_waiting() {
        use crate::monster::Effect;
        let mut rt = runtime(account_sign_in_passkey, (1100.0, 720.0));
        settle(&mut rt);
        click(&mut rt, "monster-passkey");
        settle(&mut rt);
        assert_eq!(
            rt.state.monster.sent[0],
            Effect::Browse(format!("{SCENE_SERVER}/passkey#ticket=scene-ticket"))
        );
        assert!(matches!(rt.state.monster.sent[1], Effect::Poll { .. }));
        assert!(rt.find("monster-passkey-browser").is_some());
        click(&mut rt, "monster-passkey-cancel");
        settle(&mut rt);
        assert_eq!(
            rt.state.monster.gate,
            Some(passkey_step(crate::monster::PasskeyStep::Create, false))
        );
    }

    #[test]
    fn a_flavour_tapped_online_opens_its_card_when_the_server_answers() {
        use crate::monster::{Answer, Effect, Rarity, api};
        let mut rt = runtime(monster_signed_in, (1100.0, 1500.0));
        settle(&mut rt);
        let before = rt.state.monster.cans.len();
        click(&mut rt, "monster-line-juice");
        click(&mut rt, "monster-flavour-khaotic");
        assert!(rt.state.monster.sent.is_empty(), "it asks first");
        click(&mut rt, "add-can-confirm");
        let [Effect::Add(add)] = &rt.state.monster.sent[..] else {
            panic!("{:?}", rt.state.monster.sent)
        };
        assert_eq!(add.flavour, "khaotic");
        assert_eq!(
            rt.state.monster.cans.len(),
            before,
            "nothing until it answers"
        );
        // While it's out, another tap waits.
        click(&mut rt, "monster-flavour-khaotic");
        assert!(rt.find("add-can-confirm").is_none());
        assert_eq!(rt.state.monster.sent.len(), 1);
        deliver(
            &mut rt,
            crate::Message::MonsterAnswer(Answer::Added(Ok(api::Can {
                id: 999,
                flavour: "khaotic".into(),
                at: chrono::Utc::now().timestamp(),
                rarity: Rarity::Rare,
                seed: 5,
                legacy: false,
            }))),
        );
        settle(&mut rt);
        assert_eq!(rt.state.monster.cans.len(), before + 1);
        assert!(rt.state.monster.reveal.is_some(), "it opens");
        assert!(
            rt.state.ui.monster.line.is_none(),
            "back to what is likely next"
        );

        // A refusal shows the server's words, adds nothing and leaves the flavour in reach.
        let mut rt = runtime(monster_signed_in, (1100.0, 1500.0));
        settle(&mut rt);
        deliver(&mut rt, crate::Message::MonsterSearch("khaotic".into()));
        settle(&mut rt);
        click(&mut rt, "monster-flavour-khaotic");
        click(&mut rt, "add-can-confirm");
        deliver(
            &mut rt,
            crate::Message::MonsterAnswer(Answer::Added(Err(api::Problem {
                error: api::problem::SLOW_DOWN.into(),
                message: "Too many cans at once. Wait a minute.".into(),
                tries_left: None,
            }))),
        );
        settle(&mut rt);
        assert_eq!(rt.state.monster.cans.len(), before);
        assert!(rt.find("monster-notice").is_some());
        assert!(rt.state.monster.reveal.is_none());
        assert_eq!(rt.state.monster.query, "khaotic");
        assert!(rt.find("monster-flavour-khaotic").is_some());
    }

    #[test]
    fn a_username_is_picked_from_the_leaderboard_or_the_account() {
        use crate::monster::{Answer, Effect, Gate, api};
        let mut rt = runtime(monster_leaderboard_unnamed, (1100.0, 900.0));
        rt.state.nickname = "Robin".into();
        settle(&mut rt);
        click(&mut rt, "monster-choose-name");
        settle(&mut rt);
        assert_eq!(rt.state.settings_page, Some(SettingsPage::Account));
        assert_eq!(rt.state.monster.gate, Some(Gate::Name { asked: true }));
        assert_eq!(
            rt.state.ui.monster_name.text, "Robin",
            "the nickname, to start"
        );
        rt.state.monster.sent.clear();
        click(&mut rt, "monster-save-name");
        assert_eq!(rt.state.monster.sent, [Effect::Name("Robin".into())]);
        deliver(
            &mut rt,
            crate::Message::MonsterAnswer(Answer::Named(Ok(api::Me {
                name: "Robin".into(),
                ..scene_me()
            }))),
        );
        settle(&mut rt);
        assert_eq!(rt.state.monster.gate, None);
        // From then on it starts with the username there is.
        rt.state.nickname = "Other".into();
        click(&mut rt, "account-username");
        settle(&mut rt);
        assert_eq!(rt.state.ui.monster_name.text, "Robin");
        click(&mut rt, "monster-keep-name");
        assert_eq!(rt.state.monster.gate, None);
    }

    #[test]
    fn sign_out_returns_to_the_first_step() {
        use crate::monster::{Effect, Gate};
        let mut rt = runtime(account_signed_in, (1100.0, 900.0));
        settle(&mut rt);
        rt.state.monster.sent.clear();
        click(&mut rt, "account-sign-out");
        settle(&mut rt);
        assert_eq!(
            rt.state.monster.sent,
            [Effect::Keep(None), Effect::SignOut("scene".into())]
        );
        assert_eq!(rt.state.monster.gate, Some(Gate::Email));
        assert!(rt.find("monster-sign-in").is_some());
        assert!(rt.state.monster.cans.is_empty());
    }

    /// Hands the app a message from outside the view, as a finished task does, and redraws.
    fn deliver(rt: &mut Runtime<App>, message: crate::Message) {
        let _ = rt.state.update(message);
        rt.invalidate();
    }

    fn settle(rt: &mut Runtime<App>) {
        run(rt, 30, 1.0 / 60.0);
    }

    /// Scrolls `body` a notch at a time until `key` sits wholly inside it.
    fn scroll_into_view(rt: &mut Runtime<App>, body: &str, key: &str) {
        for _ in 0..40 {
            let ([_, top, _, height], _) =
                rt.presented(body).unwrap_or_else(|| panic!("no {body}"));
            let ([_, y, _, h], _) = rt.presented(key).unwrap_or_else(|| panic!("no {key}"));
            if y >= top && y + h <= top + height {
                return;
            }
            let (x, center) = rt.find(body).unwrap();
            rt.wheel(x, center, if y < top { 60.0 } else { -60.0 });
            settle(rt);
        }
        panic!("{key} never came into view");
    }

    fn hover(rt: &mut Runtime<App>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        rt.pointer_move(x, y);
        settle(rt);
    }

    fn click(rt: &mut Runtime<App>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(rt);
    }

    fn drag(rt: &mut Runtime<App>, from: &str, to: &str) {
        let (x, y) = rt.find(from).unwrap_or_else(|| panic!("no {from}"));
        let (to_x, to_y) = rt.find(to).unwrap_or_else(|| panic!("no {to}"));
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_down(x, y);
        rt.pointer_move((x + to_x) / 2.0, (y + to_y) / 2.0);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(to_x, to_y);
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state
                .ui
                .tile_drag
                .as_ref()
                .and_then(|d| d.target.clone()),
            Some(to.trim_start_matches("tile-").to_owned()),
            "dragging {from} over {to} must offer that drop"
        );
        rt.pointer_up(to_x, to_y);
        settle(rt);
        assert!(rt.state.ui.tile_drag.is_none());
    }

    fn order(rt: &Runtime<App>) -> Vec<&str> {
        let watching = &rt.state.server().streaming.watching;
        watching.iter().map(|w| w.stream.id.as_str()).collect()
    }

    fn temp_settings(rt: &mut Runtime<App>, name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "flexspeak-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        rt.state.settings_path = Some(root.join("settings.json"));
        root
    }

    #[test]
    fn the_chat_switches_tabs_takes_typing_folds_and_comes_back() {
        let mut rt = runtime(chat_tabs, (1180.0, 790.0));
        let root = temp_settings(&mut rt, "chat-column");
        settle(&mut rt);
        assert!(rt.find("chat").is_some());
        assert_eq!(rt.state.server().chat.unread(&mara()), 2);

        click(&mut rt, "chat-tab-uid-2");
        assert_eq!(rt.state.server().chat.target, mara());
        assert_eq!(
            rt.state.server().chat.unread(&mara()),
            0,
            "opening it reads it"
        );
        assert!(rt.state.ui.chat_input.focused, "ready to answer");
        rt.key(rune::KeyEvent {
            key: rune::Key::Text("ok".into()),
            mods: rune::Mods::default(),
        });
        settle(&mut rt);
        assert_eq!(rt.state.server().chat.draft, "ok");
        click(&mut rt, "chat-tab-uid-2-close");
        assert_eq!(rt.state.server().chat.target, chat::Scope::Channel);
        assert!(rt.find("chat-tab-uid-2").is_none());

        click(&mut rt, "chat-fold");
        settle(&mut rt);
        assert!(rt.state.chat_options.hidden);
        assert!(rt.find("chat").is_none(), "the stage has its corner back");
        assert!(rt.find("chat-button").is_some(), "its button stays");
        assert!(
            crate::settings::load(&root.join("settings.json"))
                .unwrap()
                .unwrap()
                .chat
                .hidden,
            "saved right away"
        );
        click(&mut rt, "chat-button");
        assert!(!rt.state.chat_options.hidden && rt.find("chat").is_some());

        // ⇧⌘C does the same from the keyboard.
        rt.key(rune::KeyEvent {
            key: rune::Key::Command('c'),
            mods: rune::Mods {
                shift: true,
                cmd: true,
                ..Default::default()
            },
        });
        settle(&mut rt);
        assert!(rt.state.chat_options.hidden);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_chats_top_edge_drags_its_height_which_is_kept() {
        let mut rt = runtime(chat_tabs, (1180.0, 900.0));
        let root = temp_settings(&mut rt, "chat-height");
        settle(&mut rt);
        let pull = |rt: &mut Runtime<App>, by: f32| {
            let (x, y) = rt.find("chat-edge").unwrap();
            rt.pointer_move(x, y);
            rt.frame(1.0 / 60.0);
            rt.pointer_down(x, y);
            for step in 1..=10 {
                rt.pointer_move(x, y + by * step as f32 / 10.0);
                rt.frame(1.0 / 60.0);
            }
            rt.pointer_up(x, y + by);
            settle(rt);
        };
        let saved = || {
            crate::settings::load(&root.join("settings.json"))
                .unwrap()
                .unwrap()
                .chat_height
        };
        let stage = rect(&rt, "main-pane");
        let usual = rect(&rt, "chat")[3];
        pull(&mut rt, -60.0);
        let taller = rect(&rt, "chat")[3];
        assert!((taller - usual - 60.0).abs() < 4.0, "{usual} to {taller}");
        assert_eq!(saved(), Some(taller as u16));
        // It never leaves the stage, nor gets too short to read in.
        pull(&mut rt, -2000.0);
        let under = stage[1] + theme::size::PANEL_HEADER;
        assert_eq!(rect(&rt, "chat")[1], under, "clear of the stage's own line");
        pull(&mut rt, 2000.0);
        assert!(rect(&rt, "chat")[3] >= 200.0 && !rt.state.chat_options.hidden);
        // A double-click gives it its usual height back.
        let (x, y) = rt.find("chat-edge").unwrap();
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }
        settle(&mut rt);
        assert_eq!(rect(&rt, "chat")[3], usual);
        assert_eq!(saved(), None);
        assert_eq!(rect(&rt, "main-pane"), stage);
        let _ = std::fs::remove_dir_all(root);
    }

    /// The chat lies over the stage: opening and folding it moves neither the picture nor the
    /// sidebar, and it stands in the stage's bottom right corner.
    #[test]
    fn the_chat_opens_over_the_stages_corner_without_moving_the_picture() {
        for full in [false, true] {
            let mut rt = runtime(
                if full {
                    evening_fullscreen
                } else {
                    evening_chat_hidden
                },
                (2560.0, 1392.0),
            );
            let root = temp_settings(&mut rt, if full { "corner-full" } else { "corner" });
            settle(&mut rt);
            let before = (rect(&rt, "main-pane"), rect(&rt, "video"));
            click(&mut rt, "chat-button");
            settle(&mut rt);
            let [x, y, wide, tall] = rect(&rt, "chat");
            assert_eq!((rect(&rt, "main-pane"), rect(&rt, "video")), before);
            assert_eq!((x + wide, y + tall), (2560.0, 1392.0));
            assert!(rt.state.ui.chat_input.focused, "ready to write");
            assert!(rt.find("chat-corner").is_none());
            // A press on the chat's own empty room stays there.
            let (x, y) = rt.find("chat").unwrap();
            for _ in 0..2 {
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
            }
            settle(&mut rt);
            assert_eq!(rt.state.ui.fullscreen.is_some(), full);
            click(&mut rt, "input");
            key(&mut rt, rune::Key::Escape, false);
            settle(&mut rt);
            assert!(rt.find("chat").is_none(), "Escape folds it");
            assert_eq!(rt.state.ui.fullscreen.is_some(), full);
            assert_eq!((rect(&rt, "main-pane"), rect(&rt, "video")), before);
            let _ = std::fs::remove_dir_all(root);
        }
    }

    /// The send arrow opens under the button that opened the chat.
    #[test]
    fn a_double_click_on_the_chats_button_sends_nothing() {
        fn folded_with_a_file(s: &mut App) {
            evening_chat_hidden(s);
            s.server_mut().files_ready = true;
            attach(s, "Pasted image 2026-12-08 21.14.07.png", 1_340_000);
        }
        let mut rt = runtime(folded_with_a_file, (2560.0, 1392.0));
        let root = temp_settings(&mut rt, "chat-double");
        settle(&mut rt);
        let (x, y) = rt.find("chat-button").unwrap();
        rt.pointer_move(x, y);
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1.0 / 60.0);
            rt.frame(1.0 / 60.0);
        }
        settle(&mut rt);
        assert!(!rt.state.chat_options.hidden);
        let [left, top, wide, tall] = rect(&rt, "chat-send");
        assert!(
            (left..left + wide).contains(&x) && (top..top + tall).contains(&y),
            "the arrow lies where the button was"
        );
        assert_eq!(rt.state.server().chat.attached.len(), 1);
        // Once that moment is over the arrow sends as ever.
        rt.state.ui.chat_opened = None;
        click(&mut rt, "chat-send");
        assert!(rt.state.server().chat.attached.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    /// Over a picture the chat's button comes and goes with the stream's bar, unless something
    /// waits; full screen, only what was written to you keeps it there.
    #[test]
    fn the_chats_button_leaves_the_picture_alone_until_something_waits() {
        let button = |scene: fn(&mut App), rest: bool| {
            let mut rt = runtime(scene, (1280.0, 800.0));
            rt.state.ui.streams_hover = !rest;
            rt.invalidate();
            settle(&mut rt);
            rt.find("chat-corner").is_some()
        };
        fn channel_waits(s: &mut App) {
            evening_chat_hidden(s);
            s.server_mut().chat.mark_unread(&chat::Scope::Channel);
        }
        fn channel_waits_full(s: &mut App) {
            channel_waits(s);
            s.ui.fullscreen = Some(s.server().streaming.arrangement());
        }
        fn private_waits_full(s: &mut App) {
            channel_waits_full(s);
            s.server_mut().chat.mark_unread(&mara());
        }
        assert!(button(evening_chat_hidden, false));
        assert!(!button(evening_chat_hidden, true));
        assert!(button(channel_waits, true));
        assert!(!button(channel_waits_full, true));
        assert!(button(private_waits_full, true));
        assert!(button(evening_quiet, true), "the empty stage always has it");
        // Several streams keep it in the line over them.
        let mut rt = runtime(multiview_four, (1280.0, 800.0));
        settle(&mut rt);
        assert!(rt.find("chat-corner").is_none() && rt.find("chat-button").is_some());
    }

    #[test]
    fn the_chat_keeps_its_place_in_the_smallest_window() {
        let mut rt = runtime(chat_tabs, crate::MIN_SIZE);
        let root = temp_settings(&mut rt, "chat-small");
        settle(&mut rt);
        let ([_, y, wide, tall], _) = rt.presented("chat").unwrap();
        assert!(tall >= 200.0 && wide >= 200.0, "{wide} x {tall}");
        assert!(y >= theme::size::HEADER && y + tall <= crate::MIN_SIZE.1);
        // ⇧⌘C folds it and opens it again.
        let toggle = |rt: &mut Runtime<App>| {
            rt.key(rune::KeyEvent {
                key: rune::Key::Command('c'),
                mods: rune::Mods {
                    shift: true,
                    cmd: true,
                    ..Default::default()
                },
            });
            settle(rt);
        };
        toggle(&mut rt);
        assert!(rt.find("chat").is_none() && rt.find("chat-button").is_some());
        toggle(&mut rt);
        assert!(rt.find("chat").is_some());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn double_clicking_someone_opens_their_private_chat() {
        let mut rt = runtime(connected, (1180.0, 790.0));
        settle(&mut rt);
        let (x, y) = rt.find("member-2").expect("Mara's row");
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }
        settle(&mut rt);
        assert_eq!(
            rt.state.server().chat.target,
            chat::Scope::Private("uid-2".into())
        );
        assert!(rt.state.ui.chat_input.focused, "ready to write");
        assert!(rt.find("chat-tab-uid-2").is_some());
        // Your own row does nothing.
        let (x, y) = rt.find("member-1").unwrap();
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }
        settle(&mut rt);
        assert_eq!(
            rt.state.server().chat.target,
            chat::Scope::Private("uid-2".into())
        );
    }

    #[test]
    fn a_left_channel_keeps_a_tab_to_read_and_offers_to_join_again() {
        let mut rt = runtime(chat_history_tabs, crate::MIN_SIZE);
        settle(&mut rt);
        // The narrow panel holds a few tabs; the mark at the bar's end brings the others in.
        click(&mut rt, "chat-bar-more");
        settle(&mut rt);
        click(&mut rt, "chat-tab-past-2");
        assert_eq!(rt.state.server().chat.target, chat::Scope::Past(2));
        let lines = rt.state.server().chat.shown(chat::Layout::Tabs);
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|line| line.place == "Raid night"));
        // Nothing can be written there, but the channel can be joined from the message box.
        assert!(rt.find("chat-join").is_some());
        rt.state.server_mut().chat.draft = "hello".into();
        let _ = rt.state.update(crate::Message::Chat(chat::Action::Send));
        assert_eq!(rt.state.server().chat.draft, "hello", "nothing was sent");
        click(&mut rt, "chat-tab-past-2-close");
        assert_eq!(rt.state.server().chat.target, chat::Scope::Channel);
        assert!(rt.find("chat-tab-past-2").is_none());
        assert!(rt.find("chat-tab-past-4").is_some());
    }

    #[test]
    fn grouped_tabs_list_their_conversations_under_the_pointer() {
        let mut rt = runtime(chat_grouped, (1180.0, 790.0));
        settle(&mut rt);
        assert!(rt.find("chat-tab-past-2").is_none(), "one tab per kind");
        assert!(rt.find("chat-group-channels-list").is_none());
        // Pressing the channel group lists them at once; pointing does after a moment.
        click(&mut rt, "chat-group-channels");
        assert!(rt.find("chat-group-channels-list").is_some());
        click(&mut rt, "chat-group-channels-row1");
        assert_eq!(rt.state.server().chat.target, chat::Scope::Past(2));
        assert!(rt.find("chat-group-channels-list").is_none());
        // Pressing the group goes back to the channel you're in.
        click(&mut rt, "chat-group-channels");
        assert_eq!(rt.state.server().chat.target, chat::Scope::Channel);
        // Pressing People opens whoever is waiting.
        click(&mut rt, "chat-group-people");
        assert_eq!(rt.state.server().chat.target, mara());
        assert_eq!(rt.state.server().chat.unread(&mara()), 0);
    }

    #[test]
    fn the_all_tab_shows_every_conversation_and_a_tag_leads_back_to_one() {
        let mut rt = runtime(chat_tabs, (1180.0, 790.0));
        settle(&mut rt);
        assert_eq!(rt.state.server().chat.shown(chat::Layout::Tabs).len(), 4);
        click(&mut rt, "chat-tab-all");
        assert!(rt.state.server().chat.everything);
        assert_eq!(rt.state.server().chat.shown(chat::Layout::Tabs).len(), 7);
        assert_eq!(
            rt.state.server().chat.unread_private(),
            0,
            "all of it is read"
        );
        // The message box chooses where it sends, without leaving the tab.
        click(&mut rt, "chat-to");
        click(&mut rt, "chat-to-row1");
        assert_eq!(rt.state.server().chat.target, chat::Scope::Server);
        assert!(rt.state.server().chat.everything);
        // A line's tag opens its conversation.
        click(&mut rt, "chat-tag-3");
        assert_eq!(rt.state.server().chat.target, mara());
        assert!(!rt.state.server().chat.everything);
        // Grouped has the same tab.
        let mut rt = runtime(chat_grouped, (1180.0, 790.0));
        settle(&mut rt);
        click(&mut rt, "chat-tab-all");
        assert!(rt.state.server().chat.everything);
        click(&mut rt, "chat-group-channels");
        assert!(!rt.state.server().chat.everything);
    }

    #[test]
    fn grouped_chips_narrow_the_feed_to_one_channel_or_person() {
        let mut rt = runtime(chat_feed_grouped, (1180.0, 790.0));
        settle(&mut rt);
        let shown = |rt: &Runtime<App>| rt.state.server().chat.shown(chat::Layout::Feed).len();
        assert_eq!(shown(&rt), 10);
        // The chip itself is every channel; its list picks one.
        click(&mut rt, "chat-group-channels");
        assert_eq!(rt.state.server().chat.filter, chat::Filter::Channel);
        assert_eq!(shown(&rt), 7);
        assert!(rt.find("chat-group-channels-list").is_some());
        click(&mut rt, "chat-group-channels-row1");
        assert_eq!(
            rt.state.server().chat.filter,
            chat::Filter::Only(chat::Scope::Past(2))
        );
        assert_eq!(shown(&rt), 2);
        assert_eq!(rt.state.server().chat.target, chat::Scope::Channel);
        // A person: the feed is theirs alone and the message box follows.
        click(&mut rt, "chat-group-people");
        assert_eq!(rt.state.server().chat.filter, chat::Filter::Private);
        click(&mut rt, "chat-group-people-row0");
        assert_eq!(rt.state.server().chat.filter, chat::Filter::Only(mara()));
        assert_eq!(rt.state.server().chat.target, mara());
        assert_eq!(shown(&rt), 2);
        assert!(rt.state.ui.chat_input.focused, "ready to write to them");
        // Its first row is everyone again.
        click(&mut rt, "chat-group-people");
        click(&mut rt, "chat-group-people-whole");
        assert_eq!(rt.state.server().chat.filter, chat::Filter::Private);
        assert!(rt.find("chat-group-people-list").is_none());
        click(&mut rt, "chat-filter-All");
        assert_eq!(shown(&rt), 10);
    }

    #[test]
    fn the_chats_chips_keep_their_places_whatever_is_chosen() {
        for size in [(1180.0, 790.0), crate::MIN_SIZE] {
            let mut rt = runtime(chat_feed_grouped, size);
            settle(&mut rt);
            let places = |rt: &Runtime<App>| {
                [
                    "chat-filter-All",
                    "chat-group-channels",
                    "chat-filter-Server",
                    "chat-group-people",
                ]
                .map(|key| rect(rt, key))
            };
            let before = places(&rt);
            for (chip, row) in [
                ("chat-group-people", Some("chat-group-people-row0")),
                ("chat-group-channels", Some("chat-group-channels-row1")),
                ("chat-filter-Server", None),
                ("chat-filter-All", None),
            ] {
                click(&mut rt, chip);
                if let Some(row) = row {
                    click(&mut rt, row);
                }
                assert_eq!(places(&rt), before, "{chip} at {size:?}");
            }
        }
    }

    #[test]
    fn the_message_box_follows_the_chips_while_nothing_is_written_in_it() {
        let mut rt = runtime(chat_feed_grouped, (1180.0, 790.0));
        settle(&mut rt);
        click(&mut rt, "chat-group-people");
        click(&mut rt, "chat-group-people-row0");
        assert_eq!(rt.state.server().chat.target, mara());
        click(&mut rt, "chat-filter-All");
        assert_eq!(rt.state.server().chat.target, chat::Scope::Channel);
        // Words meant for one person never end up in the channel.
        click(&mut rt, "chat-group-people");
        click(&mut rt, "chat-group-people-row0");
        rt.state.server_mut().chat.draft = "between us".into();
        click(&mut rt, "chat-filter-All");
        assert_eq!(rt.state.server().chat.target, mara());
        // Looking at the server's lines points the box at nobody new.
        rt.state.server_mut().chat.draft.clear();
        click(&mut rt, "chat-group-channels");
        assert_eq!(rt.state.server().chat.target, chat::Scope::Channel);
        click(&mut rt, "chat-filter-Server");
        assert_eq!(rt.state.server().chat.target, chat::Scope::Channel);
    }

    #[test]
    fn pointing_at_one_of_the_chats_lists_closes_the_other() {
        let mut rt = runtime(chat_feed_grouped, (1180.0, 790.0));
        settle(&mut rt);
        rt.poll = Some(super::super::poll);
        click(&mut rt, "chat-group-channels");
        assert!(rt.find("chat-group-channels-list").is_some());
        hover(&mut rt, "chat-group-people");
        // The lists keep real time, and open once the pointer has rested a moment.
        std::thread::sleep(Duration::from_millis(80));
        settle(&mut rt);
        assert!(rt.find("chat-group-people-list").is_some());
        assert!(rt.find("chat-group-channels-list").is_none());
    }

    #[test]
    fn one_feed_narrows_and_its_tags_point_the_message_box() {
        let mut rt = runtime(chat_feed, (1180.0, 790.0));
        settle(&mut rt);
        assert_eq!(rt.state.server().chat.shown(chat::Layout::Feed).len(), 7);
        click(&mut rt, "chat-filter-Private");
        assert_eq!(rt.state.server().chat.filter, chat::Filter::Private);
        assert_eq!(rt.state.server().chat.shown(chat::Layout::Feed).len(), 2);
        // Pressing a line's tag answers there; Escape goes back to the channel.
        click(&mut rt, "chat-tag-3");
        assert_eq!(rt.state.server().chat.target, mara());
        rt.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        });
        settle(&mut rt);
        assert_eq!(rt.state.server().chat.target, chat::Scope::Channel);
        // The chip lists every place to send to.
        click(&mut rt, "chat-to");
        assert!(rt.state.ui.chat_lists[2].open(Instant::now()));
        assert!(rt.find("chat-to-list").is_some());
        // Server is the second row; choosing it closes the list.
        click(&mut rt, "chat-to-row1");
        assert_eq!(rt.state.server().chat.target, chat::Scope::Server);
        assert!(rt.find("chat-to-list").is_none());
    }

    #[test]
    fn a_message_while_the_chat_is_folded_is_answered_on_the_stages_corner() {
        let mut rt = runtime(chat_hidden_private, (1180.0, 790.0));
        let root = temp_settings(&mut rt, "chat-peek");
        settle(&mut rt);
        assert!(rt.find("chat-peek").is_some() && rt.find("chat-toast").is_none());
        assert!(rt.find("chat-corner").is_none(), "in the button's place");
        let [x, y, wide, tall] = rect(&rt, "chat-peek");
        assert!(x + wide > 1160.0 && y + tall > 700.0, "at the bottom right");
        click(&mut rt, "chat-peek-answer");
        settle(&mut rt);
        assert!(rt.find("chat-peek").is_none() && rt.find("chat").is_some());
        assert_eq!(rt.state.server().chat.target, mara());
        assert_eq!(rt.state.server().chat.unread_private(), 0);
        assert!(rt.state.ui.chat_input.focused, "ready to answer");
        // Typing goes to the message, not to the stream's shortcuts.
        key(&mut rt, rune::Key::Text("f".into()), false);
        assert_eq!(rt.state.server().chat.draft, "f");
        assert!(rt.state.ui.fullscreen.is_none());

        // Put away unread, it leaves the chat's button with what waits.
        let mut rt = runtime(chat_hidden_message, (1180.0, 790.0));
        settle(&mut rt);
        assert!(rt.find("chat-peek").is_some());
        click(&mut rt, "chat-peek-dismiss");
        settle(&mut rt);
        assert!(rt.find("chat-peek").is_none() && rt.state.ui.chat_toast.is_none());
        assert!(rt.find("chat-waiting").is_some(), "still unread");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn full_screen_keeps_the_chat_over_the_picture() {
        let mut rt = runtime(chat_hidden_fullscreen, (1180.0, 790.0));
        settle(&mut rt);
        assert!(rt.find("header").is_none() && rt.find("chat-peek").is_some());
        click(&mut rt, "chat-peek-answer");
        settle(&mut rt);
        assert!(rt.find("chat").is_some());
        key(&mut rt, rune::Key::Escape, false);
        settle(&mut rt);
        assert!(rt.find("chat").is_none(), "Escape folds the chat first");
        assert!(
            rt.state.ui.fullscreen.is_some(),
            "and leaves the picture full"
        );
        key(&mut rt, rune::Key::Escape, false);
        assert!(rt.state.ui.fullscreen.is_none());
    }

    #[test]
    fn off_the_stage_a_message_is_a_notice_that_brings_the_chat_back() {
        // Settings covers the stage: a notice card, not a line nobody would see.
        let mut rt = runtime(chat_hidden_settings, (1180.0, 790.0));
        settle(&mut rt);
        assert!(rt.find("chat-toast").is_some() && rt.find("chat-peek").is_none());

        // Statistics has no channels and no chat either. Open Chat goes back to them.
        let mut rt = runtime(chat_hidden_message, (1180.0, 790.0));
        let root = temp_settings(&mut rt, "chat-toast-open");
        settle(&mut rt);
        let _ = rt
            .state
            .update(crate::Message::ShowTab(crate::Tab::Statistics));
        rt.invalidate();
        settle(&mut rt);
        assert!(rt.find("chat-toast").is_some() && rt.find("chat-peek").is_none());
        click(&mut rt, "chat-toast-open");
        assert_eq!(rt.state.tab, crate::Tab::Home);
        assert!(!rt.state.chat_options.hidden && rt.find("chat").is_some());
        assert!(rt.find("chat-toast").is_none());

        // Reply answers in the chat.
        let mut rt = runtime(chat_hidden_private, (1180.0, 790.0));
        let other = temp_settings(&mut rt, "chat-toast-reply");
        settle(&mut rt);
        let _ = rt
            .state
            .update(crate::Message::ShowTab(crate::Tab::Statistics));
        rt.invalidate();
        settle(&mut rt);
        assert!(rt.find("chat-toast").is_some() && rt.find("chat-peek").is_none());
        click(&mut rt, "chat-toast-reply");
        assert_eq!(rt.state.tab, crate::Tab::Home);
        assert!(!rt.state.chat_options.hidden && rt.find("chat").is_some());
        assert_eq!(rt.state.server().chat.target, mara());
        for root in [root, other] {
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[test]
    fn clearing_the_chat_history_takes_two_presses() {
        let mut rt = runtime(settings_chat, (1180.0, 790.0));
        let root = temp_settings(&mut rt, "chat-clear");
        settle(&mut rt);
        scroll_into_view(&mut rt, "settings-body-Chat", "chat-history-clear");
        click(&mut rt, "chat-history-clear");
        assert!(rt.state.ui.chat_clear_armed, "the first press only asks");
        assert!(rt.state.settings_message.is_none());
        click(&mut rt, "chat-history-clear");
        assert!(!rt.state.ui.chat_clear_armed);
        assert_eq!(
            rt.state.settings_message.as_deref(),
            Some("Chat history cleared")
        );
        // Leaving Settings between the two presses forgets the first.
        click(&mut rt, "chat-history-clear");
        rt.state.close_settings();
        assert!(!rt.state.ui.chat_clear_armed);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_restored_conversation_names_the_day_it_was_said() {
        let mut rt = runtime(chat_restored, (1180.0, 790.0));
        settle(&mut rt);
        let today = chrono::Local::now().date_naive();
        let yesterday = today.pred_opt().unwrap();
        assert!(rt.find(&format!("chat-day-{yesterday}")).is_some());
        assert!(rt.find(&format!("chat-day-{today}")).is_some());
        // Only today's lines: no line names the day.
        let mut rt = runtime(chat_tabs, (1180.0, 790.0));
        settle(&mut rt);
        assert!(rt.find(&format!("chat-day-{today}")).is_none());
    }

    #[test]
    fn setup_and_settings_choose_the_chat_layout() {
        let mut rt = runtime(setup_chat, (900.0, 790.0));
        settle(&mut rt);
        click(&mut rt, "chat-layout-Feed");
        assert_eq!(rt.state.chat_options.layout, chat::Layout::Feed);
        assert_eq!(rt.state.onboarding, Some(onboarding::Step::Chat));

        let mut rt = runtime(settings_chat, (1180.0, 790.0));
        let root = temp_settings(&mut rt, "chat-settings");
        settle(&mut rt);
        click(&mut rt, "chat-layout-Feed");
        // The page is taller than the window on some platforms.
        scroll_into_view(&mut rt, "settings-body-Chat", "chat-popups");
        click(&mut rt, "chat-popups");
        let saved = crate::settings::load(&root.join("settings.json"))
            .unwrap()
            .unwrap();
        assert_eq!(saved.chat.layout, chat::Layout::Feed);
        assert!(!saved.chat.popups);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn choosing_the_accounts_settings_applies_them_and_sends_nothing_back() {
        let root =
            std::env::temp_dir().join(format!("flexspeak-settings-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let path = root.join("settings.json");
        let mut rt = runtime(settings_sync_choose, (1100.0, 900.0));
        settle(&mut rt);
        rt.state.settings_path = Some(path.clone());
        assert!(rt.find("settings-sync-computer").is_some());
        click(&mut rt, "settings-sync-account");
        settle(&mut rt);
        assert_eq!(rt.state.nickname, "Sam");
        assert!(rt.find("settings-sync-choice").is_none());
        let saved = crate::settings::load(&path).unwrap().unwrap();
        assert_eq!(saved.nickname, "Sam");
        assert_eq!(saved.settings_sync_version, 6);
        // The next ticks see the change it made, and send none of it back.
        for _ in 0..4 {
            deliver(&mut rt, crate::Message::UsageTick);
        }
        assert!(
            rt.state.settings_sync_sent.is_empty(),
            "{:?}",
            rt.state.settings_sync_sent
        );
        // A check that finds the version it remembers changes nothing.
        let current = rt.state.saved.clone().unwrap();
        let generation = rt.state.settings_sync.generation();
        deliver(
            &mut rt,
            crate::Message::SettingsSyncAnswer(crate::settings_sync::Answer::Fetched(
                generation,
                Ok(Some(settings_sync_copy(6, &current))),
            )),
        );
        assert_eq!(rt.state.saved.as_ref(), Some(&current));
        assert!(rt.state.settings_sync_sent.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_flavour_picked_and_then_cancelled_adds_nothing() {
        let mut rt = runtime(monster_board, (1100.0, 1500.0));
        settle(&mut rt);
        let before = rt.state.monster.cans.len();
        click(&mut rt, "monster-line-juice");
        click(&mut rt, "monster-flavour-khaotic");
        click(&mut rt, "add-can-cancel");
        assert!(rt.find("add-can-confirm").is_none());
        assert_eq!(rt.state.monster.cans.len(), before);
        assert!(rt.state.monster.reveal.is_none());
        // The line is still there, to pick the one beside it.
        assert!(rt.find("monster-flavour-khaotic").is_some());
    }

    #[test]
    fn tapping_a_flavour_adds_a_can_of_it_and_opens_its_card() {
        use crate::monster::Beat;
        let mut rt = runtime(monster_board, (1100.0, 1500.0));
        settle(&mut rt);
        let before = rt.state.monster.cans.len();
        click(&mut rt, "monster-line-juice");
        click(&mut rt, "monster-flavour-khaotic");
        assert_eq!(rt.state.monster.cans.len(), before, "it asks first");
        assert!(rt.find("add-can-confirm").is_some());
        assert!(
            rt.find("add-can-sleep").is_some(),
            "it says where sleep-ready goes"
        );
        click(&mut rt, "add-can-confirm");
        assert!(rt.find("add-can-confirm").is_none());
        assert_eq!(rt.state.monster.cans.len(), before + 1);
        let added = rt.state.monster.cans.last().unwrap().clone();
        assert_eq!(added.flavour, "khaotic");
        assert!(added.at > 0, "saved with when it was drunk");
        // Its can stands in the cabinet, which covers the flavours: nothing more to tap.
        assert_eq!(beat(&rt), Some(Beat::Clues));
        let covered = |rt: &Runtime<App>| {
            let elements = rt.elements();
            let beside = |e: &&rune::ElementInfo| e.key.as_deref() == Some("monster-beside");
            elements.iter().find(beside).is_some_and(|e| e.inert)
        };
        assert!(covered(&rt));
        // A press goes straight to the card, the next one to the end.
        click(&mut rt, "monster-stage");
        assert_eq!(beat(&rt), Some(Beat::Card));
        click(&mut rt, "monster-stage");
        assert_eq!(beat(&rt), None);
        assert!(!covered(&rt), "the flavours are back");
        assert!(rt.state.ui.monster.line.is_none(), "the likely ones");
        let identity = added.identity();
        assert!(rt.find(&format!("showcase-{identity}")).is_some());
        assert!(rt.find(&format!("card-{identity}")).is_some());
        assert_eq!(rt.state.monster.cans.len(), before + 1, "added once");
    }

    /// The beat of the can being opened, if one is.
    fn beat(rt: &Runtime<App>) -> Option<crate::monster::Beat> {
        rt.state.monster.reveal.as_ref().map(|reveal| reveal.beat)
    }

    /// The flavours the Add panel offers, by their ids as they read.
    fn offered(rt: &Runtime<App>) -> Vec<String> {
        let mut tiles: Vec<([f32; 4], String)> = rt
            .elements()
            .iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| {
                let id = e.key.as_deref()?.strip_prefix("monster-flavour-")?;
                Some((e.rect, id.to_owned()))
            })
            .collect();
        tiles.sort_by(|(a, _), (b, _)| a[1].total_cmp(&b[1]).then(a[0].total_cmp(&b[0])));
        tiles.into_iter().map(|(_, id)| id).collect()
    }

    #[test]
    fn a_few_likely_flavours_are_offered_and_your_usual_one_comes_first() {
        for width in [760.0, 1100.0, 2560.0] {
            let mut rt = runtime(monster_usual, (width, 1500.0));
            settle(&mut rt);
            let offered = offered(&rt);
            assert_eq!(offered[0], "ultra-white", "{width}");
            assert!((3..=5).contains(&offered.len()), "{width}: {offered:?}");
        }
        // Someone new is offered what is on most shelves.
        let mut rt = runtime(monster_empty, (1100.0, 1500.0));
        settle(&mut rt);
        assert!((3..=5).contains(&offered(&rt).len()));
    }

    #[test]
    fn every_flavour_is_in_its_line_and_a_search_looks_through_all_of_them() {
        let mut rt = runtime(monster_usual, (1400.0, 1500.0));
        settle(&mut rt);
        let mut listed = std::collections::BTreeSet::new();
        for (line, count) in crate::monster::facts::lines() {
            click(&mut rt, &format!("monster-line-{}", line.to_lowercase()));
            let offered = offered(&rt);
            assert_eq!(offered.len(), count, "{line}");
            listed.extend(offered);
        }
        assert_eq!(listed.len(), crate::monster::FLAVOURS.len());
        click(&mut rt, "monster-line-yours");
        assert_eq!(offered(&rt)[0], "ultra-white");

        // A search leaves the line it was typed in, and picking a line ends it.
        click(&mut rt, "monster-line-java");
        deliver(&mut rt, crate::Message::MonsterSearch("lh44".into()));
        settle(&mut rt);
        assert_eq!(offered(&rt), ["lh44"]);
        click(&mut rt, "monster-line-juice");
        assert!(rt.state.monster.query.is_empty());
        assert!(rt.find("monster-flavour-khaotic").is_some());
    }

    #[test]
    fn escape_empties_a_search_before_it_leaves_the_page() {
        let mut rt = runtime(monster_usual, (1400.0, 1500.0));
        settle(&mut rt);
        click(&mut rt, "monster-search");
        typed(&mut rt, "berry");
        assert_eq!(rt.state.monster.query, "berry");
        assert!(rt.find("monster-flavour-viking-berry").is_some());
        assert!(rt.find("monster-flavour-ultra-white").is_none());
        // The keyboard stays in the field, for another word.
        key(&mut rt, rune::Key::Escape, false);
        assert!(rt.state.monster.query.is_empty());
        typed(&mut rt, "gold");
        assert_eq!(rt.state.monster.query, "gold");
        // With the keyboard elsewhere it is still the search that goes first.
        let (x, y) = rt.find("monster-figures").unwrap();
        click_at(&mut rt, x, y);
        key(&mut rt, rune::Key::Escape, false);
        assert!(rt.state.monster.query.is_empty());
        assert_eq!(rt.state.tab, Tab::Monster);
        key(&mut rt, rune::Key::Escape, false);
        assert_eq!(rt.state.tab, Tab::Home);
    }

    fn click_at(rt: &mut Runtime<App>, x: f32, y: f32) {
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(rt);
    }

    #[test]
    fn the_caffeine_chart_shows_on_your_board_and_rests_without_recent_cans() {
        let mut rt = runtime(monster_caffeine, (1100.0, 1500.0));
        settle(&mut rt);
        assert!(rt.find("monster-caffeine-chart").is_some());
        assert!(rt.find("monster-caffeine-now").is_some());

        let mut rt = runtime(monster_empty, (1100.0, 1500.0));
        settle(&mut rt);
        assert!(rt.find("monster-caffeine").is_some());
        assert!(
            rt.find("monster-caffeine-chart").is_none(),
            "one quiet line"
        );

        let mut rt = runtime(monster_person, (1100.0, 1500.0));
        settle(&mut rt);
        assert!(
            rt.find("monster-caffeine").is_none(),
            "not on someone else's"
        );
    }

    #[test]
    fn the_pointer_reads_a_level_off_the_caffeine_chart_and_leaving_puts_it_away() {
        let mut rt = runtime(monster_caffeine, (1100.0, 1500.0));
        settle(&mut rt);
        assert!(rt.find("monster-caffeine-reading").is_none());
        let (x, y) = rt.find("monster-caffeine-chart").expect("the chart");
        rt.pointer_move(x + 60.0, y);
        settle(&mut rt);
        assert!(rt.find("monster-caffeine-reading").is_some());
        let now = chrono::Utc::now().timestamp();
        let read = rt.state.ui.caffeine_hover.expect("a moment");
        assert!(read > now && read < now + 18 * 3600, "{}", read - now);
        // Moving along it reads another moment.
        rt.pointer_move(x + 120.0, y);
        settle(&mut rt);
        assert!(rt.state.ui.caffeine_hover.expect("a moment") > read);
        let (off_x, off_y) = rt.find("monster-caffeine-about").expect("the heading");
        rt.pointer_move(off_x, off_y);
        settle(&mut rt);
        assert_eq!(rt.state.ui.caffeine_hover, None);
        assert!(rt.find("monster-caffeine-reading").is_none());
    }

    #[test]
    fn a_can_tried_on_the_caffeine_chart_can_be_moved_and_taken_away_again() {
        let mut rt = runtime(monster_caffeine, (1400.0, 1500.0));
        settle(&mut rt);
        let hint = "Click the chart to try a can at that time";
        assert!(says(&rt, hint));
        let cans = rt.state.monster.cans.len();
        let (x, y) = rt.find("monster-caffeine-chart").unwrap();
        let ([left, _, width, _], _) = rt.presented("monster-caffeine-chart").unwrap();
        let hours = |rt: &Runtime<App>| {
            let plan = rt.state.ui.monster.plan.expect("a can on the chart");
            (plan - chrono::Utc::now().timestamp()) as f32 / 3600.0
        };

        // The chart goes from six hours ago to eighteen ahead, so its middle is six from now.
        click_at(&mut rt, x, y);
        assert!((hours(&rt) - 6.0).abs() < 0.2, "{}", hours(&rt));
        assert!(rt.find("monster-caffeine-plan").is_some());
        assert!(says(&rt, "A can at "), "what it would do");
        assert!(!says(&rt, hint));
        // Another press moves it, and so does dragging it along.
        click_at(&mut rt, x + width / 8.0, y);
        assert!((hours(&rt) - 9.0).abs() < 0.2, "{}", hours(&rt));
        rt.pointer_down(x + width / 8.0, y);
        rt.pointer_move(x + width / 6.0, y);
        rt.pointer_move(x + width / 4.0, y);
        rt.pointer_up(x + width / 4.0, y);
        settle(&mut rt);
        assert!((hours(&rt) - 12.0).abs() < 0.2, "{}", hours(&rt));
        // A press on it takes it away.
        click_at(&mut rt, x + width / 4.0, y);
        assert_eq!(rt.state.ui.monster.plan, None);

        // What is behind you is only read: there is no trying a can in the past.
        click_at(&mut rt, left + width / 8.0, y);
        assert_eq!(rt.state.ui.monster.plan, None);

        // Clear takes it away too, and so does Escape, before it leaves the page.
        click_at(&mut rt, x, y);
        click(&mut rt, "monster-caffeine-plan-clear");
        assert_eq!(rt.state.ui.monster.plan, None);
        click_at(&mut rt, x, y);
        let (off_x, off_y) = rt.find("monster-figures").unwrap();
        rt.pointer_move(off_x, off_y);
        settle(&mut rt);
        for _ in 0..2 {
            if rt.state.ui.monster.plan.is_some() {
                key(&mut rt, rune::Key::Escape, false);
            }
        }
        assert_eq!(rt.state.ui.monster.plan, None);
        assert_eq!(rt.state.tab, Tab::Monster);

        // The keyboard does the same: along the chart, down with Enter, and away again.
        click_at(&mut rt, x, y);
        click_at(&mut rt, x, y);
        assert_eq!(rt.state.ui.monster.plan, None);
        key(&mut rt, rune::Key::Home, false);
        key(&mut rt, rune::Key::Right, false);
        key(&mut rt, rune::Key::Enter, false);
        assert!((hours(&rt) - 0.25).abs() < 0.05, "{}", hours(&rt));
        key(&mut rt, rune::Key::Enter, false);
        assert_eq!(rt.state.ui.monster.plan, None);

        // It is only ever a try, and it doesn't outlive the page.
        click_at(&mut rt, x, y);
        click(&mut rt, "monster-tab-flavours");
        assert_eq!(rt.state.ui.monster.plan, None);
        assert_eq!(rt.state.monster.cans.len(), cans);
    }

    #[test]
    fn pointing_at_a_flavour_shows_what_a_can_of_it_now_would_do() {
        let mut rt = runtime(monster_caffeine, (1400.0, 1500.0));
        settle(&mut rt);
        assert!(!says(&rt, "A can now"));
        let first = format!("monster-flavour-{}", offered(&rt)[0]);
        hover(&mut rt, &first);
        assert!(says(&rt, "A can now"));
        hover(&mut rt, "monster-figures");
        assert!(!says(&rt, "A can now"));
        assert_eq!(rt.state.ui.monster.offered, None);
    }

    #[test]
    fn the_switches_under_the_caffeine_chart_turn_the_extras_off() {
        let mut rt = runtime(monster_caffeine, (1100.0, 1500.0));
        settle(&mut rt);
        assert!(rt.state.caffeine.beside_names && rt.state.caffeine.low_notice);
        assert!(rt.find("monster-caffeine-warn").is_none(), "folded away");
        click(&mut rt, "monster-caffeine-options-toggle");
        assert!(rt.find("monster-caffeine-low").is_some(), "the level");
        click(&mut rt, "monster-caffeine-warn");
        assert!(!rt.state.caffeine.low_notice);
        assert!(rt.find("monster-caffeine-low").is_none());
        click(&mut rt, "monster-caffeine-names");
        assert!(!rt.state.caffeine.beside_names);
        click(&mut rt, "monster-caffeine-options-toggle");
        assert!(rt.find("monster-caffeine-names").is_none(), "folded again");
        // The gear is there without any caffeine too.
        let mut rt = runtime(monster_empty, (1100.0, 1500.0));
        settle(&mut rt);
        click(&mut rt, "monster-caffeine-options-toggle");
        assert!(rt.find("monster-caffeine-names").is_some());
    }

    #[test]
    fn caffeine_shows_beside_names_until_it_is_turned_off() {
        let mut rt = runtime(caffeine_names, (900.0, 790.0));
        settle(&mut rt);
        for member in 1..=3 {
            assert!(
                rt.find(&format!("member-caffeine-{member}")).is_some(),
                "member {member}"
            );
        }
        let mut rt = runtime(
            |s| {
                caffeine_names(s);
                s.caffeine.beside_names = false;
            },
            (900.0, 790.0),
        );
        settle(&mut rt);
        assert!(rt.find("member-caffeine-1").is_none());
        assert!(rt.find("member-caffeine-2").is_none());
    }

    #[test]
    fn the_low_caffeine_notice_closes_or_goes_on_to_add_a_can() {
        let mut rt = runtime(caffeine_low, (900.0, 790.0));
        settle(&mut rt);
        assert!(rt.find("notice-caffeine").is_some());
        click(&mut rt, "notice-caffeine-close");
        assert!(rt.find("notice-caffeine").is_none());

        let mut rt = runtime(caffeine_low, (900.0, 790.0));
        settle(&mut rt);
        click(&mut rt, "notice-caffeine-add");
        assert!(rt.find("notice-caffeine").is_none());
        assert_eq!(rt.state.tab, crate::Tab::Monster);
    }

    #[test]
    fn the_notices_about_your_microphone_do_what_their_buttons_say() {
        let mut rt = runtime(microphone_on, (900.0, 790.0));
        settle(&mut rt);
        assert!(rt.find("notice-mic-on").is_some());
        click(&mut rt, "notice-mic-on-close");
        assert!(rt.find("notice-mic-on").is_none());
        assert!(!rt.state.server().muted && rt.state.mic_on_notice);
        // With push-to-talk, or on another server, there is nothing to warn of.
        rt.update(|s, _| {
            microphone_on(s);
            s.transmission.mode = crate::transmission::Mode::PushToTalk;
        });
        settle(&mut rt);
        assert!(rt.find("notice-mic-on").is_none());
        // Nor where the channel doesn't let you talk.
        for silenced in [false, true] {
            rt.update(move |s, _| {
                microphone_on(s);
                s.transmission.mode = crate::transmission::Mode::VoiceActivation;
                s.server_mut().state.silenced = silenced;
            });
            settle(&mut rt);
            assert_eq!(rt.find("notice-mic-on").is_some(), !silenced);
        }
        // Turned off from the notice itself, it goes and the microphone stays as it is.
        rt.update(|s, _| {
            microphone_on(s);
            s.server_mut().state.silenced = false;
        });
        settle(&mut rt);
        click(&mut rt, "notice-mic-on-never");
        assert!(rt.find("notice-mic-on").is_none());
        assert!(!rt.state.server().muted && !rt.state.mic_on_notice);

        let mut rt = runtime(talking_while_muted, (900.0, 790.0));
        settle(&mut rt);
        assert!(rt.find("notice-muted-talk-unmute").is_some());
        click(&mut rt, "notice-muted-talk-close");
        assert!(rt.find("notice-muted-talk").is_none() && rt.state.muted_notice);
        rt.update(|s, _| talking_while_muted(s));
        settle(&mut rt);
        click(&mut rt, "notice-muted-talk-never");
        assert!(rt.find("notice-muted-talk").is_none() && !rt.state.muted_notice);
    }

    #[cfg(windows)]
    #[test]
    fn the_push_to_talk_key_only_talks_and_does_not_press_the_button_used_last() {
        let mut rt = runtime(settings_chat, (1100.0, 1900.0));
        rt.hooks.on_key_capture = Some(crate::ui::on_key_capture);
        // The server on screen may be on its way while another one hears you.
        let shown = add_session(&mut rt.state, "One", "one.example");
        let other = add_session(&mut rt.state, "Two", "two.example");
        rt.state.activate(Some(shown));
        rt.state.session_mut(other).unwrap().connected = true;
        rt.state.transmission.mode = crate::transmission::Mode::PushToTalk;
        rt.state.keybinds.push_to_talk = "Space".into();
        settle(&mut rt);
        scroll_into_view(&mut rt, "settings-body-Chat", "message-notices");
        click(&mut rt, "message-notices");
        let chosen = rt.state.message_notices;
        let space = |rt: &mut Runtime<App>, mods| {
            rt.key(rune::KeyEvent {
                key: rune::Key::Text(" ".into()),
                mods,
            });
            settle(rt);
        };
        space(&mut rt, rune::Mods::default());
        space(
            &mut rt,
            rune::Mods {
                shift: true,
                ..Default::default()
            },
        );
        assert_eq!(rt.state.message_notices, chosen);
        // Any other key still works, and so does this one while it isn't for talking.
        rt.state.keybinds.push_to_talk = "Ctrl+Shift+Space".into();
        space(&mut rt, rune::Mods::default());
        assert_eq!(rt.state.message_notices, !chosen);
        rt.state.keybinds.push_to_talk = "Space".into();
        rt.state.transmission.mode = crate::transmission::Mode::VoiceActivation;
        space(&mut rt, rune::Mods::default());
        assert_eq!(rt.state.message_notices, chosen);
        // In a text field it types.
        rt.state.transmission.mode = crate::transmission::Mode::PushToTalk;
        key(&mut rt, rune::Key::Text("/".into()), false);
        assert!(rt.state.ui.settings_search.focused);
        key(&mut rt, rune::Key::Text("a".into()), false);
        space(&mut rt, rune::Mods::default());
        assert_eq!(rt.state.settings_query, "a ");
    }

    #[cfg(windows)]
    #[test]
    fn a_mouse_button_pressed_anywhere_becomes_the_push_to_talk_key_being_recorded() {
        use crate::shortcuts::Binding;
        use rune::PointerButton;
        fn setup_ptt(s: &mut App) {
            setup_shortcuts(s);
            s.transmission.mode = crate::transmission::Mode::PushToTalk;
            let _ = s.update(crate::Message::RecordShortcut(Binding::PushToTalk));
            s.sync_fields();
        }
        for scene in [setup_ptt, settings_audio_ptt_recording] {
            // On its row, and elsewhere: over Settings' sidebar, or beside setup's page.
            for at in [None, Some((150.0, 700.0))] {
                let mut rt = runtime(scene, (1100.0, 900.0));
                settle(&mut rt);
                let (x, y) = at.or_else(|| rt.find("cancel-recording")).expect("the row");
                rt.button_down(x, y, PointerButton::Back);
                rt.button_up(x, y, PointerButton::Back);
                settle(&mut rt);
                assert!(rt.state.key_capture.is_none(), "recorded at {x} {y}");
                assert_eq!(rt.state.keybind_draft.push_to_talk, "Mouse4");
            }
        }
        // Mute is a shortcut of the system's, which has no mouse buttons.
        let mut rt = runtime(settings_shortcuts_recording, (1100.0, 900.0));
        settle(&mut rt);
        rt.button_down(500.0, 400.0, PointerButton::Back);
        settle(&mut rt);
        assert!(rt.state.key_capture.is_some());
    }

    #[test]
    fn a_search_narrows_the_flavours_and_enter_adds_the_first() {
        let mut rt = runtime(monster_search, (1100.0, 1500.0));
        settle(&mut rt);
        assert!(rt.find("monster-flavour-ultra-gold").is_some());
        assert!(rt.find("monster-flavour-original").is_none());
        let first = crate::monster::favourites(&rt.state.monster.cans, "ultra")[0].0;
        let before = rt.state.monster.cans.len();
        click(&mut rt, "monster-search");
        key(&mut rt, rune::Key::Enter, false);
        settle(&mut rt);
        assert_eq!(rt.state.monster.confirming, Some(first), "it asks first");
        click(&mut rt, "add-can-confirm");
        settle(&mut rt);
        assert_eq!(rt.state.monster.cans.len(), before + 1);
        assert!(rt.state.ui.monster_search.text.is_empty(), "done with it");
        assert_eq!(
            rt.state.monster.cans.last().unwrap().flavour,
            crate::monster::FLAVOURS[first].id
        );

        let mut rt = runtime(monster_search_none, (1100.0, 1500.0));
        settle(&mut rt);
        assert!(offered(&rt).is_empty());
        assert!(rt.find("monster-no-match").is_some());
    }

    #[test]
    fn nothing_on_the_page_gives_a_card_away_before_it_shows() {
        use crate::monster::Beat;
        let named = |rt: &Runtime<App>| {
            let can = rt.state.monster.cans.last().unwrap();
            let name = format!("Legendary {}, can {}", can.flavour().name, can.number());
            let is_it = |e: &&rune::ElementInfo| e.label.as_deref() == Some(name.as_str());
            rt.elements()
                .iter()
                .filter(|e| !e.exiting)
                .filter(is_it)
                .count()
        };
        let counts = |rt: &Runtime<App>, cans: usize| {
            let label = format!("{cans} cans");
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.label.as_deref() == Some(label.as_str()))
        };
        for beat in Beat::ALL {
            let mut rt = runtime(monster_opening_legendary, (1100.0, 1500.0));
            rt.state.monster.reveal.as_mut().unwrap().beat = beat;
            rt.invalidate();
            settle(&mut rt);
            let total = rt.state.monster.cans.len();
            let identity = rt.state.monster.cans.last().unwrap().identity();
            assert!(
                rt.find("monster-notice").is_none(),
                "'Legendary card added'"
            );
            assert!(
                rt.find(&format!("card-{identity}")).is_none(),
                "in the grid"
            );
            // The cabinet itself says it with the card, and not before.
            let caption = rt.find(&format!("stage-caption-{identity}"));
            assert_eq!(caption.is_some(), beat.face_up());
            assert_eq!(rt.find("stage-clues").is_some(), beat.face_up());
            assert_eq!(
                named(&rt),
                usize::from(beat.face_up()),
                "to a screen reader"
            );
            assert!(counts(&rt, total - 1), "not counted yet");
        }

        let mut rt = runtime(monster_opening_card, (1100.0, 1500.0));
        rt.state.monster.advance_reveal();
        rt.invalidate();
        settle(&mut rt);
        let total = rt.state.monster.cans.len();
        let identity = rt.state.monster.cans.last().unwrap().identity();
        assert!(rt.find("monster-notice").is_some());
        assert!(rt.find(&format!("card-{identity}")).is_some());
        assert!(rt.find(&format!("stage-caption-{identity}")).is_some());
        assert!(named(&rt) > 0);
        assert!(counts(&rt, total));
    }

    #[test]
    fn escape_finishes_an_opening_before_it_leaves_the_page() {
        use crate::monster::Beat;
        let mut rt = runtime(monster_opening_legendary, (1100.0, 1500.0));
        settle(&mut rt);
        key(&mut rt, rune::Key::Escape, false);
        assert_eq!(beat(&rt), Some(Beat::Card), "the card, at once");
        key(&mut rt, rune::Key::Escape, false);
        assert_eq!(beat(&rt), None);
        assert_eq!(rt.state.tab, Tab::Monster);
        key(&mut rt, rune::Key::Escape, false);
        assert_eq!(rt.state.tab, Tab::Home);
    }

    /// Adds a can and lets the clock run to the end of its opening, calling `each` every frame.
    fn open_a_can(rt: &mut Runtime<App>, mut each: impl FnMut(&Runtime<App>)) -> f32 {
        rt.poll = Some(super::super::poll);
        settle(rt);
        let (khaotic, _) = crate::monster::flavour_by_id("khaotic").unwrap();
        deliver(rt, crate::Message::MonsterAdd(khaotic));
        let mut took = 0.0;
        while rt.state.monster.reveal.is_some() {
            assert!(took < 20.0, "still at {:?}", beat(rt));
            rt.frame(1.0 / 60.0);
            took += 1.0 / 60.0;
            each(rt);
        }
        took
    }

    #[test]
    fn an_opening_runs_by_itself_and_ends_with_its_card_in_the_cabinet() {
        use crate::monster::Beat;
        let mut rt = runtime(monster_usual, (1400.0, 1500.0));
        let mut beats = Vec::new();
        let took = open_a_can(&mut rt, |rt| {
            beats.extend(beat(rt).filter(|beat| beats.last() != Some(beat)));
        });
        assert_eq!(beats, Beat::ALL);
        let can = rt.state.monster.cans.last().unwrap().clone();
        let whole: u32 = Beat::ALL.map(|beat| beat.millis(can.rarity())).iter().sum();
        assert!(
            (took - whole as f32 / 1000.0).abs() < 0.3,
            "{took} of {whole} ms"
        );
        settle(&mut rt);
        assert!(rt.find(&format!("showcase-{}", can.identity())).is_some());
        assert!(rt.find("stage-drink").is_none());
        assert!(rt.find("monster-replay").is_some());
        // And it stays at rest: nothing starts over.
        for _ in 0..240 {
            rt.frame(1.0 / 60.0);
            assert_eq!(beat(&rt), None);
        }
    }

    #[test]
    fn an_opening_is_one_card_from_its_can_to_the_cabinet() {
        let mut rt = runtime(monster_usual, (1400.0, 1500.0));
        let mut shown = false;
        open_a_can(&mut rt, |rt| {
            let identity = rt.state.monster.cans.last().unwrap().identity();
            let own = format!("showcase-{identity}");
            // Never a second copy fading in over the first, as when an element is replaced.
            let elements = rt.elements();
            let cards = |e: &&rune::ElementInfo| e.key.as_deref() == Some(own.as_str());
            assert_eq!(elements.iter().filter(cards).count(), 1);
            shown |= beat(rt).is_some_and(|beat| beat.face_up());
        });
        assert!(shown);
    }

    #[test]
    fn the_drink_lies_over_the_page_and_the_press_that_skips_goes_through_it() {
        let mut rt = runtime(monster_opening_legendary, (1100.0, 900.0));
        settle(&mut rt);
        let ([_, _, w, h], _) = rt.presented("stage-drink").unwrap();
        assert!(w > 1000.0 && h > 700.0, "{w} by {h}");
        assert!(rt.find("stage-light").is_some());
        click(&mut rt, "monster-stage");
        assert_eq!(beat(&rt), Some(crate::monster::Beat::Card));
        // At rest nothing of it is left.
        let mut rt = runtime(monster_usual, (1100.0, 900.0));
        settle(&mut rt);
        assert!(rt.find("stage-drink").is_none() && rt.find("stage-light").is_none());
    }

    #[test]
    fn any_way_off_the_page_ends_an_opening_and_coming_back_finds_it_done() {
        type Leave = fn(&mut Runtime<App>);
        let ways: [(&str, Leave); 4] = [
            ("the back button", |rt| click(rt, "back")),
            ("another tab", |rt| click(rt, "monster-tab-flavours")),
            ("Settings", |rt| {
                deliver(rt, crate::Message::OpenSettings(crate::SettingsPage::Audio));
            }),
            ("the window put away", |rt| {
                rt.state.ui.unseen = true;
                deliver(rt, crate::Message::UsageTick);
                rt.state.ui.unseen = false;
            }),
        ];
        for (way, leave) in ways {
            for scene in [
                monster_opening_legendary as fn(&mut App),
                monster_opening_opened,
                monster_opening_card,
            ] {
                let mut rt = runtime(scene, (1100.0, 900.0));
                rt.poll = Some(super::super::poll);
                settle(&mut rt);
                assert!(beat(&rt).is_some(), "{way}");
                let identity = rt.state.monster.selected.clone().unwrap();
                let cans = rt.state.monster.cans.len();
                leave(&mut rt);
                settle(&mut rt);
                assert_eq!(beat(&rt), None, "{way}");
                deliver(&mut rt, crate::Message::CloseSettings);
                deliver(&mut rt, crate::Message::ShowTab(Tab::Monster));
                deliver(
                    &mut rt,
                    crate::Message::MonsterShow(crate::monster::Section::Overview),
                );
                settle(&mut rt);
                assert_eq!(beat(&rt), None, "{way}: nothing left to run");
                assert!(rt.find(&format!("showcase-{identity}")).is_some(), "{way}");
                assert!(rt.find("stage-drink").is_none(), "{way}");
                assert_eq!(rt.state.monster.cans.len(), cans, "{way}");
                put_away(rt);
            }
        }
    }

    #[test]
    fn a_card_opened_again_hides_nothing_and_adds_nothing() {
        let mut rt = runtime(monster_usual, (1400.0, 1500.0));
        settle(&mut rt);
        let cans = rt.state.monster.cans.len();
        let shown = rt.state.monster.featured().unwrap().identity();
        click(&mut rt, "monster-replay");
        assert_eq!(beat(&rt), Some(crate::monster::Beat::Clues));
        assert_eq!(rt.state.monster.counted().len(), cans, "you have seen it");
        assert!(rt.find(&format!("card-{shown}")).is_some());
        click(&mut rt, "monster-stage");
        click(&mut rt, "monster-stage");
        assert_eq!(beat(&rt), None);
        assert!(rt.find(&format!("showcase-{shown}")).is_some());
        assert_eq!(rt.state.monster.cans.len(), cans);
    }

    #[test]
    fn a_flavour_found_by_another_name_lists_its_names_on_the_i() {
        let mut rt = runtime(monster_search_alias, (1100.0, 1500.0));
        settle(&mut rt);
        assert!(rt.find("monster-flavour-lewis-hamilton").is_some());
        assert!(rt.find("monster-flavour-lh44").is_some());
        assert!(rt.find("monster-flavour-original").is_none());
        let (x, y) = rt.find("monster-aka-lewis-hamilton").unwrap();
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        rt.frame(5.0);
        let tip = rt.help_tooltip().map(|(tip, _)| tip.to_owned());
        assert!(
            tip.as_deref()
                .is_some_and(|tip| tip.contains("Full Throttle")),
            "{tip:?}"
        );
    }

    #[test]
    fn the_pointer_over_a_card_is_remembered_and_forgotten_when_it_leaves() {
        use crate::monster::Rarity;
        let mut rt = runtime(monster_board, (1100.0, 1500.0));
        settle(&mut rt);
        let key = format!("card-{}", can_rolling(Rarity::Mythic));
        scroll_into_view(&mut rt, "monster-scroll-overview", &key);
        let (x, y) = rt.find(&key).unwrap();
        rt.pointer_move(x, y);
        settle(&mut rt);
        assert_eq!(rt.state.ui.can_hover.as_deref(), Some(key.as_str()));
        rt.pointer_move(5.0, 5.0);
        settle(&mut rt);
        assert_eq!(rt.state.ui.can_hover, None);
    }

    #[test]
    fn dragging_the_large_can_spins_it_without_choosing_anything() {
        use crate::monster::Rarity;
        let mut rt = runtime(monster_board, (1100.0, 1500.0));
        settle(&mut rt);
        let shown = format!("showcase-{}", can_rolling(Rarity::Legendary));
        let (x, y) = rt.find(&shown).unwrap();
        let before = format!("{:?}", rt.state.ui.can_spin);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(x + 80.0, y + 30.0);
        rt.pointer_up(x + 80.0, y + 30.0);
        settle(&mut rt);
        assert_ne!(format!("{:?}", rt.state.ui.can_spin), before);
        assert!(rt.find(&shown).is_some(), "the same card is still up");
        assert!(rt.state.monster.reveal.is_none());
    }

    #[test]
    fn back_climbs_out_of_a_flavour_one_level_at_a_time() {
        use crate::monster::{Section, flavour_by_id};
        let mut rt = runtime(monster_board, (1100.0, 1500.0));
        settle(&mut rt);
        click(&mut rt, "monster-tab-flavours");
        settle(&mut rt);
        assert_eq!(rt.state.monster.section, Section::Flavours);
        scroll_into_view(&mut rt, "monster-scroll-flavours", "flavour-ultra-gold");
        click(&mut rt, "flavour-ultra-gold");
        settle(&mut rt);
        let (gold, _) = flavour_by_id("ultra-gold").unwrap();
        assert_eq!(rt.state.monster.section, Section::Flavour(gold));
        assert!(rt.find("variant-Legendary").is_some());

        key(&mut rt, rune::Key::Escape, false);
        settle(&mut rt);
        assert_eq!(rt.state.monster.section, Section::Flavours);
        click(&mut rt, "back");
        settle(&mut rt);
        assert_eq!(rt.state.monster.section, Section::Overview);
        assert_eq!(rt.state.tab, Tab::Monster);
        key(&mut rt, rune::Key::Escape, false);
        settle(&mut rt);
        assert_eq!(rt.state.tab, Tab::Home);
    }

    #[test]
    fn a_most_drunk_flavour_lights_its_days_and_opens_its_page() {
        use crate::monster::{Section, flavour_by_id};
        let mut rt = runtime(monster_usual, (1400.0, 1500.0));
        settle(&mut rt);
        hover(&mut rt, "legend-viking-berry");
        assert_eq!(rt.state.ui.monster.lit, Some("viking-berry"));
        hover(&mut rt, "monster-figures");
        assert_eq!(rt.state.ui.monster.lit, None);
        click(&mut rt, "legend-viking-berry");
        let (index, _) = flavour_by_id("viking-berry").unwrap();
        assert_eq!(rt.state.monster.section, Section::Flavour(index));
        assert_eq!(rt.state.ui.monster.lit, None);
    }

    #[test]
    fn someone_elses_flavours_light_their_days_but_lead_nowhere() {
        use crate::monster::Section;
        let mut rt = runtime(monster_person, (1400.0, 1500.0));
        settle(&mut rt);
        let visit = rt.state.monster.visit.as_ref().unwrap();
        let (favourite, _) = crate::monster::favourites(visit.cans.as_ref().unwrap(), "")[0];
        let id = crate::monster::FLAVOURS[favourite].id;
        let row = format!("legend-{id}");
        hover(&mut rt, &row);
        assert_eq!(rt.state.ui.monster.lit, Some(id));
        // A flavour's page is about your own cans.
        click(&mut rt, &row);
        assert_eq!(rt.state.monster.section, Section::Person(3));
        assert!(rt.find("legend-others").is_none());
        // Nothing here speaks to you as if the cans were yours.
        let said: Vec<String> = rt
            .elements()
            .iter()
            .filter_map(|e| e.text.clone())
            .collect();
        assert!(said.iter().any(|line| line == "Most Drunk Flavours"));
        for line in &said {
            let yours = ["You're on it", "Your first", "Add one"];
            assert!(!yours.iter().any(|with| line.contains(with)), "{line}");
        }
    }

    #[test]
    fn a_flavour_page_counts_only_that_flavours_rarities_and_marks_the_rest_missing() {
        let mut rt = runtime(monster_flavour_new, (1100.0, 1500.0));
        settle(&mut rt);
        for rarity in crate::monster::Rarity::ALL {
            assert!(
                rt.find(&format!("variant-{}", rarity.name())).is_none(),
                "no card to show"
            );
            assert!(
                rt.find(&format!("variant-empty-{}", rarity.name()))
                    .is_some(),
                "an empty slot instead"
            );
        }
    }

    #[test]
    fn pressing_a_card_on_a_flavour_page_opens_it_and_can_put_it_in_the_cabinet() {
        // Tall enough that the oldest card, last in the grid, is on screen to press.
        let mut rt = runtime(monster_flavour, (1100.0, 3200.0));
        settle(&mut rt);
        let (gold, _) = crate::monster::flavour_by_id("ultra-gold").unwrap();
        let of_it = |can: &&crate::monster::Can| can.flavour_index() == gold;
        let oldest = rt.state.monster.cans.iter().find(of_it).unwrap().identity();
        assert!(rt.find(&format!("showcase-{oldest}")).is_none());
        click(&mut rt, &format!("card-{oldest}"));
        assert!(viewer_open(&rt));
        assert!(rt.find("viewer-flavour").is_none(), "its page is this one");
        click(&mut rt, "viewer-feature");
        assert!(!viewer_open(&rt));
        assert!(rt.find(&format!("showcase-{oldest}")).is_some());
    }

    #[test]
    fn the_viewer_steps_through_the_cards_and_escape_only_closes_it() {
        use crate::monster::{Section, flavour_by_id};
        let mut rt = runtime(monster_usual, (1400.0, 1500.0));
        settle(&mut rt);
        let newest = rt.state.monster.cans.last().unwrap().clone();
        let first = format!("card-{}", newest.identity());
        let open = |rt: &mut Runtime<App>| {
            scroll_into_view(rt, "monster-scroll-overview", &first);
            click(rt, &first);
            assert!(viewer_open(rt));
        };
        let at = |rt: &Runtime<App>| rt.state.ui.monster.viewing.as_ref().unwrap().at;
        open(&mut rt);
        let last = rt.state.ui.monster.viewing.as_ref().unwrap().among.len() - 1;
        assert_eq!(at(&rt), 0);
        key(&mut rt, rune::Key::Right, false);
        assert_eq!(at(&rt), 1);
        click(&mut rt, "viewer-back");
        key(&mut rt, rune::Key::Left, false);
        assert_eq!(at(&rt), last, "round to the other end");
        click(&mut rt, "viewer-on");
        assert_eq!(at(&rt), 0);
        key(&mut rt, rune::Key::Escape, false);
        settle(&mut rt);
        assert!(rt.state.ui.monster.viewing.is_none());
        assert_eq!(rt.state.tab, Tab::Monster);
        // The arrow keys are the page's again.
        key(&mut rt, rune::Key::Right, false);
        assert!(rt.state.ui.monster.viewing.is_none());

        // Watching it open again happens in the cabinet, which comes into view for it.
        open(&mut rt);
        click(&mut rt, "viewer-replay");
        assert!(!viewer_open(&rt));
        assert_eq!(beat(&rt), Some(crate::monster::Beat::Clues));
        let ([_, y, _, h], _) = rt.presented("monster-stage").unwrap();
        assert!(y >= 0.0 && y + h <= 1500.0, "{y} to {}", y + h);
        click(&mut rt, "monster-stage");
        click(&mut rt, "monster-stage");

        open(&mut rt);
        click(&mut rt, "viewer-flavour");
        let (index, _) = flavour_by_id(&newest.flavour).unwrap();
        assert_eq!(rt.state.monster.section, Section::Flavour(index));
        assert!(!viewer_open(&rt));
    }

    /// Whether a card is open in the viewer.
    fn viewer_open(rt: &Runtime<App>) -> bool {
        let shown = |key: &str| key.starts_with("viewer-can-");
        rt.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref().is_some_and(shown))
    }

    /// How many cards the page lays out in its grid.
    fn cards(rt: &Runtime<App>) -> usize {
        rt.elements()
            .iter()
            .filter(|e| {
                !e.exiting
                    && e.key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("card-can"))
            })
            .count()
    }

    #[test]
    fn the_collection_shows_a_page_of_cards_at_a_time() {
        use crate::monster::PAGE;
        let mut rt = runtime(monster_board, (900.0, 2600.0));
        settle(&mut rt);
        assert!(rt.state.monster.cans.len() > PAGE);
        assert_eq!(cards(&rt), PAGE);
        scroll_into_view(&mut rt, "monster-scroll-overview", "monster-more");
        click(&mut rt, "monster-more");
        assert_eq!(cards(&rt), PAGE * 2);
        // Coming back to the page starts over: every card on it costs something to draw.
        deliver(
            &mut rt,
            crate::Message::MonsterShow(crate::monster::Section::Flavours),
        );
        deliver(
            &mut rt,
            crate::Message::MonsterShow(crate::monster::Section::Overview),
        );
        settle(&mut rt);
        assert_eq!(cards(&rt), PAGE);
    }

    #[test]
    fn the_collection_stacks_filters_and_sorts_its_cards() {
        use crate::monster::Rarity;
        let mut rt = runtime(monster_usual, (1400.0, 2600.0));
        settle(&mut rt);
        let cans = rt.state.monster.cans.clone();
        let kinds: std::collections::BTreeSet<_> = cans
            .iter()
            .map(|can| (can.flavour_index(), can.rarity()))
            .collect();
        assert_eq!(cards(&rt), kinds.len(), "those alike in one stack");
        click(&mut rt, "monster-every-1");
        assert_eq!(cards(&rt), cans.len().min(crate::monster::PAGE));
        let rare = cans
            .iter()
            .filter(|can| can.rarity() == Rarity::Rare)
            .count();
        click(&mut rt, "monster-rarity-rare");
        assert_eq!(cards(&rt), rare);
        click(&mut rt, "monster-rarity-all");
        click(&mut rt, "monster-order-1");
        // The rarest leads.
        let first = rt
            .elements()
            .iter()
            .filter(|e| !e.exiting)
            .find_map(|e| Some(e.key.as_deref()?.strip_prefix("card-can-")?.to_owned()))
            .unwrap();
        let best = crate::monster::best(&cans).unwrap().rarity();
        let lead = cans.iter().find(|can| can.id.to_string() == first).unwrap();
        assert_eq!(lead.rarity(), best);
    }

    #[test]
    fn the_album_filters_and_searches_its_shelves() {
        let mut rt = runtime(monster_album, (1400.0, 2600.0));
        settle(&mut rt);
        let places = |rt: &Runtime<App>| {
            rt.elements()
                .iter()
                .filter(|e| !e.exiting && e.role == "button")
                .filter(|e| {
                    e.key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("flavour-"))
                })
                .count()
        };
        let all = crate::monster::FLAVOURS.len();
        let found = crate::monster::standing(&rt.state.monster.cans).flavours;
        assert_eq!(places(&rt), all);
        click(&mut rt, "monster-album-1");
        assert_eq!(places(&rt), found);
        click(&mut rt, "monster-album-2");
        assert_eq!(places(&rt), all - found);
        click(&mut rt, "monster-album-0");

        click(&mut rt, "monster-album-search");
        typed(&mut rt, "berry");
        assert!(rt.find("flavour-viking-berry").is_some());
        assert!(rt.find("flavour-ultra-white").is_none());
        typed(&mut rt, "zzz");
        assert_eq!(places(&rt), 0);
        assert!(rt.find("monster-album-none").is_some());
        key(&mut rt, rune::Key::Escape, false);
        assert_eq!(places(&rt), all, "Escape empties it first");
        assert_eq!(rt.state.monster.section, crate::monster::Section::Flavours);
    }

    #[test]
    fn a_collection_still_on_its_way_is_not_called_empty() {
        for (scene, says_why) in [
            (monster_loading as fn(&mut App), "Loading your collection…"),
            (monster_unreachable, "Can't reach the Flexspeak server"),
        ] {
            let mut rt = runtime(scene, (1400.0, 1500.0));
            settle(&mut rt);
            assert!(says(&rt, says_why));
            for wrong in [
                "it starts counting",
                "Your first",
                "kept here",
                "No streak",
                "Not tried",
            ] {
                assert!(!says(&rt, wrong), "{wrong}");
            }
            let figure = |rt: &Runtime<App>, block: &str| {
                let elements = rt.elements();
                let at = elements
                    .iter()
                    .position(|e| e.key.as_deref() == Some(block))
                    .unwrap();
                elements[at..].iter().find_map(|e| e.label.clone())
            };
            assert_eq!(figure(&rt, "figure-total").as_deref(), Some("– cans"));
            let row_from = |rt: &Runtime<App>| {
                let elements = rt.elements();
                let is_it = |e: &&rune::ElementInfo| e.key.as_deref() == Some("monster-top");
                elements.iter().find(is_it).unwrap().rect[1].round()
            };
            let before = row_from(&rt);
            // Its answer fills the figures in without moving what is under them.
            let cans: Vec<_> = scene_cans(2)
                .into_iter()
                .map(|can| crate::monster::api::Can {
                    id: can.id,
                    rarity: can.rarity(),
                    flavour: can.flavour,
                    at: can.at,
                    seed: can.seed,
                    legacy: false,
                })
                .collect();
            let count = cans.len();
            let answer = crate::monster::Answer::Cans(Ok(crate::monster::api::Cans { cans }));
            deliver(&mut rt, crate::Message::MonsterAnswer(answer));
            settle(&mut rt);
            assert_eq!(figure(&rt, "figure-total"), Some(format!("{count} cans")));
            assert_eq!(row_from(&rt), before);
            assert!(rt.find("monster-heatmap").is_some());
        }
    }

    #[test]
    fn pressing_a_comparison_shows_the_next_one_until_it_comes_round() {
        let mut rt = runtime(monster_usual, (1400.0, 1500.0));
        settle(&mut rt);
        let said = |rt: &Runtime<App>| {
            let elements = rt.elements();
            let is_it = |e: &&rune::ElementInfo| e.key.as_deref() == Some("figure-comparison");
            elements.iter().find(is_it).and_then(|e| e.label.clone())
        };
        let first = said(&rt);
        assert!(first.is_some());
        let total = rt.state.monster.cans.len() as u32;
        let count = crate::monster::facts::adds_up_to(total).len();
        let mut heard = std::collections::BTreeSet::new();
        for _ in 0..count {
            heard.insert(said(&rt));
            click(&mut rt, "figure-comparison");
        }
        assert_eq!(heard.len(), count, "each of them once");
        assert_eq!(said(&rt), first);
    }

    #[test]
    fn five_streams_arrange_themselves_to_the_window() {
        let row_of = |rt: &Runtime<App>, id: &str| rt.find(&format!("tile-{id}")).unwrap().1;
        let mut wide = runtime(watching_five, (1700.0, 900.0));
        settle(&mut wide);
        assert_eq!(row_of(&wide, "s1"), row_of(&wide, "s2"), "two lead");
        assert_eq!(row_of(&wide, "s3"), row_of(&wide, "s5"), "three across");
        assert!(row_of(&wide, "s3") > row_of(&wide, "s1"), "under them");
        let mut normal = runtime(watching_five, (900.0, 790.0));
        settle(&mut normal);
        assert_eq!(row_of(&normal, "s1"), row_of(&normal, "s2"), "two across");
        assert!(row_of(&normal, "s3") > row_of(&normal, "s1"));
        assert!(normal.find("streams-scroll").is_none(), "all five fit");
        // Bars float over the pictures, so all five fit even the smallest window.
        let mut small = runtime(watching_five, crate::MIN_SIZE);
        settle(&mut small);
        assert!(
            small.find("streams-scroll").is_none(),
            "fits the smallest window"
        );
    }

    /// Whether some text on screen says `words`.
    fn says(rt: &Runtime<App>, words: &str) -> bool {
        rt.elements()
            .iter()
            .any(|e| !e.exiting && e.text.as_deref().is_some_and(|text| text.contains(words)))
    }

    #[test]
    fn a_server_that_keeps_trying_says_so_and_can_be_tried_now() {
        for scene in [home_connecting_waiting, servers_connecting_waiting] {
            let rt = runtime(scene, (900.0, 790.0));
            assert!(says(&rt, "trying again in "));
            assert!(rt.find("reconnect-now").is_some());
        }
        // Connecting by hand, there is nothing to wait for.
        for scene in [home_connecting, servers_connecting] {
            let rt = runtime(scene, (900.0, 790.0));
            assert!(!says(&rt, "trying again"));
            assert!(rt.find("reconnect-now").is_none());
        }
    }

    #[test]
    fn a_dropped_connection_is_not_called_an_old_server() {
        let words = "needs a TeamSpeak 6 server";
        let mut rt = runtime(server_reconnecting, (900.0, 790.0));
        rt.state.server_mut().streaming.catalog.clear();
        rt.invalidate();
        settle(&mut rt);
        assert!(!says(&rt, words), "it was TeamSpeak 6 a moment ago");
        // Told nothing yet, nothing is known to be missing.
        rt.state.server_mut().state.server_version.clear();
        rt.invalidate();
        settle(&mut rt);
        assert!(!says(&rt, words));
        let mut rt = runtime(connected, (900.0, 790.0));
        rt.state.server_mut().streaming.catalog.clear();
        rt.state.server_mut().state.server_version = "3.13.7".into();
        rt.invalidate();
        settle(&mut rt);
        assert!(says(&rt, words), "a TeamSpeak 3 server is one");
    }

    fn typed(rt: &mut Runtime<App>, text: &str) {
        for c in text.chars() {
            key(rt, rune::Key::Text(c.to_string()), false);
        }
    }

    #[test]
    fn searching_the_chat_finds_lines_in_every_conversation_and_shows_them_there() {
        for layout in [chat::Layout::Tabs, chat::Layout::Feed] {
            let mut rt = runtime(chat_tabs, (1400.0, 900.0));
            rt.state.chat_options.layout = layout;
            // Said long before what the column draws, in a conversation that isn't open.
            let old = say(
                &mut rt.state,
                mara(),
                false,
                "Mara",
                "Mara",
                "the vault code is 4711",
                "20:00",
            );
            for n in 0..700 {
                let text = format!("pull {n}");
                say(&mut rt.state, mara(), false, "Mara", "Mara", &text, "21:00");
            }
            rt.state.ui.chat_input.focused = true;
            rt.invalidate();
            settle(&mut rt);
            let line = format!("chat-{}", old.id);
            assert!(rt.find(&line).is_none(), "{layout:?}: too old to be drawn");

            key(&mut rt, rune::Key::Command('f'), true);
            assert!(rt.state.server().chat.searching);
            typed(&mut rt, "CODE vault");
            assert_eq!(rt.state.server().chat.query, "CODE vault");
            assert_eq!(rt.state.server().chat.draft, "", "typed into the search");
            assert!(rt.find(&line).is_some(), "{layout:?}: words in any order");
            assert_eq!(rt.state.server().chat.found().len(), 1);

            click(&mut rt, &format!("{line}-show"));
            settle(&mut rt);
            assert!(!rt.state.server().chat.searching);
            if layout == chat::Layout::Tabs {
                assert_eq!(rt.state.server().chat.target, mara());
            }
            let [_, top, _, height] = rect(&rt, "chat-scroll");
            let ([_, y, _, h], _) = rt.presented(&line).expect("the line is drawn");
            assert!(
                y >= top && y + h <= top + height,
                "{layout:?}: {y} outside {top}..{}",
                top + height
            );
            assert!(rt.state.ui.chat_back, "newer lines wait below");
        }
    }

    #[test]
    fn lines_that_come_in_while_you_read_back_wait_under_a_control_that_jumps_to_them() {
        let mut rt = runtime(chat_earlier, (1400.0, 900.0));
        rt.state.ui.chat_reveal = None;
        settle(&mut rt);
        assert_eq!(rt.scroll_at_bottom("chat-scroll"), Some(true));
        rt.update(|_, tx| tx.scroll_to_instant("chat-scroll", 0.0, 400.0));
        settle(&mut rt);
        assert!(rt.state.ui.chat_back);
        assert!(rt.find("chat-fresh").is_none(), "nothing new yet");

        let id = rt.state.active.unwrap();
        for text in ["pull now", "that was close"] {
            let event = crate::tests::chat_event(chat::Scope::Channel, "Theo", text, false);
            deliver(&mut rt, crate::Message::Backend(id, event));
            settle(&mut rt);
        }
        assert_eq!(
            rt.scroll_at_bottom("chat-scroll"),
            Some(false),
            "left alone"
        );
        assert!(rt.find("chat-fresh").is_some());

        click(&mut rt, "chat-fresh");
        settle(&mut rt);
        settle(&mut rt);
        assert_eq!(rt.scroll_at_bottom("chat-scroll"), Some(true));
        assert!(rt.find("chat-fresh").is_none());
        assert!(!rt.state.ui.chat_back);
    }

    #[test]
    fn the_chats_line_offers_its_search() {
        let mut rt = runtime(chat_tabs, (1400.0, 900.0));
        settle(&mut rt);
        click(&mut rt, "chat-search-open");
        assert!(rt.state.server().chat.searching);
        assert!(rt.state.ui.chat_search.focused);
        settle(&mut rt);
        click(&mut rt, "chat-search-close");
        assert!(!rt.state.server().chat.searching);
    }

    #[test]
    fn escape_leaves_the_chat_search_at_the_newest_line() {
        let mut rt = runtime(chat_search, (1400.0, 900.0));
        settle(&mut rt);
        assert!(rt.find("chat-bar").is_none(), "the field takes its place");
        key(&mut rt, rune::Key::Escape, false);
        settle(&mut rt);
        assert!(!rt.state.server().chat.searching);
        assert_eq!(rt.state.server().chat.query, "");
        assert!(rt.find("chat-bar").is_some());
        assert_eq!(rt.scroll_at_bottom("chat-scroll"), Some(true));
        assert!(!rt.state.ui.chat_back);
    }

    #[test]
    fn earlier_messages_are_drawn_above_without_moving_what_you_read() {
        let mut rt = runtime(chat_earlier, (1400.0, 900.0));
        // As a handler asks for it; a scene has none.
        let id = rt.state.ui.chat_reveal.unwrap();
        deliver(&mut rt, crate::Message::Chat(chat::Action::Show(id)));
        rt.state.ui.chat_reveal = None;
        settle(&mut rt);
        rt.update(|_, tx| tx.scroll_to_instant("chat-scroll", 0.0, 0.0));
        settle(&mut rt);
        let shown = rt.state.server().chat.shown(chat::Layout::Tabs);
        let earlier = rt.state.server().chat.earlier;
        let oldest = shown[shown.len() - super::super::CHAT_LINES - earlier].id;
        let line = format!("chat-{oldest}");
        let before = rt.presented(&line).unwrap().0[1];
        click(&mut rt, "chat-earlier");
        settle(&mut rt);
        assert!(rt.state.server().chat.earlier >= super::super::CHAT_LINES);
        let after = rt.presented(&line).unwrap().0[1];
        assert!((after - before).abs() < 2.0, "{before} moved to {after}");
    }

    #[test]
    fn watching_leads_over_sharing_when_one_friend_is_live() {
        let filled = |rt: &Runtime<App>, key: &str| {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("no {key}"))
                .fill
        };
        let mut rt = runtime(streams_live_one, (1400.0, 900.0));
        settle(&mut rt);
        let watch = filled(&rt, "watch-s1");
        assert_ne!(watch, filled(&rt, "go-live-0"));
        let mut alone = runtime(share_quick, (1400.0, 900.0));
        settle(&mut alone);
        assert_eq!(watch, filled(&alone, "go-live-0"), "the pane's main button");
    }

    #[test]
    fn the_open_log_offers_search_and_escape_closes_it() {
        let mut rt = runtime(server_log, (900.0, 790.0));
        settle(&mut rt);
        click(&mut rt, "log-search-open");
        settle(&mut rt);
        assert!(rt.state.server().log.searching);
        assert!(rt.state.ui.log_search.focused);
        click(&mut rt, "log-people");
        settle(&mut rt);
        click(&mut rt, "log-person-0");
        settle(&mut rt);
        assert!(rt.state.server().log.person().is_some());
        assert!(rt.find("log-people-menu").is_none(), "closes on choosing");
        key(&mut rt, rune::Key::Escape, false);
        settle(&mut rt);
        assert!(!rt.state.server().log.searching);
        assert!(!rt.state.server().log.filtering());
    }

    #[test]
    fn the_server_log_leaves_a_small_windows_channels_their_rows() {
        for size in [(900.0, 790.0), crate::MIN_SIZE] {
            let mut rt = runtime(server_log_tall, size);
            settle(&mut rt);
            assert!(rt.find("server-log").is_some());
            assert!(rect(&rt, "channel-scroll")[3] > 60.0, "at {size:?}");
        }
    }

    /// A keyed element's box: x, y, width, height.
    fn rect(rt: &Runtime<App>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
            .unwrap_or_else(|| panic!("no {key}"))
            .target
    }

    #[test]
    fn three_streams_in_a_wide_pane_share_it_equally_with_no_bands() {
        let mut rt = runtime(multiview_three, (2000.0, 1100.0));
        settle(&mut rt);
        let [a, b, c] = ["s1", "s2", "s3"].map(|id| rect(&rt, &format!("tile-{id}")));
        for tile in [a, b, c] {
            assert!(
                (tile[2] / tile[3] - 16.0 / 9.0).abs() < 0.02,
                "each box hugs its 16:9 picture: {tile:?}"
            );
            assert!((tile[2] - a[2]).abs() < 1.0, "all one size");
        }
        assert_eq!(a[1], b[1], "two across");
        assert!(c[1] > a[1] + a[3], "the third under them");
        assert!(
            a[2] > 800.0,
            "much larger than a one-over-two lead row allows"
        );
    }

    #[test]
    fn a_four_by_three_camera_keeps_its_shape_in_the_grid() {
        let mut rt = runtime(multiview_four, (2000.0, 1100.0));
        settle(&mut rt);
        let camera = rect(&rt, "tile-s4");
        assert!(
            (camera[2] / camera[3] - 4.0 / 3.0).abs() < 0.02,
            "{camera:?}"
        );
    }

    #[test]
    fn pressing_a_streams_bar_between_its_buttons_acts_on_the_stream() {
        let mut rt = runtime(watching_grid_hover, (1400.0, 900.0));
        settle(&mut rt);
        let (x, y) = rt.find("tile-s2").unwrap();
        rt.pointer_move(x, y);
        settle(&mut rt);
        click(&mut rt, "stream-name");
        assert_eq!(
            rt.state.server().streaming.focused.as_deref(),
            Some("s2"),
            "a press on the name makes the stream large, as one on the picture does"
        );
        hover(&mut rt, "tile-s2");
        click(&mut rt, "more");
        click(&mut rt, "hide-others");
        assert!(
            rt.state.server().streaming.others_hidden,
            "the bar's own buttons still win"
        );
    }

    #[test]
    fn dragging_a_bars_volume_slider_moves_only_the_slider() {
        let mut rt = runtime(watching_grid_hover, (1400.0, 900.0));
        settle(&mut rt);
        hover(&mut rt, "tile-s2");
        let before = rt.state.server().streaming.volume("s2");
        let (x, y) = rt.find("stream-volume").expect("a slider in the bar");
        rt.pointer_down(x, y);
        rt.pointer_move(x + 30.0, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(x + 30.0, y);
        settle(&mut rt);
        assert_ne!(rt.state.server().streaming.volume("s2"), before);
        assert!(rt.state.ui.tile_drag.is_none(), "not a drag of the stream");
        assert!(rt.state.server().streaming.focused.is_none());
    }

    #[test]
    fn f_takes_every_stream_full_screen_as_laid_out() {
        let mut rt = runtime(multiview_three_below, (1400.0, 900.0));
        settle(&mut rt);
        key(&mut rt, rune::Key::Text("f".into()), false);
        settle(&mut rt);
        assert!(rt.state.ui.fullscreen.is_some());
        assert!(
            !rt.state.server().streaming.others_hidden,
            "nothing tucked away"
        );
        assert!(
            rect(&rt, "tile-s1")[1] > rect(&rt, "tile-s2")[1],
            "the others stay below the large one"
        );
        key(&mut rt, rune::Key::Escape, false);
        settle(&mut rt);
        assert_eq!(rt.state.ui.fullscreen, None);
        assert_eq!(
            rt.state.server().streaming.focused.as_deref(),
            Some("s2"),
            "one Escape leaves full screen and nothing more"
        );
    }

    /// Where an element is drawn this frame, part way through its spring, and how many of it
    /// there are: an element built anew fades in while its old self fades out.
    fn drawn(rt: &Runtime<App>, key: &str) -> ([f32; 4], usize) {
        let count = rt
            .elements()
            .into_iter()
            .filter(|e| e.key.as_deref() == Some(key))
            .count();
        (
            rt.presented(key).unwrap_or_else(|| panic!("no {key}")).0,
            count,
        )
    }

    /// Watching a second stream keeps the first where it was: only the new one changes.
    #[test]
    fn a_second_stream_takes_the_place_of_its_offer() {
        let mut offered = runtime(watching, (1280.0, 800.0));
        settle(&mut offered);
        let mut watched = runtime(watching_second, (1280.0, 800.0));
        settle(&mut watched);
        assert_eq!(rect(&offered, "tile-s1"), rect(&watched, "tile-s1"));
        assert_eq!(rect(&offered, "tile-s2"), rect(&watched, "tile-s2"));
    }

    /// A grid too full to share the pane scrolls in pairs, both columns inside the pane.
    #[test]
    fn a_scrolling_grid_keeps_both_columns_in_the_pane() {
        let mut rt = runtime(watching_crowded, (900.0, 640.0));
        settle(&mut rt);
        assert!(rt.find("streams-scroll").is_some(), "too many to fit");
        let pane = rect(&rt, "tiles");
        let (left, right) = (rect(&rt, "tile-s1"), rect(&rt, "tile-s2"));
        assert!((left[0] - pane[0]).abs() < 1.0, "{left:?} in {pane:?}");
        let end = |r: [f32; 4]| r[0] + r[2];
        assert!(
            (end(right) - end(pane)).abs() < 1.0,
            "{right:?} in {pane:?}"
        );
        assert!((right[0] - end(left) - 10.0).abs() < 1.0, "one gap apart");
        assert!((left[1] - pane[1]).abs() < 1.0, "from the top");
    }

    /// Presses `key` and follows `tile` for a few frames: it must set off from where it was
    /// and be on its way, not there yet and not drawn twice.
    fn glides(rt: &mut Runtime<App>, key: &str, tile: &str) {
        let before = rect(rt, tile);
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..6 {
            rt.frame(1.0 / 60.0);
        }
        let after = rect(rt, tile);
        let (now, count) = drawn(rt, tile);
        assert_eq!(count, 1, "{tile} is one element through the change");
        let part = |side: usize| (now[side] - before[side]) / (after[side] - before[side]);
        let side = (0..4)
            .max_by(|a, b| {
                (after[*a] - before[*a])
                    .abs()
                    .total_cmp(&(after[*b] - before[*b]).abs())
            })
            .unwrap();
        assert!(
            (0.05..0.97).contains(&part(side)),
            "pressing {key}: {tile} went {:.2} of the way from {before:?} to {after:?}",
            part(side)
        );
        // The picture inside keeps to its box on the way.
        let video = rt
            .elements()
            .into_iter()
            .filter(|e| e.key.as_deref() == Some("video"))
            .any(|e| (0..4).all(|side| (e.target[side] - after[side]).abs() < 2.5));
        assert!(video, "a picture fills {tile}");
        settle(rt);
        settle(rt);
    }

    #[test]
    fn streams_glide_between_layouts_rather_than_blink() {
        let mut rt = runtime(watching_five, (1400.0, 900.0));
        settle(&mut rt);
        glides(&mut rt, "tile-s3", "tile-s3");
        assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s3"));
        glides(&mut rt, "layout-beside", "tile-s1");
        glides(&mut rt, "tile-s1", "tile-s3");
        glides(&mut rt, "layout-grid", "tile-s1");
        assert_eq!(rt.state.server().streaming.focused, None);
    }

    #[test]
    fn clicking_a_small_stream_trades_places_and_the_grid_keeps_its_order() {
        let mut rt = runtime(watching_five, (1400.0, 900.0));
        settle(&mut rt);
        let grid = ["s1", "s2", "s3", "s4", "s5"];
        click(&mut rt, "tile-s1");
        let still = ["s2", "s4", "s5"].map(|id| rect(&rt, &format!("tile-{id}")));
        let slot = rect(&rt, "tile-s3");
        click(&mut rt, "tile-s3");
        assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s3"));
        assert_eq!(rect(&rt, "tile-s1"), slot, "the two trade places");
        assert_eq!(
            ["s2", "s4", "s5"].map(|id| rect(&rt, &format!("tile-{id}"))),
            still,
            "and nothing else moves"
        );
        key(&mut rt, rune::Key::Escape, false);
        settle(&mut rt);
        assert_eq!(
            rt.state.server().streaming.focused,
            None,
            "Escape: the grid"
        );
        assert_eq!(order(&rt), grid, "as it was");
        // Back to one large: the stream that last was.
        click(&mut rt, "layout-below");
        assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s3"));
    }

    fn double_click(rt: &mut Runtime<App>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            // Long enough for another stream to slide under the pointer, in a few long frames:
            // the clicks count as a double-click by the real clock.
            for _ in 0..3 {
                rt.frame(1.0 / 18.0);
            }
        }
        settle(rt);
    }

    #[test]
    fn a_double_click_takes_any_stream_full_screen_and_leaving_puts_the_layout_back() {
        for tile in ["s1", "s3", "s5"] {
            let mut rt = runtime(watching_five, (1400.0, 900.0));
            settle(&mut rt);
            double_click(&mut rt, &format!("tile-{tile}"));
            let streaming = &rt.state.server().streaming;
            assert!(rt.state.ui.fullscreen.is_some());
            assert_eq!(streaming.focused.as_deref(), Some(tile), "the one clicked");
            assert!(streaming.others_hidden, "on its own");
            key(&mut rt, rune::Key::Escape, false);
            settle(&mut rt);
            let streaming = &rt.state.server().streaming;
            assert!(rt.state.ui.fullscreen.is_none());
            assert_eq!(streaming.focused, None, "back in the grid it came from");
            assert!(!streaming.others_hidden);
            assert_eq!(order(&rt), ["s1", "s2", "s3", "s4", "s5"]);
        }
        // A small stream beside a large one: the large one is large again after.
        let mut rt = runtime(watching_five_below, (1400.0, 900.0));
        settle(&mut rt);
        double_click(&mut rt, "tile-s4");
        assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s4"));
        double_click(&mut rt, "tile-s4");
        assert!(rt.state.ui.fullscreen.is_none(), "a second one leaves");
        assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s2"));
    }

    #[test]
    fn a_layout_picked_in_full_screen_stays_when_leaving_it() {
        let mut rt = runtime(watching_five_below, (1400.0, 900.0));
        settle(&mut rt);
        double_click(&mut rt, "tile-s2");
        assert!(rt.state.server().streaming.others_hidden);
        let (x, y) = rt.find("stage").unwrap();
        rt.pointer_move(x + 5.0, y);
        settle(&mut rt);
        // The handle over the picture's bar brings the others back, and the layouts with them.
        click(&mut rt, "fold-streams");
        click(&mut rt, "layout-grid");
        key(&mut rt, rune::Key::Escape, false);
        settle(&mut rt);
        let streaming = &rt.state.server().streaming;
        assert_eq!(streaming.focused, None);
        assert!(!streaming.others_hidden, "no stream left hidden behind");
    }

    #[test]
    fn a_click_that_wobbles_still_counts() {
        let mut rt = runtime(watching_five, (1400.0, 900.0));
        settle(&mut rt);
        let (x, y) = rt.find("tile-s2").unwrap();
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_down(x, y);
        rt.pointer_move(x + 5.0, y + 2.0);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(x + 5.0, y + 2.0);
        settle(&mut rt);
        assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s2"));
    }

    #[test]
    fn escape_brings_hidden_streams_back_before_the_grid() {
        let mut rt = runtime(multiview_three_below, (1400.0, 900.0));
        settle(&mut rt);
        hover(&mut rt, "tile-s2");
        click(&mut rt, "more");
        click(&mut rt, "hide-others");
        assert!(rt.find("tile-s1").is_none());
        key(&mut rt, rune::Key::Escape, false);
        settle(&mut rt);
        assert!(rt.find("tile-s1").is_some());
        assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s2"));
        key(&mut rt, rune::Key::Escape, false);
        settle(&mut rt);
        assert_eq!(rt.state.server().streaming.focused, None);
    }

    #[test]
    fn one_stream_with_others_on_offer_has_the_layout_buttons() {
        let mut rt = runtime(watching, (1400.0, 900.0));
        settle(&mut rt);
        let (main, offer) = (rect(&rt, "tile-s1"), rect(&rt, "tile-s2"));
        assert!(offer[1] >= main[1] + main[3], "below: {main:?} {offer:?}");
        click(&mut rt, "layout-grid");
        assert_eq!(rect(&rt, "tile-s1"), main, "nothing to share a grid with");
        click(&mut rt, "layout-beside");
        let (main, offer) = (rect(&rt, "tile-s1"), rect(&rt, "tile-s2"));
        assert!(offer[0] >= main[0] + main[2], "beside: {main:?} {offer:?}");
    }

    #[test]
    fn resting_on_a_picture_shows_no_tooltip() {
        let mut rt = runtime(watching_five, (1400.0, 900.0));
        settle(&mut rt);
        hover(&mut rt, "tile-s1");
        rt.frame(rt.help_delay + 0.2);
        assert!(rt.help_tooltip().is_none());
    }

    #[test]
    fn the_stream_under_the_pointer_shows_its_bar_after_a_switch() {
        let mut rt = runtime(watching_five, (1400.0, 900.0));
        settle(&mut rt);
        let (x, y) = rt.find("tile-s5").unwrap();
        click(&mut rt, "tile-s5");
        settle(&mut rt);
        let under = ["s1", "s2", "s3", "s4", "s5"].into_iter().find(|id| {
            let [left, top, width, height] = rect(&rt, &format!("tile-{id}"));
            (left..left + width).contains(&x) && (top..top + height).contains(&y)
        });
        assert_eq!(rt.state.ui.stream_hover.as_deref(), under);
    }

    fn frames(rt: &mut Runtime<App>, count: usize) {
        run(rt, count, 1.0 / 60.0);
    }

    /// Lets `count` frames of `dt` seconds go by. As the window does, it draws none while nothing
    /// moves and nothing is due: that time goes by in one frame, up to the next that is due.
    fn run(rt: &mut Runtime<App>, count: usize, dt: f64) {
        let mut left = count;
        while left > 0 {
            rt.frame(dt);
            left -= 1;
            if rt.animating() || rt.needs_commit() || rt.stale() {
                continue;
            }
            let until_due = rt.wake_deadline().map_or(f64::MAX, |at| at - rt.clock());
            // The frame in which something is due is one of its own, as is the one before it.
            let at_rest = ((until_due / dt).ceil() - 1.0).clamp(0.0, left as f64) as usize;
            if at_rest > 1 {
                rt.frame(at_rest as f64 * dt);
                left -= at_rest;
            }
        }
    }

    /// One notch of the wheel where an element is.
    fn notch(rt: &mut Runtime<App>, key: &str, up: bool) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        rt.pointer_move(x, y);
        frames(rt, 3);
        rt.wheel_event(rune::WheelEvent::new(0.0, if up { 120.0 } else { -120.0 }).at(x, y));
        frames(rt, 3);
    }

    fn right_click(rt: &mut Runtime<App>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        settle(rt);
    }

    /// Runs what the poll does to the stage's overlays, `after` from now.
    fn pass(rt: &mut Runtime<App>, after: std::time::Duration) {
        crate::ui::streams::tick(&mut rt.state, std::time::Instant::now() + after);
        rt.invalidate();
        frames(rt, 3);
    }

    fn volume(rt: &Runtime<App>, id: &str) -> u16 {
        rt.state.server().streaming.volume(id)
    }

    #[test]
    fn every_button_on_a_full_screen_bar_can_be_reached() {
        let mut rt = runtime(evening_fullscreen, (2560.0, 1440.0));
        settle(&mut rt);
        for to in [
            "mute",
            "stream-volume",
            "more",
            "fullscreen",
            "stop-watching",
        ] {
            rt.pointer_move(1280.0, 500.0);
            frames(&mut rt, 3);
            let (x, y) = rt.find(to).unwrap_or_else(|| panic!("no {to}"));
            for step in 1..=20 {
                let part = step as f32 / 20.0;
                rt.pointer_move(1280.0 + (x - 1280.0) * part, 500.0 + (y - 500.0) * part);
                rt.frame(1.0 / 60.0);
                assert!(rt.find("solo-bar").is_some(), "gone on the way to {to}");
            }
            // Resting on the bar keeps it, however long.
            pass(&mut rt, std::time::Duration::from_secs(20));
            assert!(
                rt.find(to).is_some(),
                "gone while the pointer rests on {to}"
            );
        }
    }

    #[test]
    fn a_resting_pointer_hides_with_the_bar_and_a_nudge_does_not_bring_them_back() {
        let mut rt = runtime(evening_fullscreen, (2560.0, 1440.0));
        settle(&mut rt);
        rt.pointer_move(1280.0, 500.0);
        frames(&mut rt, 3);
        assert_eq!(rt.cursor(), rune::Cursor::Default);
        pass(&mut rt, std::time::Duration::from_secs(2));
        assert!(rt.find("solo-bar").is_some());
        pass(&mut rt, std::time::Duration::from_secs(4));
        assert!(rt.state.ui.streams_bar_hover.is_none());
        settle(&mut rt);
        assert!(rt.find("solo-bar").is_none());
        assert_eq!(rt.cursor(), rune::Cursor::Hidden);
        rt.pointer_move(1281.0, 501.0);
        settle(&mut rt);
        assert!(rt.find("solo-bar").is_none(), "a nudge");
        assert_eq!(rt.cursor(), rune::Cursor::Hidden);
        // Slow movement adds up.
        for step in 2..8 {
            rt.pointer_move(1280.0 + step as f32, 501.0);
            frames(&mut rt, 2);
        }
        assert!(rt.find("solo-bar").is_some());
        assert_eq!(rt.cursor(), rune::Cursor::Default);
    }

    #[test]
    fn the_wheel_turns_a_stream_over_its_bar_and_in_the_grid_too() {
        let mut rt = runtime(evening_fullscreen, (2560.0, 1440.0));
        settle(&mut rt);
        rt.pointer_move(1280.0, 700.0);
        frames(&mut rt, 5);
        for key in ["solo-bar", "stream-volume", "stream-mute", "more"] {
            let before = volume(&rt, "s1");
            notch(&mut rt, key, false);
            assert_eq!(volume(&rt, "s1"), before - 5, "over {key}");
        }

        let mut rt = runtime(watching_five, (1400.0, 900.0));
        settle(&mut rt);
        assert_eq!(volume(&rt, "s1"), 100);
        notch(&mut rt, "tile-s1", false);
        assert_eq!(volume(&rt, "s1"), 95);

        // A small stream has no slider, so its bar says how loud it is while it is turned.
        let mut rt = runtime(watching_five_below, (1400.0, 900.0));
        settle(&mut rt);
        hover(&mut rt, "tile-s3");
        assert!(rt.find("turned").is_none());
        notch(&mut rt, "tile-s3", true);
        assert_eq!(volume(&rt, "s3"), 105);
        assert!(rt.find("turned").is_some());
        pass(&mut rt, std::time::Duration::from_secs(2));
        settle(&mut rt);
        assert!(rt.find("turned").is_none());
    }

    #[test]
    fn turning_a_muted_stream_up_brings_it_back_as_loud_as_it_was() {
        let mut rt = runtime(watching_solo_wide, (1400.0, 900.0));
        settle(&mut rt);
        hover(&mut rt, "stage");
        click(&mut rt, "stream-mute");
        assert_eq!(volume(&rt, "s1"), 0);
        notch(&mut rt, "video", true);
        assert_eq!(volume(&rt, "s1"), 175);
        // Turned down to nothing by hand, it starts from there.
        let _ = rt
            .state
            .update(crate::Message::StreamVolume("s1".to_owned(), 0));
        notch(&mut rt, "video", true);
        assert_eq!(volume(&rt, "s1"), 5);
    }

    #[test]
    fn up_down_and_m_turn_the_stream_under_the_pointer() {
        let press = |rt: &mut Runtime<App>, which: rune::Key| key(rt, which, false);
        let mut rt = runtime(watching_five_below, (1400.0, 900.0));
        settle(&mut rt);
        rt.pointer_leave();
        settle(&mut rt);
        press(&mut rt, rune::Key::Up);
        assert_eq!(volume(&rt, "s1"), 100, "not from outside the streams");
        hover(&mut rt, "tile-s2");
        press(&mut rt, rune::Key::Up);
        assert_eq!((volume(&rt, "s1"), volume(&rt, "s2")), (100, 105));
        press(&mut rt, rune::Key::Text("m".into()));
        assert_eq!(volume(&rt, "s2"), 0);
        press(&mut rt, rune::Key::Text("m".into()));
        assert_eq!(volume(&rt, "s2"), 105);

        // Full screen, wherever the pointer is, and the bar shows what it did.
        let mut rt = runtime(evening_fullscreen, (2560.0, 1440.0));
        rt.pointer_leave();
        rt.state.ui.streams_hover = false;
        settle(&mut rt);
        let before = volume(&rt, "s1");
        press(&mut rt, rune::Key::Down);
        assert_eq!(volume(&rt, "s1"), before - 5);
        assert!(rt.find("solo-bar").is_some());
        pass(&mut rt, std::time::Duration::from_secs(2));
        settle(&mut rt);
        assert!(rt.find("solo-bar").is_none());
    }

    #[test]
    fn a_streams_bar_stays_while_its_menu_closes() {
        let mut rt = runtime(evening_fullscreen, (2560.0, 1440.0));
        settle(&mut rt);
        rt.pointer_move(1280.0, 500.0);
        frames(&mut rt, 3);
        for pick in [None, Some("stream-stats")] {
            click(&mut rt, "more");
            assert!(rt.find("refresh-streams").is_some());
            if let Some(pick) = pick {
                let (x, y) = rt.find(pick).unwrap();
                rt.pointer_move(x, y);
                rt.frame(1.0 / 60.0);
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
            } else {
                rt.key(rune::KeyEvent {
                    key: rune::Key::Escape,
                    mods: rune::Mods::default(),
                });
            }
            for frame in 0..30 {
                rt.frame(1.0 / 60.0);
                assert!(rt.find("solo-bar").is_some(), "gone in frame {frame}");
            }
            assert!(rt.state.ui.stream_menu.is_none());
            assert!(rt.state.ui.fullscreen.is_some(), "only the menu closed");
        }
    }

    #[test]
    fn a_right_click_on_a_stream_has_what_its_bar_has() {
        let mut rt = runtime(watching_five_below, (1400.0, 900.0));
        settle(&mut rt);
        assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s2"));
        right_click(&mut rt, "tile-s3");
        assert_eq!(
            rt.state.ui.stream_menu,
            Some(super::super::StreamMenu::Stream("s3".into()))
        );
        click(&mut rt, "stream-silence");
        assert_eq!(volume(&rt, "s3"), 0);
        assert_eq!(rt.state.ui.stream_menu, None);
        right_click(&mut rt, "tile-s3");
        click(&mut rt, "stream-fullscreen");
        assert!(rt.state.ui.fullscreen.is_some());
        assert_eq!(
            rt.state.server().streaming.focused.as_deref(),
            Some("s3"),
            "that one fills the screen"
        );
        right_click(&mut rt, "video");
        click(&mut rt, "stream-fullscreen");
        assert_eq!(rt.state.ui.fullscreen, None);
        assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s2"));
        // On its bar as well.
        hover(&mut rt, "tile-s2");
        right_click(&mut rt, "stream-name");
        assert!(rt.find("stream-leave").is_some());
    }

    #[test]
    fn a_press_anywhere_on_an_offered_streams_box_watches_it() {
        let mut rt = runtime(watching, (1400.0, 900.0));
        settle(&mut rt);
        let (sender, mut commands) = tokio::sync::mpsc::channel(8);
        rt.state.server_mut().session = Some(sender);
        let [x, y, width, height] = rect(&rt, "tile-s2");
        let mut asked = |rt: &mut Runtime<App>, x: f32, y: f32| {
            rt.pointer_move(x, y);
            rt.frame(1.0 / 60.0);
            assert_eq!(rt.cursor(), rune::Cursor::Pointer);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1.0 / 60.0);
            let mut watches = 0;
            while let Ok(command) = commands.try_recv() {
                watches += usize::from(
                    matches!(command, crate::client::Command::WatchStream(id) if id == "s2"),
                );
            }
            watches
        };
        assert_eq!(asked(&mut rt, x + 12.0, y + 12.0), 1, "in its corner");
        assert_eq!(asked(&mut rt, x + width - 12.0, y + 12.0), 1);
        assert_eq!(asked(&mut rt, x + 12.0, y + height - 12.0), 1);
        let (button_x, button_y) = rt.find("watch-s2").unwrap();
        assert_eq!(asked(&mut rt, button_x, button_y), 1, "once on the button");
        assert!(rt.state.ui.stream_menu.is_none());

        let mut rt = runtime(watching_offer_menu, (1400.0, 900.0));
        rt.state.ui.stream_menu = None;
        settle(&mut rt);
        right_click(&mut rt, "tile-s2");
        assert!(rt.find("stream-watch").is_some());
        assert!(rt.find("stream-always").is_some());
    }

    #[test]
    fn a_large_streams_bar_hugs_what_it_holds() {
        let mut wide = runtime(watching_solo_wide, (2560.0, 1440.0));
        settle(&mut wide);
        let (bar, pane) = (rect(&wide, "solo-bar"), rect(&wide, "tiles"));
        assert!(bar[2] < 520.0, "not stretched across the pane: {bar:?}");
        let middle = |r: [f32; 4]| r[0] + r[2] / 2.0;
        assert!((middle(bar) - middle(pane)).abs() < 1.0, "centred");
        for key in ["stream-volume", "more", "fullscreen", "stop-watching"] {
            assert!(wide.find(key).is_some(), "{key}");
        }
        let mut small = runtime(watching_solo_wide, crate::MIN_SIZE);
        settle(&mut small);
        assert!(small.find("stream-volume").is_some());
        let (bar, pane) = (rect(&small, "solo-bar"), rect(&small, "tiles"));
        assert!(
            bar[0] >= pane[0] && bar[0] + bar[2] <= pane[0] + pane[2],
            "{bar:?} in {pane:?}"
        );
    }

    #[test]
    fn a_small_windows_bar_gives_up_words_before_the_volume() {
        let mut rt = runtime(watching_solo_hover, crate::MIN_SIZE);
        settle(&mut rt);
        assert!(rt.find("stream-volume").is_some());
        let (bar, pane) = (rect(&rt, "solo-bar"), rect(&rt, "tiles"));
        assert!(
            bar[0] >= pane[0] && bar[0] + bar[2] <= pane[0] + pane[2],
            "{bar:?} in {pane:?}"
        );
    }

    #[test]
    fn your_own_streams_bar_has_what_goes_for_it_and_no_empty_menu() {
        let mut rt = runtime(sharing_screen_hover, (1180.0, 790.0));
        settle(&mut rt);
        for key in ["own-viewers", "own-options", "fullscreen"] {
            assert!(rt.find(key).is_some(), "{key}");
        }
        assert!(rt.find("more").is_none(), "nothing would be in it");
        assert!(rt.find("stream-volume").is_none(), "you don't hear it");
        click(&mut rt, "own-options");
        assert_eq!(rt.state.server().streaming.sharing.editing, Some(1));
    }

    #[test]
    fn hiding_unjoined_streams_is_offered_only_while_there_are_some() {
        let mut alone = runtime(watching_solo_wide, (1400.0, 900.0));
        settle(&mut alone);
        click(&mut alone, "more");
        assert!(alone.find("refresh-streams").is_some());
        assert!(alone.find("hide-unjoined").is_none(), "nothing to show");
        let mut others = runtime(watching_hide_unjoined_hover, (1400.0, 900.0));
        settle(&mut others);
        let (x, y) = others.find("stage").unwrap();
        others.pointer_move(x, y);
        settle(&mut others);
        click(&mut others, "more");
        click(&mut others, "hide-unjoined");
        assert!(!others.state.stream_view.hide_unjoined);
        assert!(others.find("stage-more").is_none(), "closes on choosing");
    }

    #[test]
    fn several_streams_keep_their_tools_in_the_stage_header() {
        let mut rt = runtime(watching, (900.0, 790.0));
        settle(&mut rt);
        assert!(rt.find("stage-header").is_some());
        assert!(rt.find("more-streams").is_some(), "there at rest");
        assert!(rt.find("stage-tools").is_none(), "nothing floats");
    }

    #[test]
    fn a_lone_streams_bar_appears_while_the_pointer_is_over_it() {
        let mut rt = runtime(watching_solo, (900.0, 790.0));
        settle(&mut rt);
        assert!(
            rt.find("stage-header").is_none(),
            "the picture has the pane"
        );
        assert!(rt.find("solo-bar").is_none(), "hidden at rest");
        let (x, y) = rt.find("stage").unwrap();
        rt.pointer_move(x, y);
        settle(&mut rt);
        assert!(rt.find("solo-bar").is_some());
        assert!(rt.find("stage-tools").is_none(), "nothing else floats");
        rt.pointer_move(1.0, 1.0);
        settle(&mut rt);
        assert!(rt.find("solo-bar").is_none(), "hidden again");
    }

    #[test]
    fn the_wheel_over_the_picture_turns_the_stream_up_and_down() {
        let mut rt = runtime(watching_solo_wide, (1400.0, 900.0));
        settle(&mut rt);
        let volume = |rt: &Runtime<App>| rt.state.server().streaming.volume("s1");
        assert_eq!(volume(&rt), 175);
        let (x, y) = rt.find("stage").unwrap();
        rt.pointer_move(x, y);
        settle(&mut rt);
        rt.wheel_event(rune::WheelEvent::new(0.0, -120.0).at(x, y));
        settle(&mut rt);
        assert!(volume(&rt) < 175, "{}", volume(&rt));
        let quieter = volume(&rt);
        rt.wheel_event(rune::WheelEvent::new(0.0, 120.0).at(x, y));
        settle(&mut rt);
        assert!(volume(&rt) > quieter);
        // Turned down on a muted stream, it still comes back as loud as it was.
        let loud = volume(&rt);
        let mute = |rt: &mut Runtime<App>| {
            let _ = rt
                .state
                .update(crate::Message::ToggleStreamMute("s1".to_owned()));
        };
        mute(&mut rt);
        assert_eq!(volume(&rt), 0);
        rt.wheel_event(rune::WheelEvent::new(0.0, -120.0).at(x, y));
        settle(&mut rt);
        mute(&mut rt);
        assert_eq!(volume(&rt), loud);
        // A touchpad's small steps add up.
        for _ in 0..8 {
            let mut small = rune::WheelEvent::new(0.0, -1.0).at(x, y);
            small.precise = true;
            rt.wheel_event(small);
            settle(&mut rt);
        }
        assert_eq!(volume(&rt), loud - 2);
    }

    #[test]
    fn opening_the_chat_goes_to_a_private_message_that_waits() {
        let mut rt = runtime(chat_tabs, (1180.0, 790.0));
        let root = temp_settings(&mut rt, "chat-waits");
        settle(&mut rt);
        click(&mut rt, "chat-fold");
        settle(&mut rt);
        assert!(rt.find("chat").is_none());
        let chat = &mut rt.state.server_mut().chat;
        chat.open(chat::Scope::Channel, "", true);
        chat.mark_seen(chat::Layout::Tabs);
        chat.mark_unread(&mara());
        settle(&mut rt);
        click(&mut rt, "chat-button");
        assert_eq!(rt.state.server().chat.target, mara());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_mouse_switches_layouts_focuses_and_rearranges_streams() {
        let mut rt = runtime(watching_five, (900.0, 790.0));
        settle(&mut rt);
        let (x, y) = rt.find("stage").unwrap();
        rt.pointer_move(x, y);
        settle(&mut rt);

        drag(&mut rt, "tile-s1", "tile-s2");
        assert_eq!(order(&rt), ["s2", "s1", "s3", "s4", "s5"]);

        click(&mut rt, "tile-s3");
        assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s3"));
        assert_eq!(
            rt.state.server().streaming.strip,
            crate::streaming::Strip::Below
        );

        click(&mut rt, "layout-beside");
        assert_eq!(
            rt.state.server().streaming.strip,
            crate::streaming::Strip::Beside
        );
        assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s3"));

        // A thumbnail dropped on the stage takes it and hands over its place in the strip.
        drag(&mut rt, "tile-s4", "tile-s3");
        assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s4"));
        assert_eq!(order(&rt), ["s2", "s1", "s4", "s3", "s5"]);

        // Double-clicking the stage takes it full screen with the others tucked away; leaving
        // brings them back, and the grid button returns to the grid.
        let (x, y) = rt.find("tile-s4").unwrap();
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1.0 / 60.0);
        }
        settle(&mut rt);
        assert!(rt.state.ui.fullscreen.is_some());
        assert!(rt.state.server().streaming.others_hidden);
        assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s4"));
        click(&mut rt, "fullscreen");
        assert_eq!(rt.state.ui.fullscreen, None);
        assert!(!rt.state.server().streaming.others_hidden);
        // A stream's bar floats over it only while the pointer is over that stream.
        hover(&mut rt, "tile-s4");
        click(&mut rt, "more");
        click(&mut rt, "unfocus");
        assert_eq!(rt.state.server().streaming.focused, None);

        click(&mut rt, "layout-below");
        assert_eq!(
            rt.state.server().streaming.focused.as_deref(),
            Some("s4"),
            "the stream that last was large"
        );
        click(&mut rt, "layout-grid");
        assert_eq!(rt.state.server().streaming.focused, None);

        hover(&mut rt, "tile-s1");
        click(&mut rt, "more");
        click(&mut rt, "focus");
        assert!(rt.state.server().streaming.focused.is_some());
    }

    #[test]
    fn header_buttons_switch_pages_and_escape_returns_home() {
        let mut rt = runtime(connected, (900.0, 790.0));
        settle(&mut rt);
        // A press opens the connection's card at once, and its foot leads to the rest.
        click(&mut rt, "connection");
        click(&mut rt, "Statistics");
        assert_eq!(rt.state.tab, Tab::Statistics);
        rt.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        });
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.tab, Tab::Home);
    }

    /// A file in the message box goes only when Send is pressed, on its own if nothing is
    /// written; one taken out first never goes.
    #[test]
    fn files_in_the_box_go_with_send_and_not_before() {
        let mut rt = runtime(chat_attached_one, (1400.0, 900.0));
        assert!(rt.find("chat-attached").is_some(), "the box shows it");
        assert!(
            rt.state.server().files.files().is_empty(),
            "nothing sent yet"
        );
        press(&mut rt, "chat-send");
        assert!(rt.state.server().chat.attached.is_empty());
        let [file] = rt.state.server().files.files() else {
            panic!("the file is on its way");
        };
        assert!(file.name.starts_with("Pasted image "), "{}", file.name);
        assert!(rt.find("chat-attached").is_none());

        let mut rt = runtime(chat_attached_one, (1400.0, 900.0));
        press(&mut rt, "chat-staged-1/remove");
        assert!(rt.state.server().chat.attached.is_empty());
        assert!(rt.find("chat-attached").is_none());
        press(&mut rt, "chat-send");
        assert!(
            rt.state.server().files.files().is_empty(),
            "nothing to send"
        );
    }

    fn press(rt: &mut Runtime<App>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn key(rt: &mut Runtime<App>, key: rune::Key, cmd: bool) {
        rt.key(rune::KeyEvent {
            key,
            mods: rune::Mods {
                cmd,
                ..Default::default()
            },
        });
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
    }

    #[test]
    fn settings_opens_over_home_switches_categories_and_closes() {
        let mut rt = runtime(home, (900.0, 790.0));
        press(&mut rt, "Settings");
        assert_eq!(rt.state.settings_page, Some(SettingsPage::Server));
        assert_eq!(rt.state.tab, Tab::Home, "Settings floats over the page");
        assert!(rt.find("settings-window").is_some());
        press(&mut rt, "nav-Audio");
        assert_eq!(rt.state.settings_page, Some(SettingsPage::Audio));
        assert!(rt.find("refresh-devices").is_some());
        press(&mut rt, "close-settings");
        assert_eq!(rt.state.settings_page, None);
        // It reopens on the category it was left on, from ⌘, too.
        key(&mut rt, rune::Key::Command(','), true);
        assert_eq!(rt.state.settings_page, Some(SettingsPage::Audio));
        key(&mut rt, rune::Key::Escape, false);
        assert_eq!(rt.state.settings_page, None);
        assert_eq!(rt.state.tab, Tab::Home);
    }

    #[test]
    fn settings_closes_when_pressed_outside_the_panel() {
        let mut rt = runtime(settings_page, (1200.0, 900.0));
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
        rt.pointer_down(6.0, 450.0);
        rt.pointer_up(6.0, 450.0);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.settings_page, None);
    }

    #[test]
    fn search_lists_results_for_the_categories_and_escape_clears_it_before_closing() {
        let mut rt = runtime(settings_page, (900.0, 790.0));
        press(&mut rt, "nav-Shortcuts");
        // `/` jumps to the search field from anywhere in the window.
        key(&mut rt, rune::Key::Text("/".into()), false);
        assert!(rt.state.ui.settings_search.focused);
        for c in ["d", "e", "a", "f"] {
            key(&mut rt, rune::Key::Text(c.into()), false);
        }
        assert_eq!(rt.state.settings_query, "deaf");
        assert!(rt.find("settings-nav").is_none(), "results take its place");
        assert!(
            rt.find("found-shortcuts-toggle-deafen").is_some(),
            "the deafen shortcut matches"
        );
        assert!(
            rt.find("found-server-nickname").is_none(),
            "server rows don't"
        );
        // The page stays as it was while results are listed.
        assert!(rt.find("shortcuts").is_some());
        key(&mut rt, rune::Key::Escape, false);
        assert_eq!(rt.state.settings_query, "");
        assert_eq!(rt.state.settings_page, Some(SettingsPage::Shortcuts));
        assert!(rt.find("settings-nav").is_some());
        key(&mut rt, rune::Key::Escape, false);
        assert_eq!(rt.state.settings_page, None);
    }

    #[test]
    fn a_search_finds_every_category_by_name_and_says_when_nothing_matches() {
        let mut rt = runtime(settings_page, (900.0, 790.0));
        let search = |rt: &mut Runtime<App>, query: &str| {
            key(rt, rune::Key::Escape, false);
            if rt.state.settings_page.is_none() {
                key(rt, rune::Key::Command(','), true);
            }
            if !rt.state.ui.settings_search.focused {
                key(rt, rune::Key::Text("/".into()), false);
            }
            key(rt, rune::Key::Text(query.into()), false);
            assert_eq!(rt.state.settings_query, query);
        };
        search(&mut rt, "ember");
        assert!(rt.find("found-appearance-ember").is_some());
        search(&mut rt, "permissions");
        assert!(rt.find("found-permissions-microphone").is_some());
        search(&mut rt, "bluetooth");
        assert!(rt.find("no-results").is_some());
        // A saved server is found by what its row holds, and says which category it is in.
        search(&mut rt, "password");
        assert!(rt.find("found-server-zirkumflex").is_some());
        search(&mut rt, "auto connect");
        assert!(rt.find("found-server-zirkumflex").is_some());
        // The words may be spread over a row and its category.
        search(&mut rt, "audio output");
        assert!(rt.find("found-audio-output").is_some());
        assert!(rt.find("found-audio-microphone").is_none());
        search(&mut rt, "muted");
        assert!(rt.find("found-audio-when-connecting").is_some());
        assert_eq!(
            rt.find("found-audio-tell-me-when-i-talk-while-muted")
                .is_some(),
            crate::audio_processing::AVAILABLE
        );
        search(&mut rt, "notification");
        assert!(rt.find("found-chat-tell-me-who-wrote-to-me").is_some());
        search(&mut rt, "mouse button");
        assert_eq!(
            rt.find("found-shortcuts-push-to-talk").is_some(),
            cfg!(windows)
        );
        // History is the chat's, not the changelog's or the error log's.
        search(&mut rt, "history");
        assert!(rt.find("found-chat-keep-chat-history").is_some());
        assert!(
            rt.find("found-updates-what-s-new").is_none()
                && rt.find("found-error-log-error-log").is_none()
        );
    }

    #[test]
    fn choosing_a_result_opens_its_category_at_that_row() {
        let mut rt = runtime(settings_page, (900.0, 790.0));
        let target = |rt: &Runtime<App>| rt.state.ui.settings_target.clone().map(|(key, _)| key);
        let shown = |rt: &Runtime<App>, body: &str, key: &str| {
            let ([_, top, _, height], _) = rt.presented(body).unwrap();
            let ([_, y, _, h], _) = rt.presented(key).unwrap();
            y >= top && y + h <= top + height
        };
        if !rt.state.ui.settings_search.focused {
            key(&mut rt, rune::Key::Text("/".into()), false);
        }
        // The best title leads: the microphone itself before what only mentions it.
        key(&mut rt, rune::Key::Text("mic".into()), false);
        assert!(rt.find("found-audio-microphone").is_some());
        key(&mut rt, rune::Key::Enter, false);
        assert_eq!(rt.state.settings_page, Some(SettingsPage::Audio));
        assert_eq!(rt.state.settings_query, "");
        assert_eq!(target(&rt).as_deref(), Some("row-audio-microphone"));
        // A row far down its page is brought into view.
        key(&mut rt, rune::Key::Text("echo".into()), false);
        key(&mut rt, rune::Key::Enter, false);
        settle(&mut rt);
        assert_eq!(
            target(&rt).as_deref(),
            Some("row-processing-echo-cancellation")
        );
        assert!(shown(
            &rt,
            "settings-body-Audio",
            "row-processing-echo-cancellation"
        ));
        // The mark goes when its own timer says so, not an earlier jump's.
        let (_, jump) = rt.state.ui.settings_target.clone().unwrap();
        let _ = rt
            .state
            .update(crate::Message::SettingsTargetSeen(jump - 1));
        assert!(rt.state.ui.settings_target.is_some());
        let _ = rt.state.update(crate::Message::SettingsTargetSeen(jump));
        assert!(rt.state.ui.settings_target.is_none());
        // The arrow keys move through the results and come round at the ends.
        key(&mut rt, rune::Key::Text("even out".into()), false);
        assert_eq!(rt.state.ui.settings_pick, 0);
        key(&mut rt, rune::Key::Down, false);
        assert_eq!(rt.state.ui.settings_pick, 1);
        key(&mut rt, rune::Key::Up, false);
        key(&mut rt, rune::Key::Up, false);
        assert!(
            rt.state.ui.settings_pick > 1,
            "up from the first is the last"
        );
        key(&mut rt, rune::Key::Down, false);
        assert_eq!(rt.state.ui.settings_pick, 0);
        key(&mut rt, rune::Key::Escape, false);
        // A sound inside a closed group is found too, and its group opens for it.
        key(&mut rt, rune::Key::Text("whisper to".into()), false);
        click(&mut rt, "result-0");
        settle(&mut rt);
        assert_eq!(rt.state.settings_page, Some(SettingsPage::Sounds));
        let key_of = target(&rt).unwrap();
        assert_eq!(key_of, "row-sound-events-someone-is-whispering-to-you");
        assert!(shown(&rt, "settings-body-Sounds", &key_of));
    }

    #[test]
    fn escape_closes_the_server_dialog_before_the_settings_window() {
        let mut rt = runtime(server_edit, (900.0, 790.0));
        assert!(rt.find("server-editor-dialog").is_some());
        key(&mut rt, rune::Key::Escape, false);
        assert!(rt.state.server_editor.is_none());
        assert_eq!(rt.state.settings_page, Some(SettingsPage::Server));
        press(&mut rt, "edit-server-2");
        assert_eq!(rt.state.server_editor.as_ref().unwrap().index, Some(2));
    }

    #[test]
    fn each_home_row_connects_to_its_own_server() {
        let mut rt = runtime(home, (900.0, 790.0));
        assert!(rt.find("server-2").is_some());
        // The card fades in before it takes presses.
        run(&mut rt, 30, 1.0 / 60.0);
        // The + opens Settings on the server list with a new server.
        press(&mut rt, "add-server");
        assert_eq!(rt.state.settings_page, Some(SettingsPage::Server));
        assert_eq!(rt.state.server_editor.as_ref().unwrap().index, None);
        // Settings opened only for the dialog, so it closes with it.
        key(&mut rt, rune::Key::Escape, false);
        assert_eq!(rt.state.settings_page, None);
        press(&mut rt, "connect-1");
        assert_eq!(rt.state.address, "voice.friday.gg:9988");
    }

    #[test]
    fn settings_stays_closed_during_setup() {
        let mut app = App::with_devices(crate::audio::Devices::default(), None);
        setup(&mut app);
        let _ = app.update(crate::Message::OpenSettings(SettingsPage::Audio));
        assert_eq!(app.settings_page, None);
        home(&mut app);
        let _ = app.update(crate::Message::OpenSettings(SettingsPage::Audio));
        assert_eq!(app.settings_page, Some(SettingsPage::Audio));
    }

    #[test]
    fn theme_swatches_choose_a_theme_for_one_mode_and_scheme_cards_switch_modes() {
        let mut rt = runtime(settings_appearance, (900.0, 790.0));
        // Nothing to store to: the choices apply without a settings file to write.
        rt.state.saved = None;
        rt.frame(1.0 / 60.0);
        let press = |rt: &mut Runtime<App>, label: &str| {
            let (x, y) = rt.find(label).unwrap_or_else(|| panic!("no {label}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1.0 / 60.0);
        };
        press(&mut rt, "Grove-dark");
        assert_eq!(rt.state.appearance.dark_theme, settings::ThemeName::Grove);
        assert_eq!(
            rt.state.appearance.light_theme,
            settings::ThemeName::Flexspeak
        );
        press(&mut rt, "Iris-light");
        assert_eq!(rt.state.appearance.light_theme, settings::ThemeName::Iris);
        press(&mut rt, "scheme-Light");
        assert_eq!(rt.state.appearance.scheme, settings::ColorScheme::Light);
        assert!(!super::super::theme(&rt.state).dark);
    }

    #[test]
    fn typing_in_a_locked_field_is_reverted_while_connected() {
        let mut rt = runtime(settings_page, (900.0, 790.0));
        let id = add_session(&mut rt.state, "Locked", "locked.example");
        rt.state.activate(Some(id));
        rt.state.ui.address.replace_text("changed.example");
        let message = crate::Message::Address("changed.example".into());
        let _ = rt.state.update(message);
        rt.state.sync_fields();
        assert_eq!(rt.state.address, "ts.zirkumflex.io");
        assert_eq!(rt.state.ui.address.text, "ts.zirkumflex.io");
    }

    #[test]
    fn noise_suppression_is_one_choice_and_only_standard_has_a_level() {
        use crate::audio_processing::{AVAILABLE, Suppression};
        let mut rt = runtime(settings_audio, (900.0, 2000.0));
        settle(&mut rt);
        let offered: Vec<Suppression> = Suppression::ALL
            .into_iter()
            .filter(|choice| choice.available())
            .collect();
        for (index, choice) in offered.into_iter().enumerate().rev() {
            press(&mut rt, "noise-suppression");
            settle(&mut rt);
            press(&mut rt, &format!("option{index}"));
            settle(&mut rt);
            assert_eq!(rt.state.audio_processing.suppression(), choice);
            assert_eq!(
                rt.find("suppression-level").is_some(),
                AVAILABLE && choice == Suppression::Standard
            );
        }
        assert_eq!(rt.state.audio_processing.suppression(), Suppression::Off);
    }

    // The switches exist only where WebRTC processing is built (Mac and Windows).
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn processing_switches_apply_while_idle_and_during_a_session() {
        let mut rt = runtime(settings_audio, (900.0, 2000.0));
        for _ in 0..10 {
            rt.frame(1.0 / 30.0);
        }
        let (x, y) = rt
            .find("echo-cancellation-switch")
            .expect("echo cancellation switch");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.audio_processing.echo_cancellation,
            crate::audio_processing::AVAILABLE
        );
        let before = rt.state.audio_processing;
        let id = add_session(&mut rt.state, "Busy", "busy.example");
        rt.state.activate(Some(id));
        for _ in 0..10 {
            rt.frame(1.0 / 30.0);
        }
        let (x, y) = rt
            .find("echo-cancellation-switch")
            .expect("echo cancellation switch");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.audio_processing.echo_cancellation,
            before.echo_cancellation != crate::audio_processing::AVAILABLE
        );
    }

    /// The connected scene with enough streams to overflow the pane, whether or not this
    /// platform shows the share card.
    fn crowded_streams(s: &mut App) {
        connected(s);
        let base = s.server().streaming.catalog[0].clone();
        for id in 0..12 {
            s.server_mut()
                .streaming
                .catalog
                .push(crate::streaming::StreamInfo {
                    id: format!("extra-{id}"),
                    name: format!("Screen {id}"),
                    ..base.clone()
                });
        }
    }

    /// Every scrolling page must move its content under the wheel at a small window size.
    #[test]
    fn long_pages_scroll_under_the_wheel() {
        type Case = (&'static str, fn(&mut App), &'static str, &'static str);
        let cases: [Case; 5] = [
            (
                "settings",
                settings_audio,
                "settings-scroll",
                "refresh-devices",
            ),
            (
                "statistics",
                statistics,
                "statistics-scroll",
                "record-trace",
            ),
            ("streams", crowded_streams, "streams-scroll", "tile-s1"),
            ("channels", connected, "channel-scroll", "channels"),
            ("setup", devices, "setup-scroll", "refresh-devices"),
        ];
        for (name, scene, viewport, probe) in cases {
            let mut rt = runtime(scene, (760.0, 420.0));
            if name == "channels" {
                // Enough channels to overflow the sidebar.
                let base = rt.state.server_mut().state.channels[0].clone();
                for id in 10..40 {
                    rt.state.server_mut().state.channels.push(client::Channel {
                        id,
                        name: format!("Room {id}"),
                        members: Vec::new(),
                        ..base.clone()
                    });
                }
                // Changed outside a handler, so the next frame must be told to re-run the view.
                rt.invalidate();
            }
            for _ in 0..10 {
                rt.frame(1.0 / 30.0);
            }
            let before = rt
                .presented(probe)
                .unwrap_or_else(|| panic!("{name}: no {probe}"))
                .0[1];
            let (x, y) = rt
                .find(viewport)
                .unwrap_or_else(|| panic!("{name}: no {viewport}"));
            for _ in 0..6 {
                rt.wheel(x, y, -120.0);
                rt.frame(1.0 / 60.0);
            }
            run(&mut rt, 30, 1.0 / 60.0);
            let after = rt.presented(probe).unwrap().0[1];
            assert!(
                (after - before).abs() > 40.0,
                "{name}: {probe} stayed at y {before} → {after}"
            );
        }
    }
}
