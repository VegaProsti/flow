//! Disabled-by-default scratch/profile primitive; linked only in Windows QA.
//! The caller supplies a trusted local parent. Never point it at user media,
//! existing application profiles, or untrusted/user-specified filesystem roots.
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    mem::size_of,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Component, Path, PathBuf, Prefix},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{LocalFree, HANDLE, INVALID_HANDLE_VALUE},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            GetSecurityInfo, SE_FILE_OBJECT,
        },
        FreeSid, GetAce, GetSecurityDescriptorControl, GetTokenInformation,
        Isolation::{CreateAppContainerProfile, DeleteAppContainerProfile},
        TokenUser, ACCESS_ALLOWED_ACE, DACL_SECURITY_INFORMATION, INHERITED_ACE,
        OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
        SE_DACL_PROTECTED, TOKEN_QUERY, TOKEN_USER,
    },
    Storage::FileSystem::{
        CreateDirectoryW, CreateFileW, FileDispositionInfo, GetFileInformationByHandle,
        SetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ALL_ACCESS,
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_EXECUTE,
        FILE_GENERIC_READ, FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, READ_CONTROL,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

fn fail(what: &'static str) -> io::Error {
    io::Error::other(what)
}

fn wide(text: &OsStr) -> io::Result<Vec<u16>> {
    let v: Vec<_> = text.encode_wide().collect();
    if v.contains(&0) {
        return Err(fail("NUL in sandbox path"));
    }
    Ok(v.into_iter().chain(Some(0)).collect())
}

fn own(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: all callers transfer a new successful Win32 handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

struct Local(*mut core::ffi::c_void);
impl Drop for Local {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: ownership originates from a documented LocalAlloc API.
            unsafe { LocalFree(self.0) };
        }
    }
}

