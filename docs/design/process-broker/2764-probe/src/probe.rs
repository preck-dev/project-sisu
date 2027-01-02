// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::ffi::c_void;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::mem::ManuallyDrop;
use std::os::windows::io::{AsRawHandle, FromRawHandle, RawHandle};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use std::{fs, ptr, thread};

use preck_process::{
    ChildKind, Confinement, Inherited, Lockdown, WindowsLockdown, set_child_environment,
};
use windows::Win32::Foundation::{HANDLE, HANDLE_FLAG_INHERIT, HMODULE, SetHandleInformation};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL,
};
use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, ID3D11Device,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{GUID, HRESULT, Interface, PCSTR, PCWSTR, Result, s, w};

mod pace;
mod reach;

/// How many pictures each decoding is to give.
const PICTURES: usize = 30;

const PATIENCE: Duration = Duration::from_secs(40);

/// The pieces, each on the plainest token unless it is one, and then the shapes.
const ROWS: &[(&str, &str)] = &[
    ("no lockdown", ""),
    ("token `low`", "low"),
    ("token `restricted`", "restricted"),
    ("token `lockdown`", "lockdown"),
    ("`untrusted`", "low,untrusted"),
    ("`job`", "low,job"),
    ("`job`, `job-ui`", "low,job,job-ui"),
    ("`policies`", "low,policies"),
    ("`no-new-code`", "low,no-new-code"),
    ("`no-win32k`", "low,no-win32k"),
    ("`microsoft-only`", "low,microsoft-only"),
    ("`system-fonts`", "low,system-fonts"),
    ("`no-child`", "low,no-child"),
    ("`strict-handles`", "low,strict-handles"),
    ("`desktop`", "low,desktop"),
    ("all of the content lockdown", WindowsLockdown::TURNED_ON),
    (
        "all, and `microsoft-only`",
        "lockdown,untrusted,job,job-ui,policies,no-new-code,no-win32k,microsoft-only,system-fonts,no-child,strict-handles,desktop",
    ),
    // What works together, for a lockdown of the decoders.
    (
        "all but `no-win32k`",
        "lockdown,untrusted,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all but `no-win32k`, token `restricted`",
        "restricted,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all but `no-win32k`, token `low`",
        "low,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all, token `low`",
        "low,job,job-ui,policies,no-new-code,no-win32k,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all but `no-win32k`, token `low`, and `microsoft-only`, `untrusted`",
        "low,untrusted,job,job-ui,policies,no-new-code,microsoft-only,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all but `no-win32k`, token `restricted`, `untrusted`",
        "restricted,untrusted,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all, token `restricted`",
        "restricted,untrusted,no-win32k,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all, token `restricted`, and `microsoft-only`",
        "restricted,untrusted,no-win32k,microsoft-only,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all but `no-win32k`, `appcontainer`",
        "appcontainer,profile,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all but `no-win32k`, `lpac`",
        "lpac,profile,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all, `appcontainer`",
        "appcontainer,profile,no-win32k,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all but `no-win32k`, `appcontainer`, `on-restricted`",
        "appcontainer,on-restricted,profile,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all, `appcontainer`, `on-restricted`",
        "appcontainer,on-restricted,profile,no-win32k,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all but `no-win32k`, `appcontainer`, `microsoft-only`",
        "appcontainer,profile,microsoft-only,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all but `no-win32k`, `lpac`, `lpac-com`",
        "lpac,lpac-com,profile,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all but `no-win32k`, `lpac`, `lpac-media`",
        "lpac,lpac-media,profile,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all but `no-win32k`, `lpac`, `registry-read`",
        "lpac,registry-read,profile,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all but `no-win32k`, `lpac`, `lpac-com`, `lpac-media`",
        "lpac,lpac-com,lpac-media,profile,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all but `no-win32k`, `lpac`, `lpac-com`, `registry-read`",
        "lpac,lpac-com,registry-read,profile,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all but `no-win32k`, `lpac`, `lpac-com`, `lpac-media`, `registry-read`",
        "lpac,lpac-com,lpac-media,registry-read,profile,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
    (
        "all, `lpac`, `lpac-com`, `lpac-media`, `registry-read`",
        "lpac,lpac-com,lpac-media,registry-read,profile,no-win32k,job,job-ui,policies,no-new-code,system-fonts,no-child,strict-handles,desktop",
    ),
];

const ORDERS: &[(&str, &str)] = &[
    ("after", "Everything after the lockdown"),
    (
        "again",
        "One decoding before the lockdown, thrown away; then everything again, with a new decoder, after it",
    ),
    (
        "before",
        "Decoder (and device) made before the lockdown, decoding after it",
    ),
];

const COLUMNS: &[(&str, &str)] = &[
    ("start", "start"),
    ("find", "find"),
    ("make", "make"),
    ("cpu", "30 pictures, processor"),
    ("card", "30 pictures, card"),
];

pub fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.first().map(String::as_str) == Some("--child") {
        child(&arguments[1..]);
        return;
    }
    // No dialogue for a child that crashes; children inherit this.
    // SAFETY: a plain call that takes flags.
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    }
    match arguments.first().map(String::as_str) {
        Some("--reach") => {
            reach::report(arguments.get(1).expect("the file for the results"));
            return;
        },
        Some("--pace") => {
            start().expect("Media Foundation starts in the first process");
            pace::report(
                arguments.get(1).expect("the file for the results"),
                &arguments[2..],
            );
            return;
        },
        _ => {},
    }
    let out = arguments.first().expect("the file for the results").clone();
    start().expect("Media Foundation starts in the first process");
    let mut report = String::new();
    for argument in &arguments[1..] {
        let (name, path) = argument.split_once('=').expect("name=path");
        let clip = match demux(path) {
            Ok(clip) => clip,
            Err(error) => {
                let _ = writeln!(
                    report,
                    "### {name}\n\nThe clip could not be read: {error}\n"
                );
                continue;
            },
        };
        let data = std::env::temp_dir().join(format!("media-probe-{}-{name}", std::process::id()));
        fs::write(&data, clip.to_bytes()).expect("the pictures are written");
        for (order, heading) in ORDERS {
            let _ = writeln!(report, "### {name}: {heading} (`{order}`)\n");
            let titles: Vec<&str> = COLUMNS.iter().map(|column| column.1).collect();
            let _ = writeln!(report, "| Pieces | {} |", titles.join(" | "));
            let _ = writeln!(report, "|---|{}", "---|".repeat(COLUMNS.len()));
            for (title, pieces) in ROWS {
                let cells = run(
                    pieces,
                    order,
                    data.to_str().expect("a path"),
                    COLUMNS,
                    PATIENCE,
                );
                let _ = writeln!(report, "| {title} | {} |", cells.join(" | "));
                println!("probe|{name}|{order}|{title}|{}", cells.join("|"));
            }
            report.push('\n');
        }
        let _ = fs::remove_file(&data);
    }
    fs::write(out, report).expect("the results are written");
}

