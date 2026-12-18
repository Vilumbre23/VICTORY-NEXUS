use std::{
    ffi::OsString,
    fs::File,
    io::Read,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};

use crate::{quick_play::ARG, shortcut::Entry};
#[cfg(test)]
use ::windows::Win32::System::Com::STGM_READ;
#[cfg(test)]
use std::os::windows::ffi::OsStrExt;
use ::windows::{
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            DELETE, FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
            FILE_SHARE_READ, FileDispositionInfo, GetLongPathNameW, GetShortPathNameW,
            SetFileInformationByHandle,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize, IPersistFile, IPersistStream,
        },
        UI::{
            Shell::{
                IShellLinkDataList, IShellLinkW, SHCreateMemStream, SLDF_RUNAS_USER, SLGP_RAWPATH,
                ShellLink,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HSTRING, Interface},
};
use anyhow::{Context, Result, ensure};

pub(crate) const NAME: &str = "VODKA.lnk";
pub(crate) const ALTERNATE: Option<&str> = Some("VODKA (quick play).lnk");
const PLAY: &str = "Play VODKA";

fn with_link<T>(action: impl FnOnce(&IShellLinkW, &IPersistFile) -> Result<T>) -> Result<T> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: every successful CoInitializeEx, including S_FALSE, needs a matching call.
            unsafe { CoUninitialize() }
        }
    }
    // SAFETY: all interfaces stay on this thread and drop before the apartment.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let _apartment = Apartment;
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
    let file = link.cast()?;
    action(&link, &file)
}

fn string(buf: &[u16]) -> OsString {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    OsString::from_wide(&buf[..len])
}

// Shell links can return a long form even when the launcher was started from
// an 8.3 path (notably a temporary profile). Only expand the trusted paths
// from this installation, never a path supplied by an arbitrary .lnk.
fn matches_installation_path(actual: &[u16], expected: &Path) -> bool {
    let actual = string(actual);
    let actual = Path::new(&actual);
    if actual == expected {
        return true;
    }
    if !actual.is_absolute() {
        return false;
    }
    let input = HSTRING::from(expected);
    let mut buffer = vec![0; 32768];
    // SAFETY: the input is NUL-terminated; the output buffer is writable.
    let long_len = unsafe { GetLongPathNameW(&input, Some(&mut buffer)) } as usize;
    let long = (long_len != 0 && long_len < buffer.len()).then(|| string(&buffer[..long_len]));
    let long_path = long.as_deref().map(Path::new).unwrap_or(expected);
    if actual == long_path {
        return true;
    }
    let input = HSTRING::from(long_path);
    // SAFETY: as above. The input owns a copy, independent of the output.
    let short_len = unsafe { GetShortPathNameW(&input, Some(&mut buffer)) } as usize;
    if short_len == 0 || short_len >= buffer.len() {
        return false;
    }
    let short = string(&buffer[..short_len]);
    let mut short = Path::new(&short).components();
    let mut actual = actual.components();
    // A single path may mix spellings, e.g. a shortened profile directory
    // followed by the original Unicode launcher filename.
    for long in long_path.components() {
        let (Some(a), Some(s)) = (actual.next(), short.next()) else {
            return false;
        };
        if a != long && a != s {
            return false;
        }
    }
    actual.next().is_none() && short.next().is_none()
}

pub(crate) fn inspect(path: &Path, exe: &Path) -> Result<Option<Entry>> {
    inspect_file(&File::open(path)?, exe)
}

fn inspect_file(file: &File, exe: &Path) -> Result<Option<Entry>> {
    // Parse the exact handle we will mark for deletion. Never reopen the
    // desktop name through COM, and bound reads of unrelated desktop files.
    const LIMIT: u64 = 1024 * 1024;
    let mut data = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut data)?;
    if data.is_empty() || data.len() as u64 > LIMIT {
        return Ok(None);
    }
    with_link(|link, _| {
        let mut target = [0; 32768];
        let mut args = [0; 256];
        let mut description = [0; 256];
        // SAFETY: the buffers live through each call. Do not resolve or execute the target.
        unsafe {
            let stream = SHCreateMemStream(Some(&data)).context("Reading the desktop shortcut")?;
            if link.cast::<IPersistStream>()?.Load(&stream).is_err() {
                return Ok(None);
            }
            link.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
            link.GetArguments(&mut args)?;
            link.GetDescription(&mut description)?;
        }
        if !matches_installation_path(&target, exe) {
            return Ok(None);
        }
        let args = string(&args);
        let description = string(&description);
        if args.is_empty() {
            return Ok(Some(Entry::Launcher));
        }
        if args != ARG || description != PLAY {
            return Ok(None);
        }
        let mut folder = [0; 32768];
        let mut icon = [0; 32768];
        let mut index = -1;
        // SAFETY: read only the loaded link, with live output buffers.
        unsafe {
            link.GetWorkingDirectory(&mut folder)?;
            link.GetIconLocation(&mut icon, &mut index)?;
            let flags = link.cast::<IShellLinkDataList>()?.GetFlags()?;
            Ok((matches_installation_path(&icon, exe)
                && index == 0
                && exe.parent().is_some_and(|parent| matches_installation_path(&folder, parent))
                && link.GetHotkey()? == 0
                && link.GetShowCmd()? == SW_SHOWNORMAL
                && flags & SLDF_RUNAS_USER.0 as u32 == 0)
                .then_some(Entry::QuickPlay))
        }
    })
}

