//! HLE replacement for `XboxBvhBuilder.dll` when hardware RT-core raytracing
//! is enabled (`DARNER_HW_RT=1`), plus zero-overhead stub interposition
//! (`DARNER_BVH_STUB=1`) when ray tracing is off so unused BVH build/copy/
//! rehydrate/validate CPU work and upload-buffer allocations are skipped.
//!
//! Hardware RT ported from Leslie-d-a/VIctory-NVIDIA-HWRT 61e389e0 (original by
//! dakisback2/VIctory-Nvidia-Linux ecc49d5b, GPL-3.0); BVH stub interposition
//! ported from readmet3xt-lab/foxhound PR #418 (by wellisrite, GPL-3.0).

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use darner_gpu::hwrt::{
    XboxBatchedBuildDesc2, XboxBuildDesc, XboxBuildInputs, XboxPostbuildDesc, XboxPrebuildInfo,
};
use darner_gpu::object::{HRESULT, Object, S_OK};
use darner_loader::{ImportResolver, Provenance, Resolution};
use darner_pe::ImportSymbol;

type This = *const Object;

use crate::{HleExport, HleModule};

const BUILDER_DLL: &str = "XboxBvhBuilder.dll";
const EXPORT_BUILD: &str = "?BuildRaytracingAccelerationStructure@XboxBvhBuilder@@QEAAXPEAUID3D12GraphicsCommandList4@@PEBUD3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC@@IPEBUD3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC@@@Z";
const EXPORT_BATCHED2: &str = "?BuildRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@QEAAXPEAUID3D12GraphicsCommandList6@@IPEBUD3D12XBOX_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_BATCHED_DESC2@@@Z";
const EXPORT_COPY: &str = "?CopyRaytracingAccelerationStructure@XboxBvhBuilder@@QEAAXPEAUID3D12GraphicsCommandList4@@_K1W4D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE@@@Z";
#[cfg(test)]
const EXPORT_PREBUILD: &str = "?GetRaytracingAccelerationStructurePrebuildInfo@XboxBvhBuilder@@QEAAXPEBUD3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS@@PEBUD3D12XBOX_XDXR_STREAM_DESC@@PEAUD3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO@@@Z";
const EXPORT_REHYDRATE_BATCHED2: &str = "?RehydrateRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@QEAAJPEAUID3D12GraphicsCommandList8@@IPEBUD3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC@@PEB_K@Z";
const EXPORT_REHYDRATE_BATCHED: &str = "?RehydrateRaytracingAccelerationStructureBatchedX@XboxBvhBuilder@@QEAAJPEAUID3D12GraphicsCommandList8@@IPEBUD3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC@@@Z";
const EXPORT_REHYDRATE_CPU: &str = "?RehydrateRaytracingAccelerationStructureX@XboxBvhBuilder@@QEAAJPEAUID3D12Device11@@PEBUD3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC@@@Z";
const EXPORT_VALIDATE_REHYDRATE: &str = "?ValidateRehydrateAccelerationStructureBuildDesc@XboxBvhBuilder@@QEAAJPEBUD3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC@@@Z";
const EXPORT_CPU_VALIDATE: &str = "?CpuValidateResultX@XboxBvhBuilder@@QEAAXPEAUID3D12GraphicsCommandList4@@PEBUD3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC@@@Z";

/// Whether `XboxBvhBuilder.dll` builds, copies, rehydrations and validations
/// are skipped (`DARNER_BVH_STUB=1`): only while ray tracing is off (neither
/// `DARNER_BVH_BUILDER=1` nor `DARNER_HW_RT=1`). Prebuild info and
/// constructor/destructor remain bound to the title's library so buffer sizes
/// stay intact while ~320–980 wasted dispatches/frame and upload-buffer
/// allocations on the CPU are eliminated.
pub fn stub() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let asked = std::env::var_os("DARNER_BVH_STUB").is_some_and(|v| v == "1");
        let builder = std::env::var_os("DARNER_BVH_BUILDER").is_some_and(|v| v == "1");
        asked && !builder && !darner_gpu::hwrt::requested()
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StubKind {
    Build,
    Batched,
    Copy,
    Rehydrate,
    Nothing,
    Valid,
}

