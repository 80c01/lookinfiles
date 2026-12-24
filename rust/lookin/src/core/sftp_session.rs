//! An SFTP session as the Rust modules use it (core/sftp_session.rs): the
//! client of sftp_client.rs, its replies given to closures. Used on the
//! thread it was opened on, whose main context runs the replies.

use crate::core::sftp_client::*;
use crate::core::sftp_proto::{sftp_attrs_is_dir, sftp_attrs_is_link, SftpAttrs, SFTP_ATTR_ACMODTIME, SFTP_ATTR_SIZE};
use crate::core::ssh_target::SshTarget;
use crate::glib as g;
use gtk4::gio;
use gtk4::glib::translate::{from_glib_full, ToGlibPtr};
use gtk4::glib::{self, Bytes, Error};
use std::ffi::{c_void, CStr};
use std::ptr::null_mut;

/// What the server says of a file
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SftpStat {
    pub is_dir: bool,
    pub is_link: bool,
    /// None when the server did not say
    pub size: Option<i64>,
    /// in seconds; None when the server did not say
    pub mtime: Option<i64>,
}

impl SftpStat {
    fn of(a: &SftpAttrs) -> SftpStat {
        SftpStat {
            is_dir: sftp_attrs_is_dir(a),
            is_link: sftp_attrs_is_link(a),
            size: (a.flags & SFTP_ATTR_SIZE != 0).then_some(a.size as i64),
            mtime: (a.flags & SFTP_ATTR_ACMODTIME != 0).then_some(a.mtime as i64),
        }
    }
}

/// A session, closed when dropped: the calls waiting then get an error
pub struct Sftp(*mut SftpClient);

/// Takes the result of a finished call
type Finish = Box<dyn FnOnce(*mut c_void)>;

unsafe extern "C" fn on_done(_source: *mut c_void, result: *mut c_void, data: *mut c_void) {
    // SAFETY: the closure of data_of(), given to one call, which ends once
    let finish = unsafe { Box::from_raw(data.cast::<Finish>()) };
    finish(result);
}

/// The data of a call whose reply goes to finish through on_done()
fn data_of(finish: impl FnOnce(*mut c_void) + 'static) -> *mut c_void {
    let finish: Finish = Box::new(finish);
    Box::into_raw(Box::new(finish)).cast()
}

/// The error a call set (an empty one when it set none)
fn taken(error: *mut c_void) -> Error {
    // SAFETY: NULL or a GError handed over
    let e: Option<Error> = unsafe { from_glib_full(error.cast::<glib::ffi::GError>()) };
    e.unwrap_or_else(|| Error::new(gio::IOErrorEnum::Failed, ""))
}

/// on_done()'s data for a call without a result
fn plain(done: impl FnOnce(Result<(), Error>) + 'static) -> *mut c_void {
    data_of(move |res| {
        let mut error = null_mut();
        // SAFETY: the result of the call, a location
        let ok = unsafe { sftp_client_finish(res, &mut error) } != 0;
        done(if ok { Ok(()) } else { Err(taken(error)) });
    })
}

impl Sftp {
    /// A session on the machine, over its connection (which must be open)
    pub fn open(target: &SshTarget) -> Result<Sftp, Error> {
        sftp_client_spawn(target).map(Sftp)
    }

    /// The connection was not lost
    pub fn is_open(&self) -> bool {
        // SAFETY: our client
        unsafe { sftp_client_is_open(self.0) != 0 }
    }

    /// The server has answered
    pub fn is_ready(&self) -> bool {
        // SAFETY: our client
        unsafe { sftp_client_is_ready(self.0) != 0 }
    }

