#!/usr/bin/env python3
"""Module dependencies of the Rust code (run by tools/check_layers.sh).

A module (rust/lookin/src/<dir>/<module>.rs) depends on another when it
names it: `crate::<dir>::<module>`, `crate::<dir>::{<module>, ...}` or
`super::<module>`. Comments do not count. The entry point
(rust/lookin/src/app/) and the benchmark tools (tools/) may depend on
anything.

Checked, each printing one line per problem:
- RULES: the modules a module may use (foundation and leaf modules stay
  reusable and testable without a display: no AppData, no feature module);
- DIR_DEPS: the directories a directory may use, frozen at their state of
  December 2026: a new dependency between two directories fails until it is
  listed (removing one is always welcome, then drop it from the list);
- cycles: two modules must not use each other, but for the pairs of
  ALLOWED_CYCLES (the parts of one feature split in several files, and the
  explorer host with its sidebar views);
- PRIVATE: a module internal to a feature is used only by its files and the
  unit test suites.
"""
import glob
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, "rust", "lookin", "src")

# module: the modules it may use (comma separated)
RULES = {
    "app_paths": "",
    "remote_mounts": "app_paths",
    "event_queue": "",
    "async_stream": "i18n",
    "ssh_lib": "",
    "ssh_channel": "ssh_lib,async_stream,i18n",
    "ssh_watch": "",
    "ssh_trace": "ssh_lib",
    "ssh_link": "ssh_target,ssh_lib,ssh_channel,ssh_watch,ssh_trace,async_stream,event_queue,i18n",
    "ssh_link_exec": "ssh_link,ssh_channel,i18n",
    "ssh_relay": "ssh_link,ssh_lib,ssh_channel,ssh_trace,event_queue,app_paths,i18n,bounded_line",
    "ssh_relay_helper": "ssh_relay,ssh_trace,app_paths",
    "untrusted_names": "",
    "bounded_line": "",
    "ssh_process": "ssh_channel",
    "ssh_target": "",
    "ssh_session": "ssh_target,app_paths,i18n,ssh_link,ssh_channel,ssh_link_exec,ssh_process,ssh_relay",
    "ssh_askpass": "ssh_session,ssh_target,bounded_line",
    "sftp_proto": "i18n",
    "sftp_client": "sftp_proto,ssh_session,ssh_process,ssh_target,i18n",
    "vfs": "sftp_client,ssh_session,ssh_target,ssh_process,i18n",
    "vfs_cache": "vfs,untrusted_names,app_paths,i18n",
    "vfs_watch": "vfs",
    "i18n": "",
    "parse_error": "",
    "vim_error": "",
    "file_types": "text_encoding,i18n",
    "file_type_icons": "",
    "git_utils": "palette,i18n,git_lib,untrusted_names",
    "git_remote": "git_state,git_utils,ssh_session,vfs",
    "git_worktree_remote": "git_worktree,git_remote,ssh_session,vfs",
    "git_mirror": "vfs,ssh_process,app_paths,i18n,git_remote,git_utils",
    "git_lib": "",
    "git_log": "git_utils,git_lib",
    "git_worktree": "git_lib,i18n",
    "git_stage": "git_lib,i18n,ssh_session,vfs",
    "git_stats": "git_lib",
    "git_code_stats": "git_lib",
    "git_repo_info": "git_lib,i18n",
    "git_stash_tags": "git_lib,git_utils",
    "git_refs": "git_lib",
    "git_graph": "",
    "line_diff": "",
    "latex_log": "",
    "latex_root": "",
    "latex_synctex": "",
    "latex_edit": "",
    "task_parse": "",
    "task_def": "",
    "task_choice": "task_def,app_paths",
    "task_config": "task_def,i18n,parse_error",
    "task_detect": "task_def,task_config,vfs",
    "task_remote": "task_def,vfs,ssh_session,ssh_process,i18n",
    "task_latex": "task_def,vfs,latex_root",
    "preview_cache": "",
    "path_kind": "",
    "pane_geometry": "",
    "split_ratio": "",
    "minimap_geometry": "",
    "ui_probe": "",
    "profile": "",
    "module_path": "",
    "memory_trim": "profile",
    "sysstat": "",
    "sysstat_host": "sysstat",
    "sysstat_remote": "sysstat",
    "diagnostics": "i18n",
    "proc_query": "",
    "countdown": "",
    "run_time": "",
    "disk_scan": "disk_remote,vfs,ssh_process",
    "disk_remote": "",
    "disk_volumes": "i18n",
    "remote_disks": "disk_volumes,i18n",
    "wsl_distros": "",
    "containers": "",
    "disk_stats": "disk_scan,file_types,i18n",
    "git_space": "git_utils,disk_remote,disk_scan,git_remote,vfs",
    "git_filter": "git_utils,disk_scan",
    "treemap_layout": "",
    "date_bins": "",
    "sunburst_layout": "",
    "dir_summary": "view_modes,file_types,text_encoding,i18n",
    "dir_scan": "file_types,vfs,view_modes",
    "file_save": "vfs",
    "line_comment": "",
    "editor_stamp": "preview_cache,vfs,vfs_watch",
    "hex_dump": "",
    "ps_convert": "i18n",
    "elf_info": "i18n,parse_error",
    "zip_reader": "i18n",
    "gif_decoder": "i18n",
    "webp_decoder": "",
    "ole_reader": "i18n",
    "ole_props": "ole_reader,preview_doc,i18n",
    "doc_reader": "ole_reader,preview_doc,doc_writer,doc_pages,i18n",
    "xls_reader": "ole_reader,spreadsheet,i18n",
    "ppt_reader": "ole_reader,preview_doc,slide_render,i18n,ppt_text,pptx,pptx_build",
    "mail_message": "mail_view",
    "mail_view": "mail_message,preview_doc,i18n",
    "mail_box": "mail_message,mail_view",
    "mail_dir": "mail_message,preview_doc,i18n",
    "mail_msg": "mail_message,ole_reader,rtf,i18n,mail_view,parse_error",
    "mail_tnef": "mail_message,mail_msg,i18n,mail_view,parse_error",
    "mail_store": "preview_doc,i18n",
    "office97": "ole_reader,ole_props,preview_doc,doc_reader,xls_reader,spreadsheet,ppt_reader,slide_render,mail_msg,mail_view,mail_message,i18n",
    "docx": "chart_svg,pptx_build,pptx_theme,metafile,zip_reader,zip_xml,preview_doc,doc_writer,doc_pages,docx_styles,i18n",
    "docx_styles": "zip_reader,zip_xml,preview_doc,doc_writer",
    "preview_doc": "",
    "doc_writer": "preview_doc",
    "doc_pages": "doc_writer,jpeg_size,preview_doc,i18n",
    "odt_reader": "metafile,zip_reader,zip_xml,doc_pages,doc_writer,odp_styles,preview_doc,i18n",
    "table_order": "preview_doc,i18n",
    "csv": "preview_doc,table_order,i18n",
    "json_view": "preview_doc,data_tree,i18n,parse_error",
    "data_tree": "preview_doc,i18n",
    "xml_view": "preview_doc,data_tree,i18n,parse_error",
    "text_outline": "preview_doc,i18n",
    "toml_view": "preview_doc,text_outline,data_tree,i18n,parse_error",
    "yaml_view": "preview_doc,text_outline,data_tree,i18n,parse_error",
    "diff_view": "preview_doc,i18n",
    "side_diff": "",
    "archive_listing": "zip_reader,i18n",
    "archive_extract": "app_paths,zip_reader,i18n",
    "cert_view": "preview_doc,i18n,parse_error",
    "card_view": "preview_doc,i18n",
    "log_view": "preview_doc",
    "exif": "i18n",
    "font_info": "i18n,parse_error",
    "man_view": "preview_doc,i18n",
    "notebook": "json_view,html_grid,i18n,parse_error",
    "ipynb_doc": "json_view,notebook,i18n",
    "ipynb_doc_outputs": "ipynb_doc,notebook,html_grid,i18n",
    "html_grid": "html_text,i18n",
    "ipynb_kernel": "json_view",
    "ipynb_python": "",
    "ipynb_outline": "ipynb_doc,code_outline_tree,code_symbol",
    "zip_xml": "zip_reader",
    "spreadsheet": "zip_reader,zip_xml,preview_doc,table_order,i18n",
    "odf": "metafile,zip_reader,zip_xml,i18n",
    "odp_reader": "metafile,zip_reader,preview_doc,odp_styles,odp_geometry,odp_text,slide_render,i18n,odt_reader,pptx,pptx_build",
    "odp_styles": "zip_reader,zip_xml,odt_reader",
    "odp_geometry": "slide_render",
    "odp_text": "preview_doc,odp_styles,slide_render,odt_reader,pptx_build",
    "pptx": "zip_reader,zip_xml,preview_doc,pptx_shapes,slide_render,i18n,pptx_build,pptx_theme",
    "pptx_shapes": "chart_svg,metafile,zip_reader,zip_xml,preview_doc,slide_render,odp_geometry,pptx_build,pptx_theme",
    "pptx_build": "pptx_shapes,preview_doc,slide_render,pptx,pptx_theme",
    "slide_render": "picture_pixels,jpeg_size,preview_doc,i18n,png_encode,pptx,pptx_build",
    "png_encode": "",
    "epub": "zip_reader,zip_xml,i18n",
    "rtf": "metafile,i18n,parse_error",
    "sqlite_view": "preview_doc,table_order,i18n,parse_error",
    "gettext_view": "preview_doc,i18n,parse_error",
    "class_info": "preview_doc,i18n,parse_error",
    "wasm_info": "preview_doc,i18n,parse_error",
    "torrent_info": "preview_doc,i18n,parse_error",
    "pyc_info": "preview_doc,i18n,parse_error",
    "tfm_info": "preview_doc,i18n,parse_error",
    "pcap_info": "preview_doc,i18n,parse_error",
    "byte_source": "i18n,parse_error",
    "pe_info": "byte_source,preview_doc,i18n,parse_error",
    "macho_info": "byte_source,pe_info,preview_doc,i18n,parse_error",
    "subtitle_view": "preview_doc,i18n,parse_error",
    "numpy_view": "byte_source,zip_reader,preview_doc,i18n,parse_error",
    "model_info": "byte_source,json_view,preview_doc,i18n,parse_error",
    "comic": "archive_extract,archive_listing,zip_reader,picture_pixels,preview_doc,i18n,parse_error",
    "picture_pixels": "jpeg_size",
    "jpeg_size": "",
    "plist_view": "byte_source,data_tree,preview_doc,i18n,parse_error",
    "shortcut_info": "byte_source,preview_doc,i18n,parse_error",
    "bibtex_view": "table_order,preview_doc,i18n,parse_error",
    "playlist_view": "preview_doc,i18n,parse_error",
    "geo_track": "json_view,zip_xml,i18n,parse_error",
    "track_view": "geo_track,preview_doc,palette,i18n",
    "light_markup": "file_types,markdown_parse,md_out,rst,asciidoc",
    "rst": "md_lines",
    "asciidoc": "md_lines",
    "md_lines": "",
    "layered": "byte_source,picture_pixels,zip_reader,zip_xml,preview_doc,i18n,parse_error",
    "har_view": "json_view,table_order,preview_doc,i18n,parse_error",
    "package_info": "archive_extract,byte_source,zip_reader,preview_doc,i18n",
    "fb2": "text_encoding,zip_reader,zip_xml,i18n,parse_error",
    "mobi": "text_encoding,byte_source,i18n,parse_error",
    "cell_text": "",
    "data_table": "cell_text,preview_doc,i18n",
    "avro_view": "byte_source,cell_text,data_table,json_view,parquet_codec,preview_doc,i18n,parse_error",
    "arrow_view": "byte_source,cell_text,data_table,parquet_codec,preview_doc,i18n,parse_error",
    "orc_streams": "byte_source,parquet_codec",
    "orc_view": "byte_source,cell_text,data_table,orc_streams,parquet_codec,preview_doc,i18n,parse_error",
    "hdf5_file": "byte_source",
    "hdf5_view": "byte_source,cell_text,data_table,hdf5_file,preview_doc,i18n,parse_error",
    "metafile_canvas": "byte_source",
    "metafile": "byte_source,metafile_canvas",
    "chart_svg": "zip_reader,zip_xml,pptx_build,pptx_theme,spreadsheet",
    "sheet_charts": "zip_reader,zip_xml,chart_svg,pptx_theme,preview_doc,i18n",
    "graphviz": "",
    "rtf_reader": "metafile,i18n,parse_error,doc_pages,doc_writer,preview_doc",
    "parquet_meta": "i18n,parse_error",
    "parquet_pages": "parquet_meta,cell_text,i18n,parquet_codec",
    "parquet_view": "parquet_codec,parquet_meta,parquet_pages,preview_doc,i18n",
    "media_tags": "",
    "media_tracks": "i18n",
    "media_player": "media_tracks,i18n,media_player_gst,subtitle_cues,palette,fonts",
    "subtitle_cues": "",
    "track_menu": "media_player,i18n",
    "text_encoding": "",
    "vt_screen": "",
    "vt_pty": "i18n",
    "term_widget": "vt_screen,vt_pty",
    "preview_formats": "rtf_reader,graphviz,sheet_charts,metafile,hdf5_view,orc_view,arrow_view,avro_view,mobi,fb2,package_info,har_view,layered,track_view,geo_track,playlist_view,bibtex_view,shortcut_info,plist_view,comic,model_info,numpy_view,subtitle_view,macho_info,pe_info,byte_source,i18n,odp_reader,odt_reader,mail_box,mail_message,mail_store,mail_tnef,mail_view,office97,file_types,text_encoding,preview_doc,docx,zip_reader,elf_info,hex_dump,csv,table_order,json_view,xml_view,toml_view,yaml_view,diff_view,archive_listing,cert_view,card_view,log_view,font_info,man_view,notebook,zip_xml,spreadsheet,odf,pptx,epub,rtf,sqlite_view,gettext_view,class_info,wasm_info,torrent_info,pyc_info,tfm_info,pcap_info,parquet_view,parse_error",
    "org_time": "",
    "org_doc": "org_time,org_list",
    "org_list": "org_doc",
    "org_table": "org_doc",
    "dunnet": "",
    "game_rand": "",
    "solitaire_deal": "game_rand",
    "solitaire_win": "game_rand",
    "tarot": "game_rand",
    "tarot_ai": "tarot",
    "belote": "game_rand",
    "belote_ai": "belote,game_rand",
    "text_fill": "",
    "emacs_regex": "",
    "vim_keys": "vim_text",
    "nav_keys": "",
    "view_modes": "",
    "vim_regex": "vim_text",
    "vim_motion": "vim_text",
    "vim_parse": "vim_keys",
    "vim_ex": "vim_map,vim_error",
    "vim_shared": "vim_host,vim_ex,vim_map,vim_text",
    "vim_map": "vim_keys,vim_error",
    "vim_host": "vim_error",
    "vim_expr": "vim_error",
    "vim_engine_expr": "vim_engine,vim_expr",
    "shell_command": "",
    "vim_engine_shell": "shell_command,vim_engine,vim_engine_ops,vim_motion,vim_error",
    "vim_engine_goto": "vim_engine,vim_engine_ex,vim_motion,vim_regex,vim_text",
    "vim_engine_surround": "vim_engine,vim_engine_ops,vim_engine_visual,vim_motion,vim_motion_textobj,vim_parse,vim_text",
    "vim_engine_map": "vim_engine,vim_engine_ex_cmds,vim_keys,vim_map",
    "vim_engine": "vim_ex,vim_engine_surround,vim_host,vim_keys,vim_shared,vim_engine_map,vim_motion,text_tags,vim_engine_ex,vim_engine_insert,vim_engine_motions,vim_engine_normal,vim_engine_ops,vim_engine_state,vim_engine_visual,vim_parse,vim_text,vim_error",
    "vim_engine_motions": "vim_motion,vim_regex,vim_engine,vim_engine_ex,vim_engine_visual,vim_parse,vim_text",
    "vim_engine_insert": "vim_engine_ex,vim_keys,vim_motion,vim_engine,vim_engine_ops,vim_text",
    "vim_engine_ops": "vim_engine_goto,vim_keys,vim_motion,vim_engine,vim_engine_insert,vim_engine_motions,vim_engine_visual,vim_motion_textobj,vim_parse,vim_text",
    "vim_engine_normal": "vim_engine_goto,vim_keys,vim_engine_map,vim_motion,vim_engine,vim_engine_ex,vim_engine_ex_cmds,vim_engine_insert,vim_engine_ops,vim_engine_visual,vim_parse,vim_text",
    "vim_engine_visual": "vim_engine_goto,vim_keys,vim_motion,vim_engine,vim_engine_ex,vim_engine_insert,vim_engine_motions,vim_engine_normal,vim_engine_ops,vim_motion_textobj,vim_parse,vim_text",
    "vim_engine_ex": "vim_engine_expr,vim_ex,vim_keys,vim_motion,vim_regex,vim_engine,vim_engine_ex_cmds,vim_engine_visual,vim_text,vim_error",
    "diff_gutter": "git_utils,line_diff,palette",
    "color_column": "palette",
    "filler_lines": "palette",
    "explorer_row": "",
    "code_symbol": "i18n",
    "code_scan_c": "code_symbol",
    "code_scan_tex": "code_symbol,code_outline_tree",
    "code_scan": "code_symbol,code_scan_c,code_scan_tex",
    "code_outline_tree": "code_symbol,i18n",
    "code_tags": "code_symbol,json_view",
    "code_index": "code_symbol,code_scan,code_tags,git_utils",
    "jump_list": "",
    "trash_restore": "",
    "note_types": "",
    "html_text": "",
    "tex_math": "tex_symbols",
    "tex_symbols": "tex_math",
    "math_paintable": "tex_math,tex_symbols,fonts,palette",
    "notes_store": "note_types,notebook_icons",
    "notebook_icons": "",
    "canvas_doc": "",
    "canvas_geometry": "",
    "canvas_history": "",
    "canvas_rough_draw": "canvas_doc,canvas_geometry,palette",
    "canvas_text": "canvas_doc,fonts,palette,text_tags,html_tags",
    "user_guide": "",
    "user_guide_search": "user_guide,i18n",
    "fuzzy_match": "",
    "folder_complete": "",
    "web_address": "",
    "web_keys": "",
    "web_sandbox": "",
    "web_engine": "i18n,app_paths,module_path,profile,web_sandbox",
    "web_view": "web_engine",
    "path_globs": "",
    "xml_text": "",
    "text_search": "code_index,i18n",
    "remote_search": "text_search,code_index,ssh_session,vfs,deep_query",
    "deep_query": "text_search,path_globs,file_types,i18n",
    "deep_search": "deep_query,deep_search_remote,remote_search,vfs,ssh_process,text_search",
    "deep_search_remote": "deep_query,text_search,code_index",
    "deep_search_store": "app_paths,deep_query,file_types,i18n",
    "session_store": "app_paths,layout_store,view_modes",
    "tab_tree": "",
    "settings_store": "app_paths,countdown",
    "palette": "",
    "image_theme": "palette",
    "fonts": "",
    "theme_store": "fonts,palette,app_paths",
    "text_tags": "fonts,palette",
    "lsp_protocol": "code_symbol,json_view",
    "lsp_edit": "lsp_protocol,code_symbol",
    "lsp_actions": "lsp_protocol,json_view",
    "lsp_fold": "lsp_protocol,fold_ranges,json_view",
    "lsp_highlight": "json_view",
    "lsp_selection": "lsp_protocol,json_view",
    "selection_ranges": "code_symbol",
    "fold_ranges": "code_symbol",
    "dap_protocol": "lsp_protocol,json_view",
    "dap_client": "dap_protocol,lsp_protocol",
    "debug_config": "i18n",
    "debug_launch": "lsp_protocol,debug_config,ipynb_python",
    "code_lint": "file_types,lsp_protocol,preview_doc,json_view,toml_view,yaml_view,xml_view",
    "lsp_client": "lsp_protocol,json_view",
    "lsp_config": "code_symbol",
    "project_trust": "app_paths",
    "layout_store": "app_paths,tab_tree,i18n,split_ratio",
    "layout_history_stack": "layout_store,tab_tree",
    "text_style": "app_types,file_types,app_paths,palette,theme",
    "theme": "palette,fonts,theme_store,file_type_icons,icon_sets",
    "markdown": "app_types,fonts,text_tags,markdown_parse,md_show,html_tags,md_out",
    "md_show": "md_out,markdown_link,markdown_table,math_paintable,inline_animation,icons,fonts,text_style",
    "markdown_parse": "untrusted_names,graphviz,md_out,markdown_table,image_utils,i18n",
    "md_out": "",
    "markdown_link": "",
    "markdown_table": "fonts,palette,markdown_link,md_out",
    "html_tags": "fonts,text_tags",
    "html": "app_types,untrusted_names,html_text,image_utils,md_out,md_show,i18n",
    "minimap": "app_types,diff_gutter,line_diff,minimap_geometry,palette,preview_state,minimap_render",
    "preview_doc_view": "preview_doc,html,html_tags,markdown,image_utils,text_style,app_types,palette,fonts,text_tags",
    "tree_nav": "app_types,view_modes,explorer_row,explorer_tree",
    "app_events": "app_types",
    "app_slots": "",
    "path_copy": "app_types,app_events,git_utils,i18n",
    "panels": "view_modes,app_slots,app_types,app_events,nav_keys,split_menu,split_ratio",
    "split_menu": "i18n,palette,split_ratio",
    "ui_labels": "",
    "outline_pane": "code_outline_tree,code_symbol,icons,panels,i18n,nav_keys,outline_keys",
    "focus_route": "app_slots,view_modes,app_types,app_events,nav_keys,panels",
    "icons": "file_type_icons,palette",
    "icon_sets": "app_paths,theme_store",
    "icon_picker": "icons",
    "path_suggest": "folder_complete,icons,palette",
    "sparkline": "palette",
    "histogram": "i18n,palette",
    "add_button": "palette",
    "image_utils": "webp_decoder,jpeg_size",
    "animation": "gif_decoder,webp_decoder,image_utils",
    "inline_animation": "animation,image_utils",
    "dialog": "",
    "frame_watch": "profile",
    "tab_drop": "pane_geometry",
    "after_frame": "",
    "explorer_tree": "explorer_row,icons",
    "remote_store": "app_types,app_paths,notebook_icons,remote_mounts,ssh_session",
    "remote_path": "app_types,remote_store,ssh_session,app_events,vfs",
    "preview_summary": "app_types,deep_query,remote_store,disk_volumes,remote_disks,wsl_distros,containers,explorer_row,note_types,canvas_doc,deep_search_store,file_types,i18n",
    "fs_watch": "app_types,app_events,git_utils,git_tab,preview_state,vfs,vfs_watch",
    "preview_state": "app_types,file_types",
    "git_state": "app_slots",
}