/// One child under `pieces`; the cells of its row.
fn run(
    pieces: &str,
    order: &str,
    data: &str,
    columns: &[(&str, &str)],
    patience: Duration,
) -> Vec<String> {
    let arguments = |file: usize, pipe: usize| {
        vec![
            "--child".to_owned(),
            order.to_owned(),
            format!("{file:x}"),
            format!("{pipe:x}"),
        ]
    };
    let program = std::env::current_exe().expect("this program");
    let (reader, writer) = std::io::pipe().expect("a pipe");
    // Opened here: a child under a restricted token cannot open a file of the user's.
    let pictures = fs::File::open(data).expect("the pictures");
    let file = pictures.as_raw_handle();
    let raw = writer.as_raw_handle();
    // SAFETY: a plain call on a handle that this function owns.
    unsafe {
        SetHandleInformation(HANDLE(raw), HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT)
            .expect("the pipe can be inherited");
        SetHandleInformation(HANDLE(file), HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT)
            .expect("the pictures can be inherited");
    }
    let mut command = Command::new(program);
    command.args(arguments(file as usize, raw as usize));

    enum Child {
        Plain(std::process::Child),
        Locked(preck_process::ChildProcess),
    }
    let started: std::io::Result<Child> = (|| {
        if pieces.is_empty() {
            command.stdin(Stdio::null());
            return command.spawn().map(Child::Plain);
        }
        let lockdown = WindowsLockdown::from_description(pieces)?;
        set_child_environment(&mut command, Confinement::LockedDown);
        lockdown.prepare(ChildKind::Content, &mut command)?;
        let mut child = lockdown.start(
            ChildKind::Content,
            &mut command,
            &Inherited::new(vec![raw, file]),
        )?;
        if let Err(error) = lockdown.adopt(ChildKind::Content, &child) {
            child.kill();
            return Err(error);
        }
        Ok(Child::Locked(child))
    })();
    drop(writer);
    let mut child = match started {
        Ok(child) => child,
        Err(error) => {
            let mut cells = vec![format!("no process: {error}")];
            cells.resize(columns.len(), "–".to_owned());
            return cells;
        },
    };

    let (sender, lines) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(reader)
            .lines()
            .map_while(std::io::Result::ok)
        {
            if line == "done" || sender.send(line).is_err() {
                break;
            }
        }
    });
    let mut cells: Vec<Option<String>> = vec![None; columns.len()];
    let mut doing: Option<usize> = None;
    let mut enter_failed = None;
    let deadline = Instant::now() + patience;
    let in_time = loop {
        match lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(line) => {
                let mut parts = line.splitn(3, '\t');
                let (kind, name, outcome) = (
                    parts.next().unwrap_or_default(),
                    parts.next().unwrap_or_default(),
                    parts.next().unwrap_or_default(),
                );
                let column = columns.iter().position(|column| column.0 == name);
                match (kind, column) {
                    ("begin", Some(column)) => doing = Some(column),
                    ("cell", Some(column)) => {
                        cells[column] = Some(outcome.to_owned());
                        doing = None;
                    },
                    ("enter", _) => enter_failed = Some(outcome.to_owned()),
                    _ => {},
                }
            },
            Err(mpsc::RecvTimeoutError::Disconnected) => break true,
            Err(mpsc::RecvTimeoutError::Timeout) => break false,
        }
    };
    if !in_time {
        match &mut child {
            Child::Plain(child) => {
                let _ = child.kill();
            },
            Child::Locked(child) => child.kill(),
        }
    }
    let status = match &mut child {
        Child::Plain(child) => child.wait().ok(),
        Child::Locked(child) => child.wait(),
    };
    let ended = if !in_time {
        "hung".to_owned()
    } else {
        match status.and_then(|status| status.code()) {
            Some(0) => "no answer".to_owned(),
            Some(code) => format!("process ended, 0x{:08X}", code as u32),
            None => "process ended".to_owned(),
        }
    };
    if let Some(column) = doing {
        cells[column] = Some(ended.clone());
    } else if cells.iter().all(Option::is_none) {
        cells[0] = Some(match enter_failed {
            Some(error) => format!("`enter` failed: {error}"),
            None => ended,
        });
    }
    cells
        .into_iter()
        .map(|cell| cell.unwrap_or_else(|| "–".to_owned()).replace('|', "/"))
        .collect()
}