pub(crate) fn remove(
    path: &Path,
    exe: &Path,
    original: &same_file::Handle,
    before_delete: impl FnOnce(),
) -> Result<()> {
    // Pin the actual entry against writes and renames. A replacement never
    // needs moving back, even when it has read-only attributes or hard links.
    let file = File::options()
        .access_mode((DELETE | FILE_GENERIC_READ).0)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .context("Opening the desktop shortcut for removal")?;
    let pinned = same_file::Handle::from_file(file)?;
    ensure!(
        &pinned == original
            && pinned.as_file().metadata()?.is_file()
            && inspect_file(pinned.as_file(), exe)? == Some(Entry::QuickPlay),
        "The desktop shortcut changed. The file was kept."
    );
    before_delete();
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: the handle and disposition remain valid through this call.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(pinned.as_file().as_raw_handle()),
            FileDispositionInfo,
            std::ptr::from_ref(&disposition).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
    }
    .context("Removing the desktop shortcut")
}

pub(crate) fn write(path: &Path, exe: &Path, entry: Entry) -> Result<()> {
    let dir = HSTRING::from(exe.parent().unwrap());
    let target = HSTRING::from(exe);
    with_link(|link, file| {
        // SAFETY: all inputs are owned, NUL-terminated UTF-16 strings.
        unsafe {
            link.SetPath(&target)?;
            link.SetWorkingDirectory(&dir)?;
            link.SetIconLocation(&target, 0)?;
            if entry != Entry::Launcher {
                link.SetArguments(&HSTRING::from(ARG))?;
                link.SetDescription(&HSTRING::from(PLAY))?;
            }
            file.Save(&HSTRING::from(path), true)?;
        }
        Ok(())
    })
}

#[cfg(test)]
pub(crate) fn customize(path: &Path) -> Result<()> {
    with_link(|link, file| {
        // SAFETY: only the test fixture is loaded and saved.
        unsafe {
            file.Load(&HSTRING::from(path), STGM_READ)?;
            link.SetHotkey(0x0241)?;
            link.SetWorkingDirectory(&HSTRING::from(path.parent().unwrap()))?;
            link.SetIconLocation(&HSTRING::from(path), 2)?;
            let data = link.cast::<IShellLinkDataList>()?;
            data.SetFlags(data.GetFlags()? | SLDF_RUNAS_USER.0 as u32)?;
            file.Save(&HSTRING::from(path), true)?;
        }
        Ok(())
    })
}

#[test]
fn shell_link_has_the_launcher_icon_and_working_directory() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("vodka-launcher.exe");
    std::fs::write(&exe, b"fixture").unwrap();
    let path = dir.path().join(NAME);
    write(&path, &exe, Entry::QuickPlay).unwrap();
    with_link(|link, file| {
        let mut folder = [0; 1024];
        let mut icon = [0; 1024];
        let mut index = -1;
        // SAFETY: the output buffers and index remain valid for each call.
        unsafe {
            file.Load(&HSTRING::from(path.as_path()), STGM_READ)?;
            link.GetWorkingDirectory(&mut folder)?;
            link.GetIconLocation(&mut icon, &mut index)?;
        }
        assert_eq!(Path::new(&string(&folder)), dir.path());
        assert_eq!(Path::new(&string(&icon)), exe);
        assert_eq!(index, 0);
        Ok(())
    })
    .unwrap();
}

#[test]
fn shell_link_path_accepts_installation_alias_but_not_other_files() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("Portable VODKA 日本語.exe");
    let sibling = dir.path().join("Other launcher.exe");
    std::fs::write(&exe, b"fixture").unwrap();
    std::fs::hard_link(&exe, &sibling).unwrap();

    let input = HSTRING::from(exe.as_path());
    let mut short = vec![0; 32768];
    // SAFETY: the input and output buffers are valid for the call.
    let len = unsafe { GetShortPathNameW(&input, Some(&mut short)) } as usize;
    assert!(len != 0 && len < short.len());
    let short_path = string(&short[..len]);
    // If the volume disables 8.3 names the API returns the original path.
    assert!(matches_installation_path(&short[..len], &exe));
    let original: Vec<_> = exe.as_os_str().encode_wide().collect();
    assert!(matches_installation_path(&original, Path::new(&short_path)));
    let other: Vec<_> = sibling.as_os_str().encode_wide().collect();
    assert!(!matches_installation_path(&other, &exe));
    assert!(!matches_installation_path(&[], &exe));
}
