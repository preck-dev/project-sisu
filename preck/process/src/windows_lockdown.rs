// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The pieces of the Windows lockdown (issue #96, `docs/design/process-lockdown-windows.md`),
//! each applied through the hook of this crate.
//!
//! **Nothing here has been audited.** `--sandbox` uses the shape that the design proposes
//! ([`WindowsLockdown::TURNED_ON`], issue #945; section 5.15 says what it holds and what it does
//! not). The probe puts other pieces on a child of its own, alone and together.
//!
//! A [`WindowsLockdown`] is one token and any of the other pieces:
//!
//! * `low`: a copy of the token of the first process without its privileges, set to low
//!   integrity before the child is made. The test token of issue #91 is at the same level, but
//!   keeps the privileges and is lowered from outside once the child exists.
//! * `restricted`: a restricted token that a program can start under by itself. Every group but
//!   Everyone, Users, Interactive and the logon session is for denying only, the privileges are
//!   deleted, and access is also checked against Users, Everyone, the restricted code
//!   identifier and the logon session. Low integrity.
//! * `lockdown`: a restricted token that can open nothing. The user and every group but the
//!   logon session are for denying only, the privileges are deleted, and access is also checked
//!   against the null identifier, which nothing grants anything to. The child's first thread
//!   starts under a second token with the access of the first process (its identifiers, and no
//!   privileges), and gives it up in `enter`. Low integrity.
//! * `appcontainer`: an AppContainer of its own for each child, with no capabilities.
//! * `lpac`: the same, as a less privileged AppContainer.
//! * `on-restricted`, with `appcontainer`: the container is made on top of the token
//!   `restricted`, so that both the container's checks and the restricted token's apply. In
//!   the probe such a child did not start (access denied).
//! * `lpac-com`, `lpac-media`, `registry-read`, with an AppContainer: the capabilities of
//!   Windows that are called `lpacCom`, `lpacMedia` and `registryRead`. These four are for the
//!   probe of issue #2850; no lockdown that is turned on names them.
//! * `profile`, with an AppContainer: Windows is told of the container before the child is made
//!   (a profile: an entry in the user's registry and a folder), and told to forget it when the
//!   launcher lets go of the child. In the probe a child in an AppContainer did not start
//!   without one.
//! * `untrusted`, with a token that is not an AppContainer's: the child lowers itself to
//!   untrusted integrity in `enter`.
//! * `job`: a job object for each child: one process at most, and no dialogue when it crashes.
//! * `job-ui`, with `job`: the job's limits on the window system (the clipboard, other
//!   programs' windows, the desktop, system settings).
//! * `policies`: the mitigation policies that any program can run under: address space
//!   randomisation in its three forms, no extension points, no images from other machines or
//!   with a low label, and a heap that ends the process when it is corrupt.
//! * `no-new-code`: the ban on new machine code (`ProhibitDynamicCode`).
//! * `no-win32k`: no calls into the window system's kernel half.
//! * `microsoft-only`: only images that Microsoft signed can be loaded.
//! * `system-fonts`: only the system's fonts can be loaded by the system's font code.
//! * `no-child`: the child may not make processes (a property of its token).
//! * `strict-handles`: a handle that is not one ends the process; set by the child in `enter`.
//! * `desktop`: the child is made on a desktop that is not the first process's, one for all
//!   children (issue #944).
//!
//! No token that this module makes has a privilege, the starting token included (issue #944).
//! The token of an AppContainer is the one that Windows makes, which this module does not
//! change.
//!
//! Where each is put on:
//!
//! 1. [`Lockdown::prepare`], in the first process: the first process labels itself so that a
//!    lower integrity level cannot open it, as for the test token, and the child is told through
//!    its environment which pieces it is to find itself under.
//! 2. [`Lockdown::start`]: the child is made here and not by Rust's `Command`, suspended, with
//!    its token, the exact list of handles that it inherits, and the policies.
//! 3. [`Lockdown::adopt`]: for `lockdown`, the token that the first thread starts under; then
//!    the job. Then the first process **asks Windows** about the child (its token, its
//!    integrity level, each policy, and, with the handle of the job that it has just made,
//!    whether the child is in that job and what the job's limits are), and only then lets its
//!    first thread run. A piece that is not there fails the start, and the child is ended
//!    without having run.
//! 4. [`Lockdown::enter`], in the child, on its first thread: `untrusted`, `strict-handles`,
//!    then the child asks Windows the same questions about itself, and last it gives up the
//!    starting token. The child has no handle of its job, so it asks for the limits of the
//!    innermost job that it is in, and they have to be those of a child's own job.
//!
//! "Is the process in a job" is not one of the questions. The answer is yes for every child
//! that the launcher starts, whatever this module does, because the launcher has put it in the
//! job of issue #87 before; and it is yes for everything that runs inside another program's
//! job, as on a runner of the automated checks.
//!
//! Three things are set with a call whose failure stops the start, and are not asked about
//! afterwards: the policy of the heap, the AppContainer's profile, and the list of handles
//! that is inherited. The desktop is asked about by the child, and only where the window system
//! is loaded in it: a process without it is on no desktop yet.

use std::borrow::Cow;
use std::os::windows::io::{AsHandle, AsRawHandle, OwnedHandle, RawHandle};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::{io, mem, ptr, slice};

use windows_sys::Win32::Foundation::{
    ERROR_DYNAMIC_CODE_BLOCKED, ERROR_INSUFFICIENT_BUFFER, ERROR_NO_TOKEN, GENERIC_ALL,
    GetLastError, LUID, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    EXPLICIT_ACCESS_W, GRANT_ACCESS, SetEntriesInAclW, TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN,
};
use windows_sys::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeleteAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
};
use windows_sys::Win32::Security::{
    ACL, CreateRestrictedToken, CreateWellKnownSid, DeriveCapabilitySidsFromName, DuplicateTokenEx,
    EqualSid, FreeSid, GetTokenInformation, IsTokenRestricted, LUID_AND_ATTRIBUTES, PSID,
    RevertToSelf, SID_AND_ATTRIBUTES, SecurityImpersonation, SetTokenInformation,
    TOKEN_ADJUST_DEFAULT, TOKEN_ALL_ACCESS, TOKEN_ASSIGN_PRIMARY, TOKEN_DEFAULT_DACL,
    TOKEN_DUPLICATE, TOKEN_GROUPS, TOKEN_INFORMATION_CLASS, TOKEN_PRIVILEGES, TOKEN_QUERY,
    TOKEN_TYPE, TOKEN_USER, TokenDefaultDacl, TokenGroups, TokenImpersonation,
    TokenImpersonationLevel, TokenIsAppContainer, TokenPrimary, TokenPrivileges, TokenUser,
    WELL_KNOWN_SID_TYPE, WinBuiltinUsersSid, WinInteractiveSid, WinLowLabelSid, WinNullSid,
    WinRestrictedCodeSid, WinUntrustedLabelSid, WinWorldSid,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_PRIORITY_CLASS,
    JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOB_OBJECT_LIMIT_PROCESS_TIME, JOB_OBJECT_UILIMIT_DESKTOP,
    JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS,
    JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES, JOB_OBJECT_UILIMIT_READCLIPBOARD,
    JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS, JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
    JOBOBJECT_BASIC_UI_RESTRICTIONS, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicUIRestrictions, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject,
};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE,
    PAGE_READWRITE, VirtualAlloc, VirtualFree, VirtualProtect,
};
use windows_sys::Win32::System::Threading::{
    BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetCurrentThread, GetProcessMitigationPolicy,
    OpenThreadToken, PROCESS_MITIGATION_POLICY, ProcessASLRPolicy, ProcessChildProcessPolicy,
    ProcessDynamicCodePolicy, ProcessExtensionPointDisablePolicy, ProcessFontDisablePolicy,
    ProcessImageLoadPolicy, ProcessSignaturePolicy, ProcessStrictHandleCheckPolicy,
    ProcessSystemCallDisablePolicy, ResumeThread, SetProcessMitigationPolicy, SetThreadToken,
};

use crate::kind::ChildKind;
use crate::lockdown::{Inherited, Lockdown};
use crate::process::{ChildProcess, is_not_running};
use crate::system_decoder_lockdown::{self, SystemDecoderLockdown};
use crate::windows::{
    WindowsTestToken, integrity_level, open_token, owned, refuse_lower_levels, set_integrity_level,
};
use crate::windows_create::{Creation, create};
use crate::windows_desktop;

/// The environment variable by which the first process tells a child under `desktop` the name of
/// the desktop that it was made on.
const DESKTOP_VARIABLE: &str = "PRECK_WINDOWS_DESKTOP";

/// The attribute that marks a group of a token as its integrity level (`SE_GROUP_INTEGRITY`).
const INTEGRITY_GROUP: u32 = 0x20;

/// The mark of a capability that an AppContainer has (`SE_GROUP_ENABLED`).
const CAPABILITY_ENABLED: u32 = 0x04;

/// The attributes that mark a group of a token as its logon session (`SE_GROUP_LOGON_ID`).
const LOGON_GROUP: u32 = 0xC000_0000;

/// The untrusted integrity level (`SECURITY_MANDATORY_UNTRUSTED_RID`).
const UNTRUSTED: u32 = 0;

/// The limits of the job that a child gets for itself (`job`): one process at most, and no
/// dialogue when it crashes.
const LIMITS_OF_A_CHILDS_JOB: u32 =
    JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;

/// The limits of that job on the window system (`job-ui`): every one that a job has.
const LIMITS_ON_THE_WINDOW_SYSTEM: u32 = JOB_OBJECT_UILIMIT_DESKTOP |
    JOB_OBJECT_UILIMIT_DISPLAYSETTINGS |
    JOB_OBJECT_UILIMIT_EXITWINDOWS |
    JOB_OBJECT_UILIMIT_GLOBALATOMS |
    JOB_OBJECT_UILIMIT_HANDLES |
    JOB_OBJECT_UILIMIT_READCLIPBOARD |
    JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS |
    JOB_OBJECT_UILIMIT_WRITECLIPBOARD;

/// The token that a child runs under.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Token {
    Low,
    Restricted,
    Lockdown,
    AppContainer,
    LessPrivilegedAppContainer,
}

impl Token {
    const ALL: [(Token, &'static str); 5] = [
        (Token::Low, "low"),
        (Token::Restricted, "restricted"),
        (Token::Lockdown, "lockdown"),
        (Token::AppContainer, "appcontainer"),
        (Token::LessPrivilegedAppContainer, "lpac"),
    ];

    fn is_app_container(self) -> bool {
        matches!(
            self,
            Token::AppContainer | Token::LessPrivilegedAppContainer
        )
    }

    fn is_restricted(self) -> bool {
        matches!(self, Token::Restricted | Token::Lockdown)
    }
}

/// The pieces other than the token, by the names that a description uses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Piece {
    Untrusted,
    Job,
    JobUi,
    Policies,
    NoNewCode,
    NoWin32k,
    MicrosoftOnly,
    SystemFonts,
    NoChild,
    StrictHandles,
    Profile,
    Desktop,
    OnRestricted,
    LpacCom,
    LpacMedia,
    RegistryRead,
}