fn sid_text(sid: PSID) -> io::Result<String> {
    let mut buffer = null_mut();
    // SAFETY: sid is trusted (owned profile or process-token result).
    if unsafe { ConvertSidToStringSidW(sid, &mut buffer) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let guard = Local(buffer.cast());
    let mut end = 0;
    // SAFETY: documented system-allocated NUL-terminated UTF-16 SID.
    while unsafe { *buffer.add(end) } != 0 {
        end += 1;
    }
    let contents = OsString::from_wide(unsafe { std::slice::from_raw_parts(buffer, end) });
    drop(guard);
    contents
        .into_string()
        .map_err(|_| fail("Windows SID was not text"))
}

fn current_owner() -> io::Result<String> {
    let mut token = null_mut();
    // SAFETY: pseudohandle remains valid; read-only token query and out pointer.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = own(token)?;
    let mut size = 0u32;
    unsafe { GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut size) };
    if (size as usize) < size_of::<TOKEN_USER>() || size > 65536 {
        return Err(fail("invalid current user token size"));
    }
    let mut data = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
    // SAFETY: initialized aligned and properly sized buffer for TokenUser.
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            data.as_mut_ptr().cast(),
            size,
            &mut size,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: data has the documented TOKEN_USER structure with contained SID.
    let sid = unsafe { (*data.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    sid_text(sid)
}

struct Profile {
    name: Vec<u16>,
    sid: PSID,
    live: bool,
}
impl Profile {
    fn create() -> io::Result<Self> {
        let name = wide(OsStr::new(&format!(
            "Flow.Operation.{}",
            uuid::Uuid::new_v4().simple()
        )))?;
        let mut sid = null_mut();
        // SAFETY: fresh UUID profile name; no capability SID list or policy.
        let hr = unsafe {
            CreateAppContainerProfile(
                name.as_ptr(),
                name.as_ptr(),
                name.as_ptr(),
                null(),
                0,
                &mut sid,
            )
        };
        if hr < 0 || sid.is_null() {
            return Err(fail("could not create new private sandbox profile"));
        }
        Ok(Self {
            name,
            sid,
            live: true,
        })
    }

    fn remove(&mut self) -> io::Result<()> {
        if self.live {
            // SAFETY: exact unique identity allocated by Profile::create.
            if unsafe { DeleteAppContainerProfile(self.name.as_ptr()) } < 0 {
                return Err(fail("could not delete owned sandbox profile"));
            }
            self.live = false;
        }
        Ok(())
    }
}
impl Drop for Profile {
    fn drop(&mut self) {
        let _ = self.remove();
        // SAFETY: exclusively owned pointer from CreateAppContainerProfile.
        unsafe { FreeSid(self.sid) };
    }
}

fn new_directory(path: &Path, acl: &str) -> io::Result<()> {
    let path = wide(path.as_os_str())?;
    let acl = wide(OsStr::new(acl))?;
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: trusted static ACL template and numeric OS SIDs; owned output.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            acl.as_ptr(),
            1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let descriptor = Local(descriptor);
    let attrs = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    // SAFETY: null-terminated absolute path and valid security descriptor.
    // CreateDirectoryW fails rather than opening/reusing an existing object.
    if unsafe { CreateDirectoryW(path.as_ptr(), &attrs) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileId(u32, u32, u32);
struct Node {
    handle: OwnedHandle,
    id: FileId,
    attributes: u32,
    links: u32,
}
impl Node {
    fn open(path: &Path, delete: bool, read_acl: bool) -> io::Result<Self> {
        Self::open_inner(path, delete, read_acl, FILE_SHARE_READ | FILE_SHARE_WRITE)
    }

    fn confirm_identity(&self, path: &Path) -> io::Result<()> {
        let observed = Self::open_inner(
            path,
            false,
            false,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        )?;
        if self.id != observed.id
            || !(self.plain_directory() && observed.plain_directory()
                || self.plain_file() && observed.plain_file())
        {
            return Err(fail("sandbox filesystem identity changed; retained"));
        }
        Ok(())
    }

    fn open_inner(path: &Path, delete: bool, read_acl: bool, share: u32) -> io::Result<Self> {
        Self::open_access(
            path,
            FILE_READ_ATTRIBUTES
                | FILE_READ_DATA
                | if delete { DELETE } else { 0 }
                | if read_acl { READ_CONTROL } else { 0 },
            share,
        )
    }

    fn open_access(path: &Path, access: u32, share: u32) -> io::Result<Self> {
        let path = wide(path.as_os_str())?;
        // SAFETY: no-follow handle opens only the last object. Caller pins
        // already validated ancestor directory handles without share-delete.
        let handle = own(unsafe {
            CreateFileW(
                path.as_ptr(),
                // FILE_READ_DATA is FILE_LIST_DIRECTORY on directories. It
                // participates in sharing (unlike attribute-only access);
                // we never enumerate directories outside our operation root.
                access,
                share,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                null_mut(),
            )
        })?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: handle is live and points to one private filesystem object.
        if unsafe { GetFileInformationByHandle(handle.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            handle,
            id: FileId(
                info.dwVolumeSerialNumber,
                info.nFileIndexHigh,
                info.nFileIndexLow,
            ),
            attributes: info.dwFileAttributes,
            links: info.nNumberOfLinks,
        })
    }

    fn plain_directory(&self) -> bool {
        self.attributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)
            == FILE_ATTRIBUTE_DIRECTORY
    }

    fn plain_file(&self) -> bool {
        self.attributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) == 0
            && self.links == 1
    }

    fn protected_for(&self, expected_owner: &str) -> io::Result<()> {
        self.verify_acl(expected_owner, None)
    }

    fn verify_acl(&self, expected_owner: &str, file_package: Option<&str>) -> io::Result<()> {
        let mut descriptor = null_mut();
        let mut owner = null_mut();
        let mut acl = null_mut();
        // SAFETY: READ_CONTROL handle; owner/ACL pointers borrow descriptor.
        let err = unsafe {
            GetSecurityInfo(
                self.handle.as_raw_handle(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | OWNER_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                &mut acl,
                null_mut(),
                &mut descriptor,
            )
        };
        if err != 0 {
            return Err(io::Error::from_raw_os_error(err as i32));
        }
        let descriptor = Local(descriptor);
        let mut flags = 0;
        let mut revision = 0;
        // SAFETY: security descriptor and ACL are valid while guard lives.
        if unsafe { GetSecurityDescriptorControl(descriptor.0, &mut flags, &mut revision) } == 0
            || (file_package.is_none() && flags & SE_DACL_PROTECTED == 0)
            || owner.is_null()
            || sid_text(owner)? != expected_owner
            || acl.is_null()
            || unsafe { (*acl).AceCount } != 3
        {
            return Err(fail("sandbox did not receive expected owner and ACL"));
        }
        if let Some(package) = file_package {
            let mut saw_package = false;
            let mut saw_owner = false;
            let mut saw_system = false;
            for index in 0..3 {
                let mut raw = null_mut();
                // SAFETY: ACL/index and output are valid; ACE is borrowed.
                if unsafe { GetAce(acl, index, &mut raw) } == 0 || raw.is_null() {
                    return Err(fail("missing runtime file ACE"));
                }
                // SAFETY: examine generic header before accessing the allow ACE.
                let header = unsafe { &*raw.cast::<windows_sys::Win32::Security::ACE_HEADER>() };
                if header.AceType != 0
                    || usize::from(header.AceSize) < size_of::<ACCESS_ALLOWED_ACE>()
                    || u32::from(header.AceFlags) & INHERITED_ACE == 0
                {
                    return Err(fail("runtime file ACE was not an inherited permit"));
                }
                // SAFETY: validated the minimum size/type, SID lives inside ACE.
                let ace = unsafe { &*raw.cast::<ACCESS_ALLOWED_ACE>() };
                let ace_sid = sid_text((&ace.SidStart as *const u32).cast_mut().cast())?;
                if ace_sid == package && ace.Mask == FILE_GENERIC_READ | FILE_GENERIC_EXECUTE {
                    saw_package = true;
                } else if ace.Mask == FILE_ALL_ACCESS
                    && (ace_sid == expected_owner || ace_sid == "S-1-5-18")
                {
                    saw_owner |= ace_sid == expected_owner;
                    saw_system |= ace_sid == "S-1-5-18";
                } else {
                    return Err(fail("runtime file received unexpected access"));
                }
            }
            if !(saw_package && saw_owner && saw_system) {
                return Err(fail("runtime file did not receive all required identities"));
            }
        }
        Ok(())
    }

    fn read_digest(&self, length: usize) -> io::Result<[u8; 32]> {
        // Cloning preserves the original read-only share mode and handle
        // identity; no reliance on a second lookup by an unpinned filename.
        let mut file = File::from(self.handle.try_clone()?);
        file.seek(SeekFrom::Start(0))?;
        let mut verifier = Sha256::new();
        let mut buf = [0; 65536];
        let mut available = length;
        while available != 0 {
            let want = available.min(buf.len());
            file.read_exact(&mut buf[..want])?;
            verifier.update(&buf[..want]);
            available -= want;
        }
        if file.read(&mut buf[..1])? != 0 {
            return Err(fail("runtime file read-back length mismatch"));
        }
        Ok(verifier.finalize().into())
    }

    fn dispose(self) -> io::Result<()> {
        let data = FILE_DISPOSITION_INFO { DeleteFile: true };
        // SAFETY: exact information shape and this owned object handle had DELETE.
        if unsafe {
            SetFileInformationByHandle(
                self.handle.as_raw_handle(),
                FileDispositionInfo,
                (&data as *const FILE_DISPOSITION_INFO).cast(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // Directory/root deletion completes when current handles close.
        Ok(())
    }
}

// Pin every component, starting with the local drive root. No UNC, device
// namespace, substituted/reparse ancestors or relative paths are accepted.
fn pin_parent(path: &Path) -> io::Result<Vec<Node>> {
    let path = path.canonicalize()?;
    let mut current = PathBuf::new();
    let mut iter = path.components();
    let prefix = match iter.next() {
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) =>
        {
            prefix
        }
        _ => return Err(fail("sandbox parent must be on a local drive")),
    };
    current.push(prefix.as_os_str());
    if !matches!(iter.next(), Some(Component::RootDir)) {
        return Err(fail("sandbox parent must be rooted"));
    }
    current.push(r"\");
    let mut pins = vec![Node::open(&current, false, false)?];
    for component in iter {
        let Component::Normal(name) = component else {
            return Err(fail("sandbox parent path is not canonical"));
        };
        current.push(name);
        let handle = Node::open(&current, false, false)?;
        if !handle.plain_directory() {
            return Err(fail(
                "sandbox parent contains an unexpected filesystem object",
            ));
        }
        pins.push(handle);
    }
    if pins.len() == 1 || !pins[0].plain_directory() {
        return Err(fail("sandbox parent cannot be a drive root"));
    }
    Ok(pins)
}

fn remove_tree(path: &Path, node: Node, remaining: &mut usize, depth: u8) -> io::Result<()> {
    if *remaining == 0 || depth > 64 || node.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(fail("unsafe or excessive sandbox residue; retained"));
    }
    *remaining -= 1;
    if node.plain_directory() {
        for entry in fs::read_dir(path)? {
            let child = entry?.path();
            // The currently pinned parent cannot be renamed while descending.
            let handle = Node::open(&child, true, false)?;
            remove_tree(&child, handle, remaining, depth + 1)?;
        }
    }
    node.dispose()
}

const MAX_RUNTIME_FILES: usize = 8192;
const MAX_LAYOUT_NODES: usize = 10000;
const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;
const MAX_RUNTIME_BYTES: usize = 256 * 1024 * 1024;

// Explicit trusted manifest record and bytes, not a zip entry or source path.
// The caller validates the artifact manifest/provenance independently.
pub(crate) struct RuntimeEntry<'a> {
    pub(crate) path: &'a str,
    pub(crate) bytes: &'a [u8],
    pub(crate) length: usize,
    pub(crate) sha256: [u8; 32],
}
enum LayoutNode<'a> {
    Directory(PathBuf),
    File(PathBuf, &'a RuntimeEntry<'a>),
}

fn valid_component(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 96
        || name.starts_with('.')
        || name.ends_with('.')
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
    {
        return false;
    }
    let stem = name.split('.').next().unwrap().to_ascii_uppercase();
    !(matches!(stem.as_str(), "CON" | "NUL" | "AUX" | "PRN")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit()))
}

pub(crate) fn approved_relative_path(path: &str) -> io::Result<PathBuf> {
    let components: Vec<_> = path.split('/').collect();
    if path.len() > 384
        || components.len() > 16
        || !components.iter().all(|part| valid_component(part))
    {
        return Err(fail(
            "runtime manifest path is not a canonical relative path",
        ));
    }
    Ok(components.into_iter().collect())
}

// Temporary QA exception only; the general runtime still allows no file above
// MAX_FILE_BYTES. Both known standalone Gyan media binaries are mandatory;
// larger files cannot be added by name, shape, manifest, or user input alone.
fn reviewed_media_binary(entry: &RuntimeEntry<'_>) -> bool {
    match (entry.path, entry.length) {
        ("ffmpeg.exe", 102856192) => {
            entry.sha256
                == [
                    0x72, 0xa4, 0x89, 0xec, 0xcd, 0x00, 0x8c, 0x2e, 0xc2, 0xc0, 0xa5, 0x85, 0x6c,
                    0x5c, 0x75, 0xbc, 0x3d, 0x8b, 0xbf, 0xa9, 0x01, 0x66, 0xc4, 0x56, 0x68, 0x65,
                    0xc2, 0x46, 0x44, 0x5e, 0x6a, 0xa3,
                ]
        }
        ("ffprobe.exe", 102652416) => {
            entry.sha256
                == [
                    0x19, 0x20, 0x2b, 0x23, 0xc0, 0x04, 0x3f, 0x15, 0xad, 0x1b, 0x7b, 0xce, 0x23,
                    0x44, 0xf4, 0x06, 0xfd, 0x52, 0xbd, 0x6e, 0xfd, 0x8f, 0x99, 0x5c, 0xe0, 0x2e,
                    0x73, 0x92, 0xa1, 0xce, 0xc5, 0x2f,
                ]
        }
        _ => false,
    }
}

#[derive(Clone, Copy)]
enum StagePolicy {
    Default,
    CompatibleStock,
    #[cfg(test)]
    MediaQa,
    #[cfg(test)]
    DenoQa,
}

fn reviewed_deno_binary(entry: &RuntimeEntry<'_>) -> bool {
    entry.path == "deno.exe"
        && entry.length == 98_081_568
        && entry.sha256
            == [
                0x92, 0x43, 0x97, 0x80, 0x05, 0x33, 0xd3, 0xeb, 0x0e, 0xd0, 0xc8, 0x89, 0xb2, 0x0a,
                0xd7, 0x0e, 0x18, 0xb9, 0x70, 0xd9, 0x3a, 0xcd, 0x81, 0x35, 0xbc, 0x04, 0x3f, 0x42,
                0x5e, 0x52, 0x82, 0x66,
            ]
}

impl StagePolicy {
    fn allows_fixed_larger_entry(self, _entry: &RuntimeEntry<'_>) -> bool {
        match self {
            Self::Default => false,
            Self::CompatibleStock => reviewed_media_binary(_entry) || reviewed_deno_binary(_entry),
            #[cfg(test)]
            Self::MediaQa => reviewed_media_binary(_entry),
            #[cfg(test)]
            Self::DenoQa => reviewed_deno_binary(_entry),
        }
    }
}

fn plan_runtime<'a>(
    entries: &'a [RuntimeEntry<'a>],
    policy: StagePolicy,
) -> io::Result<Vec<LayoutNode<'a>>> {
    if entries.is_empty() || entries.len() > MAX_RUNTIME_FILES {
        return Err(fail("invalid runtime manifest file count"));
    }
    let mut total = 0usize;
    let mut tree = BTreeMap::<String, LayoutNode<'a>>::new();
    for entry in entries {
        total = total
            .checked_add(entry.length)
            .ok_or_else(|| fail("manifest size overflow"))?;
        if total > MAX_RUNTIME_BYTES
            || entry.length > MAX_FILE_BYTES && !policy.allows_fixed_larger_entry(entry)
            || entry.bytes.len() != entry.length
            || entry.path.len() > 384
        {
            return Err(fail("invalid runtime manifest entry size"));
        }
        approved_relative_path(entry.path)?;
        let components: Vec<_> = entry.path.split('/').collect();
        let mut path = PathBuf::new();
        let mut key = String::new();
        for (index, part) in components.iter().enumerate() {
            if index != 0 {
                key.push('/');
            }
            key.push_str(&part.to_ascii_lowercase());
            path.push(part);
            let final_component = index + 1 == components.len();
            match tree.get(&key) {
                Some(LayoutNode::Directory(prior)) if !final_component && prior == &path => {}
                Some(_) => return Err(fail("runtime manifest has a file or directory collision")),
                None if tree.len() >= MAX_LAYOUT_NODES => {
                    return Err(fail("runtime manifest node limit exceeded"))
                }
                None => {
                    let node = if final_component {
                        LayoutNode::File(path.clone(), entry)
                    } else {
                        LayoutNode::Directory(path.clone())
                    };
                    tree.insert(key.clone(), node);
                }
            }
        }
        if Sha256::digest(entry.bytes).as_slice() != entry.sha256 {
            return Err(fail("runtime manifest input hash mismatch"));
        }
    }
    // Case-normalized path prefix sorts before all descendants. The pinned
    // directory ancestors are created before any nested file or directory.
    Ok(tree.into_values().collect())
}

