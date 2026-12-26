//! The consoles of Dunnet (games/dunnet.rs): the Unix shell, FTP and
//! rlogin of the VAX 'pokey', and the DOS prompt of the museum PC.

#![forbid(unsafe_code)]

use super::world::*;
use super::{after_space, cat, lower, strip, text, DunnetState};

// ---- Unix shell, FTP and rlogin on the VAX 'pokey' ----

pub(super) fn handle_unix_login(d: &mut DunnetState, line: &[u8]) -> Vec<u8> {
    let trimmed = strip(line);
    if !trimmed.is_empty() {
        d.unix_user = Some(trimmed.to_vec());
        d.mode = Mode::UnixPass;
    }
    Vec::new()
}

pub(super) fn handle_unix_pass(d: &mut DunnetState, line: &[u8]) -> Vec<u8> {
    let ok = d.unix_user.as_deref() == Some(b"toukmond") && lower(line) == b"robert";
    if !ok {
        d.mode = Mode::UnixLogin;
        return text("\nLogin incorrect");
    }
    d.mode = Mode::UnixShell;
    text(concat!(
        "\nWelcome to Unix\n",
        "Please clean up your directories! The filesystem is getting full.\n",
        "Our tcp/ip link to gamma is a little flaky, but seems to work.\n",
        "The current version of ftp can only send files from the current\n",
        "directory, and deletes them after they are sent! Be careful.\n\n",
        "Note: Restricted bourne shell in use."
    ))
}

fn find_unix_file_obj(d: &DunnetState, filename: &[u8]) -> Option<usize> {
    (0..OBJ_COUNT).find(|&i| d.carried(i) && OBJECTS[i].unix_file.is_some_and(|f| f.as_bytes() == filename))
}

fn unix_cd(d: &mut DunnetState, cmd: &[u8]) -> Vec<u8> {
    let arg = if cmd.len() == 2 { &b"/usr/toukmond"[..] } else { strip(&cmd[3..]) };
    if [&b"/"[..], b"/usr", b"/usr/toukmond", b"/etc", b"/bin"].contains(&arg) {
        d.unix_cwd = arg.to_vec();
        return Vec::new();
    }
    if arg == b".." {
        d.unix_cwd = if d.unix_cwd == b"/usr/toukmond" { b"/usr".to_vec() } else { b"/".to_vec() };
        return Vec::new();
    }
    cat(&[arg, b": bad directory"])
}

fn unix_ls(d: &DunnetState, cmd: &[u8]) -> Vec<u8> {
    let mut target = &d.unix_cwd[..];
    if cmd.starts_with(b"ls ") {
        let arg = strip(&cmd[3..]);
        if arg.first().is_some_and(|&c| c != b'-') {
            target = arg;
        }
    }
    match target {
        b"/" => return text("bin\netc\nrooms\nunix\nusr"),
        b"/usr" => return text("toukmond"),
        b"/etc" => return text("hosts\nmotd\npasswd"),
        b"/bin" => return text("cat\ncompress\necho\nftp\nls\npwd\nrm\nrlogin\nsh\nuncompress"),
        _ => {}
    }
    let mut list = Vec::new();
    if d.dungeon_c_exists {
        list.extend_from_slice(b"dungeon.c\n");
    }
    if d.ted_c_exists {
        list.extend_from_slice(b"ted.c\n");
    }
    if d.paper_exists {
        list.extend_from_slice(if d.paper_uncompressed { b"paper.o\n" } else { b"paper.o.Z\n" });
    }
    for i in 0..OBJ_COUNT {
        if let Some(f) = OBJECTS[i].unix_file.filter(|_| d.carried(i)) {
            list.extend_from_slice(f.as_bytes());
            list.push(b'\n');
        }
    }
    if list.last() == Some(&b'\n') {
        list.pop();
    }
    list
}

fn unix_cat(d: &DunnetState, arg: &[u8]) -> Vec<u8> {
    if arg == b"dungeon.c" && d.dungeon_c_exists {
        return text("/* dungeon.c - Ron Schnell, 1992 */\n#include \"dungeon.h\"\nint main() { init_rooms(); play_loop(); return 0; }");
    }
    if arg == b"ted.c" && d.ted_c_exists {
        return text("/* ted.c - text editor stub */\nvoid ted_main(void) { /* under construction */ }");
    }
    if arg == b"paper.o.Z" && d.paper_exists && !d.paper_uncompressed {
        return text("\x1f\x40#$%^&*!~`compressed binary data -- use uncompress");
    }
    if arg == b"paper.o" && d.paper_exists && d.paper_uncompressed {
        return text("Remember, the password to rlogin to gamma is 'worms'.\nAlso, the combination to the museum cabinet is 458.");
    }
    if arg == b"/etc/passwd" || arg == b"passwd" {
        return text("root:x:0:1:Super-User:/:/bin/sh\ntoukmond:x:204:20:Robert Toukmond:/usr/toukmond:/bin/rsh\nftp:x:500:500:Anonymous FTP:/usr/ftp:/bin/false");
    }
    if arg == b"/etc/hosts" || arg == b"hosts" {
        return text("127.0.0.1       localhost\n192.9.200.1     pokey\n192.9.200.2     gamma");
    }
    if find_unix_file_obj(d, arg).is_some() {
        return text("ELF/VAX object file (binary data)");
    }
    cat(&[b"cat: cannot open ", arg])
}

