//! ssh_link.rs on the thread of the link: connecting, the host key check and
//! the non-blocking authentication (agent, keys, keyboard-interactive,
//! password), with the prompts it asks.

use super::super::ssh_lib::{
    Auth, KnownHost, Step, AUTH_METHOD_INTERACTIVE, AUTH_METHOD_PASSWORD, AUTH_METHOD_PUBLICKEY,
};
use super::super::ssh_trace::ssh_trace_session;
use super::*;
use crate::glib::{build_filename, cstring, path_bytes, path_from_bytes, printf_strs, strip};

const MAX_PASSWORD_TRIES: u32 = 3;
const MAX_PASSPHRASE_TRIES: u32 = 3;

/// The authentication steps, in the order they are tried
#[derive(Clone, Copy, Default, PartialEq, PartialOrd)]
enum AuthStep {
    #[default]
    None,
    Agent,
    KeyNext,
    KeyOffer,
    KeyLoad,
    KeySign,
    Interactive,
    PasswordAsk,
    PasswordSend,
    Exhausted,
}

/// What the question in flight is about
#[derive(Clone, Copy, Default, PartialEq)]
enum AskStage {
    #[default]
    None,
    HostKey,
    Passphrase,
    Interactive,
    Password,
}

/// Where the login stands
#[derive(Default)]
pub(super) struct Login {
    step: AuthStep,
    methods: c_int,
    asked: AskStage,
    key_paths: Vec<CString>,
    key: usize, // in key_paths
    public_key: Option<Key>,
    private_key: Option<Key>,
    passphrase_tries: u32,
    question: c_int,
    questions: c_int,
    password_tries: u32,
    password: Option<Secret>,
}

impl Login {
    /// Free the keys and secrets
    pub(super) fn forget_keys(&mut self) {
        self.key_paths.clear();
        self.public_key = None;
        self.private_key = None;
        self.password = None;
    }

    /// Try the next method of the server after `from`
    fn next_method(&mut self, from: AuthStep, try_agent: bool, key_candidates: impl FnOnce() -> Vec<CString>) {
        let has = |method| self.methods & method != 0;
        if from < AuthStep::Agent && has(AUTH_METHOD_PUBLICKEY) && try_agent {
            self.step = AuthStep::Agent;
            return;
        }
        if from < AuthStep::KeyNext && has(AUTH_METHOD_PUBLICKEY) {
            self.key = 0;
            self.key_paths = key_candidates();
            if !self.key_paths.is_empty() {
                self.step = AuthStep::KeyNext;
                return;
            }
        }
        let has = |method| self.methods & method != 0;
        self.step = if from < AuthStep::Interactive && has(AUTH_METHOD_INTERACTIVE) {
            AuthStep::Interactive
        } else if from < AuthStep::PasswordAsk && has(AUTH_METHOD_PASSWORD) {
            AuthStep::PasswordAsk
        } else {
            AuthStep::Exhausted
        };
    }

    fn next_key(&mut self) {
        self.key += 1;
        self.step = AuthStep::KeyNext;
    }
}

fn home() -> Vec<u8> {
    path_bytes(&glib::home_dir()).into_owned()
}

/// `path` with a leading "~" or "~/" as the home folder
fn expand_tilde(path: &CStr) -> CString {
    match path.to_bytes() {
        [b'~', rest @ ..] if rest.is_empty() || rest[0] == b'/' => cstring(&[&home(), rest].concat()),
        _ => path.to_owned(),
    }
}

/// The key files to try: the machine's, then those of ~/.ssh
fn key_candidates(identity: Option<&CStr>, defaults: bool) -> Vec<CString> {
    let mut files: Vec<CString> = identity.map(expand_tilde).into_iter().collect();
    if defaults {
        let ssh = build_filename(&home(), b".ssh");
        files.extend(["id_ed25519", "id_ecdsa", "id_rsa"].map(|name| cstring(&build_filename(&ssh, name.as_bytes()))));
    }
    let mut list: Vec<CString> = Vec::new();
    for f in files {
        if path_from_bytes(f.to_bytes()).is_file() && !list.contains(&f) {
            list.push(f);
        }
    }
    list
}

impl LinkThread {
    fn next_method(&mut self, from: AuthStep) {
        let (identity, defaults) = (self.target.identity_file(), self.try_default_keys);
        self.login.next_method(from, self.try_agent, || key_candidates(identity, defaults));
    }