# dir: the directories its modules may use (comma separated)
DIR_DEPS = {
    "canvas": "core,editor,explorer,markup,theme,widgets",
    "chrome": "canvas,clock,code,core,debug,diskuse,editor,explorer,games,git,jupyter,markup,media,notes,preview,search,sysmon,tasks,terminal,theme,widgets,workspace",
    "clock": "core,theme",
    "code": "core,editor,formats,git,markup,preview,search,theme,widgets",
    "core": "explorer,git",
    "debug": "code,core,editor,formats,jupyter,tasks,theme,widgets",
    "diskuse": "core,explorer,git,theme,widgets",
    "editor": "canvas,code,core,debug,explorer,formats,games,git,latex,org,preview,search,terminal,theme,vim,widgets,workspace",
    "explorer": "chrome,code,core,diskuse,editor,formats,games,git,media,notes,preview,search,terminal,theme,widgets,workspace",
    "formats": "core,markup,preview",
    "games": "core,editor,explorer,theme,widgets",
    "git": "core,theme,widgets",
    "jupyter": "code,core,editor,formats,markup,theme,widgets",
    "latex": "core,editor,explorer,preview,tasks",
    "mail": "core,office,preview",
    "markup": "core,media,theme",
    "media": "core,editor,preview,search,theme",
    "notes": "canvas,core,editor,explorer,preview,theme,widgets",
    "office": "core,formats,mail,preview",
    "org": "core,editor,markup,media,preview",
    "preview": "canvas,chrome,code,core,diskuse,editor,explorer,formats,games,git,mail,markup,media,notes,office,org,search,theme,widgets",
    "search": "code,core,editor,explorer,theme,widgets,workspace",
    "sysmon": "core,git,theme,widgets",
    "tasks": "code,core,editor,git,latex,theme,widgets",
    "terminal": "core,editor,explorer,theme,widgets,workspace",
    "theme": "core",
    "vim": "core,theme",
    "widgets": "code,core,explorer,git,preview,theme",
    "workspace": "canvas,chrome,code,core,debug,diskuse,editor,explorer,games,git,jupyter,media,preview,search,sysmon,tasks,terminal,theme,widgets",
}