fn unix_rm(d: &mut DunnetState, arg: &[u8]) -> Vec<u8> {
    if let Some(obj) = find_unix_file_obj(d, arg) {
        d.obj_loc[obj] = LOC_NOWHERE;
    } else if arg == b"dungeon.c" && d.dungeon_c_exists {
        d.dungeon_c_exists = false;
    } else if arg == b"ted.c" && d.ted_c_exists {
        d.ted_c_exists = false;
    } else if (arg == b"paper.o" || arg == b"paper.o.Z") && d.paper_exists {
        d.paper_exists = false;
    } else {
        return cat(&[b"rm: ", arg, b" non-existent"]);
    }
    Vec::new()
}

pub(super) fn handle_unix_shell(d: &mut DunnetState, line: &[u8]) -> Vec<u8> {
    let cmd = strip(line);
    match cmd {
        b"" => return Vec::new(),
        b"exit" | b"logout" | b"quit" => {
            d.mode = Mode::Dungeon;
            return text("You step away from the console.");
        }
        b"pwd" => return d.unix_cwd.clone(),
        b"whoami" => return text("toukmond"),
        b"hostname" | b"uname" | b"uname -n" => return text("pokey"),
        b"id" => return text("uid=204(toukmond) gid=20(users)"),
        b"ps" => return text("  PID TTY      TIME COMMAND\n  102 console  0:01 -rsh\n  109 console  0:00 ps"),
        _ => {}
    }
    if let Some(rest) = cmd.strip_prefix(b"echo ") {
        return rest.to_vec();
    }
    if cmd == b"cd" || cmd.starts_with(b"cd ") {
        return unix_cd(d, cmd);
    }
    if cmd == b"ls" || cmd.starts_with(b"ls ") {
        return unix_ls(d, cmd);
    }
    if cmd.starts_with(b"uncompress ") || cmd.starts_with(b"gunzip ") {
        let arg = strip(after_space(cmd));
        if d.paper_exists && !d.paper_uncompressed && (arg == b"paper.o.Z" || arg == b"paper.o") {
            d.paper_uncompressed = true;
            return Vec::new();
        }
        return cat(&[arg, b": no such compressed file"]);
    }
    if let Some(rest) = cmd.strip_prefix(b"compress ") {
        let arg = strip(rest);
        if d.paper_exists && d.paper_uncompressed && arg == b"paper.o" {
            d.paper_uncompressed = false;
            return Vec::new();
        }
        return cat(&[arg, b": cannot compress"]);
    }
    if cmd.starts_with(b"cat ") || cmd.starts_with(b"more ") || cmd.starts_with(b"strings ") {
        return unix_cat(d, strip(after_space(cmd)));
    }
    if let Some(rest) = cmd.strip_prefix(b"rm ") {
        return unix_rm(d, strip(rest));
    }
    if cmd == b"ftp" || cmd.starts_with(b"ftp ") {
        let host = if cmd.len() == 3 { &b""[..] } else { strip(&cmd[4..]) };
        if host != b"gamma" {
            return text("ftp: usage: ftp gamma");
        }
        d.ftp_binary = false;
        d.mode = Mode::FtpUser;
        return text("Connected to gamma. FTP server ready.");
    }
    if cmd == b"rlogin" || cmd.starts_with(b"rlogin ") || cmd.starts_with(b"ssh ") || cmd.starts_with(b"telnet ") {
        let host = if cmd.contains(&b' ') { strip(after_space(cmd)) } else { &b""[..] };
        if host == b"pokey" {
            return text("You are already on pokey.");
        }
        if host != b"gamma" {
            return text("rlogin: unknown host (try: rlogin gamma)");
        }
        d.mode = Mode::RloginPass;
        return Vec::new();
    }
    if cmd == b"help" {
        return text("Available commands: ls, cat, uncompress, compress, pwd, cd, rm, ftp, rlogin, exit");
    }
    let first = cmd.split(|&c| c == b' ').next().unwrap_or_default();
    cat(&[b"rsh: ", first, b": not found"])
}

