//! A Deep Search asked by another tab (search/deep_search_request.rs)

use crate::core::app_types::App;
use crate::search::deep_search_store::SavedDeepSearch;
use crate::search::deep_search_tab::deep_search_tab_run_saved;

use crate::search::deep_query::DEEP_KIND_FILES;

/// APP_EVENT_RUN_DEEP_SEARCH: fill the Deep Search tab with the request
/// (files only, hidden entries included) and start the search
pub fn deep_search_request_run(app: App) {
    let Some(r) = app.deep_search_request.borrow().clone().filter(|r| r.folder.is_some()) else { return };
    let s = SavedDeepSearch {
        folder: r.folder,
        extensions: r.extensions,
        min_size: r.min_size,
        max_size: r.max_size,
        after: r.after,
        before: r.before,
        exclude: r.exclude,
        kind: DEEP_KIND_FILES,
        hidden: true, // as the Disk Usage tab counts them
        ..SavedDeepSearch::default()
    };
    deep_search_tab_run_saved(app, &s);
}
