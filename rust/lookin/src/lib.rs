//! The modules of LookinFiles, by feature (docs/architecture.md), used by the
//! program, its unit tests and the C files left (docs/rust.md).

// The built-in libgit2 (vendored by libgit2-sys): linked even where only the
// extern "C" blocks of git/ call it
extern crate git2;

pub mod capi;
pub mod cmacros;
pub mod gdk;
pub mod gettext;
pub mod glib;
pub mod gtk_glue;
pub mod mainloop;
pub mod test_hooks;

/// The entry point (src/main.c until its port)
pub mod app {
    pub mod main_app;
    pub mod main_window;
}
/// The benchmark and report programs (rust/lookin/examples)
pub mod tools {
    pub mod bench_tool;
    pub mod fuzz_tool;
    pub mod preview_tool;
}

pub mod canvas {
    pub mod canvas_bind;
    pub mod canvas_clip;
    pub mod canvas_crop;
    pub mod canvas_doc;
    pub mod canvas_drag;
    pub mod canvas_draw;
    pub mod canvas_export;
    pub mod canvas_float;
    pub mod canvas_format_bar;
    pub mod canvas_geometry;
    pub mod canvas_history;
    pub mod canvas_item;
    pub mod canvas_keys;
    pub mod canvas_line;
    pub mod canvas_media;
    pub mod canvas_menu;
    pub mod canvas_page;
    pub mod canvas_page_private;
    pub mod canvas_preview;
    pub mod canvas_props;
    pub mod canvas_rotate;
    pub mod canvas_rough_draw;
    pub mod canvas_table;
    pub mod canvas_table_bar;
    pub mod canvas_text;
    pub mod canvas_toolbar;
    pub mod canvas_view;
    pub mod canvas_viewport;
}

pub mod chrome {
    pub mod command_palette;
    pub mod diagnostics_tab;
    pub mod help;
    pub mod help_guide;
    pub mod launcher_tab;
    pub mod new_tab_menu;
    pub mod preferences;
    pub mod sidebar;
    pub mod status_bar;
    pub mod themes;
    pub mod topbar;
    pub mod ui;
    pub mod user_guide;
    pub mod user_guide_search;
    pub mod welcome_tab;
}

pub mod code {
    pub mod code_actions;
    pub mod code_complete;
    pub mod code_diag;
    pub mod code_edits;
    pub mod code_goto;
    pub mod code_help;
    pub mod code_highlight;
    pub mod code_index;
    pub mod code_intel;
    pub mod code_kind_drop;
    pub mod code_lint;
    pub mod code_nav;
    pub mod code_outline;
    pub mod code_outline_tree;
    pub mod code_problems;
    pub mod code_refs;
    pub mod code_refs_find;
    pub mod code_rename;
    pub mod code_scan;
    pub mod code_scan_c;
    pub mod code_scan_tex;
    pub mod code_symbol;
    pub mod code_symbols;
    pub mod code_tags;
    pub mod code_trust;
    pub mod code_workspace_symbols;
    pub mod fold_ranges;
    pub mod jump_list;
    pub mod lsp_actions;
    pub mod lsp_client;
    pub mod lsp_config;
    pub mod lsp_edit;
    pub mod lsp_fold;
    pub mod lsp_highlight;
    pub mod lsp_protocol;
    pub mod lsp_selection;
    pub mod selection_ranges;
}