    /// The methods left once one was accepted and another is needed
    fn reload_methods(&mut self) {
        self.login.methods = self.session.as_ref().map_or(0, Session::auth_methods);
    }

    /// "user@host" for the password prompt (the user of ~/.ssh/config when
    /// the target names none)
    fn prompt_target(&self) -> Vec<u8> {
        let user = match self.target.user() {
            b"" => self.session.as_ref().and_then(Session::user).unwrap_or_default(),
            user => user.to_vec(),
        };
        if user.is_empty() {
            self.target.host().to_vec()
        } else {
            [&user[..], b"@", self.target.host()].concat()
        }
    }

    fn ask_for(&mut self, stage: AskStage, kind: AskKind, text: &[u8]) {
        self.login.asked = stage;
        self.send_ask(kind, text);
    }

    fn ask_question(&mut self) {
        let Some(session) = &self.session else { return };
        let question = session.question(self.login.question);
        let text = match session.instruction().filter(|_| self.login.question == 0) {
            Some(instruction) => [&instruction, &b"\n"[..], &question.unwrap_or_default()].concat(),
            None => question.unwrap_or_else(|| tr("Verification code:").into_bytes()),
        };
        // The machine wrote the text: say so, for it may ask for anything
        let from = crate::glib::printf_s(&tr("%s asks:"), &self.prompt_target());
        self.ask_for(AskStage::Interactive, AskKind::Secret, &[&from[..], b"\n", &text].concat());
    }

    /// The next key file: offered with its public part, else once loaded
    fn prepare_next_key(&mut self) {
        let login = &mut self.login;
        login.public_key = None;
        login.private_key = None;
        login.passphrase_tries = 0;
        let Some(path) = login.key_paths.get(login.key) else {
            self.next_method(AuthStep::KeyNext);
            return;
        };
        login.public_key = Key::read_public(&cstring(&[path.to_bytes(), b".pub"].concat()));
        if login.public_key.is_none() {
            login.private_key = Key::read_private(path, None);
            login.public_key = login.private_key.as_ref().and_then(Key::to_public);
        }
        login.step = if login.public_key.is_some() {
            AuthStep::KeyOffer
        } else if login.private_key.is_some() {
            AuthStep::KeySign
        } else {
            AuthStep::KeyLoad
        };
    }

    fn login_failed(&mut self) {
        self.fail_session(&tr("SSH authentication failed"));
    }

    fn key_failed(&mut self) {
        self.fail_session(&tr("SSH public-key authentication failed"));
    }

    /// The authentication state machine: runs until it waits (the socket, a
    /// prompt) or ends (ready, failed)
    pub(super) fn drive_auth(&mut self) {
        while self.state == LinkState::Auth {
            let Some(session) = &self.session else { return };
            let login = &mut self.login;
            let answer = match login.step {
                AuthStep::None => session.auth_none(),
                AuthStep::Agent => session.auth_agent(),
                AuthStep::KeyNext => {
                    self.prepare_next_key();
                    continue;
                }
                AuthStep::KeyOffer => login.public_key.as_ref().map_or(Auth::Denied, |k| session.auth_offer_key(k)),
                AuthStep::KeyLoad => {
                    self.load_key();
                    continue;
                }
                AuthStep::KeySign => login.private_key.as_ref().map_or(Auth::Denied, |k| session.auth_key(k)),
                AuthStep::Interactive => session.auth_interactive(),
                AuthStep::PasswordAsk => {
                    self.ask_password();
                    continue;
                }
                AuthStep::PasswordSend => login.password.as_ref().map_or(Auth::Denied, |p| session.auth_password(p)),
                AuthStep::Exhausted => {
                    self.fail(&tr("Permission denied."));
                    return;
                }
            };
            if answer == Auth::Again {
                self.update_watch();
                return;
            }
            let step = login.step;
            if answer == Auth::Success && step != AuthStep::KeyOffer {
                self.enter_ready();
                return;
            }
            self.auth_answered(step, answer);
        }
    }