impl Piece {
    const ALL: [(Piece, &'static str); 16] = [
        (Piece::Untrusted, "untrusted"),
        (Piece::Job, "job"),
        (Piece::JobUi, "job-ui"),
        (Piece::Policies, "policies"),
        (Piece::NoNewCode, "no-new-code"),
        (Piece::NoWin32k, "no-win32k"),
        (Piece::MicrosoftOnly, "microsoft-only"),
        (Piece::SystemFonts, "system-fonts"),
        (Piece::NoChild, "no-child"),
        (Piece::StrictHandles, "strict-handles"),
        (Piece::Profile, "profile"),
        (Piece::Desktop, "desktop"),
        (Piece::OnRestricted, "on-restricted"),
        (Piece::LpacCom, "lpac-com"),
        (Piece::LpacMedia, "lpac-media"),
        (Piece::RegistryRead, "registry-read"),
    ];

    /// The capability of Windows that the piece gives an AppContainer, by Windows' name for it.
    const CAPABILITIES: [(Piece, &'static str); 3] = [
        (Piece::LpacCom, "lpacCom"),
        (Piece::LpacMedia, "lpacMedia"),
        (Piece::RegistryRead, "registryRead"),
    ];
}

/// One mitigation policy, as Windows reports it for a process: the name that this crate gives
/// it, the class to ask for, and the bit that says that it is on.
struct Policy {
    name: &'static str,
    class: PROCESS_MITIGATION_POLICY,
    bit: u32,
    /// The piece that turns it on.
    piece: Piece,
}

const POLICIES: [Policy; 12] = [
    Policy {
        name: "bottom-up randomisation",
        class: ProcessASLRPolicy,
        bit: 0x1,
        piece: Piece::Policies,
    },
    Policy {
        name: "images are always moved",
        class: ProcessASLRPolicy,
        bit: 0x2,
        piece: Piece::Policies,
    },
    Policy {
        name: "high-entropy randomisation",
        class: ProcessASLRPolicy,
        bit: 0x4,
        piece: Piece::Policies,
    },
    Policy {
        name: "no extension points",
        class: ProcessExtensionPointDisablePolicy,
        bit: 0x1,
        piece: Piece::Policies,
    },
    Policy {
        name: "no images from other machines",
        class: ProcessImageLoadPolicy,
        bit: 0x1,
        piece: Piece::Policies,
    },
    Policy {
        name: "no images with a low label",
        class: ProcessImageLoadPolicy,
        bit: 0x2,
        piece: Piece::Policies,
    },
    Policy {
        name: "no new machine code",
        class: ProcessDynamicCodePolicy,
        bit: 0x1,
        piece: Piece::NoNewCode,
    },
    Policy {
        name: "no Win32k calls",
        class: ProcessSystemCallDisablePolicy,
        bit: 0x1,
        piece: Piece::NoWin32k,
    },
    Policy {
        name: "Microsoft-signed images only",
        class: ProcessSignaturePolicy,
        bit: 0x1,
        piece: Piece::MicrosoftOnly,
    },
    Policy {
        name: "system fonts only",
        class: ProcessFontDisablePolicy,
        bit: 0x1,
        piece: Piece::SystemFonts,
    },
    Policy {
        name: "no child processes",
        class: ProcessChildProcessPolicy,
        bit: 0x1,
        piece: Piece::NoChild,
    },
    Policy {
        name: "strict handle checks",
        class: ProcessStrictHandleCheckPolicy,
        bit: 0x1,
        piece: Piece::StrictHandles,
    },
];

/// The bits of the first number of `PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY`, each "always on"
/// (`PROCESS_CREATION_MITIGATION_POLICY_*_ALWAYS_ON` in Windows' headers). The Rust bindings do
/// not have them.
mod at_creation {
    pub(super) const IMAGES_ARE_ALWAYS_MOVED: u64 = 0x1 << 8;
    pub(super) const HEAP_ENDS_WHEN_CORRUPT: u64 = 0x1 << 12;
    pub(super) const BOTTOM_UP_RANDOMISATION: u64 = 0x1 << 16;
    pub(super) const HIGH_ENTROPY_RANDOMISATION: u64 = 0x1 << 20;
    pub(super) const NO_WIN32K_CALLS: u64 = 0x1 << 28;
    pub(super) const NO_EXTENSION_POINTS: u64 = 0x1 << 32;
    pub(super) const NO_NEW_MACHINE_CODE: u64 = 0x1 << 36;
    pub(super) const MICROSOFT_SIGNED_ONLY: u64 = 0x1 << 44;
    pub(super) const SYSTEM_FONTS_ONLY: u64 = 0x1 << 48;
    pub(super) const NO_IMAGES_FROM_OTHER_MACHINES: u64 = 0x1 << 52;
    pub(super) const NO_IMAGES_WITH_A_LOW_LABEL: u64 = 0x1 << 56;
}

/// Pieces of the Windows lockdown, to be tried. See the module's documentation, and note its
/// first paragraph.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WindowsLockdown {
    token: Token,
    pieces: Vec<Piece>,
    budget: Option<JobBudget>,
}

/// What the job of a child holds it to beyond the limits of every child's job (issue #1990): the
/// memory that it commits and, for a compiler, its processor time in its own code. A child with a
/// limit on that time also runs below normal priority.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct JobBudget {
    pub(crate) memory: u64,
    /// `None` for a child that runs for as long as it is wanted, as a media process does; it
    /// also keeps its priority.
    pub(crate) cpu_seconds: Option<u64>,
}

impl JobBudget {
    /// The memory, as a job is given it.
    fn memory_limit(&self) -> usize {
        usize::try_from(self.memory).unwrap_or(usize::MAX)
    }

    /// The processor time, as a job is given it: in units of 100 nanoseconds.
    fn processor_time_limit(&self) -> Option<i64> {
        self.cpu_seconds
            .map(|seconds| i64::try_from(seconds.saturating_mul(10_000_000)).unwrap_or(i64::MAX))
    }
}

impl WindowsLockdown {
    /// The environment variable in which `prepare` tells a child the pieces that it was made
    /// under: a token and any of the other pieces, with commas between them. **`--sandbox` does
    /// not read it** (issue #945): it is always the pieces of
    /// [`TURNED_ON`](WindowsLockdown::TURNED_ON), whatever the environment of the first
    /// process says. The probe's child reads it, to know what to find itself under. The one
    /// exception (issue #2828): a media process reads it in `enter`, where the first process set
    /// it to exactly the pieces of `SystemDecoderLockdown`. The first process's own variable
    /// still changes nothing.
    pub const VARIABLE: &'static str = "PRECK_WINDOWS_LOCKDOWN";