ALLOWED_CYCLES = set("""
bookmarks:file_list bookmarks_menu:file_list_nav canvas_page:canvas_rotate
code_refs:project_search deep_search_tab:deep_search_tab_form
diff_tab:editor_tab_menu editor:editor_notebooks editor:editor_remote
editor:editor_tab_menu editor_emacs:editor_modes editor_emacs:editor_org
editor_expand:editor_modes editor_fold:editor_modes editor_latex:editor_modes
editor_latex:editor_vim editor_modes:editor_notepad editor_modes:editor_org
editor_modes:editor_vim file_list:file_list_nav file_list_nav:remote
ipynb_fold:ipynb_tab_private ipynb_run:ipynb_tab_private
ipynb_save:ipynb_tab_private ipynb_select:ipynb_tab_private
ipynb_tab:ipynb_tab_cells ipynb_tab:ipynb_tab_private
ipynb_tab_cells:ipynb_tab_private mail_message:mail_view notes:notes_actions
odp_styles:odt_reader org_doc:org_list outline_keys:outline_pane
pptx:pptx_build pptx:slide_render pptx_build:pptx_theme
pptx_build:slide_render vim_engine:vim_engine_ex vim_engine:vim_engine_insert
vim_engine:vim_engine_map vim_engine:vim_engine_surround vim_engine_ex_cmds:vim_engine_map
vim_engine:vim_engine_motions vim_engine:vim_engine_normal
vim_engine:vim_engine_ops vim_engine:vim_engine_state
vim_engine:vim_engine_visual vim_engine_ex:vim_engine_ex_cmds
vim_engine_ex:vim_engine_visual vim_engine_insert:vim_engine_ops
vim_engine_motions:vim_engine_visual vim_engine_normal:vim_engine_visual
vim_engine_ops:vim_engine_visual workspace:workspace_minimap
""".split())