#[derive(Default)]
struct Clip {
    subtype: GUID,
    size: u64,
    header: Vec<u8>,
    user: Vec<u8>,
    samples: Vec<Vec<u8>>,
}

impl Clip {
    fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.subtype.to_u128().to_le_bytes().to_vec();
        out.extend(self.size.to_le_bytes());
        let mut blob = |bytes: &[u8]| {
            out.extend((bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(bytes);
        };
        blob(&self.header);
        blob(&self.user);
        for sample in &self.samples {
            blob(sample);
        }
        out
    }

    fn from_bytes(mut bytes: &[u8]) -> Clip {
        fn take<'a>(bytes: &mut &'a [u8], length: usize) -> &'a [u8] {
            let (head, rest) = bytes.split_at(length);
            *bytes = rest;
            head
        }
        fn blob(bytes: &mut &[u8]) -> Vec<u8> {
            let length = u32::from_le_bytes(take(bytes, 4).try_into().unwrap()) as usize;
            take(bytes, length).to_vec()
        }
        let subtype = GUID::from_u128(u128::from_le_bytes(
            take(&mut bytes, 16).try_into().unwrap(),
        ));
        let size = u64::from_le_bytes(take(&mut bytes, 8).try_into().unwrap());
        let header = blob(&mut bytes);
        let user = blob(&mut bytes);
        let mut samples = Vec::new();
        while !bytes.is_empty() {
            samples.push(blob(&mut bytes));
        }
        Clip {
            subtype,
            size,
            header,
            user,
            samples,
        }
    }
}