    /// The server's answer to a step, other than Again and a login
    fn auth_answered(&mut self, step: AuthStep, answer: Auth) {
        match step {
            AuthStep::None => {
                if answer == Auth::Error {
                    return self.login_failed();
                }
                let banner = self.session.as_ref().and_then(Session::banner);
                self.notice(strip(&banner.unwrap_or_default()));
                self.reload_methods();
                self.next_method(AuthStep::None);
            }
            AuthStep::Agent => {
                // an agent that fails is not the end, unless the server left
                if answer == Auth::Error && !self.session.as_ref().is_some_and(Session::is_connected) {
                    return self.login_failed();
                }
                if answer == Auth::Partial {
                    self.reload_methods();
                }
                self.next_method(AuthStep::Agent);
            }
            AuthStep::KeyOffer => match answer {
                Auth::Success => {
                    self.login.step =
                        if self.login.private_key.is_none() { AuthStep::KeyLoad } else { AuthStep::KeySign };
                }
                Auth::Error => self.key_failed(),
                _ => self.login.next_key(),
            },
            AuthStep::KeySign => {
                self.login.private_key = None;
                match answer {
                    Auth::Error => self.key_failed(),
                    Auth::Partial => {
                        self.reload_methods();
                        self.next_method(AuthStep::KeyNext);
                    }
                    _ => self.login.next_key(),
                }
            }
            AuthStep::Interactive => match answer {
                Auth::Info => self.interactive_info(),
                Auth::Error => self.login_failed(),
                _ => {
                    if answer == Auth::Partial {
                        self.reload_methods();
                    }
                    self.next_method(AuthStep::Interactive);
                }
            },
            _ => {
                // the password was sent
                self.login.password = None;
                if answer == Auth::Error {
                    return self.login_failed();
                }
                self.login.password_tries += 1;
                if answer == Auth::Partial {
                    self.reload_methods();
                    self.next_method(AuthStep::None);
                } else {
                    self.login.step = AuthStep::PasswordAsk;
                }
            }
        }
    }

    /// Load the private key, asking its passphrase when it has one
    fn load_key(&mut self) {
        let login = &mut self.login;
        let path = login.key_paths.get(login.key).cloned().unwrap_or_default();
        if login.passphrase_tries == 0 {
            login.private_key = Key::read_private(&path, None);
            if login.private_key.is_some() {
                login.step = AuthStep::KeySign;
                return;
            }
        }
        if login.passphrase_tries >= MAX_PASSPHRASE_TRIES || self.ask.is_none() {
            login.next_key();
            return;
        }
        let prompt = printf_strs(&tr("Enter passphrase for key '%s':"), &[path.to_bytes()]);
        self.ask_for(AskStage::Passphrase, AskKind::Secret, &prompt);
    }

    /// The server asks questions (or only says something)
    fn interactive_info(&mut self) {
        let Some(session) = &self.session else { return };
        let count = session.question_count();
        if count <= 0 {
            if let Some(text) = session.instruction() {
                self.notice(&text);
            }
            return; // go on
        }
        if self.ask.is_none() {
            self.fail(&tr("Authentication cancelled."));
            return;
        }
        self.login.questions = count;
        self.login.question = 0;
        self.ask_question();
    }

    fn ask_password(&mut self) {
        if self.login.password_tries >= MAX_PASSWORD_TRIES {
            self.fail(&tr("Permission denied."));
            return;
        }
        if self.ask.is_none() {
            self.fail(&tr("Permission denied (password required)."));
            return;
        }
        let format = if self.login.password_tries > 0 {
            tr("Permission denied, please try again.\n%s's password:")
        } else {
            tr("%s's password:")
        };
        let prompt = printf_strs(&format, &[&self.prompt_target()]);
        self.ask_for(AskStage::Password, AskKind::Secret, &prompt);
    }

    // --- The host key

    fn start_auth(&mut self) {
        self.state = LinkState::Auth;
        self.login.step = AuthStep::None;
        self.drive_auth();
    }

    fn check_host_key(&mut self) {
        self.state = LinkState::HostKey;
        let Some(session) = &self.session else { return };
        let known = session.known_host();
        trace(&format!("connected; known host check={known:?}"));
        match known {
            KnownHost::Known => self.start_auth(),
            KnownHost::Unknown => {
                let Some((kind, fingerprint)) = session.host_key() else {
                    self.fail(&tr("Could not read the server's host key."));
                    return;
                };
                if self.ask.is_none() {
                    self.fail(&tr("Host key verification failed."));
                    return;
                }
                let prompt = printf_strs(
                    &tr("The authenticity of host '%s' can't be established.\n%s key fingerprint is %s.\nAre you sure you want to continue connecting?"),
                    &[self.target.host(), &kind, &fingerprint],
                );
                self.ask_for(AskStage::HostKey, AskKind::Confirm, &prompt);
            }
            KnownHost::Changed => {
                self.fail(&tr("REMOTE HOST IDENTIFICATION HAS CHANGED! The host key for this server has changed; the connection was refused."));
            }
            KnownHost::Error => self.fail_session(&tr("Host key verification failed.")),
        }
    }