    /// The pieces that are turned on: what `--sandbox` puts on a content process. Since issue
    /// #945 this is the lockdown that the design
    /// proposes (`docs/design/process-lockdown-windows.md`, section 5.15): the token that can
    /// open nothing, untrusted integrity, a job of the child's own with its limits on the
    /// window system, the general policies, no calls into the window system's kernel half,
    /// the system's fonts only, no child processes, strict handle checks and a desktop that is
    /// not the first process's. An engine that makes no machine code at run time gets the ban
    /// on new machine code too (the crate's feature `engine-makes-machine-code`, which Servo's
    /// `js_jit` turns on).
    ///
    /// **Nobody has audited it** (section 8 of that note), and the first process does not yet
    /// check everything that a content process asks it for.
    ///
    /// The probe (`tests/windows_lockdown.rs`) starts a child as `--sandbox` does and requires
    /// of it what the pieces refuse. `preck-headless smoke --sandbox` has its own copy of the
    /// list, and reads from outside what Windows says of servoshell's content processes.
    pub const TURNED_ON: &'static str = if cfg!(feature = "engine-makes-machine-code") {
        "lockdown,untrusted,job,job-ui,policies,no-win32k,system-fonts,no-child,strict-handles,desktop"
    } else {
        "lockdown,untrusted,job,job-ui,policies,no-new-code,no-win32k,system-fonts,no-child,\
         strict-handles,desktop"
    };

    /// The lockdown that `description` names: the names of pieces with commas between them, in
    /// any order. At most one may be a token; with none it is `low`. A name that is not a
    /// piece, and a combination that means nothing, is an error.
    pub fn from_description(description: &str) -> io::Result<WindowsLockdown> {
        let invalid = |reason: String| io::Error::new(io::ErrorKind::InvalidInput, reason);
        let mut token = None;
        let mut pieces = Vec::new();
        for name in description.split(',').map(str::trim) {
            if let Some(&(named, _)) = Token::ALL.iter().find(|(_, known)| *known == name) {
                if token.replace(named).is_some() {
                    return Err(invalid(format!(
                        "{description:?} names two tokens, and a process has one"
                    )));
                }
            } else if let Some(&(named, _)) = Piece::ALL.iter().find(|(_, known)| *known == name) {
                if !pieces.contains(&named) {
                    pieces.push(named);
                }
            } else {
                let known: Vec<&str> = Token::ALL
                    .iter()
                    .map(|(_, name)| *name)
                    .chain(Piece::ALL.iter().map(|(_, name)| *name))
                    .collect();
                return Err(invalid(format!(
                    "{name:?} is no piece of the Windows lockdown; the pieces are {}",
                    known.join(", ")
                )));
            }
        }
        let token = token.unwrap_or(Token::Low);
        if pieces.contains(&Piece::Untrusted) && token.is_app_container() {
            return Err(invalid(
                "Windows sets the integrity level of an AppContainer, so `untrusted` cannot be \
                 combined with one"
                    .to_owned(),
            ));
        }
        if pieces.contains(&Piece::Profile) && !token.is_app_container() {
            return Err(invalid(
                "`profile` is the profile of an AppContainer, so it needs `appcontainer` or `lpac`"
                    .to_owned(),
            ));
        }
        let capability =
            |piece: &Piece| Piece::CAPABILITIES.iter().any(|(known, _)| known == piece);
        if pieces.iter().any(capability) && !token.is_app_container() {
            return Err(invalid(
                "`lpac-com`, `lpac-media` and `registry-read` are capabilities of an \
                 AppContainer, so they need `appcontainer` or `lpac`"
                    .to_owned(),
            ));
        }
        if pieces.contains(&Piece::OnRestricted) && token != Token::AppContainer {
            return Err(invalid(
                "`on-restricted` puts the restricted token under an AppContainer, so it needs \
                 `appcontainer`"
                    .to_owned(),
            ));
        }
        if pieces.contains(&Piece::JobUi) && !pieces.contains(&Piece::Job) {
            return Err(invalid(
                "`job-ui` is a limit of the job, so it needs `job`".to_owned(),
            ));
        }
        Ok(WindowsLockdown {
            token,
            pieces,
            budget: None,
        })
    }

    /// The same lockdown with a budget, which the piece `job` holds.
    pub(crate) fn with_budget(mut self, budget: JobBudget) -> WindowsLockdown {
        self.budget = Some(budget);
        self
    }

    /// The names of the pieces, as [`from_description`](WindowsLockdown::from_description)
    /// reads them.
    pub fn description(&self) -> String {
        let token = Token::ALL
            .iter()
            .find(|(token, _)| *token == self.token)
            .map(|(_, name)| *name);
        let pieces = Piece::ALL
            .iter()
            .filter(|(piece, _)| self.has(*piece))
            .map(|(_, name)| *name);
        token
            .into_iter()
            .chain(pieces)
            .collect::<Vec<_>>()
            .join(",")
    }

    /// The lockdown that the environment variable [`VARIABLE`](WindowsLockdown::VARIABLE)
    /// names, if it is set: in a child, what the first process told it.
    pub fn from_environment() -> Option<io::Result<WindowsLockdown>> {
        let description = std::env::var_os(WindowsLockdown::VARIABLE)?;
        Some(match description.to_str() {
            Some(description) => WindowsLockdown::from_description(description),
            None => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the value is not text",
            )),
        })
    }

    /// What Windows says about the process that calls this: its integrity level, whether its
    /// token is restricted or an AppContainer, whether it is in any job, which mitigation
    /// policies are on, and the limits of the innermost job that it is in. Each is a name and
    /// an answer in words. An answer that cannot be had says so, with Windows' error code: a
    /// process under the `lockdown` token cannot open its own token.
    ///
    /// "In any job" says little: a child of the launcher is always in the job of issue #87.
    /// The limits are what tells a job of the child's own (`job`) from that one: a child's own
    /// job has one process at most, and on the window system (`job-ui`) every limit that a job
    /// has.
    pub fn about_this_process() -> Vec<(String, String)> {
        // SAFETY: `GetCurrentProcess` returns a number that always means this process.
        #[allow(unsafe_code)]
        let this_process = unsafe { GetCurrentProcess() };
        let mut facts = about(this_process);
        let limits = JobLimits::of(ptr::null_mut());
        facts.push((
            "limits of the innermost job".to_owned(),
            match &limits {
                Ok(limits) => limits.in_words(),
                Err(error) => unreadable(error),
            },
        ));
        facts.push((
            "limits of the innermost job on the window system".to_owned(),
            match &limits {
                Ok(limits) => format!("{:#x}", limits.window_system),
                Err(error) => unreadable(error),
            },
        ));
        facts
    }

    /// The same about a child, asked from outside, but for the limits of its job: Windows
    /// gives those to the process itself or to whoever holds the job's handle, and this
    /// lockdown lets go of that handle once it has let the child run.
    pub fn about_child(child: &ChildProcess) -> Vec<(String, String)> {
        about(child.as_raw_handle())
    }

    /// The pieces for a child of `kind`. A media process is under the ban on new machine code
    /// also where the engine makes machine code: it holds no engine (issue #2764).
    fn for_kind(&self, kind: ChildKind) -> Cow<'_, WindowsLockdown> {
        if kind != ChildKind::Media || self.has(Piece::NoNewCode) {
            return Cow::Borrowed(self);
        }
        let mut lockdown = self.clone();
        lockdown.pieces.push(Piece::NoNewCode);
        Cow::Owned(lockdown)
    }

    fn has(&self, piece: Piece) -> bool {
        self.pieces.contains(&piece)
    }

    /// Whether the child's token is a restricted one, with or without an AppContainer on it.
    fn is_restricted(&self) -> bool {
        self.token.is_restricted() || self.has(Piece::OnRestricted)
    }

    /// Windows' names for the capabilities that the pieces give an AppContainer.
    fn capability_names(&self) -> Vec<&'static str> {
        Piece::CAPABILITIES
            .iter()
            .filter(|(piece, _)| self.has(*piece))
            .map(|(_, name)| *name)
            .collect()
    }

    /// The integrity level that a child ends up at.
    fn level(&self) -> u32 {
        if self.has(Piece::Untrusted) {
            UNTRUSTED
        } else {
            WindowsTestToken::LEVEL
        }
    }

    /// The policies that are given when the child is made.
    fn policies_at_creation(&self) -> [u64; 2] {
        let mut first = 0;
        if self.has(Piece::Policies) {
            first |= at_creation::IMAGES_ARE_ALWAYS_MOVED |
                at_creation::HEAP_ENDS_WHEN_CORRUPT |
                at_creation::BOTTOM_UP_RANDOMISATION |
                at_creation::HIGH_ENTROPY_RANDOMISATION |
                at_creation::NO_EXTENSION_POINTS |
                at_creation::NO_IMAGES_FROM_OTHER_MACHINES |
                at_creation::NO_IMAGES_WITH_A_LOW_LABEL;
        }
        if self.has(Piece::NoNewCode) {
            first |= at_creation::NO_NEW_MACHINE_CODE;
        }
        if self.has(Piece::NoWin32k) {
            first |= at_creation::NO_WIN32K_CALLS;
        }
        if self.has(Piece::MicrosoftOnly) {
            first |= at_creation::MICROSOFT_SIGNED_ONLY;
        }
        if self.has(Piece::SystemFonts) {
            first |= at_creation::SYSTEM_FONTS_ONLY;
        }
        [first, 0]
    }

    /// Whether `limits` are those of the job that this lockdown asks for: a child's own job,
    /// which holds it to the budget if there is one. If not, what they are, in words.
    fn must_be_those_of_its_job(&self, limits: &JobLimits) -> Result<(), String> {
        limits.must_be_those_of_a_childs_job(self.has(Piece::JobUi))?;
        match self.budget {
            Some(budget) => limits.must_hold_to(budget),
            None => Ok(()),
        }
    }

    /// Ask Windows whether what was asked for is on `process`: an error names the first thing
    /// that is not. `entered` says whether the child's own part has run, which is when the
    /// pieces that the child puts on itself can be expected; then `process` is the process
    /// that calls this. Before that, in the first process, `job` is the job that was made for
    /// the child, if one was.
    fn check(
        &self,
        process: RawHandle,
        token: &OwnedHandle,
        entered: bool,
        job: Option<&OwnedHandle>,
    ) -> io::Result<()> {
        let missing = |what: String| io::Error::other(format!("Windows says that {what}"));

        let in_container = token_number(token, TokenIsAppContainer)? != 0;
        if in_container != self.token.is_app_container() {
            return Err(missing(format!(
                "the token is {}an AppContainer's",
                if in_container { "" } else { "not " }
            )));
        }
        let restricted = is_restricted(token);
        if restricted != self.is_restricted() {
            return Err(missing(format!(
                "the token is {}restricted",
                if restricted { "" } else { "not " }
            )));
        }
        if !in_container {
            let privileges = privileges_of(token)?.len();
            if privileges != 0 {
                return Err(missing(format!("the token holds {privileges} privileges")));
            }
        }
        let level = integrity_level(token)?;
        let expected = if entered {
            self.level()
        } else {
            WindowsTestToken::LEVEL
        };
        if level != expected {
            return Err(missing(format!(
                "the integrity level is {level:#x} and not {expected:#x}"
            )));
        }
        for policy in &POLICIES {
            let on_the_child_only = policy.piece == Piece::StrictHandles;
            if self.has(policy.piece) && (entered || !on_the_child_only) {
                let flags = policy_flags(process, policy.class)?;
                if flags & policy.bit == 0 {
                    return Err(missing(format!(
                        "the policy \"{}\" is not on (its flags are {flags:#x})",
                        policy.name
                    )));
                }
            }
        }
        if self.has(Piece::Job) {
            // Not "is the process in a job": under the launcher that is always so, because of
            // the job of issue #87. The question is about the job of the child's own.
            let limits = if entered {
                // The child holds no handle of its job. It asks for the limits of the
                // innermost job that it is in, which is its own if the first process made one
                // and put it in: that happens after the launcher has put it in the job of
                // issue #87. One process at most is a limit that only its own job has.
                step(
                    "the limits of the innermost job of this process could not be read",
                    JobLimits::of(ptr::null_mut()),
                )?
            } else {
                let Some(job) = job else {
                    return Err(io::Error::other(
                        "no job was made for the child, though the lockdown has the piece `job`",
                    ));
                };
                if !in_a_job(process, job.as_raw_handle())? {
                    return Err(missing(
                        "the child is not in the job that was made for it".to_owned(),
                    ));
                }
                step(
                    "the limits of the child's job could not be read",
                    JobLimits::of(job.as_raw_handle()),
                )?
            };
            self.must_be_those_of_its_job(&limits).map_err(missing)?;
        }
        Ok(())
    }
}

impl Lockdown for WindowsLockdown {
    fn prepare(&self, kind: ChildKind, command: &mut Command) -> io::Result<()> {
        let this = self.for_kind(kind);
        // This runs in the first process, before the child exists.
        let level = WindowsTestToken::level_of_this_process()?;
        if level <= WindowsTestToken::LEVEL {
            return Err(io::Error::other(format!(
                "this process runs at integrity level {level:#x}, and a child cannot be put \
                 below it"
            )));
        }
        refuse_lower_levels(level)?;
        command.env(WindowsLockdown::VARIABLE, this.description());
        if self.has(Piece::Desktop) {
            let desktop = step(
                "the desktop of the content processes could not be made",
                windows_desktop::for_content_processes(),
            )?;
            command.env(DESKTOP_VARIABLE, desktop);
        }
        // In an AppContainer that has a profile, Windows points this variable at the
        // container's folder, and does not make the process if it is not in the block
        // (error 203). No other child is given it (issue #570).
        if self.has(Piece::Profile) &&
            let Some(folder) = std::env::var_os("LOCALAPPDATA")
        {
            command.env("LOCALAPPDATA", folder);
        }
        Ok(())
    }

    fn start(
        &self,
        kind: ChildKind,
        command: &mut Command,
        inherited: &Inherited,
    ) -> io::Result<ChildProcess> {
        let this = self.for_kind(kind);
        let token = match self.token {
            Token::Low => Some(low_token()?),
            Token::Restricted => Some(restricted_token(Shape::StartsByItself)?),
            Token::Lockdown => Some(restricted_token(Shape::OpensNothing)?),
            // Windows makes the token of an AppContainer of the token of this process.
            // With `on-restricted`, of the restricted token that it is handed.
            Token::AppContainer | Token::LessPrivilegedAppContainer => self
                .has(Piece::OnRestricted)
                .then(|| restricted_token(Shape::StartsByItself))
                .transpose()?,
        };
        let capabilities = Capabilities::new(&self.capability_names())?;
        let mut container = if self.token.is_app_container() {
            Some(AppContainer::new(self.has(Piece::Profile))?)
        } else {
            None
        };
        let desktop = if self.has(Piece::Desktop) {
            Some(step(
                "the desktop of the content processes could not be made",
                windows_desktop::for_content_processes(),
            )?)
        } else {
            None
        };
        let creation = Creation {
            token: token.as_ref().map(AsHandle::as_handle),
            inherit: inherited.handles(),
            output: inherited.output(),
            input: inherited.input(),
            app_container: container.as_ref().map(|container| container.identifier),
            less_privileged: self.token == Token::LessPrivilegedAppContainer,
            capabilities: &capabilities.list,
            mitigations: this.policies_at_creation(),
            no_child_processes: self.has(Piece::NoChild),
            desktop: desktop.as_deref(),
        };
        let mut made = step("the process could not be made", create(command, &creation))?;
        // A profile lasts as long as the launcher holds the child, and is deleted after that.
        if let Some(profile) = container
            .as_mut()
            .and_then(|container| container.profile.take())
        {
            made.keep(Box::new(profile));
        }
        Ok(ChildProcess::made(kind, made))
    }