fn contents(sample: &IMFSample) -> Result<Vec<u8>> {
    // SAFETY: the buffer is locked while its bytes are copied, and its length is the one given.
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut data = ptr::null_mut();
        let mut length = 0;
        buffer.Lock(&mut data, None, Some(&mut length))?;
        let bytes = std::slice::from_raw_parts(data, length as usize).to_vec();
        buffer.Unlock()?;
        Ok(bytes)
    }
}

fn blob_of(attributes: &IMFMediaType, key: &GUID) -> Vec<u8> {
    // SAFETY: the buffer has the size that was just asked for.
    unsafe {
        let Ok(size) = attributes.GetBlobSize(key) else {
            return Vec::new();
        };
        let mut bytes = vec![0; size as usize];
        match attributes.GetBlob(key, &mut bytes, None) {
            Ok(()) => bytes,
            Err(_) => Vec::new(),
        }
    }
}

/// The compressed pictures of the first video track, as Media Foundation's own reader gives them.
fn demux(path: &str) -> Result<Clip> {
    let path: Vec<u16> = fs::canonicalize(path)
        .map(|path| {
            path.to_string_lossy()
                .trim_start_matches(r"\\?\")
                .to_owned()
        })
        .unwrap_or_else(|_| path.to_owned())
        .encode_utf16()
        .chain([0])
        .collect();
    let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    // SAFETY: plain calls; `path` ends in a zero.
    unsafe {
        let reader = MFCreateSourceReaderFromURL(PCWSTR(path.as_ptr()), None)?;
        let native = reader.GetNativeMediaType(stream, 0)?;
        let mut clip = Clip {
            subtype: native.GetGUID(&MF_MT_SUBTYPE)?,
            size: native.GetUINT64(&MF_MT_FRAME_SIZE)?,
            header: blob_of(&native, &MF_MT_MPEG_SEQUENCE_HEADER),
            user: blob_of(&native, &MF_MT_USER_DATA),
            samples: Vec::new(),
        };
        loop {
            let mut flags = 0;
            let mut sample = None;
            reader.ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample))?;
            if let Some(sample) = sample {
                clip.samples.push(contents(&sample)?);
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
        }
        Ok(clip)
    }
}

type Found = unsafe extern "system" fn() -> isize;

fn of(library: HMODULE, name: PCSTR) -> std::result::Result<Found, String> {
    // SAFETY: a library that is loaded, and a name that ends in a zero.
    unsafe { GetProcAddress(library, name) }.ok_or_else(|| "a function is not there".to_owned())
}

/// `CoTaskMemFree` of `combase.dll`.
unsafe fn free(memory: *mut c_void) {
    type Free = unsafe extern "system" fn(*mut c_void);
    // SAFETY: `CoTaskMemFree` has this signature, and `memory` is what COM allocated.
    unsafe {
        if let Ok(combase) = library(w!("combase.dll"), "combase.dll") &&
            let Ok(found) = of(combase, s!("CoTaskMemFree"))
        {
            std::mem::transmute::<Found, Free>(found)(memory);
        }
    }
}