// A newly provisioned, per-operation identity and filesystem workspace.
pub(crate) struct Sandbox {
    profile: Option<Profile>,
    root: Option<Node>,
    runtime_pin: Option<Node>,
    work_pin: Option<Node>,
    root_path: PathBuf,
    runtime: PathBuf,
    work: PathBuf,
    _parents: Vec<Node>,
    runtime_acl: String,
    owner: String,
    package: String,
    runtime_nodes: Vec<(PathBuf, Node)>,
    sealed: bool,
    poisoned: bool,
}
pub(crate) struct LaunchInputs<'a> {
    pub(crate) sid: PSID,
    pub(crate) runtime: &'a Path,
    pub(crate) work: &'a Path,
}
impl Sandbox {
    pub(crate) fn create(trusted_parent: &Path) -> io::Result<Self> {
        let canonical = trusted_parent.canonicalize()?;
        // The caller must pass the canonical local path it owns/trusts. Do not
        // silently canonicalize a caller-supplied junction into another tree.
        if canonical != trusted_parent {
            return Err(fail("sandbox parent must be supplied canonical"));
        }
        let parents = pin_parent(&canonical)?;
        let profile = Profile::create()?;
        let package = sid_text(profile.sid)?;
        let owner = current_owner()?;
        let base = format!("O:{owner}D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{owner})");
        let runtime_acl = format!("{base}(A;OICI;GRGX;;;{package})");
        let root_path = canonical.join(format!("op-{}", uuid::Uuid::new_v4().simple()));
        new_directory(&root_path, &format!("{base}(A;;GRGX;;;{package})"))?;
        let root = Node::open(&root_path, true, true)?;
        let mut provision = Self {
            profile: Some(profile),
            root: Some(root),
            runtime_pin: None,
            work_pin: None,
            runtime: root_path.join("runtime"),
            work: root_path.join("work"),
            root_path,
            _parents: parents,
            runtime_acl,
            owner,
            package,
            runtime_nodes: Vec::new(),
            sealed: false,
            poisoned: false,
        };
        let root = provision.root.as_ref().unwrap();
        root.confirm_identity(&provision.root_path)?;
        root.protected_for(&provision.owner)?;
        for (dir, descriptor, pin) in [
            (
                &provision.runtime,
                provision.runtime_acl.clone(),
                &mut provision.runtime_pin,
            ),
            (
                &provision.work,
                format!(
                    "{base}(A;OICI;0x1301bf;;;{})S:(ML;OICI;NW;;;LW)",
                    provision.package
                ),
                &mut provision.work_pin,
            ),
        ] {
            new_directory(dir, &descriptor)?;
            let info = Node::open(dir, false, true)?;
            info.confirm_identity(dir)?;
            info.protected_for(&provision.owner)?;
            *pin = Some(info);
        }
        Ok(provision)
    }