    /// The folder of known_hosts, private when it is made here
    fn make_known_hosts_dir(&self) {
        let path = match self.known_hosts.as_ref().filter(|p| !p.is_empty()) {
            Some(p) => p.to_bytes().to_vec(),
            None => build_filename(&build_filename(&home(), b".ssh"), b"known_hosts"),
        };
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        let _ = builder.create(path_from_bytes(&crate::glib::dirname(&path))); // saving then says why
    }

    /// The answer to the question in flight (None: refused)
    pub(super) fn answered(&mut self, answer: Option<Secret>) {
        match std::mem::take(&mut self.login.asked) {
            AskStage::None => {}
            AskStage::HostKey => {
                if answer.is_none() {
                    self.fail(&tr("Host key verification failed."));
                    return;
                }
                self.make_known_hosts_dir();
                if !self.session.as_ref().is_some_and(Session::save_host_key) {
                    self.fail_session(&tr("Could not save the host key to known_hosts."));
                    return;
                }
                self.start_auth();
            }
            AskStage::Passphrase => {
                let login = &mut self.login;
                match answer {
                    None => login.next_key(),
                    Some(passphrase) => {
                        login.private_key =
                            login.key_paths.get(login.key).and_then(|path| Key::read_private(path, Some(&passphrase)));
                        login.passphrase_tries += 1;
                        login.step = if login.private_key.is_some() { AuthStep::KeySign } else { AuthStep::KeyLoad };
                    }
                }
                self.state = LinkState::Auth;
                self.drive_auth();
            }
            AskStage::Interactive => {
                let Some(answer) = answer else {
                    self.fail(&tr("Authentication cancelled."));
                    return;
                };
                if let Some(session) = &self.session {
                    session.answer_question(self.login.question, &answer);
                }
                drop(answer);
                self.login.question += 1;
                if self.login.question < self.login.questions {
                    self.ask_question();
                } else {
                    self.state = LinkState::Auth;
                    self.login.step = AuthStep::Interactive;
                    self.drive_auth();
                }
            }
            AskStage::Password => {
                if answer.is_none() {
                    let refused = self.login.password_tries > 0;
                    self.fail(&if refused { tr("Permission denied.") } else { tr("Authentication cancelled.") });
                    return;
                }
                self.login.password = answer;
                self.state = LinkState::Auth;
                self.login.step = AuthStep::PasswordSend;
                self.drive_auth();
            }
        }
    }

    // --- Connecting

    pub(super) fn drive_connect(&mut self) {
        let Some(session) = self.session.as_ref().filter(|_| self.state == LinkState::Connecting) else { return };
        static CALLS: AtomicU32 = AtomicU32::new(0);
        let step = session.connect();
        if step != Step::Again || ssh_trace_sample(&CALLS) {
            trace(&format!("ssh_connect {step:?}"));
        }
        if step == Step::Again {
            self.update_watch();
            return;
        }
        self.connect_timer = None;
        self.retry_timer = None;
        if step == Step::Failed {
            self.fail_session(&tr("Could not connect to the remote machine."));
            return;
        }
        self.update_watch();
        self.check_host_key();
    }

    /// The session, its options, then connecting
    pub(super) fn start(&mut self) {
        if self.shared.is_closing() {
            self.done = true;
            return;
        }
        let Some(session) = Session::new() else {
            self.fail(&tr("Could not initialise libssh session."));
            return;
        };
        session.set_host(&cstring(self.target.host()));
        match &self.config_file {
            None => session.read_config(None),
            Some(file) if !file.is_empty() => session.read_config(Some(file)),
            Some(_) => {}
        }
        if let Some(user) = self.target.user_c() {
            session.set_user(user);
        }
        if self.target.real_port() != 22 {
            session.set_port(self.target.real_port() as c_uint);
        }
        if let Some(identity) = self.target.identity_file() {
            session.set_identity(&expand_tilde(identity));
        }
        if let Some(file) = &self.known_hosts {
            session.set_known_hosts(file);
        }
        session.set_timeout(CONNECT_TIMEOUT_MS / 1000);
        session.set_nodelay();
        ssh_trace_session(&session);
        self.session = Some(session);
        self.connect_timer =
            Some(self.timer(Duration::from_millis(CONNECT_TIMEOUT_MS.into()), false, || Event::ConnectTimeout));
        self.drive_connect();
    }
}