/// `CoCreateInstance` of `combase.dll`, for a decoder.
fn create(class: &GUID) -> Result<IMFTransform> {
    type Create = unsafe extern "system" fn(
        *const GUID,
        *mut c_void,
        u32,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT;
    // SAFETY: `CoCreateInstance` has this signature; the object that it gives is owned by the
    // value made of it.
    unsafe {
        let missing = || windows::core::Error::from_hresult(MF_E_TOPO_CODEC_NOT_FOUND);
        let combase = library(w!("combase.dll"), "combase.dll").map_err(|_| missing())?;
        let found = of(combase, s!("CoCreateInstance")).map_err(|_| missing())?;
        let mut object = ptr::null_mut();
        std::mem::transmute::<Found, Create>(found)(
            class,
            ptr::null_mut(),
            CLSCTX_INPROC_SERVER.0,
            &IMFTransform::IID,
            &mut object,
        )
        .ok()?;
        Ok(IMFTransform::from_raw(object))
    }
}

fn library(name: PCWSTR, shown: &str) -> std::result::Result<HMODULE, String> {
    // SAFETY: a library of Windows, by a name that ends in a zero.
    unsafe { LoadLibraryW(name) }.map_err(|error| format!("{shown} not loaded: {}", said(&error)))
}

/// Start COM and Media Foundation. Their libraries are loaded by name first (the program loads
/// them late), so that a library that a piece refuses is named.
fn start() -> std::result::Result<(), String> {
    // COM from `combase.dll`, where it is: `ole32.dll` links the window system, which `no-win32k`
    // refuses, and Media Foundation does not need the probe to load it.
    let combase = library(w!("combase.dll"), "combase.dll")?;
    library(w!("mfplat.dll"), "mfplat.dll")?;
    // SAFETY: plain calls that start COM and Media Foundation for this process.
    unsafe {
        type Initialise = unsafe extern "system" fn(*const c_void, u32) -> HRESULT;
        let initialise: Initialise = std::mem::transmute(of(combase, s!("CoInitializeEx"))?);
        initialise(ptr::null(), COINIT_MULTITHREADED.0 as u32)
            .ok()
            .map_err(|error| format!("COM: {}", said(&error)))?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)
            .map_err(|error| format!("MFStartup: {}", said(&error)))
    }
}

/// The decoders that Media Foundation lists for `subtype`.
fn find(subtype: GUID) -> Result<Vec<IMFActivate>> {
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: subtype,
    };
    let mut list: *mut Option<IMFActivate> = ptr::null_mut();
    let mut count = 0;
    // SAFETY: Windows writes a list of `count` objects, which are taken out before it is freed.
    unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_DECODER,
            MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&input),
            None,
            &mut list,
            &mut count,
        )?;
        let mut found = Vec::new();
        if !list.is_null() {
            for index in 0..count as usize {
                found.extend(ptr::read(list.add(index)));
            }
            free(list.cast::<c_void>());
        }
        Ok(found)
    }
}

/// A new decoder: the first of the list; without a list, H.264's by its class.
fn make(subtype: GUID, found: &[IMFActivate]) -> Result<(IMFTransform, &'static str)> {
    // SAFETY: plain calls that make COM objects.
    unsafe {
        if let Some(first) = found.first() {
            let transform = first.ActivateObject::<IMFTransform>();
            let _ = first.DetachObject();
            return Ok((transform?, "yes"));
        }
        if subtype == MFVideoFormat_H264 {
            let class = GUID::from_u128(0x62ce7e72_4c71_4d20_b15d_452831a87d9d);
            let transform = create(&class)?;
            return Ok((transform, "by class id"));
        }
        Err(windows::core::Error::from_hresult(
            MF_E_TOPO_CODEC_NOT_FOUND,
        ))
    }
}

/// A device of the graphics card, and what Media Foundation shares it through. `d3d11.dll` is
/// loaded here and not with the program, so that it is loaded when the card is first asked for.
fn device() -> std::result::Result<IMFDXGIDeviceManager, String> {
    let library = library(w!("d3d11.dll"), "d3d11.dll")?;
    make_device(library).map_err(|error| format!("no device: {}", said(&error)))
}