const STUBBED: [(&str, StubKind); 8] = [
    (EXPORT_BUILD, StubKind::Build),
    (EXPORT_BATCHED2, StubKind::Batched),
    (EXPORT_COPY, StubKind::Copy),
    (EXPORT_REHYDRATE_BATCHED2, StubKind::Rehydrate),
    (EXPORT_REHYDRATE_BATCHED, StubKind::Rehydrate),
    (EXPORT_REHYDRATE_CPU, StubKind::Rehydrate),
    (EXPORT_CPU_VALIDATE, StubKind::Nothing),
    (EXPORT_VALIDATE_REHYDRATE, StubKind::Valid),
];

/// Calls skipped since start: builds, copies, rehydrations, validations.
static SKIPPED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

pub fn skipped() -> [u64; 4] {
    SKIPPED.each_ref().map(|n| n.load(Relaxed))
}

fn skip_count(kind: usize) -> Option<u64> {
    let n = SKIPPED[kind].fetch_add(1, Relaxed) + 1;
    (n == 1 || n.is_multiple_of(65536)).then_some(n)
}

extern "system" fn stub_build(
    _this: *mut c_void,
    _list: *mut c_void,
    _desc: *const XboxBuildDesc,
    posts: u32,
    _post: *const XboxPostbuildDesc,
) {
    static ASKED: std::sync::Once = std::sync::Once::new();
    if posts > 0 {
        ASKED.call_once(|| {
            tracing::warn!(
                posts,
                "acceleration-structure builder: a skipped build asked for post-build info (DARNER_BVH_STUB=1; once a run)"
            );
        });
    }
    if let Some(n) = skip_count(0) {
        tracing::info!(n, "acceleration-structure builder: builds skipped (DARNER_BVH_STUB=1)");
    }
}

extern "system" fn stub_batched(_this: *mut c_void, _list: *mut c_void, _count: u32, _descs: *const c_void) {
    if let Some(n) = skip_count(0) {
        tracing::info!(n, "acceleration-structure builder: builds skipped (DARNER_BVH_STUB=1)");
    }
}

extern "system" fn stub_copy(_this: *mut c_void, _list: *mut c_void, dest: u64, source: u64, mode: u32) {
    static ASKED: std::sync::Once = std::sync::Once::new();
    ASKED.call_once(|| {
        tracing::info!(
            dest = format_args!("{dest:#x}"),
            source = format_args!("{source:#x}"),
            mode,
            "acceleration-structure builder: copies skipped (DARNER_BVH_STUB=1; once a run)"
        );
    });
    if let Some(n) = skip_count(1) {
        tracing::info!(n, "acceleration-structure builder: copies skipped (DARNER_BVH_STUB=1)");
    }
}

extern "system" fn stub_rehydrate(
    _this: *mut c_void,
    _a: *mut c_void,
    _b: u64,
    _c: *const c_void,
    _d: *const c_void,
) -> HRESULT {
    if let Some(n) = skip_count(2) {
        tracing::info!(n, "acceleration-structure builder: rehydrations skipped (DARNER_BVH_STUB=1)");
    }
    S_OK
}

extern "system" fn stub_nothing(_this: *mut c_void, _list: *mut c_void, _desc: *const c_void) {
    if let Some(n) = skip_count(3) {
        tracing::info!(n, "acceleration-structure builder: validations skipped (DARNER_BVH_STUB=1)");
    }
}

extern "system" fn stub_valid(_this: *mut c_void, _desc: *const c_void) -> HRESULT {
    if let Some(n) = skip_count(3) {
        tracing::info!(n, "acceleration-structure builder: validations skipped (DARNER_BVH_STUB=1)");
    }
    S_OK
}

fn stub_for(name: &str) -> Option<usize> {
    let (_, kind) = STUBBED.iter().find(|(n, _)| *n == name)?;
    let ours = match kind {
        StubKind::Build => stub_build as *const () as usize,
        StubKind::Batched => stub_batched as *const () as usize,
        StubKind::Copy => stub_copy as *const () as usize,
        StubKind::Rehydrate => stub_rehydrate as *const () as usize,
        StubKind::Nothing => stub_nothing as *const () as usize,
        StubKind::Valid => stub_valid as *const () as usize,
    };
    tracing::info!(name, "acceleration-structure builder: skipped (DARNER_BVH_STUB=1; RT off)");
    Some(ours)
}

