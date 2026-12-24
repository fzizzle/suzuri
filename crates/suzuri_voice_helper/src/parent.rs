//! Ends the program together with the app. The end of the input does that too,
//! but on the Mac another program that the app starts at the same moment can
//! keep that input open.

use std::{ffi::c_int, io, ptr, thread};

use anyhow::{Context as _, Result};

pub fn end_with_it() -> Result<()> {
    // SAFETY: these two take nothing. The queue stays open until the end.
    let (parent, queue) = unsafe { (libc::getppid(), libc::kqueue()) };
    if queue == -1 {
        return Err(io::Error::last_os_error()).context("making a queue");
    }
    let change = libc::kevent {
        ident: usize::try_from(parent)?,
        filter: libc::EVFILT_PROC,
        flags: libc::EV_ADD | libc::EV_ONESHOT,
        fflags: libc::NOTE_EXIT,
        data: 0,
        udata: ptr::null_mut(),
    };
    // SAFETY: one change is read, and nothing is written.
    if unsafe { libc::kevent(queue, &change, 1, ptr::null_mut(), 0, ptr::null()) } == -1 {
        return Err(io::Error::last_os_error()).context("watching the app");
    }
    thread::Builder::new()
        .name("Parent".into())
        .spawn(move || wait_and_end(queue))?;
    Ok(())
}

fn wait_and_end(queue: c_int) {
    let mut event = libc::kevent {
        ident: 0,
        filter: 0,
        flags: 0,
        fflags: 0,
        data: 0,
        udata: ptr::null_mut(),
    };
    loop {
        // SAFETY: there is room for the one event that is asked for.
        match unsafe { libc::kevent(queue, ptr::null(), 0, &mut event, 1, ptr::null()) } {
            // SAFETY: it only ends the process, as at the end of `main`.
            1 => unsafe { libc::_exit(0) },
            -1 if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {}
            _ => return,
        }
    }
}