fn make_device(library: HMODULE) -> Result<IMFDXGIDeviceManager> {
    type Create = unsafe extern "system" fn(
        *mut c_void,
        D3D_DRIVER_TYPE,
        HMODULE,
        u32,
        *const D3D_FEATURE_LEVEL,
        u32,
        u32,
        *mut *mut c_void,
        *mut D3D_FEATURE_LEVEL,
        *mut *mut c_void,
    ) -> HRESULT;
    // SAFETY: `D3D11CreateDevice` has the signature above; the device that it gives is owned by
    // the value made of it.
    unsafe {
        let Some(found) = GetProcAddress(library, s!("D3D11CreateDevice")) else {
            return Err(windows::core::Error::from_thread());
        };
        let create: Create = std::mem::transmute(found);
        let mut raw = ptr::null_mut();
        create(
            ptr::null_mut(),
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT.0,
            ptr::null(),
            0,
            D3D11_SDK_VERSION,
            &mut raw,
            ptr::null_mut(),
            ptr::null_mut(),
        )
        .ok()?;
        let device = ID3D11Device::from_raw(raw);
        let _ = device
            .cast::<ID3D10Multithread>()?
            .SetMultithreadProtected(true);
        let mut token = 0;
        let mut manager = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager: IMFDXGIDeviceManager = manager.expect("a device manager");
        manager.ResetDevice(&device, token)?;
        Ok(manager)
    }
}

struct Decoder {
    transform: IMFTransform,
    manager: Option<IMFDXGIDeviceManager>,
}

/// Give `transform` the card, if there is one, and its types.
fn prepare(
    transform: IMFTransform,
    clip: &Clip,
    manager: Option<IMFDXGIDeviceManager>,
) -> std::result::Result<Decoder, String> {
    // SAFETY: a plain call on a COM object; the manager outlives the decoder that holds it.
    unsafe {
        if let Some(manager) = &manager {
            transform
                .ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)
                .map_err(|error| format!("card refused: {}", said(&error)))?;
        }
    }
    set_types(&transform, clip).map_err(|error| format!("types: {}", said(&error)))?;
    Ok(Decoder { transform, manager })
}

fn set_types(transform: &IMFTransform, clip: &Clip) -> Result<()> {
    // SAFETY: plain calls on COM objects.
    unsafe {
        let input = MFCreateMediaType()?;
        input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        input.SetGUID(&MF_MT_SUBTYPE, &clip.subtype)?;
        input.SetUINT64(&MF_MT_FRAME_SIZE, clip.size)?;
        if !clip.header.is_empty() {
            input.SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &clip.header)?;
        }
        if !clip.user.is_empty() {
            input.SetBlob(&MF_MT_USER_DATA, &clip.user)?;
        }
        transform.SetInputType(0, &input, 0)?;
    }
    choose_output(transform)
}

fn choose_output(transform: &IMFTransform) -> Result<()> {
    // SAFETY: plain calls on COM objects.
    unsafe {
        let mut index = 0;
        loop {
            let output = transform.GetOutputAvailableType(0, index)?;
            if output.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12 {
                return transform.SetOutputType(0, &output, 0);
            }
            index += 1;
        }
    }
}

/// One picture out of the decoder, if it has one.
fn take(transform: &IMFTransform) -> Result<Option<IMFSample>> {
    // SAFETY: the buffer structure holds at most one sample of ours, which is taken back out
    // whatever the call says.
    unsafe {
        loop {
            let info = transform.GetOutputStreamInfo(0)?;
            let provided = (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 |
                MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32;
            let ours = if info.dwFlags & provided == 0 {
                let sample = MFCreateSample()?;
                sample.AddBuffer(&MFCreateMemoryBuffer(info.cbSize)?)?;
                Some(sample)
            } else {
                None
            };
            let mut output = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(ours),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            }];
            let mut status = 0;
            let result = transform.ProcessOutput(0, &mut output, &mut status);
            let sample = ManuallyDrop::take(&mut output[0].pSample);
            drop(ManuallyDrop::take(&mut output[0].pEvents));
            match result {
                Ok(()) => return Ok(sample),
                Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    choose_output(transform)?
                },
                Err(error) => return Err(error),
            }
        }
    }
}

