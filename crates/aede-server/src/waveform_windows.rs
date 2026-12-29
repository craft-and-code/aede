//! Windows change time from the same kind of source snapshot as catalog admission.
use std::fs::{Metadata, OpenOptions};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_BASIC_INFO,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FileBasicInfo,
    GetFileInformationByHandleEx,
};

/// Withhold cache evidence when the volume omits change time or the handle no
/// longer matches the catalogue-admitted snapshot.
pub(super) fn change_time(path: &Path, snapshot: &Metadata) -> Option<i64> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .ok()?;
    let mut info = FILE_BASIC_INFO::default();
    // SAFETY: File owns the live handle and FileBasicInfo writes exactly one
    // FILE_BASIC_INFO into the aligned, initialized buffer for this call.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileBasicInfo,
            (&raw mut info).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    }
    .ok()?;
    let disallowed = FILE_ATTRIBUTE_DIRECTORY.0 | FILE_ATTRIBUTE_REPARSE_POINT.0;
    (info.FileAttributes & disallowed == 0
        && u64::try_from(info.CreationTime).ok()? == snapshot.creation_time()
        && u64::try_from(info.LastWriteTime).ok()? == snapshot.last_write_time()
        && info.ChangeTime > 0)
        .then_some(info.ChangeTime)
}