pub(super) fn handle_ftp_user(d: &mut DunnetState, line: &[u8]) -> Vec<u8> {
    let user = lower(line);
    d.ftp_anonymous = matches!(&user[..], b"anonymous" | b"ftp" | b"toukmond");
    d.mode = Mode::FtpPass;
    text(if d.ftp_anonymous { "Guest login ok, send ident as password." } else { "Password required." })
}

pub(super) fn handle_ftp_pass(d: &mut DunnetState) -> Vec<u8> {
    if !d.ftp_anonymous {
        d.mode = Mode::UnixShell;
        return text("\nLogin failed.");
    }
    d.mode = Mode::FtpCmd;
    text("\nGuest login ok, access restrictions apply.")
}

pub(super) fn handle_ftp_cmd(d: &mut DunnetState, line: &[u8]) -> Vec<u8> {
    let cmd = lower(line);
    match &cmd[..] {
        b"" => return Vec::new(),
        b"quit" | b"bye" | b"exit" => {
            d.mode = Mode::UnixShell;
            return text("221 Goodbye.");
        }
        b"binary" | b"type binary" | b"type i" => {
            d.ftp_binary = true;
            return text("200 Type set to I.");
        }
        b"ascii" | b"type ascii" | b"type a" => {
            d.ftp_binary = false;
            return text("200 Type set to A.");
        }
        b"help" | b"?" => {
            return text(
                "Commands may be abbreviated. Commands are:\nascii    binary   put      send     quit     help",
            )
        }
        _ => {}
    }
    if cmd.starts_with(b"send ") || cmd.starts_with(b"put ") {
        let file = strip(after_space(&cmd));
        if let Some(obj) = find_unix_file_obj(d, file) {
            if d.ftp_binary {
                d.obj_loc[obj] = RECEIVING_ROOM;
            } else {
                d.obj_loc[obj] = LOC_NOWHERE;
                d.obj_loc[OBJ_STRANGE] = RECEIVING_ROOM;
            }
            let mode: &[u8] = if d.ftp_binary { b"BINARY" } else { b"ASCII" };
            return cat(&[
                b"200 PORT command successful.\n150 Opening ",
                mode,
                b" mode data connection for ",
                file,
                b".\n226 Transfer complete.",
            ]);
        }
        if file == b"paper.o" && d.paper_exists && d.paper_uncompressed {
            d.paper_exists = false;
            d.obj_loc[OBJ_PAPER] = RECEIVING_ROOM;
            return text(
                "200 PORT command successful.\n150 Opening data connection for paper.o.\n226 Transfer complete.",
            );
        }
        return cat(&[file, b": No such file or directory."]);
    }
    text("?Invalid command (try: binary, send <file>, quit)")
}

pub(super) fn handle_rlogin_pass(d: &mut DunnetState, line: &[u8]) -> Vec<u8> {
    if lower(line) != b"worms" {
        d.mode = Mode::UnixShell;
        return text("\nLogin incorrect");
    }
    d.mode = Mode::Dungeon;
    // Items not sent via FTP do not travel through rlogin
    for loc in &mut d.obj_loc {
        if *loc == LOC_INVENTORY {
            *loc = COMPUTER_ROOM;
        }
    }
    d.room = RECEIVING_ROOM;
    DunnetState::describe(
        d,
        b"\nYou feel yourself being disassembled into bits and sent across the\nethernet cable to gamma!\n\n",
        true,
    )
}

// ---- IBM PC XT DOS prompt in the Computer Exhibit ----

pub(super) fn handle_dos(d: &mut DunnetState, line: &[u8]) -> Vec<u8> {
    let cmd = lower(line);
    match &cmd[..] {
        b"" => return Vec::new(),
        b"exit" | b"quit" => {
            d.mode = Mode::Dungeon;
            return text("You step away from the PC.");
        }
        b"dir" | b"ls" => {
            return text(concat!(
                " Volume in drive A is SUBWAY_BOOT\n",
                " Directory of A:\\\n\n",
                "COMMAND  COM     25307   3-07-85  12:00p\n",
                "RESET    EXE     14848   3-07-85  12:00p\n",
                "NOTES    TXT       128   3-07-85  12:00p\n",
                "        3 File(s)     319488 bytes free"
            ))
        }
        _ => {}
    }
    if cmd.starts_with(b"type ") || cmd.starts_with(b"cat ") {
        let arg = strip(after_space(&cmd));
        if arg == b"notes.txt" || arg == b"notes" {
            return text("Run RESET.EXE to energize the museum subway train to the Endgame.");
        }
        return text("File not found");
    }
    match &cmd[..] {
        b"reset" | b"reset.exe" => {
            d.train_powered = true;
            text("Subway power grid online.\nTrain at North Station is now ready for boarding.")
        }
        b"help" => text("DOS commands: DIR, TYPE NOTES.TXT, RESET, EXIT"),
        _ => text("Bad command or file name"),
    }
}