    fn adopt(&self, kind: ChildKind, child: &ChildProcess) -> io::Result<()> {
        let Some(first_thread) = child.first_thread() else {
            return Err(io::Error::other(
                "the child was not made by this lockdown, so nothing can be said about it",
            ));
        };
        let process = child.as_raw_handle();
        let token = step(
            "the child's token could not be opened",
            open_token(process, TOKEN_QUERY),
        )?;
        if self.token == Token::Lockdown {
            step(
                "the child's first thread could not be given its starting token",
                start_under_the_access_of_this_process(first_thread),
            )?;
        }
        let job = if self.has(Piece::Job) {
            Some(put_in_a_job(process, self.has(Piece::JobUi), self.budget)?)
        } else {
            None
        };
        // Everything that the launcher puts on is on now. Ask Windows, and only then let the
        // child run. The job's handle is closed when this returns; the job and its limits
        // last as long as the child.
        self.for_kind(kind)
            .check(process, &token, false, job.as_ref())?;
        // SAFETY: the handle is that of the child's first thread, which this lockdown made
        // suspended.
        #[allow(unsafe_code)]
        let before = unsafe { ResumeThread(first_thread) };
        if before == u32::MAX {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn enter(&self, kind: ChildKind) -> io::Result<()> {
        // SAFETY: `GetCurrentProcess` returns a number that always means this process.
        #[allow(unsafe_code)]
        let this_process = unsafe { GetCurrentProcess() };
        // Under the `lockdown` token the process cannot open its own token. Its first thread
        // still has the starting token here, so what needs the token comes first.
        let access = if self.has(Piece::Untrusted) {
            TOKEN_QUERY | TOKEN_ADJUST_DEFAULT
        } else {
            TOKEN_QUERY
        };
        let token = step(
            "this process's token could not be opened; `enter` must run on the first thread",
            open_token(this_process, access),
        )?;
        if self.has(Piece::Untrusted) {
            step(
                "the integrity level could not be lowered to untrusted",
                set_integrity_level(&token, WinUntrustedLabelSid),
            )?;
        }
        if self.has(Piece::StrictHandles) {
            step(
                "strict handle checks could not be turned on",
                turn_on_strict_handle_checks(),
            )?;
        }
        let this = self.for_kind(kind);
        this.check(this_process, &token, true, None)?;
        drop(token);
        // Only where the window system is loaded, as it is in a program that links it: a
        // process without it is on no desktop yet, and loading it to ask would put it on one.
        if self.has(Piece::Desktop) &&
            let Some(on) = step(
                "the desktop of this thread could not be asked about",
                windows_desktop::of_this_thread(),
            )?
        {
            let made_on = std::env::var(DESKTOP_VARIABLE).ok();
            if made_on.as_deref() != Some(on.as_str()) {
                return Err(io::Error::other(format!(
                    "Windows says that the thread is on the desktop {on:?} and not on \
                     {made_on:?}"
                )));
            }
        }

        if self.token == Token::Lockdown {
            step(
                "the starting token could not be given up",
                give_up_the_starting_token(),
            )?;
        }
        // The policy is on, as `check` asked. Now try what it is to refuse, and say so: the
        // log then shows for each process that the ban holds (issue #1870). One `write`, so that
        // a line of another process cannot come in between its pieces.
        if this.has(Piece::NoNewCode) {
            require_that_new_machine_code_is_refused()?;
            let line = format!(
                "preck-lockdown: {} {}: new machine code is banned (Windows refused it with \
                 error {ERROR_DYNAMIC_CODE_BLOCKED})\n",
                kind.label(),
                std::process::id()
            );
            let _ = io::Write::write_all(&mut io::stderr(), line.as_bytes());
        }
        Ok(())
    }
}

/// Asks for memory that is writable and executable, and for writable memory to be made
/// executable: the two ways to new machine code. An error unless the ban on it
/// (`ProhibitDynamicCode`) refuses both. Nothing is ever run from the memory.
fn require_that_new_machine_code_is_refused() -> io::Result<()> {
    const SIZE: usize = 4096;
    for (way, first) in [
        (
            "memory that is writable and executable",
            PAGE_EXECUTE_READWRITE,
        ),
        ("writable memory made executable", PAGE_READWRITE),
    ] {
        // SAFETY: plain calls on memory that this function has just been given, which is
        // released again whatever happens. Nothing is ever run from it.
        #[allow(unsafe_code)]
        let refused_with = unsafe {
            let memory = VirtualAlloc(ptr::null(), SIZE, MEM_COMMIT | MEM_RESERVE, first);
            if memory.is_null() {
                Some(GetLastError())
            } else {
                let mut before = 0;
                let refused_with = (first == PAGE_READWRITE &&
                    VirtualProtect(memory, SIZE, PAGE_EXECUTE_READ, &mut before) == 0)
                    .then(|| GetLastError());
                VirtualFree(memory, 0, MEM_RELEASE);
                refused_with
            }
        };
        if refused_with != Some(ERROR_DYNAMIC_CODE_BLOCKED) {
            return Err(io::Error::other(format!(
                "the ban on new machine code did not refuse {way} (Windows' error: \
                 {refused_with:?})"
            )));
        }
    }
    Ok(())
}

/// What `--sandbox` gets on Windows: the pieces that are turned on
/// ([`WindowsLockdown::TURNED_ON`]; until issue #270 it was the test token of issue #91). Nothing
/// in the environment changes them: a program that could write a variable of the user's could
/// otherwise ask for less, without a word (issue #945). The one exception is a media child
/// (issue #2828): where its variable, which the first process set, names exactly the pieces of
/// Windows' decoder, it enters by those. The first process's own variable still changes nothing.
pub(crate) fn for_this_process() -> Arc<dyn Lockdown> {
    Arc::new(ForThisProcess(
        WindowsLockdown::from_description(WindowsLockdown::TURNED_ON)
            .expect("a unit test reads the pieces that are turned on"),
    ))
}

/// [`WindowsLockdown::TURNED_ON`], and in a media process that the first process started under the
/// lockdown of Windows' decoder (issue #2828), that one. The variable that says so is the first
/// process's own word in the child's block, and it can name nothing but those pieces: the first
/// process has asked Windows about them before the child runs.
struct ForThisProcess(WindowsLockdown);

pub(crate) fn enters_decoder_lockdown(kind: ChildKind, told: Option<&str>) -> bool {
    kind == ChildKind::Media && told == Some(system_decoder_lockdown::PIECES)
}

impl Lockdown for ForThisProcess {
    fn prepare(&self, kind: ChildKind, command: &mut Command) -> io::Result<()> {
        self.0.prepare(kind, command)
    }

    fn start(
        &self,
        kind: ChildKind,
        command: &mut Command,
        inherited: &Inherited,
    ) -> io::Result<ChildProcess> {
        self.0.start(kind, command, inherited)
    }

    fn adopt(&self, kind: ChildKind, child: &ChildProcess) -> io::Result<()> {
        self.0.adopt(kind, child)
    }

    fn enter(&self, kind: ChildKind) -> io::Result<()> {
        let told = std::env::var(WindowsLockdown::VARIABLE).ok();
        if enters_decoder_lockdown(kind, told.as_deref()) {
            SystemDecoderLockdown::new().enter(kind)
        } else {
            self.0.enter(kind)
        }
    }
}

/// Say which step failed.
fn step<T>(what: &str, result: io::Result<T>) -> io::Result<T> {
    result.map_err(|error| io::Error::new(error.kind(), format!("{what}: {error}")))
}

/// An answer that could not be had, with Windows' error code.
fn unreadable(error: &io::Error) -> String {
    match error.raw_os_error() {
        Some(code) => format!("cannot be read (error {code})"),
        None => format!("cannot be read ({error})"),
    }
}

/// What Windows says about `process`, in words. See [`WindowsLockdown::about_this_process`].
fn about(process: RawHandle) -> Vec<(String, String)> {
    let unreadable = |error: io::Error| unreadable(&error);
    let yes_or_no = |answer: bool| if answer { "yes" } else { "no" }.to_owned();
    let mut facts = Vec::new();
    let mut fact = |name: &str, answer: String| facts.push((name.to_owned(), answer));

    match open_token(process, TOKEN_QUERY) {
        Ok(token) => {
            fact(
                "integrity level",
                integrity_level(&token).map_or_else(unreadable, |level| format!("{level:#x}")),
            );
            fact("restricted token", yes_or_no(is_restricted(&token)));
            fact(
                "privileges",
                privileges_of(&token)
                    .map_or_else(unreadable, |privileges| privileges.len().to_string()),
            );
            fact(
                "AppContainer",
                token_number(&token, TokenIsAppContainer)
                    .map_or_else(unreadable, |number| yes_or_no(number != 0)),
            );
        },
        Err(error) => fact("token", unreadable(error)),
    }
    fact(
        "in any job",
        in_a_job(process, ptr::null_mut()).map_or_else(unreadable, yes_or_no),
    );
    for policy in &POLICIES {
        fact(
            &format!("policy: {}", policy.name),
            policy_flags(process, policy.class).map_or_else(unreadable, |flags| {
                if flags & policy.bit != 0 { "on" } else { "off" }.to_owned()
            }),
        );
    }
    facts
}

/// The flags of one mitigation policy of `process`.
fn policy_flags(process: RawHandle, class: PROCESS_MITIGATION_POLICY) -> io::Result<u32> {
    let mut flags = 0u32;
    // SAFETY: every policy that this module asks for is reported as one 32-bit number of flags,
    // and `flags` is where it is written.
    #[allow(unsafe_code)]
    let got = unsafe {
        GetProcessMitigationPolicy(
            process,
            class,
            ptr::addr_of_mut!(flags).cast(),
            mem::size_of::<u32>(),
        )
    };
    if got == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(flags)
}

/// The limits of a job, as Windows reports them.
struct JobLimits {
    /// Which limits are on (`JOB_OBJECT_LIMIT_*`).
    flags: u32,
    /// How many processes the job may hold at once. It means something only where `flags` has
    /// `JOB_OBJECT_LIMIT_ACTIVE_PROCESS`.
    processes: u32,
    /// The limits on the window system (`JOB_OBJECT_UILIMIT_*`).
    window_system: u32,
    /// The most memory that a process of the job commits, in bytes. It means something only
    /// where `flags` has `JOB_OBJECT_LIMIT_PROCESS_MEMORY`.
    memory: usize,
    /// The most processor time of a process of the job in its own code, in units of 100
    /// nanoseconds. It means something only where `flags` has `JOB_OBJECT_LIMIT_PROCESS_TIME`.
    processor_time: i64,
}

impl JobLimits {
    /// The limits of `job`, read from Windows. With no job, those of the job of the process
    /// that calls this, and Microsoft's page of the call says which one that is: "If the job is
    /// nested, the immediate job of the calling process is used."
    fn of(job: RawHandle) -> io::Result<JobLimits> {
        // SAFETY: `job` is a job handle that is valid for the length of the calls, or nothing.
        // Each structure is the one that its class takes, with its size, and all zero is a
        // valid value of the first.
        #[allow(unsafe_code)]
        unsafe {
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = mem::zeroed();
            if QueryInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                ptr::addr_of_mut!(limits).cast(),
                mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                ptr::null_mut(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let mut window_system = JOBOBJECT_BASIC_UI_RESTRICTIONS {
                UIRestrictionsClass: 0,
            };
            if QueryInformationJobObject(
                job,
                JobObjectBasicUIRestrictions,
                ptr::addr_of_mut!(window_system).cast(),
                mem::size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32,
                ptr::null_mut(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(JobLimits {
                flags: limits.BasicLimitInformation.LimitFlags,
                processes: limits.BasicLimitInformation.ActiveProcessLimit,
                window_system: window_system.UIRestrictionsClass,
                memory: limits.ProcessMemoryLimit,
                processor_time: limits.BasicLimitInformation.PerProcessUserTimeLimit,
            })
        }
    }

    /// The limits but for those on the window system, in words.
    fn in_words(&self) -> String {
        let mut words = if self.flags & JOB_OBJECT_LIMIT_ACTIVE_PROCESS != 0 {
            format!("{:#x}, processes at most: {}", self.flags, self.processes)
        } else {
            format!("{:#x}, processes at most: no limit", self.flags)
        };
        if self.flags & JOB_OBJECT_LIMIT_PROCESS_MEMORY != 0 {
            words.push_str(&format!(", memory at most: {}", self.memory));
        }
        words
    }

    /// Whether the job holds its process to `budget`. If not, what it holds it to, in words.
    fn must_hold_to(&self, budget: JobBudget) -> Result<(), String> {
        // Windows may keep the limit in whole pages.
        const PAGE: usize = 4096;
        if self.flags & JOB_OBJECT_LIMIT_PROCESS_MEMORY == 0 ||
            self.memory / PAGE != budget.memory_limit() / PAGE
        {
            return Err(format!(
                "the job's limits are \"{}\", and not {} bytes of memory at most",
                self.in_words(),
                budget.memory_limit()
            ));
        }
        if let Some(time) = budget.processor_time_limit() &&
            (self.flags & JOB_OBJECT_LIMIT_PROCESS_TIME == 0 || self.processor_time != time)
        {
            return Err(format!(
                "the job's limits are \"{}\" with {} units of processor time, and not {time}",
                self.in_words(),
                self.processor_time
            ));
        }
        Ok(())
    }

    /// Whether these are the limits that [`put_in_a_job`] gives the job of a child, with those
    /// on the window system or without. If not, what they are, in words.
    fn must_be_those_of_a_childs_job(&self, window_system: bool) -> Result<(), String> {
        if self.flags & LIMITS_OF_A_CHILDS_JOB != LIMITS_OF_A_CHILDS_JOB || self.processes != 1 {
            return Err(format!(
                "the job's limits are \"{}\", and not {LIMITS_OF_A_CHILDS_JOB:#x} with one \
                 process at most",
                self.in_words()
            ));
        }
        if window_system && self.window_system != LIMITS_ON_THE_WINDOW_SYSTEM {
            return Err(format!(
                "the job's limits on the window system are {:#x} and not \
                 {LIMITS_ON_THE_WINDOW_SYSTEM:#x}",
                self.window_system
            ));
        }
        Ok(())
    }
}

/// Whether `process` is in `job`, or, with no job, in any job.
fn in_a_job(process: RawHandle, job: RawHandle) -> io::Result<bool> {
    let mut inside = 0;
    // SAFETY: `process` is a process handle that is valid for the length of the call, and `job`
    // is a job handle or nothing.
    #[allow(unsafe_code)]
    let asked = unsafe { IsProcessInJob(process, job, &mut inside) };
    if asked == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(inside != 0)
}

fn is_restricted(token: &OwnedHandle) -> bool {
    // SAFETY: a plain call on a token handle that this process holds.
    #[allow(unsafe_code)]
    unsafe {
        IsTokenRestricted(token.as_raw_handle()) != 0
    }
}

/// One piece of information about a token, as Windows returns it: a structure followed by what
/// it points to. Words of 64 bits give it the alignment of any such structure.
struct TokenInformation(Vec<u64>);

impl TokenInformation {
    fn of(token: &OwnedHandle, class: TOKEN_INFORMATION_CLASS) -> io::Result<TokenInformation> {
        let mut needed = 0;
        // SAFETY: with no buffer, the call only writes the length that one needs.
        #[allow(unsafe_code)]
        unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                class,
                ptr::null_mut(),
                0,
                &mut needed,
            );
            if GetLastError() != ERROR_INSUFFICIENT_BUFFER {
                return Err(io::Error::last_os_error());
            }
        }
        let mut buffer = vec![0u64; (needed as usize).div_ceil(mem::size_of::<u64>()).max(1)];
        // SAFETY: `buffer` is writable for the length that is passed.
        #[allow(unsafe_code)]
        let got = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                class,
                buffer.as_mut_ptr().cast(),
                mem::size_of_val(buffer.as_slice()) as u32,
                &mut needed,
            )
        };
        if got == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(TokenInformation(buffer))
    }

    fn pointer<T>(&self) -> *const T {
        self.0.as_ptr().cast()
    }

    /// The groups of a token. Only for the information of the class `TokenGroups`.
    fn groups(&self) -> &[SID_AND_ATTRIBUTES] {
        let groups = self.pointer::<TOKEN_GROUPS>();
        // SAFETY: the buffer was filled in for `TokenGroups`, so it starts with a count and is
        // followed by that many entries, all inside the buffer, which lives as long as `self`.
        #[allow(unsafe_code)]
        unsafe {
            slice::from_raw_parts(
                ptr::addr_of!((*groups).Groups).cast(),
                (*groups).GroupCount as usize,
            )
        }
    }
}

/// The privileges that a token holds, on or off.
fn privileges_of(token: &OwnedHandle) -> io::Result<Vec<LUID_AND_ATTRIBUTES>> {
    let information = TokenInformation::of(token, TokenPrivileges)?;
    let privileges = information.pointer::<TOKEN_PRIVILEGES>();
    // SAFETY: the buffer was filled in for `TokenPrivileges`, so it starts with a count and is
    // followed by that many entries, all inside the buffer, which lives until this returns.
    #[allow(unsafe_code)]
    let privileges = unsafe {
        slice::from_raw_parts(
            ptr::addr_of!((*privileges).Privileges).cast::<LUID_AND_ATTRIBUTES>(),
            (*privileges).PrivilegeCount as usize,
        )
    };
    Ok(privileges
        .iter()
        .map(|privilege| LUID_AND_ATTRIBUTES {
            Luid: LUID {
                LowPart: privilege.Luid.LowPart,
                HighPart: privilege.Luid.HighPart,
            },
            Attributes: privilege.Attributes,
        })
        .collect())
}

/// `token` without any privilege, and, with `deny_only` and `also_checked`, restricted: the
/// identifiers of the first are kept for denying only, and every access is also checked against
/// those of the second.
///
/// `DISABLE_MAX_PRIVILEGE` would leave `SeChangeNotifyPrivilege`, so each privilege that the
/// token holds is named to be deleted.
fn filtered(
    token: &OwnedHandle,
    deny_only: &[SID_AND_ATTRIBUTES],
    also_checked: &[SID_AND_ATTRIBUTES],
) -> io::Result<OwnedHandle> {
    let privileges = privileges_of(token)?;
    fn pointer_or_null<T>(list: &[T]) -> *const T {
        if list.is_empty() {
            ptr::null()
        } else {
            list.as_ptr()
        }
    }
    let mut filtered = ptr::null_mut();
    // SAFETY: the three lists are valid for their counts, every identifier in the two of
    // identifiers lives for the length of the call, and `filtered` is where the new handle is
    // written.
    #[allow(unsafe_code)]
    let made = unsafe {
        CreateRestrictedToken(
            token.as_raw_handle(),
            0,
            deny_only.len() as u32,
            pointer_or_null(deny_only),
            privileges.len() as u32,
            pointer_or_null(&privileges),
            also_checked.len() as u32,
            pointer_or_null(also_checked),
            &mut filtered,
        )
    };
    if made == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(owned(filtered))
}

/// A piece of information about a token that is one 32-bit number.
fn token_number(token: &OwnedHandle, class: TOKEN_INFORMATION_CLASS) -> io::Result<u32> {
    let mut number = 0u32;
    let mut needed = 0;
    // SAFETY: `number` is writable for the length that is passed.
    #[allow(unsafe_code)]
    let got = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            ptr::addr_of_mut!(number).cast(),
            mem::size_of::<u32>() as u32,
            &mut needed,
        )
    };
    if got == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(number)
}