pub mod core {
    pub mod app_events;
    pub mod app_paths;
    pub mod app_slots;
    pub mod app_types;
    #[cfg(have_libssh)]
    pub mod async_stream;
    pub mod bounded_line;
    pub mod containers;
    pub mod countdown;
    pub mod date_bins;
    pub mod diagnostics;
    pub mod disk_remote;
    pub mod disk_scan;
    pub mod disk_stats;
    pub mod disk_volumes;
    #[cfg(have_libssh)]
    pub mod event_queue;
    pub mod file_types;
    pub mod folder_complete;
    pub mod i18n;
    pub mod jpeg_size;
    pub mod line_diff;
    pub mod memory_trim;
    pub mod module_path;
    pub mod nav_keys;
    pub mod parse_error;
    pub mod path_copy;
    pub mod path_globs;
    pub mod path_kind;
    pub mod proc_query;
    pub mod profile;
    pub mod project_trust;
    pub mod remote_disks;
    pub mod remote_path;
    pub mod run_time;
    pub mod settings_store;
    pub mod sftp_client;
    pub mod sftp_proto;
    pub mod shell_command;
    pub mod ssh_askpass;
    #[cfg(have_libssh)]
    pub mod ssh_channel;
    #[cfg(have_libssh)]
    pub mod ssh_lib;
    #[cfg(have_libssh)]
    pub mod ssh_link;
    #[cfg(have_libssh)]
    pub mod ssh_link_exec;
    pub mod ssh_process;
    #[cfg(have_libssh)]
    pub mod ssh_relay;
    #[cfg(have_libssh)]
    pub mod ssh_relay_helper;
    pub mod ssh_session;
    pub mod ssh_target;
    #[cfg(have_libssh)]
    pub mod ssh_trace;
    pub mod ssh_watch;
    pub mod sunburst_layout;
    pub mod sysstat;
    pub mod sysstat_host;
    pub mod sysstat_remote;
    pub mod text_encoding;
    pub mod treemap_layout;
    pub mod ui_probe;
    pub mod untrusted_names;
    pub mod vfs;
    pub mod vfs_cache;
    pub mod vfs_watch;
    pub mod view_modes;
    pub mod wsl_distros;
    pub mod xml_text;
}

pub mod games {
    pub mod belote;
    pub mod belote_ai;
    pub mod card_table;
    pub mod dunnet;
    pub mod editor_dunnet;
    pub mod game_belote;
    pub mod game_cards;
    pub mod game_chess;
    pub mod game_fighter;
    pub mod game_pacman;
    pub mod game_rand;
    pub mod game_space;
    pub mod game_tarot;
    pub mod game_tetris;
    pub mod game_zork;
    pub mod games;
    pub mod solitaire_deal;
    pub mod solitaire_win;
    pub mod tarot;
    pub mod tarot_ai;
}

pub mod diskuse {
    pub mod disk_usage_charts;
    pub mod disk_usage_list;
    pub mod disk_usage_map;
    pub mod disk_usage_stats;
    pub mod disk_usage_tab;
    pub mod disk_usage_views;
    pub mod disk_usage_wheel;
}

pub mod sysmon {
    pub mod sysmon_indicator;
    pub mod sysmon_procs;
    pub mod sysmon_tab;
}

pub mod clock {
    pub mod clock_pill;
}

pub mod git {
    pub mod git_changes;
    pub mod git_changes_rows;
    pub mod git_code_stats;
    pub mod git_code_view;
    pub mod git_commit_box;
    pub mod git_diff_text;
    pub mod git_filter;
    pub mod git_graph;
    pub mod git_graph_cell;
    pub mod git_history;
    pub mod git_lib;
    pub mod git_log;
    pub mod git_mirror;
    pub mod git_refs;
    pub mod git_remote;
    pub mod git_repo_info;
    pub mod git_repo_view;
    pub mod git_space;
    pub mod git_stage;
    pub mod git_stash_tags;
    pub mod git_stash_view;
    pub mod git_state;
    pub mod git_stats;
    pub mod git_stats_charts;
    pub mod git_stats_view;
    pub mod git_tab;
    pub mod git_utils;
    pub mod git_worktree;
    pub mod git_worktree_remote;
}

pub mod jupyter {
    pub mod ipynb_bar;
    pub mod ipynb_complete;
    pub mod ipynb_doc;
    pub mod ipynb_doc_outputs;
    pub mod ipynb_fold;
    pub mod ipynb_kernel;
    pub mod ipynb_menu;
    pub mod ipynb_outline;
    pub mod ipynb_output;
    pub mod ipynb_python;
    pub mod ipynb_run;
    pub mod ipynb_save;
    pub mod ipynb_select;
    pub mod ipynb_tab;
    pub mod ipynb_tab_cells;
    pub mod ipynb_tab_private;
    pub mod ipynb_tagbar;
}