/// Decode `PICTURES` pictures, the clip from its start again as often as that takes.
fn decode(decoder: &Decoder, clip: &Clip) -> std::result::Result<String, String> {
    let mut pictures = 0;
    let mut first: Option<IMFSample> = None;
    let mut body = || -> Result<()> {
        // SAFETY: each input buffer is locked while exactly its length is written to it.
        unsafe {
            let transform = &decoder.transform;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            for (index, bytes) in clip.samples.iter().cycle().take(PICTURES).enumerate() {
                let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
                let mut data = ptr::null_mut();
                buffer.Lock(&mut data, None, None)?;
                ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
                buffer.Unlock()?;
                buffer.SetCurrentLength(bytes.len() as u32)?;
                let sample = MFCreateSample()?;
                sample.AddBuffer(&buffer)?;
                sample.SetSampleTime(index as i64 * 333_333)?;
                sample.SetSampleDuration(333_333)?;
                // The decoder may refuse input without having a picture to give yet.
                let mut refusals = 0;
                while let Err(error) = transform.ProcessInput(0, &sample, 0) {
                    refusals += 1;
                    if error.code() != MF_E_NOTACCEPTING || refusals > 100 {
                        return Err(error);
                    }
                    if let Some(picture) = take(transform)? {
                        pictures += 1;
                        first.get_or_insert(picture);
                    }
                }
            }
            transform.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?;
            while let Some(picture) = take(transform)? {
                pictures += 1;
                first.get_or_insert(picture);
            }
            Ok(())
        }
    };
    body().map_err(|error| format!("{} after {pictures}", said(&error)))?;
    let Some(first) = first else {
        return Err("no picture".to_owned());
    };
    if pictures != PICTURES {
        return Err(format!("{pictures} pictures"));
    }
    // SAFETY: plain calls on the sample that the decoder filled.
    let on_the_card = unsafe {
        first
            .GetBufferByIndex(0)
            .is_ok_and(|buffer| buffer.cast::<IMFDXGIBuffer>().is_ok())
    };
    if decoder.manager.is_some() {
        return if on_the_card {
            Ok("yes".to_owned())
        } else {
            Ok("yes, but in ordinary memory".to_owned())
        };
    }
    let bytes = contents(&first).map_err(|error| said(&error))?;
    if bytes.iter().all(|byte| *byte == bytes[0]) {
        return Err("an empty picture".to_owned());
    }
    Ok("yes".to_owned())
}

fn said(error: &windows::core::Error) -> String {
    format!("0x{:08X}", error.code().0 as u32)
}

