// Its finds and seeds are those of the keys of Linux, where they were seen. So are the rows of
// `page_stays`, which are played by it.
#[cfg(not(target_os = "macos"))]
mod any_note;
#[cfg(not(target_os = "macos"))]
mod covered;
mod desk;
mod every_key;
mod keys;
mod letting_go;
mod page_history;
#[cfg(not(target_os = "macos"))]
mod page_stays;
mod readers;