    /// The entries of a folder, links not followed
    pub fn list(&self, path: &CStr, done: impl FnOnce(Result<Vec<(Vec<u8>, SftpStat)>, Error>) + 'static) {
        let data = data_of(move |res| {
            let mut error = null_mut();
            // SAFETY: the result of the call, a location; the array of
            // SftpEntry returned is ours, released here
            let list = unsafe {
                let list = sftp_client_list_finish(res, &mut error);
                if list.is_null() {
                    Err(taken(error))
                } else {
                    let entries = g::ptr_array_items::<SftpEntry>(list)
                        .iter()
                        .map(|&e| (g::cstr((*e).name).unwrap_or_default().to_vec(), SftpStat::of(&(*e).attrs)))
                        .collect();
                    g::g_ptr_array_unref(list);
                    Ok(entries)
                }
            };
            done(list);
        });
        // SAFETY: our client, a C string (copied); on_done() with its data
        unsafe { sftp_client_list_async(self.0, path.as_ptr(), null_mut(), Some(on_done), data) };
    }

    /// The stat of path, links followed
    pub fn stat(&self, path: &CStr, done: impl FnOnce(Result<SftpStat, Error>) + 'static) {
        let data = data_of(move |res| {
            let mut attrs = SftpAttrs::default();
            let mut error = null_mut();
            // SAFETY: the result of the call, locations
            let ok = unsafe { sftp_client_stat_finish(res, &mut attrs, &mut error) } != 0;
            done(if ok { Ok(SftpStat::of(&attrs)) } else { Err(taken(error)) });
        });
        // SAFETY: as list()
        unsafe { sftp_client_stat_async(self.0, path.as_ptr(), 1, null_mut(), Some(on_done), data) };
    }

    /// At most max bytes of path from offset on, and the file's size
    pub fn read(&self, path: &CStr, offset: u64, max: u64, done: impl FnOnce(Result<(Bytes, u64), Error>) + 'static) {
        let data = data_of(move |res| {
            let (mut size, mut error) = (0, null_mut());
            // SAFETY: the result of the call, locations; the GBytes ours
            let bytes: Option<Bytes> = unsafe { from_glib_full(sftp_client_read_finish(res, &mut size, &mut error).cast::<glib::ffi::GBytes>()) };
            done(bytes.map(|b| (b, size)).ok_or_else(|| taken(error)));
        });
        // SAFETY: as list()
        unsafe { sftp_client_read_range_async(self.0, path.as_ptr(), offset, max, null_mut(), Some(on_done), data) };
    }

    /// Write a whole file; mode for a new one
    pub fn write(&self, path: &CStr, contents: &Bytes, mode: u32, done: impl FnOnce(Result<(), Error>) + 'static) {
        let raw: *const glib::ffi::GBytes = contents.to_glib_none().0;
        // SAFETY: as list(); a GBytes, which the call takes a reference of
        unsafe { sftp_client_write_async(self.0, path.as_ptr(), raw.cast_mut().cast(), mode, null_mut(), Some(on_done), plain(done)) };
    }

    pub fn mkdir(&self, path: &CStr, mode: u32, done: impl FnOnce(Result<(), Error>) + 'static) {
        // SAFETY: as list()
        unsafe { sftp_client_mkdir_async(self.0, path.as_ptr(), mode, null_mut(), Some(on_done), plain(done)) };
    }

    /// Remove a file or a link
    pub fn remove(&self, path: &CStr, done: impl FnOnce(Result<(), Error>) + 'static) {
        // SAFETY: as list()
        unsafe { sftp_client_remove_async(self.0, path.as_ptr(), null_mut(), Some(on_done), plain(done)) };
    }

    /// Remove an empty folder
    pub fn rmdir(&self, path: &CStr, done: impl FnOnce(Result<(), Error>) + 'static) {
        // SAFETY: as list()
        unsafe { sftp_client_rmdir_async(self.0, path.as_ptr(), null_mut(), Some(on_done), plain(done)) };
    }

    pub fn rename(&self, from: &CStr, to: &CStr, replace: bool, done: impl FnOnce(Result<(), Error>) + 'static) {
        // SAFETY: as list(), for both paths
        unsafe { sftp_client_rename_async(self.0, from.as_ptr(), to.as_ptr(), replace.into(), null_mut(), Some(on_done), plain(done)) };
    }
}

impl Drop for Sftp {
    fn drop(&mut self) {
        // SAFETY: our client, not used after
        unsafe { sftp_client_free(self.0) };
    }
}