fn child(arguments: &[String]) {
    let [order, pictures, pipe] = arguments else {
        panic!("--child <order> <pictures> <pipe>");
    };
    let inherited = |text: &String| usize::from_str_radix(text, 16).expect("a handle") as RawHandle;
    // SAFETY: the first process opened this pipe and this file for this process, and let it
    // inherit both.
    let (mut pipe, mut file) = unsafe {
        (
            fs::File::from_raw_handle(inherited(pipe)),
            fs::File::from_raw_handle(inherited(pictures)),
        )
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).expect("the pictures");
    drop(file);
    // The targets of `--reach` are text, not pictures.
    let reaching = order == "reach";
    let targets = reaching.then(|| String::from_utf8_lossy(&bytes).into_owned());
    let clip = if reaching {
        Clip::default()
    } else {
        Clip::from_bytes(&bytes)
    };
    let mut say = |line: String| {
        let _ = writeln!(pipe, "{}", line.replace(['\r', '\n'], " "));
    };
    let lockdown = WindowsLockdown::from_environment().map(|lockdown| lockdown.expect("pieces"));
    let enter = |say: &mut dyn FnMut(String)| {
        let Some(lockdown) = &lockdown else {
            return true;
        };
        match lockdown.enter(ChildKind::Content) {
            Ok(()) => true,
            Err(error) => {
                say(format!("enter\tenter\t{error}"));
                false
            },
        }
    };

    /// One step: say that it begins, do it, and say what came of it.
    fn step<T>(
        say: &mut dyn FnMut(String),
        name: &str,
        work: impl FnOnce() -> std::result::Result<(T, String), String>,
    ) -> Option<T> {
        say(format!("begin\t{name}"));
        let (value, outcome) = match work() {
            Ok((value, outcome)) => (Some(value), outcome),
            Err(outcome) => (None, outcome),
        };
        say(format!("cell\t{name}\t{outcome}"));
        value
    }
    let find_step = |say: &mut dyn FnMut(String)| {
        step(say, "find", || match find(clip.subtype) {
            Ok(found) => {
                let count = found.len();
                Ok((
                    found,
                    if count == 0 {
                        "none listed".to_owned()
                    } else {
                        format!("{count}")
                    },
                ))
            },
            Err(error) => Err(said(&error)),
        })
    };
    let make_on_processor = |found: &[IMFActivate]| {
        make(clip.subtype, found)
            .map_err(|error| said(&error))
            .and_then(|(transform, how)| Ok((prepare(transform, &clip, None)?, how)))
    };
    let make_on_card = |found: &[IMFActivate]| {
        let manager = device()?;
        make(clip.subtype, found)
            .map_err(|error| format!("no decoder: {}", said(&error)))
            .and_then(|(transform, _)| prepare(transform, &clip, Some(manager)))
    };

    match order.as_str() {
        "reach" => {
            reach::load();
            if enter(&mut say) {
                reach::tries(targets.as_deref().unwrap_or_default(), &mut say);
            }
        },
        order if order.starts_with("pace:") => {
            let (fps, how) = order["pace:".len()..].split_once(':').expect("fps and how");
            let fps: f64 = fps.parse().expect("pictures a second");
            if enter(&mut say) &&
                step(&mut say, "pictures", || {
                    start().map(|()| ((), "–".to_owned()))
                })
                .is_some()
            {
                let found = find(clip.subtype).unwrap_or_default();
                let decoder = if how == "cpu" {
                    make_on_processor(&found).map(|(decoder, _)| decoder)
                } else {
                    make_on_card(&found)
                };
                let done =
                    decoder.and_then(|decoder| pace::decode(&decoder, &clip, fps, how, &mut say));
                if let Err(error) = done {
                    say(format!("cell\tpictures\t{error}"));
                }
            }
        },
        "before" => {
            let Some(()) = step(&mut say, "start", || {
                start().map(|()| ((), "yes".to_owned()))
            }) else {
                say("done".to_owned());
                return;
            };
            let found = find_step(&mut say).unwrap_or_default();
            let cpu = step(&mut say, "make", || {
                make_on_processor(&found).map(|(decoder, how)| (decoder, how.to_owned()))
            });
            let card = make_on_card(&found);
            if enter(&mut say) {
                if let Some(cpu) = &cpu {
                    step(&mut say, "cpu", || decode(cpu, &clip).map(|how| ((), how)));
                }
                step(&mut say, "card", || {
                    card.and_then(|card| decode(&card, &clip))
                        .map(|how| ((), how))
                });
            }
        },
        order => {
            if order == "again" {
                // Load what a first decoding loads, on the processor and on the card.
                if start().is_ok() {
                    let found = find(clip.subtype).unwrap_or_default();
                    if let Ok((decoder, _)) = make_on_processor(&found) {
                        let _ = decode(&decoder, &clip);
                    }
                    if let Ok(decoder) = make_on_card(&found) {
                        let _ = decode(&decoder, &clip);
                    }
                }
            }
            if enter(&mut say) &&
                step(&mut say, "start", || {
                    start().map(|()| ((), "yes".to_owned()))
                })
                .is_some()
            {
                let found = find_step(&mut say).unwrap_or_default();
                let cpu = step(&mut say, "make", || {
                    make_on_processor(&found).map(|(decoder, how)| (decoder, how.to_owned()))
                });
                if let Some(cpu) = &cpu {
                    step(&mut say, "cpu", || decode(cpu, &clip).map(|how| ((), how)));
                }
                step(&mut say, "card", || {
                    make_on_card(&found)
                        .and_then(|card| decode(&card, &clip))
                        .map(|how| ((), how))
                });
            }
        },
    }
    say("done".to_owned());
}