    pub(crate) fn launch_inputs(&self) -> io::Result<LaunchInputs<'_>> {
        if !self.sealed {
            return Err(fail("sandbox runtime not sealed"));
        }
        Ok(LaunchInputs {
            sid: self
                .profile
                .as_ref()
                .ok_or_else(|| fail("missing sandbox identity"))?
                .sid,
            runtime: &self.runtime,
            work: &self.work,
        })
    }

    pub(crate) fn stage_and_seal(&mut self, entries: &[RuntimeEntry<'_>]) -> io::Result<()> {
        self.stage_with_policy(entries, StagePolicy::Default)
    }

    pub(crate) fn stage_compatible_stock(&mut self, entries: &[RuntimeEntry<'_>]) -> io::Result<()> {
        self.stage_with_policy(entries, StagePolicy::CompatibleStock)
    }

    pub(crate) fn prepare_appcontainer_temp(&self) -> io::Result<()> {
        let p = self.profile.as_ref().ok_or_else(|| fail("missing private profile"))?;
        let label = String::from_utf16(&p.name[..p.name.len() - 1])
            .map_err(|_| fail("invalid private profile label"))?.to_ascii_lowercase();
        let uuid = label.strip_prefix("flow.operation.").ok_or_else(|| fail("wrong private profile label"))?;
        if uuid.len() != 32 || !uuid.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(fail("invalid private profile label"));
        }
        let work = self.work_pin.as_ref().ok_or_else(|| fail("missing work directory"))?;
        work.confirm_identity(&self.work)?;
        let mut path = self.work.clone();
        for part in ["Packages", &label, "AC", "Temp"] {
            path.push(part);
            fs::create_dir(&path)?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn stage_exact_media_qa(&mut self, entries: &[RuntimeEntry<'_>]) -> io::Result<()> {
        if entries.len() != 3
            || !entries
                .iter()
                .any(|entry| entry.path == "ffmpeg.exe" && reviewed_media_binary(entry))
            || !entries
                .iter()
                .any(|entry| entry.path == "ffprobe.exe" && reviewed_media_binary(entry))
            || !entries.iter().any(|entry| {
                entry.path == "offline_media_supervisor.exe" && entry.length <= MAX_FILE_BYTES
            })
        {
            return Err(fail("invalid exact offline media QA tuple"));
        }
        self.stage_with_policy(entries, StagePolicy::MediaQa)
    }

    #[cfg(test)]
    pub(crate) fn stage_exact_deno_qa(&mut self, entries: &[RuntimeEntry<'_>]) -> io::Result<()> {
        if entries.len() != 2
            || !entries.iter().any(reviewed_deno_binary)
            || !entries.iter().any(|entry| {
                entry.path == "offline_media_supervisor.exe" && entry.length <= MAX_FILE_BYTES
            })
        {
            return Err(fail("invalid exact offline Deno QA tuple"));
        }
        self.stage_with_policy(entries, StagePolicy::DenoQa)
    }

    fn stage_with_policy(
        &mut self,
        entries: &[RuntimeEntry<'_>],
        policy: StagePolicy,
    ) -> io::Result<()> {
        if self.sealed || self.poisoned {
            return Err(fail("runtime previously sealed or incompletely written"));
        }
        let plan = plan_runtime(entries, policy)?;
        self.runtime_pin
            .as_ref()
            .ok_or_else(|| fail("missing runtime pin"))?
            .confirm_identity(&self.runtime)?;
        self.work_pin
            .as_ref()
            .ok_or_else(|| fail("missing work pin"))?
            .confirm_identity(&self.work)?;

        // Fail closed on any less-than-complete write. No launch inputs
        // exist until the entire exact plan is present, verified, and pinned.
        self.poisoned = true;
        for node in plan {
            let (path, pinned) = match node {
                LayoutNode::Directory(path) => {
                    let path = self.runtime.join(path);
                    new_directory(&path, &self.runtime_acl)?;
                    let directory = Node::open(&path, false, true)?;
                    if !directory.plain_directory() {
                        return Err(fail("runtime manifest directory is not plain"));
                    }
                    directory.protected_for(&self.owner)?;
                    (path, directory)
                }
                LayoutNode::File(path, entry) => {
                    let path = self.runtime.join(path);
                    let mut dst = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                        .share_mode(0)
                        .open(&path)?;
                    dst.write_all(entry.bytes)?;
                    dst.sync_all()?;
                    drop(dst);
                    // No new write/delete opens while this read pin is live.
                    let file = Node::open_inner(&path, false, true, FILE_SHARE_READ)?;
                    if !file.plain_file() {
                        return Err(fail(
                            "runtime manifest file is not a plain single-link file",
                        ));
                    }
                    file.verify_acl(&self.owner, Some(&self.package))?;
                    if file.read_digest(entry.length)? != entry.sha256 {
                        return Err(fail("runtime file read-back hash mismatch"));
                    }
                    (path, file)
                }
            };
            pinned.confirm_identity(&path)?;
            self.runtime_nodes.push((path, pinned));
        }
        self.verify_exact_runtime_layout()?;
        self.sealed = true;
        self.poisoned = false;
        Ok(())
    }

    fn verify_exact_runtime_layout(&self) -> io::Result<()> {
        let expected = self
            .runtime_nodes
            .iter()
            .map(|(path, node)| (path.as_path(), node))
            .collect::<BTreeMap<_, _>>();
        let mut directories = vec![self.runtime.clone()];
        let mut seen = 0usize;
        while let Some(dir) = directories.pop() {
            for entry in fs::read_dir(&dir)? {
                let path = entry?.path();
                let pinned = expected
                    .get(path.as_path())
                    .ok_or_else(|| fail("runtime contains an unmanifested entry"))?;
                seen += 1;
                if seen > expected.len() {
                    return Err(fail("runtime layout changed during verification"));
                }
                pinned.confirm_identity(&path)?;
                if pinned.plain_directory() {
                    directories.push(path);
                }
            }
        }
        if seen != expected.len() {
            return Err(fail("runtime manifest entries are missing"));
        }
        Ok(())
    }

    // Caller must end child/job before cleanup. The direct Rust launcher owns
    // that lifetime; this disabled helper is not called by Flow.
    pub(crate) fn finish(mut self) -> io::Result<()> {
        self.cleanup()
    }

    fn cleanup(&mut self) -> io::Result<()> {
        let profile = self.profile.take().map(|mut profile| profile.remove());
        let filesystem = (|| {
            if let Some(root) = self.root.take() {
                root.confirm_identity(&self.root_path)?;
                for (path, pin) in &self.runtime_nodes {
                    pin.confirm_identity(path)?;
                }
                self.runtime_nodes.clear();
                if let Some(runtime) = self.runtime_pin.take() {
                    runtime.confirm_identity(&self.runtime)?;
                }
                if let Some(work) = self.work_pin.take() {
                    work.confirm_identity(&self.work)?;
                }
                let mut max_items = 20000;
                remove_tree(&self.root_path, root, &mut max_items, 0)?;
            }
            Ok(())
        })();
        profile.unwrap_or(Ok(())).and(filesystem)
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broker_extractor_launch::launch;
    use std::{io::Read, process::Command};
    use windows_sys::Win32::System::Pipes::CreatePipe;

    const CHILD: &str = r#"
use std::{fs, io::{self, Write}, path::PathBuf};
fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let (trusted, marker, work) = (&args[0], &args[1], &args[2]);
    assert_eq!(fs::read(trusted).unwrap(), b"owned-read-only-fixture");
    let ordinary_write = fs::write(trusted, b"cannot-write");
    assert_eq!(ordinary_write.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    for key in ["TEMP", "TMP", "USERPROFILE", "LOCALAPPDATA"] {
        let path = PathBuf::from(std::env::var_os(key).unwrap()).canonicalize()
            .unwrap_or_else(|_| PathBuf::from(std::env::var_os(key).unwrap()));
        assert!(path.starts_with(work), "disposable {key} path must remain in work");
    }
    fs::write(marker, b"owned-writable-fixture").unwrap();
    io::stdout().write_all(b"sandbox-acls-ok").unwrap();
}
"#;

    fn pipe() -> (OwnedHandle, OwnedHandle) {
        let (mut reader, mut writer) = (null_mut(), null_mut());
        // SAFETY: legitimate local noninheritable test endpoints, no child yet.
        assert_ne!(
            unsafe { CreatePipe(&mut reader, &mut writer, null(), 1024) },
            0
        );
        (own(reader).unwrap(), own(writer).unwrap())
    }

    #[test]
    #[ignore = "requires desktop Windows and a trusted local rustc"]
    fn owned_windows_sandbox_allows_only_designated_writes() {
        let anchor = tempfile::Builder::new()
            .prefix("flow-sandbox-base-")
            .tempdir()
            .unwrap();
        let scoped = anchor.path().canonicalize().unwrap();
        if scoped.parent() != Some(std::env::temp_dir().canonicalize().unwrap().as_path()) {
            let _retained = anchor.keep();
            panic!("unexpected Windows QA anchor");
        }
        let source = scoped.join("child.rs");
        fs::write(&source, CHILD).unwrap();
        let binary = scoped.join("fixture-input.exe");
        assert!(Command::new("rustc.exe")
            .arg("--edition=2024")
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success());
        let exe_bytes = fs::read(&binary).unwrap();
        let mut sandbox = Sandbox::create(&scoped).expect("create isolated operation workspace");
        assert!(sandbox.launch_inputs().is_err());
        let fixture_bytes = b"owned-read-only-fixture";
        let fixture = |path| RuntimeEntry {
            path,
            bytes: fixture_bytes,
            length: fixture_bytes.len(),
            sha256: Sha256::digest(fixture_bytes).into(),
        };
        let mut bad = fixture("Lib/qa/rejected.txt");
        bad.sha256 = [0; 32];
        assert!(sandbox.stage_and_seal(&[bad]).is_err());
        let mut wrong_length = fixture("Lib/qa/length.txt");
        wrong_length.length += 1;
        assert!(sandbox.stage_and_seal(&[wrong_length]).is_err());
        assert!(sandbox
            .stage_and_seal(&[fixture("Lib/one.txt"), fixture("lib/two.txt")])
            .is_err());
        assert!(!sandbox.runtime.join("Lib").exists());
        assert!(sandbox.launch_inputs().is_err());

        let marker = sandbox.work.join("new-marker.txt");
        let txt = sandbox.runtime.join("Lib").join("qa").join("pinned.txt");
        let exe = sandbox.runtime.join("fixture.exe");
        sandbox
            .stage_and_seal(&[
                fixture("Lib/qa/pinned.txt"),
                fixture("Lib/qa/peer.txt"),
                fixture("Lib/assets/data.txt"),
                RuntimeEntry {
                    path: "fixture.exe",
                    bytes: &exe_bytes,
                    length: exe_bytes.len(),
                    sha256: Sha256::digest(&exe_bytes).into(),
                },
            ])
            .expect("stage and seal exact benign hierarchical runtime");
        assert!(sandbox
            .stage_and_seal(&[fixture("Lib/after-seal.txt")])
            .is_err());
        assert!(!sandbox.runtime.join("Lib").join("after-seal.txt").exists());
        let parts = sandbox.launch_inputs().unwrap();
        let (child_read, _input) = pipe();
        let (output, child_write) = pipe();
        // SAFETY: exact disposable identity, verified staging, immutable
        // runtime and owned work directories; no concurrent broad spawn.
        let child = unsafe {
            launch(
                parts.sid,
                &exe,
                parts.runtime,
                parts.work,
                &[txt.as_os_str(), marker.as_os_str(), parts.work.as_os_str()],
                child_read,
                child_write,
            )
        }
        .expect("launch synthetic sandbox child");
        let code = child.wait(10000).unwrap();
        drop(child);
        let mut data = Vec::new();
        fs::File::from(output).read_to_end(&mut data).unwrap();
        assert_eq!(
            code,
            Some(0),
            "fixture diagnostic: {}",
            String::from_utf8_lossy(&data)
        );
        assert_eq!(data, b"sandbox-acls-ok");
        assert_eq!(fs::read(&txt).unwrap(), fixture_bytes);
        assert_eq!(fs::read(&marker).unwrap(), b"owned-writable-fixture");
        let path = sandbox.root_path.clone();
        sandbox
            .finish()
            .expect("owned sandbox profile and root cleanly disposed");
        assert!(!path.exists());
        // Source artifacts are separate from provisioned files. No user files.
        assert_eq!(fs::read(&binary).unwrap(), exe_bytes);
        if anchor.path().canonicalize().ok().as_ref() != Some(&scoped) {
            let _retained = anchor.keep();
            panic!("QA anchor changed before cleanup");
        }
        anchor.close().unwrap();
    }
}