/// An identifier that Windows knows by a number, such as "everyone".
struct KnownIdentifier([u32; 17]);

impl KnownIdentifier {
    fn new(which: WELL_KNOWN_SID_TYPE) -> io::Result<KnownIdentifier> {
        // 68 bytes is the size of the largest identifier, and `u32` its alignment.
        let mut identifier = KnownIdentifier([0; 17]);
        let mut size = mem::size_of_val(&identifier.0) as u32;
        // SAFETY: the buffer is `size` bytes of writable memory, aligned for an identifier.
        #[allow(unsafe_code)]
        let made = unsafe {
            CreateWellKnownSid(
                which,
                ptr::null_mut(),
                identifier.0.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if made == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(identifier)
    }

    /// The identifier as Windows' calls take it. None of the calls that this module makes
    /// writes through the pointer.
    fn pointer(&self) -> PSID {
        self.0.as_ptr().cast_mut().cast()
    }
}

/// The three restricted tokens that this module makes of the token of the first process.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Shape {
    /// The piece `restricted`.
    StartsByItself,
    /// The piece `lockdown`.
    OpensNothing,
    /// The token that the first thread of a child under `lockdown` starts with: restricted in
    /// name, with every identifier of the first process's token in the second list, so that it
    /// opens what the first process's token opens. It is restricted because, as we understand
    /// Windows, a process whose own token is restricted may act under another token only if
    /// that one is restricted too; no child was started under one that is not, to see.
    AccessOfThisProcess,
}

/// A copy of `token` with every right over it, for a process or for a thread.
fn copy_of(token: &OwnedHandle, kind: TOKEN_TYPE) -> io::Result<OwnedHandle> {
    let mut copy = ptr::null_mut();
    // SAFETY: `token` is a token handle that the caller owns, and `copy` is where the new
    // handle is written.
    #[allow(unsafe_code)]
    let copied = unsafe {
        DuplicateTokenEx(
            token.as_raw_handle(),
            TOKEN_ALL_ACCESS,
            ptr::null(),
            SecurityImpersonation,
            kind,
            &mut copy,
        )
    };
    if copied == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(owned(copy))
}

/// The piece `low`: a copy of the token of this process without its privileges, at low
/// integrity.
///
/// The level is set on the copy before any process runs under it, so that nothing of the child
/// ever exists at the level of the first process. The first run of the probe also showed a
/// difference that a child can see: one whose token was lowered from outside, as the test token
/// of issue #91 does it, could not open its own token to lower itself further (error 5).
fn low_token() -> io::Result<OwnedHandle> {
    // SAFETY: `GetCurrentProcess` returns a number that always means this process.
    #[allow(unsafe_code)]
    let this_process = unsafe { GetCurrentProcess() };
    let own = open_token(
        this_process,
        TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY,
    )?;
    let token = copy_of(&filtered(&own, &[], &[])?, TokenPrimary)?;
    set_integrity_level(&token, WinLowLabelSid)?;
    Ok(token)
}

/// A restricted token of the given shape, at low integrity: a token for a process, or, for
/// [`Shape::AccessOfThisProcess`], one for a thread.
fn restricted_token(shape: Shape) -> io::Result<OwnedHandle> {
    // SAFETY: `GetCurrentProcess` returns a number that always means this process.
    #[allow(unsafe_code)]
    let this_process = unsafe { GetCurrentProcess() };
    let own = open_token(
        this_process,
        TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY,
    )?;
    let groups = TokenInformation::of(&own, TokenGroups)?;
    let user = TokenInformation::of(&own, TokenUser)?;
    // SAFETY: the buffer was filled in for `TokenUser`, so it starts with that structure.
    #[allow(unsafe_code)]
    let user = unsafe { (*user.pointer::<TOKEN_USER>()).User.Sid };

    let everyone = KnownIdentifier::new(WinWorldSid)?;
    let users = KnownIdentifier::new(WinBuiltinUsersSid)?;
    let interactive = KnownIdentifier::new(WinInteractiveSid)?;
    let restricted_code = KnownIdentifier::new(WinRestrictedCodeSid)?;
    let nobody = KnownIdentifier::new(WinNullSid)?;
    let same = |one: PSID, other: &KnownIdentifier| {
        // SAFETY: both are valid identifiers that live for the length of the call.
        #[allow(unsafe_code)]
        unsafe {
            EqualSid(one, other.pointer()) != 0
        }
    };
    let entry = |identifier: PSID| SID_AND_ATTRIBUTES {
        Sid: identifier,
        Attributes: 0,
    };

    let is_level = |group: &SID_AND_ATTRIBUTES| group.Attributes & INTEGRITY_GROUP != 0;
    let is_logon = |group: &SID_AND_ATTRIBUTES| group.Attributes & LOGON_GROUP == LOGON_GROUP;
    let logon = groups.groups().iter().find(|group| is_logon(group));

    // The identifiers that are kept for denying only, and the second list that every access is
    // also checked against.
    let mut deny_only = Vec::new();
    let mut also_checked = Vec::new();
    match shape {
        Shape::StartsByItself => {
            for group in groups.groups() {
                let kept = same(group.Sid, &everyone) ||
                    same(group.Sid, &users) ||
                    same(group.Sid, &interactive);
                if !is_level(group) && !is_logon(group) && !kept {
                    deny_only.push(entry(group.Sid));
                }
            }
            also_checked.push(entry(users.pointer()));
            also_checked.push(entry(everyone.pointer()));
            also_checked.push(entry(restricted_code.pointer()));
            also_checked.extend(logon.map(|group| entry(group.Sid)));
        },
        Shape::OpensNothing => {
            for group in groups.groups() {
                if !is_level(group) && !is_logon(group) {
                    deny_only.push(entry(group.Sid));
                }
            }
            deny_only.push(entry(user));
            also_checked.push(entry(nobody.pointer()));
        },
        Shape::AccessOfThisProcess => {
            also_checked.push(entry(user));
            for group in groups.groups() {
                if !is_level(group) {
                    also_checked.push(entry(group.Sid));
                }
            }
        },
    }
    // Every shape loses every privilege, the starting token too: it is there to open what a
    // program opens while it starts, which needs none of them.
    let filtered = filtered(&own, &deny_only, &also_checked)?;

    // A copy with every right over it, of the kind that is needed.
    let kind = if shape == Shape::AccessOfThisProcess {
        TokenImpersonation
    } else {
        TokenPrimary
    };
    let token = copy_of(&filtered, kind)?;
    set_integrity_level(&token, WinLowLabelSid)?;

    if shape == Shape::StartsByItself {
        // What a process makes without saying who may open it can be opened by the identifiers
        // of the token's default list, and those are the ones that are now for denying only or
        // are not in the second list. So the process could not open by name what it has just
        // made. Add two that it passes both checks with. This does not help a pipe with a
        // name: Windows gives one a list of its own, which the first run of the probe met.
        grant_in_default_list(&token, restricted_code.pointer())?;
        if let Some(logon) = logon {
            grant_in_default_list(&token, logon.Sid)?;
        }
    }
    Ok(token)
}

/// Add `identifier`, with every right, to the list that says who may open what a process under
/// `token` makes without saying otherwise (the token's default DACL).
fn grant_in_default_list(token: &OwnedHandle, identifier: PSID) -> io::Result<()> {
    let current = TokenInformation::of(token, TokenDefaultDacl)?;
    // SAFETY: the buffer was filled in for `TokenDefaultDacl`, so it starts with that structure.
    #[allow(unsafe_code)]
    let old = unsafe { (*current.pointer::<TOKEN_DEFAULT_DACL>()).DefaultDacl };

    // SAFETY: the structure is plain numbers and pointers, and all zero is a valid value of it.
    #[allow(unsafe_code)]
    let mut entry: EXPLICIT_ACCESS_W = unsafe { mem::zeroed() };
    entry.grfAccessPermissions = GENERIC_ALL;
    entry.grfAccessMode = GRANT_ACCESS;
    entry.Trustee.TrusteeForm = TRUSTEE_IS_SID;
    entry.Trustee.TrusteeType = TRUSTEE_IS_UNKNOWN;
    entry.Trustee.ptstrName = identifier.cast();

    let mut new: *mut ACL = ptr::null_mut();
    // SAFETY: `entry` is one valid entry whose identifier outlives the call, `old` is the list
    // inside `current` or nothing, and `new` is where the address of the new list is written.
    #[allow(unsafe_code)]
    let merged = unsafe { SetEntriesInAclW(1, &entry, old, &mut new) };
    if merged != 0 {
        return Err(io::Error::from_raw_os_error(merged as i32));
    }
    let replacement = TOKEN_DEFAULT_DACL { DefaultDacl: new };
    // SAFETY: `replacement` is the structure that `TokenDefaultDacl` takes, and the list that it
    // points to is alive until it is freed below. `SetEntriesInAclW` allocated the list for
    // `LocalFree`.
    #[allow(unsafe_code)]
    unsafe {
        let set = SetTokenInformation(
            token.as_raw_handle(),
            TokenDefaultDacl,
            ptr::addr_of!(replacement).cast(),
            mem::size_of::<TOKEN_DEFAULT_DACL>() as u32,
        );
        let result = if set == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        };
        LocalFree(new.cast());
        result
    }
}