/// Interposes `XboxBvhBuilder.dll` imports when `DARNER_BVH_STUB=1` and RT is
/// off, skipping build/copy/rehydrate/validate while preserving prebuild info.
pub struct Interpose<'a> {
    pub inner: &'a dyn ImportResolver,
}

impl ImportResolver for Interpose<'_> {
    fn resolve(&self, dll: &str, symbol: &ImportSymbol) -> Resolution {
        let found = self.inner.resolve(dll, symbol);
        if !dll.eq_ignore_ascii_case(BUILDER_DLL) || !stub() {
            return found;
        }
        if let (Resolution::Found { .. }, ImportSymbol::Name { name, .. }) = (&found, symbol)
            && let Some(ours) = stub_for(name)
        {
            return Resolution::Found {
                address: ours,
                provenance: Provenance::Hle,
            };
        }
        found
    }
}

/// `XboxBvhBuilder::XboxBvhBuilder(ID3D12Device11*, bool)`.
/// Object size in `XboxBvhBuilder.dll` is 24 bytes (`[usize; 3]`).
/// MSVC x64 constructor ABI returns `this`.
extern "system" fn ctor(
    this: *mut [usize; 3],
    _device: This,
    rehydrate_only: bool,
) -> *mut [usize; 3] {
    if !this.is_null() {
        // SAFETY: title allocates the 24-byte XboxBvhBuilder object.
        unsafe { *this = [0, 0, 0] };
    }
    tracing::info!(rehydrate_only, "HLE XboxBvhBuilder constructed (hardware DXR 1.1)");
    this
}

/// `XboxBvhBuilder::~XboxBvhBuilder()`.
extern "system" fn dtor(this: *mut [usize; 3]) {
    if !this.is_null() {
        // SAFETY: title's 24-byte XboxBvhBuilder object.
        unsafe { *this = [0, 0, 0] };
    }
}

/// `XboxBvhBuilder::Set64BitMortonCodes(bool)`.
extern "system" fn set_64bit_morton(_this: *mut c_void, _enable: bool) {}

/// `XboxBvhBuilder::GetRaytracingAccelerationStructurePrebuildInfo(...)`.
extern "system" fn get_prebuild_info(
    _this: *mut c_void,
    inputs: *const XboxBuildInputs,
    stream_desc: *const u8,
    out: *mut XboxPrebuildInfo,
) {
    darner_gpu::hwrt::prebuild_info(inputs, stream_desc, out);
}

/// `XboxBvhBuilder::BuildRaytracingAccelerationStructure(...)`.
extern "system" fn build_single(
    _this: *mut c_void,
    list: This,
    desc: *const XboxBuildDesc,
    num_postbuild: u32,
    postbuild: *const XboxPostbuildDesc,
) {
    darner_gpu::hwrt::build_single(list, desc, num_postbuild, postbuild);
}

/// `XboxBvhBuilder::BuildRaytracingAccelerationStructureBatched2X(...)`.
extern "system" fn build_batched2(
    _this: *mut c_void,
    list: This,
    num_descs: u32,
    descs: *const XboxBatchedBuildDesc2,
) {
    darner_gpu::hwrt::build_batched2(list, num_descs, descs);
}

/// `XboxBvhBuilder::CopyRaytracingAccelerationStructure(...)`.
extern "system" fn copy_as(
    _this: *mut c_void,
    list: This,
    dest_va: u64,
    src_va: u64,
    mode: u32,
) {
    darner_gpu::hwrt::copy_as(list, dest_va, src_va, mode);
}

/// `XboxBvhBuilder::RehydrateRaytracingAccelerationStructureBatched2X(...)`.
extern "system" fn rehydrate_batched2(
    _this: *mut c_void,
    list: This,
    num_descs: u32,
    descs: *const XboxBuildDesc,
    src_vas: *const u64,
) -> HRESULT {
    darner_gpu::hwrt::rehydrate_batched2(list, num_descs, descs, src_vas)
}

/// `XboxBvhBuilder::RehydrateRaytracingAccelerationStructureBatchedX(...)`.
extern "system" fn rehydrate_batched(
    _this: *mut c_void,
    list: This,
    num_descs: u32,
    descs: *const XboxBuildDesc,
) -> HRESULT {
    darner_gpu::hwrt::rehydrate_batched2(list, num_descs, descs, std::ptr::null())
}