pub mod latex {
    pub mod latex_build;
    pub mod latex_edit;
    pub mod latex_log;
    pub mod latex_root;
    pub mod latex_sync;
    pub mod latex_synctex;
}

pub mod markup {
    pub mod asciidoc;
    pub mod graphviz;
    pub mod html;
    pub mod html_grid;
    pub mod html_tags;
    pub mod html_text;
    pub mod light_markup;
    pub mod markdown;
    pub mod markdown_link;
    pub mod markdown_parse;
    pub mod markdown_table;
    pub mod math_paintable;
    pub mod md_lines;
    pub mod md_out;
    pub mod md_show;
    pub mod rst;
    pub mod tex_math;
    pub mod tex_symbols;
}

pub mod mail {
    pub mod mail_box;
    pub mod mail_dir;
    pub mod mail_message;
    pub mod mail_msg;
    pub mod mail_store;
    pub mod mail_tnef;
    pub mod mail_view;
}

pub mod media {
    pub mod animation;
    pub mod audio;
    pub mod exif;
    pub mod gif_decoder;
    pub mod image_decode;
    pub mod image_preview;
    pub mod image_utils;
    pub mod inline_animation;
    pub mod media_player;
    pub mod media_tags;
    pub mod media_tracks;
    pub mod subtitle_cues;
    pub mod track_menu;
    pub mod video;
    pub mod video_tab;
    pub mod webp_decoder;
}

pub mod office {
    pub mod chart_svg;
    pub mod comic;
    pub mod doc_pages;
    pub mod doc_reader;
    pub mod doc_writer;
    pub mod docx;
    pub mod docx_styles;
    pub mod epub;
    pub mod fb2;
    pub mod layered;
    pub mod mobi;
    pub mod odf;
    pub mod odp_geometry;
    pub mod odp_reader;
    pub mod odp_styles;
    pub mod odp_text;
    pub mod odt_reader;
    pub mod office97;
    pub mod ole_props;
    pub mod ole_reader;
    pub mod ppt_reader;
    pub mod ppt_text;
    pub mod pptx;
    pub mod pptx_build;
    pub mod pptx_shapes;
    pub mod pptx_theme;
    pub mod rtf;
    pub mod rtf_reader;
    pub mod sheet_charts;
    pub mod slide_render;
    pub mod spreadsheet;
    pub mod xls_reader;
}

pub mod notes {
    pub mod note_types;
    pub mod notebook_icons;
    pub mod notes;
    pub mod notes_actions;
    pub mod notes_dialogs;
    pub mod notes_search;
    pub mod notes_store;
}

pub mod org {
    pub mod org_doc;
    pub mod org_fold;
    pub mod org_list;
    pub mod org_render;
    pub mod org_table;
    pub mod org_time;
    pub mod orgmode;
}

pub mod preview {
    pub mod browser;
    pub mod diff_tab;
    pub mod diff_tab_render;
    pub mod dir_preview;
    pub mod dir_summary;
    pub mod image_prefetch;
    pub mod pdf;
    #[cfg(have_poppler)]
    pub mod pdf_find;
    #[cfg(have_poppler)]
    pub mod pdf_goto;
    pub mod pdf_page;
    #[cfg(have_poppler)]
    pub mod pdf_pages;
    #[cfg(have_poppler)]
    pub mod pdf_select;
    pub mod pdf_text;
    #[cfg(have_poppler)]
    pub mod pdf_worker;
    pub mod preview_busy;
    pub mod preview_cache;
    pub mod preview_doc;
    pub mod preview_doc_view;
    pub mod preview_folding;
    pub mod preview_formats;
    pub mod preview_full;
    pub mod preview_location;
    pub mod preview_media;
    pub mod preview_menu;
    pub mod preview_show;
    pub mod preview_source;
    pub mod preview_state;
    pub mod preview_summary;
    pub mod preview_symbols;
    pub mod preview_sync;
    pub mod preview_table;
    pub mod preview_tagbar;
    pub mod ps_convert;
    pub mod summary_view;
    pub mod text_chunks;
    pub mod track_view;
    pub mod viewer;
    pub mod viewer_text;
    pub mod web_address;
    pub mod web_engine;
    pub mod web_keys;
    #[cfg(unix)]
    pub mod web_sandbox;
    pub mod web_view;
}