/// The capabilities that an AppContainer is given, as Windows wants them.
struct Capabilities {
    list: Vec<SID_AND_ATTRIBUTES>,
}

impl Capabilities {
    /// The identifiers of the capabilities that Windows calls `names`.
    fn new(names: &[&str]) -> io::Result<Capabilities> {
        let mut capabilities = Capabilities { list: Vec::new() };
        for name in names {
            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let (mut groups, mut own) = (ptr::null_mut(), ptr::null_mut());
            let (mut group_count, mut own_count) = (0, 0);
            // SAFETY: `wide` ends in a zero, and the four other arguments are where Windows
            // writes two lists and their lengths.
            #[allow(unsafe_code)]
            let derived = unsafe {
                DeriveCapabilitySidsFromName(
                    wide.as_ptr(),
                    &mut groups,
                    &mut group_count,
                    &mut own,
                    &mut own_count,
                )
            };
            if derived == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: Windows allocated each list, and each identifier in it, for `LocalFree`.
            // The first identifier of the capability's own is kept, and freed in `drop`.
            #[allow(unsafe_code)]
            unsafe {
                for index in 0..group_count as usize {
                    LocalFree((*groups.add(index)).cast());
                }
                LocalFree(groups.cast());
                for index in 0..own_count as usize {
                    if index == 0 {
                        capabilities.list.push(SID_AND_ATTRIBUTES {
                            Sid: *own,
                            Attributes: CAPABILITY_ENABLED,
                        });
                    } else {
                        LocalFree((*own.add(index)).cast());
                    }
                }
                LocalFree(own.cast());
            }
            if own_count == 0 {
                return Err(io::Error::other(format!(
                    "Windows gave no identifier for the capability {name}"
                )));
            }
        }
        Ok(capabilities)
    }
}

impl Drop for Capabilities {
    fn drop(&mut self) {
        for capability in &self.list {
            // SAFETY: the identifier was allocated for `LocalFree` and is not used after this.
            #[allow(unsafe_code)]
            unsafe {
                LocalFree(capability.Sid.cast());
            }
        }
    }
}

/// How the name of a child's AppContainer begins. The number of the first process and a count
/// follow, with a full stop between them.
const PROFILE_NAMES: &str = "preck.child.";

/// `HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS)`.
const PROFILE_ALREADY_EXISTS: i32 = 0x8007_00B7_u32 as i32;

/// The number of the first process that made the profile of this name, if it is a child's.
fn first_process_of(name: &str) -> Option<u32> {
    let (process, count) = name.strip_prefix(PROFILE_NAMES)?.split_once('.')?;
    count.parse::<u32>().ok()?;
    process.parse().ok()
}

/// Delete the profiles of first processes that no longer run (issue #2828). Their folders are
/// where Windows keeps those of every AppContainer, by the containers' names. What cannot be
/// read or deleted stays until a later start.
fn remove_profiles_left_behind() {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    let Ok(folders) = std::fs::read_dir(Path::new(&local).join("Packages")) else {
        return;
    };
    for folder in folders.flatten() {
        let name = folder.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if first_process_of(name).is_some_and(is_not_running) {
            drop(Profile(
                name.encode_utf16().chain(std::iter::once(0)).collect(),
            ));
        }
    }
}

