//! ssh_link.rs on the link thread: connecting, the host key check and the
//! non-blocking authentication (agent, keys, keyboard-interactive,
//! password), with the prompts it asks.

use super::*;
use crate::gettext::tr;
use crate::glib::{self, Gboolean};
use std::ffi::{c_char, c_int, c_long, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;
use std::sync::atomic::AtomicU32;

const MAX_PASSWORD_TRIES: c_int = 3;
const MAX_PASSPHRASE_TRIES: c_int = 3;

// libssh
const SSH_AUTH_SUCCESS: c_int = 0;
const SSH_AUTH_PARTIAL: c_int = 2;
const SSH_AUTH_INFO: c_int = 3;
const SSH_AUTH_AGAIN: c_int = 4;
const SSH_AUTH_ERROR: c_int = -1;
const SSH_AUTH_METHOD_PASSWORD: c_int = 0x0002;
const SSH_AUTH_METHOD_PUBLICKEY: c_int = 0x0004;
const SSH_AUTH_METHOD_INTERACTIVE: c_int = 0x0010;
const SSH_KNOWN_HOSTS_NOT_FOUND: c_int = -1;
const SSH_KNOWN_HOSTS_UNKNOWN: c_int = 0;
const SSH_KNOWN_HOSTS_OK: c_int = 1;
const SSH_KNOWN_HOSTS_CHANGED: c_int = 2;
const SSH_KNOWN_HOSTS_OTHER: c_int = 3;
const SSH_OPTIONS_HOST: c_int = 0;
const SSH_OPTIONS_PORT: c_int = 1;
const SSH_OPTIONS_USER: c_int = 4;
const SSH_OPTIONS_IDENTITY: c_int = 6;
const SSH_OPTIONS_KNOWNHOSTS: c_int = 8;
const SSH_OPTIONS_TIMEOUT: c_int = 9;
const SSH_OPTIONS_GLOBAL_KNOWNHOSTS: c_int = 35;
const SSH_OPTIONS_NODELAY: c_int = 36;
const SSH_OPTIONS_PROCESS_CONFIG: c_int = 38;
const SSH_PUBLICKEY_HASH_SHA256: c_int = 2;

const FILE_TEST_IS_REGULAR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_REGULAR as c_int;

extern "C" {
    fn g_file_test(filename: *const c_char, test: c_int) -> Gboolean;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_path_get_dirname(file_name: *const c_char) -> *mut c_char;
    fn g_mkdir_with_parents(pathname: *const c_char, mode: c_int) -> c_int;
    fn ssh_new() -> *mut c_void;
    fn ssh_connect(session: *mut c_void) -> c_int;
    fn ssh_options_set(session: *mut c_void, kind: c_int, value: *const c_void) -> c_int;
    fn ssh_options_get(session: *mut c_void, kind: c_int, value: *mut *mut c_char) -> c_int;
    fn ssh_options_parse_config(session: *mut c_void, filename: *const c_char) -> c_int;
    fn ssh_set_counters(session: *mut c_void, scounter: *mut Counter, rcounter: *mut Counter);
    fn ssh_set_blocking(session: *mut c_void, blocking: c_int);
    fn ssh_string_free_char(s: *mut c_char);
    fn ssh_get_issue_banner(session: *mut c_void) -> *mut c_char;
    fn ssh_userauth_none(session: *mut c_void, username: *const c_char) -> c_int;
    fn ssh_userauth_list(session: *mut c_void, username: *const c_char) -> c_int;
    fn ssh_userauth_agent(session: *mut c_void, username: *const c_char) -> c_int;
    fn ssh_userauth_try_publickey(session: *mut c_void, username: *const c_char, pubkey: *mut c_void) -> c_int;
    fn ssh_userauth_publickey(session: *mut c_void, username: *const c_char, privkey: *mut c_void) -> c_int;
    fn ssh_userauth_kbdint(session: *mut c_void, user: *const c_char, submethods: *const c_char) -> c_int;
    fn ssh_userauth_kbdint_getnprompts(session: *mut c_void) -> c_int;
    fn ssh_userauth_kbdint_getinstruction(session: *mut c_void) -> *const c_char;
    fn ssh_userauth_kbdint_getprompt(session: *mut c_void, i: c_uint, echo: *mut c_char) -> *const c_char;
    fn ssh_userauth_kbdint_setanswer(session: *mut c_void, i: c_uint, answer: *const c_char) -> c_int;
    fn ssh_userauth_password(session: *mut c_void, username: *const c_char, password: *const c_char) -> c_int;
    fn ssh_pki_import_pubkey_file(filename: *const c_char, pkey: *mut *mut c_void) -> c_int;
    fn ssh_pki_import_privkey_file(
        filename: *const c_char,
        passphrase: *const c_char,
        auth_fn: *const c_void,
        auth_data: *mut c_void,
        pkey: *mut *mut c_void,
    ) -> c_int;
    fn ssh_pki_export_privkey_to_pubkey(privkey: *mut c_void, pkey: *mut *mut c_void) -> c_int;
    fn ssh_session_is_known_server(session: *mut c_void) -> c_int;
    fn ssh_session_update_known_hosts(session: *mut c_void) -> c_int;
    fn ssh_get_server_publickey(session: *mut c_void, key: *mut *mut c_void) -> c_int;
    fn ssh_get_publickey_hash(key: *mut c_void, kind: c_int, hash: *mut *mut u8, hlen: *mut usize) -> c_int;
    fn ssh_get_fingerprint_hash(kind: c_int, hash: *mut u8, len: usize) -> *mut c_char;
    fn ssh_clean_pubkey_hash(hash: *mut *mut u8);
    fn ssh_key_type(key: *mut c_void) -> c_int;
    fn ssh_key_type_to_char(kind: c_int) -> *const c_char;
}

// ---------------------------------------------------------------------------
// Keys and prompts
// ---------------------------------------------------------------------------

/// `path` with a leading "~" or "~/" as the home folder
unsafe fn expand_tilde(path: &CStr) -> CString {
    let b = path.to_bytes();
    if b.first() == Some(&b'~') && (b.len() == 1 || b[1] == b'/') {
        if let Some(home) = glib::cstr(glib::g_get_home_dir()) {
            let mut v = home.to_vec();
            v.extend_from_slice(&b[1..]);
            return glib::cstring(&v);
        }
    }
    path.to_owned()
}

unsafe fn add_key_candidate(list: &mut Vec<CString>, path: &CStr) {
    if path.to_bytes().is_empty() || g_file_test(path.as_ptr(), FILE_TEST_IS_REGULAR) == 0 {
        return;
    }
    if list.iter().any(|p| p.as_c_str() == path) {
        return;
    }
    list.push(path.to_owned());
}

unsafe fn build_key_candidates(l: *mut SshLink) {
    let mut list = Vec::new();
    (*l).key_idx = 0;
    if let Some(id) = (*l).identity_file.as_ref().filter(|s| !s.as_bytes().is_empty()) {
        add_key_candidate(&mut list, &expand_tilde(id));
    }
    if (*l).opt_try_default_keys {
        let home = glib::g_get_home_dir();
        if !home.is_null() {
            for name in [c"id_ed25519", c"id_ecdsa", c"id_rsa"] {
                let p = g_build_filename(home, c".ssh".as_ptr(), name.as_ptr(), std::ptr::null::<c_char>());
                add_key_candidate(&mut list, CStr::from_ptr(p));
                glib::g_free(p.cast());
            }
        }
    }
    (*l).key_paths = Some(list);
}

fn non_empty(p: *const c_char) -> bool {
    // SAFETY: NULL or a C string
    unsafe { glib::cstr(p).is_some_and(|b| !b.is_empty()) }
}

/// "user@host" for the password prompt (the user of ~/.ssh/config when the
/// target names none)
unsafe fn prompt_target_label(l: *mut SshLink) -> CString {
    let mut cfg_user: *mut c_char = null_mut();
    let mut u: *const c_char = (*l).user.as_ref().map_or(std::ptr::null(), |s| s.as_ptr());
    if !non_empty(u)
        && (*l).session.is_some()
        && ssh_options_get((*l).session_ptr(), SSH_OPTIONS_USER, &mut cfg_user) == SSH_OK
        && non_empty(cfg_user)
    {
        u = cfg_user;
    }
    let host = (*l).host.as_bytes();
    let label = match glib::cstr(u).filter(|b| !b.is_empty()) {
        Some(user) => {
            let mut v = user.to_vec();
            v.push(b'@');
            v.extend_from_slice(host);
            glib::cstring(&v)
        }
        None => (*l).host.clone(),
    };
    if !cfg_user.is_null() {
        ssh_string_free_char(cfg_user);
    }
    label
}

unsafe fn advance_auth_after_methods(l: *mut SshLink, from: AuthStep) {
    let m = (*l).auth_methods;
    if from < AuthStep::Agent && (m & SSH_AUTH_METHOD_PUBLICKEY) != 0 && (*l).opt_try_agent {
        (*l).auth_step = AuthStep::Agent;
    } else if from < AuthStep::PubkeyNext && (m & SSH_AUTH_METHOD_PUBLICKEY) != 0 {
        build_key_candidates(l);
        if (*l).key_paths.as_ref().is_some_and(|k| !k.is_empty()) {
            (*l).auth_step = AuthStep::PubkeyNext;
        } else {
            advance_auth_after_methods(l, AuthStep::PubkeyNext);
        }
    } else if from < AuthStep::Kbdint && (m & SSH_AUTH_METHOD_INTERACTIVE) != 0 {
        (*l).auth_step = AuthStep::Kbdint;
    } else if from < AuthStep::PasswordAsk && (m & SSH_AUTH_METHOD_PASSWORD) != 0 {
        (*l).auth_step = AuthStep::PasswordAsk;
    } else {
        (*l).auth_step = AuthStep::Exhausted;
    }
}

unsafe fn take_printf(p: *mut c_char) -> CString {
    let s = CStr::from_ptr(p).to_owned();
    glib::g_free(p.cast());
    s
}

unsafe fn ask_kbdint_prompt(l: *mut SshLink) {
    let instruction = ssh_userauth_kbdint_getinstruction((*l).session_ptr());
    let mut echo: c_char = 0;
    let p = ssh_userauth_kbdint_getprompt((*l).session_ptr(), (*l).kbdint_idx as c_uint, &mut echo);
    let text = if (*l).kbdint_idx == 0 && non_empty(instruction) {
        take_printf(g_strdup_printf(c"%s\n%s".as_ptr(), instruction, if p.is_null() { c"".as_ptr() } else { p }))
    } else if p.is_null() {
        glib::cstring(tr("Verification code:").as_bytes())
    } else {
        CStr::from_ptr(p).to_owned()
    };
    send_ask(l, ASK_SECRET, AskStage::Kbdint, text.as_ptr());
}

/// The path of the key being tried
unsafe fn cur_key_path(l: *mut SshLink) -> *const c_char {
    (*l).key_paths.as_ref().map_or(std::ptr::null(), |k| k[(*l).key_idx].as_ptr())
}

/// Call `f`, a libssh function giving a key through its out parameter, and
/// keep that key in `slot` (left as it is when `f` gives none): its return code
unsafe fn import_key(slot: &mut Option<Key>, f: impl FnOnce(&mut *mut c_void) -> c_int) -> c_int {
    let (rc, key) = Key::from_out(f);
    if key.is_some() {
        *slot = key;
    }
    rc
}

/// The pointer of an optional key, NULL for None
fn key_ptr(key: &Option<Key>) -> *mut c_void {
    key.as_ref().map_or(null_mut(), Key::as_ptr)
}

unsafe fn auth_prepare_next_key(l: *mut SshLink) {
    (*l).cur_pubkey = None;
    (*l).cur_privkey = None;
    (*l).pass_tries = 0;
    if (*l).key_paths.as_ref().is_none_or(|k| (*l).key_idx >= k.len()) {
        advance_auth_after_methods(l, AuthStep::PubkeyNext);
        return;
    }
    let path = cur_key_path(l);
    let mut pub_path = CStr::from_ptr(path).to_bytes().to_vec();
    pub_path.extend_from_slice(b".pub");
    let pub_path = glib::cstring(&pub_path);
    if import_key(&mut (*l).cur_pubkey, |out| ssh_pki_import_pubkey_file(pub_path.as_ptr(), out)) == SSH_OK {
        (*l).auth_step = AuthStep::PubkeyTry;
        return;
    }
    if import_key(&mut (*l).cur_privkey, |out| {
        ssh_pki_import_privkey_file(path, c"".as_ptr(), std::ptr::null(), null_mut(), out)
    }) == SSH_OK
    {
        let privkey = key_ptr(&(*l).cur_privkey);
        (*l).auth_step =
            if import_key(&mut (*l).cur_pubkey, |out| ssh_pki_export_privkey_to_pubkey(privkey, out)) == SSH_OK {
                AuthStep::PubkeyTry
            } else {
                AuthStep::PubkeySign
            };
    } else {
        (*l).auth_step = AuthStep::PubkeyLoad;
    }
}

/// g_strstrip(): without the ASCII spaces at both ends
fn ascii_strip(b: &[u8]) -> &[u8] {
    let sp = |c: &u8| matches!(c, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r');
    let start = b.iter().position(|c| !sp(c)).unwrap_or(b.len());
    let end = b.iter().rposition(|c| !sp(c)).map_or(start, |e| e + 1);
    &b[start..end.max(start)]
}

unsafe fn send_banner(l: *mut SshLink) {
    let banner = ssh_get_issue_banner((*l).session_ptr());
    if banner.is_null() {
        return;
    }
    let text = ascii_strip(CStr::from_ptr(banner).to_bytes());
    if !text.is_empty() {
        send_notice(l, glib::cstring(text).as_ptr());
    }
    ssh_string_free_char(banner);
}

/// The authentication state machine: runs until it waits (the socket, a
/// prompt) or ends (ready, failed)
pub(crate) unsafe fn drive_auth(l: *mut SshLink) {
    while (*l).state == LinkState::Auth {
        let s = (*l).session_ptr();
        match (*l).auth_step {
            AuthStep::None => {
                let rc = ssh_userauth_none(s, std::ptr::null());
                if rc == SSH_AUTH_AGAIN {
                    update_socket_watch(l);
                    return;
                }
                if rc == SSH_AUTH_SUCCESS {
                    enter_ready(l);
                    return;
                }
                if rc == SSH_AUTH_ERROR {
                    link_fail_session(l, &tr("SSH authentication failed"));
                    return;
                }
                send_banner(l);
                (*l).auth_methods = ssh_userauth_list(s, std::ptr::null());
                advance_auth_after_methods(l, AuthStep::None);
            }

            AuthStep::Agent => {
                let rc = ssh_userauth_agent(s, std::ptr::null());
                if rc == SSH_AUTH_AGAIN {
                    update_socket_watch(l);
                    return;
                }
                if rc == SSH_AUTH_SUCCESS {
                    enter_ready(l);
                    return;
                }
                if rc == SSH_AUTH_ERROR && ssh_is_connected(s) == 0 {
                    link_fail_session(l, &tr("SSH authentication failed"));
                    return;
                }
                if rc == SSH_AUTH_PARTIAL {
                    (*l).auth_methods = ssh_userauth_list(s, std::ptr::null());
                }
                advance_auth_after_methods(l, AuthStep::Agent);
            }

            AuthStep::PubkeyNext => auth_prepare_next_key(l),

            AuthStep::PubkeyTry => {
                let rc = ssh_userauth_try_publickey(s, std::ptr::null(), key_ptr(&(*l).cur_pubkey));
                if rc == SSH_AUTH_AGAIN {
                    update_socket_watch(l);
                    return;
                }
                if rc == SSH_AUTH_SUCCESS {
                    (*l).auth_step =
                        if (*l).cur_privkey.is_none() { AuthStep::PubkeyLoad } else { AuthStep::PubkeySign };
                } else if rc == SSH_AUTH_ERROR {
                    link_fail_session(l, &tr("SSH public-key authentication failed"));
                    return;
                } else {
                    (*l).key_idx += 1;
                    (*l).auth_step = AuthStep::PubkeyNext;
                }
            }

            AuthStep::PubkeyLoad => {
                let path = cur_key_path(l);
                if (*l).pass_tries == 0
                    && import_key(&mut (*l).cur_privkey, |out| {
                        ssh_pki_import_privkey_file(path, c"".as_ptr(), std::ptr::null(), null_mut(), out)
                    }) == SSH_OK
                {
                    (*l).auth_step = AuthStep::PubkeySign;
                    continue;
                }
                if (*l).pass_tries >= MAX_PASSPHRASE_TRIES || (*l).ask_func.is_none() {
                    (*l).key_idx += 1;
                    (*l).auth_step = AuthStep::PubkeyNext;
                    continue;
                }
                let prompt = take_printf(g_strdup_printf(
                    glib::cstring(tr("Enter passphrase for key '%s':").as_bytes()).as_ptr(),
                    path,
                ));
                send_ask(l, ASK_SECRET, AskStage::Passphrase, prompt.as_ptr());
                return;
            }

            AuthStep::PubkeySign => {
                let rc = ssh_userauth_publickey(s, std::ptr::null(), key_ptr(&(*l).cur_privkey));
                if rc == SSH_AUTH_AGAIN {
                    update_socket_watch(l);
                    return;
                }
                (*l).cur_privkey = None;
                if rc == SSH_AUTH_SUCCESS {
                    enter_ready(l);
                    return;
                }
                if rc == SSH_AUTH_ERROR {
                    link_fail_session(l, &tr("SSH public-key authentication failed"));
                    return;
                }
                if rc == SSH_AUTH_PARTIAL {
                    (*l).auth_methods = ssh_userauth_list(s, std::ptr::null());
                    advance_auth_after_methods(l, AuthStep::PubkeyNext);
                } else {
                    (*l).key_idx += 1;
                    (*l).auth_step = AuthStep::PubkeyNext;
                }
            }

            AuthStep::Kbdint => {
                let rc = ssh_userauth_kbdint(s, std::ptr::null(), std::ptr::null());
                if rc == SSH_AUTH_AGAIN {
                    update_socket_watch(l);
                    return;
                }
                if rc == SSH_AUTH_SUCCESS {
                    enter_ready(l);
                    return;
                }
                if rc == SSH_AUTH_INFO {
                    let np = ssh_userauth_kbdint_getnprompts(s);
                    if np <= 0 {
                        let instr = ssh_userauth_kbdint_getinstruction(s);
                        if non_empty(instr) {
                            send_notice(l, instr);
                        }
                        continue;
                    }
                    if (*l).ask_func.is_none() {
                        link_fail(l, glib::cstring(tr("Authentication cancelled.").as_bytes()).as_ptr());
                        return;
                    }
                    (*l).kbdint_n = np;
                    (*l).kbdint_idx = 0;
                    ask_kbdint_prompt(l);
                    return;
                }
                if rc == SSH_AUTH_ERROR {
                    link_fail_session(l, &tr("SSH authentication failed"));
                    return;
                }
                if rc == SSH_AUTH_PARTIAL {
                    (*l).auth_methods = ssh_userauth_list(s, std::ptr::null());
                }
                advance_auth_after_methods(l, AuthStep::Kbdint);
            }

            AuthStep::PasswordAsk => {
                if (*l).pw_tries >= MAX_PASSWORD_TRIES {
                    link_fail(l, glib::cstring(tr("Permission denied.").as_bytes()).as_ptr());
                    return;
                }
                if (*l).ask_func.is_none() {
                    link_fail(l, glib::cstring(tr("Permission denied (password required).").as_bytes()).as_ptr());
                    return;
                }
                let label = prompt_target_label(l);
                let prompt = if (*l).pw_tries > 0 {
                    take_printf(g_strdup_printf(
                        glib::cstring(tr("Permission denied, please try again.\n%s's password:").as_bytes()).as_ptr(),
                        label.as_ptr(),
                    ))
                } else {
                    take_printf(g_strdup_printf(
                        glib::cstring(tr("%s's password:").as_bytes()).as_ptr(),
                        label.as_ptr(),
                    ))
                };
                send_ask(l, ASK_SECRET, AskStage::Password, prompt.as_ptr());
                return;
            }

            AuthStep::PasswordSend => {
                let secret = (*l).pending_secret.as_ref().map_or(std::ptr::null(), Secret::as_ptr);
                let rc = ssh_userauth_password(s, std::ptr::null(), secret);
                if rc == SSH_AUTH_AGAIN {
                    update_socket_watch(l);
                    return;
                }
                (*l).pending_secret = None;
                if rc == SSH_AUTH_SUCCESS {
                    enter_ready(l);
                    return;
                }
                if rc == SSH_AUTH_ERROR {
                    link_fail_session(l, &tr("SSH authentication failed"));
                    return;
                }
                (*l).pw_tries += 1;
                if rc == SSH_AUTH_PARTIAL {
                    (*l).auth_methods = ssh_userauth_list(s, std::ptr::null());
                    advance_auth_after_methods(l, AuthStep::None);
                } else {
                    (*l).auth_step = AuthStep::PasswordAsk;
                }
            }

            AuthStep::Exhausted => {
                link_fail(l, glib::cstring(tr("Permission denied.").as_bytes()).as_ptr());
                return;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Host key check & connect state machine
// ---------------------------------------------------------------------------

unsafe fn ensure_known_hosts_dir(l: *mut SshLink) {
    let path = match (*l).opt_known_hosts.as_ref().filter(|s| !s.as_bytes().is_empty()) {
        Some(p) => glib::strdup(p.as_bytes()),
        None => g_build_filename(
            glib::g_get_home_dir(),
            c".ssh".as_ptr(),
            c"known_hosts".as_ptr(),
            std::ptr::null::<c_char>(),
        ),
    };
    let dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0o700);
    glib::g_free(dir.cast());
    glib::g_free(path.cast());
}

unsafe fn start_auth(l: *mut SshLink) {
    (*l).state = LinkState::Auth;
    (*l).auth_step = AuthStep::None;
    drive_auth(l);
}

unsafe fn check_host_key(l: *mut SshLink) {
    (*l).state = LinkState::Hostkey;
    let known = ssh_session_is_known_server((*l).session_ptr());
    trace(&format!("connected; known host check={known}"));
    match known {
        SSH_KNOWN_HOSTS_OK => start_auth(l),
        SSH_KNOWN_HOSTS_UNKNOWN | SSH_KNOWN_HOSTS_NOT_FOUND => {
            let (rc, srv_key) = Key::from_out(|out| ssh_get_server_publickey((*l).session_ptr(), out));
            let mut hash: *mut u8 = null_mut();
            let mut hlen: usize = 0;
            if rc != SSH_OK
                || ssh_get_publickey_hash(key_ptr(&srv_key), SSH_PUBLICKEY_HASH_SHA256, &mut hash, &mut hlen) != 0
            {
                drop(srv_key);
                link_fail(l, glib::cstring(tr("Could not read the server's host key.").as_bytes()).as_ptr());
                return;
            }
            let fp = ssh_get_fingerprint_hash(SSH_PUBLICKEY_HASH_SHA256, hash, hlen);
            let ktype = ssh_key_type_to_char(ssh_key_type(key_ptr(&srv_key)));
            ssh_clean_pubkey_hash(&mut hash);
            drop(srv_key);

            if (*l).ask_func.is_none() {
                if !fp.is_null() {
                    ssh_string_free_char(fp);
                }
                link_fail(l, glib::cstring(tr("Host key verification failed.").as_bytes()).as_ptr());
                return;
            }
            let prompt = take_printf(g_strdup_printf(
                glib::cstring(tr("The authenticity of host '%s' can't be established.\n%s key fingerprint is %s.\nAre you sure you want to continue connecting?").as_bytes()).as_ptr(),
                (*l).host.as_ptr(),
                if ktype.is_null() { c"SSH".as_ptr() } else { ktype },
                if fp.is_null() { c"".as_ptr() } else { fp.cast_const() },
            ));
            if !fp.is_null() {
                ssh_string_free_char(fp);
            }
            send_ask(l, ASK_CONFIRM, AskStage::Hostkey, prompt.as_ptr());
        }
        SSH_KNOWN_HOSTS_CHANGED | SSH_KNOWN_HOSTS_OTHER => {
            link_fail(l, glib::cstring(tr("REMOTE HOST IDENTIFICATION HAS CHANGED! The host key for this server has changed; the connection was refused.").as_bytes()).as_ptr());
        }
        _ => link_fail_session(l, &tr("Host key verification failed.")),
    }
}

/// The answer to a prompt, on the link thread (ssh_link_reply())
pub(crate) unsafe extern "C" fn on_ask_replied_on_link(data: *mut c_void) -> Gboolean {
    let ask = data.cast::<SshLinkAsk>();
    let (l, seq) = ask_parts(ask);
    if (*l).state != LinkState::WaitAsk || seq != (*l).ask_seq {
        return 0;
    }
    let stage = (*l).ask_stage;
    (*l).ask_stage = AskStage::None;
    let answer = (*ask).answer.take();

    match stage {
        AskStage::Hostkey => {
            if answer.is_none() {
                link_fail(l, glib::cstring(tr("Host key verification failed.").as_bytes()).as_ptr());
                return 0;
            }
            drop(answer);
            ensure_known_hosts_dir(l);
            if ssh_session_update_known_hosts((*l).session_ptr()) != SSH_OK {
                link_fail_session(l, &tr("Could not save the host key to known_hosts."));
                return 0;
            }
            start_auth(l);
        }
        AskStage::Passphrase => {
            match answer {
                None => {
                    (*l).key_idx += 1;
                    (*l).auth_step = AuthStep::PubkeyNext;
                }
                Some(a) => {
                    let rc = import_key(&mut (*l).cur_privkey, |out| {
                        ssh_pki_import_privkey_file(cur_key_path(l), a.as_ptr(), std::ptr::null(), null_mut(), out)
                    });
                    drop(a);
                    (*l).pass_tries += 1;
                    (*l).auth_step = if rc == SSH_OK { AuthStep::PubkeySign } else { AuthStep::PubkeyLoad };
                }
            }
            (*l).state = LinkState::Auth;
            drive_auth(l);
        }
        AskStage::Kbdint => {
            let Some(a) = answer else {
                link_fail(l, glib::cstring(tr("Authentication cancelled.").as_bytes()).as_ptr());
                return 0;
            };
            ssh_userauth_kbdint_setanswer((*l).session_ptr(), (*l).kbdint_idx as c_uint, a.as_ptr());
            drop(a);
            (*l).kbdint_idx += 1;
            if (*l).kbdint_idx < (*l).kbdint_n {
                ask_kbdint_prompt(l);
            } else {
                (*l).state = LinkState::Auth;
                (*l).auth_step = AuthStep::Kbdint;
                drive_auth(l);
            }
        }
        AskStage::Password => {
            let Some(a) = answer else {
                if (*l).pw_tries > 0 {
                    link_fail(l, glib::cstring(tr("Permission denied.").as_bytes()).as_ptr());
                } else {
                    link_fail(l, glib::cstring(tr("Authentication cancelled.").as_bytes()).as_ptr());
                }
                return 0;
            };
            (*l).pending_secret = Some(a);
            (*l).state = LinkState::Auth;
            (*l).auth_step = AuthStep::PasswordSend;
            drive_auth(l);
        }
        AskStage::None => drop(answer),
    }
    0
}

static CONNECT_CALLS: AtomicU32 = AtomicU32::new(0);

pub(crate) unsafe fn drive_connect(l: *mut SshLink) {
    if (*l).state != LinkState::Connecting || (*l).session.is_none() {
        return;
    }
    let rc = ssh_connect((*l).session_ptr());
    if rc != SSH_AGAIN || ssh_trace_sample(&CONNECT_CALLS) {
        trace(&format!("ssh_connect rc={rc}"));
    }
    if rc == SSH_AGAIN {
        update_socket_watch(l);
        return;
    }
    (*l).connect_timer = None;
    (*l).retry_timer = None;
    if rc != SSH_OK {
        link_fail_session(l, &tr("Could not connect to the remote machine."));
        return;
    }
    update_socket_watch(l);
    check_host_key(l);
}

unsafe extern "C" fn on_connect_timeout(data: *mut c_void) -> Gboolean {
    let l = data.cast::<SshLink>();
    if (*l).state == LinkState::Connecting {
        link_fail(l, glib::cstring(tr("Timed out while connecting to the remote machine.").as_bytes()).as_ptr());
    }
    0
}

pub(crate) unsafe extern "C" fn on_retry_timer(data: *mut c_void) -> Gboolean {
    let l = data.cast::<SshLink>();
    (*l).retry_timer = None;
    if (*l).state == LinkState::Connecting {
        drive_connect(l);
    }
    0
}

unsafe fn set_option<T>(s: *mut c_void, kind: c_int, value: *const T) {
    ssh_options_set(s, kind, value.cast());
}

/// The first call on the link thread: the session, its options, connecting
pub(crate) unsafe extern "C" fn on_start_on_link(data: *mut c_void) -> Gboolean {
    let l = data.cast::<SshLink>();
    if is_closing(l) {
        stop_before_start(l);
        return 0;
    }
    let Some(session) = Session::from_raw(ssh_new()) else {
        link_fail(l, glib::cstring(tr("Could not initialise libssh session.").as_bytes()).as_ptr());
        return 0;
    };
    let s = session.as_ptr();
    (*l).session = Some(session);

    let no: c_int = 0;
    let yes: c_int = 1;
    let timeout: c_long = (CONNECT_TIMEOUT_MS / 1000) as c_long;
    set_option(s, SSH_OPTIONS_HOST, (*l).host.as_ptr());
    set_option(s, SSH_OPTIONS_PROCESS_CONFIG, &no);

    match (*l).opt_config_file.as_ref() {
        None => {
            ssh_options_parse_config(s, std::ptr::null());
        }
        Some(c) if !c.as_bytes().is_empty() => {
            ssh_options_parse_config(s, c.as_ptr());
        }
        Some(_) => {}
    }

    if let Some(u) = (*l).user.as_ref().filter(|u| !u.as_bytes().is_empty()) {
        set_option(s, SSH_OPTIONS_USER, u.as_ptr());
    }
    if (*l).port > 0 && (*l).port != 22 {
        let p = (*l).port as c_uint;
        set_option(s, SSH_OPTIONS_PORT, &p);
    }
    if let Some(id) = (*l).identity_file.as_ref().filter(|s| !s.as_bytes().is_empty()) {
        let exp = expand_tilde(id);
        set_option(s, SSH_OPTIONS_IDENTITY, exp.as_ptr());
    }
    if let Some(kh) = (*l).opt_known_hosts.as_ref() {
        set_option(s, SSH_OPTIONS_KNOWNHOSTS, kh.as_ptr());
        set_option(s, SSH_OPTIONS_GLOBAL_KNOWNHOSTS, c"/dev/null".as_ptr());
    }
    set_option(s, SSH_OPTIONS_TIMEOUT, &timeout);
    set_option(s, SSH_OPTIONS_NODELAY, &yes);
    ssh_trace_session(s);

    (*l).sc = Counter::default();
    (*l).rc = Counter::default();
    ssh_set_counters(s, &mut (*l).sc, &mut (*l).rc);
    ssh_set_blocking(s, 0);

    (*l).connect_timer = add_timer(l, CONNECT_TIMEOUT_MS, on_connect_timeout);
    (*l).state = LinkState::Connecting;
    drive_connect(l);
    0
}

#[cfg(test)]
mod tests {
    use super::ascii_strip;

    #[test]
    fn strip_like_g_strstrip() {
        assert_eq!(ascii_strip(b"  hi there \r\n"), b"hi there");
        assert_eq!(ascii_strip(b" \t\x0b\x0c "), b"");
        assert_eq!(ascii_strip(b""), b"");
        assert_eq!(ascii_strip(b"x"), b"x");
    }
}