# private module: the modules of its feature that may use it
PRIVATE = {
    "canvas_page_private": "canvas_bind,canvas_clip,canvas_drag,canvas_draw,canvas_export,canvas_format_bar,canvas_item,"
                           "canvas_keys,canvas_line,canvas_menu,canvas_page,canvas_preview,canvas_props,"
                           "canvas_rotate,canvas_toolbar,canvas_view",
    "editor_modes_private": "editor_block_cursor,editor_emacs,editor_emacs_base,editor_emacs_commands,editor_emacs_edit,editor_emacs_history,editor_emacs_isearch,editor_emacs_kill,editor_emacs_macro,editor_emacs_move,editor_emacs_rect,editor_emacs_replace,editor_emacs_shell,editor_expand,editor_fold,editor_latex,editor_modes,"
                            "editor_notepad,editor_org,editor_tab_menu,editor_tagbar,editor_view,editor_vim",
    "ipynb_tab_private": "ipynb_bar,ipynb_complete,ipynb_fold,ipynb_menu,ipynb_run,ipynb_save,ipynb_select,"
                         "ipynb_tab,ipynb_tab_cells,ipynb_tagbar",
}


def modules():
    """name: (dir, path) of every module"""
    out = {}
    for path in sorted(glob.glob(os.path.join(SRC, "*", "*.rs"))):
        name = os.path.basename(path)[:-3]
        if name != "mod":
            out.setdefault(name, []).append((os.path.basename(os.path.dirname(path)), path))
    return out