/// An AppContainer of its own for one child: its identifier, and its profile if Windows was
/// told of the container.
///
/// Without a profile Windows works the identifier out from a name, and nothing is written to
/// the registry or to the disk. With one (the piece `profile`) there is an entry in the user's
/// registry and a folder for the container, until the profile is dropped. A first process that
/// ends without dropping it leaves it behind, with what the child wrote in it; the next start
/// of a child with a profile removes it (issue #2828).
struct AppContainer {
    identifier: PSID,
    profile: Option<Profile>,
}

impl AppContainer {
    fn new(with_a_profile: bool) -> io::Result<AppContainer> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "{PROFILE_NAMES}{}.{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        if with_a_profile {
            remove_profiles_left_behind();
        }
        AppContainer::named(&name, with_a_profile)
    }

    /// The same under `name`. A profile that has the name already is one that was left behind:
    /// it is deleted, with what is in it, and made again.
    fn named(name: &str, with_a_profile: bool) -> io::Result<AppContainer> {
        let name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let mut identifier = ptr::null_mut();
        // SAFETY: `name` ends in a zero and is also passed as the two texts that describe the
        // container; no capabilities are passed; `identifier` is where the address of the new
        // identifier is written.
        #[allow(unsafe_code)]
        let result = unsafe {
            if with_a_profile {
                let mut make = || {
                    CreateAppContainerProfile(
                        name.as_ptr(),
                        name.as_ptr(),
                        name.as_ptr(),
                        ptr::null(),
                        0,
                        &mut identifier,
                    )
                };
                let mut result = make();
                if result == PROFILE_ALREADY_EXISTS {
                    DeleteAppContainerProfile(name.as_ptr());
                    result = make();
                }
                result
            } else {
                DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut identifier)
            }
        };
        if result != 0 || identifier.is_null() {
            return Err(io::Error::other(format!(
                "Windows could not {} an AppContainer (result {result:#x})",
                if with_a_profile {
                    "make the profile of"
                } else {
                    "work out the identifier of"
                }
            )));
        }
        Ok(AppContainer {
            identifier,
            profile: with_a_profile.then_some(Profile(name)),
        })
    }
}

impl Drop for AppContainer {
    fn drop(&mut self) {
        // SAFETY: the identifier came from one of the two calls in `new`, both of which say to
        // free it with `FreeSid`, and it is not used after this.
        #[allow(unsafe_code)]
        unsafe {
            FreeSid(self.identifier);
        }
    }
}

/// The profile of an AppContainer, by the name that it was made under. Dropping it deletes the
/// profile: the entry in the registry and the container's folder.
#[derive(Debug)]
struct Profile(Vec<u16>);

impl Drop for Profile {
    fn drop(&mut self) {
        // SAFETY: the name ends in a zero. A profile that cannot be deleted is left behind;
        // there is nobody to tell at this point.
        #[allow(unsafe_code)]
        unsafe {
            DeleteAppContainerProfile(self.0.as_ptr());
        }
    }
}

/// Give the first thread of a child under the `lockdown` token a token with the access of this
/// process, at low integrity, to start under. The thread is suspended and has not run.
///
/// As we understand Windows, it can give a thread a token that the thread may not act under
/// without failing the call, as one that can only be looked at. Whether or not that is so, the
/// token is read back from the thread, and anything less than the level that was set is an
/// error.
fn start_under_the_access_of_this_process(first_thread: RawHandle) -> io::Result<()> {
    let token = restricted_token(Shape::AccessOfThisProcess)?;
    // SAFETY: `first_thread` is a valid thread handle with every right, and `token` a token
    // for threads that this function owns.
    #[allow(unsafe_code)]
    let set = unsafe { SetThreadToken(&first_thread, token.as_raw_handle()) };
    if set == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut on_the_thread = ptr::null_mut();
    // SAFETY: a plain call; `on_the_thread` is where the new handle is written.
    #[allow(unsafe_code)]
    let opened = unsafe { OpenThreadToken(first_thread, TOKEN_QUERY, 1, &mut on_the_thread) };
    if opened == 0 {
        return Err(io::Error::last_os_error());
    }
    let on_the_thread = owned(on_the_thread);
    let level = token_number(&on_the_thread, TokenImpersonationLevel)?;
    if level != SecurityImpersonation as u32 {
        return Err(io::Error::other(format!(
            "Windows gave the thread its token at level {level} and not {SecurityImpersonation}: \
             the child could look at the token and not act under it"
        )));
    }
    let privileges = privileges_of(&on_the_thread)?.len();
    if privileges != 0 {
        return Err(io::Error::other(format!(
            "Windows says that the starting token holds {privileges} privileges"
        )));
    }
    Ok(())
}