/// `XboxBvhBuilder::RehydrateRaytracingAccelerationStructureX(...)`.
extern "system" fn rehydrate_cpu(
    _this: *mut c_void,
    _device: This,
    _desc: *const XboxBuildDesc,
) -> HRESULT {
    S_OK
}

/// `XboxBvhBuilder::ValidateRehydrateAccelerationStructureBuildDesc(...)`.
extern "system" fn validate_rehydrate(_this: *mut c_void, _desc: *const XboxBuildDesc) -> HRESULT {
    S_OK
}

/// `XboxBvhBuilder::CpuValidateResultX(...)`.
extern "system" fn cpu_validate(_this: *mut c_void, _list: This, _desc: *const XboxBuildDesc) {}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "xboxbvh",
        dlls: &["xboxbvhbuilder.dll"],
        exports: vec![
            HleExport {
                name: "??0XboxBvhBuilder@@QEAA@PEAUID3D12Device11@@_N@Z",
                address: ctor as *const () as usize,
            },
            HleExport {
                name: "??1XboxBvhBuilder@@QEAA@XZ",
                address: dtor as *const () as usize,
            },
            HleExport {
                name: "?Set64BitMortonCodes@XboxBvhBuilder@@QEAAX_N@Z",
                address: set_64bit_morton as *const () as usize,
            },
            HleExport {
                name: "?GetRaytracingAccelerationStructurePrebuildInfo@XboxBvhBuilder@@QEAAXPEBUD3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS@@PEBUD3D12XBOX_XDXR_STREAM_DESC@@PEAUD3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO@@@Z",
                address: get_prebuild_info as *const () as usize,
            },
            HleExport {
                name: "?BuildRaytracingAccelerationStructure@XboxBvhBuilder@@QEAAXPEAUID3D12GraphicsCommandList4@@PEBUD3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC@@IPEBUD3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC@@@Z",
                address: build_single as *const () as usize,
            },
            HleExport {
                name: "?BuildRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@QEAAXPEAUID3D12GraphicsCommandList6@@IPEBUD3D12XBOX_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_BATCHED_DESC2@@@Z",
                address: build_batched2 as *const () as usize,
            },
            HleExport {
                name: "?CopyRaytracingAccelerationStructure@XboxBvhBuilder@@QEAAXPEAUID3D12GraphicsCommandList4@@_K1W4D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE@@@Z",
                address: copy_as as *const () as usize,
            },
            HleExport {
                name: "?RehydrateRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@QEAAJPEAUID3D12GraphicsCommandList8@@IPEBUD3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC@@PEB_K@Z",
                address: rehydrate_batched2 as *const () as usize,
            },
            HleExport {
                name: "?RehydrateRaytracingAccelerationStructureBatchedX@XboxBvhBuilder@@QEAAJPEAUID3D12GraphicsCommandList8@@IPEBUD3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC@@@Z",
                address: rehydrate_batched as *const () as usize,
            },
            HleExport {
                name: "?RehydrateRaytracingAccelerationStructureX@XboxBvhBuilder@@QEAAJPEAUID3D12Device11@@PEBUD3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC@@@Z",
                address: rehydrate_cpu as *const () as usize,
            },
            HleExport {
                name: "?ValidateRehydrateAccelerationStructureBuildDesc@XboxBvhBuilder@@QEAAJPEBUD3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC@@@Z",
                address: validate_rehydrate as *const () as usize,
            },
            HleExport {
                name: "?CpuValidateResultX@XboxBvhBuilder@@QEAAXPEAUID3D12GraphicsCommandList4@@PEBUD3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC@@@Z",
                address: cpu_validate as *const () as usize,
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skipped_exports_are_the_builds_copies_rehydrations_and_validations() {
        let names: Vec<&str> = STUBBED.iter().map(|(n, _)| *n).collect();
        let mut unique = names.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), names.len());
        assert!(!names.contains(&EXPORT_PREBUILD), "prebuild info stays the library's");
        assert_eq!(STUBBED.iter().filter(|(_, k)| *k == StubKind::Rehydrate).count(), 3);
        assert!(STUBBED.iter().any(|(n, k)| *n == EXPORT_COPY && *k == StubKind::Copy));
    }
}