pub mod search {
    pub mod deep_query;
    pub mod deep_search;
    pub mod deep_search_bookmark;
    pub mod deep_search_charts;
    pub mod deep_search_date;
    pub mod deep_search_list;
    pub mod deep_search_preview;
    pub mod deep_search_remote;
    pub mod deep_search_request;
    pub mod deep_search_store;
    pub mod deep_search_tab;
    pub mod deep_search_tab_form;
    pub mod fuzzy_match;
    pub mod project_search;
    pub mod quick_open;
    pub mod remote_search;
    pub mod search;
    pub mod text_search;
}

pub mod debug {
    pub mod dap_client;
    pub mod dap_protocol;
    pub mod debug_config;
    pub mod debug_config_view;
    pub mod debug_launch;
    pub mod debug_session;
    pub mod debug_tab;
}

pub mod editor {
    #[allow(clippy::module_inception)]
    pub mod editor;
    pub mod editor_block_cursor;
    pub mod editor_defs;
    pub mod editor_emacs;
    pub mod editor_emacs_area;
    pub mod editor_emacs_base;
    pub mod editor_emacs_commands;
    pub mod editor_emacs_edit;
    pub mod editor_emacs_history;
    pub mod editor_emacs_isearch;
    pub mod editor_emacs_kill;
    pub mod editor_emacs_macro;
    pub mod editor_emacs_move;
    pub mod editor_emacs_rect;
    pub mod editor_emacs_rect_mode;
    pub mod editor_emacs_replace;
    pub mod editor_emacs_search;
    pub mod editor_emacs_shell;
    pub mod editor_expand;
    pub mod editor_fold;
    pub mod editor_info;
    pub mod editor_latex;
    pub mod editor_lines;
    pub mod editor_modes;
    pub mod editor_modes_private;
    pub mod editor_mx;
    pub mod editor_notebooks;
    pub mod editor_notepad;
    pub mod editor_org;
    pub mod editor_remote;
    pub mod editor_request;
    pub mod editor_save;
    pub mod editor_session;
    pub mod editor_stamp;
    pub mod editor_swap;
    pub mod editor_tab_menu;
    pub mod editor_tagbar;
    pub mod editor_view;
    pub mod editor_vim;
    pub mod editor_vim_files;
    pub mod editor_vim_rc;
    pub mod editor_watch;
    pub mod emacs_regex;
    pub mod file_save;
    pub mod line_comment;
    pub mod text_fill;
}

pub mod explorer {
    pub mod archive_tree;
    pub mod bookmark_dialog;
    pub mod bookmark_icons;
    pub mod bookmarks;
    pub mod bookmarks_menu;
    pub mod dir_scan;
    pub mod explorer_keys;
    pub mod explorer_row;
    pub mod explorer_tree;
    pub mod file_actions;
    pub mod file_list;
    pub mod file_list_nav;
    pub mod file_moves;
    pub mod files_menu;
    pub mod folder_suggest;
    pub mod fs_watch;
    pub mod local_machine;
    pub mod machine_containers;
    pub mod machine_disks;
    pub mod machine_wsl;
    pub mod nav_history;
    pub mod remote;
    pub mod remote_menu;
    pub mod remote_mounts;
    pub mod remote_session;
    pub mod remote_store;
    pub mod trash_restore;
    pub mod tree_nav;
}