/// In the child, on its first thread: stop acting under the starting token. From here the
/// thread has the process's own token, like every other thread of it.
fn give_up_the_starting_token() -> io::Result<()> {
    // SAFETY: plain calls on this thread; `token` is where a handle would be written.
    #[allow(unsafe_code)]
    unsafe {
        if RevertToSelf() == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut token = ptr::null_mut();
        if OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token) != 0 {
            drop(owned(token));
            return Err(io::Error::other(
                "the thread still has a token of its own after giving it up",
            ));
        }
        if GetLastError() != ERROR_NO_TOKEN {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// In the child: from here a handle that is not one ends the process, where before it gave an
/// error (`RaiseExceptionOnInvalidHandleReference` and `HandleExceptionsPermanentlyEnabled`).
fn turn_on_strict_handle_checks() -> io::Result<()> {
    let flags = 0x3u32;
    // SAFETY: the policy takes one 32-bit number of flags.
    #[allow(unsafe_code)]
    let set = unsafe {
        SetProcessMitigationPolicy(
            ProcessStrictHandleCheckPolicy,
            ptr::addr_of!(flags).cast(),
            mem::size_of::<u32>(),
        )
    };
    if set == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Put `process` into a new job of its own: one process at most, and no dialogue when it
/// crashes; with `window_system`, the job's limits on the window system as well. The limits
/// are read back from the job, and anything else than what was set is an error; so is a child
/// that Windows does not report as being in this job afterwards.
///
/// The job is nested in the one that ends the children with the first process (issue #87),
/// which the launcher has put the child in before. The job's handle is returned, for the
/// questions that are asked before the child runs; the job and its limits last as long as the
/// process, whoever closes the handle.
fn put_in_a_job(
    process: RawHandle,
    window_system: bool,
    budget: Option<JobBudget>,
) -> io::Result<OwnedHandle> {
    // SAFETY: plain calls into the Windows API. The job has no name and its handle cannot be
    // inherited; each structure is the one that its class takes, with its size.
    #[allow(unsafe_code)]
    let job = unsafe {
        let job = CreateJobObjectW(ptr::null(), ptr::null());
        if job.is_null() {
            return step("a job could not be made", Err(io::Error::last_os_error()));
        }
        let job = owned(job);

        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = LIMITS_OF_A_CHILDS_JOB;
        limits.BasicLimitInformation.ActiveProcessLimit = 1;
        if let Some(budget) = budget {
            limits.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_PROCESS_MEMORY;
            limits.ProcessMemoryLimit = budget.memory_limit();
            if let Some(time) = budget.processor_time_limit() {
                limits.BasicLimitInformation.LimitFlags |=
                    JOB_OBJECT_LIMIT_PROCESS_TIME | JOB_OBJECT_LIMIT_PRIORITY_CLASS;
                limits.BasicLimitInformation.PerProcessUserTimeLimit = time;
                limits.BasicLimitInformation.PriorityClass = BELOW_NORMAL_PRIORITY_CLASS;
            }
        }
        if SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            ptr::addr_of!(limits).cast(),
            mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) == 0
        {
            return step(
                "the job's limits could not be set",
                Err(io::Error::last_os_error()),
            );
        }
        if window_system {
            let limits = JOBOBJECT_BASIC_UI_RESTRICTIONS {
                UIRestrictionsClass: LIMITS_ON_THE_WINDOW_SYSTEM,
            };
            if SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectBasicUIRestrictions,
                ptr::addr_of!(limits).cast(),
                mem::size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32,
            ) == 0
            {
                return step(
                    "the job's limits on the window system could not be set",
                    Err(io::Error::last_os_error()),
                );
            }
        }
        job
    };
    step(
        "the job's limits could not be read back",
        JobLimits::of(job.as_raw_handle()),
    )?
    .must_be_those_of_a_childs_job(window_system)
    .map_err(|what| io::Error::other(format!("Windows says that {what}")))?;

    // SAFETY: both handles are valid for the length of the call.
    #[allow(unsafe_code)]
    let assigned = unsafe { AssignProcessToJobObject(job.as_raw_handle(), process) };
    if assigned == 0 {
        return step(
            "the child could not be put in its job",
            Err(io::Error::last_os_error()),
        );
    }
    if !in_a_job(process, job.as_raw_handle())? {
        return Err(io::Error::other(
            "Windows says that the child is not in the job that it was put in",
        ));
    }
    Ok(job)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::System::JobObjects::{
        JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOB_OBJECT_LIMIT_PROCESS_TIME,
    };

    use super::{
        AppContainer, Capabilities, JobBudget, JobLimits, LIMITS_OF_A_CHILDS_JOB, Piece,
        WindowsLockdown, first_process_of, is_not_running, remove_profiles_left_behind,
        require_that_new_machine_code_is_refused,
    };
    use crate::{ChildKind, Lockdown};

    /// A job that lacks a limit of the budget, or has another value, is not taken for one that
    /// holds its process to it (issue #2828).
    #[test]
    fn a_job_without_the_limits_of_the_budget_is_refused() {
        let budget = JobBudget {
            memory: 1 << 30,
            cpu_seconds: Some(7),
        };
        let lockdown = WindowsLockdown::from_description("low,job")
            .unwrap()
            .with_budget(budget);
        let both = JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_PROCESS_TIME;
        let job = |flags: u32, memory, processor_time| JobLimits {
            flags: flags | LIMITS_OF_A_CHILDS_JOB,
            processes: 1,
            window_system: 0,
            memory,
            processor_time,
        };
        assert_eq!(
            lockdown.must_be_those_of_its_job(&job(both, 1 << 30, 70_000_000)),
            Ok(())
        );
        for (flags, memory, processor_time) in [
            (JOB_OBJECT_LIMIT_PROCESS_TIME, 1 << 30, 70_000_000),
            (JOB_OBJECT_LIMIT_PROCESS_MEMORY, 1 << 30, 70_000_000),
            (both, 1 << 31, 70_000_000),
            (both, 1 << 29, 70_000_000),
            (both, 1 << 30, 80_000_000),
        ] {
            assert!(
                lockdown
                    .must_be_those_of_its_job(&job(flags, memory, processor_time))
                    .is_err(),
                "{flags:#x} {memory} {processor_time}"
            );
        }
        let no_time = lockdown.with_budget(JobBudget {
            cpu_seconds: None,
            ..budget
        });
        assert_eq!(
            no_time.must_be_those_of_its_job(&job(JOB_OBJECT_LIMIT_PROCESS_MEMORY, 1 << 30, 0)),
            Ok(())
        );
    }

    /// A start whose profile is there already, as one that a first process of the same number
    /// left behind, deletes it with what is in it and makes it again (issue #2828).
    #[test]
    fn a_profile_that_is_there_already_is_made_again() {
        let name = format!("preck.test.{}", std::process::id());
        let mut first = AppContainer::named(&name, true).expect("a profile");
        // Left behind, as by a first process that crashes.
        std::mem::forget(first.profile.take());
        let local = std::env::var_os("LOCALAPPDATA").expect("the folder for local data");
        let written = PathBuf::from(local)
            .join("Packages")
            .join(&name)
            .join("AC")
            .join("left-behind");
        std::fs::write(&written, b"left behind").expect("the folder of the profile");

        let again = AppContainer::named(&name, true).expect("the profile is made again");
        assert!(!written.exists(), "{}", written.display());
        // Dropping the profile deletes it.
        let mut again = again;
        drop(again.profile.take());
    }

    /// The folder that Windows keeps for the container of this name.
    fn folder_of(name: &str) -> PathBuf {
        let local = std::env::var_os("LOCALAPPDATA").expect("the folder for local data");
        PathBuf::from(local).join("Packages").join(name)
    }

    /// Whether the user's registry has the entry of the AppContainer of this name.
    fn in_the_registry(name: &str) -> bool {
        Command::new("reg")
            .args([
                "query",
                "HKCU\\Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\\
                 CurrentVersion\\AppContainer\\Mappings",
                "/s",
                "/f",
                name,
                "/d",
                "/e",
            ])
            .stdout(Stdio::null())
            .status()
            .expect("reg runs")
            .success()
    }

    /// Put a junction to `target` into the folder of the container, and say where it is.
    fn junction_in(name: &str, target: &Path) -> PathBuf {
        let link = folder_of(name).join("AC").join("a-link");
        let status = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&link, &target.to_owned()])
            .stdout(Stdio::null())
            .status()
            .expect("cmd runs");
        assert!(status.success(), "no junction at {}", link.display());
        assert!(link.join("kept").is_file(), "{}", link.display());
        link
    }

    /// Deleting a profile does not follow a link in its folder: not when the launcher lets go
    /// of it, not when a later start removes one that was left behind, and not when it makes
    /// one again (issue #2828). The link is made with the test's own token, which can point it
    /// anywhere that the user can.
    #[test]
    fn what_a_link_in_a_profiles_folder_leads_to_outlives_the_profile() {
        let outside = tempfile::tempdir().expect("a folder outside");
        let kept = outside.path().join("kept");
        std::fs::write(&kept, b"kept").expect("a file outside");
        let gone = |name: &str, how: &str| {
            assert!(kept.is_file(), "{how}: the file outside is gone");
            assert!(!folder_of(name).exists(), "{how}: the folder stays");
            assert!(!in_the_registry(name), "{how}: the registry entry stays");
        };

        let name = format!("preck.test.{}.dropped", std::process::id());
        let mut container = AppContainer::named(&name, true).expect("a profile");
        assert!(in_the_registry(&name), "{name}");
        junction_in(&name, outside.path());
        drop(container.profile.take());
        gone(&name, "dropped");

        let mut program = Command::new("cmd")
            .args(["/c", "exit"])
            .spawn()
            .expect("a program starts");
        program.wait().expect("it ends");
        let name = format!("preck.child.{}.0", program.id());
        let mut container = AppContainer::named(&name, true).expect("a profile");
        std::mem::forget(container.profile.take());
        junction_in(&name, outside.path());
        remove_profiles_left_behind();
        gone(&name, "removed as left behind");

        let name = format!("preck.test.{}.again", std::process::id());
        let mut container = AppContainer::named(&name, true).expect("a profile");
        std::mem::forget(container.profile.take());
        let link = junction_in(&name, outside.path());
        let mut again = AppContainer::named(&name, true).expect("the profile is made again");
        assert!(kept.is_file(), "made again: the file outside is gone");
        assert!(
            link.symlink_metadata().is_err(),
            "made again: the link stays"
        );
        drop(again.profile.take());
        gone(&name, "made again and dropped");
    }

    /// Only the profiles of children are removed, and only those of a process that has ended.
    #[test]
    fn a_profile_is_left_behind_only_by_a_process_that_has_ended() {
        assert_eq!(first_process_of("preck.child.1234.0"), Some(1234));
        for other in [
            "preck.child.1234",
            "preck.child.x.0",
            "preck.child.1234.x",
            "preck.test.1234",
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe",
        ] {
            assert_eq!(first_process_of(other), None, "{other}");
        }
        assert!(!is_not_running(std::process::id()));
        let mut program = Command::new("cmd")
            .args(["/c", "exit"])
            .spawn()
            .expect("a program starts");
        program.wait().expect("it ends");
        // The handle in `program` keeps the number from being given to another.
        assert!(is_not_running(program.id()));
    }

    #[test]
    fn only_a_child_in_an_app_container_is_given_the_folder_for_local_data() {
        for (description, given) in [
            ("appcontainer,profile", true),
            ("lpac,profile", true),
            ("appcontainer", false),
            ("lpac", false),
            ("lockdown", false),
            ("low", false),
        ] {
            let mut command = Command::new("never-started");
            WindowsLockdown::from_description(description)
                .unwrap()
                .prepare(ChildKind::Content, &mut command)
                .unwrap();
            assert_eq!(
                command.get_envs().any(|(name, _)| name == "LOCALAPPDATA"),
                given,
                "{description}"
            );
        }
    }

    #[test]
    fn a_description_is_read_and_written_back() {
        for description in [
            "low",
            "restricted,job",
            "lockdown,untrusted,job,job-ui,policies,no-new-code",
            "appcontainer,policies,no-child",
            "lpac,no-win32k,microsoft-only,system-fonts,strict-handles",
            "appcontainer,profile",
            "appcontainer,profile,on-restricted",
            "lpac,profile,lpac-com,lpac-media,registry-read",
        ] {
            let lockdown = WindowsLockdown::from_description(description).unwrap();
            assert_eq!(lockdown.description(), description);
        }
        // No token is the low one, and the order of the names is the crate's.
        let lockdown = WindowsLockdown::from_description("policies, job").unwrap();
        assert_eq!(lockdown.description(), "low,job,policies");
    }

    /// What `--sandbox` puts on a child is written as a description is, in the crate's order,
    /// so that the child, which is told it through the environment, reads the same pieces. And
    /// it is these pieces: the desktop, for one, shows in nothing that the probe's child can
    /// try once it has no window system.
    #[test]
    fn the_pieces_that_are_turned_on_are_a_description() {
        let lockdown = WindowsLockdown::from_description(WindowsLockdown::TURNED_ON).unwrap();
        assert_eq!(lockdown.description(), WindowsLockdown::TURNED_ON);
        let new_code = if cfg!(feature = "engine-makes-machine-code") {
            ""
        } else {
            "no-new-code,"
        };
        assert_eq!(
            WindowsLockdown::TURNED_ON,
            format!(
                "lockdown,untrusted,job,job-ui,policies,{new_code}no-win32k,system-fonts,\
                 no-child,strict-handles,desktop"
            )
        );
    }

    /// A media process is under the ban on new machine code also where the lockdown names no
    /// such piece, as `--sandbox` does with an engine that makes machine code (issue #2764).
    #[test]
    fn a_media_process_is_under_the_ban_on_new_machine_code() {
        let lockdown = WindowsLockdown::from_description("low,job").unwrap();
        assert_eq!(
            lockdown.for_kind(ChildKind::Media).description(),
            "low,job,no-new-code"
        );
        assert_eq!(
            lockdown.for_kind(ChildKind::Content).description(),
            "low,job"
        );
    }

    /// The pieces of the probe of issue #2850 reach the child only where they are named:
    /// none of them is in what `--sandbox` turns on.
    #[test]
    fn the_pieces_of_the_media_probe_are_not_turned_on() {
        let turned_on = WindowsLockdown::from_description(WindowsLockdown::TURNED_ON).unwrap();
        for piece in [
            Piece::OnRestricted,
            Piece::LpacCom,
            Piece::LpacMedia,
            Piece::RegistryRead,
        ] {
            assert!(!turned_on.has(piece), "{piece:?}");
        }
    }

    /// Windows makes an identifier of any name, also of one that it does not know, so each
    /// name is held against its identifier: `S-1-15-3-1024-` and the SHA-256 sum of the name
    /// in capitals.
    #[test]
    fn each_capability_has_the_identifier_of_its_name() {
        let names: Vec<&str> = Piece::CAPABILITIES.iter().map(|(_, name)| *name).collect();
        let capabilities = Capabilities::new(&names).unwrap();
        let identifiers: Vec<String> = capabilities
            .list
            .iter()
            .map(|capability| {
                let mut text: *mut u16 = std::ptr::null_mut();
                // SAFETY: a valid identifier, and where the address of the text is written.
                // The text ends in a zero, is read up to it, and is freed once.
                #[allow(unsafe_code)]
                unsafe {
                    assert_ne!(ConvertSidToStringSidW(capability.Sid, &mut text), 0);
                    let length = (0..).take_while(|&index| *text.add(index) != 0).count();
                    let said = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
                    LocalFree(text.cast());
                    said
                }
            })
            .collect();
        assert_eq!(
            identifiers,
            [
                "S-1-15-3-1024-2405443489-874036122-4286035555-1823921565-1746547431-2453885448-3625952902-991631256",
                "S-1-15-3-1024-1692970155-4054893335-185714091-3362601943-3526593181-1159816984-2199008581-497492991",
                "S-1-15-3-1024-1065365936-1281604716-3511738428-1654721687-432734479-3232135806-4053264122-3456934681",
            ]
        );
    }

    /// The test's own process is under no ban, so the try gets its memory: `enter` of a process
    /// whose ban did not hold would end with this error.
    #[test]
    fn a_process_that_can_make_new_machine_code_is_refused() {
        let error = require_that_new_machine_code_is_refused().unwrap_err();
        assert!(error.to_string().contains("did not refuse"), "{error}");
    }

    #[test]
    fn a_description_that_means_nothing_is_an_error() {
        for description in [
            "",
            "sandbox",
            "low,lockdown",
            "appcontainer,untrusted",
            "low,job-ui",
            "restricted,profile",
            "restricted,on-restricted",
            "lpac,on-restricted",
            "low,lpac-com",
            "lockdown,lpac-media",
            "registry-read",
            "low,,job",
        ] {
            let error = WindowsLockdown::from_description(description).unwrap_err();
            assert_eq!(
                error.kind(),
                std::io::ErrorKind::InvalidInput,
                "{description:?}"
            );
        }
    }
}