def uses(path, here, mods):
    """The modules the file at path names"""
    text = re.sub(r"//[^\n]*", "", open(path, encoding="utf-8").read())
    found = set()
    for d, m in re.findall(r"crate::(\w+)::(\w+)", text):
        found.add((d, m))
    for d, body in re.findall(r"crate::(\w+)::\{([^}]*)\}", text):
        found.update((d, m) for m in re.findall(r"\w+", body))
    found.update((here, m) for m in re.findall(r"super::(\w+)", text))
    return {m for d, m in found if m in mods and mods[m][0][0] == d}


def main():
    mods = modules()
    problems = []
    for name, places in mods.items():
        if len(places) > 1:
            problems.append(f"layout: {name}.rs exists in several directories of rust/lookin/src/ (module names are unique)")
    deps = {name: uses(path, d, mods) - {name} for name, [(d, path), *_] in mods.items()}
    dir_of = {name: places[0][0] for name, places in mods.items()}
    for name in sorted(RULES):
        if name not in mods:
            problems.append(f"layering: RULES names {name}, which is no module (tools/check_deps.py)")
            continue
        allowed = set(filter(None, RULES[name].split(",")))
        for dep in sorted(deps[name] - allowed):
            problems.append(f"layering: {name}.rs uses {dep} (allowed: {', '.join(sorted(allowed)) or 'none'})")
    for name in sorted(deps):
        here = dir_of[name]
        if here in ("app", "tools"):
            continue
        if here not in DIR_DEPS:
            problems.append(f"dirs: {here}/ has no entry in DIR_DEPS (tools/check_deps.py)")
            continue
        allowed = set(DIR_DEPS[here].split(","))
        for dep in sorted(deps[name]):
            there = dir_of[dep]
            if there != here and there not in allowed:
                problems.append(f"dirs: {name}.rs uses {dep} of {there}/, a new dependency of {here}/ "
                                "(move the code down, emit an event, or list it in DIR_DEPS)")
    for a in sorted(deps):
        for b in sorted(deps[a]):
            if a < b and a in deps[b] and f"{a}:{b}" not in ALLOWED_CYCLES:
                problems.append(f"layering: cycle {a}.rs <-> {b}.rs (use app_events or move the shared code down a layer)")
    for private, users in PRIVATE.items():
        allowed = set(users.split(",")) | {private}
        for name in sorted(deps):
            if private in deps[name] and name not in allowed:
                problems.append(f"layering: {name}.rs uses {private}, internal to {', '.join(sorted(allowed - {private}))}")
    for p in problems:
        print(p)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