pub mod formats {
    pub mod archive_extract;
    pub mod archive_listing;
    pub mod arrow_view;
    pub mod avro_view;
    pub mod bibtex_view;
    pub mod byte_source;
    pub mod card_view;
    pub mod cell_text;
    pub mod cert_view;
    pub mod class_info;
    pub mod csv;
    pub mod data_table;
    pub mod data_tree;
    pub mod diff_view;
    pub mod elf_info;
    pub mod font_info;
    pub mod geo_track;
    pub mod gettext_view;
    pub mod har_view;
    pub mod hdf5_file;
    pub mod hdf5_view;
    pub mod hex_dump;
    pub mod json_view;
    pub mod log_view;
    pub mod macho_info;
    pub mod man_view;
    pub mod metafile;
    pub mod metafile_canvas;
    pub mod model_info;
    pub mod notebook;
    pub mod numpy_view;
    pub mod orc_streams;
    pub mod orc_view;
    pub mod package_info;
    pub mod parquet_codec;
    pub mod parquet_meta;
    pub mod parquet_pages;
    pub mod parquet_view;
    pub mod pcap_info;
    pub mod pe_info;
    pub mod picture_pixels;
    pub mod playlist_view;
    pub mod plist_view;
    pub mod png_encode;
    pub mod pyc_info;
    pub mod shortcut_info;
    pub mod side_diff;
    pub mod sqlite_view;
    pub mod subtitle_view;
    pub mod table_order;
    pub mod text_outline;
    pub mod tfm_info;
    pub mod toml_view;
    pub mod torrent_info;
    pub mod wasm_info;
    pub mod xml_view;
    pub mod yaml_view;
    pub mod zip_reader;
    pub mod zip_xml;
}

pub mod tasks {
    pub mod task_choice;
    pub mod task_config;
    pub mod task_def;
    pub mod task_detect;
    pub mod task_latex;
    pub mod task_page;
    pub mod task_parse;
    pub mod task_picker;
    pub mod task_remote;
    pub mod task_run;
}

pub mod terminal {
    #[cfg(have_vte)]
    pub mod term_layout;
    #[cfg(have_builtin_term)]
    pub mod term_widget;
    pub mod terminal;
    pub mod vt_pty;
    pub mod vt_screen;
    #[cfg(all(have_vte, not(have_builtin_term)))]
    pub mod vte_title;
}

pub mod theme {
    pub mod file_type_icons;
    pub mod fonts;
    pub mod icon_sets;
    pub mod icons;
    pub mod image_theme;
    pub mod palette;
    pub mod text_style;
    pub mod text_tags;
    pub mod theme;
    pub mod theme_store;
}

pub mod vim {
    pub mod vim_engine;
    pub mod vim_engine_ex;
    pub mod vim_engine_ex_cmds;
    pub mod vim_engine_expr;
    pub mod vim_engine_goto;
    pub mod vim_engine_insert;
    pub mod vim_engine_map;
    pub mod vim_engine_motions;
    pub mod vim_engine_normal;
    pub mod vim_engine_ops;
    pub mod vim_engine_shell;
    pub mod vim_engine_state;
    pub mod vim_engine_surround;
    pub mod vim_engine_visual;
    pub mod vim_error;
    pub mod vim_ex;
    pub mod vim_expr;
    pub mod vim_host;
    pub mod vim_keys;
    pub mod vim_map;
    pub mod vim_motion;
    pub mod vim_motion_textobj;
    pub mod vim_parse;
    pub mod vim_regex;
    pub mod vim_shared;
    pub mod vim_text;
}

pub mod widgets {
    pub mod add_button;
    pub mod after_frame;
    pub mod color_column;
    pub mod dialog;
    pub mod diff_gutter;
    pub mod filler_lines;
    pub mod focus_route;
    pub mod frame_watch;
    pub mod histogram;
    pub mod icon_picker;
    pub mod minimap;
    pub mod minimap_geometry;
    pub mod minimap_render;
    pub mod outline_keys;
    pub mod outline_pane;
    pub mod pane_geometry;
    pub mod panels;
    pub mod path_suggest;
    pub mod sparkline;
    pub mod split_menu;
    pub mod split_ratio;
    pub mod tab_drop;
    pub mod trust_dialog;
    pub mod ui_labels;
}

pub mod workspace {
    pub mod editor_layout;
    pub mod layout_history;
    pub mod layout_history_stack;
    pub mod layout_store;
    pub mod layout_switcher;
    pub mod layouts;
    pub mod session;
    pub mod session_bookmark;
    pub mod session_store;
    pub mod tab_tree;
    pub mod workspace;
    pub mod workspace_menu;
    pub mod workspace_minimap;
}

/// Called by the program so that the library is linked: its functions are
/// reached from the C modules only.
pub fn link() {}
